//! Product `SurfaceHost` adapter for macOS live preview (ADR-0002 E5'-Mac):
//! layer-hosting child `NSView` (`CAMetalLayer`) below transparent `WKWebView`,
//! anchored to `window.contentLayoutRect()` with `setLayer` before `setWantsLayer(true)`.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSView, NSWindow, NSWindowOrderingMode};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CAMetalLayer, CATransaction};

use crate::host_macos_observer::{register_window_observer, remove_and_release_observer};
pub use crate::host_macos_rect::dom_slot_to_appkit_rect;
pub use crate::host_macos_slot::{
    MacPreviewSlotHandle, place_mac_slot_on_main, reapply_mac_slot_on_main,
    set_mac_slot_hidden_on_main,
};
use crate::{FrameComposer, FrameInput, RenderError, SurfaceHost};

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
}

extern "C" fn teardown_views_on_main(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let (observer_ptr, preview_ptr, metal_ptr) =
        *unsafe { Box::from_raw(ctx as *mut (usize, usize, usize)) };
    if observer_ptr != 0 {
        unsafe { remove_and_release_observer(observer_ptr) };
    }
    if preview_ptr != 0
        && let Some(view) = unsafe { Retained::<NSView>::from_raw(preview_ptr as *mut NSView) }
    {
        view.removeFromSuperview();
    }
    if metal_ptr != 0 {
        let _ = unsafe { Retained::<CAMetalLayer>::from_raw(metal_ptr as *mut CAMetalLayer) };
    }
}

/// Live preview host presenting the shared [`FrameComposer`] graph onto a
/// `CAMetalLayer` subview underneath the transparent `WKWebView`.
pub struct MacMetalSurfaceHost {
    slot: MacPreviewSlotHandle,
    observer_ptr: usize,
    adapter: wgpu::Adapter,
    surface: ManuallyDrop<wgpu::Surface<'static>>,
    format: wgpu::TextureFormat,
    configured: (u32, u32),
}

impl Drop for MacMetalSurfaceHost {
    fn drop(&mut self) {
        self.slot.invalidate();
        unsafe { ManuallyDrop::drop(&mut self.surface) };
        if self.observer_ptr == 0
            && self.slot.preview_view_ptr == 0
            && self.slot.metal_layer_ptr == 0
        {
            return;
        }
        let raw = Box::into_raw(Box::new((
            self.observer_ptr,
            self.slot.preview_view_ptr,
            self.slot.metal_layer_ptr,
        )))
        .cast::<c_void>();
        if MainThreadMarker::new().is_some() {
            teardown_views_on_main(raw);
        } else {
            unsafe {
                dispatch_async_f(
                    &_dispatch_main_q as *const c_void,
                    raw,
                    teardown_views_on_main,
                )
            };
        }
    }
}

impl MacMetalSurfaceHost {
    /// Installs the layer-hosting child `NSView` (`CAMetalLayer`) under
    /// `ns_window_ptr`'s `WKWebView` and binds a `wgpu` Metal surface.
    ///
    /// # Safety
    /// `ns_window_ptr` must be either `0` (cleanly rejected with `Err`) or a
    /// valid, live `NSWindow *` that outlives this host (or until
    /// [`MacPreviewSlotHandle::invalidate`] is called). Must be called on the
    /// AppKit main thread.
    pub unsafe fn new(ns_window_ptr: usize) -> Result<Self, RenderError> {
        if ns_window_ptr == 0 {
            return Err(RenderError::Window("ns_window pointer is null".into()));
        }
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            RenderError::Window("MacMetalSurfaceHost::new requires main thread".into())
        })?;
        let window: &NSWindow = unsafe { &*(ns_window_ptr as *const NSWindow) };
        let content_view = window
            .contentView()
            .ok_or_else(|| RenderError::Window("NSWindow has no contentView".into()))?;
        let scale = window.backingScaleFactor();

        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));

        let preview_view = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(320.0, 180.0)),
        );
        let metal_layer = CAMetalLayer::new();
        metal_layer.setContentsScale(scale);
        metal_layer.setOpaque(true);

        // Apple layer-hosting rule: setLayer BEFORE setWantsLayer(true).
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let layer_ref: &CALayer = metal_layer.as_ref();
        preview_view.setLayer(Some(layer_ref));
        preview_view.setWantsLayer(true);
        CATransaction::commit();

        let existing = content_view.subviews();
        let first_subview = (existing.count() > 0).then(|| existing.objectAtIndex(0));
        content_view.addSubview_positioned_relativeTo(
            &preview_view,
            NSWindowOrderingMode::Below,
            first_subview.as_deref(),
        );

        let content_ptr = Retained::as_ptr(&content_view) as usize;
        let metal_raw = Retained::as_ptr(&metal_layer) as *mut c_void;

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..Default::default()
        });
        let surface = match unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(metal_raw))
        } {
            Ok(s) => s,
            Err(e) => {
                preview_view.removeFromSuperview();
                return Err(RenderError::Gpu(e.to_string()));
            }
        };
        let adapter = [
            (wgpu::PowerPreference::HighPerformance, false),
            (wgpu::PowerPreference::LowPower, true),
        ]
        .into_iter()
        .find_map(|(power_preference, force_fallback_adapter)| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                compatible_surface: Some(&surface),
                force_fallback_adapter,
            }))
        });
        let Some(adapter) = adapter else {
            drop(surface);
            preview_view.removeFromSuperview();
            return Err(RenderError::NoGpuAdapter);
        };
        let caps = surface.get_capabilities(&adapter);
        let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| caps.formats.first().copied())
        else {
            drop(surface);
            preview_view.removeFromSuperview();
            return Err(RenderError::Gpu(
                "Metal surface reported no supported formats".into(),
            ));
        };

        let slot = MacPreviewSlotHandle::new(
            ns_window_ptr,
            content_ptr,
            Retained::into_raw(preview_view) as usize,
            Retained::into_raw(metal_layer) as usize,
        );
        let observer_ptr = register_window_observer(mtm, window, slot.clone());
        Ok(Self {
            slot,
            observer_ptr,
            adapter,
            surface: ManuallyDrop::new(surface),
            format,
            configured: (0, 0),
        })
    }

    pub fn slot_handle(&self) -> MacPreviewSlotHandle {
        self.slot.clone()
    }

    pub fn build_composer(&self) -> Result<FrameComposer, RenderError> {
        FrameComposer::new_on_adapter(&self.adapter)
    }
}

impl SurfaceHost for MacMetalSurfaceHost {
    fn size(&self) -> (u32, u32) {
        self.slot.phys_size()
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.slot.set_phys_size(width.max(1), height.max(1));
        self.configured = (0, 0);
    }

    fn render_frame(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
    ) -> Result<(), RenderError> {
        let (raw_w, raw_h) = self.size();
        if raw_w < 8 || raw_h < 8 {
            // Slot not laid out yet; avoid hot-spinning the render thread at 100% CPU.
            std::thread::sleep(std::time::Duration::from_millis(16));
            return Ok(());
        }
        let max_dim = composer.device().limits().max_texture_dimension_2d.max(8);
        let (w, h) = (raw_w.min(max_dim), raw_h.min(max_dim));
        if self.configured != (w, h) {
            self.surface.configure(
                composer.device(),
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: self.format,
                    width: w,
                    height: h,
                    present_mode: wgpu::PresentMode::Fifo,
                    alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                    view_formats: Vec::new(),
                    desired_maximum_frame_latency: 2,
                },
            );
            self.configured = (w, h);
        }
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.configured = (0, 0);
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(e) => return Err(RenderError::Gpu(e.to_string())),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        composer.compose_frame(&view, w, h, input, self.format)?;
        frame.present();
        Ok(())
    }

    fn readback_rgba(&mut self) -> Result<Vec<u8>, RenderError> {
        Err(RenderError::Unsupported(
            "live preview hosts do not expose readback; verify pixels offscreen".into(),
        ))
    }
}

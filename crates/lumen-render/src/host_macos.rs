//! Product `SurfaceHost` adapter for macOS live preview (ADR-0002 E5'-Mac):
//! layer-hosting child `NSView` (`CAMetalLayer`) below transparent `WKWebView`,
//! anchored to `window.contentLayoutRect()` with `setLayer` before `setWantsLayer(true)`.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
use objc2_app_kit::{NSColor, NSView, NSWindow, NSWindowOrderingMode};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CAMetalLayer, CATransaction};

use crate::{FrameComposer, FrameInput, RenderError, SurfaceHost};

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
}

extern "C" fn teardown_views_on_main(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let (preview_ptr, metal_ptr) = *unsafe { Box::from_raw(ctx as *mut (usize, usize)) };
    if preview_ptr != 0
        && let Some(view) = unsafe { Retained::<NSView>::from_raw(preview_ptr as *mut NSView) }
    {
        view.removeFromSuperview();
    }
    if metal_ptr != 0 {
        let _ = unsafe { Retained::<CAMetalLayer>::from_raw(metal_ptr as *mut CAMetalLayer) };
    }
}

fn sanitize_f64(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

fn pack_size(w: u32, h: u32) -> u64 {
    (u64::from(w) << 32) | u64::from(h)
}

fn unpack_size(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

/// Maps a DOM slot `(dom_x, dom_y, dom_w, dom_h)` (CSS pt) into AppKit
/// `NSView.frame` `[x, y, w, h]` anchored to `layout_rect`, snapped to physical px.
pub fn dom_slot_to_appkit_rect(
    layout_rect: [f64; 4],
    content_flipped: bool,
    backing_scale: f64,
    dom_x: f64,
    dom_y: f64,
    dom_w: f64,
    dom_h: f64,
) -> ([f64; 4], u32, u32) {
    let scale = if backing_scale.is_finite() && backing_scale > 0.0 {
        backing_scale
    } else {
        1.0
    };
    let (lx, ly, lh) = (
        sanitize_f64(layout_rect[0]),
        sanitize_f64(layout_rect[1]),
        sanitize_f64(layout_rect[3]),
    );
    let (dx, dy) = (sanitize_f64(dom_x), sanitize_f64(dom_y));
    let (dw, dh) = (sanitize_f64(dom_w).max(0.0), sanitize_f64(dom_h).max(0.0));
    let (exp_px, exp_py) = ((dx * scale).round(), (dy * scale).round());
    let exp_pw = (dw * scale).round().clamp(1.0, f64::from(u32::MAX));
    let exp_ph = (dh * scale).round().clamp(1.0, f64::from(u32::MAX));
    let (log_x, log_y_top, log_w, log_h) = (
        lx + exp_px / scale,
        exp_py / scale,
        exp_pw / scale,
        exp_ph / scale,
    );
    let ns_y = if content_flipped {
        ly + log_y_top
    } else {
        (ly + lh) - (log_y_top + log_h)
    };
    ([log_x, ns_y, log_w, log_h], exp_pw as u32, exp_ph as u32)
}

/// Cross-thread handle used by `sync_preview_slot` to reposition the macOS
/// preview subview on the AppKit main thread and publish physical pixel
/// dimensions to the Metal render thread.
#[derive(Clone)]
pub struct MacPreviewSlotHandle {
    ns_window_ptr: usize,
    content_view_ptr: usize,
    preview_view_ptr: usize,
    metal_layer_ptr: usize,
    phys_size: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
}

impl MacPreviewSlotHandle {
    /// Marks the underlying `NSWindow` / `NSView` pointers invalid so any
    /// queued main-thread slot placements become harmless no-ops.
    pub fn invalidate(&self) {
        self.alive.store(false, Ordering::Release);
    }
}

/// Repositions the macOS child `NSView` + `CAMetalLayer` to match a DOM slot.
/// MUST be invoked on the AppKit main thread (e.g. via `app.run_on_main_thread`).
pub fn place_mac_slot_on_main(
    handle: &MacPreviewSlotHandle,
    dom_x: f64,
    dom_y: f64,
    dom_w: f64,
    dom_h: f64,
) -> Result<(u32, u32), RenderError> {
    let _mtm = MainThreadMarker::new()
        .ok_or_else(|| RenderError::Window("place_mac_slot_on_main requires main thread".into()))?;
    if !handle.alive.load(Ordering::Acquire) {
        return Ok((0, 0));
    }
    if !dom_x.is_finite() || !dom_y.is_finite() || !dom_w.is_finite() || !dom_h.is_finite() {
        return Err(RenderError::Window(
            "non-finite DOM preview slot coordinates".into(),
        ));
    }
    if handle.ns_window_ptr == 0 || handle.preview_view_ptr == 0 || handle.metal_layer_ptr == 0 {
        return Err(RenderError::Window("null macOS preview handle".into()));
    }
    let window: &NSWindow = unsafe { &*(handle.ns_window_ptr as *const NSWindow) };
    let content_view: &NSView = unsafe { &*(handle.content_view_ptr as *const NSView) };
    let preview_view: &NSView = unsafe { &*(handle.preview_view_ptr as *const NSView) };
    let metal_layer: &CAMetalLayer = unsafe { &*(handle.metal_layer_ptr as *const CAMetalLayer) };

    let scale = window.backingScaleFactor();
    let flipped = content_view.isFlipped();
    let layout = content_view.convertRect_fromView(window.contentLayoutRect(), None);
    let ([fx, fy, fw, fh], pw, ph) = dom_slot_to_appkit_rect(
        [
            layout.origin.x,
            layout.origin.y,
            layout.size.width,
            layout.size.height,
        ],
        flipped,
        scale,
        dom_x,
        dom_y,
        dom_w,
        dom_h,
    );

    CATransaction::begin();
    CATransaction::setDisableActions(true);
    preview_view.setHidden(false);
    preview_view.setFrame(CGRect::new(CGPoint::new(fx, fy), CGSize::new(fw, fh)));
    metal_layer.setContentsScale(scale);
    let _: () = unsafe {
        msg_send![metal_layer, setDrawableSize: CGSize::new(f64::from(pw), f64::from(ph))]
    };
    CATransaction::commit();

    handle.phys_size.store(pack_size(pw, ph), Ordering::Release);
    Ok((pw, ph))
}

/// Shows or hides the macOS preview `NSView` (`CAMetalLayer`) on the AppKit
/// main thread (used when entering/leaving Home or Settings views).
pub fn set_mac_slot_hidden_on_main(
    handle: &MacPreviewSlotHandle,
    hidden: bool,
) -> Result<(), RenderError> {
    let _mtm = MainThreadMarker::new().ok_or_else(|| {
        RenderError::Window("set_mac_slot_hidden_on_main requires main thread".into())
    })?;
    if !handle.alive.load(Ordering::Acquire) || handle.preview_view_ptr == 0 {
        return Ok(());
    }
    let preview_view: &NSView = unsafe { &*(handle.preview_view_ptr as *const NSView) };
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    preview_view.setHidden(hidden);
    CATransaction::commit();
    Ok(())
}

/// Live preview host presenting the shared [`FrameComposer`] graph onto a
/// `CAMetalLayer` subview underneath the transparent `WKWebView`.
pub struct MacMetalSurfaceHost {
    slot: MacPreviewSlotHandle,
    adapter: wgpu::Adapter,
    surface: ManuallyDrop<wgpu::Surface<'static>>,
    format: wgpu::TextureFormat,
    configured: (u32, u32),
}

impl Drop for MacMetalSurfaceHost {
    fn drop(&mut self) {
        self.slot.invalidate();
        unsafe { ManuallyDrop::drop(&mut self.surface) };
        if self.slot.preview_view_ptr == 0 && self.slot.metal_layer_ptr == 0 {
            return;
        }
        let raw = Box::into_raw(Box::new((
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
    /// Must be called on the AppKit main thread.
    pub fn new(ns_window_ptr: usize) -> Result<Self, RenderError> {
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

        let slot = MacPreviewSlotHandle {
            ns_window_ptr,
            content_view_ptr: content_ptr,
            preview_view_ptr: Retained::into_raw(preview_view) as usize,
            metal_layer_ptr: Retained::into_raw(metal_layer) as usize,
            phys_size: Arc::new(AtomicU64::new(0)),
            alive: Arc::new(AtomicBool::new(true)),
        };
        Ok(Self {
            slot,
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
        unpack_size(self.slot.phys_size.load(Ordering::Acquire))
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.slot
            .phys_size
            .store(pack_size(width.max(1), height.max(1)), Ordering::Release);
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

//! Thread-safe handle and main-thread geometry/visibility mutators for the
//! macOS `CAMetalLayer` preview subview (split from `host_macos.rs` so both
//! files stay well under 400 lines).

#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSView, NSWindow};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CAMetalLayer, CATransaction};

use crate::RenderError;
use crate::host_macos_rect::{dom_slot_to_appkit_rect, pack_size, unpack_size};

/// Cross-thread handle used by `sync_preview_slot` to reposition the macOS
/// preview subview on the AppKit main thread and publish physical pixel
/// dimensions to the Metal render thread.
#[derive(Clone)]
pub struct MacPreviewSlotHandle {
    pub(crate) ns_window_ptr: usize,
    pub(crate) content_view_ptr: usize,
    pub(crate) preview_view_ptr: usize,
    pub(crate) metal_layer_ptr: usize,
    pub(crate) phys_size: Arc<AtomicU64>,
    pub(crate) alive: Arc<AtomicBool>,
    pub(crate) hidden: Arc<AtomicBool>,
    pub(crate) last_dom_slot: Arc<Mutex<Option<[f64; 4]>>>,
}

impl MacPreviewSlotHandle {
    pub(crate) fn new(
        ns_window_ptr: usize,
        content_view_ptr: usize,
        preview_view_ptr: usize,
        metal_layer_ptr: usize,
    ) -> Self {
        Self {
            ns_window_ptr,
            content_view_ptr,
            preview_view_ptr,
            metal_layer_ptr,
            phys_size: Arc::new(AtomicU64::new(0)),
            alive: Arc::new(AtomicBool::new(true)),
            hidden: Arc::new(AtomicBool::new(false)),
            last_dom_slot: Arc::new(Mutex::new(None)),
        }
    }

    /// Marks the underlying `NSWindow` / `NSView` pointers invalid so any
    /// queued main-thread slot placements become harmless no-ops.
    pub fn invalidate(&self) {
        self.alive.store(false, Ordering::Release);
    }

    /// Returns whether the preview slot is currently marked hidden.
    pub fn is_hidden(&self) -> bool {
        self.hidden.load(Ordering::Acquire)
    }

    /// Stores the last placed DOM rectangle without touching AppKit views.
    pub fn record_dom_slot(&self, rect: [f64; 4]) {
        if let Ok(mut g) = self.last_dom_slot.lock() {
            *g = Some(rect);
        }
    }

    /// Current physical pixel dimensions published to the Metal render thread.
    pub fn phys_size(&self) -> (u32, u32) {
        unpack_size(self.phys_size.load(Ordering::Acquire))
    }

    pub(crate) fn set_phys_size(&self, w: u32, h: u32) {
        self.phys_size.store(pack_size(w, h), Ordering::Release);
    }
}

/// Repositions the macOS child `NSView` + `CAMetalLayer` to match a DOM slot
/// without changing visibility (hide state is strictly controlled by
/// [`set_mac_slot_hidden_on_main`]).
///
/// # Safety
/// Must be called on the AppKit main thread while the `NSWindow` passed to
/// `MacMetalSurfaceHost::new` is still alive (or after [`MacPreviewSlotHandle::invalidate`]).
pub unsafe fn place_mac_slot_on_main(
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
    handle.record_dom_slot([dom_x, dom_y, dom_w, dom_h]);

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
    preview_view.setFrame(CGRect::new(CGPoint::new(fx, fy), CGSize::new(fw, fh)));
    metal_layer.setContentsScale(scale);
    let _: () = unsafe {
        msg_send![metal_layer, setDrawableSize: CGSize::new(f64::from(pw), f64::from(ph))]
    };
    CATransaction::commit();

    handle.set_phys_size(pw, ph);
    Ok((pw, ph))
}

/// Re-applies the last recorded DOM slot rectangle at the window's current
/// `backingScaleFactor` (invoked after moving across displays).
///
/// # Safety
/// Same requirements as [`place_mac_slot_on_main`].
pub unsafe fn reapply_mac_slot_on_main(
    handle: &MacPreviewSlotHandle,
) -> Result<(u32, u32), RenderError> {
    let rect = handle.last_dom_slot.lock().ok().and_then(|g| *g);
    let Some([x, y, w, h]) = rect else {
        return Ok((0, 0));
    };
    unsafe { place_mac_slot_on_main(handle, x, y, w, h) }
}

/// Shows or hides the macOS preview `NSView` (`CAMetalLayer`) on the AppKit
/// main thread (used when entering/leaving Home or Settings views).
///
/// # Safety
/// Same lifetime and main-thread requirements as [`place_mac_slot_on_main`].
pub unsafe fn set_mac_slot_hidden_on_main(
    handle: &MacPreviewSlotHandle,
    hidden: bool,
) -> Result<(), RenderError> {
    let _mtm = MainThreadMarker::new().ok_or_else(|| {
        RenderError::Window("set_mac_slot_hidden_on_main requires main thread".into())
    })?;
    handle.hidden.store(hidden, Ordering::Release);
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

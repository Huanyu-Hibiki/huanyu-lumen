use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
use objc2_app_kit::{NSColor, NSView, NSWindow, NSWindowOrderingMode};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CAMetalLayer, CATransaction};
use serde::Serialize;
use std::ffi::c_void;

#[derive(Debug, Clone, Serialize)]
pub struct HostInspection {
    pub window_number: isize,
    pub window_opaque: bool,
    pub content_view_class: String,
    pub content_view_flipped: bool,
    pub backing_scale_factor: f64,
    pub subview_classes_after_insert: Vec<String>,
    pub hosted_layer_class: String,
    pub preview_is_below_webview: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotReadback {
    pub dom_logical: [f64; 4],
    pub dom_dpr: f64,
    pub native_backing_scale: f64,
    pub content_bounds_logical: [f64; 2],
    pub nsview_frame_top_left_logical: [f64; 4],
    pub metal_layer_frame_top_left_logical: [f64; 4],
    pub nsview_frame_physical: [f64; 4],
    pub metal_layer_frame_physical: [f64; 4],
    pub expected_physical: [f64; 4],
    pub delta_physical_px: [f64; 4],
    pub layer_delta_physical_px: [f64; 4],
    pub max_abs_delta_px: f64,
    pub layer_max_abs_delta_px: f64,
    pub metal_drawable_size: [f64; 2],
}

/// Raw pointers to main-thread-owned AppKit/QuartzCore objects.
/// All AppKit/CALayer mutations MUST be dispatched onto the main thread.
pub struct MacPreviewHostHandles {
    pub ns_window_ptr: usize,
    pub content_view_ptr: usize,
    pub preview_view_ptr: usize,
    pub metal_layer_ptr: usize,
    pub window_number: isize,
}

fn objc_class_name(obj: &AnyObject) -> String {
    obj.class().name().to_string_lossy().into_owned()
}

/// Must be called on the macOS main thread.
/// Creates a layer-hosting child `NSView` backed by `CAMetalLayer` and inserts it
/// into `contentView` *below* `WKWebView` so transparent DOM regions reveal the Metal surface.
pub unsafe fn install_preview_subview(
    ns_window_ptr: *mut c_void,
) -> Result<(MacPreviewHostHandles, HostInspection), String> {
    let mtm = MainThreadMarker::new().ok_or("install_preview_subview must run on main thread")?;
    if ns_window_ptr.is_null() {
        return Err("ns_window pointer is null".into());
    }
    let window: &NSWindow = unsafe { &*(ns_window_ptr as *const NSWindow) };
    let content_view = window
        .contentView()
        .ok_or("NSWindow has no contentView")?;

    let scale = window.backingScaleFactor();
    let window_number = window.windowNumber();
    let window_opaque = window.isOpaque();
    let content_flipped = content_view.isFlipped();
    let content_class = objc_class_name(unsafe { &*(Retained::as_ptr(&content_view) as *const AnyObject) });

    // Ensure window background is clear (Tauri transparent:true normally already sets this).
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));

    // Create child NSView + CAMetalLayer (Apple rule: setLayer BEFORE setWantsLayer(true) -> layer-hosting view).
    let init_frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(320.0, 180.0));
    let preview_view = NSView::initWithFrame(NSView::alloc(mtm), init_frame);
    let metal_layer = CAMetalLayer::new();
    metal_layer.setContentsScale(scale);
    metal_layer.setOpaque(true);
    // Disable implicit CoreAnimation 250ms animations on frame/bounds updates.
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let layer_ref: &CALayer = metal_layer.as_ref();
    preview_view.setLayer(Some(layer_ref));
    preview_view.setWantsLayer(true);
    CATransaction::commit();

    // Insert below the first existing subview (which is WryWebView / WKWebView).
    let existing = content_view.subviews();
    let first_subview = if existing.count() > 0 {
        Some(existing.objectAtIndex(0))
    } else {
        None
    };
    content_view.addSubview_positioned_relativeTo(
        &preview_view,
        NSWindowOrderingMode::Below,
        first_subview.as_deref(),
    );

    let after = content_view.subviews();
    let mut subview_classes = Vec::new();
    let mut preview_idx = None;
    let mut webview_idx = None;
    let preview_raw = Retained::as_ptr(&preview_view) as usize;
    for i in 0..after.count() {
        let sv = after.objectAtIndex(i);
        let ptr = Retained::as_ptr(&sv) as usize;
        let cls = objc_class_name(unsafe { &*(ptr as *const AnyObject) });
        if ptr == preview_raw {
            preview_idx = Some(i);
        }
        if cls.contains("WebView") {
            webview_idx = Some(i);
        }
        subview_classes.push(cls);
    }

    let hosted_layer_class = preview_view
        .layer()
        .map(|l| objc_class_name(unsafe { &*(Retained::as_ptr(&l) as *const AnyObject) }))
        .unwrap_or_else(|| "<none>".into());

    let preview_is_below_webview = match (preview_idx, webview_idx) {
        (Some(p), Some(w)) => p < w,
        _ => false,
    };

    // Retain metal_layer and preview_view for the lifetime of the prototype process.
    let preview_ptr = Retained::into_raw(preview_view) as usize;
    let metal_ptr = Retained::into_raw(metal_layer) as usize;
    let content_ptr = Retained::as_ptr(&content_view) as usize;

    let handles = MacPreviewHostHandles {
        ns_window_ptr: ns_window_ptr as usize,
        content_view_ptr: content_ptr,
        preview_view_ptr: preview_ptr,
        metal_layer_ptr: metal_ptr,
        window_number,
    };
    let inspection = HostInspection {
        window_number,
        window_opaque,
        content_view_class: content_class,
        content_view_flipped: content_flipped,
        backing_scale_factor: scale,
        subview_classes_after_insert: subview_classes,
        hosted_layer_class,
        preview_is_below_webview,
    };
    Ok((handles, inspection))
}

/// Must be called on the macOS main thread.
/// Repositions the preview NSView + CAMetalLayer to match DOM `getBoundingClientRect()`,
/// disables CoreAnimation implicit actions, and reads back the actual native geometry.
pub unsafe fn place_preview_slot_on_main(
    handles: &MacPreviewHostHandles,
    dom_x: f64,
    dom_y: f64,
    dom_w: f64,
    dom_h: f64,
    dom_dpr: f64,
) -> Result<(u32, u32, SlotReadback), String> {
    let _mtm = MainThreadMarker::new().ok_or("place_preview_slot must run on main thread")?;
    let window: &NSWindow = unsafe { &*(handles.ns_window_ptr as *const NSWindow) };
    let content_view: &NSView = unsafe { &*(handles.content_view_ptr as *const NSView) };
    let preview_view: &NSView = unsafe { &*(handles.preview_view_ptr as *const NSView) };
    let metal_layer: &CAMetalLayer = unsafe { &*(handles.metal_layer_ptr as *const CAMetalLayer) };

    let scale = window.backingScaleFactor();
    let cb = content_view.bounds();
    let content_w = cb.size.width;
    let content_h = cb.size.height;
    let flipped = content_view.isFlipped();
    // CRITICAL macOS discovery:
    // Under Tauri 2 transparent windows, both contentView.bounds and WKWebView.frame span
    // the full window height (including the titlebar, 32pt on macOS 26), whereas WKWebView's
    // CSS viewport (0, 0 .. innerWidth, innerHeight) is inset to `window.contentLayoutRect()`!
    let layout_rect = window.contentLayoutRect();
    let dom_origin_in_content = content_view.convertRect_fromView(layout_rect, None);
    let (dom_x0, dom_y0, dom_w0, dom_h0) = (
        dom_origin_in_content.origin.x,
        dom_origin_in_content.origin.y,
        dom_origin_in_content.size.width,
        dom_origin_in_content.size.height,
    );
    eprintln!(
        "GEO_DEBUG content_bounds=({:.2},{:.2},{:.2},{:.2}) contentLayoutRect=({:.2},{:.2},{:.2},{:.2}) flipped={} scale={} dom=({:.2},{:.2},{:.2},{:.2})",
        cb.origin.x, cb.origin.y, content_w, content_h, dom_x0, dom_y0, dom_w0, dom_h0, flipped, scale, dom_x, dom_y, dom_w, dom_h
    );

    // Snap logical rect to exact physical pixel boundaries relative to contentLayoutRect's top-left corner.
    let exp_px = (dom_x * scale).round();
    let exp_py = (dom_y * scale).round();
    let exp_pw = (dom_w * scale).round().max(1.0);
    let exp_ph = (dom_h * scale).round().max(1.0);

    let log_x = dom_x0 + exp_px / scale;
    let log_y_top = exp_py / scale;
    let log_w = exp_pw / scale;
    let log_h = exp_ph / scale;

    let ns_y = if flipped {
        dom_y0 + log_y_top
    } else {
        (dom_y0 + dom_h0) - (log_y_top + log_h)
    };
    let target_frame = CGRect::new(CGPoint::new(log_x, ns_y), CGSize::new(log_w, log_h));

    CATransaction::begin();
    CATransaction::setDisableActions(true);
    preview_view.setFrame(target_frame);
    metal_layer.setContentsScale(scale);
    // CRITICAL macOS layer-hosting rule:
    // preview_view.setFrame(target_frame) owns metal_layer.frame in content_view's layer space.
    // NEVER call layer.setFrame(0, 0, w, h) — that moves the root layer to content_view's origin (0,0)!
    let layer_ref: &CALayer = metal_layer.as_ref();
    let _: () = unsafe { msg_send![metal_layer, setDrawableSize: CGSize::new(exp_pw, exp_ph)] };
    CATransaction::commit();

    // Read back BOTH actual NSView.frame AND actual CAMetalLayer.frame relative to contentLayoutRect.
    let actual_frame = preview_view.frame();
    let actual_top_y = if flipped {
        actual_frame.origin.y - dom_y0
    } else {
        (dom_y0 + dom_h0) - (actual_frame.origin.y + actual_frame.size.height)
    };
    let actual_phys = [
        (actual_frame.origin.x - dom_x0) * scale,
        actual_top_y * scale,
        actual_frame.size.width * scale,
        actual_frame.size.height * scale,
    ];

    let layer_frame = layer_ref.frame();
    let layer_top_y = if flipped {
        layer_frame.origin.y - dom_y0
    } else {
        (dom_y0 + dom_h0) - (layer_frame.origin.y + layer_frame.size.height)
    };
    let layer_phys = [
        (layer_frame.origin.x - dom_x0) * scale,
        layer_top_y * scale,
        layer_frame.size.width * scale,
        layer_frame.size.height * scale,
    ];

    let expected_phys = [
        dom_x * dom_dpr,
        dom_y * dom_dpr,
        dom_w * dom_dpr,
        dom_h * dom_dpr,
    ];
    let delta = [
        actual_phys[0] - expected_phys[0],
        actual_phys[1] - expected_phys[1],
        actual_phys[2] - expected_phys[2],
        actual_phys[3] - expected_phys[3],
    ];
    let layer_delta = [
        layer_phys[0] - expected_phys[0],
        layer_phys[1] - expected_phys[1],
        layer_phys[2] - expected_phys[2],
        layer_phys[3] - expected_phys[3],
    ];
    let max_abs_delta_px = delta.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let layer_max_abs_delta_px = layer_delta.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let drawable: CGSize = unsafe { msg_send![metal_layer, drawableSize] };

    let readback = SlotReadback {
        dom_logical: [dom_x, dom_y, dom_w, dom_h],
        dom_dpr,
        native_backing_scale: scale,
        content_bounds_logical: [content_w, content_h],
        nsview_frame_top_left_logical: [
            actual_frame.origin.x,
            actual_top_y,
            actual_frame.size.width,
            actual_frame.size.height,
        ],
        metal_layer_frame_top_left_logical: [
            layer_frame.origin.x,
            layer_top_y,
            layer_frame.size.width,
            layer_frame.size.height,
        ],
        nsview_frame_physical: actual_phys,
        metal_layer_frame_physical: layer_phys,
        expected_physical: expected_phys,
        delta_physical_px: delta,
        layer_delta_physical_px: layer_delta,
        max_abs_delta_px,
        layer_max_abs_delta_px,
        metal_drawable_size: [drawable.width, drawable.height],
    };

    Ok((exp_pw as u32, exp_ph as u32, readback))
}

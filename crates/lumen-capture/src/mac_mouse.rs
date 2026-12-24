//! macOS 60 Hz input tracking (ADR-0008): strict `DispatchSourceTimer` +
//! `NSEvent` button/monitor edges + 10 Hz metadata-only cursor polling,
//! emitting identical [`TelemetryEvent`] rows on the shared monotonic clock.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::telemetry::{ScreenMap, TelemetryEvent};

type MouseEventCb =
    extern "C" fn(ctx: *mut c_void, kind: i32, button: i32, px: i32, py: i32, ticks: u64);

unsafe extern "C" {
    fn lumen_mac_primary_display_info(
        out_x: *mut i32,
        out_y: *mut i32,
        out_phys_w: *mut i32,
        out_phys_h: *mut i32,
        out_logical_w: *mut f64,
        out_logical_h: *mut f64,
        out_scale_x: *mut f64,
        out_scale_y: *mut f64,
    ) -> i32;
    fn lumen_mac_foreground_window(
        out_wid: *mut i64,
        name_buf: *mut c_char,
        name_cap: usize,
    ) -> i32;
    fn lumen_mac_mouse_start(cb: MouseEventCb, ctx: *mut c_void) -> *mut c_void;
    fn lumen_mac_mouse_stop(handle: *mut c_void);
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayMetrics {
    pub(crate) map: ScreenMap,
    pub(crate) scale_x: f64,
    pub(crate) scale_y: f64,
}

pub(crate) fn primary_display_metrics() -> Result<DisplayMetrics, CaptureError> {
    let (mut x, mut y, mut pw, mut ph) = (0_i32, 0_i32, 0_i32, 0_i32);
    let (mut lw, mut lh, mut sx, mut sy) = (0.0_f64, 0.0_f64, 1.0_f64, 1.0_f64);
    let rc = unsafe {
        lumen_mac_primary_display_info(
            &mut x, &mut y, &mut pw, &mut ph, &mut lw, &mut lh, &mut sx, &mut sy,
        )
    };
    if rc != 0 || pw <= 0 || ph <= 0 {
        return Err(CaptureError::Os(
            "failed to query primary display metrics".into(),
        ));
    }
    Ok(DisplayMetrics {
        map: ScreenMap::new(x, y, pw, ph),
        scale_x: sx.max(0.1),
        scale_y: sy.max(0.1),
    })
}

/// Primary monitor physical-pixel rectangle (default capture source).
pub fn primary_monitor_map() -> Result<ScreenMap, CaptureError> {
    Ok(primary_display_metrics()?.map)
}

/// Frontmost normal window ID and `"owner:title"` label for L3 cut detection.
pub fn foreground_window_info() -> Option<(isize, String)> {
    let mut wid = 0_i64;
    let mut buf = [0 as c_char; 256];
    let ok = unsafe { lumen_mac_foreground_window(&mut wid, buf.as_mut_ptr(), buf.len()) };
    if ok == 0 || wid == 0 {
        return None;
    }
    let name = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Some((wid as isize, name))
}

struct TrackerCtx {
    clock: QpcClock,
    origin: QpcOrigin,
    map: ScreenMap,
    sink: Sender<TelemetryEvent>,
    moves_recorded: Arc<AtomicU64>,
}

extern "C" fn on_mouse_event(
    ctx: *mut c_void,
    kind: i32,
    button: i32,
    px: i32,
    py: i32,
    ticks: u64,
) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` lives until after `lumen_mac_mouse_stop` returns.
    let shared = unsafe { &*(ctx as *const TrackerCtx) };
    // Ignore button clicks on secondary monitors outside the captured primary display
    // so clamping never fabricates border clicks / bogus zoom cues on the primary edge.
    let inside_primary = px >= shared.map.x
        && px < shared.map.x.saturating_add(shared.map.width)
        && py >= shared.map.y
        && py < shared.map.y.saturating_add(shared.map.height);
    if (kind == 1 || kind == 2) && !inside_primary {
        return;
    }
    let t_us = shared.clock.ticks_since_us(&shared.origin, ticks).max(0);
    let (u, v) = shared.map.normalize(px, py);
    let ev = match kind {
        0 => {
            shared.moves_recorded.fetch_add(1, Ordering::Relaxed);
            TelemetryEvent::Move { t_us, u, v }
        }
        1 => TelemetryEvent::Down {
            t_us,
            button: button_name(button).into(),
            u,
            v,
        },
        2 => TelemetryEvent::Up {
            t_us,
            button: button_name(button).into(),
            u,
            v,
        },
        _ => return,
    };
    let _ = shared.sink.send(ev);
}

fn button_name(button: i32) -> &'static str {
    match button {
        1 => "right",
        2 => "middle",
        _ => "left",
    }
}

pub struct MouseTrackerHandle {
    handle: *mut c_void,
    ctx_ptr: *mut TrackerCtx,
    moves_mirror: Arc<AtomicU64>,
}

// SAFETY: Objective-C handle is stopped strictly via `dispatch_sync` on its serial queue.
unsafe impl Send for MouseTrackerHandle {}

impl MouseTrackerHandle {
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if !self.handle.is_null() {
            unsafe { lumen_mac_mouse_stop(self.handle) };
            self.handle = std::ptr::null_mut();
        }
        if !self.ctx_ptr.is_null() {
            // SAFETY: `lumen_mac_mouse_stop` drained the timer queue and cleared `_cb`.
            unsafe { drop(Box::from_raw(self.ctx_ptr)) };
            self.ctx_ptr = std::ptr::null_mut();
        }
    }

    pub fn move_count(&self) -> u64 {
        self.moves_mirror.load(Ordering::Relaxed)
    }
}

impl Drop for MouseTrackerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct MouseTracker;

impl MouseTracker {
    pub fn start(
        clock: QpcClock,
        origin: QpcOrigin,
        map: ScreenMap,
        sink: Sender<TelemetryEvent>,
    ) -> Result<MouseTrackerHandle, CaptureError> {
        let moves_mirror = Arc::new(AtomicU64::new(0));
        let ctx_ptr = Box::into_raw(Box::new(TrackerCtx {
            clock,
            origin,
            map,
            sink,
            moves_recorded: Arc::clone(&moves_mirror),
        }));
        let handle = unsafe { lumen_mac_mouse_start(on_mouse_event, ctx_ptr.cast::<c_void>()) };
        if handle.is_null() {
            unsafe { drop(Box::from_raw(ctx_ptr)) };
            return Err(CaptureError::Os(
                "failed to start macOS NSEvent tracker".into(),
            ));
        }
        Ok(MouseTrackerHandle {
            handle,
            ctx_ptr,
            moves_mirror,
        })
    }
}

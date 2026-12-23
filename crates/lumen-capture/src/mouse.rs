//! `WH_MOUSE_LL` input tracking (M3-1 slice 1): a dedicated thread installs the
//! low-level hook and pumps messages; the callback normalizes pointer pixels
//! through the capture [`ScreenMap`] and emits [`TelemetryEvent`]s at ≤60 Hz.
//!
//! Hook discipline (architecture §8): the callback never blocks — it only
//! enqueues to an unbounded channel and forwards to the next hook. Hook
//! callbacks run on the thread that installed the hook, so the per-thread
//! state pointer below is data-race free without any global.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP,
};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::telemetry::{ScreenMap, TelemetryEvent};

/// Pointer motion is capped at 60 Hz to match the sample telemetry cadence.
const MOVE_PERIOD_US: i64 = 1_000_000 / 60;

/// Hook-side state; lives only on the worker thread that installed the hook.
struct HookState {
    clock: QpcClock,
    origin: QpcOrigin,
    map: ScreenMap,
    sink: Sender<TelemetryEvent>,
    moves_recorded: std::sync::atomic::AtomicU64,
    /// Interior mutability: the hook proc sees `&self` and this thread is the
    /// only writer.
    last_move_us: std::cell::Cell<i64>,
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

/// Installed low-level mouse tracker. Drop (or [`MouseTrackerHandle::stop`])
/// uninstalls the hook and joins the worker.
pub struct MouseTrackerHandle {
    worker_thread_id: u32,
    join: Option<JoinHandle<()>>,
    /// Mirrors the worker's move counter for tests (the callback's atomic).
    moves_mirror: Arc<std::sync::atomic::AtomicU64>,
}

pub struct MouseTracker;

impl MouseTracker {
    /// Installs the hook on a worker thread and starts streaming events.
    /// `origin` fixes the `t_us` base (recording start).
    pub fn start(
        clock: QpcClock,
        origin: QpcOrigin,
        map: ScreenMap,
        sink: Sender<TelemetryEvent>,
    ) -> Result<MouseTrackerHandle, CaptureError> {
        let moves_mirror = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let thread_mirror = Arc::clone(&moves_mirror);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();

        let join = std::thread::spawn(move || {
            let state = HookState {
                clock,
                origin,
                map,
                sink,
                moves_recorded: std::sync::atomic::AtomicU64::new(0),
                last_move_us: std::cell::Cell::new(-MOVE_PERIOD_US),
            };
            HOOK_STATE.with(|cell| *cell.borrow_mut() = Some(state));

            // SAFETY: SetWindowsHookExW installs the low-level hook; the proc
            // is a plain function pointer (see `mouse_hook_proc`).
            let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0) };
            let hook = match hook {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("SetWindowsHookExW: {e}")));
                    HOOK_STATE.with(|cell| *cell.borrow_mut() = None);
                    return;
                }
            };
            // Force thread message queue creation before signaling ready so an
            // immediate `PostThreadMessageW(WM_QUIT)` can never be dropped.
            let mut init_msg = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut init_msg, None, 0, 0, PM_NOREMOVE);
            }
            // SAFETY: GetCurrentThreadId is a plain syscall.
            let tid = unsafe { GetCurrentThreadId() };
            let _ = ready_tx.send(Ok(tid));

            let pump_result = run_message_pump(hook);
            // Mirror the counter so the handle stays queryable after stop.
            HOOK_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().take() {
                    thread_mirror.store(
                        state
                            .moves_recorded
                            .load(std::sync::atomic::Ordering::Relaxed),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
            });
            if let Err(e) = pump_result {
                eprintln!("[lumen-capture] mouse tracker pump error: {e}");
            }
        });

        let worker_thread_id = ready_rx
            .recv()
            .map_err(|_| CaptureError::Os("mouse tracker thread died before ready".into()))?
            .map_err(CaptureError::Os)?;

        Ok(MouseTrackerHandle {
            worker_thread_id,
            join: Some(join),
            moves_mirror,
        })
    }
}

impl MouseTrackerHandle {
    /// Uninstalls the hook and joins the worker. Idempotent via drop.
    pub fn stop(mut self) {
        self.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    fn shutdown(&mut self) {
        // SAFETY: PostThreadMessageW(WM_QUIT) ends the worker's message pump.
        unsafe {
            let _ = PostThreadMessageW(self.worker_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }

    /// Pointer moves recorded so far (test seam: proves the callback ran).
    pub fn move_count(&self) -> u64 {
        self.moves_mirror.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for MouseTrackerHandle {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// SAFETY (hook proc): runs on the installing thread for every mouse input
/// system-wide. Reads the thread-local state, enqueues without blocking and
/// always forwards to the next hook.
unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    HOOK_STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            if code == HC_ACTION as i32 {
                state.handle(wparam, lparam);
            }
        }
    });
    // SAFETY: forwarding to the next hook is the hook contract.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

impl HookState {
    fn handle(&self, wparam: WPARAM, lparam: LPARAM) {
        // SAFETY: lparam points to an MSLLHOOKSTRUCT for WH_MOUSE_LL actions.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let (u, v) = self.map.normalize(info.pt.x, info.pt.y);
        let w = wparam.0 as u32;
        match w {
            WM_MOUSEMOVE => {
                let now = self.clock.since_us(&self.origin);
                if now - self.last_move_us.get() >= MOVE_PERIOD_US {
                    self.moves_recorded
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.emit(TelemetryEvent::Move { t_us: now, u, v });
                    // Only advance the throttle once the event is out.
                    self.last_move_us.set(now);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                self.emit(TelemetryEvent::Down {
                    t_us: self.clock.since_us(&self.origin),
                    button: button_name(w).into(),
                    u,
                    v,
                });
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                self.emit(TelemetryEvent::Up {
                    t_us: self.clock.since_us(&self.origin),
                    button: button_name(w).into(),
                    u,
                    v,
                });
            }
            _ => {}
        }
    }

    fn emit(&self, event: TelemetryEvent) {
        // If the consumer is gone (recorder torn down), drop silently — the
        // hook must never slow the system down.
        let _ = self.sink.send(event);
    }
}

fn button_name(w: u32) -> &'static str {
    match w {
        WM_RBUTTONDOWN | WM_RBUTTONUP => "right",
        WM_MBUTTONDOWN | WM_MBUTTONUP => "middle",
        _ => "left",
    }
}

fn run_message_pump(hook: HHOOK) -> Result<(), String> {
    let mut msg = Default::default();
    // SAFETY: standard GetMessageW pump; WM_QUIT makes it return FALSE.
    loop {
        // SAFETY: GetMessageW with a valid MSG pointer.
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
    }
    // SAFETY: no callbacks can be in flight once the hook is unhooked.
    unsafe {
        UnhookWindowsHookEx(hook).map_err(|e| format!("UnhookWindowsHookEx: {e}"))?;
    }
    Ok(())
}

/// The primary monitor's physical rect — the default capture source for v0.1.
pub fn primary_monitor_map() -> Result<ScreenMap, CaptureError> {
    // SAFETY: MonitorFromPoint with an arbitrary point and GetMonitorInfoW on
    // its handle are plain syscalls with initialized outputs.
    unsafe {
        let monitor = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err(CaptureError::Os("GetMonitorInfoW failed".into()));
        }
        Ok(ScreenMap::new(
            info.rcMonitor.left,
            info.rcMonitor.top,
            info.rcMonitor.right - info.rcMonitor.left,
            info.rcMonitor.bottom - info.rcMonitor.top,
        ))
    }
}

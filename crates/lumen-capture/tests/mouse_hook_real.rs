//! Real-machine contract for the low-level mouse hook (M3-1 slice 1): the
//! tracker must receive a synthetic click delivered with `SendInput` as a
//! down/up pair with normalized coordinates, and cleanly uninstall. The
//! cursor position is restored afterwards.

#![cfg(windows)]

use std::sync::mpsc;

use lumen_capture::{MouseTracker, QpcClock};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// Virtual-screen absolute coordinates are 0..65535 across the primary screen.
fn to_absolute(px: i32, py: i32) -> (i32, i32) {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    ((px * 65535) / w, (py * 65535) / h)
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, x_abs: i32, y_abs: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x_abs,
                dy: y_abs,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // SAFETY: one-element SendInput array.
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "SendInput accepted the event");
}

#[test]
fn hook_receives_a_synthetic_click_as_down_up_pair_and_uninstalls_cleanly() {
    if std::env::var("CI").is_ok() {
        eprintln!("[skip] interactive SendInput desktop unavailable on headless CI runner");
        return;
    }
    // Where the cursor is now, so we can put it back (the user's desktop is live).
    let mut origin = POINT::default();
    let cursor = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut origin) };
    if cursor.is_err() {
        // ERROR_ACCESS_DENIED means a secure desktop / locked session is
        // active: input synthesis is impossible, but that is an environment
        // condition, not a product defect. Unit tests cover the rest.
        eprintln!("[skip] interactive desktop unavailable (GetCursorPos denied)");
        return;
    }

    let map = lumen_capture::primary_monitor_map().expect("primary monitor");
    let clock = QpcClock::new();
    let origin_ts = clock.recording_origin();
    let (tx, rx) = mpsc::channel::<lumen_capture::TelemetryEvent>();
    let tracker = MouseTracker::start(clock, origin_ts, map, tx).expect("hook installed");

    // Click at the exact screen center.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (cx, cy) = (w / 2, h / 2);
    let (ax, ay) = to_absolute(cx, cy);
    send_mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, ax, ay);
    send_mouse(MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_ABSOLUTE, ax, ay);
    send_mouse(MOUSEEVENTF_LEFTUP | MOUSEEVENTF_ABSOLUTE, ax, ay);

    // The hook is a system-wide callback: give it a generous window.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut down = None;
    let mut up = None;
    while (down.is_none() || up.is_none()) && std::time::Instant::now() < deadline {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(e @ lumen_capture::TelemetryEvent::Down { .. }) if down.is_none() => down = Some(e),
            Ok(e @ lumen_capture::TelemetryEvent::Up { .. }) if up.is_none() => up = Some(e),
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => panic!("tracker channel: {e}"),
        }
    }

    tracker.stop();

    let lumen_capture::TelemetryEvent::Down { button, u, v, .. } =
        down.expect("down event received")
    else {
        unreachable!();
    };
    let lumen_capture::TelemetryEvent::Up {
        u: up_u, v: up_v, ..
    } = up.expect("up event received")
    else {
        unreachable!();
    };
    assert_eq!(button, "left");
    // The click happened at the screen center: within 5% of 0.5.
    assert!(
        (u - 0.5).abs() < 0.05 && (v - 0.5).abs() < 0.05,
        "u={u} v={v}"
    );
    assert!(
        (up_u - u).abs() < 0.01 && (up_v - v).abs() < 0.01,
        "up matches down"
    );

    // Restore the user's cursor.
    send_mouse(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        origin.x * 65535 / w.max(1),
        origin.y * 65535 / h.max(1),
    );
}

#[test]
fn rapid_start_and_immediate_stop_never_deadlocks() {
    let map = lumen_capture::primary_monitor_map().expect("primary monitor");
    let clock = QpcClock::new();
    for _ in 0..10 {
        let origin_ts = clock.recording_origin();
        let (tx, _rx) = mpsc::channel::<lumen_capture::TelemetryEvent>();
        let tracker = MouseTracker::start(clock, origin_ts, map, tx).expect("hook");
        tracker.stop();
    }
}

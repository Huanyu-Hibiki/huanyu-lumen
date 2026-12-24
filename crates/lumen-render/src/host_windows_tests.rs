use super::*;
use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, WS_POPUP};

struct OwnedHwnd(HWND);
impl Drop for OwnedHwnd {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn has_visible_style(hwnd: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    (style & WS_VISIBLE.0) != 0
}

#[test]
fn place_child_slot_updates_geometry_without_revealing_hidden_slot() {
    let parent = unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        let hinstance = HINSTANCE(instance.0);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(child_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("LumenTestParentHost"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        OwnedHwnd(
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LumenTestParentHost"),
                None,
                WS_POPUP,
                0,
                0,
                800,
                600,
                None,
                None,
                Some(hinstance),
                None,
            )
            .expect("create parent hwnd"),
        )
    };
    let child = OwnedHwnd(create_child(parent.0, 160, 90).expect("create child hwnd"));
    let child_raw = child.0.0 as isize;

    // Explicit hide (matches Home/Settings/project_close).
    set_child_slot_visible(child_raw, false);
    assert!(
        !has_visible_style(child.0),
        "child must lose WS_VISIBLE when hidden"
    );

    // Geometry placement while hidden must NOT re-show the native HWND.
    place_child_slot(child_raw, 24.0, 32.0, 320.0, 180.0, 1.5).expect("place_child_slot");
    assert!(
        !has_visible_style(child.0),
        "place_child_slot must not reveal a hidden child slot"
    );
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(child.0, &mut rc);
    }
    assert_eq!((rc.right - rc.left, rc.bottom - rc.top), (480, 270));

    // Explicit show restores WS_VISIBLE.
    set_child_slot_visible(child_raw, true);
    assert!(
        has_visible_style(child.0),
        "set_child_slot_visible(true) must restore WS_VISIBLE"
    );
}

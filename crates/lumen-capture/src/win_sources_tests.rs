use super::*;

#[test]
fn parses_windows_display_device_numbers_and_allocates_unique_ids() {
    assert_eq!(parse_device_display_id(r"\\.\DISPLAY1"), Some(1));
    assert_eq!(parse_device_display_id(r"\\.\DISPLAY12"), Some(12));
    assert_eq!(parse_device_display_id(r"\\.\DISPLAY0"), None);
    assert_eq!(parse_device_display_id("Generic"), None);

    // Non-contiguous DISPLAY2 already registered: missing device name must pick 1, not collide on 2.
    assert_eq!(allocate_unique_display_id(&[2], None), 1);
    assert_eq!(allocate_unique_display_id(&[1, 2], Some(2)), 3);
    assert_eq!(allocate_unique_display_id(&[2], Some(3)), 3);
}

#[test]
fn region_crop_scales_intersects_and_forces_even_dims() {
    // 1.5× DPI monitor (2560x1440 physical): logical (100, 50, 801, 601)
    let c = compute_region_crop_phys(2560, 1440, 1.5, 100, 50, 801, 601).unwrap();
    assert_eq!(c.x, 150);
    assert_eq!(c.y, 75);
    assert_eq!(c.width % 2, 0);
    assert_eq!(c.height % 2, 0);
    assert_eq!((c.width, c.height), (1202, 902));

    // Odd 1× region rounds down to even dims so NV12 never fails.
    let odd = compute_region_crop_phys(1920, 1080, 1.0, 10, 20, 333, 221).unwrap();
    assert_eq!(
        odd,
        CropRect {
            x: 10,
            y: 20,
            width: 332,
            height: 220
        }
    );

    // Negative x trims the left portion instead of shifting the region right.
    let neg_x = compute_region_crop_phys(1920, 1080, 1.0, -100, 20, 300, 200).unwrap();
    assert_eq!(
        neg_x,
        CropRect {
            x: 0,
            y: 20,
            width: 200,
            height: 200
        }
    );

    // Region completely outside monitor (left or right) is rejected.
    assert!(compute_region_crop_phys(1920, 1080, 1.0, -500, 0, 300, 200).is_err());
    assert!(compute_region_crop_phys(1920, 1080, 1.0, 2000, 0, 300, 200).is_err());

    // Region spilling off right/bottom edge clips within monitor bounds.
    let clamped = compute_region_crop_phys(1920, 1080, 1.0, 1800, 1000, 400, 300).unwrap();
    assert!(clamped.x + clamped.width <= 1920);
    assert!(clamped.y + clamped.height <= 1080);
    assert_eq!((clamped.width, clamped.height), (120, 80));

    // Degenerate 1×1 region is rejected.
    assert!(compute_region_crop_phys(1920, 1080, 1.0, 0, 0, 1, 1).is_err());
}

#[test]
fn hwnd_reconstruction_sign_extends_high_bit_32bit_handles() {
    let h = hwnd_from_window_id(0x8001_0002);
    assert_eq!(h.0 as isize, 0x8001_0002_u32 as i32 as isize);
}

#[test]
fn invalid_display_and_window_targets_fail_fast() {
    let err = resolve_wgc_target(&CaptureTarget::Display { display_id: 99_999 });
    assert!(matches!(err, Err(CaptureError::Os(msg)) if msg.contains("99999")));

    let win_err = resolve_wgc_target(&CaptureTarget::Window {
        window_id: 0,
        bounds_logical: None,
    });
    assert!(matches!(win_err, Err(CaptureError::Os(_))));
}

#[test]
fn list_capture_sources_excludes_own_pid_and_finds_primary_display() {
    let self_pid = std::process::id();
    let cat = list_capture_sources(self_pid);
    assert!(
        cat.windows.iter().all(|w| w.pid != self_pid),
        "own process windows must be excluded from shareable list"
    );
    let shell_hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
    let shell_id = shell_hwnd.0 as isize as i32 as u32;
    assert!(
        cat.windows
            .iter()
            .all(|w| w.window_id != shell_id && w.title != "Program Manager"),
        "desktop shell window (Progman / Program Manager) must never appear in shareable windows"
    );
    if shell_id != 0 {
        assert!(
            resolve_wgc_target(&CaptureTarget::Window {
                window_id: shell_id,
                bounds_logical: None,
            })
            .is_err(),
            "desktop shell window must be rejected as a Window capture target"
        );
    }
    if !cat.displays.is_empty() {
        assert!(
            cat.displays.iter().any(|d| d.is_primary),
            "at least one display must be primary"
        );
        let primary = cat.displays.iter().find(|d| d.is_primary).unwrap();
        assert!(primary.phys_width.is_some() && primary.phys_height.is_some());
        let map = screen_map_for_target(&CaptureTarget::Display {
            display_id: primary.display_id,
        })
        .expect("primary display map");
        assert!(map.width >= 2 && map.height >= 2);
        assert_eq!(map.width % 2, 0);
        assert_eq!(map.height % 2, 0);
    }
}

//! Contract tests for macOS remuxer factory and AVFoundation camera seam
//! (M3-2 slice ④). Avoids triggering Camera TCC prompts when unauthorized.

#![cfg(target_os = "macos")]

use lumen_media::{
    AvfCameraSource, CameraError, CameraSource, camera_authorization_status, list_cameras,
    open_default_remuxer,
};

#[test]
fn default_remuxer_is_avfoundation_passthrough() {
    let remuxer = open_default_remuxer().expect("default remuxer opens on macOS");
    assert_eq!(remuxer.backend_name(), "avfoundation-passthrough");
}

#[test]
fn lists_cameras_without_prompting_and_rejects_missing_index() {
    let devices = list_cameras().expect("camera discovery succeeds");
    if devices.is_empty() && std::env::var_os("CI").is_some() {
        eprintln!("skipping camera assertions on headless CI runner with no camera");
        return;
    }
    assert!(
        devices
            .iter()
            .all(|d| !d.name.is_empty() && !d.symbolic_link.is_empty())
    );
    if devices.is_empty() {
        assert!(matches!(
            AvfCameraSource::open(0),
            Err(CameraError::NoDevice)
        ));
        return;
    }

    let status = camera_authorization_status();
    if status == 3 {
        let mut cam = AvfCameraSource::open(0).expect("authorized camera opens");
        let frame = cam
            .read_frame()
            .expect("read frame")
            .expect("first NV12 frame");
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.width % 2, 0);
        assert_eq!(frame.height % 2, 0);
        assert_eq!(
            frame.nv12.len(),
            (frame.width * frame.height * 3 / 2) as usize
        );
    } else if status == 0 {
        assert!(
            matches!(AvfCameraSource::open(999), Err(CameraError::NoDevice)),
            "missing camera index should return NoDevice"
        );
    } else {
        assert!(
            matches!(
                AvfCameraSource::open(0),
                Err(CameraError::MediaFoundation(_))
            ),
            "denied/restricted camera should return MediaFoundation error"
        );
    }
}

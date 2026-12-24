//! FFI-boundary validation of captured frames: a length that does not match
//! the announced geometry would hit `assert`s (abort in release) downstream.

use std::sync::Mutex;

/// Byte length of a complete frame, or `None` for degenerate geometry
/// (sub-2 or odd dimensions are not valid NV12/BGRA capture sizes).
pub(crate) fn expected_frame_bytes(width: u32, height: u32, nv12: bool) -> Option<usize> {
    if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 {
        return None;
    }
    let px = (width as usize).checked_mul(height as usize)?;
    if nv12 {
        px.checked_mul(3).map(|b| b / 2)
    } else {
        px.checked_mul(4)
    }
}

/// Bytes to copy when `len` is at least the expected size, else `None`.
pub(crate) fn accepted_bytes(len: usize, width: u32, height: u32, nv12: bool) -> Option<usize> {
    expected_frame_bytes(width, height, nv12).filter(|expected| len >= *expected)
}

/// Surfaces the first rejection (per slot) so the snapshot can explain dropped frames.
pub(crate) fn report_rejection(
    slot: &Mutex<Option<String>>,
    len: usize,
    width: u32,
    height: u32,
    nv12: bool,
) {
    if let Ok(mut guard) = slot.lock()
        && guard.is_none()
        && let Some(expected) = expected_frame_bytes(width, height, nv12)
        && len < expected
    {
        *guard = Some(format!(
            "dropped {}×{} {} frame with {len} bytes (expected {expected})",
            width,
            height,
            if nv12 { "NV12" } else { "BGRA" }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_and_length_rules() {
        assert_eq!(expected_frame_bytes(4, 4, true), Some(24));
        assert_eq!(expected_frame_bytes(4, 4, false), Some(64));
        assert_eq!(expected_frame_bytes(3, 4, true), None);
        assert_eq!(accepted_bytes(23, 4, 4, true), None);
        assert_eq!(accepted_bytes(24, 4, 4, true), Some(24));
        assert_eq!(
            accepted_bytes(64, 4, 4, true),
            Some(24),
            "extra bytes are trimmed"
        );
    }
}

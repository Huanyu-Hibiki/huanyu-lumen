//! Pure Media Foundation video media-type metadata validation (cross-platform
//! so unit tests run on both Windows and non-Windows hosts).

use crate::decoder::DecoderError;

/// Validated NV12 plane geometry extracted from an `IMFMediaType`.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MfMediaMeta {
    pub width: u32,
    pub height: u32,
    pub y_stride: u32,
    pub buffer_height: u32,
}

/// Validates and extracts display dimensions, luma stride, and aligned buffer
/// height from `MF_MT_FRAME_SIZE`, optional `MF_MT_DEFAULT_STRIDE`, and
/// optional 16-byte `MF_MT_MINIMUM_DISPLAY_APERTURE`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_mf_media_type_meta(
    fs_w: u32,
    fs_h: u32,
    raw_stride: Option<i32>,
    aperture_blob: Option<&[u8]>,
) -> Result<MfMediaMeta, DecoderError> {
    if fs_w < 2 || fs_h < 2 {
        return Err(DecoderError::Unsupported(format!(
            "video frame size {fs_w}x{fs_h} is smaller than 2x2"
        )));
    }
    let y_stride = match raw_stride {
        Some(s) if s < 0 => {
            return Err(DecoderError::Unsupported(format!(
                "negative (bottom-up) video stride {s} is unsupported"
            )));
        }
        Some(s) => (s as u32).max(fs_w),
        None => fs_w,
    };
    let buffer_height = fs_h;
    let (mut out_w, mut out_h) = (fs_w, fs_h);
    if let Some(ap) = aperture_blob
        && ap.len() == 16
    {
        // MFVideoArea layout: OffsetX (fract u16, value i16), OffsetY (fract u16, value i16), Area (cx i32, cy i32).
        let off_x_fract = u16::from_le_bytes([ap[0], ap[1]]);
        let off_x_val = i16::from_le_bytes([ap[2], ap[3]]);
        let off_y_fract = u16::from_le_bytes([ap[4], ap[5]]);
        let off_y_val = i16::from_le_bytes([ap[6], ap[7]]);
        if off_x_fract != 0 || off_x_val != 0 || off_y_fract != 0 || off_y_val != 0 {
            return Err(DecoderError::Unsupported(format!(
                "non-zero display aperture offset ({off_x_val}.{off_x_fract}, {off_y_val}.{off_y_fract}) is unsupported"
            )));
        }
        let cx = i32::from_le_bytes([ap[8], ap[9], ap[10], ap[11]]);
        let cy = i32::from_le_bytes([ap[12], ap[13], ap[14], ap[15]]);
        if cx < 2 || cy < 2 || (cx as u32) > fs_w || (cy as u32) > fs_h {
            return Err(DecoderError::Unsupported(format!(
                "invalid display aperture {cx}x{cy} for frame size {fs_w}x{fs_h}"
            )));
        }
        out_w = cx as u32;
        out_h = cy as u32;
    }
    if out_w < 2 || out_h < 2 {
        return Err(DecoderError::Unsupported(format!(
            "output video size {out_w}x{out_h} is smaller than 2x2"
        )));
    }
    Ok(MfMediaMeta {
        width: out_w,
        height: out_h,
        y_stride,
        buffer_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aperture(ox_f: u16, ox_v: i16, oy_f: u16, oy_v: i16, cx: i32, cy: i32) -> [u8; 16] {
        let mut out = [0_u8; 16];
        out[0..2].copy_from_slice(&ox_f.to_le_bytes());
        out[2..4].copy_from_slice(&ox_v.to_le_bytes());
        out[4..6].copy_from_slice(&oy_f.to_le_bytes());
        out[6..8].copy_from_slice(&oy_v.to_le_bytes());
        out[8..12].copy_from_slice(&cx.to_le_bytes());
        out[12..16].copy_from_slice(&cy.to_le_bytes());
        out
    }

    #[test]
    fn parses_non_16_aligned_height_and_padded_stride() {
        let ap = aperture(0, 0, 0, 0, 1080, 1918);
        let meta = parse_mf_media_type_meta(1088, 1920, Some(1152), Some(&ap)).unwrap();
        assert_eq!(
            meta,
            MfMediaMeta {
                width: 1080,
                height: 1918,
                y_stride: 1152,
                buffer_height: 1920,
            }
        );

        let no_stride =
            parse_mf_media_type_meta(640, 368, None, Some(&aperture(0, 0, 0, 0, 640, 360)))
                .unwrap();
        assert_eq!(no_stride.y_stride, 640);
        assert_eq!(no_stride.buffer_height, 368);
        assert_eq!(no_stride.height, 360);
    }

    #[test]
    fn rejects_negative_stride_tiny_dims_and_bad_apertures() {
        assert!(matches!(
            parse_mf_media_type_meta(640, 360, Some(-640), None),
            Err(DecoderError::Unsupported(_))
        ));
        for (w, h) in [(0, 360), (1, 360), (640, 0), (640, 1)] {
            assert!(matches!(
                parse_mf_media_type_meta(w, h, None, None),
                Err(DecoderError::Unsupported(_))
            ));
        }
        for bad_ap in [
            aperture(1, 0, 0, 0, 640, 360),
            aperture(0, 4, 0, 0, 640, 360),
            aperture(0, 0, 1, 0, 640, 360),
            aperture(0, 0, 0, 4, 640, 360),
            aperture(0, 0, 0, 0, 1, 360),
            aperture(0, 0, 0, 0, 640, 1),
            aperture(0, 0, 0, 0, 642, 360),
            aperture(0, 0, 0, 0, 640, 362),
        ] {
            assert!(matches!(
                parse_mf_media_type_meta(640, 360, Some(640), Some(&bad_ap)),
                Err(DecoderError::Unsupported(_))
            ));
        }
    }
}

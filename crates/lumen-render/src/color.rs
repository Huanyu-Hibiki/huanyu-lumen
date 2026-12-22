//! Colour-space helpers shared by the composer passes (§6.2: all blending in
//! linear light; sRGB encode/decode stays out of the shaders except the
//! fixed-function target encode).

use crate::RenderError;

/// sRGB-encoded CSS hex stop (`#rrggbb`) decoded to linear RGBA.
pub(crate) fn parse_stop_linear(hex: &str) -> Result<[f32; 4], RenderError> {
    let digits = hex
        .strip_prefix('#')
        .ok_or_else(|| RenderError::InvalidBackground(format!("stop {hex:?} must be #rrggbb")))?;
    if digits.len() != 6 || !digits.is_ascii() {
        return Err(RenderError::InvalidBackground(format!(
            "stop {hex:?} must be #rrggbb"
        )));
    }
    let channel = |i: usize| -> Result<f32, RenderError> {
        let raw = u8::from_str_radix(&digits[i..i + 2], 16)
            .map_err(|_| RenderError::InvalidBackground(format!("stop {hex:?} is not hex")))?;
        Ok(srgb_to_linear(raw as f32 / 255.0))
    };
    Ok([channel(0)?, channel(2)?, channel(4)?, 1.0])
}

/// IEC 61966-2-1 transfer function, colour → linear light.
pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_stop_returns_error_instead_of_panicking() {
        assert!(matches!(
            parse_stop_linear("#中文"),
            Err(RenderError::InvalidBackground(_))
        ));
        assert!(parse_stop_linear("#131b2e").is_ok());
    }
}

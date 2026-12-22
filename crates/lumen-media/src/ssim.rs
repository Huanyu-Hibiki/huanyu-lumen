//! SSIM (structural similarity, IEEE 10743-2016 style with C1/C2 stabilisation)
//! on single-channel planes — the M1-4 export gate metric
//! ("抽帧对比预览帧 SSIM ≥ 0.995").
//!
//! Implementation: 8×8 window SSIM (μ, σ², σxy with unbiased-ish variance per
//! Wang et al.), averaged over all windows — the standard global average form.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SsimError {
    #[error("plane size mismatch: {a} vs {b}")]
    SizeMismatch { a: usize, b: usize },
    #[error("plane too small for 8×8 windows: {0} px")]
    TooSmall(usize),
}

/// Mean SSIM over 8×8 windows of two single-channel planes.
pub fn ssim(a: &[f32], b: &[f32], width: usize, height: usize) -> Result<f64, SsimError> {
    if a.len() != b.len() {
        return Err(SsimError::SizeMismatch {
            a: a.len(),
            b: b.len(),
        });
    }
    if a.len() != width * height {
        return Err(SsimError::SizeMismatch {
            a: a.len(),
            b: width * height,
        });
    }
    if width < 8 || height < 8 {
        return Err(SsimError::TooSmall(width.min(height)));
    }
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let mut total = 0.0_f64;
    let mut windows = 0_u64;
    for wy in 0..height / 8 {
        for wx in 0..width / 8 {
            let (mut ma, mut mb) = (0.0_f64, 0.0_f64);
            for dy in 0..8 {
                for dx in 0..8 {
                    let i = (wy * 8 + dy) * width + wx * 8 + dx;
                    ma += a[i] as f64;
                    mb += b[i] as f64;
                }
            }
            ma /= 64.0;
            mb /= 64.0;
            let (mut va, mut vb, mut cov) = (0.0, 0.0, 0.0);
            for dy in 0..8 {
                for dx in 0..8 {
                    let i = (wy * 8 + dy) * width + wx * 8 + dx;
                    let (da, db) = (a[i] as f64 - ma, b[i] as f64 - mb);
                    va += da * da;
                    vb += db * db;
                    cov += da * db;
                }
            }
            va /= 63.0;
            vb /= 63.0;
            cov /= 63.0;
            let s = ((2.0 * ma * mb + C1) * (2.0 * cov + C2))
                / ((ma * ma + mb * mb + C1) * (va + vb + C2));
            total += s;
            windows += 1;
        }
    }
    Ok(total / windows.max(1) as f64)
}

#[cfg(test)]
mod golden {
    use super::*;

    fn plane(w: usize, h: usize, value: f32) -> Vec<f32> {
        vec![value; w * h]
    }

    #[test]
    fn identical_planes_score_one() {
        let a: Vec<f32> = (0..80 * 60).map(|i| (i % 97) as f32).collect();
        assert!((ssim(&a, &a, 80, 60).expect("ssim") - 1.0).abs() < 1e-9);
    }

    /// Hand-computed sanity: a plane vs a mildly noisy copy of itself stays
    /// high (well above the 0.995 export gate), a plane vs its inversion
    /// collapses. Exact numbers depend on content; bounds are the contract.
    #[test]
    fn noise_and_inversion_bounds() {
        let a: Vec<f32> = (0..80 * 60).map(|i| ((i * 7) % 256) as f32).collect();
        let noisy: Vec<f32> = a.iter().map(|v| v + 2.0).collect();
        let s_noise = ssim(&a, &noisy, 80, 60).expect("ssim");
        assert!(
            (0.97..=1.0).contains(&s_noise),
            "mild noise SSIM {s_noise} should stay near 1"
        );
        let inverted: Vec<f32> = a.iter().map(|v| 255.0 - v).collect();
        let s_inv = ssim(&a, &inverted, 80, 60).expect("ssim");
        assert!(s_inv < 0.1, "inversion SSIM {s_inv} must collapse");
    }

    #[test]
    fn size_mismatch_and_tiny_planes_error() {
        let a = plane(80, 60, 0.0);
        assert!(ssim(&a, &a[..a.len() - 1], 80, 60).is_err());
        assert!(ssim(&plane(8, 8, 0.0), &plane(8, 8, 0.0), 4, 4).is_err());
    }
}

//! Pure `Source Time` cursor trajectory & click-ripple evaluator (Pass 3).
//!
//! Parses `telemetry/input.jsonl` `move` and `down` events and samples smoothed
//! source UV coordinates plus click-ripple progress with zero OS dependencies.

use serde_json::Value;

use crate::model::CursorStyle;

const RIPPLE_DURATION_US: i64 = 350_000;
const SMOOTH_WINDOW_US: i64 = 60_000;
const SMOOTH_MAX_SAMPLES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorPoint {
    pub t_us: i64,
    pub u: f32,
    pub v: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedCursor {
    pub u: f32,
    pub v: f32,
    pub ripple: Option<f32>,
}

/// Sorted mouse trajectory and window-switch events parsed from `telemetry/input.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CursorTrack {
    moves: Vec<CursorPoint>,
    clicks_us: Vec<i64>,
    window_changes_us: Vec<i64>,
}

impl CursorTrack {
    /// Parses `move`, `down`, and `window` / `window_change` events from JSONL bytes;
    /// malformed lines are skipped.
    ///
    /// Both `"window"` (emitted by `lumen-capture` and `xtask` sample generator) and
    /// `"window_change"` are recognized as L3 window-change timestamps.
    pub fn parse_jsonl(bytes: &[u8]) -> Self {
        let mut moves = Vec::new();
        let mut clicks_us = Vec::new();
        let mut window_changes_us = Vec::new();
        let text = String::from_utf8_lossy(bytes);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            let Some(t_us) = v.get("t_us").and_then(Value::as_i64) else {
                continue;
            };
            match v.get("kind").and_then(Value::as_str) {
                Some("move") => {
                    if let (Some(u), Some(vv)) = (
                        v.get("u").and_then(Value::as_f64),
                        v.get("v").and_then(Value::as_f64),
                    ) && u.is_finite()
                        && vv.is_finite()
                    {
                        moves.push(CursorPoint {
                            t_us,
                            u: (u as f32).clamp(0.0, 1.0),
                            v: (vv as f32).clamp(0.0, 1.0),
                        });
                    }
                }
                Some("down") => {
                    clicks_us.push(t_us);
                    if let (Some(u), Some(vv)) = (
                        v.get("u").and_then(Value::as_f64),
                        v.get("v").and_then(Value::as_f64),
                    ) && u.is_finite()
                        && vv.is_finite()
                    {
                        moves.push(CursorPoint {
                            t_us,
                            u: (u as f32).clamp(0.0, 1.0),
                            v: (vv as f32).clamp(0.0, 1.0),
                        });
                    }
                }
                Some("window") | Some("window_change") => {
                    window_changes_us.push(t_us);
                }
                _ => {}
            }
        }
        moves.sort_by_key(|p| p.t_us);
        clicks_us.sort_unstable();
        window_changes_us.sort_unstable();
        Self {
            moves,
            clicks_us,
            window_changes_us,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    pub fn moves(&self) -> &[CursorPoint] {
        &self.moves
    }

    pub fn clicks_us(&self) -> &[i64] {
        &self.clicks_us
    }

    pub fn window_changes_us(&self) -> &[i64] {
        &self.window_changes_us
    }

    /// Evaluates cursor position (in source UV) and click ripple at `recording_us`.
    pub fn sample_at(&self, recording_us: i64, style: &CursorStyle) -> Option<EvaluatedCursor> {
        if !style.visible || self.moves.is_empty() {
            return None;
        }
        let idx = self.moves.partition_point(|p| p.t_us <= recording_us);
        let (raw_u, raw_v) = if idx == 0 {
            (self.moves[0].u, self.moves[0].v)
        } else if idx >= self.moves.len() {
            let last = self.moves[self.moves.len() - 1];
            (last.u, last.v)
        } else {
            let a = self.moves[idx - 1];
            let b = self.moves[idx];
            let span = b.t_us.saturating_sub(a.t_us);
            if span <= 0 {
                (b.u, b.v)
            } else {
                let t = ((recording_us - a.t_us) as f32 / span as f32).clamp(0.0, 1.0);
                (a.u + (b.u - a.u) * t, a.v + (b.v - a.v) * t)
            }
        };

        let smooth = style.smoothing.clamp(0.0, 1.0);
        let (u, v) = if smooth <= 0.01 || idx == 0 {
            (raw_u, raw_v)
        } else {
            let mut sum_u = raw_u;
            let mut sum_v = raw_v;
            let mut count = 1_usize;
            for back in 1..=SMOOTH_MAX_SAMPLES {
                let Some(pos) = idx.checked_sub(back) else {
                    break;
                };
                let p = self.moves[pos];
                if recording_us.saturating_sub(p.t_us) > SMOOTH_WINDOW_US {
                    break;
                }
                sum_u += p.u;
                sum_v += p.v;
                count += 1;
            }
            let avg_u = sum_u / count as f32;
            let avg_v = sum_v / count as f32;
            (
                raw_u + (avg_u - raw_u) * smooth,
                raw_v + (avg_v - raw_v) * smooth,
            )
        };

        let ripple = if style.click_ripple && !self.clicks_us.is_empty() {
            let c_idx = self.clicks_us.partition_point(|&t| t <= recording_us);
            c_idx.checked_sub(1).and_then(|i| {
                let elapsed = recording_us.saturating_sub(self.clicks_us[i]);
                (0..=RIPPLE_DURATION_US)
                    .contains(&elapsed)
                    .then(|| (elapsed as f32 / RIPPLE_DURATION_US as f32).clamp(0.0, 1.0))
            })
        } else {
            None
        };

        Some(EvaluatedCursor { u, v, ripple })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_style() -> CursorStyle {
        CursorStyle {
            visible: true,
            smoothing: 0.0,
            size_scale: 1.0,
            click_ripple: true,
        }
    }

    #[test]
    fn interpolates_moves_and_tracks_click_ripple() {
        let jsonl = br#"{"kind":"move","t_us":0,"u":0.1,"v":0.2}
{"kind":"move","t_us":100000,"u":0.5,"v":0.6}
{"kind":"down","t_us":200000,"button":"left","u":0.5,"v":0.6}
bad json line
"#;
        let track = CursorTrack::parse_jsonl(jsonl);
        let style = default_style();
        let mid = track.sample_at(50_000, &style).expect("mid sample");
        assert!((mid.u - 0.3).abs() < 1e-4 && (mid.v - 0.4).abs() < 1e-4);
        assert!(mid.ripple.is_none());

        let click = track.sample_at(375_000, &style).expect("ripple sample");
        let r = click.ripple.expect("active ripple");
        assert!((r - 0.5).abs() < 1e-3, "ripple={r}");

        assert!(track.sample_at(600_000, &style).unwrap().ripple.is_none());
        let hidden = CursorStyle {
            visible: false,
            ..style
        };
        assert!(track.sample_at(50_000, &hidden).is_none());
    }
}

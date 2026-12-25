//! Precomputed `O(N)` idle focus trajectory with `O(log W)` window-change
//! suppression prefix sums so `ReframeSampler::eval` runs in `O(log N)`.

use crate::cursor_track::CursorTrack;
use crate::reframe::{WINDOW_CHANGE_GUARD_US, step_toward_deadzone};

#[derive(Debug, Clone, Copy)]
struct IdleKeyframe {
    t_us: i64,
    idle_x: f32,
    idle_y: f32,
    prev_u: f32,
    prev_v: f32,
}

/// Sorted idle-focus keyframes and merged suppression intervals for one cover scale.
#[derive(Debug, Clone, Default)]
pub(crate) struct IdleTrajectory {
    keyframes: Vec<IdleKeyframe>,
    suppressed: Vec<(i64, i64)>,
    suppressed_prefix: Vec<i128>,
}

impl IdleTrajectory {
    /// Builds the full keyframe table in a single `O(N)` pass over `cursor_track.moves()`.
    pub(crate) fn build(cursor_track: &CursorTrack, base_sx: f32, base_sy: f32) -> Self {
        let (suppressed, suppressed_prefix) =
            build_suppressed_intervals(cursor_track.window_changes_us());
        let moves = cursor_track.moves();
        let mut keyframes = Vec::with_capacity(moves.len());
        let (mut cur, mut prev_pos) = ((0.5, 0.5), (0.5, 0.5));
        let mut prev_t: Option<i64> = None;

        for p in moves {
            if let Some(t0) = prev_t {
                let active_dt = unsuppressed_dt(&suppressed, &suppressed_prefix, t0, p.t_us);
                cur = step_toward_deadzone(cur, prev_pos, base_sx, base_sy, active_dt);
            }
            if p.u.is_finite() && p.v.is_finite() {
                prev_pos = (p.u.clamp(0.0, 1.0), p.v.clamp(0.0, 1.0));
            }
            keyframes.push(IdleKeyframe {
                t_us: p.t_us,
                idle_x: cur.0,
                idle_y: cur.1,
                prev_u: prev_pos.0,
                prev_v: prev_pos.1,
            });
            prev_t = Some(p.t_us);
        }

        Self {
            keyframes,
            suppressed,
            suppressed_prefix,
        }
    }

    /// Evaluates idle focus at `recording_us` in `O(log N + log W)` via binary search.
    pub(crate) fn eval(&self, recording_us: i64, base_sx: f32, base_sy: f32) -> (f32, f32) {
        let idx = self.keyframes.partition_point(|kf| kf.t_us <= recording_us);
        if idx == 0 {
            return (0.5, 0.5);
        }
        let kf = self.keyframes[idx - 1];
        let active_dt = unsuppressed_dt(
            &self.suppressed,
            &self.suppressed_prefix,
            kf.t_us,
            recording_us,
        );
        step_toward_deadzone(
            (kf.idle_x, kf.idle_y),
            (kf.prev_u, kf.prev_v),
            base_sx,
            base_sy,
            active_dt,
        )
    }
}

fn build_suppressed_intervals(window_changes: &[i64]) -> (Vec<(i64, i64)>, Vec<i128>) {
    let mut intervals: Vec<(i64, i64)> = Vec::new();
    for &wc in window_changes {
        let end = wc.saturating_add(WINDOW_CHANGE_GUARD_US);
        if end <= wc {
            continue;
        }
        if let Some(last) = intervals.last_mut()
            && wc <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            intervals.push((wc, end));
        }
    }
    let mut prefix = Vec::with_capacity(intervals.len() + 1);
    prefix.push(0_i128);
    let mut acc = 0_i128;
    for &(s, e) in &intervals {
        acc += i128::from(e) - i128::from(s);
        prefix.push(acc);
    }
    (intervals, prefix)
}

fn suppressed_before(suppressed: &[(i64, i64)], prefix: &[i128], t: i64) -> i128 {
    let idx = suppressed.partition_point(|&(s, _)| s <= t);
    if idx == 0 {
        return 0;
    }
    let (s, e) = suppressed[idx - 1];
    prefix[idx - 1] + (i128::from(t.min(e)) - i128::from(s))
}

fn unsuppressed_dt(suppressed: &[(i64, i64)], prefix: &[i128], from_t: i64, to_t: i64) -> i64 {
    if to_t <= from_t {
        return 0;
    }
    if suppressed.is_empty() {
        return (i128::from(to_t) - i128::from(from_t)).clamp(0, i128::from(i64::MAX)) as i64;
    }
    let span = i128::from(to_t) - i128::from(from_t);
    let sup =
        suppressed_before(suppressed, prefix, to_t) - suppressed_before(suppressed, prefix, from_t);
    (span - sup).clamp(0, i128::from(i64::MAX)) as i64
}

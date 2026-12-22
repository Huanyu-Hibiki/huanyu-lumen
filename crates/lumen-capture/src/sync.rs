//! Audio/video & telemetry sync evaluation (Red Line #7: `< 16ms`, M3-1 slice ⑤).

/// Maximum allowable clock drift or event-to-frame offset (16 ms).
pub const MAX_AV_SYNC_DRIFT_US: i64 = 16_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSyncMetrics {
    pub name: &'static str,
    pub origin_us: i64,
    pub duration_us: i64,
    pub clock_drift_us: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub max_clock_drift_us: i64,
    pub max_event_offset_us: i64,
    pub within_gate: bool,
    pub tracks: Vec<TrackSyncMetrics>,
}

/// Absolute distance from `event_t_us` to the nearest frame PTS on a constant-fps track.
pub fn nearest_frame_offset_us(event_t_us: i64, track_origin_us: i64, fps: u32) -> i64 {
    let fps_i = i64::from(fps.max(1));
    let rel = (event_t_us - track_origin_us).max(0);
    let period = 1_000_000 / fps_i;
    let k = (rel + period / 2) / period.max(1);
    let frame_pts = (k * 1_000_000) / fps_i;
    (rel - frame_pts).abs()
}

pub fn evaluate_sync(tracks: &[TrackSyncMetrics], event_offsets_us: &[i64]) -> SyncReport {
    let max_clock_drift_us = tracks
        .iter()
        .map(|t| t.clock_drift_us.abs())
        .max()
        .unwrap_or(0);
    let max_event_offset_us = event_offsets_us.iter().map(|v| v.abs()).max().unwrap_or(0);
    let within_gate =
        max_clock_drift_us < MAX_AV_SYNC_DRIFT_US && max_event_offset_us < MAX_AV_SYNC_DRIFT_US;
    SyncReport {
        max_clock_drift_us,
        max_event_offset_us,
        within_gate,
        tracks: tracks.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_sync_passes_strictly_below_16ms_and_rejects_at_16ms() {
        let ok = evaluate_sync(
            &[TrackSyncMetrics {
                name: "mic",
                origin_us: 1000,
                duration_us: 2_000_000,
                clock_drift_us: 4_500,
            }],
            &[8_333],
        );
        assert!(ok.within_gate);
        assert_eq!(ok.max_clock_drift_us, 4_500);
        assert_eq!(ok.max_event_offset_us, 8_333);

        let drift_fail = evaluate_sync(
            &[TrackSyncMetrics {
                name: "system",
                origin_us: 0,
                duration_us: 2_000_000,
                clock_drift_us: MAX_AV_SYNC_DRIFT_US,
            }],
            &[0],
        );
        assert!(!drift_fail.within_gate);

        let event_fail = evaluate_sync(&[], &[MAX_AV_SYNC_DRIFT_US]);
        assert!(!event_fail.within_gate);
    }

    #[test]
    fn nearest_frame_offset_at_60fps_is_at_most_half_frame() {
        // 60 fps period = 16_666 µs, so worst-case quantization offset <= 8_333 µs.
        for t in [0_i64, 1_000, 8_333, 16_666, 25_000, 1_234_567] {
            assert!(nearest_frame_offset_us(t, 0, 60) <= 8_334);
        }
        assert!(nearest_frame_offset_us(12_345, 12_345, 60) == 0);
    }
}

//! Timeline view math (M1-3 slice 1): the pixel↔time mapping shared by the
//! frontend timeline and the gesture→command translation, plus the 8 px
//! magnet snapping (plan M1-3). The zoom/scroll state lives here so the
//! contract tests can pin the conversions; the DOM/Canvas rendering decision
//! (prototype A/B, slice 2) consumes these functions either way.

/// Zoom/scroll state of the timeline viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineView {
    /// Horizontal zoom: timeline pixels per second of video.
    pub px_per_second: f64,
    /// Left edge of the viewport on the timeline, microseconds.
    pub scroll_us: i64,
}

/// Magnet tolerance (plan M1-3): edges within 8 px snap together.
pub const SNAP_PX: f64 = 8.0;

impl TimelineView {
    /// Timeline instant under viewport pixel `px`.
    pub fn time_at_px(&self, px: f64) -> i64 {
        self.scroll_us + (px / self.px_per_second * 1_000_000.0).round() as i64
    }

    /// Viewport pixel of timeline instant `t_us`.
    pub fn px_at_time(&self, t_us: i64) -> f64 {
        (t_us - self.scroll_us) as f64 / 1_000_000.0 * self.px_per_second
    }

    /// 8 px magnet (plan M1-3): snaps `t_us` to the nearest neighbour edge
    /// whose distance is within `SNAP_PX` (converted to µs at this zoom);
    /// returns `t_us` unchanged when nothing is in range.
    pub fn snap_us(&self, t_us: i64, neighbors: &[i64]) -> i64 {
        let tolerance_us = (SNAP_PX / self.px_per_second * 1_000_000.0).round() as i64;
        neighbors
            .iter()
            .filter(|n| (*n - t_us).abs() <= tolerance_us)
            .min_by_key(|n| (*n - t_us).abs())
            .copied()
            .unwrap_or(t_us)
    }
}

#[cfg(test)]
mod golden {
    use super::*;

    /// Hand-computed at 100 px/s (1 s = 100 px → 8 px = 80 000 µs).
    fn view() -> TimelineView {
        TimelineView {
            px_per_second: 100.0,
            scroll_us: 1_000_000,
        }
    }

    #[test]
    fn pixel_time_round_trip() {
        let v = view();
        assert_eq!(v.time_at_px(150.0), 2_500_000); // scroll 1s + 1.5s
        assert!((v.px_at_time(2_500_000) - 150.0).abs() < 1e-9);
        assert_eq!(v.time_at_px(0.0), 1_000_000, "viewport left edge = scroll");
    }

    #[test]
    fn magnet_snaps_within_8px_and_ignores_beyond() {
        let v = view();
        let neighbors = [4_000_000, 9_000_000];
        // 1040 ms: 40 ms (4 px) from the 1 s edge → snaps to 1 s... wait,
        // neighbors are 4 s and 9 s; 1040 ms is 2960 ms from 4 s (296 px) →
        // no snap. Use a real near case: 4080 ms is 80 ms (8 px) from 4 s.
        assert_eq!(
            v.snap_us(1_040_000, &neighbors),
            1_040_000,
            "nothing in range"
        );
        assert_eq!(
            v.snap_us(4_080_000, &neighbors),
            4_000_000,
            "8 px from 4 s snaps"
        );
        // 90 ms (9 px) from 4 s is beyond tolerance; 4.92 s from 9 s (8 px) snaps to 9 s.
        assert_eq!(v.snap_us(4_090_000, &neighbors), 4_090_000, "9 px no snap");
        assert_eq!(
            v.snap_us(8_920_000, &neighbors),
            9_000_000,
            "8 px from 9 s snaps"
        );
        // Ties resolve to the closer neighbour: 30 ms from 4 s vs 20 ms
        // from 4.05 s → snaps to 4.05 s.
        let two = [4_000_000, 4_050_000];
        assert_eq!(
            v.snap_us(4_030_000, &two),
            4_050_000,
            "nearest neighbour wins"
        );
    }
}

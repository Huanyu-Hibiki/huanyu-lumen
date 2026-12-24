//! The product-facing semantic probe layer (M3-1 slice 2 / M3-2 slice ④):
//! throttle (>=100ms), per-process disable, password redaction, window info,
//! and the `semantic.jsonl` emission — everything the recorder consumes above
//! the raw UIA (Windows) or AX (macOS) seam.

use std::cell::Cell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::CaptureError;
use crate::classify::{self, ElementInfo, PROBE_THROTTLE, RectPx};
use crate::telemetry::ScreenMap;

#[cfg(windows)]
type RawProbe = crate::probe::UiaProbe;
#[cfg(target_os = "macos")]
type RawProbe = crate::mac_probe::AxProbe;
#[derive(Debug, Clone, PartialEq)]
pub enum SemanticOutcome {
    /// Inside the ≥100ms throttle window; the recorder drops the probe.
    Throttled,
    /// No UIA element under the point (transparent overlay / desktop), or the
    /// process is disabled, or UIA failed: no semantic target, never scale.
    NoElement,
    Hit(SemanticHit),
}

/// The product-facing probe result: rects normalized against the capture map
/// (what `lumen_ir::ProbeResult` and the L1 planner consume) plus the fields
/// the `semantic.jsonl` line needs.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticHit {
    pub tier: &'static str,
    /// `None` when the element is a password field (redacted) or unnamed.
    pub name: Option<String>,
    pub control_type_name: String,
    pub element_rect: lumen_ir::NormRect,
    pub container_rect: Option<lumen_ir::NormRect>,
    pub window_name: String,
    pub window_rect: lumen_ir::NormRect,
    /// Screen-vocabulary candidates for the L1 calibrator.
    pub vocabulary: Vec<String>,
    pub pid: u32,
    pub query_us: u64,
}

impl SemanticHit {
    /// The planner input (`lumen_ir::ProbeResult`).
    pub fn probe_result(&self) -> lumen_ir::ProbeResult {
        lumen_ir::ProbeResult {
            element_rect: Some(self.element_rect),
            container_rect: self.container_rect,
            window_rect: Some(self.window_rect),
        }
    }

    /// One `telemetry/semantic.jsonl` line in the sample schema (alphabetical
    /// keys, `element`/`container` as `{name, rect}` objects).
    pub fn semantic_line(&self, t_us: i64, click_id: &str, u: f32, v: f32) -> String {
        let rect_json = |r: lumen_ir::NormRect| serde_json::json!([r.x, r.y, r.w, r.h]);
        serde_json::json!({
            "click_id": click_id,
            "container": self.container_rect.map(|r| serde_json::json!({
                "name": self.control_type_name, "rect": rect_json(r),
            })),
            "element": serde_json::json!({
                "name": self.name, "rect": rect_json(self.element_rect),
            }),
            "t_us": t_us,
            "tier": self.tier,
            "trigger": "click",
            "u": u,
            "v": v,
            "vocabulary": self.vocabulary,
            "window": { "name": self.window_name, "rect": rect_json(self.window_rect) },
        })
        .to_string()
    }
}

/// The `missing` tier line, emitted when a click has no semantic target.
pub fn missing_semantic_line(t_us: i64, click_id: &str, u: f32, v: f32) -> String {
    serde_json::json!({
        "click_id": click_id,
        "container": serde_json::Value::Null,
        "element": serde_json::Value::Null,
        "t_us": t_us,
        "tier": "missing",
        "trigger": "click",
        "u": u,
        "v": v,
        "vocabulary": serde_json::Value::Null,
        "window": serde_json::Value::Null,
    })
    .to_string()
}

/// Product wrapper: UIA/AX probe + throttle + per-process disable + redaction.
pub struct SemanticProbe {
    uia: RawProbe,
    map: ScreenMap,
    throttle: Duration,
    last_probe: Cell<Option<Instant>>,
    disabled_pids: HashSet<u32>,
}

impl SemanticProbe {
    pub fn new(map: ScreenMap) -> Result<Self, CaptureError> {
        Self::with_throttle(map, PROBE_THROTTLE)
    }

    pub fn with_throttle(map: ScreenMap, throttle: Duration) -> Result<Self, CaptureError> {
        Ok(SemanticProbe {
            uia: RawProbe::new()?,
            map,
            throttle,
            last_probe: Cell::new(None),
            disabled_pids: HashSet::new(),
        })
    }

    /// Processes whose windows must never be probed (per-process disable).
    pub fn disable_process(&mut self, pid: u32) {
        self.disabled_pids.insert(pid);
    }

    /// Probes the semantic target under a click (physical screen pixels).
    pub fn probe_click(&self, px: i32, py: i32) -> SemanticOutcome {
        if let Some(last) = self.last_probe.get() {
            if last.elapsed() < self.throttle {
                return SemanticOutcome::Throttled;
            }
        }
        self.last_probe.set(Some(Instant::now()));

        let Some((window_name, window_rect_px, hwnd_pid)) = window_under_point(px, py) else {
            return SemanticOutcome::NoElement;
        };
        if self.disabled_pids.contains(&hwnd_pid) {
            return SemanticOutcome::NoElement;
        }
        self.uia.enable_manual_a11y_for_pid(hwnd_pid);

        let raw = match self.uia.probe_point_in_window(px, py, window_rect_px) {
            Ok(raw) => raw,
            Err(_) => return SemanticOutcome::NoElement,
        };
        if raw.pid != 0 && self.disabled_pids.contains(&raw.pid) {
            return SemanticOutcome::NoElement;
        }
        let Some(element_rect_px) = raw.rect else {
            return SemanticOutcome::NoElement;
        };

        // Product lift policy: unnamed hits walk up to 2 named ancestors
        // (inside `UiaProbe::probe_point`); a named element that is still a
        // small control additionally exposes its direct parent as the lift
        // container — both feed `lumen_ir`'s L1 planner.
        let container_rect = if raw.depth == 0 && !self.is_small(&element_rect_px) {
            None
        } else {
            self.uia
                .parent_rect(px, py)
                .ok()
                .flatten()
                .map(|r| self.normalize_rect(&r))
        };

        let name = if raw.is_password {
            None
        } else if classify::is_named(&raw.name, &raw.class_name) {
            Some(raw.name.clone())
        } else {
            None
        };
        let hit = SemanticHit {
            tier: if name.is_some() { "named" } else { "unnamed" },
            name,
            control_type_name: raw.control_type_name.clone(),
            element_rect: self.normalize_rect(&element_rect_px),
            container_rect,
            window_name: window_name.clone(),
            window_rect: self.normalize_rect(&window_rect_px),
            vocabulary: {
                let mut words: Vec<String> = Vec::new();
                if let Some(n) = &hit_name(&raw) {
                    words.push(n.clone());
                }
                if !window_name.is_empty() {
                    words.push(window_name.clone());
                }
                if !raw.control_type_name.is_empty() && raw.control_type_name != "Unknown" {
                    words.push(raw.control_type_name.clone());
                }
                words.sort();
                words.dedup();
                words
            },
            pid: raw.pid,
            query_us: raw.query_us,
        };
        SemanticOutcome::Hit(hit)
    }

    fn is_small(&self, rect: &RectPx) -> bool {
        let w = self.normalize_rect(rect).w;
        w < lumen_ir::SMALL_CONTROL_WIDTH
    }

    fn normalize_rect(&self, rect: &RectPx) -> lumen_ir::NormRect {
        let x = self.map.normalize(rect.left, rect.top);
        let x1 = self.map.normalize(rect.right, rect.bottom);
        lumen_ir::NormRect {
            x: x.0,
            y: x.1,
            w: (x1.0 - x.0).abs().max(1.0 / self.map.width.max(1) as f32),
            h: (x1.1 - x.1).abs().max(1.0 / self.map.height.max(1) as f32),
        }
    }
}

fn hit_name(raw: &ElementInfo) -> Option<String> {
    if raw.is_password {
        None
    } else if classify::is_named(&raw.name, &raw.class_name) {
        Some(raw.name.clone())
    } else {
        None
    }
}

/// Foreground-free window lookup: the window *under the point* decides the
/// pid (multi-monitor safe), while the title/rect come from that same window.
fn window_under_point(px: i32, py: i32) -> Option<(String, RectPx, u32)> {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, WindowFromPoint,
        };
        let hwnd = WindowFromPoint(POINT { x: px, y: py });
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0_u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut title = [0_u16; 256];
        let len = GetWindowTextW(hwnd, &mut title) as usize;
        let name = String::from_utf16_lossy(&title[..len]);
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some((
            name,
            RectPx {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            pid,
        ))
    }
    #[cfg(target_os = "macos")]
    {
        crate::mac_probe::window_under_point(px, py)
    }
}

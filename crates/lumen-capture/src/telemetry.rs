//! Telemetry serialization (M3-1 slice 1): `telemetry/input.jsonl` lines in the
//! exact schema the xtask sample generator writes, plus the crash-safe writer
//! (遥测每 250ms 刷盘, architecture §8 — the recorder loop owns the tick; the
//! writer makes an explicit flush durable and cheap).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use serde_json::json;

use crate::CaptureError;

/// Physical-pixel rectangle of the capture source (the recorded monitor), the
/// basis for normalizing pointer coordinates into the `[0,1]` unit square the
/// IR `ClickSample` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenMap {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenMap {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        ScreenMap {
            x,
            y,
            width,
            height,
        }
    }

    /// Normalizes a physical screen point, clamping off-rect input so stray
    /// multi-monitor coordinates can never escape the unit square.
    pub fn normalize(&self, px: i32, py: i32) -> (f32, f32) {
        let w = self.width.max(1) as f32;
        let h = self.height.max(1) as f32;
        let u = ((px - self.x).clamp(0, self.width) as f32 / w).clamp(0.0, 1.0);
        let v = ((py - self.y).clamp(0, self.height) as f32 / h).clamp(0.0, 1.0);
        (u, v)
    }
}

/// One `telemetry/input.jsonl` line. `t_us` is recording-relative µs.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TelemetryEvent {
    /// Pointer motion, sampled on actual movement capped at 60 Hz.
    Move { t_us: i64, u: f32, v: f32 },
    /// Button press. `button` is `"left"` / `"right"` / `"middle"`.
    Down {
        t_us: i64,
        button: String,
        u: f32,
        v: f32,
    },
    /// Button release, same normalization as its `Down`.
    Up {
        t_us: i64,
        button: String,
        u: f32,
        v: f32,
    },
    /// Foreground window change (切窗), for the L3 suppression guard. `page`
    /// counts window changes from 0, matching the sample telemetry schema.
    Window { t_us: i64, name: String, page: u32 },
}

/// One JSONL line, byte-stable against `xtask/src/sample/script_io.rs`.
pub fn telemetry_line(event: &TelemetryEvent) -> String {
    match event {
        TelemetryEvent::Move { t_us, u, v } => json!({
            "kind": "move", "t_us": t_us, "u": round3(*u), "v": round3(*v),
        })
        .to_string(),
        TelemetryEvent::Down { t_us, button, u, v } => json!({
            "kind": "down", "t_us": t_us, "button": button, "u": round3(*u), "v": round3(*v),
        })
        .to_string(),
        TelemetryEvent::Up { t_us, button, u, v } => json!({
            "kind": "up", "t_us": t_us, "button": button, "u": round3(*u), "v": round3(*v),
        })
        .to_string(),
        TelemetryEvent::Window { t_us, name, page } => json!({
            "kind": "window", "name": name, "page": page, "t_us": t_us,
        })
        .to_string(),
    }
}

fn round3(x: f32) -> f32 {
    (x * 1000.0).round() / 1000.0
}

/// Buffered JSONL writer. Every `flush` is durable on disk (`sync_all`), so a
/// hard crash loses at most the un-flushed buffer — the tick cadence is the
/// recorder loop's job (250ms).
pub struct TelemetryWriter {
    inner: BufWriter<File>,
    path: std::path::PathBuf,
}

impl TelemetryWriter {
    pub fn create(path: &Path) -> Result<Self, CaptureError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = File::create(path)?;
        Ok(TelemetryWriter {
            inner: BufWriter::new(file),
            path: path.to_path_buf(),
        })
    }

    /// Appends one event as a JSONL line (buffered, not yet durable).
    pub fn push(&mut self, event: TelemetryEvent) -> Result<(), CaptureError> {
        writeln!(self.inner, "{}", telemetry_line(&event))?;
        Ok(())
    }

    /// Makes everything pushed so far durable (`flush` + `sync_all`).
    pub fn flush(&mut self) -> Result<(), CaptureError> {
        self.inner.flush()?;
        self.inner.get_ref().sync_all()?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";

/**
 * M1-3 slice 2 prototype A/B (plan §3 first item, throwaway): Canvas 2D vs
 * DOM absolutely-positioned timeline rendering, measured on the REAL
 * WebView2 + GPU (this page runs inside the product shell via ?proto=ab).
 *
 * Synthetic dataset: 5 tracks × 100 clips (500 total), waveform-like
 * decoration per clip. Each implementation gets the same dataset, the same
 * 6-second auto-scroll animation and the same rAF fps meter. Results are
 * reported once via `report_proto_ab` (the shell writes
 * `.scratch/diag/proto-ab.json` and self-exits under LUMEN_PROTO_AB=1).
 *
 * This file is measurement code, not product UI: the decision it locks
 * (Canvas vs DOM) feeds the real Timeline implementation.
 */

interface ModeResult {
  mount_ms: number;
  frames: number;
  avg_fps: number;
  worst_frame_ms: number;
}

interface AbReport {
  clips: number;
  canvas: ModeResult;
  dom: ModeResult;
  notes: string;
}

const TRACKS = 5;
const CLIPS_PER_TRACK = 100;
const CLIP_W = 320; // px
const VIEW_W = 1600;
const VIEW_H = 420;
const MEASURE_MS = 6000;

/** Deterministic synthetic timeline (same dataset for both modes). */
function buildClips(): { track: number; x: number; w: number; id: number }[] {
  const clips: { track: number; x: number; w: number; id: number }[] = [];
  let seed = 7;
  const rand = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  for (let t = 0; t < TRACKS; t += 1) {
    let x = 0;
    for (let c = 0; c < CLIPS_PER_TRACK; c += 1) {
      const w = 120 + Math.floor(rand() * CLIP_W);
      clips.push({ track: t, x, w, id: t * CLIPS_PER_TRACK + c });
      x += w + 8;
    }
  }
  return clips;
}

/** rAF fps meter: returns the sampler stop function. */
function startFps(onFrame: (frameMs: number) => void): () => void {
  let raf = 0;
  let last = performance.now();
  const tick = (now: number) => {
    onFrame(now - last);
    last = now;
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);
  return () => cancelAnimationFrame(raf);
}

function summarize(mountMs: number, frameTimes: number[]): ModeResult {
  const frames = frameTimes.length;
  const elapsed = frameTimes.reduce((a, b) => a + b, 0);
  return {
    mount_ms: Math.round(mountMs * 100) / 100,
    frames,
    avg_fps: elapsed > 0 ? Math.round((frames / (elapsed / 1000)) * 10) / 10 : 0,
    worst_frame_ms: Math.round(Math.max(...frameTimes, 0) * 100) / 100,
  };
}

async function measureCanvas(clips: ReturnType<typeof buildClips>): Promise<ModeResult> {
  const host = document.getElementById("proto-stage")!;
  const canvas = document.createElement("canvas");
  const dpr = window.devicePixelRatio || 1;
  canvas.width = VIEW_W * dpr;
  canvas.height = VIEW_H * dpr;
  canvas.style.width = `${VIEW_W}px`;
  canvas.style.height = `${VIEW_H}px`;
  host.replaceChildren(canvas);
  const ctx = canvas.getContext("2d")!;

  const t0 = performance.now();
  // First draw (counts as mount cost).
  const draw = (offset: number) => {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0d1220";
    ctx.fillRect(0, 0, VIEW_W, VIEW_H);
    for (let t = 0; t < TRACKS; t += 1) {
      ctx.fillStyle = "#141c30";
      ctx.fillRect(0, 20 + t * 80, VIEW_W, 76);
    }
    for (const clip of clips) {
      const y = 20 + clip.track * 80;
      const x = clip.x - offset;
      if (x + clip.w < 0 || x > VIEW_W) continue; // viewport culling
      ctx.fillStyle = clip.track % 2 ? "#1d2a4a" : "#22335c";
      ctx.fillRect(x, y + 4, clip.w, 68);
      ctx.strokeStyle = "#3b82f6";
      ctx.strokeRect(x, y + 4, clip.w, 68);
      // waveform-ish bars
      ctx.fillStyle = "#60a5fa";
      for (let b = 0; b < 10 && b * 14 + 8 < clip.w - 8; b += 1) {
        const h = 8 + ((clip.id + b) % 7) * 6;
        ctx.fillRect(x + 8 + b * 14, y + 40 - h / 2, 8, h);
      }
      ctx.fillStyle = "#e6edf7";
      ctx.font = "12px sans-serif";
      ctx.fillText(`clip ${clip.id}`, x + 8, y + 20);
    }
  };
  draw(0);
  const mount_ms = performance.now() - t0;

  const frameTimes: number[] = [];
  let offset = 0;
  let last = performance.now();
  const stop = startFps((frameMs) => {
    const now = performance.now();
    offset = (offset + now - last) * 0.9; // ~900 px/s simulated scroll
    last = now;
    draw(offset);
    frameTimes.push(frameMs);
  });
  await new Promise((r) => setTimeout(r, MEASURE_MS));
  stop();
  host.replaceChildren();
  return summarize(mount_ms, frameTimes);
}

async function measureDom(clips: ReturnType<typeof buildClips>): Promise<ModeResult> {
  const host = document.getElementById("proto-stage")!;
  const scroller = document.createElement("div");
  scroller.style.cssText = `width:${VIEW_W}px;height:${VIEW_H}px;overflow:hidden;position:relative;background:#0d1220;`;
  host.replaceChildren(scroller);

  const t0 = performance.now();
  const laneH = 80;
  for (const clip of clips) {
    const div = document.createElement("div");
    div.style.cssText = `position:absolute;left:${clip.x}px;top:${20 + clip.track * laneH + 4}px;width:${clip.w}px;height:68px;background:${clip.track % 2 ? "#1d2a4a" : "#22335c"};border:1px solid #3b82f6;color:#e6edf7;font:12px sans-serif;`;
    div.textContent = `clip ${clip.id}`;
    scroller.appendChild(div);
    // waveform-ish bars as pseudo-elements are costly to build; one inner div per clip keeps node count honest
    const bars = document.createElement("div");
    bars.style.cssText = `position:absolute;left:8px;top:26px;width:${Math.min(clip.w - 16, 140)}px;height:16px;background:repeating-linear-gradient(90deg,#60a5fa 0 8px,transparent 8px 14px);`;
    div.appendChild(bars);
  }
  const content_w = Math.max(...clips.map((c) => c.x + c.w)) + 200;
  // scrollWidth is derived from the children; the viewport stays fixed.
  (scroller as HTMLDivElement).style.overflowX = "hidden";
  const mount_ms = performance.now() - t0;

  const frameTimes: number[] = [];
  let offset = 0;
  let last = performance.now();
  const stop = startFps((frameMs) => {
    const now = performance.now();
    offset = (offset + now - last) * 0.9;
    last = now;
    scroller.scrollLeft = offset % (content_w - VIEW_W);
    frameTimes.push(frameMs);
  });
  await new Promise((r) => setTimeout(r, MEASURE_MS));
  stop();
  host.replaceChildren();
  return summarize(mount_ms, frameTimes);
}

export function ProtoAB() {
  const [status, setStatus] = useState("running prototype A/B…");
  const started = useRef(false);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    (async () => {
      const clips = buildClips();
      setStatus("measuring Canvas…");
      const canvas = await measureCanvas(clips);
      setStatus("measuring DOM…");
      const dom = await measureDom(clips);
      const report: AbReport = {
        clips: clips.length,
        canvas,
        dom,
        notes:
          "canvas = per-frame full redraw with viewport culling; dom = 500 pre-mounted absolutely-positioned nodes scrolled natively; mount_ms = first draw / node build",
      };
      setStatus(
        `canvas ${canvas.avg_fps}fps (mount ${canvas.mount_ms}ms) · dom ${dom.avg_fps}fps (mount ${dom.mount_ms}ms) — reported`,
      );
      try {
        await invoke("report_proto_ab", { report: JSON.parse(JSON.stringify(report)) });
      } catch {
        // report command unavailable outside the shell — page still shows results
      }
    })();
  }, []);

  return (
    <div style={{ width: "100vw", height: "100vh", background: "#131b2e", color: "#e6edf7", padding: 16 }}>
      <h2 style={{ fontSize: 16 }}>M1-3 prototype A/B — Canvas vs DOM timeline ({TRACKS * CLIPS_PER_TRACK} clips)</h2>
      <div style={{ margin: "12px 0", fontSize: 14 }}>{status}</div>
      <div id="proto-stage" style={{ position: "relative", width: VIEW_W, height: VIEW_H }} />
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { t, type Lang } from "./i18n";

/**
 * Timeline (M1-3 slice 3): renders the Rust-projected track view on a
 * Canvas (content layer per the A/B ruling), with select/split/delete/
 * undo/redo wired through invoke into the Rust `EditorSession`. Every
 * sizing/positioning number comes from the backend snapshot; this file
 * copies no projection math.
 */

interface SegmentView {
  id: string;
  kind: string;
  timeline_x_us: number;
  timeline_w_us: number;
  speed: number;
}

interface TrackView {
  id: string;
  kind: string;
  segments: SegmentView[];
}

interface TimelineStateJson {
  tracks: TrackView[];
  duration_us: number;
  undo_depth: number;
  can_redo: boolean;
}

const PPS = 100; // px per second (fixed zoom in slice 3; zoom/scroll lands in slice 4)
const TRACK_H = 64;
const KIND_COLORS: Record<string, string> = {
  main_video: "#22335c",
  camera: "#1d4a3a",
  audio: "#3a2a1d",
  zoom: "#4a1d3a",
  subtitle: "#1d3a4a",
  step: "#3a3a1d",
};

export function Timeline({ lang }: { lang: Lang }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    const s = await invoke<TimelineStateJson>("timeline_state").catch(() => null);
    if (s) setState(s);
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Playhead follows the audio clock. NOTE (measured): the 300 ms invoke
  // poll + React redraw contended with native playback in the exit
  // measurement (41 fps, A/V −742 ms) — the slice-4 playhead comes from
  // Rust push events at the vsync rate instead of invoke polling; this
  // slice measures WITHOUT the poll to isolate the regression source.

  // Draw on every state / selection change.
  useEffect(() => {
    const cv = canvasRef.current;
    if (!cv || !state) return;
    const width = Math.ceil((state.duration_us / 1e6) * PPS) + 240;
    const height = state.tracks.length * TRACK_H + 24;
    const dpr = window.devicePixelRatio || 1;
    cv.width = width * dpr;
    cv.height = height * dpr;
    cv.style.width = `${width}px`;
    cv.style.height = `${height}px`;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0d1220";
    ctx.fillRect(0, 0, width, height);

    state.tracks.forEach((track, ti) => {
      const y = 8 + ti * TRACK_H;
      ctx.fillStyle = "#141c30";
      ctx.fillRect(0, y, width, TRACK_H - 6);
      ctx.fillStyle = "#8b98b8";
      ctx.font = "11px sans-serif";
      ctx.fillText(track.id, 6, y + 14);
      for (const seg of track.segments) {
        if (seg.timeline_w_us <= 0) continue; // absent cue (cut out)
        const x = (seg.timeline_x_us / 1e6) * PPS;
        const w = Math.max((seg.timeline_w_us / 1e6) * PPS, 6);
        const selectedHere = seg.id === selected;
        ctx.fillStyle = KIND_COLORS[track.kind] ?? "#22335c";
        ctx.fillRect(x, y + 20, w, TRACK_H - 30);
        ctx.strokeStyle = selectedHere ? "#60a5fa" : "#3b82f6";
        ctx.lineWidth = selectedHere ? 2 : 1;
        ctx.strokeRect(x, y + 20, w, TRACK_H - 30);
        ctx.fillStyle = "#e6edf7";
        ctx.font = "11px sans-serif";
        ctx.fillText(seg.id, x + 6, y + 36);
      }
    });

    // Slice-4 will draw the playhead from Rust-pushed events; this slice
    // measures without it.
  }, [state, selected]);

  // Click select: px → time → hit test the clicked track row.
  const onClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!state) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const py = e.clientY - rect.top;
    const t = Math.round((px / PPS) * 1e6);
    const row = Math.floor((py - 8) / TRACK_H);
    const track = state.tracks[row];
    if (!track) {
      setSelected(null);
      return;
    }
    const hit = track.segments.find(
      (s) =>
        s.timeline_w_us > 0 &&
        t >= s.timeline_x_us &&
        t <= s.timeline_x_us + s.timeline_w_us,
    );
    setSelected(hit ? hit.id : null);
  };

  const run = async (p: Promise<unknown>) => {
    setBusy(true);
    await p.catch(() => {});
    await refresh();
    setBusy(false);
  };
  // Slice-4 playhead: split lands at the first clip boundary (a real
  // editing action needs the Rust-pushed playhead, landing in slice 4).
  const split = () =>
    run(invoke("timeline_split", { tUs: 10_000_000 }));
  const del = () =>
    run(selected ? invoke("timeline_delete", { segmentId: selected }) : Promise.resolve());
  const undo = () => run(invoke("timeline_undo"));
  const redo = () => run(invoke("timeline_redo"));

  return (
    <div className="timeline">
      <div className="timeline-toolbar">
        <button onClick={split} disabled={busy}>{t(lang, "splitBtn")} (10s)</button>
        <button onClick={del} disabled={busy || !selected}>{t(lang, "deleteBtn")}</button>
        <button onClick={undo} disabled={busy}>{t(lang, "undoBtn")}</button>
        <button onClick={redo} disabled={busy}>{t(lang, "redoBtn")}</button>
        <span className="timeline-hint">
          {selected ? `${t(lang, "selectedLabel")}: ${selected}` : t(lang, "selectHint")}
        </span>
      </div>
      <canvas ref={canvasRef} onClick={onClick} />
    </div>
  );
}

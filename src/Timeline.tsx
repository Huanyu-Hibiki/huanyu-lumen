import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { t, type Lang } from "./i18n";

/**
 * Timeline (M1-3 slice 3+5): renders the Rust-projected track view on a
 * Canvas (content layer per the A/B ruling), wired through invoke into the
 * Rust `EditorSession` — select / split-at-playhead / delete / drag-reorder
 * (drop px → Rust magnet → index) / undo / redo. The playhead arrives as a
 * Rust-pushed event (10 Hz); every sizing/positioning number comes from the
 * backend snapshot. Drag latency (invoke → state) is sampled and shown in
 * the toolbar for the M1-3 < 35 ms gate.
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

const PPS = 100; // px per second (fixed zoom in slice 3-5; zoom/scroll lands later)
const TRACK_H = 64;
const KIND_COLORS: Record<string, string> = {
  main_video: "#22335c",
  camera: "#1d4a3a",
  audio: "#3a2a1d",
  zoom: "#4a1d3a",
  subtitle: "#1d3a4a",
  step: "#3a3a1d",
};

export function Timeline({ lang, refreshKey = 0 }: { lang: Lang; refreshKey?: number }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<{ id: string; grabbing: boolean } | null>(null);
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [playhead, setPlayhead] = useState(-1);
  const [busy, setBusy] = useState(false);
  const [moveLatency, setMoveLatency] = useState<number | null>(null);

  const refresh = useCallback(async () => {
    const s = await invoke<TimelineStateJson>("timeline_state").catch(() => null);
    if (s) setState(s);
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  // Playhead: Rust-pushed events at 10 Hz (no invoke polling — measured
  // contention in the M1-2 exit regression).
  useEffect(() => {
    const unlisten = listen<number>("playhead", (e) => setPlayhead(e.payload)).catch(
      () => () => {},
    );
    return () => {
      unlisten.then((off) => off());
    };
  }, []);

  // Draw on every state / selection / playhead change.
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

    if (playhead >= 0) {
      const x = (playhead / 1e6) * PPS;
      ctx.strokeStyle = "#f87171";
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(x, 4);
      ctx.lineTo(x, height - 4);
      ctx.stroke();
    }
  }, [state, selected, playhead]);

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

  // Drag-reorder (M1-3 slice 5): mousedown grabs the hit clip; mousemove
  // tracks the pointer; mouseup drops — the drop px goes to Rust
  // (`timeline_move_at_px`: px → magnet → index, single truth).
  const onMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!state) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const py = e.clientY - rect.top;
    const t = Math.round((px / PPS) * 1e6);
    const row = Math.floor((py - 8) / TRACK_H);
    const track = state.tracks[row];
    const hit = track?.segments.find(
      (s) =>
        s.timeline_w_us > 0 &&
        t >= s.timeline_x_us &&
        t <= s.timeline_x_us + s.timeline_w_us,
    );
    if (hit) {
      setSelected(hit.id);
      dragRef.current = { id: hit.id, grabbing: true };
    }
  };

  const onMouseUp = async (e: React.MouseEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    if (!drag || !state) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const drop_px = e.clientX - rect.left;
    if (drop_px < 0) return;
    const t0 = performance.now();
    setBusy(true);
    await invoke("timeline_move_at_px", {
      segmentId: drag.id,
      dropPx: drop_px,
      pxPerSecond: PPS,
      scrollUs: 0,
    })
      .then(() => {
        setMoveLatency(Math.round((performance.now() - t0) * 10) / 10);
      })
      .catch(() => {});
    await refresh();
    setBusy(false);
  };

  const run = async (p: Promise<unknown>) => {
    setBusy(true);
    await p.catch(() => {});
    await refresh();
    setBusy(false);
  };
  const split = () =>
    run(playhead >= 0 ? invoke("timeline_split", { tUs: playhead }) : Promise.resolve());
  const del = () =>
    run(selected ? invoke("timeline_delete", { segmentId: selected }) : Promise.resolve());
  const undo = () => run(invoke("timeline_undo"));
  const redo = () => run(invoke("timeline_redo"));

  return (
    <div className="timeline">
      <div className="timeline-toolbar">
        <button onClick={split} disabled={busy || playhead < 0}>{t(lang, "splitBtn")}</button>
        <button onClick={del} disabled={busy || !selected}>{t(lang, "deleteBtn")}</button>
        <button onClick={undo} disabled={busy}>{t(lang, "undoBtn")}</button>
        <button onClick={redo} disabled={busy}>{t(lang, "redoBtn")}</button>
        <span className="timeline-hint">
          {selected
            ? `${t(lang, "selectedLabel")}: ${selected}`
            : t(lang, "dragHint")}
        </span>
        {moveLatency !== null && (
          <span className="timeline-latency">
            {t(lang, "moveLatency")}: {moveLatency} ms
          </span>
        )}
      </div>
      <canvas
        ref={canvasRef}
        onClick={onClick}
        onMouseDown={onMouseDown}
        onMouseUp={onMouseUp}
      />
    </div>
  );
}

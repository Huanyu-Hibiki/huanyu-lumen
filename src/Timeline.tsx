import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { t, trackLabel, type Lang } from "./i18n";

interface SegmentView {
  id: string;
  kind: string;
  label?: string;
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

const PPS = 100;
const RULER_H = 22;
const TRACK_H = 38;
const DRAG_THRESHOLD_PX = 4;
const SPEED_OPTIONS = [0.5, 1, 1.5, 2];
const KIND_COLORS: Record<string, string> = {
  main_video: "#22335c",
  camera: "#1d4a3a",
  audio: "#3a2a1d",
  zoom: "#4a1d3a",
  subtitle: "#1d3a4a",
  step: "#3a3a1d",
  annotation: "#4a331d",
};

export function Timeline({
  lang,
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  refreshKey?: number;
  onChanged?: () => void;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<{ id: string; trackKind: string; startX: number } | null>(null);
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<{ id: string; trackKind: string; speed: number } | null>(
    null,
  );
  const [playhead, setPlayhead] = useState(-1);
  const [paused, setPaused] = useState(false);
  const [busy, setBusy] = useState(false);
  const [viewport, setViewport] = useState({ w: 800, h: 196 });
  const [scrollPos, setScrollPos] = useState({ left: 0, top: 0 });

  const refresh = useCallback(async () => {
    const s = await invoke<TimelineStateJson>("timeline_state").catch(() => null);
    if (s) setState(s);
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  useEffect(() => {
    const unlisten = listen<number>("playhead", (e) => setPlayhead(e.payload)).catch(
      () => () => {},
    );
    return () => {
      void unlisten.then((off) => off());
    };
  }, []);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => {
      setViewport({ w: Math.max(1, el.clientWidth), h: Math.max(1, el.clientHeight) });
    };
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  // Size backing store only when viewport or DPR changes (never on 10 Hz playhead ticks).
  useEffect(() => {
    const cv = canvasRef.current;
    if (!cv) return;
    const dpr = window.devicePixelRatio || 1;
    cv.width = Math.max(1, Math.floor(viewport.w * dpr));
    cv.height = Math.max(1, Math.floor(viewport.h * dpr));
    cv.style.width = `${viewport.w}px`;
    cv.style.height = `${viewport.h}px`;
  }, [viewport]);

  // Draw only the visible slice of the timeline inside the viewport canvas.
  useEffect(() => {
    const cv = canvasRef.current;
    if (!cv || !state) return;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const { w: vw, h: vh } = viewport;
    const { left: sx, top: sy } = scrollPos;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0d1220";
    ctx.fillRect(0, 0, vw, vh);

    // Ruler bar (fixed to top of viewport).
    ctx.fillStyle = "#101827";
    ctx.fillRect(0, 0, vw, RULER_H);
    const firstSec = Math.max(0, Math.floor(sx / PPS));
    const lastSec = Math.ceil((sx + vw) / PPS);
    ctx.strokeStyle = "#334155";
    ctx.fillStyle = "#94a3b8";
    ctx.font = "10px sans-serif";
    for (let sec = firstSec; sec <= lastSec; sec++) {
      const rx = sec * PPS - sx;
      ctx.beginPath();
      ctx.moveTo(rx, RULER_H - 6);
      ctx.lineTo(rx, RULER_H);
      ctx.stroke();
      ctx.fillText(`${sec}s`, rx + 3, 13);
    }

    // Track rows (clipped below ruler).
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, RULER_H, vw, Math.max(0, vh - RULER_H));
    ctx.clip();

    state.tracks.forEach((track, ti) => {
      const y = RULER_H + ti * TRACK_H - sy;
      if (y + TRACK_H < RULER_H || y > vh) return;
      ctx.fillStyle = "#141c30";
      ctx.fillRect(0, y, vw, TRACK_H - 4);
      for (const seg of track.segments) {
        if (seg.timeline_w_us <= 0) continue;
        const x = (seg.timeline_x_us / 1e6) * PPS - sx;
        const w = Math.max((seg.timeline_w_us / 1e6) * PPS, 6);
        if (x + w < 0 || x > vw) continue;
        const isSel = selected?.id === seg.id;
        ctx.fillStyle = KIND_COLORS[track.kind] ?? "#22335c";
        ctx.fillRect(x, y + 14, w, TRACK_H - 20);
        ctx.strokeStyle = isSel ? "#60a5fa" : "#3b82f6";
        ctx.lineWidth = isSel ? 2 : 1;
        ctx.strokeRect(x, y + 14, w, TRACK_H - 20);
        ctx.fillStyle = "#e6edf7";
        ctx.font = "10px sans-serif";
        ctx.save();
        ctx.beginPath();
        ctx.rect(x + 2, y + 14, Math.max(0, w - 4), TRACK_H - 20);
        ctx.clip();
        ctx.fillText(seg.label || seg.id, Math.max(4, x + 4), y + 28);
        ctx.restore();
      }
      ctx.fillStyle = "#93a3c7";
      ctx.font = "10px sans-serif";
      ctx.fillText(trackLabel(lang, track.kind), 6, y + 11);
    });
    ctx.restore();

    if (playhead >= 0) {
      const px = (playhead / 1e6) * PPS - sx;
      if (px >= 0 && px <= vw) {
        ctx.strokeStyle = "#f87171";
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.moveTo(px, 0);
        ctx.lineTo(px, vh);
        ctx.stroke();
      }
    }
  }, [state, selected, playhead, viewport, scrollPos, lang]);

  const hitTest = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!state) return null;
    const rect = e.currentTarget.getBoundingClientRect();
    const localX = e.clientX - rect.left;
    const localY = e.clientY - rect.top;
    const contentX = localX + scrollPos.left;
    if (localY < RULER_H) {
      return { ruler: true as const, tUs: Math.max(0, Math.round((contentX / PPS) * 1e6)) };
    }
    const contentY = localY - RULER_H + scrollPos.top;
    const row = Math.floor(contentY / TRACK_H);
    const track = state.tracks[row];
    if (!track) return null;
    const tUs = Math.round((contentX / PPS) * 1e6);
    const seg = track.segments.find(
      (s) => s.timeline_w_us > 0 && tUs >= s.timeline_x_us && tUs <= s.timeline_x_us + s.timeline_w_us,
    );
    return seg ? { ruler: false as const, track, seg, contentX } : null;
  };

  const onMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const hit = hitTest(e);
    if (!hit) {
      setSelected(null);
      return;
    }
    if (hit.ruler) {
      void invoke("playback_seek", { tUs: hit.tUs }).catch(() => {});
      setPlayhead(hit.tUs);
      return;
    }
    setSelected({ id: hit.seg.id, trackKind: hit.track.kind, speed: hit.seg.speed });
    if (hit.track.kind === "main_video") {
      dragRef.current = { id: hit.seg.id, trackKind: hit.track.kind, startX: hit.contentX };
    }
  };

  const onMouseUp = async (e: React.MouseEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    if (!drag || drag.trackKind !== "main_video") return;
    const rect = e.currentTarget.getBoundingClientRect();
    const dropPx = e.clientX - rect.left + scrollPos.left;
    if (dropPx < 0 || Math.abs(dropPx - drag.startX) < DRAG_THRESHOLD_PX) return;
    await run(
      invoke("timeline_move_at_px", {
        segmentId: drag.id,
        dropPx,
        pxPerSecond: PPS,
        scrollUs: 0,
      }),
    );
  };

  const run = async (p: Promise<unknown>) => {
    setBusy(true);
    await p.catch(() => {});
    await refresh();
    setBusy(false);
    onChanged?.();
  };

  const contentW = Math.max(viewport.w, Math.ceil(((state?.duration_us ?? 0) / 1e6) * PPS) + 120);
  const contentH = Math.max(viewport.h, RULER_H + (state?.tracks.length ?? 0) * TRACK_H + 8);
  const isMainSelected = selected?.trackKind === "main_video";

  return (
    <div className="timeline">
      <div className="timeline-toolbar">
        <button
          onClick={() => {
            void invoke<boolean>("playback_toggle_pause")
              .then(setPaused)
              .catch(() => {});
          }}
        >
          {paused ? t(lang, "playBtn") : t(lang, "pauseBtn")}
        </button>
        <button
          onClick={() =>
            void run(
              playhead >= 0 ? invoke("timeline_split", { tUs: playhead }) : Promise.resolve(),
            )
          }
          disabled={busy || playhead < 0}
        >
          {t(lang, "splitBtn")}
        </button>
        <button
          onClick={() =>
            void run(
              selected ? invoke("timeline_delete", { segmentId: selected.id }) : Promise.resolve(),
            )
          }
          disabled={busy || !selected}
        >
          {t(lang, "deleteBtn")}
        </button>
        {isMainSelected && (
          <label className="topbar-label">
            <span>{t(lang, "speedLabel")}</span>
            <select
              value={String(selected.speed)}
              disabled={busy}
              onChange={(e) => {
                const next = Number(e.target.value);
                setSelected((prev) => (prev ? { ...prev, speed: next } : null));
                void run(invoke("timeline_set_speed", { segmentId: selected.id, speed: next }));
              }}
            >
              {SPEED_OPTIONS.map((sp) => (
                <option key={sp} value={String(sp)}>
                  {sp}x
                </option>
              ))}
            </select>
          </label>
        )}
        <button
          onClick={() => void run(invoke("timeline_undo"))}
          disabled={busy || !state || state.undo_depth === 0}
        >
          {t(lang, "undoBtn")}
        </button>
        <button
          onClick={() => void run(invoke("timeline_redo"))}
          disabled={busy || !state || !state.can_redo}
        >
          {t(lang, "redoBtn")}
        </button>
        <span className="timeline-hint">
          {selected ? `${t(lang, "selectedLabel")}: ${selected.id}` : t(lang, "dragHint")}
        </span>
      </div>
      <div
        className="timeline-scroll"
        ref={scrollRef}
        onScroll={(e) =>
          setScrollPos({ left: e.currentTarget.scrollLeft, top: e.currentTarget.scrollTop })
        }
      >
        <div style={{ width: `${contentW}px`, height: `${contentH}px`, position: "relative" }}>
          <canvas
            ref={canvasRef}
            className="timeline-canvas"
            onMouseDown={onMouseDown}
            onMouseUp={onMouseUp}
          />
        </div>
      </div>
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { t, trackLabel, type Lang } from "./i18n";
import type { ResolvedTheme } from "./theme";

type ZoomOrigin = "semantic_auto" | "user_manual";

interface SegmentView {
  id: string;
  kind: string;
  label?: string;
  origin?: ZoomOrigin;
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
  ir?: { canvas?: { fps?: number } };
  tracks: TrackView[];
  duration_us: number;
  undo_depth: number;
  can_redo: boolean;
}

const PPS = 100;
const HEADER_W = 52;
const CHAPTER_H = 22;
const RULER_H = 22;
const TRACK_H = 28;
const DRAG_THRESHOLD_PX = 4;
const SPEED_OPTIONS = [0.5, 1, 1.5, 2];
const IDLE_TRACK_KINDS = ["main_video", "audio", "zoom", "subtitle"] as const;

interface KindStyle {
  fill: string;
  stroke: string;
  text: string;
  pill?: boolean;
}

interface CanvasPalette {
  bg: string;
  rulerBg: string;
  headerBg: string;
  hairline: string;
  tick: string;
  label: string;
  laneEven: string;
  laneOdd: string;
  playhead: string;
  playheadGlow: string;
  zoomAuto: KindStyle;
  zoomManual: KindStyle;
  chapter: {
    bg: string;
    chipFill: string;
    chipStroke: string;
    chipBar: string;
    chipText: string;
  };
  kinds: Record<string, KindStyle>;
}

const DARK_CANVAS: CanvasPalette = {
  bg: "#0e1014",
  rulerBg: "#121418",
  headerBg: "#121418",
  hairline: "rgba(255,255,255,0.08)",
  tick: "rgba(255,255,255,0.16)",
  label: "#9aa2b1",
  laneEven: "#12151a",
  laneOdd: "#101318",
  playhead: "#f59e0b",
  playheadGlow: "rgba(245,158,11,0.75)",
  zoomAuto: { fill: "rgba(56,189,248,0.14)", stroke: "#38bdf8", text: "#bae6fd", pill: true },
  zoomManual: { fill: "rgba(245,158,11,0.20)", stroke: "#f59e0b", text: "#fde68a", pill: true },
  chapter: {
    bg: "#101216",
    chipFill: "rgba(245,158,11,0.10)",
    chipStroke: "rgba(245,158,11,0.34)",
    chipBar: "#f59e0b",
    chipText: "#e2e8f0",
  },
  kinds: {
    main_video: { fill: "#1e2430", stroke: "rgba(255,255,255,0.14)", text: "#e2e8f0" },
    camera: { fill: "#182625", stroke: "rgba(45,212,191,0.32)", text: "#ccfbf1" },
    audio: { fill: "#201e1a", stroke: "rgba(180,150,110,0.3)", text: "#e7e5e4" },
    zoom: { fill: "rgba(245,158,11,0.20)", stroke: "#f59e0b", text: "#fde68a", pill: true },
    subtitle: { fill: "#1a1e26", stroke: "rgba(148,163,184,0.22)", text: "#d4d8e0" },
    step: { fill: "rgba(56,189,248,0.12)", stroke: "#38bdf8", text: "#bae6fd" },
    annotation: { fill: "rgba(245,158,11,0.12)", stroke: "rgba(245,158,11,0.5)", text: "#fde68a" },
  },
};

const LIGHT_CANVAS: CanvasPalette = {
  bg: "#eef0f4",
  rulerBg: "#f7f8fa",
  headerBg: "#f7f8fa",
  hairline: "rgba(15,23,42,0.10)",
  tick: "rgba(15,23,42,0.22)",
  label: "#4b5563",
  laneEven: "#f4f6f9",
  laneOdd: "#edf0f4",
  playhead: "#d97706",
  playheadGlow: "rgba(217,119,6,0.45)",
  zoomAuto: { fill: "rgba(2,132,199,0.10)", stroke: "#0284c7", text: "#075985", pill: true },
  zoomManual: { fill: "rgba(217,119,6,0.16)", stroke: "#d97706", text: "#92400e", pill: true },
  chapter: {
    bg: "#f2f4f8",
    chipFill: "rgba(217,119,6,0.10)",
    chipStroke: "rgba(180,83,9,0.28)",
    chipBar: "#d97706",
    chipText: "#14171d",
  },
  kinds: {
    main_video: { fill: "#ffffff", stroke: "rgba(15,23,42,0.18)", text: "#14171d" },
    camera: { fill: "#ecfdf5", stroke: "rgba(15,118,110,0.38)", text: "#115e59" },
    audio: { fill: "#f5f5f4", stroke: "rgba(120,113,108,0.35)", text: "#292524" },
    zoom: { fill: "rgba(217,119,6,0.16)", stroke: "#d97706", text: "#92400e", pill: true },
    subtitle: { fill: "#ffffff", stroke: "rgba(15,23,42,0.16)", text: "#1e293b" },
    step: { fill: "rgba(2,132,199,0.10)", stroke: "#0284c7", text: "#075985" },
    annotation: { fill: "rgba(217,119,6,0.10)", stroke: "rgba(217,119,6,0.48)", text: "#92400e" },
  },
};

function fmtFrameTimecode(us: number, fps: number): string {
  const safeFps = Math.max(1, Math.round(fps));
  const totalFrames = Math.max(0, Math.round((Math.max(0, us) / 1e6) * safeFps));
  const frames = totalFrames % safeFps;
  const totalSecs = Math.floor(totalFrames / safeFps);
  const secs = totalSecs % 60;
  const mins = Math.floor(totalSecs / 60) % 60;
  const hours = Math.floor(totalSecs / 3600);
  return `${String(hours).padStart(2, "0")}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}:${String(frames).padStart(2, "0")}`;
}

function stepFrameUs(currentUs: number, durationUs: number, fps: number, delta: number): number {
  const safeFps = Math.max(1, Math.round(fps));
  const curFrame = Math.round((Math.max(0, currentUs) / 1e6) * safeFps);
  const nextFrame = Math.max(0, curFrame + delta);
  const nextUs = Math.round((nextFrame * 1e6) / safeFps);
  return Math.max(0, Math.min(Math.max(0, durationUs), nextUs));
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const rad = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.lineTo(x + w - rad, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + rad);
  ctx.lineTo(x + w, y + h - rad);
  ctx.quadraticCurveTo(x + w, y + h, x + w - rad, y + h);
  ctx.lineTo(x + rad, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - rad);
  ctx.lineTo(x, y + rad);
  ctx.quadraticCurveTo(x, y, x + rad, y);
  ctx.closePath();
}

function chapterChipBounds(
  stepSegments: SegmentView[],
  index: number,
  scrollLeft: number,
): { x: number; w: number } {
  const seg = stepSegments[index];
  const next = stepSegments[index + 1];
  const x = HEADER_W + (seg.timeline_x_us / 1e6) * PPS - scrollLeft;
  const nextX = next ? HEADER_W + (next.timeline_x_us / 1e6) * PPS - scrollLeft : Infinity;
  const rawW = Math.max((seg.timeline_w_us / 1e6) * PPS - 2, 56);
  const w = Math.max(24, Math.min(rawW, nextX - x - 3));
  return { x, w };
}

function getTimelineLayout(state: TimelineStateJson | null) {
  const stepTrack = state?.tracks.find((tr) => tr.kind === "step");
  const stepSegments = (stepTrack?.segments ?? [])
    .filter((s) => s.timeline_w_us > 0)
    .sort((a, b) => a.timeline_x_us - b.timeline_x_us);
  const chapterH = stepSegments.length > 0 ? CHAPTER_H : 0;
  const tracksTop = chapterH + RULER_H;
  const laneTracks = state
    ? stepSegments.length > 0
      ? state.tracks.filter((tr) => tr.kind !== "step")
      : state.tracks
    : [];
  return { stepSegments, chapterH, tracksTop, laneTracks };
}

export function Timeline({
  lang,
  theme = "dark",
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  theme?: ResolvedTheme;
  refreshKey?: number;
  onChanged?: () => void;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const timelineRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<{ id: string; trackKind: string; startX: number } | null>(null);
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<{
    id: string;
    trackKind: string;
    speed: number;
    origin?: ZoomOrigin;
  } | null>(null);
  const [playhead, setPlayhead] = useState(0);
  const [paused, setPaused] = useState(true);
  const [busy, setBusy] = useState(false);
  const [pointerCursor, setPointerCursor] = useState(false);
  const [viewport, setViewport] = useState({ w: 800, h: 196 });
  const [scrollPos, setScrollPos] = useState({ left: 0, top: 0 });
  const playheadRef = useRef(0);
  const stateRef = useRef<TimelineStateJson | null>(null);
  const viewportWRef = useRef(800);
  const fps = Math.max(1, Math.round(state?.ir?.canvas?.fps ?? 60));
  const fpsRef = useRef(fps);
  playheadRef.current = playhead;
  stateRef.current = state;
  viewportWRef.current = viewport.w;
  fpsRef.current = fps;

  const ensurePlayheadVisible = useCallback((us: number) => {
    const el = scrollRef.current;
    if (!el) return;
    const px = HEADER_W + (Math.max(0, us) / 1e6) * PPS - el.scrollLeft;
    if (px < HEADER_W + 24) {
      el.scrollLeft = Math.max(0, (us / 1e6) * PPS - 40);
    } else if (px > viewportWRef.current - 40) {
      el.scrollLeft = Math.max(0, (us / 1e6) * PPS - (viewportWRef.current - HEADER_W - 60));
    }
  }, []);

  const stepFrames = useCallback(
    (delta: number) => {
      const dur = stateRef.current?.duration_us ?? 0;
      const curFps = fpsRef.current;
      const nextUs = stepFrameUs(playheadRef.current, dur, curFps, delta);
      setPaused(true);
      setPlayhead(nextUs);
      playheadRef.current = nextUs;
      ensurePlayheadVisible(nextUs);
      void invoke<{ position_us: number; paused: boolean }>("playback_step_frame", {
        deltaFrames: delta,
        fps: curFps,
      })
        .then((res) => {
          if (res && typeof res.position_us === "number") {
            setPlayhead(res.position_us);
            setPaused(res.paused);
          }
        })
        .catch(() => {
          void invoke("playback_seek", { tUs: nextUs }).catch(() => {});
        });
    },
    [ensurePlayheadVisible],
  );

  const refresh = useCallback(async () => {
    const [s, pb] = await Promise.all([
      invoke<TimelineStateJson>("timeline_state").catch(() => null),
      invoke<{ position_us: number; paused: boolean; duration_us: number }>("playback_status").catch(
        () => null,
      ),
    ]);
    if (s) setState(s);
    if (pb) {
      setPlayhead(Math.max(0, pb.position_us));
      setPaused(pb.paused);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  useEffect(() => {
    const unlistenPlayhead = listen<number>("playhead", (e) => setPlayhead(e.payload)).catch(
      () => () => {},
    );
    const unlistenState = listen<{ position_us: number; paused: boolean }>(
      "playback_state",
      (e) => {
        setPlayhead(Math.max(0, e.payload.position_us));
        setPaused(e.payload.paused);
      },
    ).catch(() => () => {});
    return () => {
      void unlistenPlayhead.then((off) => off());
      void unlistenState.then((off) => off());
    };
  }, []);

  // Spacebar toggles play/pause; ArrowLeft / ArrowRight step single frames (Shift: ±10).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }
      if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        e.preventDefault();
        e.stopPropagation();
        const mag = e.shiftKey ? 10 : 1;
        stepFrames(e.key === "ArrowRight" ? mag : -mag);
        return;
      }
      if (e.code !== "Space" || e.repeat || target?.tagName === "BUTTON") {
        return;
      }
      e.preventDefault();
      void invoke<boolean>("playback_toggle_pause")
        .then(setPaused)
        .catch(() => {});
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [stepFrames]);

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
    if (!cv) return;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const { w: vw, h: vh } = viewport;
    const { left: sx, top: sy } = scrollPos;
    const pal = theme === "light" ? LIGHT_CANVAS : DARK_CANVAS;
    const { stepSegments, chapterH, tracksTop, laneTracks } = getTimelineLayout(state);

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = pal.bg;
    ctx.fillRect(0, 0, vw, vh);

    // 1. Optional clickable Steps chapter band above the time ruler.
    if (chapterH > 0) {
      ctx.fillStyle = pal.chapter.bg;
      ctx.fillRect(0, 0, vw, chapterH);
      ctx.strokeStyle = pal.hairline;
      ctx.beginPath();
      ctx.moveTo(0, chapterH - 0.5);
      ctx.lineTo(vw, chapterH - 0.5);
      ctx.stroke();

      ctx.save();
      ctx.beginPath();
      ctx.rect(HEADER_W, 0, Math.max(0, vw - HEADER_W), chapterH);
      ctx.clip();
      stepSegments.forEach((seg, idx) => {
        const { x, w } = chapterChipBounds(stepSegments, idx, sx);
        if (x + w < HEADER_W || x > vw) return;
        const isSel = selected?.id === seg.id;
        const chipY = 2;
        const chipH = chapterH - 4;
        drawRoundedRect(ctx, x, chipY, w, chipH, 4);
        ctx.fillStyle = pal.chapter.chipFill;
        ctx.fill();
        ctx.strokeStyle = isSel ? pal.playhead : pal.chapter.chipStroke;
        ctx.lineWidth = isSel ? 1.5 : 1;
        ctx.stroke();

        // 2px left accent bar inside the chip.
        ctx.fillStyle = pal.chapter.chipBar;
        ctx.fillRect(x + 1, chipY + 2, 2, Math.max(0, chipH - 4));

        ctx.save();
        ctx.beginPath();
        ctx.rect(x + 5, chipY, Math.max(0, w - 8), chipH);
        ctx.clip();
        ctx.fillStyle = pal.chapter.chipText;
        ctx.font = '11px "PingFang SC", "Inter", system-ui, sans-serif';
        const num = String(idx + 1).padStart(2, "0");
        ctx.fillText(`${num} ${seg.label || seg.id}`, Math.max(HEADER_W + 4, x + 6), chipY + 12.5);
        ctx.restore();
      });
      ctx.restore();
    }

    // 2. Time ruler bar (anchored right of HEADER_W so 0s aligns with left tool rail).
    ctx.fillStyle = pal.rulerBg;
    ctx.fillRect(0, chapterH, vw, RULER_H);
    ctx.strokeStyle = pal.hairline;
    ctx.beginPath();
    ctx.moveTo(0, tracksTop - 0.5);
    ctx.lineTo(vw, tracksTop - 0.5);
    ctx.stroke();

    const firstSec = Math.max(0, Math.floor(sx / PPS));
    const lastSec = Math.ceil((sx + vw) / PPS);
    ctx.save();
    ctx.beginPath();
    ctx.rect(HEADER_W, chapterH, Math.max(0, vw - HEADER_W), RULER_H);
    ctx.clip();
    ctx.strokeStyle = pal.tick;
    ctx.fillStyle = pal.label;
    ctx.font = '11px "JetBrains Mono", "SF Mono", ui-monospace, monospace';
    for (let sec = firstSec; sec <= lastSec; sec++) {
      const rx = HEADER_W + sec * PPS - sx;
      ctx.beginPath();
      ctx.moveTo(rx, tracksTop - 6);
      ctx.lineTo(rx, tracksTop);
      ctx.stroke();
      const lbl = `${sec}s`;
      const textW = ctx.measureText(lbl).width;
      if (rx + 7 + textW <= vw - 6) {
        ctx.fillText(lbl, rx + 7, chapterH + 14.5);
      }
    }
    ctx.restore();

    const drawPlayhead = () => {
      const px = HEADER_W + (Math.max(0, playhead) / 1e6) * PPS - sx;
      if (px >= HEADER_W && px <= vw) {
        ctx.save();
        ctx.strokeStyle = pal.playhead;
        ctx.lineWidth = 1.6;
        ctx.shadowColor = pal.playheadGlow;
        ctx.shadowBlur = 8;
        ctx.beginPath();
        ctx.moveTo(px, 0);
        ctx.lineTo(px, vh);
        ctx.stroke();
        ctx.fillStyle = pal.playhead;
        ctx.beginPath();
        ctx.moveTo(px - 5, chapterH);
        ctx.lineTo(px + 5, chapterH);
        ctx.lineTo(px + 5, chapterH + 5);
        ctx.lineTo(px, chapterH + 10);
        ctx.lineTo(px - 5, chapterH + 5);
        ctx.closePath();
        ctx.fill();
        ctx.restore();
      }
    };

    const drawHeaderColumn = (kinds: readonly string[]) => {
      // Top-left header cell(s) for chapter band and ruler.
      ctx.fillStyle = pal.headerBg;
      ctx.fillRect(0, 0, HEADER_W, vh);
      if (chapterH > 0) {
        ctx.fillStyle = pal.chapter.bg;
        ctx.fillRect(0, 0, HEADER_W, chapterH);
        ctx.fillStyle = pal.label;
        ctx.font = '11px "PingFang SC", "Inter", system-ui, sans-serif';
        ctx.fillText(trackLabel(lang, "step"), 8, 14.5, HEADER_W - 12);
        ctx.strokeStyle = pal.hairline;
        ctx.beginPath();
        ctx.moveTo(0, chapterH - 0.5);
        ctx.lineTo(HEADER_W, chapterH - 0.5);
        ctx.stroke();
      }
      ctx.strokeStyle = pal.hairline;
      ctx.beginPath();
      ctx.moveTo(0, tracksTop - 0.5);
      ctx.lineTo(HEADER_W, tracksTop - 0.5);
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(HEADER_W - 0.5, 0);
      ctx.lineTo(HEADER_W - 0.5, vh);
      ctx.stroke();

      ctx.fillStyle = pal.label;
      ctx.font = '11px "PingFang SC", "Inter", system-ui, sans-serif';
      kinds.forEach((kind, i) => {
        const y = tracksTop + i * TRACK_H - sy;
        if (y + TRACK_H < tracksTop || y > vh) return;
        ctx.fillText(trackLabel(lang, kind), 8, y + 18, HEADER_W - 12);
      });
    };

    if (!state) {
      IDLE_TRACK_KINDS.forEach((_, i) => {
        const y = tracksTop + i * TRACK_H;
        if (y > vh) return;
        ctx.fillStyle = i % 2 === 0 ? pal.laneEven : pal.laneOdd;
        ctx.fillRect(HEADER_W, y, Math.max(0, vw - HEADER_W), TRACK_H - 2);
      });
      drawHeaderColumn(IDLE_TRACK_KINDS);
      drawPlayhead();
      return;
    }

    // 3. Track rows (clipped to timeline area right of HEADER_W and below ruler).
    ctx.save();
    ctx.beginPath();
    ctx.rect(HEADER_W, tracksTop, Math.max(0, vw - HEADER_W), Math.max(0, vh - tracksTop));
    ctx.clip();

    laneTracks.forEach((track, ti) => {
      const y = tracksTop + ti * TRACK_H - sy;
      if (y + TRACK_H < tracksTop || y > vh) return;
      ctx.fillStyle = ti % 2 === 0 ? pal.laneEven : pal.laneOdd;
      ctx.fillRect(HEADER_W, y, Math.max(0, vw - HEADER_W), TRACK_H - 2);
      const baseStyle = pal.kinds[track.kind] ?? pal.kinds.main_video;
      for (const seg of track.segments) {
        if (seg.timeline_w_us <= 0) continue;
        const x = HEADER_W + (seg.timeline_x_us / 1e6) * PPS - sx;
        const w = Math.max((seg.timeline_w_us / 1e6) * PPS, 8);
        if (x + w < HEADER_W || x > vw) continue;
        const isSel = selected?.id === seg.id;
        const isZoom = track.kind === "zoom";
        const isAutoZoom = isZoom && seg.origin === "semantic_auto";
        const st = isZoom ? (isAutoZoom ? pal.zoomAuto : pal.zoomManual) : baseStyle;

        const segY = y + 4;
        const segH = TRACK_H - 8;
        drawRoundedRect(ctx, x, segY, w, segH, st.pill ? segH / 2 : 4);
        ctx.fillStyle = st.fill;
        ctx.fill();
        ctx.strokeStyle = isSel ? pal.playhead : st.stroke;
        if (isAutoZoom) {
          ctx.lineWidth = isSel ? 1.8 : 1.2;
          ctx.setLineDash([4, 3]);
        } else if (isZoom) {
          ctx.lineWidth = isSel ? 2.0 : 1.4;
          ctx.setLineDash([]);
        } else {
          ctx.lineWidth = isSel ? 1.8 : 1;
          ctx.setLineDash([]);
        }
        ctx.stroke();
        ctx.setLineDash([]);

        const showLockDot = isZoom && !isAutoZoom && w >= 18;
        if (showLockDot) {
          ctx.fillStyle = st.stroke;
          ctx.fillRect(x + 7, segY + (segH - 4) / 2, 4, 4);
        }

        ctx.fillStyle = st.text;
        ctx.font = '11px "PingFang SC", "Inter", system-ui, sans-serif';
        ctx.save();
        ctx.beginPath();
        ctx.rect(x + 4, segY, Math.max(0, w - 8), segH);
        ctx.clip();
        const textPad = showLockDot ? 15 : 6;
        ctx.fillText(seg.label || seg.id, Math.max(HEADER_W + 6, x + textPad), segY + 13.5);
        ctx.restore();
      }
    });
    ctx.restore();

    drawHeaderColumn(laneTracks.map((tr) => tr.kind));
    drawPlayhead();
  }, [state, selected, playhead, viewport, scrollPos, lang, theme]);

  const hitTest = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!state) return null;
    const rect = e.currentTarget.getBoundingClientRect();
    const localX = e.clientX - rect.left;
    const localY = e.clientY - rect.top;
    if (localX < HEADER_W) return null;
    const { stepSegments, chapterH, tracksTop, laneTracks } = getTimelineLayout(state);

    if (chapterH > 0 && localY < chapterH) {
      for (let i = 0; i < stepSegments.length; i++) {
        const { x, w } = chapterChipBounds(stepSegments, i, scrollPos.left);
        if (localX >= x && localX <= x + w) {
          return { chapter: true as const, seg: stepSegments[i] };
        }
      }
      return null;
    }

    const contentX = localX - HEADER_W + scrollPos.left;
    if (localY < tracksTop) {
      return {
        chapter: false as const,
        ruler: true as const,
        tUs: Math.max(0, Math.round((contentX / PPS) * 1e6)),
      };
    }
    const contentY = localY - tracksTop + scrollPos.top;
    const row = Math.floor(contentY / TRACK_H);
    const track = laneTracks[row];
    if (!track) return null;
    const tUs = Math.round((contentX / PPS) * 1e6);
    const seg = track.segments.find(
      (s) => s.timeline_w_us > 0 && tUs >= s.timeline_x_us && tUs <= s.timeline_x_us + s.timeline_w_us,
    );
    return seg
      ? { chapter: false as const, ruler: false as const, track, seg, contentX }
      : null;
  };

  const onMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!state) {
      if (pointerCursor) setPointerCursor(false);
      return;
    }
    const rect = e.currentTarget.getBoundingClientRect();
    const localX = e.clientX - rect.left;
    const localY = e.clientY - rect.top;
    const { chapterH, tracksTop } = getTimelineLayout(state);
    const next = localX >= HEADER_W && (localY < tracksTop || (chapterH > 0 && localY < chapterH));
    if (next !== pointerCursor) setPointerCursor(next);
  };

  const onMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const active = document.activeElement as HTMLElement | null;
    if (active && active !== timelineRef.current && active.tagName === "BUTTON") {
      active.blur();
    }
    timelineRef.current?.focus({ preventScroll: true });
    const hit = hitTest(e);
    if (!hit) {
      setSelected(null);
      return;
    }
    if (hit.chapter) {
      void invoke("playback_seek", { tUs: hit.seg.timeline_x_us }).catch(() => {});
      setPlayhead(hit.seg.timeline_x_us);
      setSelected({ id: hit.seg.id, trackKind: "step", speed: 1 });
      return;
    }
    if (hit.ruler) {
      void invoke("playback_seek", { tUs: hit.tUs }).catch(() => {});
      setPlayhead(hit.tUs);
      return;
    }
    setSelected({
      id: hit.seg.id,
      trackKind: hit.track.kind,
      speed: hit.seg.speed,
      origin: hit.seg.origin,
    });
    if (hit.track.kind === "main_video") {
      dragRef.current = { id: hit.seg.id, trackKind: hit.track.kind, startX: hit.contentX };
    }
  };

  const onMouseUp = async (e: React.MouseEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    if (!drag || drag.trackKind !== "main_video") return;
    const rect = e.currentTarget.getBoundingClientRect();
    const dropPx = e.clientX - rect.left - HEADER_W + scrollPos.left;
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

  const { tracksTop, laneTracks } = getTimelineLayout(state);
  const contentW = Math.max(
    viewport.w,
    HEADER_W + Math.ceil(((state?.duration_us ?? 0) / 1e6) * PPS) + 120,
  );
  const contentH = Math.max(viewport.h, tracksTop + laneTracks.length * TRACK_H + 8);
  const isMainSelected = selected?.trackKind === "main_video";

  const hintText = (() => {
    if (!selected) return "";
    if (selected.trackKind === "zoom") {
      const originKey =
        selected.origin === "semantic_auto" ? "zoomOriginAuto" : "zoomOriginManual";
      return `${t(lang, "selectedLabel")}: ${selected.id} · ${t(lang, originKey)}`;
    }
    return `${t(lang, "selectedLabel")}: ${selected.id}`;
  })();

  return (
    <div className="timeline" ref={timelineRef} tabIndex={-1}>
      <div className="timeline-toolbar">
        <button
          type="button"
          className="play-btn has-tooltip"
          aria-label={paused ? t(lang, "playTip") : t(lang, "pauseTip")}
          onClick={() => {
            void invoke<boolean>("playback_toggle_pause")
              .then(setPaused)
              .catch(() => {});
          }}
        >
          {paused ? (
            <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
              <path d="M3.5 2L10.5 6L3.5 10V2Z" />
            </svg>
          ) : (
            <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
              <rect x="2.5" y="2" width="2.4" height="8" rx="0.6" />
              <rect x="7.1" y="2" width="2.4" height="8" rx="0.6" />
            </svg>
          )}
          <span className="ui-tooltip" role="tooltip">
            {paused ? t(lang, "playTip") : t(lang, "pauseTip")}
          </span>
        </button>
        <div className="frame-step-group" role="group" aria-label={t(lang, "frameStepGroupLabel")}>
          <button
            type="button"
            className="frame-step-btn has-tooltip"
            aria-label={t(lang, "frameStepPrev")}
            onClick={() => stepFrames(-1)}
          >
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <path d="M4 3.5v9M11.5 3.5L6.5 8l5 4.5" />
            </svg>
            <span className="ui-tooltip" role="tooltip">
              {t(lang, "frameStepPrev")}
            </span>
          </button>
          <button
            type="button"
            className="frame-step-btn has-tooltip"
            aria-label={t(lang, "frameStepNext")}
            onClick={() => stepFrames(1)}
          >
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <path d="M12 3.5v9M4.5 3.5L9.5 8l-5 4.5" />
            </svg>
            <span className="ui-tooltip" role="tooltip">
              {t(lang, "frameStepNext")}
            </span>
          </button>
        </div>
        <span className="timeline-clock mono">
          {fmtFrameTimecode(Math.max(0, playhead), fps)}{" "}
          <span className="timeline-clock-total">
            / {fmtFrameTimecode(state?.duration_us ?? 0, fps)}
          </span>
        </span>
        <span className="toolbar-sep" aria-hidden="true" />
        <button
          type="button"
          className="tl-ghost-btn has-tooltip"
          aria-label={t(lang, "splitBtnTip")}
          onClick={() =>
            void run(
              playhead >= 0 ? invoke("timeline_split", { tUs: playhead }) : Promise.resolve(),
            )
          }
          disabled={busy || !state || state.duration_us <= 0 || playhead < 0}
        >
          {t(lang, "splitBtn")}
          <span className="ui-tooltip" role="tooltip">
            {t(lang, "splitBtnTip")}
          </span>
        </button>
        <button
          type="button"
          className="tl-ghost-btn has-tooltip"
          aria-label={t(lang, "deleteBtnTip")}
          onClick={() =>
            void run(
              selected ? invoke("timeline_delete", { segmentId: selected.id }) : Promise.resolve(),
            )
          }
          disabled={busy || !selected}
        >
          {t(lang, "deleteBtn")}
          <span className="ui-tooltip" role="tooltip">
            {t(lang, "deleteBtnTip")}
          </span>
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
          type="button"
          className="tl-ghost-btn"
          onClick={() => void run(invoke("timeline_undo"))}
          disabled={busy || !state || state.undo_depth === 0}
        >
          {t(lang, "undoBtn")}
        </button>
        <button
          type="button"
          className="tl-ghost-btn"
          onClick={() => void run(invoke("timeline_redo"))}
          disabled={busy || !state || !state.can_redo}
        >
          {t(lang, "redoBtn")}
        </button>
        {hintText && <span className="timeline-hint">{hintText}</span>}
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
            style={{ cursor: pointerCursor ? "pointer" : "default" }}
            onMouseMove={onMouseMove}
            onMouseLeave={() => setPointerCursor(false)}
            onMouseDown={onMouseDown}
            onMouseUp={onMouseUp}
          />
        </div>
      </div>
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { t, trackLabel, type Lang } from "./i18n";
import type { ResolvedTheme } from "./theme";
import {
  computeAutoScrollLeft,
  createDragState,
  fmtFrameTimecode,
  readCanvasPalette,
  stepFrameUs,
} from "./timelineLogic";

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
  const clockTextRef = useRef<HTMLSpanElement>(null);
  const dragStateRef = useRef(
    createDragState<{ id: string; trackKind: string; startX: number }>(),
  );
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<{
    id: string;
    trackKind: string;
    speed: number;
    origin?: ZoomOrigin;
  } | null>(null);
  const [paused, setPaused] = useState(true);
  const [busy, setBusy] = useState(false);
  const [pointerCursor, setPointerCursor] = useState(false);
  const [viewport, setViewport] = useState({ w: 800, h: 196 });
  const [scrollPos, setScrollPos] = useState({ left: 0, top: 0 });
  const playheadRef = useRef(0);
  const pausedRef = useRef(true);
  const stateRef = useRef<TimelineStateJson | null>(null);
  const viewportWRef = useRef(800);
  const scrollLeftRef = useRef(0);
  const drawRef = useRef<() => void>(() => {});
  const rafRef = useRef<number | null>(null);
  const fps = Math.max(1, Math.round(state?.ir?.canvas?.fps ?? 60));
  const fpsRef = useRef(fps);
  pausedRef.current = paused;
  stateRef.current = state;
  viewportWRef.current = viewport.w;
  scrollLeftRef.current = scrollPos.left;
  fpsRef.current = fps;

  const palette = useMemo(() => {
    const cs =
      typeof document !== "undefined" ? window.getComputedStyle(document.documentElement) : null;
    return readCanvasPalette(theme, (name) => cs?.getPropertyValue(name) ?? "");
  }, [theme]);

  const scheduleDraw = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = window.requestAnimationFrame(() => {
      rafRef.current = null;
      drawRef.current();
    });
  }, []);

  const updatePlayheadVisual = useCallback(
    (us: number) => {
      const clamped = Math.max(0, us);
      playheadRef.current = clamped;
      if (clockTextRef.current) {
        clockTextRef.current.textContent = fmtFrameTimecode(clamped, fpsRef.current);
      }
      scheduleDraw();
    },
    [scheduleDraw],
  );

  const ensurePlayheadVisible = useCallback((us: number) => {
    const el = scrollRef.current;
    if (!el) return;
    const target = computeAutoScrollLeft(us, el.scrollLeft, viewportWRef.current, HEADER_W, PPS);
    if (target !== null) {
      el.scrollLeft = target;
    }
  }, []);

  const stepFrames = useCallback(
    (delta: number) => {
      const dur = stateRef.current?.duration_us ?? 0;
      const curFps = fpsRef.current;
      const nextUs = stepFrameUs(playheadRef.current, dur, curFps, delta);
      setPaused(true);
      pausedRef.current = true;
      updatePlayheadVisual(nextUs);
      ensurePlayheadVisible(nextUs);
      void invoke<{ position_us: number; paused: boolean }>("playback_step_frame", {
        deltaFrames: delta,
        fps: curFps,
      })
        .then((res) => {
          if (res && typeof res.position_us === "number") {
            updatePlayheadVisual(res.position_us);
            setPaused(res.paused);
          }
        })
        .catch(() => {
          void invoke("playback_seek", { tUs: nextUs }).catch(() => {});
        });
    },
    [ensurePlayheadVisible, updatePlayheadVisual],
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
      updatePlayheadVisual(pb.position_us);
      setPaused(pb.paused);
      pausedRef.current = pb.paused;
    }
  }, [updatePlayheadVisual]);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    const sub = (p: Promise<() => void>) => {
      void p
        .then((fn) => {
          if (disposed) fn();
          else unsubs.push(fn);
        })
        .catch(() => {});
    };
    // Update playhead clock + canvas via rAF (never re-renders React tree at 10 Hz).
    sub(
      listen<number>("playhead", (e) => {
        const next = Math.max(0, e.payload);
        updatePlayheadVisual(next);
        if (!pausedRef.current) {
          ensurePlayheadVisible(next);
        }
      }),
    );
    sub(
      listen<{ position_us: number; paused: boolean }>("playback_state", (e) => {
        const next = Math.max(0, e.payload.position_us);
        pausedRef.current = e.payload.paused;
        setPaused(e.payload.paused);
        updatePlayheadVisual(next);
        if (!e.payload.paused) {
          ensurePlayheadVisible(next);
        }
      }),
    );
    return () => {
      disposed = true;
      for (const fn of unsubs) fn();
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [ensurePlayheadVisible, updatePlayheadVisual]);

  // Clear stale drag state if the user releases the pointer outside the canvas.
  useEffect(() => {
    const onWindowMouseUp = () => {
      dragStateRef.current.cancel();
    };
    window.addEventListener("mouseup", onWindowMouseUp);
    return () => window.removeEventListener("mouseup", onWindowMouseUp);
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
  const drawTimeline = useCallback(() => {
    const cv = canvasRef.current;
    if (!cv) return;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const { w: vw, h: vh } = viewport;
    const { left: sx, top: sy } = scrollPos;
    const pal = palette;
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
      const px = HEADER_W + (Math.max(0, playheadRef.current) / 1e6) * PPS - sx;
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
  }, [state, selected, viewport, scrollPos, lang, palette]);

  drawRef.current = drawTimeline;
  useEffect(() => {
    drawTimeline();
  }, [drawTimeline]);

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
      updatePlayheadVisual(hit.seg.timeline_x_us);
      setSelected({ id: hit.seg.id, trackKind: "step", speed: 1 });
      return;
    }
    if (hit.ruler) {
      void invoke("playback_seek", { tUs: hit.tUs }).catch(() => {});
      updatePlayheadVisual(hit.tUs);
      return;
    }
    setSelected({
      id: hit.seg.id,
      trackKind: hit.track.kind,
      speed: hit.seg.speed,
      origin: hit.seg.origin,
    });
    if (hit.track.kind === "main_video") {
      dragStateRef.current.start({ id: hit.seg.id, trackKind: hit.track.kind, startX: hit.contentX });
    }
  };

  const onMouseUp = async (e: React.MouseEvent<HTMLCanvasElement>) => {
    const drag = dragStateRef.current.take();
    if (!drag || drag.trackKind !== "main_video") return;
    const rect = e.currentTarget.getBoundingClientRect();
    const dropPx = e.clientX - rect.left - HEADER_W + scrollLeftRef.current;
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
          <span ref={clockTextRef}>{fmtFrameTimecode(playheadRef.current, fps)}</span>{" "}
          <span className="timeline-clock-total">
            / {fmtFrameTimecode(state?.duration_us ?? 0, fps)}
          </span>
        </span>
        <span className="toolbar-sep" aria-hidden="true" />
        <button
          type="button"
          className="tl-ghost-btn has-tooltip"
          aria-label={t(lang, "splitBtnTip")}
          onClick={() => void run(invoke("timeline_split", { tUs: playheadRef.current }))}
          disabled={busy || !state || state.duration_us <= 0}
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

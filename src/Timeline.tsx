import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Lang } from "./i18n";
import type { ResolvedTheme } from "./theme";
import { drawTimelineCanvas } from "./timeline/canvasDraw.ts";
import { getTimelineLayout } from "./timeline/layout.ts";
import { TimelineToolbar } from "./timeline/Toolbar.tsx";
import {
  HEADER_W,
  PPS,
  TRACK_H,
  type SelectedSegment,
  type TimelineStateJson,
} from "./timeline/types.ts";
import { useTimelineEdgeDrag } from "./timeline/useTimelineEdgeDrag.ts";
import {
  computeAutoScrollLeft,
  fmtFrameTimecode,
  readCanvasPalette,
  stepFrameUs,
} from "./timelineLogic";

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
  const [state, setState] = useState<TimelineStateJson | null>(null);
  const [selected, setSelected] = useState<SelectedSegment | null>(null);
  const [paused, setPaused] = useState(true);
  const [busy, setBusy] = useState(false);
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

  const run = useCallback(
    async (p: Promise<unknown>) => {
      setBusy(true);
      await p.catch(() => {});
      await refresh();
      setBusy(false);
      onChanged?.();
    },
    [onChanged, refresh],
  );

  const {
    resizePreviewRef,
    hoveredRef,
    canvasCursor,
    cancelEdgeDragIfActive,
    handleMouseMove,
    handleMouseDown,
    handleMouseUp,
    handleMouseLeave,
  } = useTimelineEdgeDrag({
    canvasRef,
    timelineRef,
    playheadRef,
    scrollLeftRef,
    state,
    busy,
    scrollPos,
    setSelected,
    updatePlayheadVisual,
    scheduleDraw,
    run,
  });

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
        if (!pausedRef.current) ensurePlayheadVisible(next);
      }),
    );
    sub(
      listen<{ position_us: number; paused: boolean }>("playback_state", (e) => {
        const next = Math.max(0, e.payload.position_us);
        pausedRef.current = e.payload.paused;
        setPaused(e.payload.paused);
        updatePlayheadVisual(next);
        if (!e.payload.paused) ensurePlayheadVisible(next);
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

  // Spacebar toggles play/pause; ArrowLeft / ArrowRight step frames; Escape cancels edge drag.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && cancelEdgeDragIfActive()) {
        e.preventDefault();
        return;
      }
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
      if (e.code !== "Space" || e.repeat || target?.tagName === "BUTTON") return;
      e.preventDefault();
      void invoke<boolean>("playback_toggle_pause")
        .then(setPaused)
        .catch(() => {});
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [cancelEdgeDragIfActive, stepFrames]);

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

  const drawTimeline = useCallback(() => {
    const cv = canvasRef.current;
    const ctx = cv?.getContext("2d");
    if (!cv || !ctx) return;
    drawTimelineCanvas({
      ctx,
      dpr: window.devicePixelRatio || 1,
      viewport,
      scrollPos,
      state,
      selected,
      hovered: hoveredRef.current,
      resizePreview: resizePreviewRef.current,
      playheadUs: playheadRef.current,
      lang,
      palette,
    });
  }, [hoveredRef, lang, palette, resizePreviewRef, scrollPos, selected, state, viewport]);

  drawRef.current = drawTimeline;
  useEffect(() => {
    drawTimeline();
  }, [drawTimeline]);

  const { tracksTop, laneTracks } = getTimelineLayout(state);
  const contentW = Math.max(
    viewport.w,
    HEADER_W + Math.ceil(((state?.duration_us ?? 0) / 1e6) * PPS) + 120,
  );
  const contentH = Math.max(viewport.h, tracksTop + laneTracks.length * TRACK_H + 8);

  return (
    <div className="timeline" ref={timelineRef} tabIndex={-1}>
      <TimelineToolbar
        lang={lang}
        paused={paused}
        busy={busy}
        fps={fps}
        initialPlayheadUs={playheadRef.current}
        clockTextRef={clockTextRef}
        state={state}
        selected={selected}
        onTogglePause={() => {
          void invoke<boolean>("playback_toggle_pause")
            .then(setPaused)
            .catch(() => {});
        }}
        onStepFrames={stepFrames}
        onSplit={() => void run(invoke("timeline_split", { tUs: playheadRef.current }))}
        onDelete={() =>
          void run(
            selected ? invoke("timeline_delete", { segmentId: selected.id }) : Promise.resolve(),
          )
        }
        onChangeSpeed={(segmentId, speed) => {
          setSelected((prev) => (prev ? { ...prev, speed } : null));
          void run(invoke("timeline_set_speed", { segmentId, speed }));
        }}
        onUndo={() => void run(invoke("timeline_undo"))}
        onRedo={() => void run(invoke("timeline_redo"))}
      />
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
            style={{ cursor: canvasCursor }}
            onMouseMove={handleMouseMove}
            onMouseLeave={handleMouseLeave}
            onMouseDown={handleMouseDown}
            onMouseUp={handleMouseUp}
          />
        </div>
      </div>
    </div>
  );
}

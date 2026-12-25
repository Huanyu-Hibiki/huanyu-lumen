import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { createDragState } from "../timelineLogic";
import {
  computeResizedSourceRange,
  snapTimelineUs,
  sourceRangeToTimelineRange,
  type EdgeSide,
  type MainMediaSegment,
  type NeighborBoundsSource,
} from "./edgeDrag.ts";
import {
  collectSnapTargets,
  extractMainMediaSegments,
  getSegmentSourceInfo,
  hitTestTimeline,
} from "./layout.ts";
import {
  DRAG_THRESHOLD_PX,
  HEADER_W,
  MIN_CUE_DURATION_US,
  PPS,
  SNAP_PX,
  type HoveredSegment,
  type ResizePreview,
  type SelectedSegment,
  type TimelineStateJson,
} from "./types.ts";

type ActiveDrag =
  | { kind: "reorder"; id: string; startX: number }
  | {
      kind: "edge";
      id: string;
      trackKind: "subtitle" | "step";
      edge: EdgeSide;
      materialId: string;
      initialSource: [number, number];
      materialDurationUs?: number;
      neighborBounds: NeighborBoundsSource;
      mainMediaSegments: MainMediaSegment[];
      snapTargetsUs: number[];
    };

export type CanvasCursor = "default" | "pointer" | "ew-resize";

interface UseTimelineEdgeDragOptions {
  canvasRef: RefObject<HTMLCanvasElement | null>;
  timelineRef: RefObject<HTMLDivElement | null>;
  playheadRef: RefObject<number>;
  scrollLeftRef: RefObject<number>;
  state: TimelineStateJson | null;
  busy: boolean;
  scrollPos: { left: number; top: number };
  setSelected: (sel: SelectedSegment | null) => void;
  updatePlayheadVisual: (us: number) => void;
  scheduleDraw: () => void;
  run: (p: Promise<unknown>) => Promise<void>;
}

/** Manages pointer hover, subtitle/step edge resizing, and `main_video` drag-reorder. */
export function useTimelineEdgeDrag({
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
}: UseTimelineEdgeDragOptions) {
  const dragStateRef = useRef(createDragState<ActiveDrag>());
  const resizePreviewRef = useRef<ResizePreview | null>(null);
  const hoveredRef = useRef<HoveredSegment | null>(null);
  const prevBodyCursorRef = useRef<string | null>(null);
  const [canvasCursor, setCanvasCursor] = useState<CanvasCursor>("default");

  const restoreBodyCursor = useCallback(() => {
    if (prevBodyCursorRef.current !== null) {
      document.body.style.cursor = prevBodyCursorRef.current;
      prevBodyCursorRef.current = null;
    }
  }, []);

  const clearEdgeDrag = useCallback(() => {
    resizePreviewRef.current = null;
    restoreBodyCursor();
    setCanvasCursor("default");
    scheduleDraw();
  }, [restoreBodyCursor, scheduleDraw]);

  const cancelEdgeDragIfActive = useCallback(() => {
    if (dragStateRef.current.current()?.kind !== "edge") return false;
    dragStateRef.current.cancel();
    clearEdgeDrag();
    return true;
  }, [clearEdgeDrag]);

  useEffect(() => restoreBodyCursor, [restoreBodyCursor]);

  useEffect(() => {
    cancelEdgeDragIfActive();
  }, [state, cancelEdgeDragIfActive]);

  useEffect(() => {
    const onWindowMouseMove = (e: MouseEvent) => {
      const drag = dragStateRef.current.current();
      const cv = canvasRef.current;
      if (!drag || drag.kind !== "edge" || !cv) return;
      const rect = cv.getBoundingClientRect();
      const contentX = e.clientX - rect.left - HEADER_W + scrollLeftRef.current;
      const candidateUs = Math.round((contentX / PPS) * 1e6);
      const snappedUs = snapTimelineUs(candidateUs, drag.snapTargetsUs, PPS, SNAP_PX);
      const nextSource = computeResizedSourceRange(
        drag.edge,
        drag.initialSource,
        snappedUs,
        drag.mainMediaSegments,
        drag.neighborBounds,
        MIN_CUE_DURATION_US,
        drag.materialDurationUs,
        drag.materialId,
      );
      const tlRange = sourceRangeToTimelineRange(
        drag.mainMediaSegments,
        nextSource,
        drag.materialId,
      );
      if (tlRange) {
        resizePreviewRef.current = {
          id: drag.id,
          trackKind: drag.trackKind,
          timelineXUs: tlRange[0],
          timelineWUs: tlRange[1] - tlRange[0],
          source: nextSource,
          edge: drag.edge,
        };
        scheduleDraw();
      }
    };

    const onWindowMouseUp = () => {
      const active = dragStateRef.current.current();
      if (active?.kind === "edge") {
        dragStateRef.current.take();
        const preview = resizePreviewRef.current;
        clearEdgeDrag();
        if (
          preview &&
          (preview.source[0] !== active.initialSource[0] ||
            preview.source[1] !== active.initialSource[1])
        ) {
          const [startUs, endUs] = preview.source;
          const cmd =
            active.trackKind === "subtitle"
              ? invoke("timeline_set_subtitle_range", { cueId: active.id, startUs, endUs })
              : invoke("timeline_set_step_range", { stepId: active.id, startUs, endUs });
          void run(cmd);
        }
        return;
      }
      dragStateRef.current.cancel();
    };

    const onWindowBlur = () => {
      if (dragStateRef.current.current()?.kind === "edge") {
        dragStateRef.current.take();
        clearEdgeDrag();
      }
    };

    window.addEventListener("mousemove", onWindowMouseMove);
    window.addEventListener("mouseup", onWindowMouseUp);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      window.removeEventListener("mousemove", onWindowMouseMove);
      window.removeEventListener("mouseup", onWindowMouseUp);
      window.removeEventListener("blur", onWindowBlur);
    };
  }, [canvasRef, clearEdgeDrag, run, scheduleDraw, scrollLeftRef]);

  const handleMouseMove = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      if (dragStateRef.current.current()?.kind === "edge") return;
      if (!state) {
        if (canvasCursor !== "default") setCanvasCursor("default");
        return;
      }
      const rect = e.currentTarget.getBoundingClientRect();
      const hit = hitTestTimeline(
        state,
        e.clientX - rect.left,
        e.clientY - rect.top,
        scrollPos,
        resizePreviewRef.current,
      );
      let nextHover: HoveredSegment | null = null;
      let nextCursor: CanvasCursor = "default";
      if (hit?.chapter) {
        nextHover = { id: hit.seg.id, edge: hit.edge };
        nextCursor = hit.edge ? "ew-resize" : "pointer";
      } else if (hit && hit.ruler) {
        nextCursor = "pointer";
      } else if (hit && (hit.track.kind === "subtitle" || hit.track.kind === "step")) {
        nextHover = { id: hit.seg.id, edge: hit.edge };
        nextCursor = hit.edge ? "ew-resize" : "default";
      }
      const prevHover = hoveredRef.current;
      if (prevHover?.id !== nextHover?.id || prevHover?.edge !== nextHover?.edge) {
        hoveredRef.current = nextHover;
        scheduleDraw();
      }
      if (nextCursor !== canvasCursor) setCanvasCursor(nextCursor);
    },
    [canvasCursor, scheduleDraw, scrollPos, state],
  );

  const handleMouseDown = useCallback(
    (e: React.MouseEvent<HTMLCanvasElement>) => {
      const active = document.activeElement as HTMLElement | null;
      if (active && active !== timelineRef.current && active.tagName === "BUTTON") active.blur();
      timelineRef.current?.focus({ preventScroll: true });
      const rect = e.currentTarget.getBoundingClientRect();
      const hit = hitTestTimeline(
        state,
        e.clientX - rect.left,
        e.clientY - rect.top,
        scrollPos,
        resizePreviewRef.current,
      );
      if (!hit) {
        setSelected(null);
        return;
      }
      if (
        hit.chapter ||
        (!hit.ruler && (hit.track.kind === "subtitle" || hit.track.kind === "step"))
      ) {
        const trackKind: "subtitle" | "step" = hit.chapter
          ? "step"
          : (hit.track.kind as "subtitle" | "step");
        if (hit.edge && !busy) {
          const info = getSegmentSourceInfo(state, trackKind, hit.seg.id);
          const mainMediaSegments = extractMainMediaSegments(state);
          if (info && mainMediaSegments.length > 0) {
            setSelected({ id: hit.seg.id, trackKind, speed: 1 });
            dragStateRef.current.start({
              kind: "edge",
              id: hit.seg.id,
              trackKind,
              edge: hit.edge,
              materialId: info.materialId,
              initialSource: info.source,
              materialDurationUs: info.materialDurationUs,
              neighborBounds: info.neighborBounds,
              mainMediaSegments,
              snapTargetsUs: collectSnapTargets(state, trackKind, hit.seg.id, playheadRef.current),
            });
            resizePreviewRef.current = {
              id: hit.seg.id,
              trackKind,
              timelineXUs: hit.seg.timeline_x_us,
              timelineWUs: hit.seg.timeline_w_us,
              source: info.source,
              edge: hit.edge,
            };
            prevBodyCursorRef.current = document.body.style.cursor;
            document.body.style.cursor = "ew-resize";
            setCanvasCursor("ew-resize");
            scheduleDraw();
            return;
          }
        }
        if (hit.chapter) {
          void invoke("playback_seek", { tUs: hit.seg.timeline_x_us }).catch(() => {});
          updatePlayheadVisual(hit.seg.timeline_x_us);
          setSelected({ id: hit.seg.id, trackKind: "step", speed: 1 });
          return;
        }
      }
      if (!hit.chapter && hit.ruler) {
        void invoke("playback_seek", { tUs: hit.tUs }).catch(() => {});
        updatePlayheadVisual(hit.tUs);
        return;
      }
      if (!hit.chapter && !hit.ruler) {
        setSelected({
          id: hit.seg.id,
          trackKind: hit.track.kind,
          speed: hit.seg.speed,
          origin: hit.seg.origin,
        });
        if (hit.track.kind === "main_video") {
          dragStateRef.current.start({ kind: "reorder", id: hit.seg.id, startX: hit.contentX });
        }
      }
    },
    [busy, playheadRef, scheduleDraw, scrollPos, setSelected, state, timelineRef, updatePlayheadVisual],
  );

  const handleMouseUp = useCallback(
    async (e: React.MouseEvent<HTMLCanvasElement>) => {
      const drag = dragStateRef.current.current();
      if (!drag || drag.kind !== "reorder") return;
      dragStateRef.current.take();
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
    },
    [run, scrollLeftRef],
  );

  const handleMouseLeave = useCallback(() => {
    if (dragStateRef.current.current()?.kind === "edge") return;
    if (hoveredRef.current) {
      hoveredRef.current = null;
      scheduleDraw();
    }
    setCanvasCursor("default");
  }, [scheduleDraw]);

  return {
    resizePreviewRef,
    hoveredRef,
    canvasCursor,
    cancelEdgeDragIfActive,
    handleMouseMove,
    handleMouseDown,
    handleMouseUp,
    handleMouseLeave,
  };
}

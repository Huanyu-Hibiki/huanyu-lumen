import type { ResolvedTheme } from "./theme";

export {
  computeResizedSourceRange,
  hitTestSegmentEdge,
  segmentTimelineLength,
  snapTimelineUs,
  sourceRangeToTimelineRange,
  timelineUsToSourceUs,
} from "./timeline/edgeDrag.ts";
export type {
  EdgeSide,
  MainMediaSegment,
  NeighborBoundsSource,
} from "./timeline/edgeDrag.ts";

export interface KindStyle {
  fill: string;
  stroke: string;
  text: string;
  pill?: boolean;
}

export interface CanvasPalette {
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

/** Monotonic generation counter discarding out-of-order async responses. */
export function createGenerationGuard() {
  let current = 0;
  return {
    next(): number {
      current += 1;
      return current;
    },
    isCurrent(gen: number): boolean {
      return gen === current;
    },
  };
}

/** Returns the target `scrollLeft` needed to keep `us` visible, or `null` if already in view. */
export function computeAutoScrollLeft(
  us: number,
  scrollLeft: number,
  viewportW: number,
  headerW: number,
  pps: number,
): number | null {
  const safeUs = Math.max(0, us);
  const px = headerW + (safeUs / 1e6) * pps - scrollLeft;
  if (px < headerW + 24) {
    return Math.max(0, (safeUs / 1e6) * pps - 40);
  }
  if (px > viewportW - 40) {
    return Math.max(0, (safeUs / 1e6) * pps - (viewportW - headerW - 60));
  }
  return null;
}

/** Tracks an in-flight canvas drag so window-level `mouseup` cancels stale drags. */
export function createDragState<T>() {
  let active: T | null = null;
  return {
    start(value: T) {
      active = value;
    },
    take(): T | null {
      const prev = active;
      active = null;
      return prev;
    },
    cancel() {
      active = null;
    },
    current(): T | null {
      return active;
    },
  };
}

export function fmtFrameTimecode(us: number, fps: number): string {
  const safeFps = Math.max(1, Math.round(fps));
  const totalFrames = Math.max(0, Math.round((Math.max(0, us) / 1e6) * safeFps));
  const frames = totalFrames % safeFps;
  const totalSecs = Math.floor(totalFrames / safeFps);
  const secs = totalSecs % 60;
  const mins = Math.floor(totalSecs / 60) % 60;
  const hours = Math.floor(totalSecs / 3600);
  return `${String(hours).padStart(2, "0")}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}:${String(frames).padStart(2, "0")}`;
}

export function stepFrameUs(currentUs: number, durationUs: number, fps: number, delta: number): number {
  const safeFps = Math.max(1, Math.round(fps));
  const curFrame = Math.round((Math.max(0, currentUs) / 1e6) * safeFps);
  const nextFrame = Math.max(0, curFrame + delta);
  const nextUs = Math.round((nextFrame * 1e6) / safeFps);
  return Math.max(0, Math.min(Math.max(0, durationUs), nextUs));
}

/** Reads timeline canvas colors from CSS custom properties (with safe fallbacks). */
export function readCanvasPalette(
  theme: ResolvedTheme,
  getVar: (name: string) => string,
): CanvasPalette {
  const isLight = theme === "light";
  const pick = (name: string, fallback: string) => getVar(name).trim() || fallback;
  const zoomManual: KindStyle = {
    fill: pick("--canvas-zoom-manual-fill", isLight ? "rgba(217,119,6,0.16)" : "rgba(245,158,11,0.20)"),
    stroke: pick("--canvas-playhead", isLight ? "#d97706" : "#f59e0b"),
    text: pick("--canvas-zoom-manual-text", isLight ? "#92400e" : "#fde68a"),
    pill: true,
  };
  return {
    bg: pick("--bg-timeline", isLight ? "#eef0f4" : "#0e1014"),
    rulerBg: pick("--bg-surface", isLight ? "#f7f8fa" : "#121418"),
    headerBg: pick("--bg-surface", isLight ? "#f7f8fa" : "#121418"),
    hairline: pick("--hairline", isLight ? "rgba(15,23,42,0.10)" : "rgba(255,255,255,0.08)"),
    tick: pick("--canvas-tick", isLight ? "rgba(15,23,42,0.22)" : "rgba(255,255,255,0.16)"),
    label: pick("--text-muted", isLight ? "#4b5563" : "#9aa2b1"),
    laneEven: pick("--canvas-lane-even", isLight ? "#f4f6f9" : "#12151a"),
    laneOdd: pick("--canvas-lane-odd", isLight ? "#edf0f4" : "#101318"),
    playhead: pick("--canvas-playhead", isLight ? "#d97706" : "#f59e0b"),
    playheadGlow: pick("--canvas-playhead-glow", isLight ? "rgba(217,119,6,0.45)" : "rgba(245,158,11,0.75)"),
    zoomAuto: {
      fill: pick("--canvas-zoom-auto-fill", isLight ? "rgba(2,132,199,0.10)" : "rgba(56,189,248,0.14)"),
      stroke: pick("--canvas-zoom-auto-stroke", isLight ? "#0284c7" : "#38bdf8"),
      text: pick("--canvas-zoom-auto-text", isLight ? "#075985" : "#bae6fd"),
      pill: true,
    },
    zoomManual,
    chapter: {
      bg: pick("--canvas-chapter-bg", isLight ? "#f2f4f8" : "#101216"),
      chipFill: pick("--canvas-chapter-fill", isLight ? "rgba(217,119,6,0.10)" : "rgba(245,158,11,0.10)"),
      chipStroke: pick("--canvas-chapter-stroke", isLight ? "rgba(180,83,9,0.28)" : "rgba(245,158,11,0.34)"),
      chipBar: pick("--canvas-playhead", isLight ? "#d97706" : "#f59e0b"),
      chipText: pick("--text-primary", isLight ? "#14171d" : "#e2e8f0"),
    },
    kinds: {
      main_video: {
        fill: pick("--canvas-main-fill", isLight ? "#ffffff" : "#1e2430"),
        stroke: pick("--hairline-strong", isLight ? "rgba(15,23,42,0.18)" : "rgba(255,255,255,0.14)"),
        text: pick("--text-primary", isLight ? "#14171d" : "#e2e8f0"),
      },
      camera: {
        fill: pick("--canvas-cam-fill", isLight ? "#ecfdf5" : "#182625"),
        stroke: pick("--canvas-cam-stroke", isLight ? "rgba(15,118,110,0.38)" : "rgba(45,212,191,0.32)"),
        text: pick("--canvas-cam-text", isLight ? "#115e59" : "#ccfbf1"),
      },
      audio: {
        fill: pick("--canvas-audio-fill", isLight ? "#f5f5f4" : "#201e1a"),
        stroke: pick("--canvas-audio-stroke", isLight ? "rgba(120,113,108,0.35)" : "rgba(180,150,110,0.3)"),
        text: pick("--canvas-audio-text", isLight ? "#292524" : "#e7e5e4"),
      },
      zoom: zoomManual,
      subtitle: {
        fill: pick("--canvas-sub-fill", isLight ? "#ffffff" : "#1a1e26"),
        stroke: pick("--canvas-sub-stroke", isLight ? "rgba(15,23,42,0.16)" : "rgba(148,163,184,0.22)"),
        text: pick("--canvas-sub-text", isLight ? "#1e293b" : "#d4d8e0"),
      },
      step: {
        fill: pick("--canvas-zoom-auto-fill", isLight ? "rgba(2,132,199,0.10)" : "rgba(56,189,248,0.12)"),
        stroke: pick("--canvas-zoom-auto-stroke", isLight ? "#0284c7" : "#38bdf8"),
        text: pick("--canvas-zoom-auto-text", isLight ? "#075985" : "#bae6fd"),
      },
      annotation: {
        fill: pick("--canvas-ann-fill", isLight ? "rgba(217,119,6,0.10)" : "rgba(245,158,11,0.12)"),
        stroke: pick("--canvas-ann-stroke", isLight ? "rgba(217,119,6,0.48)" : "rgba(245,158,11,0.5)"),
        text: pick("--canvas-zoom-manual-text", isLight ? "#92400e" : "#fde68a"),
      },
    },
  };
}

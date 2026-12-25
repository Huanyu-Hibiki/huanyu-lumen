import {
  hitTestSegmentEdge,
  segmentTimelineLength,
  type EdgeSide,
  type MainMediaSegment,
  type NeighborBoundsSource,
} from "./edgeDrag.ts";
import {
  CHAPTER_H,
  EDGE_HIT_PX,
  HEADER_W,
  PPS,
  RULER_H,
  TRACK_H,
  type ResizePreview,
  type SegmentView,
  type TimelineStateJson,
  type TrackView,
} from "./types.ts";

export interface SegmentSourceInfo {
  materialId: string;
  source: [number, number];
  materialDurationUs?: number;
  neighborBounds: NeighborBoundsSource;
}

export type TimelineHit =
  | { chapter: true; seg: SegmentView; edge: EdgeSide | null }
  | { chapter: false; ruler: true; tUs: number }
  | {
      chapter: false;
      ruler: false;
      track: TrackView;
      seg: SegmentView;
      contentX: number;
      edge: EdgeSide | null;
    };

export function segmentDisplayRange(
  seg: SegmentView,
  preview: ResizePreview | null,
): { xUs: number; wUs: number } {
  if (preview && preview.id === seg.id) {
    return { xUs: preview.timelineXUs, wUs: preview.timelineWUs };
  }
  return { xUs: seg.timeline_x_us, wUs: seg.timeline_w_us };
}

export function chapterChipBounds(
  stepSegments: SegmentView[],
  index: number,
  scrollLeft: number,
  preview: ResizePreview | null = null,
): { x: number; w: number } {
  const seg = stepSegments[index];
  const next = stepSegments[index + 1];
  const curRange = segmentDisplayRange(seg, preview);
  const nextRange = next ? segmentDisplayRange(next, preview) : null;
  const x = HEADER_W + (curRange.xUs / 1e6) * PPS - scrollLeft;
  const nextX = nextRange ? HEADER_W + (nextRange.xUs / 1e6) * PPS - scrollLeft : Infinity;
  const rawW = Math.max((curRange.wUs / 1e6) * PPS - 2, 56);
  const w = Math.max(24, Math.min(rawW, nextX - x - 3));
  return { x, w };
}

export function getTimelineLayout(state: TimelineStateJson | null) {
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

export function extractMainMediaSegments(state: TimelineStateJson | null): MainMediaSegment[] {
  const mainTrack = state?.ir?.tracks?.find((tr) => tr.kind === "main_video");
  if (!mainTrack) return [];
  const result: MainMediaSegment[] = [];
  for (const seg of mainTrack.segments) {
    if (
      Array.isArray(seg.source) &&
      seg.source.length === 2 &&
      typeof seg.speed === "number" &&
      Number.isFinite(seg.speed)
    ) {
      result.push({
        material_id: seg.material_id,
        source: [seg.source[0], seg.source[1]],
        speed: seg.speed,
      });
    }
  }
  return result;
}

export function getSegmentSourceInfo(
  state: TimelineStateJson | null,
  trackKind: "subtitle" | "step",
  segmentId: string,
): SegmentSourceInfo | null {
  const irTrack = state?.ir?.tracks?.find((tr) => tr.kind === trackKind);
  if (!irTrack) return null;
  const target = irTrack.segments.find((s) => s.id === segmentId);
  const matId = target?.anchor?.material_id;
  const src = target?.anchor?.source;
  if (!target || !matId || !Array.isArray(src) || src.length !== 2) {
    return null;
  }
  const siblings = irTrack.segments
    .filter(
      (s): s is typeof s & { anchor: { material_id: string; source: [number, number] } } =>
        s.anchor?.material_id === matId &&
        Array.isArray(s.anchor.source) &&
        s.anchor.source.length === 2,
    )
    .sort((a, b) => {
      if (a.anchor.source[0] !== b.anchor.source[0]) {
        return a.anchor.source[0] - b.anchor.source[0];
      }
      if (a.anchor.source[1] !== b.anchor.source[1]) {
        return a.anchor.source[1] - b.anchor.source[1];
      }
      return a.id.localeCompare(b.id);
    });
  const idx = siblings.findIndex((s) => s.id === segmentId);
  const neighborBounds: NeighborBoundsSource = {};
  if (idx > 0) {
    neighborBounds.minStart = Math.min(src[0], siblings[idx - 1].anchor.source[1]);
  }
  if (idx >= 0 && idx < siblings.length - 1) {
    neighborBounds.maxEnd = Math.max(src[1], siblings[idx + 1].anchor.source[0]);
  }
  const rawDur = state?.ir?.materials?.[matId]?.duration_us;
  const materialDurationUs = typeof rawDur === "number" && Number.isFinite(rawDur) ? rawDur : undefined;
  return {
    materialId: matId,
    source: [src[0], src[1]],
    materialDurationUs,
    neighborBounds,
  };
}

export function collectSnapTargets(
  state: TimelineStateJson | null,
  trackKind: "subtitle" | "step",
  excludeSegmentId: string,
  playheadUs: number,
): number[] {
  const targets: number[] = [0, Math.max(0, Math.round(playheadUs))];
  let cursorUs = 0;
  for (const seg of extractMainMediaSegments(state)) {
    targets.push(cursorUs);
    cursorUs += segmentTimelineLength(seg.source, seg.speed);
    targets.push(cursorUs);
  }
  const track = state?.tracks.find((tr) => tr.kind === trackKind);
  if (track) {
    for (const seg of track.segments) {
      if (seg.id === excludeSegmentId || seg.timeline_w_us <= 0) continue;
      targets.push(seg.timeline_x_us);
      targets.push(seg.timeline_x_us + seg.timeline_w_us);
    }
  }
  return targets;
}

export function hitTestTimeline(
  state: TimelineStateJson | null,
  localX: number,
  localY: number,
  scrollPos: { left: number; top: number },
  preview: ResizePreview | null = null,
): TimelineHit | null {
  if (!state || localX < HEADER_W) return null;
  const { stepSegments, chapterH, tracksTop, laneTracks } = getTimelineLayout(state);

  if (chapterH > 0 && localY < chapterH) {
    for (let i = 0; i < stepSegments.length; i += 1) {
      const { x, w } = chapterChipBounds(stepSegments, i, scrollPos.left, preview);
      if (localX >= x && localX <= x + w) {
        const edge = hitTestSegmentEdge(localX, x, w, EDGE_HIT_PX);
        return { chapter: true, seg: stepSegments[i], edge };
      }
    }
    return null;
  }

  const contentX = localX - HEADER_W + scrollPos.left;
  if (localY < tracksTop) {
    return {
      chapter: false,
      ruler: true,
      tUs: Math.max(0, Math.round((contentX / PPS) * 1e6)),
    };
  }

  const contentY = localY - tracksTop + scrollPos.top;
  const row = Math.floor(contentY / TRACK_H);
  const track = laneTracks[row];
  if (!track) return null;

  for (const seg of track.segments) {
    if (seg.timeline_w_us <= 0) continue;
    const { xUs, wUs } = segmentDisplayRange(seg, preview);
    const x = HEADER_W + (xUs / 1e6) * PPS - scrollPos.left;
    const w = Math.max((wUs / 1e6) * PPS, 8);
    if (localX >= x && localX <= x + w) {
      const isResizable = track.kind === "subtitle" || track.kind === "step";
      const edge = isResizable ? hitTestSegmentEdge(localX, x, w, EDGE_HIT_PX) : null;
      return { chapter: false, ruler: false, track, seg, contentX, edge };
    }
  }
  return null;
}

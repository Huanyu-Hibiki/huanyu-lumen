export type EdgeSide = "left" | "right";

export interface MainMediaSegment {
  material_id?: string;
  source: [number, number];
  speed: number;
}

export interface NeighborBoundsSource {
  minStart?: number;
  maxEnd?: number;
}

function clamp(value: number, lo: number, hi: number): number {
  if (value < lo) return lo;
  if (value > hi) return hi;
  return value;
}

/** Mirrors `lumen_ir::projection::segment_timeline_length`. */
export function segmentTimelineLength(source: [number, number], speed: number): number {
  if (!Number.isFinite(speed) || speed <= 0) {
    return 0;
  }
  const span = Math.max(0, source[1] - source[0]);
  return Math.max(0, Math.round(span / speed));
}

/**
 * Detects whether `localX` falls on a segment's left or right resize handle.
 * On narrow blocks (`segW <= 16`), shrinks the edge zone proportionally so center click selects.
 */
export function hitTestSegmentEdge(
  localX: number,
  segX: number,
  segW: number,
  edgePx = 6,
): EdgeSide | null {
  if (!Number.isFinite(localX) || !Number.isFinite(segX) || segW < 4 || edgePx <= 0) {
    return null;
  }
  if (localX < segX || localX > segX + segW) {
    return null;
  }
  const zone =
    segW <= 16 ? Math.max(1, Math.min(edgePx, segW * 0.25)) : Math.min(edgePx, segW / 2 - 1);
  if (localX - segX <= zone) return "left";
  if (segX + segW - localX <= zone) return "right";
  return null;
}

/** Snaps `candidateUs` to the nearest target within `snapPx` pixels at scale `pps`. */
export function snapTimelineUs(
  candidateUs: number,
  snapTargetsUs: readonly number[],
  pps: number,
  snapPx = 8,
): number {
  if (!Number.isFinite(candidateUs) || !Number.isFinite(pps) || pps <= 0 || snapPx <= 0) {
    return candidateUs;
  }
  const thresholdUs = (snapPx / pps) * 1e6;
  let bestTarget = candidateUs;
  let bestDist = thresholdUs + Number.EPSILON;
  for (const target of snapTargetsUs) {
    if (!Number.isFinite(target)) continue;
    const dist = Math.abs(target - candidateUs);
    if (dist <= thresholdUs && dist < bestDist) {
      bestDist = dist;
      bestTarget = target;
    }
  }
  return bestTarget;
}

/**
 * Exact JS mirror of `lumen_ir::projection::project_timeline_to_source`.
 * Segments are half-open `[start, end)` except the last segment, which is closed.
 */
export function timelineUsToSourceUs(
  mainMediaSegments: readonly MainMediaSegment[],
  timelineUs: number,
  materialDurationUs?: number,
  materialId?: string,
): number | null {
  if (!Number.isFinite(timelineUs) || timelineUs < 0 || mainMediaSegments.length === 0) {
    return null;
  }
  const maxMat =
    materialDurationUs !== undefined && Number.isFinite(materialDurationUs)
      ? Math.max(0, Math.round(materialDurationUs))
      : undefined;
  const lastIdx = mainMediaSegments.length - 1;
  let cursorUs = 0;
  for (let idx = 0; idx < mainMediaSegments.length; idx += 1) {
    const seg = mainMediaSegments[idx];
    const dur = segmentTimelineLength(seg.source, seg.speed);
    const endUs = cursorUs + dur;
    const inside =
      idx === lastIdx
        ? timelineUs >= cursorUs && timelineUs <= endUs
        : timelineUs >= cursorUs && timelineUs < endUs;
    const matMatches =
      materialId === undefined || seg.material_id === undefined || seg.material_id === materialId;
    if (inside && matMatches) {
      const speed = Number.isFinite(seg.speed) && seg.speed > 0 ? seg.speed : 0;
      const offset = Math.max(0, Math.round((timelineUs - cursorUs) * speed));
      const clampedSeg = clamp(seg.source[0] + offset, seg.source[0], seg.source[1]);
      return maxMat !== undefined ? clamp(clampedSeg, 0, maxMat) : clampedSeg;
    }
    cursorUs = endUs;
  }
  return null;
}

function projectSourceUsToTimeline(
  mainMediaSegments: readonly MainMediaSegment[],
  sourceUs: number,
  materialId?: string,
): number | null {
  let cursorUs = 0;
  for (const seg of mainMediaSegments) {
    const matMatches =
      materialId === undefined || seg.material_id === undefined || seg.material_id === materialId;
    if (matMatches && sourceUs >= seg.source[0] && sourceUs <= seg.source[1]) {
      const speed = Number.isFinite(seg.speed) && seg.speed > 0 ? seg.speed : 0;
      const offset = speed > 0 ? Math.max(0, Math.round((sourceUs - seg.source[0]) / speed)) : 0;
      return cursorUs + offset;
    }
    cursorUs += segmentTimelineLength(seg.source, seg.speed);
  }
  return null;
}

/** Projects a Source Time `[start, end]` span onto Timeline Time for live preview rendering. */
export function sourceRangeToTimelineRange(
  mainMediaSegments: readonly MainMediaSegment[],
  sourceRange: [number, number],
  materialId?: string,
): [number, number] | null {
  const start = projectSourceUsToTimeline(mainMediaSegments, sourceRange[0], materialId);
  const end = projectSourceUsToTimeline(mainMediaSegments, sourceRange[1], materialId);
  if (start === null || end === null || end <= start) {
    return null;
  }
  return [start, end];
}

/**
 * Computes a clamped, valid Source Time `[start_us, end_us]` after dragging `edge` to
 * `proposedTimelineUs` across split and variable-speed `main_video` segments.
 */
export function computeResizedSourceRange(
  edge: EdgeSide,
  currentSource: [number, number],
  proposedTimelineUs: number,
  mainMediaSegments: readonly MainMediaSegment[],
  neighborBoundsSource: NeighborBoundsSource,
  minDurationUs = 100_000,
  materialDurationUs?: number,
  materialId?: string,
): [number, number] {
  const fallback: [number, number] = [currentSource[0], currentSource[1]];
  if (!Number.isFinite(proposedTimelineUs) || mainMediaSegments.length === 0) {
    return fallback;
  }
  const totalTimelineUs = mainMediaSegments.reduce(
    (sum, seg) => sum + segmentTimelineLength(seg.source, seg.speed),
    0,
  );
  if (totalTimelineUs <= 0) {
    return fallback;
  }
  const clampedTimelineUs = clamp(Math.round(proposedTimelineUs), 0, totalTimelineUs);
  const mappedSource = timelineUsToSourceUs(
    mainMediaSegments,
    clampedTimelineUs,
    materialDurationUs,
    materialId,
  );
  if (mappedSource === null) {
    return fallback;
  }
  const maxMat =
    materialDurationUs !== undefined && Number.isFinite(materialDurationUs)
      ? Math.max(0, Math.round(materialDurationUs))
      : Number.MAX_SAFE_INTEGER;
  const effectiveMinStart = Math.max(0, Math.round(neighborBoundsSource.minStart ?? 0));
  const effectiveMaxEnd = Math.min(maxMat, Math.round(neighborBoundsSource.maxEnd ?? maxMat));
  const safeMin = Math.max(1, Math.round(minDurationUs));

  if (edge === "left") {
    const end = clamp(Math.round(currentSource[1]), 0, maxMat);
    const lower = Math.min(end, effectiveMinStart);
    const upper = Math.max(lower, end - safeMin);
    const start = clamp(Math.round(mappedSource), lower, upper);
    return start < end ? [start, end] : fallback;
  }

  const start = clamp(Math.round(currentSource[0]), 0, maxMat);
  const upper = Math.max(start, effectiveMaxEnd);
  const lower = Math.min(upper, start + safeMin);
  const end = clamp(Math.round(mappedSource), lower, upper);
  return end > start ? [start, end] : fallback;
}

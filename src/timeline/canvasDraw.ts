import { trackLabel, type Lang } from "../i18n";
import type { CanvasPalette } from "../timelineLogic";
import type { EdgeSide } from "./edgeDrag.ts";
import { chapterChipBounds, getTimelineLayout, segmentDisplayRange } from "./layout.ts";
import {
  HEADER_W,
  IDLE_TRACK_KINDS,
  PPS,
  RULER_H,
  TRACK_H,
  type HoveredSegment,
  type ResizePreview,
  type SelectedSegment,
  type TimelineStateJson,
} from "./types.ts";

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

function drawResizeHandles(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  defaultColor: string,
  activeColor: string,
  activeEdge: EdgeSide | null,
) {
  if (w < 8) return;
  const tickH = Math.max(6, h - 8);
  const tickY = y + (h - tickH) / 2;
  ctx.fillStyle = activeEdge === "left" ? activeColor : defaultColor;
  ctx.fillRect(x + 2, tickY, 2, tickH);
  ctx.fillStyle = activeEdge === "right" ? activeColor : defaultColor;
  ctx.fillRect(x + w - 4, tickY, 2, tickH);
}

export interface DrawTimelineParams {
  ctx: CanvasRenderingContext2D;
  dpr: number;
  viewport: { w: number; h: number };
  scrollPos: { left: number; top: number };
  state: TimelineStateJson | null;
  selected: SelectedSegment | null;
  hovered: HoveredSegment | null;
  resizePreview: ResizePreview | null;
  playheadUs: number;
  lang: Lang;
  palette: CanvasPalette;
}

/** Draws only the visible slice of the timeline inside the viewport canvas. */
export function drawTimelineCanvas({
  ctx,
  dpr,
  viewport,
  scrollPos,
  state,
  selected,
  hovered,
  resizePreview,
  playheadUs,
  lang,
  palette: pal,
}: DrawTimelineParams) {
  const { w: vw, h: vh } = viewport;
  const { left: sx, top: sy } = scrollPos;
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
      const { x, w } = chapterChipBounds(stepSegments, idx, sx, resizePreview);
      if (x + w < HEADER_W || x > vw) return;
      const isSel = selected?.id === seg.id;
      const isPreview = resizePreview?.id === seg.id;
      const isHover = hovered?.id === seg.id;
      const chipY = 2;
      const chipH = chapterH - 4;
      drawRoundedRect(ctx, x, chipY, w, chipH, 4);
      ctx.fillStyle = pal.chapter.chipFill;
      ctx.fill();
      ctx.strokeStyle = isSel || isPreview ? pal.playhead : pal.chapter.chipStroke;
      ctx.lineWidth = isSel || isPreview ? 1.6 : 1;
      ctx.stroke();

      // 2px left accent bar inside the chip.
      ctx.fillStyle = pal.chapter.chipBar;
      ctx.fillRect(x + 1, chipY + 2, 2, Math.max(0, chipH - 4));

      if (isSel || isHover || isPreview) {
        const activeEdge = isPreview ? resizePreview.edge : isHover ? hovered.edge : null;
        drawResizeHandles(
          ctx,
          x,
          chipY,
          w,
          chipH,
          pal.chapter.chipStroke,
          pal.playhead,
          activeEdge,
        );
      }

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
  for (let sec = firstSec; sec <= lastSec; sec += 1) {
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
    const px = HEADER_W + (Math.max(0, playheadUs) / 1e6) * PPS - sx;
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
      const { xUs, wUs } = segmentDisplayRange(seg, resizePreview);
      const x = HEADER_W + (xUs / 1e6) * PPS - sx;
      const w = Math.max((wUs / 1e6) * PPS, 8);
      if (x + w < HEADER_W || x > vw) continue;
      const isSel = selected?.id === seg.id;
      const isPreview = resizePreview?.id === seg.id;
      const isHover = hovered?.id === seg.id;
      const isZoom = track.kind === "zoom";
      const isResizable = track.kind === "subtitle" || track.kind === "step";
      const isAutoZoom = isZoom && seg.origin === "semantic_auto";
      const st = isZoom ? (isAutoZoom ? pal.zoomAuto : pal.zoomManual) : baseStyle;

      const segY = y + 4;
      const segH = TRACK_H - 8;
      drawRoundedRect(ctx, x, segY, w, segH, st.pill ? segH / 2 : 4);
      ctx.fillStyle = st.fill;
      ctx.fill();
      ctx.strokeStyle = isSel || isPreview ? pal.playhead : st.stroke;
      if (isAutoZoom) {
        ctx.lineWidth = isSel ? 1.8 : 1.2;
        ctx.setLineDash([4, 3]);
      } else if (isZoom) {
        ctx.lineWidth = isSel ? 2.0 : 1.4;
        ctx.setLineDash([]);
      } else {
        ctx.lineWidth = isSel || isPreview ? 1.8 : 1;
        ctx.setLineDash([]);
      }
      ctx.stroke();
      ctx.setLineDash([]);

      if (isResizable && (isSel || isHover || isPreview)) {
        const activeEdge = isPreview ? resizePreview.edge : isHover ? hovered.edge : null;
        drawResizeHandles(ctx, x, segY, w, segH, st.stroke, pal.playhead, activeEdge);
      }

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
}

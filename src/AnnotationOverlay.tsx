import { useEffect, useRef, useState } from "react";
import { t, type Lang, type StringKey } from "./i18n";

export type AnnotationKindStr = "blur" | "mosaic" | "highlight" | "arrow";

export interface ActiveAnnotation {
  id: string;
  kind: AnnotationKindStr;
  slot_rect: [number, number, number, number];
  color: string;
  strength: number;
  source_start_us: number;
  source_end_us: number;
}

export const ANNOTATION_COLORS = [
  "#f59e0b",
  "#ef4444",
  "#22c55e",
  "#38bdf8",
  "#ffffff",
  "#14171d",
] as const;

const STROKE_PRESETS: { value: number; barPx: number; labelKey: StringKey }[] = [
  { value: 0.2, barPx: 1.5, labelKey: "annPresetThin" },
  { value: 0.45, barPx: 2.5, labelKey: "annPresetMedium" },
  { value: 0.72, barPx: 4, labelKey: "annPresetBold" },
  { value: 1.0, barPx: 5.5, labelKey: "annPresetHeavy" },
];

const INTENSITY_PRESETS: { value: number; labelKey: StringKey }[] = [
  { value: 0.25, labelKey: "annIntensityLow" },
  { value: 0.5, labelKey: "annIntensityMid" },
  { value: 0.75, labelKey: "annIntensityHigh" },
  { value: 1.0, labelKey: "annIntensityMax" },
];

const BOX_HANDLES = ["nw", "n", "ne", "e", "se", "s", "sw", "w"] as const;
type BoxHandle = (typeof BOX_HANDLES)[number];
type DragMode =
  | { kind: "move"; ann: ActiveAnnotation; startX: number; startY: number; orig: [number, number, number, number] }
  | { kind: "resize"; ann: ActiveAnnotation; handle: BoxHandle; startX: number; startY: number; orig: [number, number, number, number] }
  | { kind: "arrow-end"; ann: ActiveAnnotation; endpoint: "start" | "end"; orig: [number, number, number, number] };

const MIN_BOX = 0.025;

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function kindLabel(lang: Lang, kind: AnnotationKindStr): string {
  switch (kind) {
    case "mosaic":
      return t(lang, "toolMosaic");
    case "blur":
      return t(lang, "toolBlur");
    case "highlight":
      return t(lang, "toolHighlight");
    case "arrow":
      return t(lang, "toolArrow");
  }
}

function closestPreset(presets: { value: number }[], value: number): number {
  let best = presets[0].value;
  let dist = Math.abs(best - value);
  for (const p of presets) {
    const d = Math.abs(p.value - value);
    if (d < dist) {
      dist = d;
      best = p.value;
    }
  }
  return best;
}

export function AnnotationOverlay({
  annotations,
  selectedId,
  staticPreview = false,
  onSelect,
  onCommitRect,
}: {
  annotations: ActiveAnnotation[];
  selectedId: string | null;
  staticPreview?: boolean;
  onSelect: (id: string) => void;
  onCommitRect: (id: string, rect: [number, number, number, number]) => void;
}) {
  const overlayRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<DragMode | null>(null);
  const [draft, setDraft] = useState<{ id: string; rect: [number, number, number, number] } | null>(null);

  useEffect(() => {
    const onMove = (e: PointerEvent) => {
      const drag = dragRef.current;
      const el = overlayRef.current;
      if (!drag || !el) return;
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return;
      const px = clamp((e.clientX - r.left) / r.width, 0, 1);
      const py = clamp((e.clientY - r.top) / r.height, 0, 1);

      let next: [number, number, number, number];
      if (drag.kind === "arrow-end") {
        next = [...drag.orig];
        if (drag.endpoint === "start") {
          next[0] = px;
          next[1] = py;
        } else {
          next[2] = px;
          next[3] = py;
        }
      } else {
        const dx = (e.clientX - drag.startX) / r.width;
        const dy = (e.clientY - drag.startY) / r.height;
        if (drag.kind === "move") {
          if (drag.ann.kind === "arrow") {
            const [x0, y0, x1, y1] = drag.orig;
            const minDx = -Math.min(x0, x1);
            const maxDx = 1 - Math.max(x0, x1);
            const minDy = -Math.min(y0, y1);
            const maxDy = 1 - Math.max(y0, y1);
            const cdx = clamp(dx, minDx, maxDx);
            const cdy = clamp(dy, minDy, maxDy);
            next = [x0 + cdx, y0 + cdy, x1 + cdx, y1 + cdy];
          } else {
            const [ox, oy, ow, oh] = drag.orig;
            next = [clamp(ox + dx, 0, 1 - ow), clamp(oy + dy, 0, 1 - oh), ow, oh];
          }
        } else {
          const [ox, oy, ow, oh] = drag.orig;
          let left = ox;
          let top = oy;
          let right = ox + ow;
          let bottom = oy + oh;
          if (drag.handle.includes("w")) left = clamp(ox + dx, 0, right - MIN_BOX);
          if (drag.handle.includes("e")) right = clamp(ox + ow + dx, left + MIN_BOX, 1);
          if (drag.handle.includes("n")) top = clamp(oy + dy, 0, bottom - MIN_BOX);
          if (drag.handle.includes("s")) bottom = clamp(oy + oh + dy, top + MIN_BOX, 1);
          next = [left, top, right - left, bottom - top];
        }
      }
      setDraft({ id: drag.ann.id, rect: next });
    };

    const onUp = () => {
      const drag = dragRef.current;
      dragRef.current = null;
      if (!drag) return;
      setDraft((curr) => {
        if (curr && curr.id === drag.ann.id) {
          const moved = curr.rect.some((v, i) => Math.abs(v - drag.orig[i]) > 1e-4);
          if (moved) onCommitRect(drag.ann.id, curr.rect);
        }
        return null;
      });
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
  }, [onCommitRect]);

  const startMove = (e: React.PointerEvent, ann: ActiveAnnotation) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    onSelect(ann.id);
    dragRef.current = {
      kind: "move",
      ann,
      startX: e.clientX,
      startY: e.clientY,
      orig: [...ann.slot_rect],
    };
  };

  const startResize = (e: React.PointerEvent, ann: ActiveAnnotation, handle: BoxHandle) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    onSelect(ann.id);
    dragRef.current = {
      kind: "resize",
      ann,
      handle,
      startX: e.clientX,
      startY: e.clientY,
      orig: [...ann.slot_rect],
    };
  };

  const startArrowEnd = (e: React.PointerEvent, ann: ActiveAnnotation, endpoint: "start" | "end") => {
    if (e.button !== 0) return;
    e.stopPropagation();
    onSelect(ann.id);
    dragRef.current = {
      kind: "arrow-end",
      ann,
      endpoint,
      orig: [...ann.slot_rect],
    };
  };

  return (
    <div className="ann-overlay" ref={overlayRef}>
      {annotations.map((ann) => {
        const rect = draft?.id === ann.id ? draft.rect : ann.slot_rect;
        const isSel = selectedId === ann.id;
        if (ann.kind === "arrow") {
          const [x0, y0, x1, y1] = rect;
          const strokePx = 2.2 + 5.2 * ann.strength;
          const dx = x1 - x0;
          const dy = y1 - y0;
          const len = Math.max(Math.hypot(dx, dy), 0.001);
          const ux = dx / len;
          const uy = dy / len;
          const head = Math.min(len * 0.45, 0.028 + 0.026 * ann.strength);
          const bx = x1 - ux * head;
          const by = y1 - uy * head;
          const px = -uy * head * 0.46;
          const py = ux * head * 0.46;
          return (
            <svg
              key={ann.id}
              className={`ann-arrow-layer${isSel ? " selected" : ""}`}
              viewBox="0 0 100 100"
              preserveAspectRatio="none"
            >
              {staticPreview && (
                <g pointerEvents="none">
                  <line
                    x1={x0 * 100}
                    y1={y0 * 100}
                    x2={bx * 100}
                    y2={by * 100}
                    stroke={ann.color}
                    strokeWidth={strokePx * 0.25}
                    strokeLinecap="round"
                  />
                  <polygon
                    points={`${x1 * 100},${y1 * 100} ${(bx + px) * 100},${(by + py) * 100} ${(bx - px) * 100},${(by - py) * 100}`}
                    fill={ann.color}
                  />
                </g>
              )}
              {isSel && (
                <line
                  x1={x0 * 100}
                  y1={y0 * 100}
                  x2={x1 * 100}
                  y2={y1 * 100}
                  className="ann-arrow-guide"
                />
              )}
              <line
                x1={x0 * 100}
                y1={y0 * 100}
                x2={x1 * 100}
                y2={y1 * 100}
                className="ann-arrow-hit"
                onPointerDown={(e) => startMove(e, ann)}
              />
            </svg>
          );
        }

        const [x, y, w, h] = rect;
        const borderPx = Math.max(1.5, 1.5 + 4 * ann.strength);
        return (
          <div
            key={ann.id}
            className={`ann-box${isSel ? " selected" : ""}${staticPreview ? " preview-fill" : ""}`}
            style={{
              left: `${x * 100}%`,
              top: `${y * 100}%`,
              width: `${w * 100}%`,
              height: `${h * 100}%`,
              ...(staticPreview && ann.kind === "highlight"
                ? {
                    boxShadow: `inset 0 0 0 ${borderPx}px ${ann.color}`,
                    background: "color-mix(in srgb, transparent 92%, " + ann.color + " 8%)",
                  }
                : undefined),
            }}
            onPointerDown={(e) => startMove(e, ann)}
          >
            {isSel &&
              BOX_HANDLES.map((hName) => (
                <span
                  key={hName}
                  className={`ann-handle ann-handle-${hName}`}
                  role="presentation"
                  onPointerDown={(e) => startResize(e, ann, hName)}
                />
              ))}
          </div>
        );
      })}

      {/* Arrow endpoint handles rendered in HTML px space so they remain crisp circles */}
      {annotations.map((ann) => {
        if (ann.kind !== "arrow" || selectedId !== ann.id) return null;
        const [x0, y0, x1, y1] = draft?.id === ann.id ? draft.rect : ann.slot_rect;
        return (
          <div key={`${ann.id}-ends`} className="ann-arrow-handles">
            <span
              className="ann-endpoint"
              style={{ left: `${x0 * 100}%`, top: `${y0 * 100}%` }}
              role="presentation"
              onPointerDown={(e) => startArrowEnd(e, ann, "start")}
            />
            <span
              className="ann-endpoint tip"
              style={{ left: `${x1 * 100}%`, top: `${y1 * 100}%` }}
              role="presentation"
              onPointerDown={(e) => startArrowEnd(e, ann, "end")}
            />
          </div>
        );
      })}
    </div>
  );
}

export function AnnotationStyleBar({
  lang,
  annotation,
  onUpdateStyle,
  onDelete,
}: {
  lang: Lang;
  annotation: ActiveAnnotation;
  onUpdateStyle: (patch: { color?: string; strength?: number }) => void;
  onDelete: () => void;
}) {
  const hasColor = annotation.kind === "highlight" || annotation.kind === "arrow";
  const activePreset = hasColor
    ? closestPreset(STROKE_PRESETS, annotation.strength)
    : closestPreset(INTENSITY_PRESETS, annotation.strength);

  return (
    <div
      className="ann-style-bar"
      role="toolbar"
      aria-label={kindLabel(lang, annotation.kind)}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <span className="ann-bar-kind">
        <span className="ann-bar-dot" style={{ background: hasColor ? annotation.color : "var(--lumen)" }} />
        {kindLabel(lang, annotation.kind)}
      </span>

      {hasColor && (
        <>
          <span className="ann-bar-sep" aria-hidden="true" />
          <div className="ann-color-group" role="group" aria-label={t(lang, "annColorLabel")}>
            {ANNOTATION_COLORS.map((hex) => {
              const active = annotation.color.toLowerCase() === hex.toLowerCase();
              return (
                <button
                  key={hex}
                  type="button"
                  className={`ann-swatch${active ? " active" : ""}${hex === "#14171d" ? " dark" : ""}`}
                  style={{ background: hex }}
                  aria-label={hex}
                  aria-pressed={active}
                  onClick={() => onUpdateStyle({ color: hex })}
                />
              );
            })}
          </div>
        </>
      )}

      <span className="ann-bar-sep" aria-hidden="true" />

      {hasColor ? (
        <div className="ann-weight-group" role="group" aria-label={t(lang, "annStrokeLabel")}>
          {STROKE_PRESETS.map((p) => {
            const active = activePreset === p.value;
            return (
              <button
                key={p.value}
                type="button"
                className={`ann-preset-btn${active ? " active" : ""}`}
                aria-pressed={active}
                aria-label={t(lang, p.labelKey)}
                onClick={() => onUpdateStyle({ strength: p.value })}
              >
                <span className="ann-stroke-sample" style={{ height: `${p.barPx}px` }} aria-hidden="true" />
                <span>{t(lang, p.labelKey)}</span>
              </button>
            );
          })}
        </div>
      ) : (
        <div className="ann-weight-group" role="group" aria-label={t(lang, "annIntensityLabel")}>
          {INTENSITY_PRESETS.map((p) => {
            const active = activePreset === p.value;
            return (
              <button
                key={p.value}
                type="button"
                className={`ann-preset-btn${active ? " active" : ""}`}
                aria-pressed={active}
                onClick={() => onUpdateStyle({ strength: p.value })}
              >
                {t(lang, p.labelKey)}
              </button>
            );
          })}
        </div>
      )}

      <span className="ann-bar-sep" aria-hidden="true" />

      <button
        type="button"
        className="ann-delete-btn has-tooltip"
        aria-label={t(lang, "annDeleteTip")}
        onClick={onDelete}
      >
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
          <path d="M4 7h16M10 11v6M14 11v6M6 7l1 13a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-13M9 7V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v3" />
        </svg>
        <span className="ui-tooltip bottom" role="tooltip">
          {t(lang, "annDeleteTip")}
        </span>
      </button>
    </div>
  );
}

import type { RefObject } from "react";
import { t, type Lang } from "../i18n";
import { fmtFrameTimecode } from "../timelineLogic";
import { SPEED_OPTIONS, type SelectedSegment, type TimelineStateJson } from "./types.ts";

interface TimelineToolbarProps {
  lang: Lang;
  paused: boolean;
  busy: boolean;
  fps: number;
  initialPlayheadUs: number;
  clockTextRef: RefObject<HTMLSpanElement | null>;
  state: TimelineStateJson | null;
  selected: SelectedSegment | null;
  onTogglePause: () => void;
  onStepFrames: (delta: number) => void;
  onSplit: () => void;
  onDelete: () => void;
  onChangeSpeed: (segmentId: string, speed: number) => void;
  onUndo: () => void;
  onRedo: () => void;
}

export function TimelineToolbar({
  lang,
  paused,
  busy,
  fps,
  initialPlayheadUs,
  clockTextRef,
  state,
  selected,
  onTogglePause,
  onStepFrames,
  onSplit,
  onDelete,
  onChangeSpeed,
  onUndo,
  onRedo,
}: TimelineToolbarProps) {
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
    <div className="timeline-toolbar">
      <button
        type="button"
        className="play-btn has-tooltip"
        aria-label={paused ? t(lang, "playTip") : t(lang, "pauseTip")}
        onClick={onTogglePause}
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
          onClick={() => onStepFrames(-1)}
        >
          <svg
            width="12"
            height="12"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.7"
            aria-hidden="true"
          >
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
          onClick={() => onStepFrames(1)}
        >
          <svg
            width="12"
            height="12"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.7"
            aria-hidden="true"
          >
            <path d="M12 3.5v9M4.5 3.5L9.5 8l-5 4.5" />
          </svg>
          <span className="ui-tooltip" role="tooltip">
            {t(lang, "frameStepNext")}
          </span>
        </button>
      </div>
      <span className="timeline-clock mono">
        <span ref={clockTextRef}>{fmtFrameTimecode(initialPlayheadUs, fps)}</span>{" "}
        <span className="timeline-clock-total">
          / {fmtFrameTimecode(state?.duration_us ?? 0, fps)}
        </span>
      </span>
      <span className="toolbar-sep" aria-hidden="true" />
      <button
        type="button"
        className="tl-ghost-btn has-tooltip"
        aria-label={t(lang, "splitBtnTip")}
        onClick={onSplit}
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
        onClick={onDelete}
        disabled={busy || !selected}
      >
        {t(lang, "deleteBtn")}
        <span className="ui-tooltip" role="tooltip">
          {t(lang, "deleteBtnTip")}
        </span>
      </button>
      {isMainSelected && selected && (
        <label className="topbar-label">
          <span>{t(lang, "speedLabel")}</span>
          <select
            value={String(selected.speed)}
            disabled={busy}
            onChange={(e) => onChangeSpeed(selected.id, Number(e.target.value))}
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
        onClick={onUndo}
        disabled={busy || !state || state.undo_depth === 0}
      >
        {t(lang, "undoBtn")}
      </button>
      <button
        type="button"
        className="tl-ghost-btn"
        onClick={onRedo}
        disabled={busy || !state || !state.can_redo}
      >
        {t(lang, "redoBtn")}
      </button>
      {hintText && <span className="timeline-hint">{hintText}</span>}
    </div>
  );
}

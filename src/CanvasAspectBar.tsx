import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { t, type Lang } from "./i18n";

export type CanvasAspectKey = "16:9" | "9:16" | "1:1";
export type FramingModeKey = "fit_card" | "smart_crop";

const ASPECT_OPTIONS: CanvasAspectKey[] = ["16:9", "9:16", "1:1"];

const FRAMING_OPTIONS: { id: FramingModeKey; labelKey: "framingSmartCrop" | "framingFitCard" }[] = [
  { id: "smart_crop", labelKey: "framingSmartCrop" },
  { id: "fit_card", labelKey: "framingFitCard" },
];

/**
 * Compact segmented canvas aspect switcher (`16:9` / `9:16` / `1:1`) with
 * portrait/square framing mode toggle (`smart_crop` / `fit_card`).
 */
export function CanvasAspectBar({
  lang,
  aspect,
  framingMode,
  disabled = false,
  onChanged,
  onError,
}: {
  lang: Lang;
  aspect: CanvasAspectKey;
  framingMode: FramingModeKey;
  disabled?: boolean;
  onChanged: () => void;
  onError?: (msg: string) => void;
}) {
  const [pending, setPending] = useState(false);

  const commitLayout = async (nextAspect: CanvasAspectKey, nextMode: FramingModeKey | null) => {
    if (pending || disabled) return;
    setPending(true);
    try {
      await invoke("timeline_set_canvas_layout", {
        aspect: nextAspect,
        framingMode: nextMode,
      });
      onChanged();
    } catch (e) {
      onError?.(`${t(lang, "canvasAspectSwitchFailed")}: ${String(e)}`);
    } finally {
      setPending(false);
    }
  };

  const showFraming = aspect === "9:16" || aspect === "1:1";

  return (
    <div className="canvas-aspect-bar">
      <div className="mode-switch canvas-aspect-group" role="group" aria-label={t(lang, "canvasAspectLabel")}>
        {ASPECT_OPTIONS.map((opt) => (
          <button
            key={opt}
            type="button"
            className={`mode-item canvas-aspect-btn${aspect === opt ? " active" : ""}`}
            aria-pressed={aspect === opt}
            disabled={pending || disabled}
            onClick={() => {
              if (opt === aspect) return;
              void commitLayout(opt, null);
            }}
          >
            {opt}
          </button>
        ))}
      </div>
      {showFraming && (
        <div
          className="mode-switch canvas-framing-group"
          role="group"
          aria-label={t(lang, "canvasFramingLabel")}
        >
          {FRAMING_OPTIONS.map((opt) => (
            <button
              key={opt.id}
              type="button"
              className={`mode-item canvas-aspect-btn${framingMode === opt.id ? " active" : ""}`}
              aria-pressed={framingMode === opt.id}
              disabled={pending || disabled}
              onClick={() => {
                if (opt.id === framingMode) return;
                void commitLayout(aspect, opt.id);
              }}
            >
              {t(lang, opt.labelKey)}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

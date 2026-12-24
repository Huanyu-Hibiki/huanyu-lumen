import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { t } from "./i18n";
import { useTheme } from "./theme";
import { useAppLanguage } from "./useAppLanguage";

const STORAGE_KEY = "lumen.teleprompter.script";

export function Teleprompter() {
  const lang = useAppLanguage();
  const { resolved: resolvedTheme } = useTheme();
  const [script, setScript] = useState(() => {
    try {
      return localStorage.getItem(STORAGE_KEY) || t(lang, "teleprompterPlaceholder");
    } catch {
      return t(lang, "teleprompterPlaceholder");
    }
  });
  const [captureExcluded, setCaptureExcluded] = useState(false);
  const [editing, setEditing] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState(48);
  const [fontSize, setFontSize] = useState(26);
  const [customOpacity, setCustomOpacity] = useState<number | null>(null);
  const [mirror, setMirror] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  const defaultOpacity = resolvedTheme === "light" ? 0.92 : 0.84;
  const opacity = customOpacity ?? defaultOpacity;

  useEffect(() => {
    invoke<{ open: boolean; capture_excluded: boolean }>("teleprompter_status")
      .then((s) => setCaptureExcluded(s.capture_excluded))
      .catch(() => {});
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      try {
        localStorage.setItem(STORAGE_KEY, script);
      } catch {
        // Storage may be unavailable or full in restricted WebView2 profiles.
      }
    }, 200);
    return () => window.clearTimeout(timer);
  }, [script]);

  useEffect(() => {
    if (!playing || editing) return;
    let raf = 0;
    let prev = performance.now();
    const tick = (now: number) => {
      const dt = (now - prev) / 1000;
      prev = now;
      const el = scrollRef.current;
      if (el) {
        el.scrollTop += speed * dt;
        if (el.scrollTop + el.clientHeight >= el.scrollHeight - 1) {
          setPlaying(false);
          return;
        }
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, editing, speed]);

  const bgRgb = resolvedTheme === "light" ? "247, 248, 250" : "11, 12, 14";

  return (
    <div
      className="teleprompter-root"
      style={{ background: `rgba(${bgRgb}, ${opacity.toFixed(2)})` }}
    >
      <div className="teleprompter-header" data-tauri-drag-region>
        <span className="teleprompter-title" data-tauri-drag-region>
          {t(lang, "teleprompterTitle")}
        </span>
        {captureExcluded && (
          <span className="teleprompter-badge">{t(lang, "teleprompterInvisibleBadge")}</span>
        )}
        <button
          className="teleprompter-close"
          onClick={() => void invoke("teleprompter_close").catch(() => {})}
        >
          {t(lang, "teleprompterCloseBtn")}
        </button>
      </div>
      <div className="teleprompter-controls">
        <div className="tp-actions">
          <button
            className={playing ? "tp-btn-active" : undefined}
            disabled={editing}
            onClick={() => setPlaying((p) => !p)}
          >
            {playing ? t(lang, "teleprompterPauseBtn") : t(lang, "teleprompterPlayBtn")}
          </button>
          <button
            onClick={() => {
              setPlaying(false);
              if (scrollRef.current) scrollRef.current.scrollTop = 0;
            }}
          >
            {t(lang, "teleprompterResetBtn")}
          </button>
          <button onClick={() => setEditing((e) => !e)}>
            {editing ? t(lang, "teleprompterDoneEditBtn") : t(lang, "teleprompterEditBtn")}
          </button>
        </div>
        <div className="tp-sliders">
          <label>
            <span>{t(lang, "teleprompterSpeedLabel")}</span>
            <input
              type="range"
              min={20}
              max={160}
              value={speed}
              onChange={(e) => setSpeed(Number(e.target.value))}
            />
          </label>
          <label>
            <span>{t(lang, "teleprompterFontLabel")}</span>
            <input
              type="range"
              min={18}
              max={48}
              value={fontSize}
              onChange={(e) => setFontSize(Number(e.target.value))}
            />
          </label>
          <label>
            <span>{t(lang, "teleprompterOpacityLabel")}</span>
            <input
              type="range"
              min={45}
              max={98}
              value={Math.round(opacity * 100)}
              onChange={(e) => setCustomOpacity(Number(e.target.value) / 100)}
            />
            <span className="tp-val mono">{Math.round(opacity * 100)}%</span>
          </label>
          <label className="rec-toggle">
            <input
              type="checkbox"
              checked={mirror}
              onChange={(e) => setMirror(e.target.checked)}
            />
            <span>{t(lang, "teleprompterMirrorLabel")}</span>
          </label>
        </div>
      </div>
      {editing ? (
        <textarea
          className="teleprompter-editor"
          value={script}
          onChange={(e) => setScript(e.target.value)}
        />
      ) : (
        <div className="teleprompter-scroll-wrap">
          <div className="teleprompter-guide" aria-hidden="true" />
          <div className="teleprompter-scroll" ref={scrollRef}>
            <div
              className="teleprompter-text"
              style={{
                fontSize: `${fontSize}px`,
                transform: mirror ? "scaleX(-1)" : undefined,
              }}
            >
              {script}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

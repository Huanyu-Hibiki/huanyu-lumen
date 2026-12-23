import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { detectLang, t, type Lang } from "./i18n";

const STORAGE_KEY = "lumen.teleprompter.script";

export function Teleprompter() {
  const [lang] = useState<Lang>(detectLang());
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
  const [opacity, setOpacity] = useState(0.82);
  const [mirror, setMirror] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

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

  return (
    <div
      className="teleprompter-root"
      style={{ background: `rgba(11, 16, 28, ${opacity.toFixed(2)})` }}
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
        <button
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
            min={35}
            max={95}
            value={Math.round(opacity * 100)}
            onChange={(e) => setOpacity(Number(e.target.value) / 100)}
          />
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
      {editing ? (
        <textarea
          className="teleprompter-editor"
          value={script}
          onChange={(e) => setScript(e.target.value)}
        />
      ) : (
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
      )}
    </div>
  );
}

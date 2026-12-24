import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { AppSettings } from "./SettingsView";
import { detectLang, t, type Lang } from "./i18n";
import { useTheme } from "./theme";

interface CaptureSourceInfo {
  id: string;
  label: string;
  width: number;
  height: number;
  is_primary: boolean;
}

interface CaptureSnapshot {
  recording: boolean;
  finalizing: boolean;
  last_error?: string | null;
}

const DEFAULT_HUD_SETTINGS: AppSettings = {
  language: "auto",
  theme: "system",
  projects_dir: "",
  default_mic: true,
  default_system_audio: false,
  default_camera: false,
  countdown_secs: 3,
  auto_show_teleprompter: false,
  asr_provider: "local_whisper",
  asr_default_model: "ggml-small",
  volc_app_id: "",
  volc_access_token: "",
  volc_resource_id: "volc.bigasr.auc_turbo",
  aliyun_api_key: "",
  aliyun_model: "paraformer-v2",
  aliyun_base_url: "https://dashscope.aliyuncs.com",
};

function fmtElapsed(secs: number): string {
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function RecordingHud() {
  const { setMode: setThemeMode } = useTheme();
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_HUD_SETTINGS);
  const [sources, setSources] = useState<CaptureSourceInfo[]>([
    { id: "display-0", label: "Display 1", width: 1920, height: 1080, is_primary: true },
  ]);
  const [sourceIdx, setSourceIdx] = useState(0);
  const [mic, setMic] = useState(true);
  const [systemAudio, setSystemAudio] = useState(false);
  const [camera, setCamera] = useState(false);
  const [teleprompterOpen, setTeleprompterOpen] = useState(false);
  const [countdownSetting, setCountdownSetting] = useState(3);
  const [countdownLeft, setCountdownLeft] = useState<number | null>(null);
  const [recording, setRecording] = useState(false);
  const [finalizing, setFinalizing] = useState(false);
  const [elapsedSecs, setElapsedSecs] = useState(0);
  const [compact, setCompact] = useState(false);
  const [error, setError] = useState("");
  const startedAtRef = useRef<number | null>(null);
  const countdownTimerRef = useRef<number | null>(null);

  const lang: Lang =
    settings.language === "zh-CN" || settings.language === "en" ? settings.language : detectLang();

  useEffect(() => {
    invoke<AppSettings>("settings_get")
      .then((s) => {
        setSettings(s);
        setMic(s.default_mic);
        setSystemAudio(s.default_system_audio);
        setCamera(s.default_camera);
        setCountdownSetting(s.countdown_secs);
        if (!new URLSearchParams(window.location.search).has("theme")) {
          if (s.theme === "system" || s.theme === "dark" || s.theme === "light") {
            setThemeMode(s.theme);
          }
        }
      })
      .catch(() => {});

    invoke<CaptureSourceInfo[]>("capture_list_sources")
      .then((list) => {
        if (list.length > 0) setSources(list);
      })
      .catch(() => {});

    invoke<{ open: boolean }>("teleprompter_status")
      .then((st) => setTeleprompterOpen(st.open))
      .catch(() => {});

    invoke<CaptureSnapshot>("capture_status")
      .then((st) => {
        setRecording(st.recording);
        setFinalizing(st.finalizing);
        if (st.recording) {
          startedAtRef.current = Date.now();
        }
      })
      .catch(() => {});

    return () => {
      if (countdownTimerRef.current !== null) {
        window.clearInterval(countdownTimerRef.current);
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!recording) return;
    if (startedAtRef.current === null) startedAtRef.current = Date.now();
    const id = window.setInterval(() => {
      if (startedAtRef.current !== null) {
        setElapsedSecs(Math.floor((Date.now() - startedAtRef.current) / 1000));
      }
    }, 500);
    return () => window.clearInterval(id);
  }, [recording]);

  const persistPatch = (patch: Partial<AppSettings>) => {
    const next = { ...settings, ...patch };
    setSettings(next);
    void invoke("settings_save", { settings: next }).catch(() => {});
  };

  const beginCapture = async () => {
    setError("");
    try {
      const snap = await invoke<CaptureSnapshot>("capture_start", {
        options: {
          enable_mic: mic,
          enable_system_audio: systemAudio,
          enable_camera: camera,
        },
      });
      startedAtRef.current = Date.now();
      setElapsedSecs(0);
      setRecording(snap.recording);
      setFinalizing(snap.finalizing);
    } catch (e) {
      setError(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
    }
  };

  const cancelCountdown = () => {
    if (countdownTimerRef.current !== null) {
      window.clearInterval(countdownTimerRef.current);
      countdownTimerRef.current = null;
    }
    setCountdownLeft(null);
  };

  const onRecordClick = async () => {
    if (finalizing) return;
    if (countdownLeft !== null) {
      cancelCountdown();
      return;
    }
    if (recording) {
      setRecording(false);
      setFinalizing(true);
      setError("");
      try {
        await invoke("capture_stop");
      } catch (e) {
        setFinalizing(false);
        setError(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
      }
      return;
    }
    if (countdownSetting <= 0) {
      await beginCapture();
      return;
    }
    let left = countdownSetting;
    setCountdownLeft(left);
    setError("");
    countdownTimerRef.current = window.setInterval(() => {
      left -= 1;
      if (left <= 0) {
        cancelCountdown();
        void beginCapture();
      } else {
        setCountdownLeft(left);
      }
    }, 1000);
  };

  const onToggleCamera = async () => {
    const next = !camera;
    setCamera(next);
    persistPatch({ default_camera: next });
    try {
      await invoke("hud_set_webcam", { open: next });
    } catch {
      // Outside Tauri preview or camera window unavailable.
    }
  };

  const onToggleTeleprompter = async () => {
    try {
      const res = await invoke<{ open: boolean }>("teleprompter_toggle");
      setTeleprompterOpen(res.open);
    } catch {
      setTeleprompterOpen((v) => !v);
    }
  };

  const onCycleCountdown = () => {
    const order = [0, 3, 5];
    const next = order[(order.indexOf(countdownSetting) + 1) % order.length];
    setCountdownSetting(next);
    persistPatch({ countdown_secs: next });
  };

  const onHome = () => {
    if (recording || finalizing || countdownLeft !== null) return;
    void invoke("hud_close", { showMain: true, navigateHome: true }).catch(() => {});
  };

  const onHideOrClose = () => {
    if (recording || finalizing) {
      setCompact((c) => !c);
      return;
    }
    cancelCountdown();
    void invoke("hud_close", { showMain: true, navigateHome: false }).catch(() => {});
  };

  const activeSource = sources[sourceIdx % sources.length];
  const sourceTitle = activeSource
    ? `${activeSource.is_primary ? t(lang, "hudPrimaryDisplay") : activeSource.label} · ${activeSource.width}×${activeSource.height}`
    : t(lang, "hudSourceLabel");

  if (compact && (recording || finalizing)) {
    return (
      <div className="hud-root">
        <div className="hud-pill hud-pill-compact" data-tauri-drag-region>
          <button
            type="button"
            className="hud-rec-btn recording"
            aria-label={t(lang, "recordStopBtn")}
            title={t(lang, "recordStopBtn")}
            disabled={finalizing}
            onClick={() => void onRecordClick()}
          >
            <span className="hud-rec-stop" aria-hidden="true" />
          </button>
          <span className="hud-timer mono" data-tauri-drag-region>
            {finalizing ? t(lang, "recordFinalizing") : fmtElapsed(elapsedSecs)}
          </span>
          <button
            type="button"
            className="hud-icon-btn"
            aria-label={t(lang, "hudExpandBtn")}
            title={t(lang, "hudExpandBtn")}
            onClick={() => setCompact(false)}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
              <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
            </svg>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="hud-root">
      <div className="hud-pill" data-tauri-drag-region>
        <button
          type="button"
          className={`hud-rec-btn${recording ? " recording" : ""}${countdownLeft !== null ? " countdown" : ""}`}
          aria-label={
            countdownLeft !== null
              ? t(lang, "hudCancelCountdown")
              : recording
                ? t(lang, "recordStopBtn")
                : t(lang, "recordStartBtn")
          }
          title={
            countdownLeft !== null
              ? t(lang, "hudCancelCountdown")
              : recording
                ? t(lang, "recordStopBtn")
                : t(lang, "recordStartBtn")
          }
          disabled={finalizing}
          onClick={() => void onRecordClick()}
        >
          {countdownLeft !== null ? (
            <span className="hud-countdown-num mono">{countdownLeft}</span>
          ) : recording ? (
            <span className="hud-rec-stop" aria-hidden="true" />
          ) : (
            <span className="hud-rec-core" aria-hidden="true" />
          )}
        </button>

        {recording || finalizing ? (
          <div className="hud-live-status" data-tauri-drag-region>
            <span className="hud-live-dot" aria-hidden="true" />
            <span className="hud-timer mono">
              {finalizing ? t(lang, "recordFinalizing") : fmtElapsed(elapsedSecs)}
            </span>
          </div>
        ) : (
          <button
            type="button"
            className="hud-source-btn"
            title={
              sources.length > 1
                ? sourceTitle
                : `${sourceTitle} · ${t(lang, "hudPrimaryOnlyNote")}`
            }
            onClick={() => {
              if (sources.length > 1) {
                setSourceIdx((i) => (i + 1) % sources.length);
              }
            }}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <rect x="3" y="4" width="18" height="12" rx="2" />
              <path d="M8 20h8M12 16v4" />
            </svg>
            <span className="hud-source-label">
              {activeSource?.is_primary ? t(lang, "hudSourceLabel") : activeSource?.label}
            </span>
          </button>
        )}

        <span className="hud-divider" aria-hidden="true" />

        <button
          type="button"
          className={`hud-icon-btn${mic ? " active" : ""}`}
          aria-label={t(lang, "recordMicToggle")}
          aria-pressed={mic}
          title={t(lang, "recordMicToggle")}
          disabled={recording || finalizing}
          onClick={() => {
            const next = !mic;
            setMic(next);
            persistPatch({ default_mic: next });
          }}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <rect x="9" y="3" width="6" height="11" rx="3" />
            <path d="M5 11a7 7 0 0 0 14 0M12 18v3M8.5 21h7" />
            {!mic && <path d="M4 4l16 16" strokeWidth="2" />}
          </svg>
        </button>

        <button
          type="button"
          className={`hud-icon-btn${systemAudio ? " active" : ""}`}
          aria-label={t(lang, "recordSystemToggle")}
          aria-pressed={systemAudio}
          title={t(lang, "recordSystemToggle")}
          disabled={recording || finalizing}
          onClick={() => {
            const next = !systemAudio;
            setSystemAudio(next);
            persistPatch({ default_system_audio: next });
          }}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <path d="M11 5L6 9H3v6h3l5 4V5Z" />
            {systemAudio ? (
              <path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 6a9 9 0 0 1 0 12" />
            ) : (
              <path d="M16 9l5 6M21 9l-5 6" />
            )}
          </svg>
        </button>

        <button
          type="button"
          className={`hud-icon-btn${camera ? " active" : ""}`}
          aria-label={t(lang, "recordCameraToggle")}
          aria-pressed={camera}
          title={t(lang, "recordCameraToggle")}
          onClick={() => void onToggleCamera()}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <rect x="3" y="6.5" width="13" height="11" rx="2.5" />
            <path d="M16 10l5-3v10l-5-3" />
            {!camera && <path d="M3 4l18 16" strokeWidth="2" />}
          </svg>
        </button>

        <button
          type="button"
          className={`hud-icon-btn${teleprompterOpen ? " active" : ""}`}
          aria-label={t(lang, "hudTeleprompterBtn")}
          aria-pressed={teleprompterOpen}
          title={t(lang, "hudTeleprompterBtn")}
          onClick={() => void onToggleTeleprompter()}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <rect x="4" y="4" width="16" height="16" rx="2.5" />
            <path d="M8 9h8M8 13h8M8 17h5" />
          </svg>
        </button>

        <button
          type="button"
          className={`hud-icon-btn hud-countdown-btn${countdownSetting > 0 ? " active" : ""}`}
          aria-label={t(lang, "settingsCountdownLabel")}
          title={`${t(lang, "settingsCountdownLabel")}: ${countdownSetting === 0 ? t(lang, "settingsCountdownOff") : `${countdownSetting}s`}`}
          disabled={recording || finalizing}
          onClick={onCycleCountdown}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <circle cx="12" cy="13" r="8" />
            <path d="M9.5 2h5M12 2v3" />
          </svg>
          <span className="hud-countdown-tag mono">
            {countdownSetting === 0 ? "0" : `${countdownSetting}`}
          </span>
        </button>

        <span className="hud-divider" aria-hidden="true" />

        <button
          type="button"
          className="hud-icon-btn"
          aria-label={t(lang, "hudHomeBtn")}
          title={t(lang, "hudHomeBtn")}
          disabled={recording || finalizing || countdownLeft !== null}
          onClick={onHome}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9.5Z" />
          </svg>
        </button>

        <button
          type="button"
          className="hud-icon-btn"
          aria-label={recording ? t(lang, "hudHideBtn") : t(lang, "teleprompterCloseBtn")}
          title={recording ? t(lang, "hudHideBtn") : t(lang, "teleprompterCloseBtn")}
          onClick={onHideOrClose}
        >
          {recording ? (
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" aria-hidden="true">
              <path d="M4 14h6v6M20 10h-6V4M14 10l7-7M10 14l-7 7" />
            </svg>
          ) : (
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          )}
        </button>
      </div>

      {error && (
        <div className="hud-error" role="alert">
          {error}
        </div>
      )}
    </div>
  );
}

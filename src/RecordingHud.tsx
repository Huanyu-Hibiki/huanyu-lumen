import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { SettingsStore } from "./settingsStore";
import type { AppSettings } from "./SettingsView";
import { detectLang, t, type Lang } from "./i18n";
import { useTheme } from "./theme";

export type CaptureTarget =
  | { kind: "primary_display" }
  | { kind: "display"; display_id: number }
  | { kind: "window"; window_id: number; bounds_logical?: [number, number, number, number] | null }
  | { kind: "region"; display_id: number; x: number; y: number; width: number; height: number };

export interface CaptureDisplayInfo {
  display_id: number;
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scale_factor: number;
  is_primary: boolean;
}

export interface CaptureWindowInfo {
  window_id: number;
  pid: number;
  app_name: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
  display_id?: number | null;
}

export interface CaptureSourceCatalog {
  displays: CaptureDisplayInfo[];
  windows: CaptureWindowInfo[];
}

interface CaptureSnapshot {
  recording: boolean;
  finalizing: boolean;
  elapsed_us?: number;
  last_error?: string | null;
}

interface SelectedSourceState {
  target: CaptureTarget;
  label: string;
  dims: string;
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
  const [settingsStore] = useState(() => new SettingsStore(DEFAULT_HUD_SETTINGS));
  const [catalog, setCatalog] = useState<CaptureSourceCatalog>({ displays: [], windows: [] });
  const [selected, setSelected] = useState<SelectedSourceState>({
    target: { kind: "primary_display" },
    label: "",
    dims: "1470×956",
  });
  const [sourceMenuOpen, setSourceMenuOpen] = useState(false);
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
  const elapsedAnchorRef = useRef<{ baseUs: number; monoMs: number } | null>(null);
  const countdownTimerRef = useRef<number | null>(null);
  const startingRef = useRef(false);
  const dirtySettingsRef = useRef(new Set<keyof AppSettings>());
  const captureOptsRef = useRef({
    mic,
    systemAudio,
    camera,
    target: selected.target,
  });
  captureOptsRef.current = { mic, systemAudio, camera, target: selected.target };

  const lang: Lang =
    settings.language === "zh-CN" || settings.language === "en" ? settings.language : detectLang();

  const refreshSources = useCallback(async () => {
    try {
      const cat = await invoke<CaptureSourceCatalog>("capture_list_sources");
      if (cat && Array.isArray(cat.displays)) {
        setCatalog(cat);
        const primary = cat.displays.find((d) => d.is_primary) ?? cat.displays[0];
        if (primary) {
          setSelected((prev) =>
            prev.target.kind === "primary_display"
              ? { target: prev.target, label: "", dims: `${primary.width}×${primary.height}` }
              : prev,
          );
        }
      }
    } catch {
      // Backend unavailable in standalone browser preview.
    }
  }, []);

  const setMenuOpenSynced = useCallback(async (open: boolean) => {
    setSourceMenuOpen(open);
    void invoke("hud_set_expanded", { expanded: open }).catch(() => {});
    if (open) {
      await refreshSources();
    }
  }, [refreshSources]);

  useEffect(() => {
    let disposed = false;
    invoke<AppSettings>("settings_get")
      .then((s) => {
        if (disposed) return;
        settingsStore.markLoaded(s);
        setSettings(s);
        const dirty = dirtySettingsRef.current;
        if (!dirty.has("default_mic")) setMic(s.default_mic);
        if (!dirty.has("default_system_audio")) setSystemAudio(s.default_system_audio);
        if (!dirty.has("default_camera")) setCamera(s.default_camera);
        if (!dirty.has("countdown_secs")) setCountdownSetting(s.countdown_secs);
        if (!new URLSearchParams(window.location.search).has("theme")) {
          if (s.theme === "system" || s.theme === "dark" || s.theme === "light") {
            setThemeMode(s.theme);
          }
        }
      })
      .catch(() => {});

    void refreshSources();

    invoke<{ open: boolean }>("teleprompter_status")
      .then((st) => {
        if (!disposed) setTeleprompterOpen(st.open);
      })
      .catch(() => {});

    invoke<CaptureSnapshot>("capture_status")
      .then((st) => {
        if (disposed) return;
        setRecording(st.recording);
        setFinalizing(st.finalizing);
        if (st.recording) {
          const baseUs = Math.max(0, st.elapsed_us ?? 0);
          elapsedAnchorRef.current = { baseUs, monoMs: performance.now() };
          setElapsedSecs(Math.floor(baseUs / 1_000_000));
        }
      })
      .catch(() => {});

    const unsubs: (() => void)[] = [];
    const sub = (promise: Promise<() => void>) => {
      void promise
        .then((fn) => {
          if (disposed) fn();
          else unsubs.push(fn);
        })
        .catch(() => {});
    };

    sub(
      listen<SelectedSourceState>("hud_source_selected", (ev) => {
        if (ev.payload?.target) {
          setSelected(ev.payload);
          setSourceMenuOpen(false);
          setError("");
        }
      }),
    );
    sub(listen("webcam_closed", () => setCamera(false)));
    sub(listen("teleprompter_closed", () => setTeleprompterOpen(false)));

    return () => {
      disposed = true;
      for (const fn of unsubs) fn();
      if (countdownTimerRef.current !== null) {
        window.clearInterval(countdownTimerRef.current);
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!recording) return;
    if (elapsedAnchorRef.current === null) {
      elapsedAnchorRef.current = { baseUs: 0, monoMs: performance.now() };
    }
    const id = window.setInterval(() => {
      const anchor = elapsedAnchorRef.current;
      if (anchor !== null) {
        const totalUs = anchor.baseUs + (performance.now() - anchor.monoMs) * 1000;
        setElapsedSecs(Math.max(0, Math.floor(totalUs / 1_000_000)));
      }
    }, 500);
    return () => window.clearInterval(id);
  }, [recording]);

  const cancelCountdown = useCallback(() => {
    if (countdownTimerRef.current !== null) {
      window.clearInterval(countdownTimerRef.current);
      countdownTimerRef.current = null;
    }
    setCountdownLeft(null);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (countdownLeft !== null) {
        cancelCountdown();
      } else if (sourceMenuOpen) {
        void setMenuOpenSynced(false);
      } else if (!recording && !finalizing) {
        void invoke("hud_close", { showMain: true, navigateHome: false }).catch(() => {
          // Backend refuses while a recording is starting / running: keep the HUD
          // (the only stop control) and tell the user why.
          setError(t(lang, "hudCloseWhileRecording"));
        });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [countdownLeft, sourceMenuOpen, recording, finalizing, cancelCountdown, setMenuOpenSynced, lang]);

  const persistPatch = (patch: Partial<AppSettings>) => {
    for (const k of Object.keys(patch) as (keyof AppSettings)[]) {
      dirtySettingsRef.current.add(k);
    }
    // Merge over the latest tracked state (rapid toggles used to clobber each other);
    // refuse to save before `settings_get` resolved (would wipe stored credentials).
    const next = settingsStore.savePayload(patch);
    if (!next) return;
    settingsStore.update(next);
    setSettings(next);
    void invoke("settings_save", { settings: next }).catch(() => {});
  };

  const beginCapture = async () => {
    if (startingRef.current) return;
    startingRef.current = true;
    setError("");
    if (sourceMenuOpen) await setMenuOpenSynced(false);
    const opts = captureOptsRef.current;
    try {
      const snap = await invoke<CaptureSnapshot>("capture_start", {
        options: {
          enable_mic: opts.mic,
          enable_system_audio: opts.systemAudio,
          enable_camera: opts.camera,
          target: opts.target,
        },
      });
      const baseUs = Math.max(0, snap.elapsed_us ?? 0);
      elapsedAnchorRef.current = { baseUs, monoMs: performance.now() };
      setElapsedSecs(Math.floor(baseUs / 1_000_000));
      setRecording(snap.recording);
      setFinalizing(snap.finalizing);
    } catch (e) {
      setError(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
    } finally {
      startingRef.current = false;
    }
  };

  const onRecordClick = async () => {
    if (finalizing || startingRef.current) return;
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
        // Never assume the backend stopped: re-read the authoritative snapshot so
        // the HUD cannot show "idle" while a recording is still running.
        const snap = await invoke<CaptureSnapshot>("capture_status").catch(() => null);
        if (snap) {
          setRecording(snap.recording);
          setFinalizing(snap.finalizing);
        } else {
          setFinalizing(false);
        }
        setError(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
      }
      return;
    }
    if (countdownSetting <= 0) {
      await beginCapture();
      return;
    }
    if (sourceMenuOpen) await setMenuOpenSynced(false);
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

  const onOpenRegionSelector = async () => {
    if (recording || finalizing) return;
    setSourceMenuOpen(false);
    setError("");
    try {
      await invoke("region_selector_open");
    } catch (e) {
      setError(String(e));
    }
  };

  const onSelectDisplay = (d: CaptureDisplayInfo) => {
    setSelected({
      target: d.is_primary ? { kind: "primary_display" } : { kind: "display", display_id: d.display_id },
      label: d.is_primary ? t(lang, "hudPrimaryDisplay") : d.label,
      dims: `${d.width}×${d.height}`,
    });
    void setMenuOpenSynced(false);
  };

  const onSelectWindow = (w: CaptureWindowInfo) => {
    setSelected({
      target: {
        kind: "window",
        window_id: w.window_id,
        bounds_logical: [w.x, w.y, w.width, w.height],
      },
      label: w.app_name || w.title,
      dims: `${w.width}×${w.height}`,
    });
    void setMenuOpenSynced(false);
  };

  const onToggleCamera = async () => {
    const next = !camera;
    setCamera(next);
    persistPatch({ default_camera: next });
    try {
      await invoke("hud_set_webcam", { open: next });
    } catch {
      // Static preview fallback.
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
    void invoke("hud_close", { showMain: true, navigateHome: true }).catch(() => {
      setError(t(lang, "hudCloseWhileRecording"));
    });
  };

  const onHideOrClose = () => {
    if (recording || finalizing) {
      setCompact((c) => !c);
      return;
    }
    cancelCountdown();
    void invoke("hud_close", { showMain: true, navigateHome: false }).catch(() => {
      setError(t(lang, "hudCloseWhileRecording"));
    });
  };

  const activeLabel = (() => {
    if (selected.label) return selected.label;
    if (selected.target.kind === "region") return t(lang, "hudTargetRegion");
    if (selected.target.kind === "window") return t(lang, "hudTargetWindow");
    return t(lang, "hudPrimaryDisplay");
  })();

  if (compact && (recording || finalizing)) {
    return (
      <div className="vf-root">
        <div className="vf-dock vf-dock-compact" data-tauri-drag-region>
          <span className="vf-tick tl" aria-hidden="true" />
          <span className="vf-tick tr" aria-hidden="true" />
          <span className="vf-tick bl" aria-hidden="true" />
          <span className="vf-tick br" aria-hidden="true" />
          <span className="vf-live-dot" aria-hidden="true" />
          <span className="vf-timer mono" data-tauri-drag-region>
            {finalizing ? t(lang, "recordFinalizing") : fmtElapsed(elapsedSecs)}
          </span>
          <button
            type="button"
            className="vf-shutter recording"
            disabled={finalizing}
            onClick={() => void onRecordClick()}
          >
            <span className="vf-shutter-sq" aria-hidden="true" />
            <span>{t(lang, "recordStopBtn")}</span>
          </button>
          <button
            type="button"
            className="vf-util-btn"
            aria-label={t(lang, "hudExpandBtn")}
            title={t(lang, "hudExpandBtn")}
            onClick={() => setCompact(false)}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
            </svg>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className={`vf-root${sourceMenuOpen ? " drawer-open" : ""}`}>
      {error && (
        <div className="vf-error" role="alert">
          {error}
        </div>
      )}

      {sourceMenuOpen && !recording && !finalizing && (
        <section className="vf-drawer" aria-label={t(lang, "hudSourceDrawerTitle")}>
          <div className="vf-drawer-head">
            <button
              type="button"
              className="vf-drawer-region-btn"
              onClick={() => void onOpenRegionSelector()}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
                <path d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4" />
                <circle cx="12" cy="12" r="2.2" />
              </svg>
              <span>{t(lang, "hudRegionSelectBtn")}</span>
              <span className="vf-drawer-region-hint">{t(lang, "hudRegionSelectHint")}</span>
            </button>
          </div>

          <div className="vf-drawer-section">
            <div className="vf-drawer-label">{t(lang, "hudDisplaysSection")}</div>
            {catalog.displays.map((d) => {
              const active =
                (d.is_primary && selected.target.kind === "primary_display") ||
                (selected.target.kind === "display" && selected.target.display_id === d.display_id);
              return (
                <button
                  key={d.display_id}
                  type="button"
                  className={`vf-source-row${active ? " active" : ""}`}
                  onClick={() => onSelectDisplay(d)}
                >
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
                    <rect x="3" y="4" width="18" height="12" rx="1.5" />
                    <path d="M8 20h8M12 16v4" />
                  </svg>
                  <span className="vf-source-row-name">
                    {d.is_primary ? t(lang, "hudPrimaryDisplay") : d.label}
                  </span>
                  <span className="vf-source-row-dims mono">
                    {d.width}×{d.height}
                  </span>
                  <span className="vf-active-slot" aria-hidden="true">
                    {active && <span className="vf-active-led" />}
                  </span>
                </button>
              );
            })}
          </div>

          <div className="vf-drawer-section">
            <div className="vf-drawer-label-row">
              <div className="vf-drawer-label">{t(lang, "hudWindowsSection")}</div>
              <button
                type="button"
                className="vf-drawer-refresh"
                aria-label={t(lang, "hudRefreshSources")}
                title={t(lang, "hudRefreshSources")}
                onClick={() => void refreshSources()}
              >
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                  <path d="M20 11a8 8 0 1 0 2 5.3M20 4v7h-7" />
                </svg>
              </button>
            </div>
            <div className="vf-window-list">
              {catalog.windows.length === 0 ? (
                <div className="vf-drawer-empty">{t(lang, "hudNoWindows")}</div>
              ) : (
                catalog.windows.map((w) => {
                  const active =
                    selected.target.kind === "window" && selected.target.window_id === w.window_id;
                  return (
                    <button
                      key={w.window_id}
                      type="button"
                      className={`vf-source-row${active ? " active" : ""}`}
                      onClick={() => onSelectWindow(w)}
                    >
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
                        <rect x="3" y="5" width="18" height="14" rx="1.5" />
                        <path d="M3 9h18" />
                      </svg>
                      <span className="vf-source-row-name">
                        <strong>{w.app_name}</strong>
                        {w.title && w.title !== w.app_name ? (
                          <span className="vf-source-row-title"> · {w.title}</span>
                        ) : null}
                      </span>
                      <span className="vf-source-row-dims mono">
                        {w.width}×{w.height}
                      </span>
                      <span className="vf-active-slot" aria-hidden="true">
                        {active && <span className="vf-active-led" />}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </section>
      )}

      <div className="vf-dock" data-tauri-drag-region>
        <span className="vf-tick tl" aria-hidden="true" />
        <span className="vf-tick tr" aria-hidden="true" />
        <span className="vf-tick bl" aria-hidden="true" />
        <span className="vf-tick br" aria-hidden="true" />

        <div className="vf-brand" data-tauri-drag-region title="huanyu-lumen">
          <svg className="lumen-mark-svg" width="16" height="16" viewBox="0 0 256 256" aria-hidden="true">
            <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
            <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
          </svg>
        </div>

        <div className="vf-target-group">
          <button
            type="button"
            className={`vf-source-trigger${sourceMenuOpen ? " open" : ""}`}
            disabled={recording || finalizing}
            aria-label={t(lang, "hudSourceLabel")}
            aria-expanded={sourceMenuOpen}
            onClick={() => void setMenuOpenSynced(!sourceMenuOpen)}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              {selected.target.kind === "region" ? (
                <path d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4" />
              ) : selected.target.kind === "window" ? (
                <>
                  <rect x="3" y="5" width="18" height="14" rx="1.5" />
                  <path d="M3 9h18" />
                </>
              ) : (
                <>
                  <rect x="3" y="4" width="18" height="12" rx="1.5" />
                  <path d="M8 20h8M12 16v4" />
                </>
              )}
            </svg>
            <span className="vf-source-name">{activeLabel}</span>
            <span className="vf-source-dims mono">{selected.dims}</span>
            <svg className="vf-chev" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d={sourceMenuOpen ? "M6 9l6 6 6-6" : "M6 15l6-6 6 6"} />
            </svg>
            <span className="vf-tooltip align-left" role="tooltip">
              {t(lang, "hudSourceLabel")}
            </span>
          </button>

          <button
            type="button"
            className={`vf-switch${selected.target.kind === "region" ? " active" : ""}`}
            disabled={recording || finalizing}
            aria-label={t(lang, "hudRegionSelectBtn")}
            onClick={() => void onOpenRegionSelector()}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <path d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4" />
              <circle cx="12" cy="12" r="2" />
            </svg>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "hudRegionSelectBtn")}
            </span>
          </button>
        </div>

        <span className="vf-sep" aria-hidden="true" />

        <div className="vf-switches">
          <button
            type="button"
            className={`vf-switch${mic ? " active" : ""}`}
            aria-label={t(lang, "recordMicToggle")}
            aria-pressed={mic}
            disabled={recording || finalizing}
            onClick={() => {
              const next = !mic;
              setMic(next);
              persistPatch({ default_mic: next });
            }}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <rect x="9" y="3" width="6" height="11" rx="2.5" />
              <path d="M5 11a7 7 0 0 0 14 0M12 18v3M8.5 21h7" />
              {!mic && <path d="M4 4l16 16" strokeWidth="1.8" />}
            </svg>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "recordMicToggle")}
            </span>
          </button>

          <button
            type="button"
            className={`vf-switch${systemAudio ? " active" : ""}`}
            aria-label={t(lang, "recordSystemToggle")}
            aria-pressed={systemAudio}
            disabled={recording || finalizing}
            onClick={() => {
              const next = !systemAudio;
              setSystemAudio(next);
              persistPatch({ default_system_audio: next });
            }}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <path d="M11 5L6 9H3v6h3l5 4V5Z" />
              {systemAudio ? (
                <path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 6a9 9 0 0 1 0 12" />
              ) : (
                <path d="M16 9l5 6M21 9l-5 6" />
              )}
            </svg>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "recordSystemToggle")}
            </span>
          </button>

          <button
            type="button"
            className={`vf-switch${camera ? " active" : ""}`}
            aria-label={t(lang, "recordCameraToggle")}
            aria-pressed={camera}
            onClick={() => void onToggleCamera()}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <rect x="3" y="6.5" width="13" height="11" rx="2" />
              <path d="M16 10l5-3v10l-5-3" />
              {!camera && <path d="M3 4l18 16" strokeWidth="1.8" />}
            </svg>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "recordCameraToggle")}
            </span>
          </button>

          <button
            type="button"
            className={`vf-switch${teleprompterOpen ? " active" : ""}`}
            aria-label={t(lang, "teleprompterBtn")}
            aria-pressed={teleprompterOpen}
            onClick={() => void onToggleTeleprompter()}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <rect x="4" y="4" width="16" height="16" rx="2" />
              <path d="M8 9h8M8 13h8M8 17h5" />
            </svg>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "teleprompterBtn")}
            </span>
          </button>

          <button
            type="button"
            className={`vf-switch vf-delay-btn${countdownSetting > 0 ? " active" : ""}`}
            aria-label={t(lang, "settingsCountdownLabel")}
            disabled={recording || finalizing}
            onClick={onCycleCountdown}
          >
            <span className="mono">{countdownSetting}s</span>
            <span className="vf-led" aria-hidden="true" />
            <span className="vf-tooltip" role="tooltip">
              {t(lang, "hudTooltipDelayPrefix")} · {countdownSetting === 0 ? t(lang, "settingsCountdownOff") : `${countdownSetting}s`}
            </span>
          </button>
        </div>

        <span className="vf-sep" aria-hidden="true" />

        <div className="vf-right">
          <button
            type="button"
            className={`vf-shutter${recording ? " recording" : ""}${countdownLeft !== null ? " countdown" : ""}${!recording && !finalizing && countdownLeft === null ? " icon-only" : ""}`}
            disabled={finalizing}
            aria-label={
              countdownLeft !== null
                ? t(lang, "hudCancelCountdown")
                : recording
                  ? t(lang, "recordStopBtn")
                  : t(lang, "recordStartBtn")
            }
            onClick={() => void onRecordClick()}
          >
            {countdownLeft !== null ? (
              <span className="mono">{countdownLeft}</span>
            ) : recording ? (
              <>
                <span className="vf-shutter-sq" aria-hidden="true" />
                <span className="mono">{fmtElapsed(elapsedSecs)}</span>
              </>
            ) : finalizing ? (
              <span>{t(lang, "recordFinalizing")}</span>
            ) : (
              <svg className="vf-shutter-glyph" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
                <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" strokeWidth="1.75" />
                <circle cx="8" cy="8" r="2.75" fill="currentColor" />
              </svg>
            )}
            <span className="vf-tooltip" role="tooltip">
              {countdownLeft !== null
                ? t(lang, "hudCancelCountdown")
                : recording
                  ? t(lang, "recordStopBtn")
                  : t(lang, "recordStartBtn")}
            </span>
          </button>

          <button
            type="button"
            className="vf-util-btn"
            aria-label={t(lang, "hudHomeBtn")}
            disabled={recording || finalizing || countdownLeft !== null}
            onClick={onHome}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9.5Z" />
            </svg>
            <span className="vf-tooltip align-right" role="tooltip">
              {t(lang, "hudHomeBtn")}
            </span>
          </button>

          <button
            type="button"
            className="vf-util-btn"
            aria-label={recording ? t(lang, "hudHideBtn") : t(lang, "hudTooltipClose")}
            onClick={onHideOrClose}
          >
            {recording ? (
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
                <path d="M4 14h6v6M20 10h-6V4M14 10l7-7M10 14l-7 7" />
              </svg>
            ) : (
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
                <path d="M6 6l12 12M18 6L6 18" />
              </svg>
            )}
            <span className="vf-tooltip align-right" role="tooltip">
              {recording ? t(lang, "hudHideBtn") : t(lang, "hudTooltipClose")}
            </span>
          </button>
        </div>
      </div>
    </div>
  );
}

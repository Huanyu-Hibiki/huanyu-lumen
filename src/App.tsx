import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { CanvasAspectBar, type CanvasAspectKey, type FramingModeKey } from "./CanvasAspectBar";
import { HomeView } from "./HomeView";
import { PreviewSlot, type CanvasTool } from "./PreviewSlot";
import { ReviewBar } from "./ReviewBar";
import { SettingsStore } from "./settingsStore";
import { SettingsView, type AppSettings } from "./SettingsView";
import { Timeline } from "./Timeline";
import { TranscriptPanel } from "./TranscriptPanel";
import { detectLang, t, type Lang } from "./i18n";
import { useTheme, type ThemeMode } from "./theme";

interface ExportMp4Resp {
  out_path: string;
  frames: number;
  wall_secs: number;
  ssim_frame0: number;
}

interface ExportSrtResp {
  out_path: string;
  bytes: number;
}

interface CaptureSnapshot {
  recording: boolean;
  finalizing: boolean;
  ocr_running: boolean;
  project_dir?: string | null;
  zoom_cues: number;
  step_cues: number;
  ocr_terms_added: number;
  last_error?: string | null;
}

interface CaptureStopResp {
  snapshot: CaptureSnapshot;
}

interface OpenedProjectResp {
  project_dir: string;
}

interface IrTrackJson {
  kind: string;
  segments: { payload?: { type?: string; layout?: string; cutout?: boolean } }[];
}

interface IrCanvasJson {
  width?: number;
  height?: number;
  aspect?: string;
  framing_mode?: string;
}

interface StateSnapshot {
  ir?: { canvas?: IrCanvasJson; tracks?: IrTrackJson[] };
}

type AppView = "home" | "editor" | "settings";

const DEFAULT_SETTINGS: AppSettings = {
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

function basename(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

function readInitialView(): AppView {
  try {
    const raw = new URLSearchParams(window.location.search).get("view");
    if (raw === "home" || raw === "editor" || raw === "settings") return raw;
  } catch {
    // Ignore malformed query strings.
  }
  return "home";
}

export function App() {
  const { mode: themeMode, resolved: resolvedTheme, setMode: setThemeMode } = useTheme();
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  // Every `settings_save` payload is built here (never from a render snapshot).
  const [settingsStore] = useState(() => new SettingsStore(DEFAULT_SETTINGS));
  const applySettings = (next: AppSettings) => {
    settingsStore.update(next);
    setSettings(next);
  };
  const [view, setView] = useState<AppView>(readInitialView);
  const [prevView, setPrevView] = useState<"home" | "editor">("home");
  const [projectDir, setProjectDir] = useState<string | null>(null);
  const [rev, setRev] = useState(0);
  const [cameraLayout, setCameraLayout] = useState("pip_auto_avoid");
  const [cameraCutout, setCameraCutout] = useState(false);
  const [canvasAspectKey, setCanvasAspectKey] = useState<CanvasAspectKey>("16:9");
  const [canvasAspectRatio, setCanvasAspectRatio] = useState(16 / 9);
  const [framingMode, setFramingMode] = useState<FramingModeKey>("fit_card");
  const [canvasTool, setCanvasTool] = useState<CanvasTool>("zoom");
  const [hasAnnSelection, setHasAnnSelection] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [exportStatus, setExportStatus] = useState("");
  const [enableMic, setEnableMic] = useState(true);
  const [enableSystem, setEnableSystem] = useState(false);
  const [enableCamera, setEnableCamera] = useState(false);
  const [openPopover, setOpenPopover] = useState<"record" | "camera" | "theme" | null>(null);
  const timelineLoadGenRef = useRef(0);
  const [capture, setCapture] = useState<CaptureSnapshot>({
    recording: false,
    finalizing: false,
    ocr_running: false,
    zoom_cues: 0,
    step_cues: 0,
    ocr_terms_added: 0,
  });

  const lang: Lang =
    settings.language === "zh-CN" || settings.language === "en" ? settings.language : detectLang();

  useEffect(() => {
    const id = requestAnimationFrame(() => {
      void invoke("report_ready").catch(() => {});
    });
    return () => cancelAnimationFrame(id);
  }, []);

  // Load persisted user settings & detect whether a diag session preloaded a project.
  useEffect(() => {
    const hasExplicitView = new URLSearchParams(window.location.search).has("view");
    invoke<AppSettings>("settings_get")
      .then((s) => {
        settingsStore.markLoaded(s);
        applySettings(s);
        setEnableMic(s.default_mic);
        setEnableSystem(s.default_system_audio);
        setEnableCamera(s.default_camera);
        if (!new URLSearchParams(window.location.search).has("theme")) {
          if (s.theme === "system" || s.theme === "dark" || s.theme === "light") {
            setThemeMode(s.theme);
          }
        }
      })
      .catch(() => {});

    if (hasExplicitView) return;
    invoke<StateSnapshot>("timeline_state")
      .then(() => {
        setView("editor");
      })
      .catch(() => {
        setView("home");
        void invoke("hide_preview_slot").catch(() => {});
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Listen for floating HUD transitions back to the main editor or Home library.
  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    void listen<{ project_dir?: string }>("project_opened", (ev) => {
      if (disposed) return;
      if (ev.payload?.project_dir) setProjectDir(ev.payload.project_dir);
      setExportStatus(t(lang, "recordOpenedStatus"));
      setRev((r) => r + 1);
      setView("editor");
      void invoke("show_preview_slot").catch(() => {});
      void invoke<CaptureSnapshot>("capture_status")
        .then((snap) => {
          if (!disposed) setCapture(snap);
        })
        .catch(() => {});
    })
      .then((fn) => {
        if (disposed) fn();
        else unsubs.push(fn);
      })
      .catch(() => {});
    void listen("navigate_home", () => {
      if (disposed) return;
      void invoke("project_close").catch(() => {});
      setProjectDir(null);
      setExportStatus("");
      setView("home");
    })
      .then((fn) => {
        if (disposed) fn();
        else unsubs.push(fn);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      for (const fn of unsubs) fn();
    };
  }, [lang]);

  // Explicitly sync native preview slot visibility whenever the active view changes.
  useEffect(() => {
    void invoke(view === "editor" ? "show_preview_slot" : "hide_preview_slot").catch(() => {});
  }, [view]);

  // Dismiss open popovers on outside click or Escape.
  useEffect(() => {
    if (!openPopover) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpenPopover(null);
    };
    const onPointer = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && !target.closest("[data-popover-root]")) {
        setOpenPopover(null);
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPointer);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointer);
    };
  }, [openPopover]);

  // Poll OCR completion after stop-recording until idle OCR finishes (up to 30 s).
  useEffect(() => {
    if (!capture.ocr_running) return;
    const started = Date.now();
    const timer = window.setInterval(() => {
      if (Date.now() - started > 30_000) {
        setCapture((prev) => ({ ...prev, ocr_running: false }));
        window.clearInterval(timer);
        return;
      }
      invoke<CaptureSnapshot>("capture_status")
        .then((snap) => {
          setCapture(snap);
          if (!snap.ocr_running) {
            setExportStatus(`${t(lang, "recordOcrDone")}: ${snap.ocr_terms_added}`);
            window.clearInterval(timer);
          }
        })
        .catch(() => window.clearInterval(timer));
    }, 600);
    return () => window.clearInterval(timer);
  }, [capture.ocr_running, lang]);

  // Keep canvas framing and camera layout selectors derived from the live IR (survives Undo/Redo).
  useEffect(() => {
    if (view !== "editor") return;
    const gen = ++timelineLoadGenRef.current;
    invoke<StateSnapshot>("timeline_state")
      .then((s) => {
        if (gen !== timelineLoadGenRef.current) return;
        const canvas = s?.ir?.canvas;
        const nextAspect: CanvasAspectKey =
          canvas?.aspect === "9:16" || canvas?.aspect === "1:1" ? canvas.aspect : "16:9";
        setCanvasAspectKey(nextAspect);
        if (canvas?.width && canvas?.height && canvas.height > 0) {
          setCanvasAspectRatio(canvas.width / canvas.height);
        } else {
          setCanvasAspectRatio(nextAspect === "9:16" ? 9 / 16 : nextAspect === "1:1" ? 1 : 16 / 9);
        }
        const nextFraming: FramingModeKey =
          canvas?.framing_mode === "fit_card" || canvas?.framing_mode === "smart_crop"
            ? canvas.framing_mode
            : nextAspect === "16:9"
              ? "fit_card"
              : "smart_crop";
        setFramingMode(nextFraming);
        const cam = s?.ir?.tracks?.find((tr) => tr.kind === "camera");
        const layout = cam?.segments?.[0]?.payload?.layout;
        if (layout) setCameraLayout(layout);
        setCameraCutout(Boolean(cam?.segments?.[0]?.payload?.cutout));
      })
      .catch(() => {});
  }, [rev, view, projectDir]);

  const handleSaveSettings = async (patch: Partial<AppSettings>): Promise<boolean> => {
    // `null` before `settings_get` resolved: saving would overwrite the stored
    // credentials with the empty defaults. Wait for the load instead.
    const next = settingsStore.savePayload(patch);
    if (!next) return false;
    applySettings(next);
    setEnableMic(next.default_mic);
    setEnableSystem(next.default_system_audio);
    setEnableCamera(next.default_camera);
    try {
      const saved = await invoke<AppSettings>("settings_save", { settings: next });
      applySettings(saved);
    } catch {
      // Running in static browser preview without Tauri backend.
    }
    return true;
  };

  const handleThemeChange = (next: ThemeMode) => {
    setThemeMode(next);
    const payload = settingsStore.savePayload({ theme: next });
    if (!payload) return;
    applySettings(payload);
    void invoke("settings_save", { settings: payload }).catch(() => {});
  };

  const openProject = async (path: string) => {
    const resp = await invoke<OpenedProjectResp>("project_open", { path });
    setProjectDir(resp.project_dir);
    setExportStatus("");
    setRev((r) => r + 1);
    setView("editor");
  };

  const openSample = async () => {
    const resp = await invoke<OpenedProjectResp>("project_open_sample");
    setProjectDir(resp.project_dir);
    setExportStatus("");
    setRev((r) => r + 1);
    setView("editor");
  };

  const openFloatingHud = async () => {
    setOpenPopover(null);
    try {
      await invoke("hud_open");
    } catch {
      // Static browser preview fallback when Tauri backend is absent.
      setOpenPopover("record");
      setView("editor");
    }
  };

  const startNewRecordingFromHome = () => {
    void openFloatingHud();
  };

  const goHome = async () => {
    if (capture.recording || capture.finalizing) return;
    setOpenPopover(null);
    await invoke("project_close").catch(() => {});
    setProjectDir(null);
    setExportStatus("");
    setView("home");
  };

  const openSettings = (from: "home" | "editor") => {
    setOpenPopover(null);
    setPrevView(from);
    setView("settings");
  };

  const onToggleRecord = async () => {
    if (!capture.recording) {
      setOpenPopover(null);
      setExportStatus("");
      try {
        const snap = await invoke<CaptureSnapshot>("capture_start", {
          options: {
            enable_mic: enableMic,
            enable_system_audio: enableSystem,
            enable_camera: enableCamera,
          },
        });
        setCapture(snap);
      } catch (e) {
        setExportStatus(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
      }
      return;
    }
    setCapture((prev) => ({ ...prev, recording: false, finalizing: true }));
    setExportStatus(t(lang, "recordFinalizing"));
    try {
      const resp = await invoke<CaptureStopResp>("capture_stop");
      setCapture(resp.snapshot);
      if (resp.snapshot.project_dir) setProjectDir(resp.snapshot.project_dir);
      setRev((r) => r + 1);
      setExportStatus(
        resp.snapshot.ocr_running
          ? `${t(lang, "recordOpenedStatus")} · ${t(lang, "recordOcrRunning")}`
          : t(lang, "recordOpenedStatus"),
      );
    } catch (e) {
      setCapture((prev) => ({ ...prev, recording: false, finalizing: false }));
      setExportStatus(`${t(lang, "recordFailedStatus")}: ${String(e)}`);
    }
  };

  const onLayoutChange = async (layout: string) => {
    const prev = cameraLayout;
    setCameraLayout(layout);
    try {
      await invoke("timeline_set_camera_layout", { layout });
      setRev((r) => r + 1);
    } catch (e) {
      setCameraLayout(prev);
      setExportStatus(String(e));
    }
  };

  const onCutoutChange = async (cutout: boolean) => {
    const prev = cameraCutout;
    setCameraCutout(cutout);
    try {
      await invoke("timeline_set_camera_cutout", { cutout });
      setRev((r) => r + 1);
    } catch (e) {
      setCameraCutout(prev);
      setExportStatus(String(e));
    }
  };

  const onExportMp4 = async () => {
    setExporting(true);
    setExportStatus(t(lang, "exportingStatus"));
    try {
      const r = await invoke<ExportMp4Resp>("export_current_project");
      setExportStatus(`${t(lang, "exportDoneStatus")}: ${basename(r.out_path)}`);
    } catch (e) {
      setExportStatus(`${t(lang, "exportFailedStatus")}: ${String(e)}`);
    } finally {
      setExporting(false);
    }
  };

  const onExportSrt = async () => {
    setExporting(true);
    setExportStatus(t(lang, "exportingStatus"));
    try {
      const r = await invoke<ExportSrtResp>("export_current_srt");
      setExportStatus(`${t(lang, "exportDoneStatus")}: ${basename(r.out_path)}`);
    } catch (e) {
      setExportStatus(`${t(lang, "exportFailedStatus")}: ${String(e)}`);
    } finally {
      setExporting(false);
    }
  };

  if (view === "home") {
    return (
      <HomeView
        lang={lang}
        themeMode={themeMode}
        onThemeChange={handleThemeChange}
        onOpenProject={openProject}
        onOpenSample={openSample}
        onNewRecording={startNewRecordingFromHome}
        onOpenSettings={() => openSettings("home")}
      />
    );
  }

  if (view === "settings") {
    return (
      <SettingsView
        lang={lang}
        settings={settings}
        onSave={handleSaveSettings}
        onThemeChange={handleThemeChange}
        onBack={() => setView(prevView)}
        onAsrChanged={() => setRev((r) => r + 1)}
      />
    );
  }

  const recBusy = capture.recording || capture.finalizing;
  const activeProjectPath = capture.project_dir ?? projectDir;
  const projectLabel = activeProjectPath ? basename(activeProjectPath) : null;

  const toolItems: { id: CanvasTool; label: string; tip: string; icon: ReactNode }[] = [
    {
      id: "zoom",
      label: t(lang, "toolZoom"),
      tip: t(lang, "toolZoomTip"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6">
          <path d="M4 9V5a1 1 0 0 1 1-1h4M20 9V5a1 1 0 0 0-1-1h-4M4 15v4a1 1 0 0 0 1 1h4M20 15v4a1 1 0 0 1-1 1h-4" />
          <circle cx="12" cy="12" r="2.5" />
        </svg>
      ),
    },
    {
      id: "mosaic",
      label: t(lang, "toolMosaic"),
      tip: t(lang, "toolMosaicTip"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <rect x="4" y="4" width="6" height="6" />
          <rect x="14" y="4" width="6" height="6" />
          <rect x="4" y="14" width="6" height="6" />
          <rect x="14" y="14" width="6" height="6" />
        </svg>
      ),
    },
    {
      id: "blur",
      label: t(lang, "toolBlur"),
      tip: t(lang, "toolBlurTip"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <path d="M12 3.5c-3.8 4.6-6 7.8-6 10.7a6 6 0 0 0 12 0c0-2.9-2.2-6.1-6-10.7Z" />
          <path d="M9.5 14.5a2.8 2.8 0 0 0 2.8 2.8" strokeOpacity="0.6" />
        </svg>
      ),
    },
    {
      id: "highlight",
      label: t(lang, "toolHighlight"),
      tip: t(lang, "toolHighlightTip"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <rect x="4" y="6" width="16" height="12" rx="2" />
        </svg>
      ),
    },
    {
      id: "arrow",
      label: t(lang, "toolArrow"),
      tip: t(lang, "toolArrowTip"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <path d="M7 17L17 7M9 7h8v8" />
        </svg>
      ),
    },
  ];

  const displayCameraLayout =
    cameraLayout === "split_top" && canvasAspectKey !== "9:16" ? "pip_auto_avoid" : cameraLayout;

  const cameraLayoutText = (() => {
    switch (displayCameraLayout) {
      case "split_top":
        return t(lang, "layoutSplitTop");
      case "pip_fixed":
        return t(lang, "layoutPipFixed");
      case "fullscreen":
        return t(lang, "layoutFullscreen");
      case "hidden":
        return t(lang, "layoutHidden");
      default:
        return t(lang, "layoutPipAuto");
    }
  })();

  const themeIcon = (() => {
    if (themeMode === "system") {
      return (
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
          <rect x="3" y="4" width="18" height="12" rx="2" />
          <path d="M8 20h8M12 16v4" />
        </svg>
      );
    }
    if (resolvedTheme === "light") {
      return (
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
          <circle cx="12" cy="12" r="4" />
          <path d="M12 2v2.5M12 19.5V22M4.9 4.9l1.8 1.8M17.3 17.3l1.8 1.8M2 12h2.5M19.5 12H22M4.9 19.1l1.8-1.8M17.3 6.7l1.8-1.8" />
        </svg>
      );
    }
    return (
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
        <path d="M20 14.5A8 8 0 0 1 9.5 4a7.5 7.5 0 1 0 10.5 10.5Z" />
      </svg>
    );
  })();

  const themeOptions: { id: ThemeMode; label: string }[] = [
    { id: "system", label: t(lang, "themeSystem") },
    { id: "dark", label: t(lang, "themeDark") },
    { id: "light", label: t(lang, "themeLight") },
  ];

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand-group">
          <button
            type="button"
            className="topbar-icon-btn topbar-ghost-btn"
            aria-label={t(lang, "backToHomeBtn")}
            title={t(lang, "backToHomeBtn")}
            disabled={recBusy}
            onClick={() => void goHome()}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9.5Z" />
            </svg>
          </button>
          <svg className="lumen-mark-svg" width="20" height="20" viewBox="0 0 256 256" aria-hidden="true">
            <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
            <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
          </svg>
          <span className="title">{t(lang, "appTitle")}</span>
          {projectLabel && <span className="project-crumb mono">/ {projectLabel}</span>}
        </div>

        <div className="topbar-center">
          <div className="mode-switch" role="group" aria-label={t(lang, "workspaceModeLabel")} data-popover-root>
            <button
              type="button"
              className={`mode-item${openPopover === "record" || capture.recording ? " active" : ""}`}
              onClick={() => {
                if (capture.recording) {
                  setOpenPopover((p) => (p === "record" ? null : "record"));
                } else {
                  void openFloatingHud();
                }
              }}
            >
              {t(lang, "modeRecord")}
            </button>
            <button
              type="button"
              className={`mode-item${openPopover !== "record" && !capture.recording ? " active" : ""}`}
              onClick={() => setOpenPopover(null)}
            >
              {t(lang, "modeEdit")}
            </button>
            {openPopover === "record" && (
              <div className="popover popover-record" role="dialog" aria-label={t(lang, "recordSettingsTitle")}>
                <div className="popover-title">{t(lang, "recordSettingsTitle")}</div>
                <label className="popover-check">
                  <input
                    type="checkbox"
                    checked={enableMic}
                    disabled={recBusy}
                    onChange={(e) => setEnableMic(e.target.checked)}
                  />
                  <span>{t(lang, "recordMicToggle")}</span>
                </label>
                <label className="popover-check">
                  <input
                    type="checkbox"
                    checked={enableSystem}
                    disabled={recBusy}
                    onChange={(e) => setEnableSystem(e.target.checked)}
                  />
                  <span>{t(lang, "recordSystemToggle")}</span>
                </label>
                <label className="popover-check">
                  <input
                    type="checkbox"
                    checked={enableCamera}
                    disabled={recBusy}
                    onChange={(e) => setEnableCamera(e.target.checked)}
                  />
                  <span>{t(lang, "recordCameraToggle")}</span>
                </label>
                <button
                  type="button"
                  className={`popover-start popover-rec-btn${capture.recording ? " recording" : ""}`}
                  disabled={capture.finalizing || exporting}
                  onClick={() => void onToggleRecord()}
                >
                  <span className="rec-dot" aria-hidden="true" />
                  {capture.finalizing
                    ? t(lang, "recordFinalizing")
                    : capture.recording
                      ? t(lang, "recordStopBtn")
                      : t(lang, "recordStartBtn")}
                </button>
              </div>
            )}
          </div>
          <CanvasAspectBar
            lang={lang}
            aspect={canvasAspectKey}
            framingMode={framingMode}
            disabled={recBusy || exporting}
            onChanged={() => setRev((r) => r + 1)}
            onError={setExportStatus}
          />
        </div>

        <div className="topbar-controls">
          {exportStatus && (
            <span className="topbar-status" title={exportStatus}>
              {exportStatus}
            </span>
          )}
          {capture.recording || capture.finalizing ? (
            <button
              type="button"
              className={`rec-btn${capture.recording ? " recording" : ""}`}
              disabled={capture.finalizing || exporting}
              onClick={() => void onToggleRecord()}
            >
              <span className="rec-dot" aria-hidden="true" />
              {capture.finalizing ? t(lang, "recordFinalizing") : t(lang, "recordStopBtn")}
            </button>
          ) : null}
          {capture.recording && <span className="rec-badge mono">{t(lang, "recordLiveBadge")}</span>}
          <button
            type="button"
            className="topbar-ghost-btn"
            onClick={() => void invoke("teleprompter_toggle").catch(() => {})}
          >
            {t(lang, "teleprompterBtn")}
          </button>
          <div className="theme-wrap" data-popover-root>
            <button
              type="button"
              className={`theme-btn topbar-ghost-btn${openPopover === "theme" ? " open" : ""}`}
              title={t(lang, "themeBtn")}
              aria-label={t(lang, "themeBtn")}
              aria-expanded={openPopover === "theme"}
              onClick={() => setOpenPopover((p) => (p === "theme" ? null : "theme"))}
            >
              {themeIcon}
            </button>
            {openPopover === "theme" && (
              <div className="popover popover-theme" role="menu" aria-label={t(lang, "themeTitle")}>
                <div className="popover-title">{t(lang, "themeTitle")}</div>
                {themeOptions.map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    role="menuitemradio"
                    aria-checked={themeMode === opt.id}
                    className={`theme-option${themeMode === opt.id ? " active" : ""}`}
                    onClick={() => {
                      handleThemeChange(opt.id);
                      setOpenPopover(null);
                    }}
                  >
                    <span>{opt.label}</span>
                    {themeMode === opt.id && (
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" aria-hidden="true">
                        <path d="M5 12.5l4.5 4.5L19 7.5" />
                      </svg>
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>
          <button
            type="button"
            className="topbar-icon-btn topbar-ghost-btn"
            aria-label={t(lang, "settingsBtn")}
            title={t(lang, "settingsBtn")}
            onClick={() => openSettings("editor")}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
            </svg>
          </button>
          <button
            type="button"
            className="topbar-secondary-btn"
            disabled={exporting || recBusy}
            onClick={() => void onExportSrt()}
          >
            {t(lang, "exportSrtBtn")}
          </button>
          <button
            type="button"
            className="btn-primary"
            disabled={exporting || recBusy}
            onClick={() => void onExportMp4()}
          >
            {t(lang, "exportMp4Btn")}
          </button>
        </div>
      </header>

      <ReviewBar lang={lang} onChanged={() => setRev((r) => r + 1)} />

      <aside className="tool-rail" aria-label={t(lang, "canvasToolLabel")} data-popover-root>
        {toolItems.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`rail-btn${canvasTool === item.id ? " active" : ""}`}
            aria-label={item.label}
            aria-pressed={canvasTool === item.id}
            onClick={() => setCanvasTool(item.id)}
          >
            {item.icon}
            <span className="rail-tooltip" role="tooltip">
              <strong>{item.label}</strong>
              <span className="rail-tooltip-sub">{item.tip}</span>
            </span>
          </button>
        ))}
        <div className="rail-sep" />
        <button
          type="button"
          className={`rail-btn${openPopover === "camera" ? " open" : ""}`}
          aria-label={t(lang, "cameraPopoverTitle")}
          aria-expanded={openPopover === "camera"}
          onClick={() => setOpenPopover((p) => (p === "camera" ? null : "camera"))}
        >
          <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
            <circle cx="12" cy="9" r="3.5" />
            <path d="M5.5 19a6.5 6.5 0 0 1 13 0" />
          </svg>
          {openPopover !== "camera" && (
            <span className="rail-tooltip" role="tooltip">
              <strong>{t(lang, "cameraPopoverTitle")}</strong>
              <span className="rail-tooltip-sub">{t(lang, "toolCameraTip")}</span>
            </span>
          )}
        </button>
        {openPopover === "camera" && (
          <div className="popover popover-camera" role="dialog" aria-label={t(lang, "cameraPopoverTitle")}>
            <div className="popover-title">{t(lang, "cameraPopoverTitle")}</div>
            <label className="popover-field">
              <span>{t(lang, "cameraLayoutLabel")}</span>
              <select
                value={displayCameraLayout}
                onChange={(e) => void onLayoutChange(e.target.value)}
              >
                <option value="pip_auto_avoid">{t(lang, "layoutPipAuto")}</option>
                <option value="pip_fixed">{t(lang, "layoutPipFixed")}</option>
                {canvasAspectKey === "9:16" && (
                  <option value="split_top">{t(lang, "layoutSplitTop")}</option>
                )}
                <option value="fullscreen">{t(lang, "layoutFullscreen")}</option>
                <option value="hidden">{t(lang, "layoutHidden")}</option>
              </select>
            </label>
            <label className="popover-check">
              <input
                type="checkbox"
                checked={cameraCutout}
                onChange={(e) => void onCutoutChange(e.target.checked)}
              />
              <span>{t(lang, "cameraCutoutToggle")}</span>
            </label>
          </div>
        )}
      </aside>

      <PreviewSlot
        lang={lang}
        tool={canvasTool}
        refreshKey={rev}
        aspectKey={canvasAspectKey}
        canvasAspect={canvasAspectRatio}
        onZoomAdded={() => setRev((r) => r + 1)}
        onSelectionChange={setHasAnnSelection}
      />

      <Timeline
        lang={lang}
        theme={resolvedTheme}
        refreshKey={rev}
        onChanged={() => setRev((r) => r + 1)}
      />

      <TranscriptPanel lang={lang} refreshKey={rev} onChanged={() => setRev((r) => r + 1)} />

      <footer className="hintbar">
        <span className="hint">
          {t(
            lang,
            hasAnnSelection
              ? "annDragHint"
              : canvasTool === "zoom"
                ? "canvasMarqueeHint"
                : "canvasAnnotationHint",
          )}
        </span>
        <span className="hint-meta">
          {t(lang, "cameraLayoutLabel")} · {cameraLayoutText}
          {cameraCutout ? ` · ${t(lang, "cameraCutoutToggle")}` : ""}
        </span>
      </footer>
    </div>
  );
}

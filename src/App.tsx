import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { PreviewSlot, type CanvasTool } from "./PreviewSlot";
import { ReviewBar } from "./ReviewBar";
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

interface IrTrackJson {
  kind: string;
  segments: { payload?: { type?: string; layout?: string; cutout?: boolean } }[];
}

interface StateSnapshot {
  ir?: { tracks?: IrTrackJson[] };
}

function basename(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

export function App() {
  const [lang] = useState<Lang>(detectLang());
  const { mode: themeMode, resolved: resolvedTheme, setMode: setThemeMode } = useTheme();
  const [rev, setRev] = useState(0);
  const [cameraLayout, setCameraLayout] = useState("pip_auto_avoid");
  const [cameraCutout, setCameraCutout] = useState(false);
  const [canvasTool, setCanvasTool] = useState<CanvasTool>("zoom");
  const [exporting, setExporting] = useState(false);
  const [exportStatus, setExportStatus] = useState("");
  const [enableMic, setEnableMic] = useState(true);
  const [enableSystem, setEnableSystem] = useState(false);
  const [enableCamera, setEnableCamera] = useState(false);
  const [openPopover, setOpenPopover] = useState<"record" | "camera" | "theme" | null>(null);
  const shellRef = useRef<HTMLDivElement>(null);
  const [capture, setCapture] = useState<CaptureSnapshot>({
    recording: false,
    finalizing: false,
    ocr_running: false,
    zoom_cues: 0,
    step_cues: 0,
    ocr_terms_added: 0,
  });

  useEffect(() => {
    const id = requestAnimationFrame(() => {
      void invoke("report_ready").catch(() => {});
    });
    return () => cancelAnimationFrame(id);
  }, []);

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

  // Keep camera layout selector derived from the live IR (survives Undo/Redo).
  useEffect(() => {
    invoke<StateSnapshot>("timeline_state")
      .then((s) => {
        const cam = s?.ir?.tracks?.find((tr) => tr.kind === "camera");
        const layout = cam?.segments?.[0]?.payload?.layout;
        if (layout) setCameraLayout(layout);
        setCameraCutout(Boolean(cam?.segments?.[0]?.payload?.cutout));
      })
      .catch(() => {});
  }, [rev]);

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

  const recBusy = capture.recording || capture.finalizing;
  const projectLabel = capture.project_dir ? basename(capture.project_dir) : null;

  const toolItems: { id: CanvasTool; label: string; icon: ReactNode }[] = [
    {
      id: "zoom",
      label: t(lang, "toolZoom"),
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
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <rect x="4" y="6" width="16" height="12" rx="2" />
        </svg>
      ),
    },
    {
      id: "arrow",
      label: t(lang, "toolArrow"),
      icon: (
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <path d="M7 17L17 7M9 7h8v8" />
        </svg>
      ),
    },
  ];

  const cameraLayoutText = (() => {
    switch (cameraLayout) {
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
    <div className="shell" ref={shellRef}>
      <header className="topbar">
        <div className="brand-group">
          <svg
            className="lumen-mark-svg"
            width="22"
            height="22"
            viewBox="0 0 256 256"
            aria-hidden="true"
          >
            <path
              className="lumen-mark-primary"
              d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z"
            />
            <path
              className="lumen-mark-accent"
              d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z"
            />
          </svg>
          <span className="title">{t(lang, "appTitle")}</span>
          {projectLabel && <span className="project-crumb mono">/ {projectLabel}</span>}
        </div>

        <div className="mode-switch" role="group" aria-label="Workspace mode" data-popover-root>
          <button
            type="button"
            className={`mode-item${openPopover === "record" || capture.recording ? " active" : ""}`}
            onClick={() => setOpenPopover((p) => (p === "record" ? null : "record"))}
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

        <div className="topbar-controls">
          {exportStatus && (
            <span className="topbar-status" title={exportStatus}>
              {exportStatus}
            </span>
          )}
          <button
            type="button"
            className={`rec-btn${capture.recording ? " recording" : ""}`}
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
          {capture.recording && <span className="rec-badge mono">{t(lang, "recordLiveBadge")}</span>}
          <button
            type="button"
            onClick={() => void invoke("teleprompter_toggle").catch(() => {})}
          >
            {t(lang, "teleprompterBtn")}
          </button>
          <div className="theme-wrap" data-popover-root>
            <button
              type="button"
              className={`theme-btn${openPopover === "theme" ? " open" : ""}`}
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
                      setThemeMode(opt.id);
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
          <button type="button" disabled={exporting || recBusy} onClick={() => void onExportSrt()}>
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
            title={item.label}
            aria-label={item.label}
            aria-pressed={canvasTool === item.id}
            onClick={() => setCanvasTool(item.id)}
          >
            {item.icon}
          </button>
        ))}
        <div className="rail-sep" />
        <button
          type="button"
          className={`rail-btn${openPopover === "camera" ? " open" : ""}`}
          title={`${t(lang, "cameraLayoutLabel")} · ${cameraLayoutText}`}
          aria-label={t(lang, "cameraPopoverTitle")}
          aria-expanded={openPopover === "camera"}
          onClick={() => setOpenPopover((p) => (p === "camera" ? null : "camera"))}
        >
          <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
            <circle cx="12" cy="9" r="3.5" />
            <path d="M5.5 19a6.5 6.5 0 0 1 13 0" />
          </svg>
        </button>
        {openPopover === "camera" && (
          <div className="popover popover-camera" role="dialog" aria-label={t(lang, "cameraPopoverTitle")}>
            <div className="popover-title">{t(lang, "cameraPopoverTitle")}</div>
            <label className="popover-field">
              <span>{t(lang, "cameraLayoutLabel")}</span>
              <select
                value={cameraLayout}
                onChange={(e) => void onLayoutChange(e.target.value)}
              >
                <option value="pip_auto_avoid">{t(lang, "layoutPipAuto")}</option>
                <option value="pip_fixed">{t(lang, "layoutPipFixed")}</option>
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

      <PreviewSlot tool={canvasTool} onZoomAdded={() => setRev((r) => r + 1)} />

      <Timeline
        lang={lang}
        theme={resolvedTheme}
        refreshKey={rev}
        onChanged={() => setRev((r) => r + 1)}
      />

      <TranscriptPanel lang={lang} refreshKey={rev} onChanged={() => setRev((r) => r + 1)} />

      <footer className="hintbar">
        <span className="hint">
          {t(lang, canvasTool === "zoom" ? "canvasMarqueeHint" : "canvasAnnotationHint")}
        </span>
        <span className="hint-meta">
          {t(lang, "cameraLayoutLabel")} · {cameraLayoutText}
          {cameraCutout ? ` · ${t(lang, "cameraCutoutToggle")}` : ""}
        </span>
      </footer>
    </div>
  );
}

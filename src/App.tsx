import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { PreviewSlot, type CanvasTool } from "./PreviewSlot";
import { ReviewBar } from "./ReviewBar";
import { Timeline } from "./Timeline";
import { TranscriptPanel } from "./TranscriptPanel";
import { detectLang, t, type Lang } from "./i18n";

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
  const [rev, setRev] = useState(0);
  const [cameraLayout, setCameraLayout] = useState("pip_auto_avoid");
  const [cameraCutout, setCameraCutout] = useState(false);
  const [canvasTool, setCanvasTool] = useState<CanvasTool>("zoom");
  const [exporting, setExporting] = useState(false);
  const [exportStatus, setExportStatus] = useState("");
  const [enableMic, setEnableMic] = useState(true);
  const [enableSystem, setEnableSystem] = useState(false);
  const [enableCamera, setEnableCamera] = useState(false);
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

  return (
    <div className="shell">
      <header className="topbar">
        <span className="title">{t(lang, "appTitle")}</span>
        <div className="topbar-controls">
          <label className="rec-toggle">
            <input
              type="checkbox"
              checked={enableMic}
              disabled={recBusy}
              onChange={(e) => setEnableMic(e.target.checked)}
            />
            <span>{t(lang, "recordMicToggle")}</span>
          </label>
          <label className="rec-toggle">
            <input
              type="checkbox"
              checked={enableSystem}
              disabled={recBusy}
              onChange={(e) => setEnableSystem(e.target.checked)}
            />
            <span>{t(lang, "recordSystemToggle")}</span>
          </label>
          <label className="rec-toggle">
            <input
              type="checkbox"
              checked={enableCamera}
              disabled={recBusy}
              onChange={(e) => setEnableCamera(e.target.checked)}
            />
            <span>{t(lang, "recordCameraToggle")}</span>
          </label>
          <button
            className={`rec-btn${capture.recording ? " recording" : ""}`}
            disabled={capture.finalizing || exporting}
            onClick={() => void onToggleRecord()}
          >
            {capture.finalizing
              ? t(lang, "recordFinalizing")
              : capture.recording
                ? t(lang, "recordStopBtn")
                : t(lang, "recordStartBtn")}
          </button>
          {capture.recording && <span className="rec-badge">{t(lang, "recordLiveBadge")}</span>}
          <label className="topbar-label">
            <span>{t(lang, "canvasToolLabel")}</span>
            <select
              value={canvasTool}
              onChange={(e) => setCanvasTool(e.target.value as CanvasTool)}
            >
              <option value="zoom">{t(lang, "toolZoom")}</option>
              <option value="mosaic">{t(lang, "toolMosaic")}</option>
              <option value="blur">{t(lang, "toolBlur")}</option>
              <option value="highlight">{t(lang, "toolHighlight")}</option>
              <option value="arrow">{t(lang, "toolArrow")}</option>
            </select>
          </label>
          <label className="topbar-label">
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
          <label className="rec-toggle">
            <input
              type="checkbox"
              checked={cameraCutout}
              onChange={(e) => void onCutoutChange(e.target.checked)}
            />
            <span>{t(lang, "cameraCutoutToggle")}</span>
          </label>
          <button onClick={() => void invoke("teleprompter_toggle").catch(() => {})}>
            {t(lang, "teleprompterBtn")}
          </button>
          <button disabled={exporting || recBusy} onClick={() => void onExportMp4()}>
            {t(lang, "exportMp4Btn")}
          </button>
          <button disabled={exporting || recBusy} onClick={() => void onExportSrt()}>
            {t(lang, "exportSrtBtn")}
          </button>
          {exportStatus && <span className="topbar-status">{exportStatus}</span>}
        </div>
      </header>
      <ReviewBar lang={lang} onChanged={() => setRev((r) => r + 1)} />
      <PreviewSlot tool={canvasTool} onZoomAdded={() => setRev((r) => r + 1)} />
      <Timeline lang={lang} refreshKey={rev} onChanged={() => setRev((r) => r + 1)} />
      <TranscriptPanel
        lang={lang}
        refreshKey={rev}
        onChanged={() => setRev((r) => r + 1)}
      />
      <footer className="hintbar">
        <span className="hint">
          {t(lang, canvasTool === "zoom" ? "canvasMarqueeHint" : "canvasAnnotationHint")}
        </span>
      </footer>
    </div>
  );
}

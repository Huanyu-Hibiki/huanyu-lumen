import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { PreviewSlot } from "./PreviewSlot";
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

interface IrTrackJson {
  kind: string;
  segments: { payload?: { type?: string; layout?: string } }[];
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
  const [exporting, setExporting] = useState(false);
  const [exportStatus, setExportStatus] = useState("");

  useEffect(() => {
    const id = requestAnimationFrame(() => {
      void invoke("report_ready").catch(() => {});
    });
    return () => cancelAnimationFrame(id);
  }, []);

  // Keep camera layout selector derived from the live IR (survives Undo/Redo).
  useEffect(() => {
    invoke<StateSnapshot>("timeline_state")
      .then((s) => {
        const cam = s?.ir?.tracks?.find((tr) => tr.kind === "camera");
        const layout = cam?.segments?.[0]?.payload?.layout;
        if (layout) setCameraLayout(layout);
      })
      .catch(() => {});
  }, [rev]);

  const onLayoutChange = async (layout: string) => {
    setCameraLayout(layout);
    await invoke("timeline_set_camera_layout", { layout }).catch(() => {});
    setRev((r) => r + 1);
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

  return (
    <div className="shell">
      <header className="topbar">
        <span className="title">{t(lang, "appTitle")}</span>
        <div className="topbar-controls">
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
          <button disabled={exporting} onClick={() => void onExportMp4()}>
            {t(lang, "exportMp4Btn")}
          </button>
          <button disabled={exporting} onClick={() => void onExportSrt()}>
            {t(lang, "exportSrtBtn")}
          </button>
          {exportStatus && <span className="topbar-status">{exportStatus}</span>}
        </div>
      </header>
      <ReviewBar lang={lang} onChanged={() => setRev((r) => r + 1)} />
      <PreviewSlot onZoomAdded={() => setRev((r) => r + 1)} />
      <Timeline lang={lang} refreshKey={rev} onChanged={() => setRev((r) => r + 1)} />
      <TranscriptPanel
        lang={lang}
        refreshKey={rev}
        onChanged={() => setRev((r) => r + 1)}
      />
      <footer className="hintbar">
        <span className="hint">{t(lang, "canvasMarqueeHint")}</span>
      </footer>
    </div>
  );
}

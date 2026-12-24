import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { t, type Lang } from "./i18n";

interface ModelStatus {
  id: string;
  filename: string;
  size_bytes: number;
  is_default: boolean;
  installed: boolean;
  path: string | null;
}

type AsrJobStatus =
  | { state: "idle" }
  | {
      state: "running";
      job_id: number;
      stage: "loading_audio" | "resampling" | "transcribing" | "validating";
    }
  | { state: "completed"; job_id: number }
  | { state: "cancelled"; job_id: number }
  | { state: "failed"; job_id: number; error: string };

interface DownloadSnapshot {
  state: "idle" | "downloading" | "failed";
  model_id: string | null;
  downloaded_bytes: number;
  total_bytes: number | null;
  error: string | null;
}

interface AsrOverview {
  provider?: string;
  cloud_configured?: boolean;
  backend: string;
  engine_available: boolean;
  models_dir: string;
  models: ModelStatus[];
  job: AsrJobStatus;
  download: DownloadSnapshot;
}

interface AsrPollResult {
  job: AsrJobStatus;
  applied: boolean;
}

function formatSize(bytes: number): string {
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
  return `${Math.round(bytes / 1_000_000)} MB`;
}

function stageLabel(lang: Lang, stage: Extract<AsrJobStatus, { state: "running" }>["stage"]): string {
  switch (stage) {
    case "loading_audio":
      return t(lang, "asrStageLoading");
    case "resampling":
      return t(lang, "asrStageResampling");
    case "transcribing":
      return t(lang, "asrStageTranscribing");
    case "validating":
      return t(lang, "asrStageValidating");
  }
}

export function AsrPanel({
  lang,
  providerOverride,
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  providerOverride?: "local_whisper" | "volcengine" | "aliyun";
  refreshKey?: number;
  onChanged: () => void;
}) {
  const [overview, setOverview] = useState<AsrOverview | null>(null);
  const [selectedModel, setSelectedModel] = useState("ggml-small");
  const [showModels, setShowModels] = useState(false);
  const [importPath, setImportPath] = useState<Record<string, string>>({});
  const [message, setMessage] = useState("");

  const refreshOverview = useCallback(async () => {
    const data = await invoke<AsrOverview>("asr_overview").catch(() => null);
    if (!data) return;
    setOverview(data);
    setSelectedModel((curr) => {
      if (data.models.some((m) => m.id === curr)) return curr;
      return data.models.find((m) => m.is_default)?.id ?? data.models[0]?.id ?? curr;
    });
  }, []);

  useEffect(() => {
    void refreshOverview();
  }, [refreshOverview, refreshKey]);

  const jobRunning = overview?.job.state === "running";
  const downloading = overview?.download.state === "downloading";
  const provider = providerOverride ?? overview?.provider ?? "local_whisper";
  const isCloud = provider === "volcengine" || provider === "aliyun";

  useEffect(() => {
    if (!jobRunning) return;
    const id = window.setInterval(() => {
      void invoke<AsrPollResult>("asr_poll_status")
        .then((res) => {
          setOverview((prev) => (prev ? { ...prev, job: res.job } : prev));
          if (res.applied) {
            setMessage(t(lang, "asrStatusCompleted"));
            onChanged();
          } else if (res.job.state === "cancelled") {
            setMessage(t(lang, "asrStatusCancelled"));
          } else if (res.job.state === "failed") {
            setMessage(`${t(lang, "asrStatusFailed")}: ${res.job.error}`);
          }
        })
        .catch(() => {});
    }, 400);
    return () => window.clearInterval(id);
  }, [jobRunning, lang, onChanged]);

  useEffect(() => {
    if (!downloading) return;
    const id = window.setInterval(() => {
      void refreshOverview();
    }, 500);
    return () => window.clearInterval(id);
  }, [downloading, refreshOverview]);

  const onStartTranscribe = async () => {
    setMessage("");
    try {
      await invoke("asr_start_transcribe", { modelId: selectedModel, language: "auto" });
      await refreshOverview();
    } catch (e) {
      setMessage(`${t(lang, "asrStatusFailed")}: ${String(e)}`);
    }
  };

  const onCancelTranscribe = async () => {
    await invoke("asr_cancel_transcribe").catch(() => {});
    await refreshOverview();
  };

  const onDownload = async (modelId: string) => {
    setMessage("");
    try {
      await invoke("asr_download_model", { modelId });
      await refreshOverview();
    } catch (e) {
      setMessage(`${t(lang, "asrDownloadFailed")}: ${String(e)}`);
    }
  };

  const onCancelDownload = async () => {
    await invoke("asr_cancel_download").catch(() => {});
    await refreshOverview();
  };

  const onRemove = async (modelId: string) => {
    try {
      await invoke("asr_remove_model", { modelId });
      await refreshOverview();
    } catch (e) {
      setMessage(String(e));
    }
  };

  const onImport = async (modelId: string) => {
    const sourcePath = (importPath[modelId] ?? "").trim();
    if (!sourcePath) return;
    setMessage("");
    try {
      await invoke("asr_import_model", { modelId, sourcePath });
      setImportPath((prev) => ({ ...prev, [modelId]: "" }));
      setMessage(t(lang, "asrModelImported"));
      await refreshOverview();
    } catch (e) {
      setMessage(String(e));
    }
  };

  const statusText = (() => {
    if (overview?.job.state === "running") return stageLabel(lang, overview.job.stage);
    if (message) return message;
    if (overview?.download.state === "failed" && overview.download.error) {
      return `${t(lang, "asrDownloadFailed")}: ${overview.download.error}`;
    }
    return "";
  })();

  const providerBadge =
    provider === "volcengine"
      ? t(lang, "settingsAsrVolc")
      : provider === "aliyun"
        ? t(lang, "settingsAsrAliyun")
        : overview?.backend ?? "—";

  const engineActive = isCloud ? Boolean(overview?.cloud_configured) : Boolean(overview?.engine_available);
  return (
    <div className="asr-box">
      <div className="asr-header">
        <span className="asr-title">
          {isCloud ? t(lang, "asrCloudSectionTitle") : t(lang, "asrSectionTitle")}
        </span>
        <span className={`asr-badge${engineActive ? " active" : ""}`}>
          {t(lang, "asrBackendLabel")}: {providerBadge}
        </span>
      </div>
      {overview && !overview.engine_available && (
        <div className="asr-hint">
          {isCloud ? t(lang, "asrCloudIncompleteHint") : t(lang, "asrEngineUnavailable")}
        </div>
      )}
      <div className="asr-actions">
        {!isCloud && (
          <select
            value={selectedModel}
            disabled={jobRunning}
            onChange={(e) => setSelectedModel(e.target.value)}
          >
            {overview && overview.models.length > 0 ? (
              overview.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.id}
                </option>
              ))
            ) : (
              <option value={selectedModel}>{selectedModel}</option>
            )}
          </select>
        )}
        {jobRunning ? (
          <button type="button" onClick={() => void onCancelTranscribe()}>
            {t(lang, "asrCancelBtn")}
          </button>
        ) : (
          <button
            type="button"
            disabled={isCloud && overview !== null && !overview.cloud_configured}
            onClick={() => void onStartTranscribe()}
          >
            {isCloud ? t(lang, "asrCloudTranscribeBtn") : t(lang, "asrTranscribeBtn")}
          </button>
        )}
        {!isCloud && (
          <button type="button" onClick={() => setShowModels((v) => !v)}>
            {showModels ? t(lang, "asrModelsHide") : t(lang, "asrModelsToggle")}
          </button>
        )}
      </div>
      {statusText && <div className="asr-status">{statusText}</div>}
      {!isCloud && showModels && overview && (
        <div className="asr-models">
          {overview.models.map((m) => {
            const isDl = downloading && overview.download.model_id === m.id;
            return (
              <div key={m.id} className="asr-model-row">
                <div className="asr-model-meta">
                  <span>
                    {m.id} {m.is_default ? `(${t(lang, "asrDefaultBadge")})` : ""}
                  </span>
                  <span className="asr-model-size">
                    {formatSize(m.size_bytes)} ·{" "}
                    {m.installed ? t(lang, "asrModelInstalled") : t(lang, "asrModelMissing")}
                  </span>
                </div>
                <div className="asr-model-btns">
                  {isDl ? (
                    <>
                      <span className="asr-model-size">
                        {formatSize(overview.download.downloaded_bytes)} / {formatSize(m.size_bytes)}
                      </span>
                      <button type="button" onClick={() => void onCancelDownload()}>
                        {t(lang, "asrCancelDownloadBtn")}
                      </button>
                    </>
                  ) : m.installed ? (
                    <button type="button" onClick={() => void onRemove(m.id)}>
                      {t(lang, "asrRemoveBtn")}
                    </button>
                  ) : (
                    <button
                      type="button"
                      disabled={downloading}
                      onClick={() => void onDownload(m.id)}
                    >
                      {t(lang, "asrDownloadBtn")}
                    </button>
                  )}
                </div>
                <div className="asr-import-row">
                  <input
                    type="text"
                    placeholder={t(lang, "asrImportPlaceholder")}
                    value={importPath[m.id] ?? ""}
                    onChange={(e) =>
                      setImportPath((prev) => ({ ...prev, [m.id]: e.target.value }))
                    }
                  />
                  <button type="button" onClick={() => void onImport(m.id)}>
                    {t(lang, "asrImportBtn")}
                  </button>
                </div>
              </div>
            );
          })}
          <div className="asr-note">{t(lang, "asrNoLlmNote")}</div>
        </div>
      )}
    </div>
  );
}

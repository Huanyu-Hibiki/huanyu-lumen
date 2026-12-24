import { useEffect, useState } from "react";
import { AsrPanel } from "./AsrPanel";
import { t, type Lang } from "./i18n";
import type { ThemeMode } from "./theme";

export interface AppSettings {
  language: "auto" | "zh-CN" | "en";
  theme: ThemeMode;
  projects_dir: string;
  default_mic: boolean;
  default_system_audio: boolean;
  default_camera: boolean;
  countdown_secs: number;
  auto_show_teleprompter: boolean;
  asr_provider: "local_whisper" | "volcengine" | "aliyun";
  asr_default_model: string;
  volc_app_id: string;
  volc_access_token: string;
  volc_resource_id: string;
  aliyun_api_key: string;
  aliyun_model: string;
  aliyun_base_url: string;
}

type SettingsTab = "general" | "capture" | "asr" | "about";

function readInitialTab(): SettingsTab {
  try {
    const raw = new URLSearchParams(window.location.search).get("tab");
    if (raw === "general" || raw === "capture" || raw === "asr" || raw === "about") {
      return raw;
    }
  } catch {
    // Ignore malformed query string.
  }
  return "general";
}

export function SettingsView({
  lang,
  settings,
  onSave,
  onThemeChange,
  onBack,
  onAsrChanged,
}: {
  lang: Lang;
  settings: AppSettings;
  /** Receives the changed fields only; the parent merges them over the latest state. */
  /** Receives the changed fields only; resolves `false` when nothing was persisted. */
  onSave: (patch: Partial<AppSettings>) => Promise<boolean>;
  onThemeChange: (next: ThemeMode) => void;
  onBack: () => void;
  onAsrChanged: () => void;
}) {
  const [tab, setTab] = useState<SettingsTab>(readInitialTab);
  const [selectedProvider, setSelectedProvider] = useState<AppSettings["asr_provider"]>(
    settings.asr_provider,
  );
  const [dirDraft, setDirDraft] = useState(settings.projects_dir);
  const [volcAppId, setVolcAppId] = useState(settings.volc_app_id);
  const [volcToken, setVolcToken] = useState(settings.volc_access_token);
  const [volcTokenDirty, setVolcTokenDirty] = useState(false);
  const [volcResourceId, setVolcResourceId] = useState(settings.volc_resource_id);
  const [showVolcToken, setShowVolcToken] = useState(false);
  const [aliyunKey, setAliyunKey] = useState(settings.aliyun_api_key);
  const [aliyunKeyDirty, setAliyunKeyDirty] = useState(false);
  const [aliyunModel, setAliyunModel] = useState(settings.aliyun_model);
  const [aliyunBaseUrl, setAliyunBaseUrl] = useState(settings.aliyun_base_url);
  const [showAliyunKey, setShowAliyunKey] = useState(false);
  const [asrRev, setAsrRev] = useState(0);
  const [savedMsg, setSavedMsg] = useState("");

  useEffect(() => {
    setSelectedProvider(settings.asr_provider);
    setDirDraft(settings.projects_dir);
    setVolcAppId(settings.volc_app_id);
    setVolcToken(settings.volc_access_token);
    setVolcTokenDirty(false);
    setShowVolcToken(false);
    setVolcResourceId(settings.volc_resource_id);
    setAliyunKey(settings.aliyun_api_key);
    setAliyunKeyDirty(false);
    setShowAliyunKey(false);
    setAliyunModel(settings.aliyun_model);
    setAliyunBaseUrl(settings.aliyun_base_url);
  }, [settings]);

  const commit = async (patch: Partial<AppSettings>, refreshAsr = false) => {
    if (!(await onSave(patch))) return;
    if (refreshAsr) setAsrRev((r) => r + 1);
    setSavedMsg(t(lang, "settingsSavedNote"));
    window.setTimeout(() => setSavedMsg(""), 1800);
  };

  const volcConfigured = Boolean(volcAppId.trim() && volcToken.trim());
  const aliyunConfigured = Boolean(aliyunKey.trim());
  const volcPersisted = Boolean(settings.volc_access_token.trim()) && !volcTokenDirty;
  const aliyunPersisted = Boolean(settings.aliyun_api_key.trim()) && !aliyunKeyDirty;

  const handleProviderChange = (next: AppSettings["asr_provider"]) => {
    setSelectedProvider(next);
    if (
      next === "local_whisper" ||
      (next === "volcengine" && Boolean(settings.volc_app_id.trim() && settings.volc_access_token.trim())) ||
      (next === "aliyun" && Boolean(settings.aliyun_api_key.trim()))
    ) {
      void commit({ asr_provider: next }, true);
    }
  };

  return (
    <div className="settings-shell">
      <header className="settings-header">
        <button type="button" onClick={onBack}>
          ← {t(lang, "settingsBackBtn")}
        </button>
        <h1>{t(lang, "settingsTitle")}</h1>
        {savedMsg && <span className="settings-saved">{savedMsg}</span>}
      </header>

      <div className="settings-body">
        <nav className="settings-nav" aria-label={t(lang, "settingsTitle")}>
          {(
            [
              ["general", t(lang, "settingsTabGeneral")],
              ["capture", t(lang, "settingsTabCapture")],
              ["asr", t(lang, "settingsTabAsr")],
              ["about", t(lang, "settingsTabAbout")],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              className={`settings-nav-item${tab === id ? " active" : ""}`}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </nav>

        <section className="settings-pane">
          {tab === "general" && (
            <div className="settings-group">
              <div className="settings-row">
                <label htmlFor="s-lang">{t(lang, "settingsLangLabel")}</label>
                <select
                  id="s-lang"
                  value={settings.language}
                  onChange={(e) =>
                    void commit({ language: e.target.value as AppSettings["language"] })
                  }
                >
                  <option value="auto">{t(lang, "settingsLangAuto")}</option>
                  <option value="zh-CN">简体中文</option>
                  <option value="en">English</option>
                </select>
              </div>

              <div className="settings-row">
                <label htmlFor="s-theme">{t(lang, "settingsThemeLabel")}</label>
                <select
                  id="s-theme"
                  value={settings.theme}
                  onChange={(e) => {
                    const next = e.target.value as ThemeMode;
                    onThemeChange(next);
                    void commit({ theme: next });
                  }}
                >
                  <option value="system">{t(lang, "themeSystem")}</option>
                  <option value="dark">{t(lang, "themeDark")}</option>
                  <option value="light">{t(lang, "themeLight")}</option>
                </select>
              </div>

              <div className="settings-field">
                <label htmlFor="s-dir">{t(lang, "settingsProjectsDirLabel")}</label>
                <div className="settings-dir-row">
                  <input
                    id="s-dir"
                    type="text"
                    className="mono"
                    value={dirDraft}
                    onChange={(e) => setDirDraft(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn-primary"
                    onClick={() => void commit({ projects_dir: dirDraft })}
                  >
                    {t(lang, "saveBtn")}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setDirDraft("");
                      void commit({ projects_dir: "" });
                    }}
                  >
                    {t(lang, "settingsResetDirBtn")}
                  </button>
                </div>
                <p className="settings-hint">{t(lang, "settingsProjectsDirHint")}</p>
              </div>
            </div>
          )}

          {tab === "capture" && (
            <div className="settings-group">
              <label className="settings-check">
                <input
                  type="checkbox"
                  checked={settings.default_mic}
                  onChange={(e) => void commit({ default_mic: e.target.checked })}
                />
                <span>{t(lang, "recordMicToggle")}</span>
              </label>

              <label className="settings-check">
                <input
                  type="checkbox"
                  checked={settings.default_system_audio}
                  onChange={(e) => void commit({ default_system_audio: e.target.checked })}
                />
                <span>{t(lang, "recordSystemToggle")}</span>
              </label>

              <label className="settings-check">
                <input
                  type="checkbox"
                  checked={settings.default_camera}
                  onChange={(e) => void commit({ default_camera: e.target.checked })}
                />
                <span>{t(lang, "recordCameraToggle")}</span>
              </label>

              <div className="settings-row">
                <label htmlFor="s-countdown">{t(lang, "settingsCountdownLabel")}</label>
                <select
                  id="s-countdown"
                  value={String(settings.countdown_secs)}
                  onChange={(e) => void commit({ countdown_secs: Number(e.target.value) })}
                >
                  <option value="0">{t(lang, "settingsCountdownOff")}</option>
                  <option value="3">3 {t(lang, "settingsCountdownSec")}</option>
                  <option value="5">5 {t(lang, "settingsCountdownSec")}</option>
                </select>
              </div>

              <label className="settings-check">
                <input
                  type="checkbox"
                  checked={settings.auto_show_teleprompter}
                  onChange={(e) => void commit({ auto_show_teleprompter: e.target.checked })}
                />
                <span>{t(lang, "settingsAutoTeleprompter")}</span>
              </label>
            </div>
          )}

          {tab === "asr" && (
            <div className="settings-group">
              <div className="settings-row">
                <label htmlFor="s-asr">{t(lang, "settingsAsrProviderLabel")}</label>
                <select
                  id="s-asr"
                  value={selectedProvider}
                  onChange={(e) =>
                    handleProviderChange(e.target.value as AppSettings["asr_provider"])
                  }
                >
                  <option value="local_whisper">{t(lang, "settingsAsrLocal")}</option>
                  <option value="volcengine">{t(lang, "settingsAsrVolc")}</option>
                  <option value="aliyun">{t(lang, "settingsAsrAliyun")}</option>
                </select>
              </div>

              {selectedProvider !== settings.asr_provider && (
                <div className="settings-hint">{t(lang, "asrSaveCredsFirst")}</div>
              )}

              {selectedProvider === "volcengine" && (
                <div className="settings-cloud-card">
                  <div className="settings-cloud-head">
                    <span>{t(lang, "settingsAsrVolc")}</span>
                    <span className={`settings-status-pill${volcConfigured ? " ok" : ""}`}>
                      {volcConfigured ? t(lang, "asrCloudReady") : t(lang, "asrCloudIncomplete")}
                    </span>
                  </div>
                  <div className="settings-cloud-grid">
                    <label htmlFor="s-volc-app">{t(lang, "asrVolcAppIdLabel")}</label>
                    <input
                      id="s-volc-app"
                      type="text"
                      className="mono"
                      autoComplete="off"
                      value={volcAppId}
                      placeholder={t(lang, "asrVolcAppIdPlaceholder")}
                      onChange={(e) => setVolcAppId(e.target.value)}
                    />
                    <label htmlFor="s-volc-tok">{t(lang, "asrVolcTokenLabel")}</label>
                    <div className="settings-secret-row">
                      <input
                        id="s-volc-tok"
                        type={showVolcToken && !volcPersisted ? "text" : "password"}
                        className="mono"
                        autoComplete="off"
                        value={volcToken}
                        placeholder={t(lang, "asrSecretPlaceholder")}
                        onChange={(e) => {
                          setVolcTokenDirty(true);
                          setVolcToken(e.target.value);
                        }}
                      />
                      <button
                        type="button"
                        disabled={volcPersisted}
                        onClick={() => setShowVolcToken((v) => !v)}
                      >
                        {showVolcToken && !volcPersisted ? t(lang, "asrHideSecret") : t(lang, "asrShowSecret")}
                      </button>
                    </div>
                    <label htmlFor="s-volc-res">{t(lang, "asrVolcResourceLabel")}</label>
                    <input
                      id="s-volc-res"
                      type="text"
                      className="mono"
                      value={volcResourceId}
                      onChange={(e) => setVolcResourceId(e.target.value)}
                    />
                  </div>
                  <div className="settings-cloud-foot">
                    <span className="settings-hint">{t(lang, "asrCloudPrivacyNote")}</span>
                    <button
                      type="button"
                      className="btn-primary"
                      onClick={() =>
                        void commit(
                          {
                            ...(volcConfigured ? { asr_provider: "volcengine" as const } : {}),
                            volc_app_id: volcAppId.trim(),
                            volc_access_token: volcToken.trim(),
                            volc_resource_id: volcResourceId.trim() || "volc.bigasr.auc_turbo",
                          },
                          true,
                        )
                      }
                    >
                      {t(lang, "saveBtn")}
                    </button>
                  </div>
                </div>
              )}

              {selectedProvider === "aliyun" && (
                <div className="settings-cloud-card">
                  <div className="settings-cloud-head">
                    <span>{t(lang, "settingsAsrAliyun")}</span>
                    <span className={`settings-status-pill${aliyunConfigured ? " ok" : ""}`}>
                      {aliyunConfigured ? t(lang, "asrCloudReady") : t(lang, "asrCloudIncomplete")}
                    </span>
                  </div>
                  <div className="settings-cloud-grid">
                    <label htmlFor="s-ali-key">{t(lang, "asrAliyunKeyLabel")}</label>
                    <div className="settings-secret-row">
                      <input
                        id="s-ali-key"
                        type={showAliyunKey && !aliyunPersisted ? "text" : "password"}
                        className="mono"
                        autoComplete="off"
                        value={aliyunKey}
                        placeholder="sk-..."
                        onChange={(e) => {
                          setAliyunKeyDirty(true);
                          setAliyunKey(e.target.value);
                        }}
                      />
                      <button
                        type="button"
                        disabled={aliyunPersisted}
                        onClick={() => setShowAliyunKey((v) => !v)}
                      >
                        {showAliyunKey && !aliyunPersisted ? t(lang, "asrHideSecret") : t(lang, "asrShowSecret")}
                      </button>
                    </div>
                    <label htmlFor="s-ali-model">{t(lang, "asrAliyunModelLabel")}</label>
                    <select
                      id="s-ali-model"
                      value={aliyunModel}
                      onChange={(e) => setAliyunModel(e.target.value)}
                    >
                      <option value="paraformer-v2">paraformer-v2</option>
                      <option value="paraformer-mtl-v1">paraformer-mtl-v1</option>
                      <option value="sensevoice-v1">sensevoice-v1</option>
                    </select>
                    <label htmlFor="s-ali-url">{t(lang, "asrAliyunEndpointLabel")}</label>
                    <select
                      id="s-ali-url"
                      value={aliyunBaseUrl}
                      onChange={(e) => setAliyunBaseUrl(e.target.value)}
                    >
                      <option value="https://dashscope.aliyuncs.com">
                        {t(lang, "asrAliyunRegionCn")}
                      </option>
                      <option value="https://dashscope-intl.aliyuncs.com">
                        {t(lang, "asrAliyunRegionIntl")}
                      </option>
                    </select>
                  </div>
                  <div className="settings-cloud-foot">
                    <span className="settings-hint">{t(lang, "asrCloudPrivacyNote")}</span>
                    <button
                      type="button"
                      className="btn-primary"
                      onClick={() =>
                        void commit(
                          {
                            ...(aliyunConfigured ? { asr_provider: "aliyun" as const } : {}),
                            aliyun_api_key: aliyunKey.trim(),
                            aliyun_model: aliyunModel,
                            aliyun_base_url: aliyunBaseUrl,
                          },
                          true,
                        )
                      }
                    >
                      {t(lang, "saveBtn")}
                    </button>
                  </div>
                </div>
              )}

              <AsrPanel
                lang={lang}
                providerOverride={settings.asr_provider}
                refreshKey={asrRev}
                onChanged={onAsrChanged}
              />
              <div className="settings-note">{t(lang, "asrNoLlmNote")}</div>
            </div>
          )}

          {tab === "about" && (
            <div className="settings-group">
              <div className="settings-about-brand">
                <svg className="lumen-mark-svg" width="32" height="32" viewBox="0 0 256 256" aria-hidden="true">
                  <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
                  <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
                </svg>
                <div>
                  <div className="settings-about-name">huanyu-lumen</div>
                  <div className="settings-hint">
                    {t(lang, "settingsVersionLabel")} 0.1.0 · {t(lang, "settingsLicenseLabel")}{" "}
                    AGPL-3.0-only
                  </div>
                </div>
              </div>

              <div className="settings-shortcuts">
                <div className="settings-shortcuts-title">{t(lang, "settingsShortcutsTitle")}</div>
                <div className="settings-shortcut-row">
                  <span>{t(lang, "shortcutPlayPause")}</span>
                  <kbd className="mono">Space</kbd>
                </div>
                <div className="settings-shortcut-row">
                  <span>{t(lang, "shortcutStepFrame")}</span>
                  <kbd className="mono">← / →</kbd>
                </div>
                <div className="settings-shortcut-row">
                  <span>{t(lang, "shortcutStepTenFrames")}</span>
                  <kbd className="mono">Shift + ← / →</kbd>
                </div>
                <div className="settings-shortcut-row">
                  <span>{t(lang, "shortcutClosePopover")}</span>
                  <kbd className="mono">Esc</kbd>
                </div>
              </div>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

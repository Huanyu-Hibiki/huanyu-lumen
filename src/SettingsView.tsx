import { useState } from "react";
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
}

type SettingsTab = "general" | "capture" | "asr" | "about";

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
  onSave: (next: AppSettings) => Promise<void>;
  onThemeChange: (next: ThemeMode) => void;
  onBack: () => void;
  onAsrChanged: () => void;
}) {
  const [tab, setTab] = useState<SettingsTab>("general");
  const [dirDraft, setDirDraft] = useState(settings.projects_dir);
  const [savedMsg, setSavedMsg] = useState("");

  const commit = async (patch: Partial<AppSettings>) => {
    const next: AppSettings = { ...settings, ...patch };
    await onSave(next);
    setSavedMsg(t(lang, "settingsSavedNote"));
    window.setTimeout(() => setSavedMsg(""), 1800);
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
                  value={settings.asr_provider}
                  onChange={(e) =>
                    void commit({
                      asr_provider: e.target.value as AppSettings["asr_provider"],
                    })
                  }
                >
                  <option value="local_whisper">{t(lang, "settingsAsrLocal")}</option>
                  <option value="volcengine">{t(lang, "settingsAsrVolc")}</option>
                  <option value="aliyun">{t(lang, "settingsAsrAliyun")}</option>
                </select>
              </div>

              {settings.asr_provider !== "local_whisper" && (
                <div className="settings-note">{t(lang, "settingsAsrCloudSoon")}</div>
              )}

              <AsrPanel lang={lang} onChanged={onAsrChanged} />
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

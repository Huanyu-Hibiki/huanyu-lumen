import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useState } from "react";
import { t, type Lang } from "./i18n";
import type { ThemeMode } from "./theme";

export interface ProjectCard {
  path: string;
  name: string;
  duration_us: number;
  modified_ms: number;
  zoom_count: number;
  step_count: number;
  subtitle_count: number;
  has_camera: boolean;
}

interface ProjectsOverview {
  projects: ProjectCard[];
  projects_dir: string;
  sample_available: boolean;
}

function fmtDuration(us: number): string {
  const secs = Math.max(0, Math.round(us / 1e6));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function fmtDate(ms: number, lang: Lang): string {
  if (!ms) return "—";
  try {
    return new Intl.DateTimeFormat(lang, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date(ms));
  } catch {
    return "—";
  }
}

const PREVIEW_CARDS: ProjectCard[] = [
  {
    path: "/Users/demo/Movies/huanyu-lumen/rec-1798083982",
    name: "rec-1798083982",
    duration_us: 142_000_000,
    modified_ms: Date.now() - 18 * 60 * 1000,
    zoom_count: 6,
    step_count: 4,
    subtitle_count: 28,
    has_camera: true,
  },
  {
    path: "/Users/demo/Movies/huanyu-lumen/product-walkthrough",
    name: "product-walkthrough",
    duration_us: 268_000_000,
    modified_ms: Date.now() - 26 * 3600 * 1000,
    zoom_count: 9,
    step_count: 7,
    subtitle_count: 54,
    has_camera: true,
  },
  {
    path: "/Users/demo/Movies/huanyu-lumen/cli-bugfix-demo",
    name: "cli-bugfix-demo",
    duration_us: 64_000_000,
    modified_ms: Date.now() - 3 * 24 * 3600 * 1000,
    zoom_count: 3,
    step_count: 2,
    subtitle_count: 14,
    has_camera: false,
  },
];

export function HomeView({
  lang,
  themeMode,
  onThemeChange,
  onOpenProject,
  onOpenSample,
  onNewRecording,
  onOpenSettings,
}: {
  lang: Lang;
  themeMode: ThemeMode;
  onThemeChange: (next: ThemeMode) => void;
  onOpenProject: (path: string) => Promise<void>;
  onOpenSample: () => Promise<void>;
  onNewRecording: () => void;
  onOpenSettings: () => void;
}) {
  const isPreviewCards =
    new URLSearchParams(window.location.search).get("preview") === "cards";
  const [overview, setOverview] = useState<ProjectsOverview | null>(
    isPreviewCards
      ? {
          projects: PREVIEW_CARDS,
          projects_dir: "~/Movies/huanyu-lumen",
          sample_available: true,
        }
      : null,
  );
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "week">("all");
  const [showImport, setShowImport] = useState(false);
  const [importPath, setImportPath] = useState("");
  const [renaming, setRenaming] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    try {
      const data = await invoke<ProjectsOverview>("projects_list");
      setOverview(data);
    } catch {
      setOverview(
        isPreviewCards
          ? {
              projects: PREVIEW_CARDS,
              projects_dir: "~/Movies/huanyu-lumen",
              sample_available: true,
            }
          : { projects: [], projects_dir: "", sample_available: false },
      );
    }
  }, [isPreviewCards]);

  useEffect(() => {
    void load();
  }, [load]);

  const filtered = useMemo(() => {
    const items = overview?.projects ?? [];
    const q = query.trim().toLowerCase();
    const weekAgo = Date.now() - 7 * 24 * 60 * 60 * 1000;
    return items.filter((item) => {
      if (filter === "week" && item.modified_ms < weekAgo) return false;
      if (q && !item.name.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [overview, query, filter]);

  const cycleTheme = () => {
    const order: ThemeMode[] = ["system", "dark", "light"];
    const idx = order.indexOf(themeMode);
    onThemeChange(order[(idx + 1) % order.length]);
  };

  const onSubmitRename = async (path: string) => {
    if (!renameDraft.trim()) {
      setRenaming(null);
      return;
    }
    try {
      await invoke("project_rename", { path, newName: renameDraft.trim() });
      setRenaming(null);
      setError("");
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  const onDelete = async (path: string) => {
    if (confirmDelete !== path) {
      setConfirmDelete(path);
      return;
    }
    try {
      await invoke("project_delete", { path });
      setConfirmDelete(null);
      setError("");
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  const onImportSubmit = async () => {
    const trimmed = importPath.trim();
    if (!trimmed) return;
    try {
      await onOpenProject(trimmed);
      setShowImport(false);
      setImportPath("");
      setError("");
    } catch (e) {
      setError(String(e));
    }
  };

  const themeLabel =
    themeMode === "system"
      ? t(lang, "themeSystem")
      : themeMode === "light"
        ? t(lang, "themeLight")
        : t(lang, "themeDark");

  return (
    <div className="home-shell">
      <aside className="home-sidebar">
        <div className="home-brand">
          <svg className="lumen-mark-svg" width="22" height="22" viewBox="0 0 256 256" aria-hidden="true">
            <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
            <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
          </svg>
          <span className="home-brand-name">Lumen</span>
        </div>

        <button type="button" className="home-cta btn-primary" onClick={onNewRecording}>
          <span className="home-cta-dot" aria-hidden="true" />
          {t(lang, "homeNewRecord")}
        </button>

        <nav className="home-nav" aria-label={t(lang, "homeNavAll")}>
          <button type="button" className="home-nav-item active">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9.5Z" />
            </svg>
            <span>{t(lang, "homeNavAll")}</span>
          </button>
          {overview?.sample_available && (
            <button type="button" className="home-nav-item" onClick={() => void onOpenSample()}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
                <rect x="3" y="5" width="18" height="14" rx="2" />
                <path d="M10 9.5l5 2.5-5 2.5v-5Z" />
              </svg>
              <span>{t(lang, "homeOpenSample")}</span>
            </button>
          )}
        </nav>

        <div className="home-sidebar-foot">
          <div className="home-storage-card">
            <div className="home-storage-title">{t(lang, "homeLocalBadge")}</div>
            <div className="home-storage-dir mono" title={overview?.projects_dir}>
              {overview?.projects_dir || "—"}
            </div>
          </div>
          <button type="button" className="home-nav-item" onClick={cycleTheme}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <circle cx="12" cy="12" r="4" />
              <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2" />
            </svg>
            <span>{themeLabel}</span>
          </button>
          <button type="button" className="home-nav-item" onClick={onOpenSettings}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
            </svg>
            <span>{t(lang, "homeSettings")}</span>
          </button>
        </div>
      </aside>

      <main className="home-main">
        <header className="home-header">
          <div className="home-heading">
            <h1>{t(lang, "homeTitle")}</h1>
            <span className="home-count mono">
              {filtered.length} {t(lang, "homeCountSuffix")}
            </span>
          </div>
          <div className="home-actions">
            <button type="button" onClick={() => setShowImport((v) => !v)}>
              {t(lang, "homeImportBtn")}
            </button>
          </div>
        </header>

        <div className="home-toolbar">
          <div className="home-search-wrap">
            <svg className="home-search-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
              <circle cx="11" cy="11" r="7" />
              <path d="M20 20l-3.5-3.5" />
            </svg>
            <input
              type="text"
              className="home-search"
              value={query}
              placeholder={t(lang, "homeSearchPlaceholder")}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <div className="home-filters">
            <button
              type="button"
              className={`home-filter-btn${filter === "all" ? " active" : ""}`}
              onClick={() => setFilter("all")}
            >
              {t(lang, "homeFilterAll")}
            </button>
            <button
              type="button"
              className={`home-filter-btn${filter === "week" ? " active" : ""}`}
              onClick={() => setFilter("week")}
            >
              {t(lang, "homeFilterWeek")}
            </button>
          </div>
        </div>

        {showImport && (
          <div className="home-import-bar">
            <span className="home-import-label">{t(lang, "homeImportTitle")}</span>
            <input
              type="text"
              value={importPath}
              placeholder={t(lang, "homeImportPlaceholder")}
              onChange={(e) => setImportPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void onImportSubmit();
              }}
            />
            <button type="button" className="btn-primary" onClick={() => void onImportSubmit()}>
              {t(lang, "homeImportOpen")}
            </button>
          </div>
        )}

        {error && <div className="home-error">{error}</div>}

        {filtered.length === 0 ? (
          <div className="home-empty">
            <div className="home-empty-title">{t(lang, "homeEmptyTitle")}</div>
            <p className="home-empty-desc">{t(lang, "homeEmptyDesc")}</p>
            <div className="home-empty-actions">
              <button type="button" className="btn-primary" onClick={onNewRecording}>
                {t(lang, "homeNewRecord")}
              </button>
              {overview?.sample_available && (
                <button type="button" onClick={() => void onOpenSample()}>
                  {t(lang, "homeOpenSample")}
                </button>
              )}
            </div>
          </div>
        ) : (
          <div className="home-grid">
            {filtered.map((card, idx) => (
              <article key={card.path} className="project-card">
                <button
                  type="button"
                  className="project-thumb"
                  data-preview-variant={isPreviewCards ? String(idx % 3) : undefined}
                  onClick={() => void onOpenProject(card.path)}
                >
                  <div className="project-thumb-reticle" aria-hidden="true">
                    <span className="slot-tick tl" />
                    <span className="slot-tick tr" />
                    <span className="slot-tick bl" />
                    <svg width="34" height="34" viewBox="0 0 256 256">
                      <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
                      <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
                    </svg>
                  </div>
                  <span className="project-dur mono">{fmtDuration(card.duration_us)}</span>
                </button>

                <div className="project-meta">
                  {renaming === card.path ? (
                    <div className="project-rename-row">
                      <input
                        type="text"
                        value={renameDraft}
                        autoFocus
                        onChange={(e) => setRenameDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") void onSubmitRename(card.path);
                          if (e.key === "Escape") setRenaming(null);
                        }}
                      />
                      <button type="button" onClick={() => void onSubmitRename(card.path)}>
                        {t(lang, "saveBtn")}
                      </button>
                    </div>
                  ) : (
                    <button
                      type="button"
                      className="project-title"
                      onClick={() => void onOpenProject(card.path)}
                    >
                      {card.name}
                    </button>
                  )}

                  <div className="project-sub">
                    <span>{fmtDate(card.modified_ms, lang)}</span>
                  </div>

                  <div className="project-chips mono">
                    <span>
                      {card.zoom_count} {t(lang, "homeMetaZoom")}
                    </span>
                    <span className="meta-dot" aria-hidden="true">·</span>
                    <span>
                      {card.step_count} {t(lang, "homeMetaStep")}
                    </span>
                    <span className="meta-dot" aria-hidden="true">·</span>
                    <span>
                      {card.subtitle_count} {t(lang, "homeMetaSub")}
                    </span>
                    {card.has_camera && (
                      <>
                        <span className="meta-dot" aria-hidden="true">·</span>
                        <span>{t(lang, "homeMetaCam")}</span>
                      </>
                    )}
                  </div>

                  <div className="project-actions">
                    <button
                      type="button"
                      onClick={() => void invoke("project_reveal", { path: card.path }).catch(() => {})}
                    >
                      {t(lang, "homeRevealBtn")}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setRenaming(card.path);
                        setRenameDraft(card.name);
                        setConfirmDelete(null);
                      }}
                    >
                      {t(lang, "homeRenameBtn")}
                    </button>
                    <button
                      type="button"
                      className={confirmDelete === card.path ? "project-del-confirm" : undefined}
                      onClick={() => void onDelete(card.path)}
                    >
                      {confirmDelete === card.path
                        ? t(lang, "homeConfirmDelete")
                        : t(lang, "homeDeleteBtn")}
                    </button>
                  </div>
                </div>
              </article>
            ))}
          </div>
        )}
      </main>
    </div>
  );
}

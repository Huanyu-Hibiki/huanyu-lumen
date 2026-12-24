import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";

export type ThemeMode = "system" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";

const STORAGE_KEY = "lumen.theme.mode";
const DARK_MQ = "(prefers-color-scheme: dark)";

function isThemeMode(v: unknown): v is ThemeMode {
  return v === "system" || v === "dark" || v === "light";
}

function readQueryOverride(): ResolvedTheme | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = new URLSearchParams(window.location.search).get("theme");
    if (raw === "dark" || raw === "light") return raw;
  } catch {
    // Ignore malformed query strings.
  }
  return null;
}

function readStoredMode(): ThemeMode {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (isThemeMode(raw)) return raw;
  } catch {
    // Restricted WebView profiles may disallow localStorage.
  }
  return "system";
}

function getSystemTheme(): ResolvedTheme {
  if (typeof window === "undefined" || !window.matchMedia) return "dark";
  return window.matchMedia(DARK_MQ).matches ? "dark" : "light";
}

export function resolveTheme(mode: ThemeMode, systemTheme: ResolvedTheme): ResolvedTheme {
  return mode === "system" ? systemTheme : mode;
}

function applyDocumentTheme(resolved: ResolvedTheme) {
  const root = document.documentElement;
  root.dataset.theme = resolved;
  root.style.colorScheme = resolved;
}

// Synchronously apply persisted/query/system theme on module load to avoid first-frame flash.
if (typeof document !== "undefined") {
  const initialOverride = readQueryOverride();
  applyDocumentTheme(initialOverride ?? resolveTheme(readStoredMode(), getSystemTheme()));
}

/**
 * Shared theme controller persisted in `localStorage` and synchronized across
 * the main editor window, the floating teleprompter window, and the native
 * OS window titlebar when running inside Tauri.
 */
export function useTheme() {
  const [mode, setModeState] = useState<ThemeMode>(readStoredMode);
  const [systemTheme, setSystemTheme] = useState<ResolvedTheme>(getSystemTheme);
  const [override] = useState<ResolvedTheme | null>(readQueryOverride);

  const resolved = override ?? resolveTheme(mode, systemTheme);

  useEffect(() => {
    applyDocumentTheme(resolved);
  }, [resolved]);

  useEffect(() => {
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      const tauriTheme = override ?? (mode === "system" ? null : mode);
      void getCurrentWindow().setTheme(tauriTheme).catch(() => {});
    }
  }, [mode, override]);

  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia(DARK_MQ);
    const onMedia = (e: MediaQueryListEvent) => {
      setSystemTheme(e.matches ? "dark" : "light");
    };
    mq.addEventListener("change", onMedia);
    return () => mq.removeEventListener("change", onMedia);
  }, []);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === STORAGE_KEY && isThemeMode(e.newValue)) {
        setModeState(e.newValue);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  const setMode = (next: ThemeMode) => {
    setModeState(next);
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage quota / privacy mode errors.
    }
  };

  return { mode, resolved, setMode };
}

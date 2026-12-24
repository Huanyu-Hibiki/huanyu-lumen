import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { AppSettings } from "./SettingsView";
import { detectLang, type Lang } from "./i18n";

/** Resolves the active UI language from persisted `settings_get`, falling back to OS locale. */
export function useAppLanguage(): Lang {
  const [lang, setLang] = useState<Lang>(detectLang);

  useEffect(() => {
    let active = true;
    invoke<AppSettings>("settings_get")
      .then((s) => {
        if (!active || !s) return;
        if (s.language === "zh-CN" || s.language === "en") {
          setLang(s.language);
        } else {
          setLang(detectLang());
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  return lang;
}

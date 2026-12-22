import { useState } from "react";
import { PreviewSlot } from "./PreviewSlot";
import { Timeline } from "./Timeline";
import { detectLang, t, type Lang } from "./i18n";

export function App() {
  const [lang] = useState<Lang>(detectLang());
  return (
    <div className="shell">
      <header className="topbar">
        <span className="title">{t(lang, "appTitle")}</span>
        <span className="status">{t(lang, "channelStatus")}</span>
      </header>
      <PreviewSlot />
      <Timeline lang={lang} />
      <footer className="hintbar">
        <span className="hint">{t(lang, "awaitingDecoder")}</span>
      </footer>
    </div>
  );
}

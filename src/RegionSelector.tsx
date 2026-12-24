import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import type { CaptureSourceCatalog, CaptureWindowInfo } from "./RecordingHud";
import { detectLang, t, type Lang } from "./i18n";
import { useTheme } from "./theme";

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const PREVIEW_WIN: CaptureWindowInfo = {
  window_id: 101,
  pid: 200,
  app_name: "Orca",
  title: "huanyu-lumen · main",
  x: 180,
  y: 120,
  width: 920,
  height: 560,
};

export function RegionSelector() {
  useTheme();
  const [lang] = useState<Lang>(detectLang());
  const isPreview = new URLSearchParams(window.location.search).get("preview") === "1";
  const [catalog, setCatalog] = useState<CaptureSourceCatalog>({
    displays: [],
    windows: isPreview ? [PREVIEW_WIN] : [],
  });
  const [origin, setOrigin] = useState({ x: 0, y: 0 });
  const [hovered, setHovered] = useState<CaptureWindowInfo | null>(isPreview ? PREVIEW_WIN : null);
  const [dragRect, setDragRect] = useState<Rect | null>(null);
  const startRef = useRef<{ x: number; y: number } | null>(null);

  useEffect(() => {
    invoke<CaptureSourceCatalog>("capture_list_sources")
      .then((cat) => {
        if (cat) setCatalog(cat);
      })
      .catch(() => {});

    try {
      const win = getCurrentWindow();
      void win
        .outerPosition()
        .then((pos) => {
          const dpr = window.devicePixelRatio || 1;
          setOrigin({ x: pos.x / dpr, y: pos.y / dpr });
        })
        .catch(() => {});
    } catch {
      // Browser preview fallback.
    }
  }, []);

  const cancel = useCallback(() => {
    void invoke("region_selector_cancel").catch(() => {});
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        cancel();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [cancel]);

  const hitWindow = (lx: number, ly: number): CaptureWindowInfo | null => {
    const gx = lx + origin.x;
    const gy = ly + origin.y;
    for (const w of catalog.windows) {
      if (gx >= w.x && gx <= w.x + w.width && gy >= w.y && gy <= w.y + w.height) {
        return w;
      }
    }
    return null;
  };

  const onMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button === 2) {
      cancel();
      return;
    }
    if ((e.target as HTMLElement).closest(".rs-bar")) return;
    startRef.current = { x: e.clientX, y: e.clientY };
    setDragRect(null);
  };

  const onMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    const st = startRef.current;
    if (st) {
      const dx = e.clientX - st.x;
      const dy = e.clientY - st.y;
      if (Math.hypot(dx, dy) >= 8) {
        setDragRect({
          x: Math.min(st.x, e.clientX),
          y: Math.min(st.y, e.clientY),
          w: Math.abs(dx),
          h: Math.abs(dy),
        });
      }
      return;
    }
    setHovered(hitWindow(e.clientX, e.clientY));
  };

  const onMouseUp = (e: React.MouseEvent<HTMLDivElement>) => {
    const st = startRef.current;
    startRef.current = null;
    if (!st) return;

    const dx = e.clientX - st.x;
    const dy = e.clientY - st.y;
    const primary = catalog.displays.find((d) => d.is_primary) ?? catalog.displays[0];
    const displayId = primary?.display_id ?? 1;

    if (Math.hypot(dx, dy) >= 8) {
      const w = Math.round(Math.abs(dx));
      const h = Math.round(Math.abs(dy));
      if (w >= 64 && h >= 64) {
        const x = Math.round(Math.min(st.x, e.clientX));
        const y = Math.round(Math.min(st.y, e.clientY));
        void invoke("region_selector_confirm", {
          payload: {
            target: { kind: "region", display_id: displayId, x, y, width: w, height: h },
            label: t(lang, "hudTargetRegion"),
            dims: `${w}×${h}`,
          },
        }).catch(() => {});
      }
      setDragRect(null);
      return;
    }

    const win = hitWindow(e.clientX, e.clientY);
    if (win) {
      void invoke("region_selector_confirm", {
        payload: {
          target: {
            kind: "window",
            window_id: win.window_id,
            bounds_logical: [win.x, win.y, win.width, win.height],
          },
          label: win.app_name || win.title,
          dims: `${win.width}×${win.height}`,
        },
      }).catch(() => {});
    }
  };

  const box: Rect | null = dragRect
    ? dragRect
    : hovered
      ? {
          x: hovered.x - origin.x,
          y: hovered.y - origin.y,
          w: hovered.width,
          h: hovered.height,
        }
      : null;

  const badgeText = dragRect
    ? `${t(lang, "hudTargetRegion")} · ${Math.round(dragRect.w)}×${Math.round(dragRect.h)}`
    : hovered
      ? `${hovered.app_name}${hovered.title && hovered.title !== hovered.app_name ? ` · ${hovered.title}` : ""} · ${hovered.width}×${hovered.height}`
      : "";

  return (
    <div
      className={`rs-root${isPreview ? " preview" : ""}`}
      onMouseDown={onMouseDown}
      onMouseMove={onMouseMove}
      onMouseUp={onMouseUp}
      onContextMenu={(e) => {
        e.preventDefault();
        cancel();
      }}
    >
      {!box && <div className="rs-dim-all" aria-hidden="true" />}

      {box && (
        <div
          className={`rs-frame${dragRect ? " dragging" : ""}`}
          style={{
            left: `${box.x}px`,
            top: `${box.y}px`,
            width: `${box.w}px`,
            height: `${box.h}px`,
          }}
        >
          <span className="rs-corner tl" aria-hidden="true" />
          <span className="rs-corner tr" aria-hidden="true" />
          <span className="rs-corner bl" aria-hidden="true" />
          <span className="rs-corner br" aria-hidden="true" />
          {dragRect && (
            <>
              <span className="rs-grid-h" style={{ top: "33.33%" }} aria-hidden="true" />
              <span className="rs-grid-h" style={{ top: "66.66%" }} aria-hidden="true" />
              <span className="rs-grid-v" style={{ left: "33.33%" }} aria-hidden="true" />
              <span className="rs-grid-v" style={{ left: "66.66%" }} aria-hidden="true" />
            </>
          )}
          <div className={`rs-spec mono${box.y < 36 ? " inside" : ""}`}>{badgeText}</div>
        </div>
      )}

      <div className="rs-bar">
        <svg className="lumen-mark-svg" width="15" height="15" viewBox="0 0 256 256" aria-hidden="true">
          <path className="lumen-mark-primary" d="M32 114 L112 34 V92 L32 172 Z M62 172 L112 122 V172 L62 222 Z" />
          <path className="lumen-mark-accent" d="M224 114 L144 34 V92 L224 172 Z M194 172 L144 122 V172 L194 222 Z" />
        </svg>
        <span className="rs-bar-text">{t(lang, "rsOverlayHint")}</span>
        <button type="button" className="rs-bar-cancel" onClick={cancel}>
          <kbd className="mono">Esc</kbd>
          <span>{t(lang, "cancelBtn")}</span>
        </button>
      </div>
    </div>
  );
}

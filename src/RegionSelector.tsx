import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import type { CaptureSourceCatalog, CaptureWindowInfo } from "./RecordingHud";
import {
  buildRegionPayload,
  hitWindowInGlobalSpace,
  parseRegionQuery,
  type RegionRect,
} from "./regionLogic";
import { t } from "./i18n";
import { useTheme } from "./theme";
import { useAppLanguage } from "./useAppLanguage";

export function RegionSelector() {
  useTheme();
  const lang = useAppLanguage();
  const queryOrigin = useRef(parseRegionQuery(window.location.search)).current;
  const [catalog, setCatalog] = useState<CaptureSourceCatalog>({
    displays: [],
    windows: [],
  });
  const [origin, setOrigin] = useState({
    x: queryOrigin?.ox ?? 0,
    y: queryOrigin?.oy ?? 0,
  });
  const [hovered, setHovered] = useState<CaptureWindowInfo | null>(null);
  const [dragRect, setDragRect] = useState<RegionRect | null>(null);
  const startRef = useRef<{ x: number; y: number } | null>(null);
  const catalogRef = useRef(catalog);
  const originRef = useRef(origin);
  catalogRef.current = catalog;
  originRef.current = origin;

  useEffect(() => {
    invoke<CaptureSourceCatalog>("capture_list_sources")
      .then((cat) => {
        if (cat) setCatalog(cat);
      })
      .catch(() => {});

    if (queryOrigin) return;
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
  }, [queryOrigin]);

  const cancel = useCallback(() => {
    void invoke("region_selector_cancel").catch(() => {});
  }, []);

  const resolveDisplayId = useCallback((): number => {
    if (queryOrigin) return queryOrigin.displayId;
    const cat = catalogRef.current;
    const orig = originRef.current;
    const hit = cat.displays.find(
      (d) => orig.x >= d.x && orig.x < d.x + d.width && orig.y >= d.y && orig.y < d.y + d.height,
    );
    const primary = cat.displays.find((d) => d.is_primary) ?? cat.displays[0];
    return hit?.display_id ?? primary?.display_id ?? 1;
  }, [queryOrigin]);

  const finalizeSelection = useCallback(
    (clientX: number, clientY: number) => {
      const st = startRef.current;
      startRef.current = null;
      if (!st) return;

      const displayId = resolveDisplayId();
      const regionPayload = buildRegionPayload(
        displayId,
        st.x,
        st.y,
        clientX,
        clientY,
        t(lang, "hudTargetRegion"),
      );
      if (regionPayload) {
        void invoke("region_selector_confirm", { payload: regionPayload }).catch(() => {});
        setDragRect(null);
        return;
      }
      if (Math.hypot(clientX - st.x, clientY - st.y) >= 8) {
        setDragRect(null);
        return;
      }

      const win = hitWindowInGlobalSpace(
        clientX,
        clientY,
        originRef.current,
        catalogRef.current.windows,
        displayId,
      );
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
    },
    [lang, resolveDisplayId],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        cancel();
      }
    };
    // Listen on window so releasing the pointer over a menu bar or another
    // monitor never leaves the selector stuck in dragging state.
    const onWindowMouseUp = (e: MouseEvent) => {
      if (startRef.current) {
        finalizeSelection(e.clientX, e.clientY);
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onWindowMouseUp);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onWindowMouseUp);
    };
  }, [cancel, finalizeSelection]);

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
    setHovered(
      hitWindowInGlobalSpace(e.clientX, e.clientY, origin, catalog.windows, resolveDisplayId()),
    );
  };

  const box: RegionRect | null = dragRect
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
      className="rs-root"
      onMouseDown={onMouseDown}
      onMouseMove={onMouseMove}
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

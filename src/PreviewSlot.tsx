import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { t, type Lang } from "./i18n";

export type CanvasTool = "zoom" | "mosaic" | "blur" | "highlight" | "arrow";

interface Marquee {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/**
 * The transparent 16:9 hole whose rect is mirrored by the native child HWND
 * beneath the WebView2 (E5' channel (a1)). Pointer drag >= 12 px on the slot
 * creates a `user_manual` zoom cue or a Tier 2 annotation anchored in Source Time.
 */
export function PreviewSlot({
  lang,
  tool = "zoom",
  toolLabel,
  onZoomAdded,
}: {
  lang: Lang;
  tool?: CanvasTool;
  toolLabel: string;
  onZoomAdded?: () => void;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const slotRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<Marquee | null>(null);
  const [marquee, setMarquee] = useState<Marquee | null>(null);

  useEffect(() => {
    const stage = stageRef.current;
    const slot = slotRef.current;
    if (!stage || !slot) return;

    const sync = () => {
      const r = slot.getBoundingClientRect();
      invoke("sync_preview_slot", {
        slot: {
          x: r.left,
          y: r.top,
          width: r.width,
          height: r.height,
          dpr: window.devicePixelRatio,
        },
      }).catch(() => {});
    };

    const fit = async () => {
      try {
        const [w, h] = await invoke<[number, number]>("preview_slot_size", {
          stageWidth: stage.clientWidth,
          stageHeight: stage.clientHeight,
        });
        const nextW = `${Math.max(1, Math.floor(w))}px`;
        const nextH = `${Math.max(1, Math.floor(h))}px`;
        if (slot.style.width !== nextW) slot.style.width = nextW;
        if (slot.style.height !== nextH) slot.style.height = nextH;
      } catch {
        // Mirror backend 16:9 stage fit when running outside the Tauri shell.
        const availW = Math.max(160, stage.clientWidth - 48);
        const availH = Math.max(90, stage.clientHeight - 40);
        const aspect = 16 / 9;
        let fitW = availW;
        let fitH = fitW / aspect;
        if (fitH > availH) {
          fitH = availH;
          fitW = fitH * aspect;
        }
        slot.style.width = `${Math.max(1, Math.floor(fitW))}px`;
        slot.style.height = `${Math.max(1, Math.floor(fitH))}px`;
      }
      sync();
    };

    const ro = new ResizeObserver(() => {
      void fit();
    });
    ro.observe(stage);
    window.addEventListener("resize", sync);
    void fit();
    return () => {
      ro.disconnect();
      window.removeEventListener("resize", sync);
    };
  }, []);

  const localPos = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(r.width, e.clientX - r.left)),
      y: Math.max(0, Math.min(r.height, e.clientY - r.top)),
      w: r.width,
      h: r.height,
    };
  };

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const p = localPos(e);
    const m: Marquee = { x0: p.x, y0: p.y, x1: p.x, y1: p.y };
    dragRef.current = m;
    setMarquee(m);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragRef.current) return;
    const p = localPos(e);
    const next: Marquee = { ...dragRef.current, x1: p.x, y1: p.y };
    dragRef.current = next;
    setMarquee(next);
  };

  const finishDrag = async (e: React.PointerEvent<HTMLDivElement>) => {
    const m = dragRef.current;
    dragRef.current = null;
    setMarquee(null);
    if (!m) return;
    const r = e.currentTarget.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return;
    if (tool === "arrow") {
      if (Math.hypot(m.x1 - m.x0, m.y1 - m.y0) < 12) return;
      const rect: [number, number, number, number] = [
        m.x0 / r.width,
        m.y0 / r.height,
        m.x1 / r.width,
        m.y1 / r.height,
      ];
      await invoke("timeline_add_annotation", {
        kind: "arrow",
        rect,
        color: "#ef4444",
        strength: 0.7,
      }).catch(() => {});
      onZoomAdded?.();
      return;
    }
    const left = Math.min(m.x0, m.x1);
    const top = Math.min(m.y0, m.y1);
    const width = Math.abs(m.x1 - m.x0);
    const height = Math.abs(m.y1 - m.y0);
    if (width < 12 || height < 12) return;
    const rect: [number, number, number, number] = [
      left / r.width,
      top / r.height,
      width / r.width,
      height / r.height,
    ];
    if (tool === "zoom") {
      await invoke("timeline_add_manual_zoom", { rect }).catch(() => {});
    } else {
      const color = tool === "highlight" ? "#22c55e" : "#f59e0b";
      await invoke("timeline_add_annotation", {
        kind: tool,
        rect,
        color,
        strength: tool === "mosaic" || tool === "blur" ? 0.75 : 0.7,
      }).catch(() => {});
    }
    onZoomAdded?.();
  };

  const boxStyle = marquee
    ? {
        left: `${Math.min(marquee.x0, marquee.x1)}px`,
        top: `${Math.min(marquee.y0, marquee.y1)}px`,
        width: `${Math.abs(marquee.x1 - marquee.x0)}px`,
        height: `${Math.abs(marquee.y1 - marquee.y0)}px`,
      }
    : undefined;

  return (
    <div className="stage" ref={stageRef}>
      <div className="stage-tool-pill" aria-live="polite">
        <span className="stage-tool-dot" aria-hidden="true" />
        <span>
          {t(lang, "canvasActiveToolPrefix")}：{toolLabel}
        </span>
        <span className="stage-tool-sep" aria-hidden="true">
          ·
        </span>
        <span className="stage-tool-gesture">
          {t(lang, tool === "zoom" ? "canvasActiveGestureZoom" : "canvasActiveGestureAnnotate")}
        </span>
      </div>
      <div
        className="slot"
        ref={slotRef}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={finishDrag}
        onPointerCancel={() => {
          dragRef.current = null;
          setMarquee(null);
        }}
      >
        <span className="slot-tick tl" aria-hidden="true" />
        <span className="slot-tick tr" aria-hidden="true" />
        <span className="slot-tick bl" aria-hidden="true" />
        <span className="slot-tick br" aria-hidden="true" />
        {marquee &&
          (tool === "arrow" ? (
            <svg
              style={{
                position: "absolute",
                inset: 0,
                width: "100%",
                height: "100%",
                pointerEvents: "none",
              }}
            >
              <line
                x1={marquee.x0}
                y1={marquee.y0}
                x2={marquee.x1}
                y2={marquee.y1}
                stroke="#f59e0b"
                strokeWidth={2.5}
              />
              <circle cx={marquee.x1} cy={marquee.y1} r={4} fill="#f59e0b" />
            </svg>
          ) : (
            <div className="marquee-box" style={boxStyle} />
          ))}
      </div>
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  AnnotationOverlay,
  AnnotationStyleBar,
  type ActiveAnnotation,
} from "./AnnotationOverlay";
import { t, type Lang } from "./i18n";

export type CanvasTool = "zoom" | "mosaic" | "blur" | "highlight" | "arrow";

interface Marquee {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/**
 * The transparent 16:9 hole whose rect is mirrored by the native surface
 * beneath the WebView. Pointer drag >= 12 px on empty space creates a locked
 * manual zoom cue or Tier 2 annotation anchored in Source Time; existing
 * annotations can be selected, moved, resized, restyled, and deleted in place.
 */
export function PreviewSlot({
  lang,
  tool = "zoom",
  refreshKey = 0,
  aspectKey = "16:9",
  canvasAspect = 16 / 9,
  onZoomAdded,
  onSelectionChange,
}: {
  lang: Lang;
  tool?: CanvasTool;
  refreshKey?: number;
  aspectKey?: string;
  canvasAspect?: number;
  onZoomAdded?: () => void;
  onSelectionChange?: (hasSelection: boolean) => void;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const slotRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<Marquee | null>(null);
  const lastFetchRef = useRef(0);
  const fetchGenRef = useRef(0);
  const [marquee, setMarquee] = useState<Marquee | null>(null);
  const [annotations, setAnnotations] = useState<ActiveAnnotation[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [annError, setAnnError] = useState("");

  const fetchAnnotations = useCallback(async () => {
    const gen = ++fetchGenRef.current;
    try {
      const list = await invoke<ActiveAnnotation[]>("timeline_active_annotations");
      if (gen !== fetchGenRef.current) return;
      if (Array.isArray(list)) {
        setAnnotations(list);
        setSelectedId((prev) => (prev && list.some((a) => a.id === prev) ? prev : null));
      }
    } catch {
      // Backend may be absent in standalone browser mode.
    }
  }, []);

  useEffect(() => {
    void fetchAnnotations();
  }, [fetchAnnotations, refreshKey, aspectKey]);

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    const throttledFetch = () => {
      const now = Date.now();
      if (now - lastFetchRef.current < 125) return;
      lastFetchRef.current = now;
      void fetchAnnotations();
    };
    const sub = (p: Promise<() => void>) => {
      void p
        .then((fn) => {
          if (disposed) fn();
          else unsubs.push(fn);
        })
        .catch(() => {});
    };
    sub(listen("playhead", throttledFetch));
    sub(
      listen("playback_state", () => {
        void fetchAnnotations();
      }),
    );
    return () => {
      disposed = true;
      for (const fn of unsubs) fn();
    };
  }, [fetchAnnotations]);

  useEffect(() => {
    const stage = stageRef.current;
    const slot = slotRef.current;
    if (!stage || !slot) return;
    let cancelled = false;

    const sync = () => {
      if (cancelled) return;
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
        if (cancelled) return;
        const nextW = `${Math.max(1, Math.floor(w))}px`;
        const nextH = `${Math.max(1, Math.floor(h))}px`;
        if (slot.style.width !== nextW) slot.style.width = nextW;
        if (slot.style.height !== nextH) slot.style.height = nextH;
      } catch {
        if (cancelled) return;
        const availW = Math.max(160, stage.clientWidth - 48);
        const availH = Math.max(90, stage.clientHeight - 40);
        const aspect = Number.isFinite(canvasAspect) && canvasAspect > 0 ? canvasAspect : 16 / 9;
        let fitW = availW;
        let fitH = fitW / aspect;
        if (fitH > availH) {
          fitH = availH;
          fitW = fitH * aspect;
        }
        slot.style.width = `${Math.max(1, Math.floor(fitW))}px`;
        slot.style.height = `${Math.max(1, Math.floor(fitH))}px`;
      }
      if (cancelled) return;
      sync();
    };

    const ro = new ResizeObserver(() => {
      if (!cancelled) void fit();
    });
    ro.observe(stage);
    window.addEventListener("resize", sync);

    // Re-sync native drawable scale when dragged across Retina 2× <-> 1× displays.
    let dprCleanup: (() => void) | null = null;
    const watchDpr = () => {
      if (cancelled) return;
      dprCleanup?.();
      if (typeof window.matchMedia !== "function") return;
      const mq = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      const onChange = () => {
        if (cancelled) return;
        sync();
        watchDpr();
      };
      mq.addEventListener("change", onChange, { once: true });
      dprCleanup = () => mq.removeEventListener("change", onChange);
    };
    watchDpr();
    void fit();
    return () => {
      cancelled = true;
      ro.disconnect();
      window.removeEventListener("resize", sync);
      dprCleanup?.();
    };
  }, [aspectKey, canvasAspect]);

  const handleDeleteSelected = useCallback(async () => {
    if (!selectedId) return;
    const id = selectedId;
    const snapshot = annotations;
    setSelectedId(null);
    setAnnotations((prev) => prev.filter((a) => a.id !== id));
    setAnnError("");
    try {
      await invoke("timeline_delete", { segmentId: id });
      await fetchAnnotations();
      onZoomAdded?.();
    } catch (e) {
      setAnnotations(snapshot);
      setSelectedId(id);
      setAnnError(`${t(lang, "annOpFailed")}: ${String(e)}`);
    }
  }, [selectedId, annotations, fetchAnnotations, onZoomAdded, lang]);

  useEffect(() => {
    if (!selectedId) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable ||
          target.closest(".timeline"))
      ) {
        return;
      }
      if (e.key === "Escape") {
        setSelectedId(null);
      } else if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        void handleDeleteSelected();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedId, handleDeleteSelected]);

  const handleCommitRect = useCallback(
    (id: string, rect: [number, number, number, number]) => {
      const snapshot = annotations;
      setAnnotations((prev) => prev.map((a) => (a.id === id ? { ...a, slot_rect: rect } : a)));
      setAnnError("");
      void invoke("timeline_update_annotation", {
        segmentId: id,
        rect,
        color: null,
        strength: null,
      })
        .then(async () => {
          await fetchAnnotations();
          onZoomAdded?.();
        })
        .catch((e) => {
          setAnnotations(snapshot);
          setAnnError(`${t(lang, "annOpFailed")}: ${String(e)}`);
        });
    },
    [annotations, fetchAnnotations, onZoomAdded, lang],
  );

  const handleUpdateStyle = useCallback(
    (patch: { color?: string; strength?: number }) => {
      if (!selectedId) return;
      const snapshot = annotations;
      setAnnotations((prev) => prev.map((a) => (a.id === selectedId ? { ...a, ...patch } : a)));
      setAnnError("");
      void invoke("timeline_update_annotation", {
        segmentId: selectedId,
        rect: null,
        color: patch.color ?? null,
        strength: patch.strength ?? null,
      })
        .then(async () => {
          await fetchAnnotations();
          onZoomAdded?.();
        })
        .catch((e) => {
          setAnnotations(snapshot);
          setAnnError(`${t(lang, "annOpFailed")}: ${String(e)}`);
        });
    },
    [selectedId, annotations, fetchAnnotations, onZoomAdded, lang],
  );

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
      if (Math.hypot(m.x1 - m.x0, m.y1 - m.y0) < 12) {
        setSelectedId(null);
        return;
      }
      const rect: [number, number, number, number] = [
        m.x0 / r.width,
        m.y0 / r.height,
        m.x1 / r.width,
        m.y1 / r.height,
      ];
      try {
        const res = await invoke<{ segment_id?: string }>("timeline_add_annotation", {
          kind: "arrow",
          rect,
          color: "#ef4444",
          strength: 0.45,
        });
        await fetchAnnotations();
        if (res?.segment_id) setSelectedId(res.segment_id);
        setAnnError("");
      } catch (err) {
        setAnnError(`${t(lang, "annOpFailed")}: ${String(err)}`);
      }
      onZoomAdded?.();
      return;
    }
    const left = Math.min(m.x0, m.x1);
    const top = Math.min(m.y0, m.y1);
    const width = Math.abs(m.x1 - m.x0);
    const height = Math.abs(m.y1 - m.y0);
    if (width < 12 || height < 12) {
      setSelectedId(null);
      return;
    }
    const rect: [number, number, number, number] = [
      left / r.width,
      top / r.height,
      width / r.width,
      height / r.height,
    ];
    if (tool === "zoom") {
      setSelectedId(null);
      await invoke("timeline_add_manual_zoom", { rect }).catch(() => {});
    } else {
      const color = tool === "highlight" ? "#22c55e" : "#f59e0b";
      const strength = tool === "mosaic" || tool === "blur" ? 0.75 : 0.45;
      try {
        const res = await invoke<{ segment_id?: string }>("timeline_add_annotation", {
          kind: tool,
          rect,
          color,
          strength,
        });
        await fetchAnnotations();
        if (res?.segment_id) setSelectedId(res.segment_id);
        setAnnError("");
      } catch (err) {
        setAnnError(`${t(lang, "annOpFailed")}: ${String(err)}`);
      }
    }
    onZoomAdded?.();
  };

  const selectedAnnotation = annotations.find((a) => a.id === selectedId) ?? null;

  useEffect(() => {
    onSelectionChange?.(Boolean(selectedAnnotation));
  }, [selectedAnnotation, onSelectionChange]);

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
      {annError && (
        <div className="vf-error" role="alert">
          {annError}
        </div>
      )}
      {selectedAnnotation && (
        <AnnotationStyleBar
          lang={lang}
          annotation={selectedAnnotation}
          onUpdateStyle={handleUpdateStyle}
          onDelete={() => void handleDeleteSelected()}
        />
      )}
      <div
        className="slot"
        ref={slotRef}
        tabIndex={-1}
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
        <AnnotationOverlay
          annotations={annotations}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onCommitRect={handleCommitRect}
        />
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

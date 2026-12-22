import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";

/**
 * The transparent 16:9 hole whose rect is mirrored by the native child HWND
 * beneath the WebView2 (E5' channel (a1)). The frontend only measures and
 * reports; every sizing decision comes from the Rust `preview_slot_size`
 * command (golden-tested `fit_stage`), and every placement from
 * `sync_preview_slot` → `place_child_slot`.
 */
export function PreviewSlot() {
  const stageRef = useRef<HTMLDivElement>(null);
  const slotRef = useRef<HTMLDivElement>(null);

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
        slot.style.width = `${Math.max(1, Math.floor(w))}px`;
        slot.style.height = `${Math.max(1, Math.floor(h))}px`;
      } catch {
        // The page may boot before the command bridge is up; retry on the
        // next observer tick with a provisional size.
        slot.style.width = "640px";
        slot.style.height = "360px";
      }
      sync();
    };

    const ro = new ResizeObserver(() => {
      void fit();
    });
    ro.observe(stage);
    ro.observe(slot);
    window.addEventListener("resize", sync);
    void fit();
    return () => {
      ro.disconnect();
      window.removeEventListener("resize", sync);
    };
  }, []);

  return (
    <div className="stage" ref={stageRef}>
      <div className="slot" ref={slotRef} />
    </div>
  );
}

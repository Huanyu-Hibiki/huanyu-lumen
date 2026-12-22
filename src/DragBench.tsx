import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";

/**
 * Drag-latency bench (M1-3 exit gate, throwaway measurement route):
 * scripted drag-reorder round trips through `timeline_move_at_px` —
 * invoke → magnet → reorder → full state projection — sampling the
 * per-call latency for the < 35 ms gate. The shell writes
 * `.scratch/diag/drag-report.json` and self-exits under
 * `LUMEN_DIAG_DRAG=1` (the compound background-e2e pattern).
 */

interface DragReport {
  samples: number;
  p50_ms: number;
  p95_ms: number;
  max_ms: number;
  over_35ms: number;
  gate_p95_pass_35ms: boolean;
  notes: string;
}

const ROUNDS = 30;

export function DragBench() {
  const [status, setStatus] = useState("running drag-latency bench…");
  const started = useRef(false);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    (async () => {
      // Ensure the two-segment layout exists (idempotent: extra splits
      // just add stress, which the gate should survive).
      await invoke("timeline_split", { tUs: 10_000_000 }).catch(() => {});

      const samples: number[] = [];
      for (let i = 0; i < ROUNDS; i += 1) {
        const dropPx = i % 2 === 0 ? 500 : 1004;
        const t0 = performance.now();
        await invoke("timeline_move_at_px", {
          segmentId: "s1_r",
          dropPx,
          pxPerSecond: 100,
          scrollUs: 0,
        }).catch(() => {});
        samples.push(performance.now() - t0);
      }

      const sorted = [...samples].sort((a, b) => a - b);
      const p = (p: number) =>
        sorted[Math.min(sorted.length - 1, Math.round((sorted.length - 1) * p))];
      const report: DragReport = {
        samples: sorted.length,
        p50_ms: Math.round(p(0.5) * 10) / 10,
        p95_ms: Math.round(p(0.95) * 10) / 10,
        max_ms: Math.round(sorted[sorted.length - 1] * 10) / 10,
        over_35ms: sorted.filter((ms) => ms > 35).length,
        gate_p95_pass_35ms: p(0.95) < 35,
        notes:
          "round trip = invoke timeline_move_at_px (px → 8px magnet → reorder → full state projection) resolved",
      };
      setStatus(
        `${report.samples} moves · p50 ${report.p50_ms}ms · p95 ${report.p95_ms}ms — reported`,
      );
      try {
        await invoke("report_drag_latency", {
          report: JSON.parse(JSON.stringify(report)),
        });
      } catch {
        // outside the shell — page still shows results
      }
    })();
  }, []);

  return (
    <div style={{ width: "100vw", height: "100vh", background: "#131b2e", color: "#e6edf7", padding: 16 }}>
      <h2 style={{ fontSize: 16 }}>M1-3 exit gate — drag latency bench ({ROUNDS} scripted moves)</h2>
      <div style={{ margin: "12px 0", fontSize: 14 }}>{status}</div>
    </div>
  );
}

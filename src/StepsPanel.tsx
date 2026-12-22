import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { t, type Lang } from "./i18n";

interface StepItem {
  id: string;
  title: string;
  timelineXUs: number;
}

interface StateResp {
  tracks?: {
    kind: string;
    segments: { id: string; timeline_x_us: number; label?: string }[];
  }[];
  ir?: {
    tracks?: {
      kind: string;
      segments: { id: string; payload?: { title?: string } }[];
    }[];
  };
}

function fmtTime(us: number): string {
  const sec = Math.max(0, us) / 1e6;
  const m = Math.floor(sec / 60);
  const s = (sec % 60).toFixed(1).padStart(4, "0");
  return `${String(m).padStart(2, "0")}:${s}`;
}

export function StepsPanel({
  lang,
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  refreshKey?: number;
  onChanged: () => void;
}) {
  const [steps, setSteps] = useState<StepItem[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    const s = await invoke<StateResp>("timeline_state").catch(() => null);
    if (!s) return;
    const viewTrack = s.tracks?.find((tr) => tr.kind === "step");
    const irTrack = s.ir?.tracks?.find((tr) => tr.kind === "step");
    const titleMap = new Map<string, string>();
    for (const seg of irTrack?.segments ?? []) {
      titleMap.set(seg.id, seg.payload?.title ?? seg.id);
    }
    setSteps(
      (viewTrack?.segments ?? []).map((seg) => ({
        id: seg.id,
        title: titleMap.get(seg.id) ?? seg.label ?? seg.id,
        timelineXUs: seg.timeline_x_us,
      })),
    );
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  const runEdit = async (action: () => Promise<unknown>) => {
    setBusy(true);
    await action().catch(() => {});
    await refresh();
    setBusy(false);
    onChanged();
  };

  return (
    <div className="steps-panel">
      <div className="panel-header">
        <span className="panel-title">{t(lang, "tabSteps")}</span>
        <button
          className="panel-btn"
          disabled={busy}
          onClick={() =>
            void runEdit(() =>
              invoke("timeline_add_step_at_playhead", {
                title: t(lang, "newStepDefaultTitle"),
              }),
            )
          }
        >
          + {t(lang, "addStepBtn")}
        </button>
      </div>
      {steps.length === 0 && <div className="panel-empty">{t(lang, "noSteps")}</div>}
      {steps.map((step) => (
        <div key={step.id} className="step-row">
          {editing === step.id ? (
            <div className="step-edit">
              <input
                type="text"
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
              />
              <button
                className="panel-btn"
                disabled={busy || !draft.trim()}
                onClick={async () => {
                  await runEdit(() =>
                    invoke("timeline_set_step_title", {
                      stepId: step.id,
                      newTitle: draft.trim(),
                    }),
                  );
                  setEditing(null);
                }}
              >
                {t(lang, "saveBtn")}
              </button>
              <button className="panel-btn" onClick={() => setEditing(null)}>
                {t(lang, "cancelBtn")}
              </button>
            </div>
          ) : (
            <>
              <span className="step-time">{fmtTime(step.timelineXUs)}</span>
              <span
                className="step-title"
                onClick={() => {
                  setEditing(step.id);
                  setDraft(step.title);
                }}
              >
                {step.title}
              </span>
              <button
                className="panel-btn"
                onClick={() =>
                  void invoke("playback_seek", { tUs: step.timelineXUs }).catch(() => {})
                }
              >
                {t(lang, "jumpStepBtn")}
              </button>
              <button
                className="panel-btn"
                disabled={busy}
                onClick={() =>
                  void runEdit(() => invoke("timeline_delete", { segmentId: step.id }))
                }
              >
                {t(lang, "deleteBtn")}
              </button>
            </>
          )}
        </div>
      ))}
    </div>
  );
}

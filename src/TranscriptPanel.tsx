import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { AsrPanel } from "./AsrPanel";
import { t, type Lang } from "./i18n";

interface WordSpanJson {
  word: string;
  source: [number, number];
  confidence: number;
  corrected_from?: string | null;
}

interface SubtitleCue {
  id: string;
  text: string;
  source: [number, number];
  words: WordSpanJson[];
}

interface IrTrackJson {
  kind: string;
  segments: {
    id: string;
    anchor?: { source?: [number, number] };
    payload?: { type?: string; text?: string; words?: WordSpanJson[] };
  }[];
}

interface TimelineStateSnapshot {
  ir?: {
    tracks?: IrTrackJson[];
  };
}

interface CalibrateResp {
  changes: unknown[];
}

/**
 * Transcript panel: reads subtitle cues from `state.ir.tracks`, enforces CAS
 * on text edits, exposes deterministic L1 screen-vocabulary calibration with
 * one-click Accept/Revert review, and supports inline Split / Merge.
 */
export function TranscriptPanel({
  lang,
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  refreshKey?: number;
  onChanged: () => void;
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [cues, setCues] = useState<SubtitleCue[]>([]);
  const [calNote, setCalNote] = useState("");

  const refresh = useCallback(async () => {
    const s = await invoke<TimelineStateSnapshot>("timeline_state").catch(() => null);
    const tracks = s?.ir?.tracks;
    if (!Array.isArray(tracks)) return;
    const sub = tracks.find((track) => track.kind === "subtitle");
    if (!sub) {
      setCues([]);
      return;
    }
    setCues(
      sub.segments
        .map((seg) => ({
          id: seg.id,
          text: seg.payload?.text ?? "",
          source: seg.anchor?.source ?? [0, 0],
          words: Array.isArray(seg.payload?.words) ? seg.payload.words : [],
        }))
        .filter((cue) => cue.id.length > 0),
    );
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  const runEdit = useCallback(
    async (action: () => Promise<unknown>) => {
      setBusy(true);
      await action().catch(() => {});
      await refresh();
      setBusy(false);
      onChanged();
    },
    [onChanged, refresh],
  );

  const onCalibrate = async () => {
    setBusy(true);
    try {
      const res = await invoke<CalibrateResp>("asr_calibrate_subtitles");
      setCalNote(
        res.changes.length > 0
          ? `${t(lang, "calibrateResult")}: ${res.changes.length}`
          : t(lang, "calibrateNone"),
      );
      await refresh();
      onChanged();
    } catch (e) {
      setCalNote(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="panel">
      <AsrPanel lang={lang} onChanged={onChanged} />
      <div className="panel-header">
        <span className="panel-title">{t(lang, "panelTitle")}</span>
        <button className="panel-btn" disabled={busy || cues.length === 0} onClick={() => void onCalibrate()}>
          {t(lang, "calibrateBtn")}
        </button>
      </div>
      {calNote && <div className="panel-note">{calNote}</div>}
      {cues.length === 0 && <div className="panel-empty">{t(lang, "noSubtitles")}</div>}
      {cues.map((cue, idx) => {
        const fixes = cue.words
          .map((w, wordIndex) => ({ w, wordIndex }))
          .filter(({ w }) => Boolean(w.corrected_from));
        const nextCue = cues[idx + 1];
        const midUs = Math.floor((cue.source[0] + cue.source[1]) / 2);
        const canSplit = cue.source[1] - cue.source[0] > 1;
        return (
          <div key={cue.id} className="cue">
            {editing === cue.id ? (
              <>
                <textarea value={draft} onChange={(e) => setDraft(e.target.value)} rows={2} />
                <button
                  disabled={busy}
                  onClick={async () => {
                    await runEdit(() =>
                      invoke("timeline_set_subtitle_text", {
                        cueId: cue.id,
                        expectedText: cue.text,
                        newText: draft,
                      }),
                    );
                    setEditing(null);
                  }}
                >
                  {t(lang, "saveBtn")}
                </button>
                <button onClick={() => setEditing(null)} disabled={busy}>
                  {t(lang, "cancelBtn")}
                </button>
              </>
            ) : (
              <>
                <div
                  className="cue-text"
                  onClick={() => {
                    setEditing(cue.id);
                    setDraft(cue.text);
                  }}
                >
                  <span className="cue-id">{cue.id}</span>
                  {cue.text}
                </div>
                {fixes.length > 0 && (
                  <div className="fix-list">
                    {fixes.map(({ w, wordIndex }) => (
                      <div key={`${cue.id}-${wordIndex}`} className="fix-chip">
                        <span className="fix-old">{w.corrected_from}</span>
                        <span>→</span>
                        <span className="fix-new">{w.word}</span>
                        <button
                          disabled={busy}
                          onClick={() =>
                            void runEdit(() =>
                              invoke("timeline_resolve_subtitle_correction", {
                                cueId: cue.id,
                                wordIndex,
                                accept: true,
                              }),
                            )
                          }
                        >
                          {t(lang, "acceptFixBtn")}
                        </button>
                        <button
                          disabled={busy}
                          onClick={() =>
                            void runEdit(() =>
                              invoke("timeline_resolve_subtitle_correction", {
                                cueId: cue.id,
                                wordIndex,
                                accept: false,
                              }),
                            )
                          }
                        >
                          {t(lang, "revertFixBtn")}
                        </button>
                      </div>
                    ))}
                  </div>
                )}
                <div className="cue-actions">
                  <button
                    disabled={busy || !canSplit}
                    onClick={() =>
                      void runEdit(() =>
                        invoke("timeline_split_subtitle", {
                          cueId: cue.id,
                          splitSourceUs: midUs,
                        }),
                      )
                    }
                  >
                    {t(lang, "splitCueBtn")}
                  </button>
                  {nextCue && (
                    <button
                      disabled={busy}
                      onClick={() =>
                        void runEdit(() =>
                          invoke("timeline_merge_subtitles", {
                            firstCueId: cue.id,
                            secondCueId: nextCue.id,
                          }),
                        )
                      }
                    >
                      {t(lang, "mergeNextBtn")}
                    </button>
                  )}
                </div>
              </>
            )}
          </div>
        );
      })}
    </div>
  );
}

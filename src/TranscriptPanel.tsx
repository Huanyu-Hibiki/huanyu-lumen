import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { AsrPanel } from "./AsrPanel";
import { StepsPanel } from "./StepsPanel";
import { t, type Lang } from "./i18n";

interface WordSpanJson {
  word: string;
  source: [number, number];
  confidence: number;
  corrected_from?: string | null;
}

interface PauseJson {
  timeline_range: [number, number];
  duration_us: number;
}

interface SubtitleCue {
  id: string;
  text: string;
  source: [number, number];
  timelineXUs: number;
  timelineWUs: number;
  words: WordSpanJson[];
}

interface TimelineStateSnapshot {
  tracks?: {
    kind: string;
    segments: { id: string; timeline_x_us: number; timeline_w_us: number }[];
  }[];
  pauses?: PauseJson[];
  ir?: {
    tracks?: {
      kind: string;
      segments: {
        id: string;
        anchor?: { source?: [number, number] };
        payload?: { type?: string; text?: string; words?: WordSpanJson[] };
      }[];
    }[];
  };
}

interface CalibrateResp {
  changes: unknown[];
}

interface WordSelection {
  cueId: string;
  start: number;
  end: number;
}

export function TranscriptPanel({
  lang,
  refreshKey = 0,
  onChanged,
}: {
  lang: Lang;
  refreshKey?: number;
  onChanged: () => void;
}) {
  const [tab, setTab] = useState<"transcript" | "steps">("transcript");
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [cues, setCues] = useState<SubtitleCue[]>([]);
  const [pauses, setPauses] = useState<PauseJson[]>([]);
  const [calNote, setCalNote] = useState("");
  const [wordSel, setWordSel] = useState<WordSelection | null>(null);

  const refresh = useCallback(async () => {
    const s = await invoke<TimelineStateSnapshot>("timeline_state").catch(() => null);
    const tracks = s?.ir?.tracks;
    if (!Array.isArray(tracks)) return;
    setPauses(Array.isArray(s?.pauses) ? s.pauses : []);
    const viewSub = s?.tracks?.find((tr) => tr.kind === "subtitle");
    const posMap = new Map<string, { x: number; w: number }>();
    for (const seg of viewSub?.segments ?? []) {
      posMap.set(seg.id, { x: seg.timeline_x_us, w: seg.timeline_w_us });
    }
    const sub = tracks.find((track) => track.kind === "subtitle");
    if (!sub) {
      setCues([]);
      return;
    }
    setCues(
      sub.segments
        .map((seg) => {
          const pos = posMap.get(seg.id);
          return {
            id: seg.id,
            text: seg.payload?.text ?? "",
            source: seg.anchor?.source ?? [0, 0],
            timelineXUs: pos?.x ?? 0,
            timelineWUs: pos?.w ?? 0,
            words: Array.isArray(seg.payload?.words) ? seg.payload.words : [],
          };
        })
        .filter((cue) => cue.id.length > 0),
    );
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  const runEdit = useCallback(
    async (action: () => Promise<unknown>) => {
      setBusy(true);
      try {
        await action();
        setCalNote("");
      } catch (e) {
        setCalNote(String(e));
      }
      setWordSel(null);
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

  const toggleWord = (cueId: string, idx: number) => {
    setWordSel((prev) => {
      if (!prev || prev.cueId !== cueId) return { cueId, start: idx, end: idx };
      if (prev.start === idx && prev.end === idx) return null;
      return { cueId, start: Math.min(prev.start, idx), end: Math.max(prev.end, idx) };
    });
  };

  const deleteSelectedWords = async () => {
    if (!wordSel) return;
    const wordIndices: number[] = [];
    for (let i = wordSel.start; i <= wordSel.end; i++) wordIndices.push(i);
    await runEdit(() =>
      invoke("timeline_delete_transcript_words", { cueId: wordSel.cueId, wordIndices }),
    );
  };

  return (
    <div className="panel">
      <AsrPanel lang={lang} onChanged={onChanged} />
      <div className="panel-tabs">
        <button
          className={tab === "transcript" ? "active" : ""}
          onClick={() => setTab("transcript")}
        >
          {t(lang, "tabTranscript")}
        </button>
        <button className={tab === "steps" ? "active" : ""} onClick={() => setTab("steps")}>
          {t(lang, "tabSteps")}
        </button>
      </div>
      {tab === "steps" ? (
        <StepsPanel lang={lang} refreshKey={refreshKey} onChanged={onChanged} />
      ) : (
        <>
          <div className="panel-header">
            <span className="panel-title">{t(lang, "panelTitle")}</span>
            <button
              className="panel-btn"
              disabled={busy || cues.length === 0}
              onClick={() => void onCalibrate()}
            >
              {t(lang, "calibrateBtn")}
            </button>
          </div>
          {calNote && <div className="panel-note">{calNote}</div>}
          {wordSel ? (
            <div className="word-sel-bar">
              <button className="panel-btn" disabled={busy} onClick={() => void deleteSelectedWords()}>
                {t(lang, "deleteWordsBtn")}
              </button>
              <button className="panel-btn" onClick={() => setWordSel(null)}>
                {t(lang, "clearSelectionBtn")}
              </button>
            </div>
          ) : (
            cues.length > 0 && <div className="panel-hint">{t(lang, "wordRippleHint")}</div>
          )}
          {cues.length === 0 && <div className="panel-empty">{t(lang, "noSubtitles")}</div>}
          {cues.map((cue, idx) => {
            const fixes = cue.words
              .map((w, wordIndex) => ({ w, wordIndex }))
              .filter(({ w }) => Boolean(w.corrected_from));
            const nextCue = cues[idx + 1];
            const midUs = Math.floor((cue.source[0] + cue.source[1]) / 2);
            const canSplit = cue.source[1] - cue.source[0] > 1;
            const cueEnd = cue.timelineXUs + cue.timelineWUs;
            const gapPause = nextCue
              ? pauses.find(
                  (p) =>
                    p.timeline_range[0] >= cueEnd - 10_000 &&
                    p.timeline_range[1] <= nextCue.timelineXUs + 10_000,
                )
              : undefined;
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
                    {cue.words.length > 0 && (
                      <div className="word-chips">
                        {cue.words.map((w, wi) => {
                          const isSel =
                            wordSel?.cueId === cue.id && wi >= wordSel.start && wi <= wordSel.end;
                          return (
                            <button
                              key={`${cue.id}-w-${wi}`}
                              type="button"
                              className={`word-chip${isSel ? " selected" : ""}`}
                              onClick={() => toggleWord(cue.id, wi)}
                            >
                              {w.word}
                            </button>
                          );
                        })}
                      </div>
                    )}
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
                {gapPause && (
                  <div className="pause-pill">
                    <span>
                      {t(lang, "pauseLabel")} {(gapPause.duration_us / 1e6).toFixed(1)}s
                    </span>
                    <button
                      disabled={busy}
                      onClick={() =>
                        void runEdit(() =>
                          invoke("timeline_ripple_delete_range", {
                            startUs: gapPause.timeline_range[0],
                            endUs: gapPause.timeline_range[1],
                          }),
                        )
                      }
                    >
                      {t(lang, "cutPauseBtn")}
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </>
      )}
    </div>
  );
}

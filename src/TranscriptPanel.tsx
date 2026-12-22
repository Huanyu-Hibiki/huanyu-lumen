import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { t, type Lang } from "./i18n";

interface SubtitleCue {
  id: string;
  text: string;
}

interface SubtitleTrackJson {
  kind: string;
  segments: { id: string; payload?: { type?: string; text?: string } }[];
}

interface IrJson {
  tracks: SubtitleTrackJson[];
}

/**
 * Transcript panel (M1-3 slice 5): the subtitle cues of the open project
 * with inline text editing (IR `SetSubtitleText`). Self-fetches the IR
 * snapshot; `onChanged` lets the parent refresh other views after an edit.
 * DOM layer per the A/B ruling — text belongs in DOM.
 */
export function TranscriptPanel({ lang, onChanged }: { lang: Lang; onChanged: () => void }) {
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [cues, setCues] = useState<SubtitleCue[]>([]);

  const refresh = useCallback(async () => {
    const s = await invoke<IrJson>("timeline_state").catch(() => null);
    const tracks = s?.tracks;
    if (!Array.isArray(tracks)) return;
    const sub = tracks.find((track: SubtitleTrackJson) => track.kind === "subtitle");
    if (!sub) return;
    setCues(
      sub.segments
        .map((seg) => ({ id: seg.id, text: seg.payload?.text ?? "" }))
        .filter((cue) => cue.id.length > 0),
    );
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const save = useCallback(
    async (cueId: string, newText: string) => {
      setSaving(true);
      await invoke("timeline_set_subtitle_text", {
        cueId,
        expectedText: null,
        newText,
      }).catch(() => {});
      setSaving(false);
      onChanged();
    },
    [onChanged],
  );

  return (
    <div className="panel">
      <div className="panel-title">{t(lang, "panelTitle")}</div>
      {cues.length === 0 && <div className="panel-empty">{t(lang, "noSubtitles")}</div>}
      {cues.map((cue) => (
        <div key={cue.id} className="cue">
          {editing === cue.id ? (
            <>
              <textarea value={draft} onChange={(e) => setDraft(e.target.value)} rows={2} />
              <button
                disabled={saving}
                onClick={async () => {
                  await save(cue.id, draft);
                  setEditing(null);
                }}
              >
                {t(lang, "saveBtn")}
              </button>
              <button onClick={() => setEditing(null)} disabled={saving}>
                {t(lang, "cancelBtn")}
              </button>
            </>
          ) : (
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
          )}
        </div>
      ))}
    </div>
  );
}

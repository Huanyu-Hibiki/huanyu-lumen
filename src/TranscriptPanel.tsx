import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { AsrPanel } from "./AsrPanel";
import { t, type Lang } from "./i18n";

interface SubtitleCue {
  id: string;
  text: string;
}

interface IrTrackJson {
  kind: string;
  segments: { id: string; payload?: { type?: string; text?: string } }[];
}

interface TimelineStateSnapshot {
  ir?: {
    tracks?: IrTrackJson[];
  };
}

/**
 * Transcript panel: reads subtitle cues from `state.ir.tracks` (the full
 * Project IR payload), enforces CAS via `expectedText`, and refreshes on
 * both local save and parent `refreshKey` changes (e.g. Undo/Redo).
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
  const [saving, setSaving] = useState(false);
  const [cues, setCues] = useState<SubtitleCue[]>([]);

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
        .map((seg) => ({ id: seg.id, text: seg.payload?.text ?? "" }))
        .filter((cue) => cue.id.length > 0),
    );
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, refreshKey]);

  const save = useCallback(
    async (cueId: string, expectedText: string, newText: string) => {
      setSaving(true);
      await invoke("timeline_set_subtitle_text", {
        cueId,
        expectedText,
        newText,
      }).catch(() => {});
      await refresh();
      setSaving(false);
      onChanged();
    },
    [onChanged, refresh],
  );

  return (
    <div className="panel">
      <AsrPanel lang={lang} onChanged={onChanged} />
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
                  await save(cue.id, cue.text, draft);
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

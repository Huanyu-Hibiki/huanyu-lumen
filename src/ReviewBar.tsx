import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { t, type Lang } from "./i18n";

/** Review-bar snapshot of the proposal staged by `lumen plan submit`. */
interface PendingSummary {
  proposal_id: string;
  summary: string;
  command_count: number;
  staged_at_unix_ms: number;
}

const POLL_MS = 2000;

export function ReviewBar({
  lang,
  onChanged,
}: {
  lang: Lang;
  onChanged: () => void;
}) {
  const [pending, setPending] = useState<PendingSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const pendingId = useRef<string | null>(null);

  // The staging file is the source of truth: poll it so a proposal submitted
  // while the App is running (or before it opened) shows up without a restart.
  const refresh = useCallback(() => {
    invoke<PendingSummary | null>("timeline_pending_proposal")
      .then((p) => {
        pendingId.current = p?.proposal_id ?? null;
        setPending(p);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    refresh();
    const id = setInterval(refresh, POLL_MS);
    return () => clearInterval(id);
  }, [refresh]);

  const accept = async () => {
    setBusy(true);
    setError(null);
    try {
      await invoke("timeline_accept_proposal");
      setPending(null);
      pendingId.current = null;
      onChanged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const reject = async () => {
    setBusy(true);
    setError(null);
    try {
      await invoke("timeline_reject_proposal");
      setPending(null);
      pendingId.current = null;
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (!pending) return null;
  return (
    <div className="reviewbar" role="status">
      <span className="reviewbar-badge">{t(lang, "reviewBadge")}</span>
      <span className="reviewbar-summary" title={pending.proposal_id}>
        {pending.summary} · {pending.command_count}
      </span>
      {error && <span className="reviewbar-error">{error}</span>}
      <div className="reviewbar-actions">
        <button disabled={busy} className="reviewbar-apply" onClick={() => void accept()}>
          {t(lang, "reviewApplyBtn")}
        </button>
        <button disabled={busy} onClick={() => void reject()}>
          {t(lang, "reviewRejectBtn")}
        </button>
      </div>
    </div>
  );
}

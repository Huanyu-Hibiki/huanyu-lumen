//! Subtitle CLI commands (M2-4 slice 3): `lumen subtitles get` dumps the cue
//! track with word-level detail; `lumen subtitles apply` lands text edits
//! through per-cue `expected_text` compare-and-swap guards (decision I4).
//! Text-only edits are `Immediate`-safe (architecture §5.3): they touch
//! neither timeline nor picture, so they land at once with one undo step.

use std::path::{Path, PathBuf};

use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, EditorSession, Fingerprint, Payload, ProjectIr,
    ProjectPackage, Segment, TrackKind, Transaction, project_source_to_timeline,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{CliError, CliResult, USAGE, commit_immediate, err, map_package_error};

/// `lumen subtitles get <proj> [--out <file>]`: the agent's subtitle working
/// copy — cue ids, texts, word spans, confidences and `corrected_from` trails.
pub(crate) fn cmd_subtitles_get(rest: &[String]) -> CliResult {
    let (proj, out) = parse_get_args(rest)?;
    let (store, session) = open_session(&proj)?;
    let ir = session.ir();
    let cues: Vec<Value> = ir
        .track(TrackKind::Subtitle)
        .map(|track| track.segments.iter().map(|seg| cue_json(ir, seg)).collect())
        .unwrap_or_default();
    let context_fingerprint = session.context_fingerprint().map(|f| f.to_string());
    let payload = json!({ "cues": cues });

    let data = if let Some(out_path) = out {
        write_out(Path::new(&out_path), &payload)?;
        json!({
            "cue_count": cues.len(),
            "project_fingerprint": ir.project_fingerprint().to_string(),
            "context_fingerprint": context_fingerprint,
            "out": out_path,
        })
    } else {
        json!({
            "cue_count": cues.len(),
            "project_fingerprint": ir.project_fingerprint().to_string(),
            "context_fingerprint": context_fingerprint,
            "out": Value::Null,
            "subtitles": payload,
        })
    };
    let _ = store; // opened for the verify gate side effects only
    Ok(data)
}

fn parse_get_args(rest: &[String]) -> Result<(String, Option<String>), CliError> {
    let mut positional = Vec::new();
    let mut out: Option<String> = None;
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--out" {
            out = Some(
                rest.get(i + 1)
                    .ok_or_else(|| err("USAGE", "--out requires a file path"))?
                    .clone(),
            );
            i += 2;
        } else {
            positional.push(rest[i].clone());
            i += 1;
        }
    }
    match positional.as_slice() {
        [proj] => Ok((proj.clone(), out)),
        _ => Err(err("USAGE", USAGE)),
    }
}

fn write_out(path: &Path, value: &Value) -> Result<(), CliError> {
    let bytes = serde_json::to_vec_pretty(value).expect("Value serialization cannot fail");
    std::fs::write(path, bytes)
        .map_err(|e| err("OUTPUT_WRITE_FAILED", format!("{}: {e}", path.display())))
}

fn cue_json(ir: &ProjectIr, seg: &Segment) -> Value {
    let (text, words) = match &seg.payload {
        Payload::Subtitle { text, words } => (text, words),
        _ => return json!({ "cue_id": seg.id }),
    };
    let lumen_ir::SegmentAnchor::Derived { anchor } = &seg.anchor else {
        return json!({ "cue_id": seg.id });
    };
    let timeline = [
        project_source_to_timeline(ir, &anchor.material_id, anchor.source[0]),
        project_source_to_timeline(ir, &anchor.material_id, anchor.source[1]),
    ];
    let timeline_us = match timeline {
        [Some(a), Some(b)] if b.0 >= a.0 => json!([a.0, b.0]),
        _ => Value::Null,
    };
    json!({
        "cue_id": seg.id,
        "source_us": [anchor.source[0].0, anchor.source[1].0],
        "timeline_us": timeline_us,
        "text": text,
        "words": words.iter().map(|w| json!({
            "word": w.word,
            "source_us": [w.source[0].0, w.source[1].0],
            "confidence": ((w.confidence as f64) * 1000.0).round() / 1000.0,
            "corrected_from": w.corrected_from,
        })).collect::<Vec<_>>(),
    })
}

#[derive(Debug, Deserialize)]
struct SubtitleEdits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_project: Option<Fingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_context: Option<Fingerprint>,
    edits: Vec<SubtitleEdit>,
}

#[derive(Debug, Deserialize)]
struct SubtitleEdit {
    cue_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_text: Option<String>,
    new_text: String,
}

/// `lumen subtitles apply <proj> <edits.json>`: lands text edits immediately,
/// each guarded by its `expected_text` CAS. A stale cue is refused with both
/// sides reported and nothing is written (the whole batch is atomic).
pub(crate) fn cmd_subtitles_apply(rest: &[String]) -> CliResult {
    let (proj, edits_path) = match rest {
        [proj, edits_path] => (proj, edits_path),
        _ => return Err(err("USAGE", USAGE)),
    };
    let bytes = std::fs::read(edits_path)
        .map_err(|e| err("EDITS_READ_FAILED", format!("{edits_path}: {e}")))?;
    let parsed: SubtitleEdits = serde_json::from_slice(&bytes)
        .map_err(|e| err("INVALID_EDITS", format!("{edits_path}: {e}")))?;
    if parsed.edits.is_empty() {
        return Err(err(
            "INVALID_EDITS",
            format!("{edits_path}: no edits to apply"),
        ));
    }
    let edit_count = parsed.edits.len();
    let tx = Transaction {
        policy: ApplyPolicy::Immediate,
        expected_project: parsed.expected_project,
        expected_context: parsed.expected_context,
        summary: format!("subtitles apply: {edit_count} edit(s)"),
        commands: parsed
            .edits
            .into_iter()
            .map(|e| Command::SetSubtitleText {
                cue_id: e.cue_id,
                expected_text: e.expected_text,
                new_text: e.new_text,
            })
            .collect(),
    };

    let (mut store, mut session) = open_session(proj)?;
    let receipt = commit_immediate(&mut store, &mut session, tx)?;
    Ok(json!({
        "status": "applied",
        "auto_applied": true,
        "applied": edit_count,
        "project_fingerprint": receipt.project_fingerprint.to_string(),
        "undo_depth": receipt.undo_depth,
    }))
}

/// A verified package plus a mutable seeded session for the editing commands.
fn open_session(proj: &str) -> Result<(DirProjectStore, EditorSession), CliError> {
    let root = PathBuf::from(proj);
    let store = DirProjectStore::open(&root);
    let pkg = ProjectPackage::open_and_verify(&store).map_err(map_package_error)?;
    let ctx_fp = pkg.project.context_fingerprint();
    let mut session = EditorSession::new(pkg.project.ir);
    session.set_context_fingerprint(Some(ctx_fp));
    Ok((store, session))
}

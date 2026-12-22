//! `lumen` — headless JSON CLI over the `EditorSession` transaction core
//! (M2-4, architecture §7.3, decision T7). External Agents/Harnesses never
//! touch `.lumenproj` internals; everything goes through these commands.
//!
//! Contract: one JSON envelope object on stdout, exit code 0/1.
//! `{"ok":true,"data":…}` or `{"ok":false,"error":{"code","message",…}}`.
//! The `code` field is the stable machine contract; `message` is prose.

mod render;
mod subtitles;

use std::path::{Path, PathBuf};

use lumen_ir::{
    ApplyPolicy, DirProjectStore, EditorSession, IrError, PendingProposal, ProjectPackage,
    ProjectStore, StoreError, Transaction,
};
use serde_json::{Value, json};
/// Structured CLI failure: `code` is the stable machine contract, `message` is
/// human-readable, extra fields carry the latest state for stale guards (I4).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CliError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
}

pub type CliResult = Result<Value, CliError>;

const USAGE: &str = "usage: lumen <command>\n\
     lumen status\n\
     lumen context <proj> [--out <file>]\n\
     lumen plan validate <proj> <plan.json>\n\
     lumen plan submit <proj> <plan.json>\n\
     lumen subtitles get <proj> [--out <file>]\n\
     lumen subtitles apply <proj> <edits.json>\n\
     lumen frame <proj> --output-ms <ms> --out <png>\n\
     lumen export <proj> --out <file.mp4> [--bitrate-bps <bps>]\n\
     \n\
     Undo is an App-session capability: accepted proposals land as one undo\n\
     step in the App that accepted them (decision T7); the CLI never edits\n\
     an already-closed session.";

fn err(code: &str, message: impl Into<String>) -> CliError {
    CliError {
        code: code.into(),
        message: message.into(),
        expected: None,
        actual: None,
    }
}

/// Maps the transaction core's refusals onto the CLI error contract.
fn map_ir_error(e: IrError) -> CliError {
    match &e {
        IrError::StaleFingerprint { expected, actual } => CliError {
            code: "STALE_PROJECT_FINGERPRINT".into(),
            message: format!("stale project fingerprint: expected {expected}, actual {actual}"),
            expected: Some(expected.to_string()),
            actual: Some(actual.to_string()),
        },
        IrError::StaleContext { expected, actual } => CliError {
            code: "STALE_CONTEXT_FINGERPRINT".into(),
            message: format!("stale context fingerprint: expected {expected}, actual {actual}"),
            expected: Some(expected.to_string()),
            actual: Some(actual.to_string()),
        },
        IrError::ContextUnavailable { expected } => CliError {
            code: "CONTEXT_UNAVAILABLE".into(),
            message: format!(
                "context fingerprint unavailable in this session; cannot verify expected {expected}"
            ),
            expected: Some(expected.to_string()),
            actual: None,
        },
        IrError::ImmediateNotAllowed { command } => CliError {
            code: "IMMEDIATE_NOT_ALLOWED".into(),
            message: format!(
                "`{command}` changes timeline or picture and cannot be applied Immediate; submit it as a Proposal"
            ),
            expected: None,
            actual: None,
        },
        IrError::StaleText {
            cue_id,
            expected,
            actual,
        } => CliError {
            code: "STALE_TEXT".into(),
            message: format!(
                "stale subtitle text for cue `{cue_id}`: expected {expected:?}, actual {actual:?}"
            ),
            expected: Some(expected.clone().unwrap_or_default()),
            actual: Some(actual.clone().unwrap_or_default()),
        },
        _ => CliError {
            code: match e {
                IrError::ProposalPending => "PROPOSAL_PENDING",
                IrError::NoProposal => "NO_PROPOSAL",
                IrError::NothingToUndo | IrError::NothingToRedo => "NOTHING_TO_UNDO",
                _ => "INVALID_COMMAND",
            }
            .into(),
            message: e.to_string(),
            expected: None,
            actual: None,
        },
    }
}

/// Maps package-open failures onto the CLI error contract.
fn map_package_error(e: lumen_ir::PackageError) -> CliError {
    match &e {
        lumen_ir::PackageError::Store(StoreError::NotFound { path }) => CliError {
            code: "PACKAGE_NOT_FOUND".into(),
            message: format!("{path}: not found"),
            expected: None,
            actual: None,
        },
        _ => err("PACKAGE_ERROR", e.to_string()),
    }
}

fn map_store_error(e: StoreError) -> CliError {
    match &e {
        StoreError::NotFound { path } => CliError {
            code: "PACKAGE_NOT_FOUND".into(),
            message: format!("{path}: not found"),
            expected: None,
            actual: None,
        },
        _ => err("PACKAGE_ERROR", e.to_string()),
    }
}

/// Runs one CLI invocation (`args` excludes the program name) and returns the
/// `data` payload on success. The binary wraps it into the JSON envelope.
pub fn run(args: &[String]) -> CliResult {
    match args.split_first() {
        None => Err(err("USAGE", USAGE)),
        Some((cmd, rest)) => match cmd.as_str() {
            "status" => cmd_status(),
            "context" => cmd_context(rest),
            "plan" => cmd_plan(rest),
            "frame" => render::cmd_frame(rest),
            "export" => render::cmd_export(rest),
            "subtitles" => cmd_subtitles(rest),
            _ => Err(err("USAGE", USAGE)),
        },
    }
}

fn cmd_subtitles(rest: &[String]) -> CliResult {
    match rest.split_first() {
        Some((action, tail)) if action == "get" => subtitles::cmd_subtitles_get(tail),
        Some((action, tail)) if action == "apply" => subtitles::cmd_subtitles_apply(tail),
        _ => Err(err("USAGE", USAGE)),
    }
}

/// The shared `Immediate` landing used by both `plan submit` and
/// `subtitles apply`: dry-run first, land as one undo step, persist the IR.
pub(crate) fn commit_immediate(
    store: &mut DirProjectStore,
    session: &mut EditorSession,
    tx: Transaction,
) -> Result<lumen_ir::CommitReceipt, CliError> {
    if let Some(e) = session.validate(&tx).error {
        return Err(map_ir_error(e));
    }
    let receipt = session.commit(tx).map_err(map_ir_error)?;
    store.save(session.ir()).map_err(map_store_error)?;
    Ok(receipt)
}

fn cmd_status() -> CliResult {
    Ok(json!({
        "cli": { "name": "lumen", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": {
            "context": true,
            "plan_validate": true,
            "plan_submit": true,
            "undo": false,
            "frame": true,
            "export": true,
            "subtitles": true,
        },
    }))
}

/// A verified package plus a seeded session, the shared entry of every command.
fn open_session(proj: &str) -> Result<(DirProjectStore, EditorSession), CliError> {
    let store = DirProjectStore::open(PathBuf::from(proj));
    let pkg = ProjectPackage::open_and_verify(&store).map_err(map_package_error)?;
    let ctx_fp = pkg.project.context_fingerprint();
    let mut session = EditorSession::new(pkg.project.ir);
    session.set_context_fingerprint(Some(ctx_fp));
    Ok((store, session))
}

fn pending_summary(store: &DirProjectStore) -> Result<Option<Value>, CliError> {
    Ok(store
        .read_pending_proposal()
        .map_err(map_store_error)?
        .map(|p| {
            json!({
                "proposal_id": p.proposal_id,
                "summary": p.transaction.summary,
                "command_count": p.transaction.commands.len(),
                "staged_at_unix_ms": p.staged_at_unix_ms,
                "cli_version": p.cli_version,
            })
        }))
}

fn cmd_context(rest: &[String]) -> CliResult {
    let (proj, out) = parse_context_args(rest)?;
    let (store, session) = open_session(&proj)?;
    let ctx = session.query_context(lumen_ir::ContextQuery::default());
    let ctx_json = serde_json::to_value(&ctx).expect("ProjectContext serialization cannot fail");
    let item_count = ctx.items.len();
    let project_fingerprint = ctx.project_fingerprint.to_string();
    let context_fingerprint = ctx.context_fingerprint.as_ref().map(|f| f.to_string());
    let timeline_duration_us = ctx.timeline_duration_us.0;
    let pending = pending_summary(&store)?;

    let data = if let Some(out_path) = out {
        write_out_file(&out_path, &ctx_json)?;
        json!({
            "project_fingerprint": project_fingerprint,
            "context_fingerprint": context_fingerprint,
            "timeline_duration_us": timeline_duration_us,
            "item_count": item_count,
            "out": out_path,
            "pending": pending,
        })
    } else {
        json!({
            "project_fingerprint": project_fingerprint,
            "context_fingerprint": context_fingerprint,
            "timeline_duration_us": timeline_duration_us,
            "item_count": item_count,
            "out": Value::Null,
            "pending": pending,
            "context": ctx_json,
        })
    };
    Ok(data)
}

fn parse_context_args(rest: &[String]) -> Result<(String, Option<String>), CliError> {
    let mut proj: Option<String> = None;
    let mut out: Option<String> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--out" => {
                out = Some(
                    rest.get(i + 1)
                        .ok_or_else(|| err("USAGE", "--out requires a file path"))?
                        .clone(),
                );
                i += 2;
            }
            other if proj.is_none() && !other.starts_with("--") => {
                proj = Some(other.to_owned());
                i += 1;
            }
            _ => return Err(err("USAGE", USAGE)),
        }
    }
    let proj = proj.ok_or_else(|| err("USAGE", USAGE))?;
    Ok((proj, out))
}

fn write_out_file(path: &str, value: &Value) -> Result<(), CliError> {
    let bytes = serde_json::to_vec_pretty(value).expect("Value serialization cannot fail");
    std::fs::write(Path::new(path), bytes)
        .map_err(|e| err("OUTPUT_WRITE_FAILED", format!("{}: {e}", path)))
}

fn cmd_plan(rest: &[String]) -> CliResult {
    let (action, proj, plan_path) = match rest {
        [action, proj, plan_path] => (action.as_str(), proj.as_str(), plan_path.as_str()),
        _ => return Err(err("USAGE", USAGE)),
    };
    match action {
        "validate" | "submit" => {}
        _ => return Err(err("USAGE", USAGE)),
    }

    let plan_bytes = std::fs::read(plan_path)
        .map_err(|e| err("PLAN_READ_FAILED", format!("{plan_path}: {e}")))?;
    let tx: Transaction = serde_json::from_slice(&plan_bytes)
        .map_err(|e| err("INVALID_PLAN", format!("{plan_path}: {e}")))?;

    let (mut store, mut session) = open_session(proj)?;

    // Guard + command dry-run first: neither action may land or stage anything
    // that would be refused at commit time.
    if let Some(e) = session.validate(&tx).error {
        return Err(map_ir_error(e));
    }

    if action == "validate" {
        return Ok(json!({ "valid": true }));
    }

    // submit
    if tx.policy == ApplyPolicy::Immediate {
        let receipt = commit_immediate(&mut store, &mut session, tx)?;
        return Ok(json!({
            "status": "applied",
            "auto_applied": true,
            "proposal_id": Value::Null,
            "project_fingerprint": receipt.project_fingerprint.to_string(),
            "undo_depth": receipt.undo_depth,
        }));
    }

    // Proposal policy: exactly one pending proposal at a time.
    if store
        .read_pending_proposal()
        .map_err(map_store_error)?
        .is_some()
    {
        return Err(err(
            "PROPOSAL_PENDING",
            "a proposal is already pending in this package; accept or reject it first",
        ));
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is after the epoch")
        .as_millis() as i64;
    let proposal = PendingProposal::new(
        tx,
        env!("CARGO_PKG_VERSION").into(),
        now_ms,
        session.project_fingerprint().as_str(),
    );
    let proposal_id = proposal.proposal_id.clone();
    let summary = proposal.transaction.summary.clone();
    store
        .write_pending_proposal(&proposal)
        .map_err(map_store_error)?;
    Ok(json!({
        "status": "staged",
        "auto_applied": false,
        "proposal_id": proposal_id,
        "summary": summary,
        "project_fingerprint": session.project_fingerprint().to_string(),
        "undo_depth": session.undo_depth(),
    }))
}

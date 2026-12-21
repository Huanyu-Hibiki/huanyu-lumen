//! Fixtures and helpers shared by the `EditorSession` integration tests.
#![allow(dead_code)]

pub mod package;

use lumen_ir::{
    AnchorKind, ApplyPolicy, Command, EditorSession, Fingerprint, Payload, ProjectIr, Segment,
    SegmentAnchor, SourceAnchor, TimeUs, Transaction, ZoomOrigin,
};

pub fn golden() -> ProjectIr {
    let json = include_str!("../fixtures/project-v2.json");
    serde_json::from_str(json).expect("architecture §5.2 literal project.json must deserialize")
}

pub fn session() -> EditorSession {
    EditorSession::new(golden())
}

fn tx(policy: ApplyPolicy, cmds: Vec<Command>) -> Transaction {
    Transaction {
        policy,
        expected_project: None,
        expected_context: None,
        summary: "test".into(),
        commands: cmds,
    }
}

/// A single-command transaction that asks to land at once.
pub fn immediate(cmd: Command) -> Transaction {
    tx(ApplyPolicy::Immediate, vec![cmd])
}

/// A transaction that asks to be staged for review.
pub fn proposal(cmds: Vec<Command>) -> Transaction {
    tx(ApplyPolicy::Proposal, cmds)
}

pub fn ctx(hex: &str) -> Fingerprint {
    serde_json::from_str(&format!("\"{hex}\"")).unwrap()
}

pub fn split_at(us: i64) -> Command {
    Command::SplitMainAt {
        timeline_us: TimeUs(us),
    }
}

pub fn rename_step(step_id: &str, new_title: &str) -> Command {
    Command::SetStepTitle {
        step_id: step_id.into(),
        new_title: new_title.into(),
    }
}

pub fn track_count(ir: &ProjectIr, track_id: &str) -> usize {
    ir.tracks
        .iter()
        .find(|t| t.id == track_id)
        .unwrap()
        .segments
        .len()
}

pub fn step_title<'a>(ir: &'a ProjectIr, step_id: &str) -> &'a str {
    match &ir.segment(step_id).unwrap().payload {
        Payload::Step { title, .. } => title,
        other => panic!("not a step: {other:?}"),
    }
}

pub fn subtitle_text<'a>(ir: &'a ProjectIr, cue_id: &str) -> &'a str {
    match &ir.segment(cue_id).unwrap().payload {
        Payload::Subtitle { text, .. } => text,
        other => panic!("not a subtitle: {other:?}"),
    }
}

/// A zoom cue anchored on `m_screen` with a fixed rect and easing.
pub fn zoom_cue(id: &str, source: [i64; 2], scale: f32, origin: ZoomOrigin) -> Segment {
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_screen".into(),
                source: [TimeUs(source[0]), TimeUs(source[1])],
            },
        },
        payload: Payload::Zoom {
            rect: [0.5, 0.1, 0.4, 0.4],
            scale,
            easing_in_us: TimeUs(200_000),
            easing_out_us: TimeUs(200_000),
            origin,
        },
    }
}

pub fn zoom_scale(ir: &ProjectIr, id: &str) -> f32 {
    match &ir.segment(id).unwrap().payload {
        Payload::Zoom { scale, .. } => *scale,
        other => panic!("not a zoom: {other:?}"),
    }
}

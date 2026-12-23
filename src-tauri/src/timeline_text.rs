//! Subtitle, calibration, `step` chapter, and transcript-driven ripple methods
//! split from [`crate::timeline_session`] to keep every source file under 400 lines.

use lumen_ir::{
    AnchorKind, ApplyPolicy, Command, MaterialKind, Payload, Segment, SegmentAnchor, SourceAnchor,
    TimeUs, Transaction,
};

use crate::timeline_session::{TimelineSession, TimelineSessionError, TimelineState};

impl TimelineSession {
    pub fn set_subtitle_text(
        &mut self,
        cue_id: &str,
        expected_text: Option<&str>,
        new_text: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SetSubtitleText {
            cue_id: cue_id.into(),
            expected_text: expected_text.map(str::to_owned),
            new_text: new_text.into(),
        })?;
        Ok(self.state())
    }

    pub fn set_subtitle_range(
        &mut self,
        cue_id: &str,
        start_us: i64,
        end_us: i64,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SetSubtitleRange {
            cue_id: cue_id.into(),
            source: [TimeUs(start_us), TimeUs(end_us)],
        })?;
        Ok(self.state())
    }

    pub fn split_subtitle(
        &mut self,
        cue_id: &str,
        split_source_us: i64,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SplitSubtitle {
            cue_id: cue_id.into(),
            split_source_us: TimeUs(split_source_us),
        })?;
        Ok(self.state())
    }

    pub fn merge_subtitles(
        &mut self,
        first_cue_id: &str,
        second_cue_id: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::MergeSubtitles {
            first_cue_id: first_cue_id.into(),
            second_cue_id: second_cue_id.into(),
        })?;
        Ok(self.state())
    }

    pub fn resolve_subtitle_correction(
        &mut self,
        cue_id: &str,
        word_index: usize,
        accept: bool,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.session
            .commit(Transaction {
                policy: ApplyPolicy::Immediate,
                expected_project: None,
                expected_context: None,
                summary: "resolve_subtitle_correction".into(),
                commands: vec![Command::ResolveSubtitleCorrection {
                    cue_id: cue_id.into(),
                    word_index,
                    accept,
                }],
            })
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        self.persist_if_enabled()?;
        Ok(self.state())
    }

    /// Runs deterministic L1 screen-vocabulary calibration over the current subtitle track.
    pub fn calibrate_subtitles(
        &mut self,
        semantic_jsonl: &[u8],
    ) -> Result<(Vec<lumen_ir::CalibrationChange>, TimelineState), TimelineSessionError> {
        let ir = self.session.ir();
        let current = ir
            .track(lumen_ir::TrackKind::Subtitle)
            .map(|t| t.segments.clone())
            .unwrap_or_default();
        let vocab = lumen_ir::parse_semantic_vocabulary(semantic_jsonl);
        let report = lumen_ir::calibrate_subtitles(&current, &vocab);
        if !report.changes.is_empty() {
            let engine = ir.transcript.engine.clone();
            let model = ir.transcript.model.clone();
            self.commit(Command::ReplaceSubtitles {
                engine,
                model,
                segments: report.segments,
            })?;
        }
        Ok((report.changes, self.state()))
    }

    pub fn set_step_title(
        &mut self,
        step_id: &str,
        new_title: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.session
            .commit(Transaction {
                policy: ApplyPolicy::Immediate,
                expected_project: None,
                expected_context: None,
                summary: "set_step_title".into(),
                commands: vec![Command::SetStepTitle {
                    step_id: step_id.into(),
                    new_title: new_title.into(),
                }],
            })
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        self.persist_if_enabled()?;
        Ok(self.state())
    }

    pub fn add_step(
        &mut self,
        source_start_us: i64,
        source_end_us: i64,
        title: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        let ir = self.session.ir();
        let mat_id = ir
            .materials
            .iter()
            .find(|(_, m)| m.kind == MaterialKind::ScreenVideo)
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "m_screen".into());
        let mut n = 1_usize;
        let id = loop {
            let candidate = format!("p_manual_{n}");
            if ir.segment(&candidate).is_none() {
                break candidate;
            }
            n += 1;
        };
        let segment = Segment {
            id,
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: mat_id,
                    source: [TimeUs(source_start_us), TimeUs(source_end_us)],
                },
            },
            payload: Payload::Step {
                title: title.into(),
                click_ids: vec![],
            },
        };
        self.commit(Command::UpsertStep { segment })?;
        Ok(self.state())
    }

    pub fn set_step_range(
        &mut self,
        step_id: &str,
        start_us: i64,
        end_us: i64,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SetStepRange {
            step_id: step_id.into(),
            source: [TimeUs(start_us), TimeUs(end_us)],
        })?;
        Ok(self.state())
    }

    pub fn ripple_delete_range(
        &mut self,
        start_us: i64,
        end_us: i64,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::RippleDeleteRange {
            timeline_range: [TimeUs(start_us), TimeUs(end_us)],
        })?;
        Ok(self.state())
    }

    pub fn delete_transcript_words(
        &mut self,
        cue_id: &str,
        word_indices: Vec<usize>,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::DeleteTranscriptWords {
            cue_id: cue_id.into(),
            word_indices,
        })?;
        Ok(self.state())
    }

    pub fn add_annotation(
        &mut self,
        source_start_us: i64,
        source_end_us: i64,
        kind: lumen_ir::AnnotationKind,
        rect: [f32; 4],
        color: &str,
        strength: f32,
    ) -> Result<TimelineState, TimelineSessionError> {
        let ir = self.session_ir();
        let mat_id = ir
            .materials
            .iter()
            .find(|(_, m)| m.kind == MaterialKind::ScreenVideo)
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "m_screen".into());
        let mut n = 1_usize;
        let id = loop {
            let candidate = format!("ann_{n}");
            if ir.segment(&candidate).is_none() {
                break candidate;
            }
            n += 1;
        };
        let segment = lumen_ir::annotation_from_rect(
            id,
            mat_id,
            [TimeUs(source_start_us), TimeUs(source_end_us)],
            kind,
            rect,
            color,
            strength,
        );
        self.commit(Command::UpsertAnnotation { segment })?;
        Ok(self.state())
    }

    pub fn set_camera_cutout(
        &mut self,
        cutout: bool,
    ) -> Result<TimelineState, TimelineSessionError> {
        let segment_id = self
            .session_ir()
            .track(lumen_ir::TrackKind::Camera)
            .and_then(|t| t.segments.first())
            .map(|s| s.id.clone())
            .ok_or_else(|| TimelineSessionError::Rejected("no camera track segment".into()))?;
        self.commit(Command::SetCameraCutout { segment_id, cutout })?;
        Ok(self.state())
    }
}

//! P0 playback engine (plan section 3): seek requests present the nearest
//! cached frame immediately (scrubbing latency well under 33 ms) while the
//! exact frame decodes on a worker thread and lands through a [`FrameHandle`].
//! This is the owner-ruled reading of the P0 design note (nearest-frame LRU
//! presentation under 33 ms, ruling 2026-12-22): a Media Foundation
//! synchronous seek measures 33-38 ms on this machine (four variants
//! eliminated, see the M1-2 handoff), so exact-frame latency is deliberately
//! asynchronous.
//!
//! Preemption is result-level for now: stale requests (superseded
//! generation) are discarded when they complete. True mid-decode
//! cancellation needs reader teardown (evaluated at M1-3 with real drag
//! traffic).

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::AtomicI64;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use thiserror::Error;

use crate::decoder::{DecodedFrame, DecoderError, FrameDecoder, open_decoder};
use crate::engine_worker::spawn_worker;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("engine not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error(transparent)]
    Decode(#[from] DecoderError),
    #[error("decoder worker disconnected (engine dropped?)")]
    WorkerGone,
}

/// Cache bound: eight 1080p frames at ~25 MB, enough to absorb scrub
/// back-and-forth over two GOPs without ballooning memory.
/// LRU cache bound: eight 1080p frames at ~25 MB, enough to absorb scrub
/// back-and-forth over two GOPs without ballooning memory.
pub const CACHE_FRAMES: usize = 8;

/// Decoded-frame queue bound (P0 prefetch): spans the audio clock with
/// lookbehind (for nearest-frame A/V sync) plus the 150 ms decode-ahead
/// budget — 12 frames at 60 fps ≈ 198 ms of window.
pub const PLAYBACK_QUEUE_FRAMES: usize = 12;

/// What a seek returns: either the exact frame (cache hit or cold start) or
/// the nearest cached frame to present right now plus a handle for the exact
/// one. `shown` is a presentation frame, not the target frame.
pub enum SeekOutcome {
    Exact(DecodedFrame),
    Approximate {
        shown: DecodedFrame,
        handle: FrameHandle,
    },
}

/// Shared slot for the exact frame of a seek issued earlier. The worker
/// writes once; the engine thread reads.
pub struct FrameHandle {
    slot: Arc<Mutex<Option<Result<DecodedFrame, DecoderError>>>>,
}

impl FrameHandle {
    /// Non-blocking check (worker may still be decoding).
    pub fn try_take(&self) -> Option<Result<DecodedFrame, DecoderError>> {
        self.slot.lock().expect("frame slot lock").take()
    }

    /// Blocks until the exact frame arrives (finite: one seek+decode).
    pub fn take_blocking(&self) -> Result<DecodedFrame, DecoderError> {
        loop {
            if let Some(result) = self.try_take() {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

/// Edit commands for the decode worker (`Seek`/`Present` idle mode,
/// `StartPlayback`/`StopPlayback` P0 prefetch mode).
pub(crate) enum Command {
    Seek {
        generation: u64,
        t_us: i64,
        slot: FrameSlot,
    },
    /// Audio-clock presentation: sequential walk near the decode position,
    /// GOP seek when far or backwards. Replies with the frame to present.
    Present {
        t_us: i64,
        reply: Sender<DecodedFrame>,
    },
    /// P0 prefetch pipeline: worker self-drives decode-ahead against this
    /// clock into the shared queue.
    StartPlayback {
        clock: Arc<AtomicI64>,
        slot: Arc<Mutex<VecDeque<DecodedFrame>>>,
    },
    /// Exits playback mode (reserved: pause/route-switch in M1-3 slice 4+;
    /// handled defensively in the worker drain).
    #[allow(dead_code)]
    StopPlayback,
}

/// Shared slot for one in-flight exact frame (worker writes once).
pub type FrameSlot = Arc<Mutex<Option<Result<DecodedFrame, DecoderError>>>>;

/// LRU-bounded scrub engine over a platform [`FrameDecoder`] owned by the
/// decode worker. All public methods are called from the engine thread.
pub struct PlaybackEngine {
    cache: HashMap<i64, DecodedFrame>,
    /// Cache keys, oldest eviction candidate first.
    order: Vec<i64>,
    capacity: usize,
    hits: u64,
    misses: u64,
    generation: u64,
    cmd_tx: Sender<Command>,
    completed: Receiver<(u64, i64, DecodedFrame)>,
    pending: Vec<(u64, i64, FrameSlot)>,
    playback_slot: Option<Arc<Mutex<VecDeque<DecodedFrame>>>>,
}

impl PlaybackEngine {
    /// Opens the decoder for `path` on the platform seam.
    pub fn open(path: &Path) -> Result<Self, EngineError> {
        Ok(Self::new(open_decoder(path)?))
    }

    pub fn new(decoder: Box<dyn FrameDecoder>) -> Self {
        let (cmd_tx, completed) = spawn_worker(decoder);
        Self {
            cache: HashMap::new(),
            order: Vec::new(),
            capacity: CACHE_FRAMES,
            hits: 0,
            misses: 0,
            generation: 0,
            cmd_tx,
            completed,
            pending: Vec::new(),
            playback_slot: None,
        }
    }

    /// Hit statistics for the LRU cache (deterministic contract assertions
    /// and diagnostics).
    pub fn stats(&self) -> EngineStats {
        EngineStats {
            hits: self.hits,
            misses: self.misses,
        }
    }

    /// P0 prefetch pipeline (M1-3 slice 4): puts the worker into self-driving
    /// decode-ahead mode against the audio clock at `clock_us` (the shell
    /// passes the AudioClock's position handle). Returns the shared decoded-
    /// frame queue the render thread presents from.
    pub fn start_playback(
        &mut self,
        clock_us: Arc<AtomicI64>,
    ) -> Result<Arc<Mutex<VecDeque<DecodedFrame>>>, EngineError> {
        self.generation += 1; // preempt stale seek results
        let slot = Arc::new(Mutex::new(VecDeque::new()));
        self.cmd_tx
            .send(Command::StartPlayback {
                clock: clock_us,
                slot: slot.clone(),
            })
            .map_err(|_| EngineError::WorkerGone)?;
        self.playback_slot = Some(slot.clone());
        Ok(slot)
    }

    /// Latest decoded frame at-or-before `audio_us` from the playback queue.
    pub fn frame_at_or_before(&self, audio_us: i64) -> Option<DecodedFrame> {
        let queue = self.playback_slot.as_ref()?;
        let q = queue.lock().ok()?;
        // A/V sync (plan M1-2 gate): present the frame NEAREST the audio
        // position — |pts - audio| ≤ half a frame period when the decode
        // window spans the clock.
        q.iter()
            .min_by_key(|frame| (frame.pts_us - audio_us).abs())
            .cloned()
    }

    /// P0 path: exact cache hit returns `Exact`; otherwise the nearest
    /// cached frame is presented immediately (or, on a cold cache, the exact
    /// frame is awaited once to seed the cache) while the exact frame
    /// decodes on the worker.
    pub fn seek_and_render(&mut self, t_us: i64) -> Result<SeekOutcome, EngineError> {
        // Absorb completed worker results; stale generations are the P0
        // preemption semantics at result level.
        while let Ok((generation, done_t_us, frame)) = self.completed.try_recv() {
            if generation == self.generation {
                self.insert(done_t_us, frame);
            }
        }

        if self.cache.contains_key(&t_us) {
            self.hits += 1;
            self.touch(t_us);
            return Ok(SeekOutcome::Exact(
                self.cache.get(&t_us).expect("key checked above").clone(),
            ));
        }

        self.misses += 1;
        self.generation += 1;
        let generation = self.generation;
        let slot = Arc::new(Mutex::new(None));
        self.cmd_tx
            .send(Command::Seek {
                generation,
                t_us,
                slot: slot.clone(),
            })
            .map_err(|_| EngineError::WorkerGone)?;
        self.pending.push((generation, t_us, slot.clone()));

        // Presentation: nearest cached frame (any distance - scrubbing shows
        // the closest thing we have while the exact frame decodes).
        if let Some((_, frame)) = self.nearest_cached(t_us) {
            return Ok(SeekOutcome::Approximate {
                shown: frame.clone(),
                handle: FrameHandle { slot },
            });
        }

        // Cold cache: block once for the exact frame (single 33-38 ms MF
        // seek); it becomes both the presentation and the cache seed.
        loop {
            if let Some(result) = slot.lock().expect("frame slot lock").take() {
                let frame = result.map_err(EngineError::Decode)?;
                self.insert(t_us, frame.clone());
                return Ok(SeekOutcome::Exact(frame));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn nearest_cached(&self, t_us: i64) -> Option<(i64, &DecodedFrame)> {
        self.cache
            .iter()
            .min_by_key(|(key, _)| key.abs_diff(t_us))
            .map(|(key, frame)| (*key, frame))
    }

    fn insert(&mut self, t_us: i64, frame: DecodedFrame) {
        self.cache.insert(t_us, frame);
        self.order.push(t_us);
        while self.order.len() > self.capacity {
            let evicted = self.order.remove(0);
            self.cache.remove(&evicted);
        }
    }

    fn touch(&mut self, t_us: i64) {
        if let Some(pos) = self.order.iter().position(|key| *key == t_us) {
            self.order.remove(pos);
            self.order.push(t_us);
        }
    }

    /// Audio-clock presentation entry (plan §3 M1-2): the shell's render
    /// loop calls this once per vsync with the audio clock position.
    /// Returns the frame to present now (owned; the 3 MB copy is within
    /// budget for one frame per vsync).
    pub fn present_at(&mut self, t_us: i64) -> Result<DecodedFrame, EngineError> {
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        self.cmd_tx
            .send(Command::Present {
                t_us,
                reply: reply_tx,
            })
            .map_err(|_| EngineError::WorkerGone)?;
        let frame = reply_rx.recv().map_err(|_| EngineError::WorkerGone)?;
        // Cache by presentation timestamp so later scrubbing reuses it.
        self.insert(frame.pts_us, frame.clone());
        Ok(frame)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineStats {
    pub hits: u64,
    pub misses: u64,
}

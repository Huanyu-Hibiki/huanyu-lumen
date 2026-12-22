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

#[derive(Debug)]
enum Command {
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

/// Completed seeks: generation, requested time, decoded frame (owned copy).
fn spawn_worker(
    mut decoder: Box<dyn FrameDecoder>,
) -> (Sender<Command>, Receiver<(u64, i64, DecodedFrame)>) {
    use std::sync::mpsc;
    let (tx, cmd_rx) = mpsc::channel::<Command>();
    let (done_tx, done_rx) = mpsc::channel::<(u64, i64, DecodedFrame)>();
    let mut done_tx = done_tx;
    std::thread::spawn(move || {
        // Sequential decode position + retained data of the last decoded
        // frame (invariant after every reply: cursor_pts == last_frame pts).
        // The retention lets the audio-clock presentation return the last
        // frame at-or-before the clock (never a frame ahead of it).
        let mut cursor_pts: Option<i64> = None;
        let mut last_frame: Option<DecodedFrame> = None;
        // P0 prefetch pipeline (M1-3 slice 4): playback mode keeps a small
        // decoded buffer AHEAD of the audio clock so the render thread never
        // waits for a decode.
        let mut playback_clock: Option<Arc<AtomicI64>> = None;
        let mut playback_queue: Option<Arc<Mutex<VecDeque<DecodedFrame>>>> = None;
        loop {
            if let Some(clock) = playback_clock.clone() {
                let Some(queue) = playback_queue.clone() else {
                    return;
                };
                // Playback mode: drain commands non-blocking, decode ahead.
                loop {
                    match cmd_rx.try_recv() {
                        Ok(Command::StartPlayback { clock: c, slot: q }) => {
                            playback_clock = Some(c);
                            playback_queue = Some(q);
                            cursor_pts = None;
                            break;
                        }
                        Ok(Command::StopPlayback) => {
                            playback_clock = None;
                            playback_queue = None;
                            break;
                        }
                        Ok(command) => handle_command(
                            command,
                            &mut decoder,
                            &mut cursor_pts,
                            &mut last_frame,
                            &mut done_tx,
                        ),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                if playback_clock.is_none() {
                    continue;
                }
                let t = clock.load(std::sync::atomic::Ordering::Relaxed);
                match playback_step(&mut decoder, &mut cursor_pts, &queue, t) {
                    Ok(()) => {}
                    Err(e) => {
                        // Resilient playback: decode errors log and back off
                        // (AGENTS.md resilience pointer), never kill the loop.
                        eprintln!("[lumen-media] playback step: {e}");
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            } else {
                match cmd_rx.recv() {
                    Ok(Command::StartPlayback { clock: c, slot: q }) => {
                        playback_clock = Some(c);
                        playback_queue = Some(q);
                        cursor_pts = None;
                    }
                    Ok(command) => handle_command(
                        command,
                        &mut decoder,
                        &mut cursor_pts,
                        &mut last_frame,
                        &mut done_tx,
                    ),
                    Err(_) => return, // engine dropped
                }
            }
        }
        // cmd_tx dropped: engine is gone; worker exits, decoder drops.
    });
    (tx, done_rx)
}

/// Handles a seek/present command (idle mode).
fn handle_command(
    command: Command,
    decoder: &mut Box<dyn FrameDecoder>,
    cursor_pts: &mut Option<i64>,
    last_frame: &mut Option<DecodedFrame>,
    done_tx: &mut Sender<(u64, i64, DecodedFrame)>,
) {
    match command {
        Command::Seek {
            generation,
            t_us,
            slot,
        } => match decoder.seek_and_read(t_us) {
            Ok(frame) => {
                *cursor_pts = Some(frame.pts_us);
                *last_frame = Some(frame.clone());
                let _ = done_tx.send((generation, t_us, frame.clone()));
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(Ok(frame));
                }
            }
            Err(e) => {
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(Err(e));
                }
            }
        },
        Command::Present { t_us, reply } => {
            if let Ok(frame) = present_on_decoder(decoder, cursor_pts, last_frame, t_us) {
                let _ = reply.send(frame);
            }
        }
        Command::StartPlayback { .. } | Command::StopPlayback => {
            // Handled by the playback-mode loop above.
        }
    }
}

/// Decode-ahead budget: the worker keeps the decode position this far ahead
/// of the audio clock, then throttles (the render queue holds ~4 frames).
const PLAYBACK_LOOKAHEAD_US: i64 = 150_000;

/// One decode-ahead step against the audio clock (playback mode).
fn playback_step(
    decoder: &mut Box<dyn FrameDecoder>,
    cursor_pts: &mut Option<i64>,
    queue: &Arc<Mutex<VecDeque<DecodedFrame>>>,
    t_us: i64,
) -> Result<(), DecoderError> {
    const GOP_US: i64 = 1_000_000;
    let push = |queue: &Arc<Mutex<VecDeque<DecodedFrame>>>, frame: DecodedFrame| {
        if let Ok(mut q) = queue.lock() {
            q.push_back(frame);
            while q.len() > PLAYBACK_QUEUE_FRAMES {
                q.pop_front();
            }
        }
    };
    match *cursor_pts {
        None => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            push(queue, frame);
            Ok(())
        }
        // Backwards past one GOP: re-seek and reset the queue.
        Some(cur) if t_us < cur - GOP_US => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            if let Ok(mut q) = queue.lock() {
                q.clear();
            }
            push(queue, frame);
            Ok(())
        }
        // Decoded far enough ahead of the clock: throttle.
        Some(cur) if cur >= t_us + PLAYBACK_LOOKAHEAD_US => Ok(()),
        // At-or-behind: decode the next frame forward.
        Some(_) => {
            if let Some(frame) = decoder.read_sequential()? {
                *cursor_pts = Some(frame.pts_us);
                push(queue, frame);
            }
            Ok(())
        }
    }
}

/// Sequential-walk presentation policy (audio-clock entry): decode forward
/// when the clock is within one GOP of the decode position, otherwise
/// re-seek (backwards jumps and far-forward jumps). Bounded walk so a
/// stream ending mid-walk falls back to a seek.
fn present_on_decoder(
    decoder: &mut Box<dyn FrameDecoder>,
    cursor_pts: &mut Option<i64>,
    last_frame: &mut Option<DecodedFrame>,
    t_us: i64,
) -> Result<DecodedFrame, DecoderError> {
    const GOP_US: i64 = 1_000_000;
    const MAX_WALK_FRAMES: usize = 120;
    match *cursor_pts {
        None => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            *last_frame = Some(frame.clone());
            Ok(frame)
        }
        Some(cur) if t_us < cur || t_us - cur >= GOP_US => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            *last_frame = Some(frame.clone());
            Ok(frame)
        }
        Some(_) => {
            let mut delivered = last_frame.take();
            for _ in 0..MAX_WALK_FRAMES {
                match decoder.read_sequential()? {
                    Some(frame) => {
                        if frame.pts_us > t_us {
                            // Overshot the clock: present the retained
                            // (at-or-before clock) frame; the decode
                            // position stays at the overshoot frame.
                            let out = delivered.take().ok_or_else(|| {
                                DecoderError::Unsupported(
                                    "no at-or-before-clock frame in walk".into(),
                                )
                            })?;
                            *cursor_pts = Some(frame.pts_us);
                            *last_frame = Some(frame);
                            return Ok(out);
                        }
                        delivered = Some(frame);
                        if let Some(d) = &delivered {
                            *cursor_pts = Some(d.pts_us);
                        }
                    }
                    None => break, // EOS: fall through to a seek fallback
                }
            }
            // Walk budget exhausted with frames still at-or-before the
            // clock: present the latest one and re-sync the position.
            let out = delivered.take().ok_or_else(|| {
                DecoderError::Unsupported("walk exhausted without <=clock frame".into())
            })?;
            let resync = decoder.seek_and_read(out.pts_us)?;
            *cursor_pts = Some(resync.pts_us);
            *last_frame = Some(resync);
            Ok(out)
        }
    }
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

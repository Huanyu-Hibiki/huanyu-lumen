//! P0 playback engine (plan section 3): seek requests present the nearest
//! cached frame immediately (scrubbing latency well under 33 ms) while the
//! exact frame decodes on a worker thread and lands through a [`FrameHandle`].

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::AtomicI64;
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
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

/// LRU cache bound: eight 1080p frames at ~25 MB.
pub const CACHE_FRAMES: usize = 8;

/// Decoded-frame queue bound (P0 prefetch): ~198 ms window at 60 fps.
pub const PLAYBACK_QUEUE_FRAMES: usize = 12;

pub enum SeekOutcome {
    Exact(DecodedFrame),
    Approximate {
        shown: DecodedFrame,
        handle: FrameHandle,
    },
}

/// One-shot handle for the exact frame of an in-flight seek.
pub struct FrameHandle {
    rx: Mutex<Receiver<Result<DecodedFrame, DecoderError>>>,
}

impl FrameHandle {
    pub fn try_take(&self) -> Option<Result<DecodedFrame, DecoderError>> {
        self.rx.lock().ok()?.try_recv().ok()
    }

    /// Blocks until the worker delivers the frame or disconnects (never spins).
    pub fn take_blocking(&self) -> Result<DecodedFrame, DecoderError> {
        let rx = self
            .rx
            .lock()
            .map_err(|_| DecoderError::Unsupported("frame handle lock poisoned".into()))?;
        rx.recv()
            .map_err(|_| DecoderError::Unsupported("decoder worker stopped".into()))?
    }
}

pub(crate) enum Command {
    Seek {
        generation: u64,
        t_us: i64,
        reply: SyncSender<Result<DecodedFrame, DecoderError>>,
    },
    Present {
        t_us: i64,
        reply: SyncSender<Result<DecodedFrame, DecoderError>>,
    },
    StartPlayback {
        clock: Arc<AtomicI64>,
        slot: Arc<Mutex<VecDeque<Arc<DecodedFrame>>>>,
    },
    #[allow(dead_code)]
    StopPlayback,
}

/// LRU-bounded scrub engine over a platform [`FrameDecoder`] owned by the
/// decode worker.
pub struct PlaybackEngine {
    cache: HashMap<i64, DecodedFrame>,
    order: Vec<i64>,
    capacity: usize,
    hits: u64,
    misses: u64,
    generation: u64,
    cmd_tx: Sender<Command>,
    completed: Receiver<(u64, i64, DecodedFrame)>,
    playback_slot: Option<Arc<Mutex<VecDeque<Arc<DecodedFrame>>>>>,
}

impl PlaybackEngine {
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
            playback_slot: None,
        }
    }

    pub fn stats(&self) -> EngineStats {
        EngineStats {
            hits: self.hits,
            misses: self.misses,
        }
    }

    pub fn start_playback(
        &mut self,
        clock_us: Arc<AtomicI64>,
    ) -> Result<Arc<Mutex<VecDeque<Arc<DecodedFrame>>>>, EngineError> {
        self.generation += 1;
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

    /// Frame nearest `audio_us` from the prefetch queue (zero 3.1 MB copy).
    pub fn frame_at_or_before(&self, audio_us: i64) -> Option<Arc<DecodedFrame>> {
        let queue = self.playback_slot.as_ref()?;
        let q = queue.lock().ok()?;
        q.iter()
            .min_by_key(|frame| (frame.pts_us - audio_us).abs())
            .cloned()
    }

    pub fn seek_and_render(&mut self, t_us: i64) -> Result<SeekOutcome, EngineError> {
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
        let (reply_tx, reply_rx) = sync_channel(1);
        self.cmd_tx
            .send(Command::Seek {
                generation,
                t_us,
                reply: reply_tx,
            })
            .map_err(|_| EngineError::WorkerGone)?;

        if let Some((_, frame)) = self.nearest_cached(t_us) {
            return Ok(SeekOutcome::Approximate {
                shown: frame.clone(),
                handle: FrameHandle {
                    rx: Mutex::new(reply_rx),
                },
            });
        }

        let frame = reply_rx
            .recv()
            .map_err(|_| EngineError::WorkerGone)?
            .map_err(EngineError::Decode)?;
        self.insert(t_us, frame.clone());
        Ok(SeekOutcome::Exact(frame))
    }

    fn nearest_cached(&self, t_us: i64) -> Option<(i64, &DecodedFrame)> {
        self.cache
            .iter()
            .min_by_key(|(key, _)| key.abs_diff(t_us))
            .map(|(key, frame)| (*key, frame))
    }

    fn insert(&mut self, t_us: i64, frame: DecodedFrame) {
        self.cache.insert(t_us, frame);
        if let Some(pos) = self.order.iter().position(|key| *key == t_us) {
            self.order.remove(pos);
        }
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

    pub fn present_at(&mut self, t_us: i64) -> Result<DecodedFrame, EngineError> {
        let (reply_tx, reply_rx) = sync_channel(1);
        self.cmd_tx
            .send(Command::Present {
                t_us,
                reply: reply_tx,
            })
            .map_err(|_| EngineError::WorkerGone)?;
        let frame = reply_rx
            .recv()
            .map_err(|_| EngineError::WorkerGone)?
            .map_err(EngineError::Decode)?;
        self.insert(frame.pts_us, frame.clone());
        Ok(frame)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineStats {
    pub hits: u64,
    pub misses: u64,
}

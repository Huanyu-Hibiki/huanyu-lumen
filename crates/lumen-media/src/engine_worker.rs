//! Decode worker for the playback engine: command handling, the P0
//! playback decode-ahead step, and the sequential-walk presentation policy.

use std::collections::VecDeque;
use std::sync::atomic::AtomicI64;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::decoder::{DecodedFrame, DecoderError, FrameDecoder};
use crate::engine::{Command, PLAYBACK_QUEUE_FRAMES};

type PlaybackQueue = Arc<Mutex<VecDeque<Arc<DecodedFrame>>>>;

pub(crate) fn spawn_worker(
    mut decoder: Box<dyn FrameDecoder>,
) -> (Sender<Command>, Receiver<(u64, i64, DecodedFrame)>) {
    use std::sync::mpsc;
    let (tx, cmd_rx) = mpsc::channel::<Command>();
    let (done_tx, done_rx) = mpsc::channel::<(u64, i64, DecodedFrame)>();
    let mut done_tx = done_tx;
    std::thread::spawn(move || {
        #[cfg(windows)]
        let _ = crate::mf::ensure_com();
        let mut cursor_pts: Option<i64> = None;
        let mut last_clock_us: Option<i64> = None;
        let mut last_frame: Option<DecodedFrame> = None;
        let mut playback_clock: Option<Arc<AtomicI64>> = None;
        let mut playback_queue: Option<PlaybackQueue> = None;
        loop {
            if playback_clock.is_some() {
                loop {
                    match cmd_rx.try_recv() {
                        Ok(Command::StartPlayback { clock: c, slot: q }) => {
                            playback_clock = Some(c);
                            playback_queue = Some(q);
                            cursor_pts = None;
                            last_clock_us = None;
                            break;
                        }
                        Ok(Command::StopPlayback) => {
                            playback_clock = None;
                            playback_queue = None;
                            last_clock_us = None;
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
                // Re-read after draining commands so a fresh StartPlayback takes effect now.
                let (Some(clock), Some(queue)) = (playback_clock.clone(), playback_queue.clone())
                else {
                    continue;
                };
                let t = clock.load(std::sync::atomic::Ordering::Relaxed);
                match playback_step(&mut decoder, &mut cursor_pts, &mut last_clock_us, &queue, t) {
                    Ok(()) => {}
                    Err(e) => {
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
                        last_clock_us = None;
                    }
                    Ok(command) => handle_command(
                        command,
                        &mut decoder,
                        &mut cursor_pts,
                        &mut last_frame,
                        &mut done_tx,
                    ),
                    Err(_) => return,
                }
            }
        }
    });
    (tx, done_rx)
}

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
            reply,
        } => match decoder.seek_and_read(t_us) {
            Ok(frame) => {
                *cursor_pts = Some(frame.pts_us);
                *last_frame = Some(frame.clone());
                let _ = done_tx.send((generation, t_us, frame.clone()));
                let _ = reply.send(Ok(frame));
            }
            Err(e) => {
                let _ = reply.send(Err(e));
            }
        },
        Command::Present { t_us, reply } => {
            let res = present_on_decoder(decoder, cursor_pts, last_frame, t_us);
            let _ = reply.send(res);
        }
        Command::StartPlayback { .. } | Command::StopPlayback => {}
    }
}

/// Decode-ahead budget ahead of the audio clock.
const PLAYBACK_LOOKAHEAD_US: i64 = 150_000;

/// One decode-ahead step against the audio clock (playback mode).
/// Re-seeks immediately whenever the clock moves backwards OR jumps forward
/// past one GOP (handles both scrub/seek back and long forward skips).
fn playback_step(
    decoder: &mut Box<dyn FrameDecoder>,
    cursor_pts: &mut Option<i64>,
    last_clock_us: &mut Option<i64>,
    queue: &PlaybackQueue,
    t_us: i64,
) -> Result<(), DecoderError> {
    const GOP_US: i64 = 1_000_000;
    let push = |queue: &PlaybackQueue, frame: DecodedFrame| {
        if let Ok(mut q) = queue.lock() {
            q.push_back(Arc::new(frame));
            while q.len() > PLAYBACK_QUEUE_FRAMES {
                q.pop_front();
            }
        }
    };
    let moved_backwards = last_clock_us.is_some_and(|prev| t_us < prev);
    *last_clock_us = Some(t_us);
    match *cursor_pts {
        None => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            push(queue, frame);
            Ok(())
        }
        Some(cur) if moved_backwards || t_us > cur + GOP_US => {
            let frame = decoder.seek_and_read(t_us)?;
            *cursor_pts = Some(frame.pts_us);
            if let Ok(mut q) = queue.lock() {
                q.clear();
            }
            push(queue, frame);
            Ok(())
        }
        Some(cur) if cur >= t_us + PLAYBACK_LOOKAHEAD_US => Ok(()),
        Some(_) => {
            if let Some(frame) = decoder.read_sequential()? {
                *cursor_pts = Some(frame.pts_us);
                push(queue, frame);
            }
            Ok(())
        }
    }
}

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
                    None => break,
                }
            }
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

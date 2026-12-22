//! Decode worker for the playback engine: command handling, the P0
//! playback decode-ahead step, and the sequential-walk presentation policy.
//! Split from engine.rs to honour the 400-line guardrail hint; the worker
//! reaches engine internals through explicit parameters only.

use std::collections::VecDeque;
use std::sync::atomic::AtomicI64;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::decoder::{DecodedFrame, DecoderError, FrameDecoder};
use crate::engine::{Command, PLAYBACK_QUEUE_FRAMES};

/// Completed seeks: generation, requested time, decoded frame (owned copy).
pub(crate) fn spawn_worker(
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

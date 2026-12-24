//! Process-wide lock serialising every `manifest.json` read-modify-write and
//! every verification pass.
//!
//! Idle OCR (`persist_semantic`), ASR (`persist_transcript`) and project opens
//! run on different threads after a recording stops. `persist_context_file` is a
//! read → modify → write sequence on the manifest, and it updates the hashed
//! file *before* the manifest; without serialisation an interleaved persist
//! drops one SHA-256 entry (package becomes unopenable with `HashMismatch`) and
//! a concurrent `open_and_verify` observes the half-written state.
//! `std::sync` only — `lumen-ir` stays free of OS / async dependencies.

use std::sync::{Mutex, MutexGuard, PoisonError};

static MANIFEST_LOCK: Mutex<()> = Mutex::new(());

/// Acquires the package integrity lock. A poisoned lock is recovered: the
/// critical sections only touch on-disk state, never in-memory invariants.
pub(crate) fn lock_package_integrity() -> MutexGuard<'static, ()> {
    MANIFEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

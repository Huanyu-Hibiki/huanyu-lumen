//! QPC clocking (architecture §8: 单调时钟与崩溃安全). The boot-time origin is
//! locked once per process; a recording session takes its own origin so every
//! telemetry `t_us` is relative to the recording start, not process start.

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// Raw QPC ticks of a recording start; `since_us` projects them to µs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QpcOrigin {
    ticks: i64,
}

/// Monotonic µs clock over `QueryPerformanceCounter`.
#[derive(Debug, Clone, Copy)]
pub struct QpcClock {
    ticks_per_us: f64,
}

impl QpcClock {
    /// QPC is available and monotonic on every supported Windows build; a
    /// failure here is an OS-level impossibility, hence the panic.
    pub fn new() -> Self {
        let mut freq = 0_i64;
        // SAFETY: frequency syscall, no pointer arguments.
        unsafe { QueryPerformanceFrequency(&mut freq) }
            .expect("QueryPerformanceFrequency cannot fail on supported Windows builds");
        if freq <= 0 {
            panic!("QPC frequency is not positive");
        }
        QpcClock {
            ticks_per_us: freq as f64 / 1_000_000.0,
        }
    }

    /// Absolute monotonic microseconds (process-wide, boot-relative).
    pub fn now_us(&self) -> i64 {
        let mut ticks = 0_i64;
        // SAFETY: counter syscall, no pointer arguments.
        unsafe { QueryPerformanceCounter(&mut ticks) }
            .expect("QueryPerformanceCounter cannot fail");
        (ticks as f64 / self.ticks_per_us).round() as i64
    }

    /// Locks the origin of a recording session.
    pub fn recording_origin(&self) -> QpcOrigin {
        QpcOrigin {
            ticks: self.raw_ticks(),
        }
    }

    /// Recording-relative microseconds since `origin`; the value every
    /// telemetry event carries as `t_us`. Monotonic for a fixed origin.
    pub fn since_us(&self, origin: &QpcOrigin) -> i64 {
        ((self.raw_ticks() - origin.ticks) as f64 / self.ticks_per_us).round() as i64
    }

    fn raw_ticks(&self) -> i64 {
        let mut ticks = 0_i64;
        unsafe { QueryPerformanceCounter(&mut ticks) }
            .expect("QueryPerformanceCounter cannot fail");
        ticks
    }
}

impl Default for QpcClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qpc_frequency_is_sane() {
        let clock = QpcClock::new();
        let a = clock.now_us();
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(clock.now_us() > a);
    }
}

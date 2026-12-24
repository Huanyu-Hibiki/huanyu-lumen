//! Monotonic recording clock (architecture §8: 单调时钟与崩溃安全).
//! - Windows: `QueryPerformanceCounter`.
//! - macOS: `mach_continuous_time()` + `mach_timebase_info` (shared with
//!   ScreenCaptureKit and NSEvent Objective-C callbacks).
//! - Other targets: `std::time::Instant` fallback.

/// Raw monotonic tick origin of a recording start; `since_us` projects to µs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QpcOrigin {
    #[cfg(windows)]
    ticks: i64,
    #[cfg(target_os = "macos")]
    ticks: u64,
    #[cfg(not(any(windows, target_os = "macos")))]
    instant: std::time::Instant,
}

/// Monotonic µs clock keeping the historic `QpcClock` name across platforms.
#[derive(Debug, Clone, Copy)]
pub struct QpcClock {
    #[cfg(windows)]
    ticks_per_us: f64,
    #[cfg(target_os = "macos")]
    numer: u32,
    #[cfg(target_os = "macos")]
    denom: u32,
    #[cfg(not(any(windows, target_os = "macos")))]
    boot: std::time::Instant,
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mach_continuous_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
}

impl QpcClock {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Performance::QueryPerformanceFrequency;
            let mut freq = 0_i64;
            // SAFETY: frequency syscall, no pointer arguments.
            unsafe { QueryPerformanceFrequency(&mut freq) }
                .expect("QueryPerformanceFrequency cannot fail on supported Windows builds");
            if freq <= 0 {
                panic!("QPC frequency is not positive");
            }
            Self {
                ticks_per_us: freq as f64 / 1_000_000.0,
            }
        }
        #[cfg(target_os = "macos")]
        {
            let mut info = MachTimebaseInfo { numer: 1, denom: 1 };
            // SAFETY: `info` is a valid stack pointer.
            let rc = unsafe { mach_timebase_info(&mut info) };
            if rc != 0 || info.denom == 0 {
                panic!("mach_timebase_info failed: rc={rc}, denom={}", info.denom);
            }
            Self {
                numer: info.numer,
                denom: info.denom,
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Self {
                boot: std::time::Instant::now(),
            }
        }
    }

    /// Absolute monotonic microseconds (process-wide, boot-relative).
    pub fn now_us(&self) -> i64 {
        #[cfg(windows)]
        {
            (self.raw_ticks() as f64 / self.ticks_per_us).round() as i64
        }
        #[cfg(target_os = "macos")]
        {
            let ticks = unsafe { mach_continuous_time() };
            let ns = (u128::from(ticks) * u128::from(self.numer)) / u128::from(self.denom);
            (ns / 1_000) as i64
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            self.boot.elapsed().as_micros() as i64
        }
    }

    /// Locks the origin of a recording session.
    pub fn recording_origin(&self) -> QpcOrigin {
        #[cfg(windows)]
        {
            QpcOrigin {
                ticks: self.raw_ticks(),
            }
        }
        #[cfg(target_os = "macos")]
        {
            QpcOrigin {
                ticks: unsafe { mach_continuous_time() },
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            QpcOrigin {
                instant: std::time::Instant::now(),
            }
        }
    }

    /// Recording-relative microseconds since `origin`; the value every
    /// telemetry event carries as `t_us`. Monotonic for a fixed origin.
    pub fn since_us(&self, origin: &QpcOrigin) -> i64 {
        #[cfg(windows)]
        {
            ((self.raw_ticks() - origin.ticks) as f64 / self.ticks_per_us).round() as i64
        }
        #[cfg(target_os = "macos")]
        {
            self.ticks_since_us(origin, unsafe { mach_continuous_time() })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            origin.instant.elapsed().as_micros() as i64
        }
    }

    /// Converts a raw `mach_continuous_time()` tick captured inside an ObjC
    /// callback into recording-relative microseconds.
    #[cfg(target_os = "macos")]
    pub fn ticks_since_us(&self, origin: &QpcOrigin, raw_ticks: u64) -> i64 {
        let delta = i128::from(raw_ticks) - i128::from(origin.ticks);
        let denom = i128::from(self.denom) * 1_000;
        ((delta * i128::from(self.numer)) / denom) as i64
    }

    #[cfg(windows)]
    fn raw_ticks(&self) -> i64 {
        use windows::Win32::System::Performance::QueryPerformanceCounter;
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
    fn monotonic_clock_frequency_is_sane() {
        let clock = QpcClock::new();
        let a = clock.now_us();
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(clock.now_us() > a);
    }
}

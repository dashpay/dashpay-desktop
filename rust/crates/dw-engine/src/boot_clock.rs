//! The device's boot clock: Linux and Android `CLOCK_BOOTTIME`, Darwin
//! `CLOCK_MONOTONIC`. Both count sleep, which [`std::time::Instant`] does not
//! there, and nobody can set them, as they can the wall clock.

/// Milliseconds since the device started, asleep or awake.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
pub fn since_boot_ms() -> std::io::Result<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(target_vendor = "apple")]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid out-pointer for the call.
    if unsafe { libc::clock_gettime(CLOCK, &mut ts) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(u64::try_from(ts.tv_sec).unwrap_or(0) * 1000
        + u64::try_from(ts.tv_nsec).unwrap_or(0) / 1_000_000)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
pub fn since_boot_ms() -> std::io::Result<u64> {
    Err(std::io::Error::other("no boot clock on this platform"))
}

/// A reading to measure a span of this process with, sleep included: the boot
/// clock, or on Windows `Instant`, whose performance counter counts sleep.
/// `None` when it can't be read.
pub(crate) fn reading() -> Option<std::time::Duration> {
    #[cfg(windows)]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        Some(START.get_or_init(std::time::Instant::now).elapsed())
    }
    #[cfg(not(windows))]
    {
        let since_boot = since_boot_ms();
        if let Err(error) = &since_boot {
            tracing::warn!(%error, "the boot clock is not readable");
        }
        since_boot.ok().map(std::time::Duration::from_millis)
    }
}

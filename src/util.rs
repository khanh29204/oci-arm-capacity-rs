//! Small helpers shared by every module: env reading, time, sleeping.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default().trim().to_string()
}

pub fn env_u64(k: &str, default: u64) -> u64 {
    env(k).parse().unwrap_or(default)
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

pub fn fatal(msg: impl std::fmt::Display) -> ! {
    error!("Invalid configuration", error = msg);
    std::process::exit(1);
}

pub async fn sleep(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

/// Exponential backoff for 429: base * 2^streak, capped at max, never shorter than Retry-After.
pub fn backoff(base: u64, max: u64, streak: u32, retry_after: Option<u64>) -> u64 {
    base.saturating_mul(1u64 << streak.min(20)).min(max).max(retry_after.unwrap_or(0))
}

/// Up to +10% random-ish jitter so many containers don't hit OCI in lockstep.
pub fn jitter(secs: u64) -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().subsec_nanos() as u64;
    secs + nanos % (secs / 10 + 1)
}

pub fn human(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m} phút"),
        (0, _) => format!("{h} giờ {m} phút"),
        _ => format!("{d} ngày {h} giờ {m} phút"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_caps_and_respects_retry_after() {
        assert_eq!(backoff(60, 3600, 0, None), 60);
        assert_eq!(backoff(60, 3600, 3, None), 480);
        assert_eq!(backoff(60, 3600, 10, None), 3600);
        assert_eq!(backoff(60, 3600, 0, Some(300)), 300);
    }

    #[test]
    fn human_formats() {
        assert_eq!(human(59), "0 phút");
        assert_eq!(human(3660), "1 giờ 1 phút");
        assert_eq!(human(90000), "1 ngày 1 giờ 0 phút");
    }
}

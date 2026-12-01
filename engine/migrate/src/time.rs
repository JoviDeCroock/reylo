//! A migration's time, `YYYYMMDDHHMMSS` in UTC, to and from seconds since the epoch.

//!
//! Also the run's clock. A WebAssembly build has no clock of its own (`std::time` panics there), so
//! its host gives the time, as milliseconds since the epoch, through the import `reylo_now_ms`.

#[cfg(not(target_family = "wasm"))]
pub(crate) fn now_ms() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

#[cfg(target_family = "wasm")]
pub(crate) fn now_ms() -> f64 {
    #[link(wasm_import_module = "reylo")]
    extern "C" {
        fn reylo_now_ms() -> f64;
    }
    // SAFETY: the host's clock takes nothing and returns a number.
    unsafe { reylo_now_ms() }
}

pub fn now_seconds() -> i64 {
    (now_ms() / 1000.0) as i64
}

/// A point on the run's clock, for how long something took or has waited, as `std::time::Instant`
/// measures it where there is one.
#[derive(Clone, Copy)]
pub(crate) struct Instant(f64);

impl Instant {
    pub(crate) fn now() -> Instant {
        Instant(now_ms())
    }
    pub(crate) fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(((now_ms() - self.0) / 1000.0).max(0.0))
    }
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn stamp(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The seconds of a `YYYYMMDDHHMMSS` time.
pub fn seconds(stamp: &str) -> Option<i64> {
    if stamp.len() != 14 || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| stamp[a..b].parse::<i64>().ok();
    Some(days_from_civil(n(0, 4)?, n(4, 6)?, n(6, 8)?) * 86400 + n(8, 10)? * 3600 + n(10, 12)? * 60 + n(12, 14)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        assert_eq!(stamp(0), "19700101000000");
        assert_eq!(seconds("20261030153000").map(stamp).as_deref(), Some("20261030153000"));
        assert_eq!(seconds("20240229235959").map(|s| stamp(s + 1)).as_deref(), Some("20240301000000"));
        assert_eq!(seconds("2026"), None);
    }
}

/// The local time of day, as HH:MM:SS, for a line a watch prints: from `date` where there is one,
/// since std has no time zones, and else in UTC, so labelled.
pub fn clock() -> String {
    if let Ok(out) = std::process::Command::new("date").arg("+%H:%M:%S").output() {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && text.len() == 8 {
            return text;
        }
    }
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02} UTC", s / 3600, (s / 60) % 60, s % 60)
}

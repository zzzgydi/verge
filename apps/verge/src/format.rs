//! 数值与时间的小格式化函数，供各页面和状态栏共用。

use crate::i18n::{self, Lang};

/// 字节速率：`123 B/s`、`1.2 KB/s`、`3.4 MB/s`。
pub fn rate(bytes_per_second: u64) -> String {
    format!("{}/s", bytes(bytes_per_second))
}

/// 字节量：`123 B`、`1.2 KB`、`3.4 MB`。
pub fn bytes(value: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let value = value as f64;
    if value >= GIB {
        format!("{:.1} GB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KB", value / KIB)
    } else {
        format!("{} B", value as u64)
    }
}

/// Update interval in the selected locale.
pub fn interval(lang: Lang, seconds: u64) -> String {
    let (value, unit) = if seconds.is_multiple_of(3600) {
        (seconds / 3600, "hours")
    } else if seconds.is_multiple_of(60) {
        (seconds / 60, "minutes")
    } else {
        (seconds, "seconds")
    };
    let key = match (unit, value == 1) {
        ("hours", true) => "profile.interval.hours_one",
        ("hours", false) => "profile.interval.hours",
        ("minutes", true) => "profile.interval.minutes_one",
        ("minutes", false) => "profile.interval.minutes",
        ("seconds", true) => "profile.interval.seconds_one",
        _ => "profile.interval.seconds",
    };
    i18n::fmt(lang, key, &[("count", &value.to_string())])
}

/// Profile update time in the user's local timezone; absent dates stay explicit.
pub fn updated_at(lang: Lang, timestamp: i64) -> String {
    if timestamp <= 0 {
        return crate::i18n::tr(lang, "profiles.never_updated").into();
    }
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

pub fn provider_updated_at(lang: Lang, value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| updated_at(lang, time.timestamp()))
        .unwrap_or_else(|| crate::i18n::tr(lang, "profiles.never_updated").into())
}

/// Compact duration string (`<1s`, `18s`, `4m 12s`, `2h 5m`, `1d 3h`).
pub fn duration_compact(seconds: i64) -> String {
    if seconds <= 0 {
        return "<1s".into();
    }
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let secs = seconds % 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

pub fn elapsed_between(start_rfc3339: &str, end_unix_secs: i64) -> Option<String> {
    let start = chrono::DateTime::parse_from_rfc3339(start_rfc3339).ok()?;
    Some(duration_compact(end_unix_secs.saturating_sub(start.timestamp())))
}

pub fn elapsed_since(start_rfc3339: &str) -> Option<String> {
    elapsed_between(start_rfc3339, chrono::Utc::now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rates_and_bytes() {
        assert_eq!(rate(0), "0 B/s");
        assert_eq!(rate(512), "512 B/s");
        assert_eq!(rate(2048), "2.0 KB/s");
        assert_eq!(bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(bytes(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn formats_update_intervals() {
        assert_eq!(interval(Lang::ZhCn, 3600), "每 1 小时");
        assert_eq!(interval(Lang::ZhCn, 300), "每 5 分钟");
        assert_eq!(interval(Lang::ZhCn, 45), "每 45 秒");
        assert_eq!(interval(Lang::En, 3600), "every hour");
        assert_eq!(interval(Lang::En, 7200), "every 2 hours");
        assert_eq!(interval(Lang::En, 300), "every 5 minutes");
        assert_eq!(interval(Lang::En, 60), "every minute");
        assert_eq!(interval(Lang::En, 45), "every 45 seconds");
        assert_eq!(interval(Lang::En, 1), "every second");
    }

    #[test]
    fn formats_compact_durations() {
        assert_eq!(duration_compact(0), "<1s");
        assert_eq!(duration_compact(42), "42s");
        assert_eq!(duration_compact(135), "2m 15s");
        assert_eq!(duration_compact(3_665), "1h 1m");
        assert_eq!(duration_compact(93_600), "1d 2h");
        assert_eq!(
            elapsed_between("2026-08-29T12:00:00Z", 1_788_004_935),
            Some("2m 15s".into())
        );
    }
}

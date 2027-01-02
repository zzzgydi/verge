//! 数值与时间的小格式化函数，供各页面和状态栏共用。

use std::net::IpAddr;

use crate::domain::RuntimeSettings;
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
    Some(duration_compact(
        end_unix_secs.saturating_sub(start.timestamp()),
    ))
}

pub fn elapsed_since(start_rfc3339: &str) -> Option<String> {
    elapsed_between(start_rfc3339, chrono::Utc::now().timestamp())
}

/// 规范化用于本机终端代理环境变量的主机地址：
/// - 空白回退为 `127.0.0.1`；
/// - 通配监听地址 `0.0.0.0` / `::` 归一为 `127.0.0.1` / `[::1]`；
/// - IPv6 地址（含 `:`）自动包裹方括号 `[...]`（避免重复包裹）。
fn normalize_proxy_env_host(host: &str) -> String {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(trimmed);
    if unbracketed.is_empty() {
        return "127.0.0.1".into();
    }
    if let Ok(ip) = unbracketed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) if v4.is_unspecified() => "127.0.0.1".into(),
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) if v6.is_unspecified() => "[::1]".into(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
    }
    if unbracketed.contains(':') {
        format!("[{unbracketed}]")
    } else {
        unbracketed.to_owned()
    }
}

/// Exercise the POSIX format on every test host, including Windows.
#[cfg(test)]
fn proxy_env_command(
    host: &str,
    http_port: Option<u16>,
    socks_port: Option<u16>,
) -> Option<String> {
    let http = http_port.filter(|&port| port > 0).map(|port| (host, port));
    let socks = socks_port.filter(|&port| port > 0).map(|port| (host, port));
    proxy_env_command_from_endpoints(http, socks, ProxyEnvShell::Posix)
}

#[derive(Clone, Copy)]
enum ProxyEnvShell {
    Posix,
    PowerShell,
}

fn proxy_env_command_from_endpoints(
    http: Option<(&str, u16)>,
    socks: Option<(&str, u16)>,
    shell: ProxyEnvShell,
) -> Option<String> {
    let mut parts = Vec::with_capacity(3);
    let mut add = |name: &str, scheme: &str, host: &str, port: u16| {
        parts.push(match shell {
            ProxyEnvShell::Posix => format!("{name}={scheme}://{host}:{port}"),
            ProxyEnvShell::PowerShell => {
                let host = host.replace('\'', "''");
                format!("$env:{name}='{scheme}://{host}:{port}'")
            }
        });
    };
    if let Some((host, port)) = http.filter(|(_, port)| *port > 0) {
        let host = normalize_proxy_env_host(host);
        add("https_proxy", "http", &host, port);
        add("http_proxy", "http", &host, port);
    }
    if let Some((host, port)) = socks.filter(|(_, port)| *port > 0) {
        let host = normalize_proxy_env_host(host);
        add("all_proxy", "socks5", &host, port);
    }
    if parts.is_empty() {
        return None;
    }
    Some(match shell {
        ProxyEnvShell::Posix => format!("export {}", parts.join(" ")),
        ProxyEnvShell::PowerShell => parts.join("; "),
    })
}

/// The tray and unmodified clicks always use the same local shell.
pub fn proxy_env_command_for_runtime(runtime: &RuntimeSettings) -> Option<String> {
    proxy_env_command_for_click(runtime, false)
}

/// Shift-click preserves access to the POSIX command for Git Bash and WSL.
pub fn proxy_env_command_for_click(runtime: &RuntimeSettings, shift: bool) -> Option<String> {
    let shell = if cfg!(windows) && !shift {
        ProxyEnvShell::PowerShell
    } else {
        ProxyEnvShell::Posix
    };
    let http = &runtime.system_proxy_endpoint;
    let socks = runtime.system_proxy_socks_endpoint.as_ref();
    proxy_env_command_from_endpoints(
        Some((http.host.as_str(), http.port)),
        socks.map(|ep| (ep.host.as_str(), ep.port)),
        shell,
    )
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

    #[test]
    fn formats_proxy_env_for_mixed_and_split_ports() {
        assert_eq!(
            proxy_env_command("127.0.0.1", Some(7897), Some(7897)).as_deref(),
            Some(
                "export https_proxy=http://127.0.0.1:7897 http_proxy=http://127.0.0.1:7897 all_proxy=socks5://127.0.0.1:7897"
            )
        );
        assert_eq!(
            proxy_env_command("127.0.0.1", Some(7890), Some(7891)).as_deref(),
            Some(
                "export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890 all_proxy=socks5://127.0.0.1:7891"
            )
        );
        assert_eq!(
            proxy_env_command("127.0.0.1", Some(7890), None).as_deref(),
            Some("export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890")
        );
        assert_eq!(
            proxy_env_command("127.0.0.1", Some(7890), Some(0)).as_deref(),
            Some("export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890")
        );
        assert_eq!(
            proxy_env_command("127.0.0.1", None, Some(7891)).as_deref(),
            Some("export all_proxy=socks5://127.0.0.1:7891")
        );
        assert_eq!(
            proxy_env_command("127.0.0.1", Some(0), Some(7891)).as_deref(),
            Some("export all_proxy=socks5://127.0.0.1:7891")
        );
    }

    #[test]
    fn normalizes_wildcard_ipv6_and_missing_proxy_env_ports() {
        assert_eq!(
            proxy_env_command("0.0.0.0", Some(7897), Some(7897)).as_deref(),
            Some(
                "export https_proxy=http://127.0.0.1:7897 http_proxy=http://127.0.0.1:7897 all_proxy=socks5://127.0.0.1:7897"
            )
        );
        assert_eq!(
            proxy_env_command("::", Some(7897), Some(7897)).as_deref(),
            Some(
                "export https_proxy=http://[::1]:7897 http_proxy=http://[::1]:7897 all_proxy=socks5://[::1]:7897"
            )
        );
        assert_eq!(
            proxy_env_command("[::]", Some(7897), None).as_deref(),
            Some("export https_proxy=http://[::1]:7897 http_proxy=http://[::1]:7897")
        );
        assert_eq!(
            proxy_env_command("::1", Some(7897), Some(7897)).as_deref(),
            Some(
                "export https_proxy=http://[::1]:7897 http_proxy=http://[::1]:7897 all_proxy=socks5://[::1]:7897"
            )
        );
        assert_eq!(
            proxy_env_command("[::1]", Some(7897), None).as_deref(),
            Some("export https_proxy=http://[::1]:7897 http_proxy=http://[::1]:7897")
        );
        assert_eq!(
            proxy_env_command("fe80::1", Some(7897), Some(7898)).as_deref(),
            Some(
                "export https_proxy=http://[fe80::1]:7897 http_proxy=http://[fe80::1]:7897 all_proxy=socks5://[fe80::1]:7898"
            )
        );
        assert_eq!(
            proxy_env_command("   ", Some(7897), None).as_deref(),
            Some("export https_proxy=http://127.0.0.1:7897 http_proxy=http://127.0.0.1:7897")
        );
        assert_eq!(proxy_env_command("127.0.0.1", None, None), None);
        assert_eq!(proxy_env_command("127.0.0.1", Some(0), None), None);
        assert_eq!(proxy_env_command("127.0.0.1", Some(0), Some(0)), None);
    }

    #[test]
    fn formats_powershell_proxy_env_for_mixed_split_and_disabled_ports() {
        let command =
            |http, socks| proxy_env_command_from_endpoints(http, socks, ProxyEnvShell::PowerShell);
        let mixed = Some(("0.0.0.0", 7890));
        let socks = Some(("[::1]", 7891));
        let off = Some(("127.0.0.1", 0));
        assert_eq!(
            command(mixed, mixed).as_deref(),
            Some(
                "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'; $env:all_proxy='socks5://127.0.0.1:7890'"
            )
        );
        assert_eq!(
            command(mixed, socks).as_deref(),
            Some(
                "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'; $env:all_proxy='socks5://[::1]:7891'"
            )
        );
        assert_eq!(
            command(mixed, None).as_deref(),
            Some(
                "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'"
            )
        );
        assert_eq!(
            command(off, Some(("::", 7891))).as_deref(),
            Some("$env:all_proxy='socks5://[::1]:7891'")
        );
        assert_eq!(command(off, off), None);
        assert_eq!(command(None, None), None);
    }

    #[test]
    fn formats_proxy_env_from_runtime_settings() {
        let runtime = RuntimeSettings {
            system_proxy_services: vec!["Wi-Fi".into()],
            system_proxy_endpoint: crate::domain::ProxyEndpoint {
                host: "0.0.0.0".into(),
                port: 7890,
            },
            system_proxy_socks_endpoint: Some(crate::domain::ProxyEndpoint {
                host: "::1".into(),
                port: 7891,
            }),
            system_proxy_unified: false,
        };
        let posix = "export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890 all_proxy=socks5://[::1]:7891";
        let powershell = "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'; $env:all_proxy='socks5://[::1]:7891'";
        assert_eq!(
            proxy_env_command_for_runtime(&runtime).as_deref(),
            Some(if cfg!(windows) { powershell } else { posix })
        );
        assert_eq!(
            proxy_env_command_for_click(&runtime, true).as_deref(),
            Some(posix)
        );

        let disabled = RuntimeSettings {
            system_proxy_services: Vec::new(),
            system_proxy_endpoint: crate::domain::ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 0,
            },
            system_proxy_socks_endpoint: None,
            system_proxy_unified: false,
        };
        assert_eq!(proxy_env_command_for_runtime(&disabled), None);
    }
}

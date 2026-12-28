use std::{
    borrow::Cow,
    collections::HashSet,
    ffi::OsStr,
    fs,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::{TapRuleset, client::TapClient},
};

pub use crate::tap::sidecar::{
    MOCK_DIRNAME, tap_config_dir, tap_config_mock_dir, tap_config_rules_path, tap_runtime_dir,
};

pub const RULES_FILENAME: &str = "rules.json";
const MAX_RULE_GROUP_SOURCE_BYTES: usize = 32_000;
const MAX_MOCK_MIRROR_DEPTH: usize = 32;

pub fn rules_file_path(tap_dir: &Path) -> PathBuf {
    tap_dir.join(RULES_FILENAME)
}

pub fn validate_ruleset(ruleset: &TapRuleset) -> Result<(), AppError> {
    normalize_and_validate_offline_ruleset(ruleset).map(|_| ())
}

/// Validate and normalize a ruleset for offline persistence so `rules.json` matches
/// `verge-tapd`'s `compileRules` constraints and cannot block the next sidecar startup.
pub fn normalize_and_validate_offline_ruleset(
    ruleset: &TapRuleset,
) -> Result<TapRuleset, AppError> {
    let mut normalized = ruleset.clone();
    let mut seen_groups = HashSet::new();
    for group in &normalized.groups {
        let id = group.id.trim();
        let name = group.name.trim();
        if id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "rule group id must be non-empty",
            ));
        }
        if name.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("rule group '{id}' name must be non-empty"),
            ));
        }
        if !seen_groups.insert(id) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate rule group id '{id}'"),
            ));
        }
        if group.source.len() > MAX_RULE_GROUP_SOURCE_BYTES {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "rule group '{name}' exceeds maximum size ({MAX_RULE_GROUP_SOURCE_BYTES} bytes)"
                ),
            ));
        }
        for (index, line) in group.source.lines().enumerate() {
            let line_no = index + 1;
            let tokens = whistle_tokens(line).map_err(|reason| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{name}, line {line_no}: {reason}"),
                )
            })?;
            if tokens.is_empty() {
                continue;
            }
            if tokens.len() < 2 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{name}, line {line_no}: expected pattern and action"),
                ));
            }
            let (pattern, actions) = split_pattern_and_actions(&tokens);
            validate_pattern(pattern).map_err(|reason| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{name}, line {line_no}: {reason}"),
                )
            })?;
            for raw_action in actions {
                validate_operation(raw_action, &normalized.values).map_err(|reason| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        format!("{name}, line {line_no}: {reason}"),
                    )
                })?;
            }
        }
    }

    let mut seen_breakpoints = HashSet::new();
    for bp in &mut normalized.breakpoints {
        let id = bp.id.trim().to_owned();
        let pattern = bp.pattern.trim();
        if id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "breakpoint id must be non-empty",
            ));
        }
        if !seen_breakpoints.insert(id.clone()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate breakpoint id '{id}'"),
            ));
        }
        if pattern.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("breakpoint '{id}' pattern must be non-empty"),
            ));
        }
        validate_pattern(pattern).map_err(|reason| {
            AppError::new(
                ErrorCode::InvalidInput,
                format!("breakpoint '{id}' has invalid pattern: {reason}"),
            )
        })?;
        let stage = bp.stage.trim();
        if stage.is_empty() {
            bp.stage = "request".to_owned();
        } else if matches!(stage, "request" | "response") {
            bp.stage = stage.to_owned();
        } else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "breakpoint '{id}' stage must be 'request' or 'response', got '{}'",
                    bp.stage
                ),
            ));
        }
    }

    Ok(normalized)
}

fn operator_kind(raw: &str) -> Option<&'static str> {
    let (kind, _) = raw.split_once("://")?;
    match kind.to_ascii_lowercase().as_str() {
        "file" => Some("file"),
        "resbody" => Some("resbody"),
        "reqheaders" => Some("reqheaders"),
        "resheaders" => Some("resheaders"),
        "resdelay" => Some("resdelay"),
        "statuscode" => Some("statuscode"),
        "proxy" => Some("proxy"),
        "http" => Some("http"),
        "https" => Some("https"),
        "break" => Some("break"),
        _ => None,
    }
}

fn split_pattern_and_actions<'a>(tokens: &'a [&'a str]) -> (&'a str, &'a [&'a str]) {
    let first = operator_kind(tokens[0]);
    let last = operator_kind(tokens[tokens.len() - 1]);
    if let Some(first_op) = first
        && (last.is_none()
            || (first_op != "http"
                && first_op != "https"
                && matches!(last, Some("http" | "https"))))
    {
        (tokens[tokens.len() - 1], &tokens[..tokens.len() - 1])
    } else {
        (tokens[0], &tokens[1..])
    }
}

fn unwrap_operation_value<'a>(
    raw_value: &'a str,
    values: &'a std::collections::BTreeMap<String, String>,
) -> Result<Cow<'a, str>, String> {
    if raw_value.starts_with('{') && raw_value.ends_with('}') && raw_value.len() >= 2 {
        let key = &raw_value[1..raw_value.len() - 1];
        return values
            .get(key)
            .map(|v| Cow::Borrowed(v.as_str()))
            .ok_or_else(|| format!("undefined Values reference '{{{key}}}'"));
    }
    if (raw_value.starts_with('(') && raw_value.ends_with(')') && raw_value.len() >= 2)
        || (raw_value.starts_with('\'') && raw_value.ends_with('\'') && raw_value.len() > 1)
    {
        return Ok(Cow::Borrowed(&raw_value[1..raw_value.len() - 1]));
    }
    if raw_value.starts_with('"') {
        return unquote_double_quoted(raw_value).map(Cow::Owned);
    }
    Ok(Cow::Borrowed(raw_value))
}

fn unquote_double_quoted(raw: &str) -> Result<String, String> {
    if raw.len() < 2 || !raw.starts_with('"') || !raw.ends_with('"') {
        return Err("invalid quoted string".to_owned());
    }
    let inner = &raw[1..raw.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let Some(escaped) = chars.next() else {
                return Err("unfinished escape sequence".to_owned());
            };
            match escaped {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                other => out.push(other),
            }
        } else if ch == '"' {
            return Err("unescaped quote inside string".to_owned());
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn validate_operation(
    raw: &str,
    values: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let Some(kind) = operator_kind(raw) else {
        return Err(format!(
            "unsupported action '{raw}' (supported: file, resBody, reqHeaders, resHeaders, resDelay, statusCode, proxy, http, https, break)"
        ));
    };
    let (_, raw_value) = raw.split_once("://").expect("operator_kind requires ://");
    let value = unwrap_operation_value(raw_value, values)?;
    match kind {
        "resdelay" => {
            let delay = value
                .parse::<i64>()
                .map_err(|_| format!("invalid resDelay value '{value}'"))?;
            if !(0..=999_999).contains(&delay) {
                return Err(format!("resDelay out of range (0..=999999): {delay}"));
            }
        }
        "statuscode" => {
            let code = value
                .parse::<i64>()
                .map_err(|_| format!("invalid statusCode value '{value}'"))?;
            if !(200..=599).contains(&code) {
                return Err(format!("statusCode out of range (200..=599): {code}"));
            }
        }
        "break" => {
            if !value.is_empty() && !matches!(value.as_ref(), "request" | "response") {
                return Err(format!(
                    "break stage must be 'request' or 'response', got '{value}'"
                ));
            }
        }
        "file" => {
            if value.is_empty() || value.contains('\0') {
                return Err("file path is required".to_owned());
            }
            if let Some(virtual_name) = value.strip_prefix("/mock/") {
                if virtual_name.is_empty() || !is_local_mock_rel_path(virtual_name) {
                    return Err("file must be under the mock directory".to_owned());
                }
            } else {
                let path = Path::new(value.as_ref());
                if !path.is_absolute() && !is_local_mock_rel_path(value.as_ref()) {
                    return Err("file must be under the mock directory".to_owned());
                }
            }
        }
        "reqheaders" | "resheaders" => {
            validate_header_changes(value.as_ref())?;
        }
        "http" | "https" => {
            validate_target_url(&format!("{kind}://{value}"))?;
        }
        "proxy" => {
            validate_proxy_target(value.as_ref())?;
        }
        "resbody" => {}
        _ => unreachable!(),
    }
    Ok(())
}

fn is_local_mock_rel_path(raw: &str) -> bool {
    let normalized = raw.replace('\\', "/");
    let path = Path::new(&normalized);
    if path.is_absolute() {
        return false;
    }
    let mut depth: i32 = 0;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn validate_pattern(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Err("empty pattern".to_owned());
    }
    if raw.starts_with('/')
        && raw.len() > 2
        && let Some(end) = raw.rfind('/')
        && end > 0
    {
        let flags = &raw[end + 1..];
        if flags.is_empty() || flags == "i" {
            let expr = &raw[1..end];
            if flags.is_empty() && !expr.chars().any(|c| r"\^$*+?()[]{}|".contains(c)) {
                return validate_prefix_pattern(raw);
            }
            return validate_whistle_regex(expr);
        }
    }
    validate_prefix_pattern(raw)
}

fn validate_prefix_pattern(raw: &str) -> Result<(), String> {
    let raw = raw.strip_prefix('$').unwrap_or(raw);
    let rest = raw.split_once("://").map_or(raw, |(_, r)| r);
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (host, path) = match rest.find(['/', '?']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if host.is_empty() && path.is_empty() && raw != "*" {
        return Err("invalid pattern".to_owned());
    }
    Ok(())
}

/// Validates Whistle regex patterns against RE2 syntax constraints matching `verge-tapd`'s
/// `regexp.Compile` so malformed regex patterns fail fast offline.
fn validate_whistle_regex(expr: &str) -> Result<(), String> {
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut can_repeat = false;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err("invalid regex: trailing backslash".to_owned());
                }
                i += 2;
                can_repeat = true;
            }
            '[' => {
                i += 1;
                if i < chars.len() && chars[i] == '^' {
                    i += 1;
                }
                let mut first = true;
                let mut closed = false;
                let mut prev_single: Option<char> = None;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch == ']' && !first {
                        i += 1;
                        closed = true;
                        break;
                    }
                    first = false;
                    if ch == '-'
                        && prev_single.is_some()
                        && i + 1 < chars.len()
                        && chars[i + 1] != ']'
                    {
                        i += 1;
                        let end_ch = if chars[i] == '\\' {
                            if i + 1 >= chars.len() {
                                return Err("invalid regex: trailing backslash in character class"
                                    .to_owned());
                            }
                            let esc = chars[i + 1];
                            i += 2;
                            esc
                        } else {
                            let c = chars[i];
                            i += 1;
                            c
                        };
                        if let Some(start_ch) = prev_single
                            && start_ch > end_ch
                        {
                            return Err(format!(
                                "invalid regex: character class range out of order '{start_ch}-{end_ch}'"
                            ));
                        }
                        prev_single = None;
                    } else if ch == '\\' {
                        if i + 1 >= chars.len() {
                            return Err(
                                "invalid regex: trailing backslash in character class".to_owned()
                            );
                        }
                        let esc = chars[i + 1];
                        prev_single =
                            (!matches!(esc, 'd' | 'D' | 'w' | 'W' | 's' | 'S')).then_some(esc);
                        i += 2;
                    } else {
                        prev_single = Some(ch);
                        i += 1;
                    }
                }
                if !closed {
                    return Err("invalid regex: unclosed '[' character class".to_owned());
                }
                can_repeat = true;
            }
            '(' => {
                depth += 1;
                i += 1;
                if i < chars.len() && chars[i] == '?' {
                    i += 1;
                    if i >= chars.len() {
                        return Err("invalid regex: unfinished group".to_owned());
                    }
                    match chars[i] {
                        ':' => {
                            i += 1;
                        }
                        'P' => {
                            if chars.get(i + 1) != Some(&'<') {
                                return Err("invalid regex: invalid named group".to_owned());
                            }
                            i += 2;
                            let name_start = i;
                            while i < chars.len() && chars[i] != '>' {
                                if !(chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                                    return Err(
                                        "invalid regex: invalid named group identifier".to_owned()
                                    );
                                }
                                i += 1;
                            }
                            if i >= chars.len() || i == name_start {
                                return Err("invalid regex: unclosed named group".to_owned());
                            }
                            i += 1;
                        }
                        'i' | 'm' | 's' | 'U' | '-' => {
                            let mut seen_dash = false;
                            while i < chars.len() && !matches!(chars[i], ':' | ')') {
                                match chars[i] {
                                    'i' | 'm' | 's' | 'U' => i += 1,
                                    '-' if !seen_dash => {
                                        seen_dash = true;
                                        i += 1;
                                    }
                                    other => {
                                        return Err(format!(
                                            "invalid regex: unsupported inline flag '{other}'"
                                        ));
                                    }
                                }
                            }
                            if i >= chars.len() {
                                return Err("invalid regex: unclosed inline flag group".to_owned());
                            }
                            if chars[i] == ':' {
                                i += 1;
                            }
                        }
                        other => {
                            return Err(format!(
                                "invalid regex: unsupported group syntax '(?{other}'"
                            ));
                        }
                    }
                }
                can_repeat = false;
            }
            ')' => {
                if depth == 0 {
                    return Err("invalid regex: unmatched ')'".to_owned());
                }
                depth -= 1;
                i += 1;
                can_repeat = true;
            }
            '|' => {
                i += 1;
                can_repeat = false;
            }
            '^' | '$' => {
                i += 1;
                can_repeat = false;
            }
            '*' | '+' | '?' => {
                if !can_repeat {
                    return Err(format!(
                        "invalid regex: missing argument to repetition operator '{}'",
                        chars[i]
                    ));
                }
                i += 1;
                if i < chars.len() && chars[i] == '?' {
                    i += 1;
                }
                can_repeat = false;
            }
            '{' => {
                let mut j = i + 1;
                let min_start = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j > min_start && j < chars.len() && matches!(chars[j], '}' | ',') {
                    if !can_repeat {
                        return Err(
                            "invalid regex: missing argument to repetition operator '{'".to_owned()
                        );
                    }
                    let min_val = chars[min_start..j]
                        .iter()
                        .collect::<String>()
                        .parse::<u32>()
                        .map_err(|_| "invalid regex: repetition count overflow".to_owned())?;
                    if chars[j] == '}' {
                        i = j + 1;
                        if i < chars.len() && chars[i] == '?' {
                            i += 1;
                        }
                        can_repeat = false;
                        continue;
                    }
                    j += 1; // consume ','
                    let max_start = j;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j < chars.len() && chars[j] == '}' {
                        if j > max_start {
                            let max_val = chars[max_start..j]
                                .iter()
                                .collect::<String>()
                                .parse::<u32>()
                                .map_err(|_| {
                                    "invalid regex: repetition count overflow".to_owned()
                                })?;
                            if min_val > max_val {
                                return Err("invalid regex: invalid repetition range (min > max)"
                                    .to_owned());
                            }
                        }
                        i = j + 1;
                        if i < chars.len() && chars[i] == '?' {
                            i += 1;
                        }
                        can_repeat = false;
                        continue;
                    }
                }
                i += 1;
                can_repeat = true;
            }
            _ => {
                i += 1;
                can_repeat = true;
            }
        }
    }
    if depth != 0 {
        return Err("invalid regex: unclosed '(' group".to_owned());
    }
    Ok(())
}

fn validate_target_url(raw: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw)
        .map_err(|_| "expected an HTTP(S) URL without credentials or fragment".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none_or(str::is_empty)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || parsed.cannot_be_a_base()
    {
        return Err("expected an HTTP(S) URL without credentials or fragment".to_owned());
    }
    if let Some(port) = parsed.port()
        && port == 0
    {
        return Err("invalid URL port".to_owned());
    }
    // Check explicit `:0` or out-of-range port wasn't normalized away.
    if let Some(rest) = raw.split_once("://").map(|(_, r)| r) {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let port_part = if let Some(after_bracket) = authority.strip_prefix('[') {
            after_bracket
                .split_once(']')
                .and_then(|(_, tail)| tail.strip_prefix(':'))
        } else {
            authority.rsplit_once(':').map(|(_, p)| p)
        };
        if let Some(port_str) = port_part {
            let n = port_str
                .parse::<u16>()
                .map_err(|_| "invalid URL port".to_owned())?;
            if n == 0 {
                return Err("invalid URL port".to_owned());
            }
        }
    }
    Ok(())
}

fn validate_proxy_target(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.contains(['/', '?', '#', '@']) || raw.chars().any(char::is_whitespace)
    {
        return Err("proxy requires host:port".to_owned());
    }
    let parsed = url::Url::parse(&format!("http://{raw}"))
        .map_err(|_| "proxy requires host:port".to_owned())?;
    if parsed.host_str().is_none_or(str::is_empty)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("proxy requires host:port".to_owned());
    }
    let port_part = if let Some(after_bracket) = raw.strip_prefix('[') {
        after_bracket
            .split_once(']')
            .and_then(|(_, tail)| tail.strip_prefix(':'))
    } else {
        raw.rsplit_once(':').map(|(_, p)| p)
    };
    let Some(port_str) = port_part else {
        return Err("proxy requires host:port".to_owned());
    };
    let port = port_str
        .parse::<u16>()
        .map_err(|_| "proxy requires host:port".to_owned())?;
    if port == 0 {
        return Err("proxy requires host:port".to_owned());
    }
    Ok(())
}

fn is_valid_http_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn is_forbidden_http_header_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "content-length"
            | "transfer-encoding"
            | "connection"
            | "trailer"
            | "host"
            | "upgrade"
            | "proxy-authorization"
    )
}

fn is_valid_http_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f))
}

fn decode_query_component(raw: &str) -> Result<String, String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(format!("invalid percent-escape in header query '{raw}'"));
                }
                let hi = (bytes[i + 1] as char)
                    .to_digit(16)
                    .ok_or_else(|| format!("invalid percent-escape in header query '{raw}'"))?;
                let lo = (bytes[i + 2] as char)
                    .to_digit(16)
                    .ok_or_else(|| format!("invalid percent-escape in header query '{raw}'"))?;
                out.push(((hi << 4) | lo) as u8);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| format!("invalid UTF-8 in header query '{raw}'"))
}

fn validate_header_changes(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    if trimmed.starts_with('{') {
        let parsed: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid header JSON: {e}"))?;
        let Some(map) = parsed.as_object() else {
            return Err("expected JSON object for headers".to_owned());
        };
        for (k, v) in map {
            match v {
                serde_json::Value::Null => entries.push((k.clone(), Vec::new())),
                serde_json::Value::String(s) => entries.push((k.clone(), vec![s.clone()])),
                serde_json::Value::Bool(b) => entries.push((k.clone(), vec![b.to_string()])),
                serde_json::Value::Number(n) => entries.push((k.clone(), vec![n.to_string()])),
                serde_json::Value::Array(arr) => {
                    let mut vals = Vec::with_capacity(arr.len());
                    for elem in arr {
                        let Some(s) = elem.as_str() else {
                            return Err("header arrays require strings".to_owned());
                        };
                        vals.push(s.to_owned());
                    }
                    entries.push((k.clone(), vals));
                }
                serde_json::Value::Object(_) => {
                    return Err("expected scalar header value".to_owned());
                }
            }
        }
    } else if !trimmed.contains('\n')
        && let Some(eq) = trimmed.find('=')
        && eq > 0
        && trimmed.find(':').is_none_or(|col| eq < col)
    {
        if trimmed.contains(';') {
            return Err("invalid semicolon separator in header query".to_owned());
        }
        for pair in trimmed.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
            let k = decode_query_component(raw_k)?;
            let v = decode_query_component(raw_v)?;
            entries.push((k, vec![v]));
        }
    } else {
        for line in trimmed.split('\n') {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((name, val)) = line.split_once(':') {
                entries.push((name.to_owned(), vec![val.trim().to_owned()]));
            } else if let Some((name, val)) = line.split_once('=') {
                entries.push((name.to_owned(), vec![val.trim().to_owned()]));
            } else if let Some(name) = line.strip_prefix('-') {
                entries.push((name.to_owned(), Vec::new()));
            } else {
                return Err(format!("invalid header line '{line}'"));
            }
        }
    }

    for (name, values) in entries {
        if !is_valid_http_header_name(&name) {
            return Err(format!("invalid header name '{name}'"));
        }
        if is_forbidden_http_header_name(&name) {
            return Err(format!("cannot edit {name}"));
        }
        for value in values {
            if !is_valid_http_header_value(&value) {
                return Err(format!("invalid header value for {name}"));
            }
        }
    }
    Ok(())
}

/// Tokenize one Whistle rule line using the same quote, escape, regex-class, and parenthesis
/// rules as `verge-tapd`'s `ruleTokens`, catching syntax errors before persisting offline.
fn whistle_tokens(line: &str) -> Result<Vec<&str>, &'static str> {
    let mut tokens = Vec::new();
    let mut start = 0usize;
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut inside = false;
    let mut in_regex = false;
    let mut in_class = false;

    for (idx, ch) in line.char_indices() {
        if !inside {
            if ch.is_whitespace() {
                continue;
            }
            if ch == '#' {
                break;
            }
            start = idx;
            inside = true;
            in_regex = ch == '/';
        }
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active_quote) = quote {
            if ch == active_quote {
                quote = None;
            }
            continue;
        }
        if in_regex {
            if in_class {
                if ch == ']' {
                    in_class = false;
                }
                continue;
            }
            if ch == '[' {
                in_class = true;
                continue;
            }
        }
        match ch {
            '\'' | '"' => {
                if !in_regex {
                    quote = Some(ch);
                }
            }
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {
                if depth == 0 && ch.is_whitespace() {
                    tokens.push(&line[start..idx]);
                    inside = false;
                    in_regex = false;
                }
            }
        }
        if depth < 0 {
            return Err("unmatched parenthesis");
        }
    }
    if quote.is_some() || depth != 0 || escaped || in_class {
        return Err("unfinished quote, escape or parenthesis");
    }
    if inside {
        tokens.push(&line[start..]);
    }
    Ok(tokens)
}

/// Read the authoritative offline ruleset from `<tap_config_dir>/rules.json`.
/// Returns an empty default ruleset when the file does not exist.
pub fn read_offline_rules(tap_config_dir: &Path) -> Result<TapRuleset, AppError> {
    reject_symlink_if_present(tap_config_dir)?;
    let path = rules_file_path(tap_config_dir);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(TapRuleset::default());
        }
        Err(error) => {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", path.display()),
            ));
        }
    };
    if meta.file_type().is_symlink() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("refusing to read symlinked rules file {}", path.display()),
        ));
    }
    if !meta.file_type().is_file() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("expected regular file at {}", path.display()),
        ));
    }
    let bytes = fs::read(&path).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to read {}: {error}", path.display()),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to parse {}: {error}", path.display()),
        )
    })
}

/// Validate, normalize, and atomically write the authoritative `<tap_config_dir>/rules.json` (`0600`).
pub fn write_offline_rules(
    tap_config_dir: &Path,
    ruleset: &TapRuleset,
) -> Result<TapRuleset, AppError> {
    let normalized = normalize_and_validate_offline_ruleset(ruleset)?;
    persist_rules_file(tap_config_dir, &normalized)?;
    Ok(normalized)
}

fn persist_rules_file(target_dir: &Path, ruleset: &TapRuleset) -> Result<(), AppError> {
    ensure_private_dir(target_dir)?;
    let mut payload = serde_json::to_vec_pretty(ruleset).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize MitM rules: {error}"),
        )
    })?;
    payload.push(b'\n');

    let path = rules_file_path(target_dir);
    reject_symlink_if_present(&path)?;
    write_atomic_private(&path, &payload).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to write {}: {error}", path.display()),
        )
    })
}

/// Load MitM rules under `rules_lock`: live returns `client.get_rules()`,
/// stopped reads authoritative `config/tap/rules.json`.
pub fn load_tap_rules_locked(
    tap_config_dir: &Path,
    live_credentials: Option<(&str, &str)>,
) -> Result<TapRuleset, AppError> {
    if let Some((api_addr, ui_token)) = live_credentials {
        let client = TapClient::new(api_addr.to_owned(), ui_token.to_owned())?;
        return client.get_rules();
    }
    read_offline_rules(tap_config_dir)
}

/// Save MitM rules under `rules_lock`:
/// - Stopped: validate + atomically write authoritative `config/tap/rules.json`.
/// - Running: validate + live `PUT /api/rules` first so sidecar rejections never
///   poison `config/tap/rules.json`, then atomically persist the saved ruleset into
///   `config/tap/rules.json` so authoritative and runtime rules stay consistent.
struct StagedRulesFile {
    temp_path: PathBuf,
    target_path: PathBuf,
    committed: bool,
}

impl StagedRulesFile {
    fn stage(target_dir: &Path, ruleset: &TapRuleset) -> Result<Self, AppError> {
        ensure_private_dir(target_dir)?;
        let mut payload = serde_json::to_vec_pretty(ruleset).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to serialize MitM rules: {error}"),
            )
        })?;
        payload.push(b'\n');

        let target_path = rules_file_path(target_dir);
        reject_symlink_if_present(&target_path)?;
        let temp_path = write_staged_private(&target_path, &payload).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to stage {}: {error}", target_path.display()),
            )
        })?;
        Ok(Self {
            temp_path,
            target_path,
            committed: false,
        })
    }

    fn commit(mut self) -> Result<(), AppError> {
        reject_symlink_if_present(&self.target_path)?;
        fs::rename(&self.temp_path, &self.target_path).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to commit {}: {error}", self.target_path.display()),
            )
        })?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for StagedRulesFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temp_path);
        }
    }
}

pub fn save_tap_rules_locked(
    tap_config_dir: &Path,
    live_credentials: Option<(&str, &str)>,
    ruleset: &TapRuleset,
) -> Result<TapRuleset, AppError> {
    if let Some((api_addr, ui_token)) = live_credentials {
        let normalized = normalize_and_validate_offline_ruleset(ruleset)?;
        let previous = read_offline_rules(tap_config_dir)?;
        let staged = StagedRulesFile::stage(tap_config_dir, &normalized)?;
        let client = TapClient::new(api_addr.to_owned(), ui_token.to_owned())?;
        let saved = client.put_rules(&normalized)?;
        let commit_result = if saved == normalized {
            staged.commit()
        } else {
            drop(staged);
            StagedRulesFile::stage(tap_config_dir, &saved).and_then(StagedRulesFile::commit)
        };
        if let Err(error) = commit_result {
            // Best-effort rollback of live sidecar ruleset when persisting into
            // authoritative config/tap/rules.json fails.
            let _ = client.put_rules(&previous);
            return Err(error);
        }
        return Ok(saved);
    }
    write_offline_rules(tap_config_dir, ruleset)
}

/// Mirror authoritative `<data_dir>/config/tap/{rules.json, mock/}` into
/// `<data_dir>/runtime/tap/{rules.json, mock/}` before launching `verge-tapd`.
pub fn sync_tap_config_to_runtime(data_dir: &Path) -> Result<(), AppError> {
    let paths = crate::config::DataPaths::new(data_dir);
    let config_root = paths.config_dir();
    reject_symlink_if_present(&config_root)?;
    let config_dir = paths.tap_config_dir();
    reject_symlink_if_present(&config_dir)?;

    let runtime_root = paths.runtime_dir();
    ensure_private_dir(&runtime_root)?;
    let runtime_dir = paths.tap_runtime_dir();
    ensure_private_dir(&runtime_dir)?;

    // Validate the entire source mock tree before mutating runtime/tap/ so symlinks
    // or invalid entries abort cleanly without partial mirroring.
    let src_mock_dir = tap_config_mock_dir(data_dir);
    let mock_plan = collect_mock_sync_plan(&src_mock_dir)?;

    let src_rules_path = tap_config_rules_path(data_dir);
    let rules_to_sync = match fs::symlink_metadata(&src_rules_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "refusing to sync symlinked MitM rules file {}",
                        src_rules_path.display()
                    ),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "expected regular file for MitM rules at {}",
                        src_rules_path.display()
                    ),
                ));
            }
            let parsed = read_offline_rules(&config_dir)?;
            normalize_and_validate_offline_ruleset(&parsed)?
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => TapRuleset::default(),
        Err(error) => {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", src_rules_path.display()),
            ));
        }
    };

    persist_rules_file(&runtime_dir, &rules_to_sync)?;

    let dst_mock_dir = runtime_dir.join(MOCK_DIRNAME);
    apply_mock_sync_plan(&src_mock_dir, &dst_mock_dir, mock_plan)?;

    Ok(())
}

struct MockSyncPlan {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

fn collect_mock_sync_plan(src_mock_dir: &Path) -> Result<Option<MockSyncPlan>, AppError> {
    let meta = match fs::symlink_metadata(src_mock_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", src_mock_dir.display()),
            ));
        }
    };
    if meta.file_type().is_symlink() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "refusing to sync symlinked mock directory {}",
                src_mock_dir.display()
            ),
        ));
    }
    if !meta.file_type().is_dir() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("expected mock directory at {}", src_mock_dir.display()),
        ));
    }

    let mut plan = MockSyncPlan {
        dirs: Vec::new(),
        files: Vec::new(),
    };
    walk_mock_source(src_mock_dir, Path::new(""), 0, &mut plan)?;
    plan.dirs.sort();
    plan.files.sort();
    Ok(Some(plan))
}

fn validate_mock_entry_name(name: &OsStr, path: &Path) -> Result<(), AppError> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(segment)), None) if !segment.to_string_lossy().contains('\0') => {
            Ok(())
        }
        _ => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid mock entry path {}", path.display()),
        )),
    }
}

fn walk_mock_source(
    src_root: &Path,
    rel_dir: &Path,
    depth: usize,
    plan: &mut MockSyncPlan,
) -> Result<(), AppError> {
    if depth > MAX_MOCK_MIRROR_DEPTH {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "mock directory nesting exceeds maximum depth ({MAX_MOCK_MIRROR_DEPTH}) at {}",
                src_root.join(rel_dir).display()
            ),
        ));
    }
    let current = if rel_dir.as_os_str().is_empty() {
        src_root.to_path_buf()
    } else {
        src_root.join(rel_dir)
    };
    let entries = fs::read_dir(&current).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to read mock directory {}: {error}",
                current.display()
            ),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to list mock directory {}: {error}",
                    current.display()
                ),
            )
        })?;
        let name = entry.file_name();
        let entry_path = entry.path();
        validate_mock_entry_name(&name, &entry_path)?;

        let meta = fs::symlink_metadata(&entry_path).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", entry_path.display()),
            )
        })?;
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "refusing to sync symlink inside mock directory: {}",
                    entry_path.display()
                ),
            ));
        }
        let rel_path = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            rel_dir.join(&name)
        };
        if file_type.is_dir() {
            plan.dirs.push(rel_path.clone());
            walk_mock_source(src_root, &rel_path, depth + 1, plan)?;
        } else if file_type.is_file() {
            plan.files.push(rel_path);
        } else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "refusing to sync non-regular mock entry {}",
                    entry_path.display()
                ),
            ));
        }
    }
    Ok(())
}

fn apply_mock_sync_plan(
    src_mock_dir: &Path,
    dst_mock_dir: &Path,
    plan: Option<MockSyncPlan>,
) -> Result<(), AppError> {
    let Some(plan) = plan else {
        match fs::symlink_metadata(dst_mock_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "refusing to remove symlinked runtime mock path {}",
                            dst_mock_dir.display()
                        ),
                    ));
                }
                if meta.file_type().is_dir() {
                    fs::remove_dir_all(dst_mock_dir).map_err(|error| {
                        AppError::new(
                            ErrorCode::StorageFailed,
                            format!(
                                "failed to remove stale mock directory {}: {error}",
                                dst_mock_dir.display()
                            ),
                        )
                    })?;
                } else {
                    fs::remove_file(dst_mock_dir).map_err(|error| {
                        AppError::new(
                            ErrorCode::StorageFailed,
                            format!(
                                "failed to remove stale mock file {}: {error}",
                                dst_mock_dir.display()
                            ),
                        )
                    })?;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to inspect {}: {error}", dst_mock_dir.display()),
                ));
            }
        }
        return Ok(());
    };

    match fs::symlink_metadata(dst_mock_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "refusing to sync into symlinked runtime mock path {}",
                    dst_mock_dir.display()
                ),
            ));
        }
        Ok(meta) if !meta.file_type().is_dir() => {
            fs::remove_file(dst_mock_dir).map_err(|error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!(
                        "failed to replace non-directory mock path {}: {error}",
                        dst_mock_dir.display()
                    ),
                )
            })?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", dst_mock_dir.display()),
            ));
        }
    }

    ensure_private_dir(dst_mock_dir)?;

    let expected_dirs: HashSet<&Path> = plan.dirs.iter().map(PathBuf::as_path).collect();
    let expected_files: HashSet<&Path> = plan.files.iter().map(PathBuf::as_path).collect();
    prune_stale_mock_entries(dst_mock_dir, Path::new(""), &expected_dirs, &expected_files)?;

    for rel_dir in &plan.dirs {
        let dst_dir = dst_mock_dir.join(rel_dir);
        ensure_private_dir(&dst_dir)?;
    }

    for rel_file in &plan.files {
        let src_file = src_mock_dir.join(rel_file);
        let dst_file = dst_mock_dir.join(rel_file);
        let meta = fs::symlink_metadata(&src_file).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", src_file.display()),
            )
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "refusing to copy non-regular or symlinked mock file {}",
                    src_file.display()
                ),
            ));
        }
        let bytes = fs::read(&src_file).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to read mock file {}: {error}", src_file.display()),
            )
        })?;
        write_atomic_private(&dst_file, &bytes).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to mirror mock file {}: {error}", dst_file.display()),
            )
        })?;
    }

    Ok(())
}

fn prune_stale_mock_entries(
    dst_root: &Path,
    rel_dir: &Path,
    expected_dirs: &HashSet<&Path>,
    expected_files: &HashSet<&Path>,
) -> Result<(), AppError> {
    let current = if rel_dir.as_os_str().is_empty() {
        dst_root.to_path_buf()
    } else {
        dst_root.join(rel_dir)
    };
    let entries = fs::read_dir(&current).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to read runtime mock directory {}: {error}",
                current.display()
            ),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to list runtime mock directory {}: {error}",
                    current.display()
                ),
            )
        })?;
        let name = entry.file_name();
        let entry_path = entry.path();
        let rel_path = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            rel_dir.join(&name)
        };
        let meta = fs::symlink_metadata(&entry_path).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to inspect {}: {error}", entry_path.display()),
            )
        })?;
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            fs::remove_file(&entry_path).map_err(|error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!(
                        "failed to remove stale symlink {}: {error}",
                        entry_path.display()
                    ),
                )
            })?;
        } else if file_type.is_dir() {
            if expected_dirs.contains(rel_path.as_path()) {
                prune_stale_mock_entries(dst_root, &rel_path, expected_dirs, expected_files)?;
            } else {
                fs::remove_dir_all(&entry_path).map_err(|error| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!(
                            "failed to remove stale mock directory {}: {error}",
                            entry_path.display()
                        ),
                    )
                })?;
            }
        } else if !expected_files.contains(rel_path.as_path()) {
            fs::remove_file(&entry_path).map_err(|error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!(
                        "failed to remove stale mock file {}: {error}",
                        entry_path.display()
                    ),
                )
            })?;
        }
    }
    Ok(())
}

fn reject_symlink_if_present(path: &Path) -> Result<(), AppError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("refusing to follow symlink at {}", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to inspect {}: {error}", path.display()),
        )),
    }
}

fn ensure_private_dir(dir: &Path) -> Result<(), AppError> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("refusing to use symlinked directory {}", dir.display()),
            ));
        }
        if !meta.file_type().is_dir() {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("expected directory at {}", dir.display()),
            ));
        }
    }
    let missing_parent = dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty() && !parent.exists())
        .map(Path::to_path_buf);
    fs::create_dir_all(dir).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to create {}: {error}", dir.display()),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Some(parent) = missing_parent {
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).map_err(|error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to set permissions on {}: {error}", parent.display()),
                )
            })?;
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to set permissions on {}: {error}", dir.display()),
            )
        })?;
    }
    #[cfg(not(unix))]
    let _ = missing_parent;
    Ok(())
}

fn write_staged_private(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let suffix = nonce.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{suffix}.tmp"));
    let temporary = PathBuf::from(name);

    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }

    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    Ok(temporary)
}

fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = write_staged_private(path, bytes)?;
    let result = fs::rename(&temporary, path);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

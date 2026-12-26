use std::{
    borrow::Cow,
    collections::HashSet,
    fs,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::{TapRuleset, client::TapClient},
};

pub const RULES_FILENAME: &str = "rules.json";
const MAX_RULE_GROUP_SOURCE_BYTES: usize = 32_000;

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
            let (_pattern, actions) = split_pattern_and_actions(&tokens);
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
            let path = Path::new(value.as_ref());
            if !path.is_absolute()
                && path
                    .components()
                    .any(|component| matches!(component, Component::ParentDir))
            {
                return Err("file must be under the mock directory".to_owned());
            }
        }
        "reqheaders" | "resheaders" | "proxy" | "http" | "https" | "resbody" => {}
        _ => unreachable!(),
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

pub fn read_offline_rules(tap_dir: &Path) -> Result<TapRuleset, AppError> {
    let path = rules_file_path(tap_dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(TapRuleset::default());
        }
        Err(error) => {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to read {}: {error}", path.display()),
            ));
        }
    };
    serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to parse {}: {error}", path.display()),
        )
    })
}

pub fn write_offline_rules(tap_dir: &Path, ruleset: &TapRuleset) -> Result<TapRuleset, AppError> {
    let normalized = normalize_and_validate_offline_ruleset(ruleset)?;
    ensure_tap_dir(tap_dir)?;
    let mut payload = serde_json::to_vec_pretty(&normalized).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize MitM rules: {error}"),
        )
    })?;
    payload.push(b'\n');

    let path = rules_file_path(tap_dir);
    write_atomic_private(&path, &payload).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to write {}: {error}", path.display()),
        )
    })?;
    Ok(normalized)
}

pub fn load_tap_rules_locked(
    tap_dir: &Path,
    live_credentials: Option<(&str, &str)>,
) -> Result<TapRuleset, AppError> {
    if let Some((api_addr, ui_token)) = live_credentials {
        let client = TapClient::new(api_addr.to_owned(), ui_token.to_owned())?;
        return client.get_rules();
    }
    read_offline_rules(tap_dir)
}

pub fn save_tap_rules_locked(
    tap_dir: &Path,
    live_credentials: Option<(&str, &str)>,
    ruleset: &TapRuleset,
) -> Result<TapRuleset, AppError> {
    if let Some((api_addr, ui_token)) = live_credentials {
        let client = TapClient::new(api_addr.to_owned(), ui_token.to_owned())?;
        return client.put_rules(ruleset);
    }
    write_offline_rules(tap_dir, ruleset)
}

fn ensure_tap_dir(tap_dir: &Path) -> Result<(), AppError> {
    let existed = tap_dir.exists();
    fs::create_dir_all(tap_dir).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to create {}: {error}", tap_dir.display()),
        )
    })?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(tap_dir, fs::Permissions::from_mode(0o700)).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to set permissions on {}: {error}",
                    tap_dir.display()
                ),
            )
        })?;
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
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
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

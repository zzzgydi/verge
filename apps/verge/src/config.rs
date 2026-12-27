mod transfer;
pub use transfer::{export_portable_settings, parse_portable_settings, portable_settings_preview};
mod mcp;
pub use mcp::{
    FileMcpStore, MAX_CLIENT_METADATA_BYTES, MAX_CLIENT_NAME_CHARS, MAX_CLIENT_REDIRECT_URIS,
    RegisteredOAuthClient, StoredOAuthToken, generate_static_token,
    validate_registered_client_bounds,
};
mod network;
pub mod network_test;
mod preview;
mod scripts;
mod tailscale;
mod tap;
pub use preview::ConfigPreview;
pub(crate) use preview::read_bounded;
use scripts::CompileMode;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};
pub(crate) use tap::loop_guard_clause as tap_loop_guard_clause;

use crate::domain::{
    AppError, ApplicationSettings, ErrorCode, ProfileId, ProxyEndpoint, SettingsFieldChange,
};
pub use crate::domain::{Profile, ProfileSource, UpdatePolicy};
pub(crate) fn restore_runtime_artifact(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    atomic_write_private(path, bytes).map_err(storage_error)
}
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProxySnapshotMetadata {
    pub group_order: Vec<String>,
    pub tailscale_exit_nodes: std::collections::HashMap<String, bool>,
}

const MANIFEST_VERSION: u32 = 1;
const SETTINGS_VERSION: u32 = 1;
// Includes JSON escaping of the permitted 64 KiB PAC script and the AI section.
const SETTINGS_FILE_LIMIT: usize = 1024 * 1024;
const MERGE_RULE_LIMIT: usize = 64;
const MERGE_KEY_LIMIT: usize = 128;
/// 由运行物化注入的私有字段不允许出现在 merge 配置中,避免被误导为可覆盖。
const RESERVED_MERGE_KEYS: [&str; 5] = [
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "secret",
];

/// Top-level Mihomo keys that CLI/MCP agent merge writes may add, modify, or remove.
/// Network listeners, DNS, TUN, IPv6, LAN binding, and auth/controller settings are excluded.
const AGENT_ALLOWED_MERGE_KEYS: [&str; 13] = [
    "rules",
    "rule-providers",
    "proxy-groups",
    "proxies",
    "proxy-providers",
    "mode",
    "log-level",
    "tcp-concurrent",
    "unified-delay",
    "find-process-mode",
    "keep-alive-interval",
    "keep-alive-idle",
    "global-client-fingerprint",
];

/// Effective compiled keys that must never change as a result of an agent merge write.
const PROTECTED_AGENT_NETWORK_KEYS: [&str; 33] = [
    "mixed-port",
    "port",
    "socks-port",
    "redir-port",
    "tproxy-port",
    "listeners",
    "tuic-server",
    "ss-config",
    "vmess-config",
    "bind-address",
    "allow-lan",
    "lan-allowed-ips",
    "lan-disallowed-ips",
    "authentication",
    "skip-auth-prefixes",
    "ipv6",
    "dns",
    "tun",
    "interface-name",
    "routing-mark",
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "external-controller-secret",
    "secret",
    "external-ui",
    "external-ui-url",
    "external-ui-name",
    "external-doh-server",
    "tls",
    "ebpf",
    "sniffer",
];

/// High-risk inbound/control-plane keys that agents must never introduce or mutate
/// on any profile (active or inactive).
const DANGEROUS_AGENT_INBOUND_CONTROL_KEYS: [&str; 14] = [
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "external-controller-secret",
    "secret",
    "external-ui",
    "external-ui-url",
    "external-ui-name",
    "external-doh-server",
    "tuic-server",
    "ss-config",
    "vmess-config",
    "listeners",
];

/// 应用级 Merge 配置(全局一份):对源配置顶层键做受控的结构化深合并,
/// 在物化私有运行配置之前应用。首版不做任意脚本增强。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MergeConfig {
    pub rules: Vec<MergeRule>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MergeRule {
    pub key: String,
    #[serde(flatten)]
    pub op: MergeOp,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MergeOp {
    /// 用 value 整体替换顶层键;键不存在时写入。
    Override { value: serde_yaml::Value },
    /// 深合并:mapping 递归合并,序列按 `name` 归并(无 `name` 的项追加),标量等同 override。
    Merge { value: serde_yaml::Value },
    /// 在目标序列前插入;目标键缺失时视为空序列。
    Prepend { items: Vec<serde_yaml::Value> },
    /// 在目标序列后追加;目标键缺失时视为空序列。
    Append { items: Vec<serde_yaml::Value> },
    /// 删除顶层键;键不存在时为空操作。
    Remove,
}

impl MergeConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.rules.len() > MERGE_RULE_LIMIT {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("merge config allows at most {MERGE_RULE_LIMIT} rules"),
            ));
        }
        for rule in &self.rules {
            validate_merge_key(&rule.key)?;
        }
        Ok(())
    }
}

pub fn parse_merge_yaml(yaml: &str) -> Result<MergeConfig, AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    let merge = if cleaned.trim().is_empty() {
        MergeConfig::default()
    } else {
        let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid merge config YAML: {error}"),
            )
        })?;
        parse_merge_value(cleaned, value)?
    };
    merge.validate()?;
    Ok(merge)
}

fn parse_merge_value(cleaned: &str, value: serde_yaml::Value) -> Result<MergeConfig, AppError> {
    if value.is_null() {
        return Ok(MergeConfig::default());
    }
    let serde_yaml::Value::Mapping(mapping) = value else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "invalid merge config YAML: root must be a YAML mapping",
        ));
    };
    if mapping.is_empty() {
        return Ok(MergeConfig::default());
    }

    // Format A (Legacy/Structured Verge MergeConfig):
    // Root mapping with ONLY key "rules" where "rules" is empty, null, or a sequence of mappings.
    if mapping.len() == 1
        && let Some(rules_val) = mapping.get(serde_yaml::Value::String("rules".into()))
    {
        match rules_val {
            serde_yaml::Value::Null => return Ok(MergeConfig::default()),
            serde_yaml::Value::Sequence(items) => {
                if items.is_empty() {
                    return Ok(MergeConfig::default());
                }
                let has_mapping = items.iter().any(serde_yaml::Value::is_mapping);
                let all_mapping = items.iter().all(serde_yaml::Value::is_mapping);
                if all_mapping {
                    return serde_yaml::from_str::<MergeConfig>(cleaned).map_err(|error| {
                        AppError::new(
                            ErrorCode::ValidationFailed,
                            format!("invalid merge config YAML: {error}"),
                        )
                    });
                }
                if has_mapping {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "invalid merge config YAML: 'rules' cannot mix structured MergeRule objects with Clash rule strings",
                    ));
                }
            }
            _ => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "invalid merge config YAML: 'rules' must be a sequence",
                ));
            }
        }
    }

    // Format B (Standard Clash/Mihomo YAML Override):
    parse_clash_merge_mapping(mapping)
}

fn parse_clash_merge_mapping(mapping: serde_yaml::Mapping) -> Result<MergeConfig, AppError> {
    let mut base_rules = Vec::with_capacity(mapping.len());
    let mut list_modifier_rules = Vec::new();
    for (raw_key, val) in mapping {
        let Some(key) = raw_key.as_str() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "invalid merge config YAML: top-level keys must be strings",
            ));
        };
        match key {
            "rules" => {
                let items = parse_clash_rule_sequence("rules", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "rules".into(),
                        op: MergeOp::Prepend { items },
                    });
                }
            }
            "prepend-rules" => {
                let items = parse_clash_rule_sequence("prepend-rules", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "rules".into(),
                        op: MergeOp::Prepend { items },
                    });
                }
            }
            "append-rules" => {
                let items = parse_clash_rule_sequence("append-rules", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "rules".into(),
                        op: MergeOp::Append { items },
                    });
                }
            }
            "prepend-proxies" => {
                let items = parse_clash_sequence_override("prepend-proxies", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "proxies".into(),
                        op: MergeOp::Prepend { items },
                    });
                }
            }
            "append-proxies" => {
                let items = parse_clash_sequence_override("append-proxies", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "proxies".into(),
                        op: MergeOp::Append { items },
                    });
                }
            }
            "prepend-proxy-groups" => {
                let items = parse_clash_sequence_override("prepend-proxy-groups", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "proxy-groups".into(),
                        op: MergeOp::Prepend { items },
                    });
                }
            }
            "append-proxy-groups" => {
                let items = parse_clash_sequence_override("append-proxy-groups", val)?;
                if !items.is_empty() {
                    list_modifier_rules.push(MergeRule {
                        key: "proxy-groups".into(),
                        op: MergeOp::Append { items },
                    });
                }
            }
            _ => {
                let op = if val.is_mapping() {
                    MergeOp::Merge { value: val }
                } else {
                    MergeOp::Override { value: val }
                };
                base_rules.push(MergeRule {
                    key: key.to_owned(),
                    op,
                });
            }
        }
    }
    base_rules.extend(list_modifier_rules);
    Ok(MergeConfig { rules: base_rules })
}

fn parse_clash_rule_sequence(
    field: &str,
    val: serde_yaml::Value,
) -> Result<Vec<serde_yaml::Value>, AppError> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let serde_yaml::Value::Sequence(items) = val else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid merge config YAML: '{field}' must be a sequence of rule strings"),
        ));
    };
    if items.iter().any(serde_yaml::Value::is_mapping) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "invalid merge config YAML: '{field}' cannot mix structured MergeRule objects with Clash rule strings"
            ),
        ));
    }
    for item in &items {
        let Some(rule_str) = item.as_str() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid merge config YAML: '{field}' entries must be strings"),
            ));
        };
        if crate::domain::rule_identity_key(rule_str).is_none() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "invalid merge config YAML: '{field}' entry '{rule_str}' must follow Clash rule syntax (e.g. DOMAIN,example.com,DIRECT)"
                ),
            ));
        }
    }
    Ok(items)
}

fn parse_clash_sequence_override(
    field: &str,
    val: serde_yaml::Value,
) -> Result<Vec<serde_yaml::Value>, AppError> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let serde_yaml::Value::Sequence(items) = val else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid merge config YAML: '{field}' must be a sequence"),
        ));
    };
    Ok(items)
}

fn validate_merge_key(key: &str) -> Result<(), AppError> {
    let valid = !key.is_empty()
        && key.len() <= MERGE_KEY_LIMIT
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if !valid {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "merge key must contain only ASCII letters, numbers, '-' or '_'",
        ));
    }
    if RESERVED_MERGE_KEYS.contains(&key) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("merge key '{key}' is reserved for runtime injection"),
        ));
    }
    Ok(())
}

/// 纯函数:源配置 + merge 配置 → 候选配置。类型冲突返回 ValidationFailed。
pub fn apply_merge(
    source: &serde_yaml::Value,
    merge: &MergeConfig,
) -> Result<serde_yaml::Value, AppError> {
    merge.validate()?;
    let mut mapping = source.as_mapping().cloned().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        )
    })?;
    for rule in &merge.rules {
        let key = serde_yaml::Value::String(rule.key.clone());
        match &rule.op {
            MergeOp::Override { value } => {
                mapping.insert(key, value.clone());
            }
            MergeOp::Remove => {
                mapping.remove(&key);
            }
            MergeOp::Prepend { items } => {
                let target = take_sequence(&mut mapping, &key, &rule.key, "prepend")?;
                let mut merged = items.clone();
                merged.extend(target);
                mapping.insert(key, serde_yaml::Value::Sequence(merged));
            }
            MergeOp::Append { items } => {
                let mut target = take_sequence(&mut mapping, &key, &rule.key, "append")?;
                target.extend(items.clone());
                mapping.insert(key, serde_yaml::Value::Sequence(target));
            }
            MergeOp::Merge { value } => match mapping.remove(&key) {
                None => {
                    mapping.insert(key, value.clone());
                }
                Some(existing) => {
                    let merged = merge_values(existing, value, &rule.key)?;
                    mapping.insert(key, merged);
                }
            },
        }
    }
    Ok(serde_yaml::Value::Mapping(mapping))
}

/// 在全局 MergeConfig 的 `rules` 序列前部置顶一条分流规则：
/// 自动去重并替换同 `(rule_type, pattern)` 的已有置顶项，使其始终位于最终规则列表最前部。
pub fn upsert_pinned_rule(merge_yaml: &str, rule: &str) -> Result<String, AppError> {
    let identity = crate::domain::rule_identity_key(rule).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "pinned rule must follow TYPE,PATTERN,TARGET format",
        )
    })?;
    let mut merge = parse_merge_yaml(merge_yaml)?;

    // 清理已有 `rules` prepend 块中同键规则，避免重复堆叠或旧目标残留在前部。
    for entry in &mut merge.rules {
        if entry.key == "rules"
            && let MergeOp::Prepend { items } = &mut entry.op
        {
            items.retain(|item| {
                item.as_str()
                    .and_then(crate::domain::rule_identity_key)
                    .is_none_or(|existing| existing != identity)
            });
        }
    }
    let new_item = serde_yaml::Value::String(rule.to_owned());
    // Merge rules execute sequentially: only the very last `rules` operation guarantees
    // top precedence over earlier Prepend/Override/Remove operations.
    let last_rules_index = merge.rules.iter().rposition(|entry| entry.key == "rules");
    if let Some(index) = last_rules_index
        && let MergeOp::Prepend { items } = &mut merge.rules[index].op
    {
        items.insert(0, new_item);
    } else {
        merge.rules.push(MergeRule {
            key: "rules".into(),
            op: MergeOp::Prepend {
                items: vec![new_item],
            },
        });
    }
    merge.validate()?;
    serde_yaml::to_string(&merge).map_err(storage_error)
}

/// 从 MergeConfig 的 `rules` prepend 块中移除与 `rule` 同 `(rule_type, pattern)` 的置顶项。
/// 当用户在当前配置上先固定了某代理组规则、随后又改将同一域名/网段全局固定到内置策略时，
/// 用于清理旧的配置专属置顶项，避免其继续遮蔽更新的全局规则。
pub fn remove_pinned_rule_identity(merge_yaml: &str, rule: &str) -> Result<String, AppError> {
    let identity = crate::domain::rule_identity_key(rule).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "pinned rule must follow TYPE,PATTERN,TARGET format",
        )
    })?;
    let mut merge = parse_merge_yaml(merge_yaml)?;
    for entry in &mut merge.rules {
        if entry.key == "rules"
            && let MergeOp::Prepend { items } = &mut entry.op
        {
            items.retain(|item| {
                item.as_str()
                    .and_then(crate::domain::rule_identity_key)
                    .is_none_or(|existing| existing != identity)
            });
        }
    }
    merge.rules.retain(|entry| {
        !(entry.key == "rules"
            && matches!(&entry.op, MergeOp::Prepend { items } if items.is_empty()))
    });
    merge.validate()?;
    serde_yaml::to_string(&merge).map_err(storage_error)
}

const MAX_PREVIEW_CHANGE_BYTES: usize = 4096;

pub(crate) fn is_sensitive_preview_key(key: &str) -> bool {
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    if compact.contains("passphrase")
        || compact.ends_with("password")
        || compact.ends_with("privatekey")
        || compact.ends_with("publickey")
        || compact.ends_with("presharedkey")
        || compact.ends_with("secret")
        || compact.ends_with("secretkey")
        || compact.ends_with("apikey")
        || compact.ends_with("token")
        || compact == "wsheaders"
        || compact == "httpheaders"
        || compact == "h2headers"
    {
        return true;
    }
    matches!(
        compact.as_str(),
        "password"
            | "uuid"
            | "token"
            | "secret"
            | "externalcontrollersecret"
            | "privatekey"
            | "publickey"
            | "presharedkey"
            | "psk"
            | "username"
            | "users"
            | "tuicserver"
            | "ssconfig"
            | "vmessconfig"
            | "auth"
            | "authentication"
            | "authkey"
            | "authstr"
            | "authpassword"
            | "basicauth"
            | "authorization"
            | "proxyauthorization"
            | "credential"
            | "credentials"
            | "passphrase"
            | "cookie"
            | "headers"
            | "header"
            | "accesskey"
            | "secretkey"
            | "apikey"
            | "clientsecret"
            | "clientkey"
            | "tlskey"
            | "statickey"
            | "tlscryptkey"
            | "shortid"
            | "obfspassword"
            | "url"
            | "urls"
    )
}

fn yaml_key_as_str(key: &serde_yaml::Value) -> Option<&str> {
    match key {
        serde_yaml::Value::String(text) => Some(text.as_str()),
        serde_yaml::Value::Tagged(tagged) => yaml_key_as_str(&tagged.value),
        _ => None,
    }
}

fn is_merge_rule_for_sensitive_key(map: &serde_yaml::Mapping) -> bool {
    let has_op_or_payload = map.contains_key(serde_yaml::Value::String("op".into()))
        || map.contains_key(serde_yaml::Value::String("value".into()))
        || map.contains_key(serde_yaml::Value::String("items".into()));
    if !has_op_or_payload {
        return false;
    }
    map.get(serde_yaml::Value::String("key".into()))
        .and_then(yaml_key_as_str)
        .is_some_and(is_sensitive_preview_key)
}

fn is_dns_url_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "https" | "http" | "tls" | "h3" | "quic" | "doh" | "dot" | "doq"
    )
}

pub(crate) fn redact_dns_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme, _) = trimmed.split_once("://")?;
    if !is_dns_url_scheme(scheme) {
        return None;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return Some("[REDACTED_URL]".into());
    };
    let Some(host) = parsed.host_str() else {
        return Some("[REDACTED_URL]".into());
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    let path = parsed.path();
    let standard_path = matches!(path, "" | "/" | "/dns-query" | "/dns-query/");
    let sensitive_fragment = parsed.fragment().is_some_and(|frag| {
        let lower = frag.to_ascii_lowercase();
        lower.contains("token")
            || lower.contains("secret")
            || lower.contains("key")
            || lower.contains("pass")
            || lower.contains("auth")
    });
    if !has_userinfo && !has_query && standard_path && !sensitive_fragment {
        return Some(trimmed.to_owned());
    }
    let mut out = format!("{}://{host}", parsed.scheme());
    if let Some(port) = parsed.port() {
        out.push_str(&format!(":{port}"));
    }
    if !standard_path {
        out.push_str("/[REDACTED]");
    } else if path == "/dns-query" || path == "/dns-query/" {
        out.push_str("/dns-query");
    } else if path == "/" {
        out.push('/');
    }
    if has_query || (has_userinfo && standard_path) {
        out.push_str("?[REDACTED]");
    }
    if let Some(fragment) = parsed.fragment()
        && !fragment.is_empty()
        && !sensitive_fragment
    {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

pub(crate) fn redact_dns_urls_in_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let mut cursor = 0;
        while cursor < line.len() {
            let rest = &line[cursor..];
            if let Some(delim_idx) = rest.find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '{' | '}')
            }) {
                let token = &rest[..delim_idx];
                if let Some(redacted) = redact_dns_url(token) {
                    out.push_str(&redacted);
                } else {
                    out.push_str(token);
                }
                let ch = rest[delim_idx..].chars().next().unwrap();
                out.push(ch);
                cursor += delim_idx + ch.len_utf8();
            } else {
                if let Some(redacted) = redact_dns_url(rest) {
                    out.push_str(&redacted);
                } else {
                    out.push_str(rest);
                }
                break;
            }
        }
    }
    out
}

pub(crate) fn redact_yaml_value(value: &serde_yaml::Value) -> serde_yaml::Value {
    redact_yaml_value_in_context(value, false)
}

fn redact_yaml_value_in_context(value: &serde_yaml::Value, dns_context: bool) -> serde_yaml::Value {
    match value {
        serde_yaml::Value::Mapping(map) => {
            let sensitive_merge_rule = is_merge_rule_for_sensitive_key(map);
            let mut redacted = serde_yaml::Mapping::with_capacity(map.len());
            for (key, val) in map {
                let key_name = yaml_key_as_str(key);
                let next_key = redact_yaml_value_in_context(key, dns_context);
                let child_dns_context =
                    dns_context || key_name.is_some_and(|name| name.eq_ignore_ascii_case("dns"));
                let next_val = if key_name.is_some_and(is_sensitive_preview_key)
                    || (sensitive_merge_rule && key_name == Some("value"))
                {
                    serde_yaml::Value::String("[REDACTED]".into())
                } else if sensitive_merge_rule && key_name == Some("items") {
                    match val {
                        serde_yaml::Value::Sequence(items) => serde_yaml::Value::Sequence(
                            items
                                .iter()
                                .map(|_| serde_yaml::Value::String("[REDACTED]".into()))
                                .collect(),
                        ),
                        _ => serde_yaml::Value::String("[REDACTED]".into()),
                    }
                } else {
                    redact_yaml_value_in_context(val, child_dns_context)
                };
                redacted.insert(next_key, next_val);
            }
            serde_yaml::Value::Mapping(redacted)
        }
        serde_yaml::Value::Sequence(items) => serde_yaml::Value::Sequence(
            items
                .iter()
                .map(|item| redact_yaml_value_in_context(item, dns_context))
                .collect(),
        ),
        serde_yaml::Value::Tagged(tagged) => {
            serde_yaml::Value::Tagged(Box::new(serde_yaml::value::TaggedValue {
                tag: tagged.tag.clone(),
                value: redact_yaml_value_in_context(&tagged.value, dns_context),
            }))
        }
        serde_yaml::Value::String(text) if dns_context => {
            if let Some(redacted) = redact_dns_url(text) {
                serde_yaml::Value::String(redacted)
            } else if text.contains("://") && (text.contains('@') || text.contains('?')) {
                serde_yaml::Value::String("[REDACTED_URL]".into())
            } else {
                serde_yaml::Value::String(text.clone())
            }
        }
        serde_yaml::Value::String(text)
            if text.contains("://") && (text.contains('@') || text.contains('?')) =>
        {
            serde_yaml::Value::String("[REDACTED_URL]".into())
        }
        other => other.clone(),
    }
}

fn is_redacted_placeholder_str(text: &str) -> bool {
    text.contains("[REDACTED]")
        || text.contains("[REDACTED_URL]")
        || text.contains("[REDACTED_SECRET]")
        || text.contains("[REDACTED TAILSCALE CREDENTIAL]")
}

fn is_redacted_placeholder_value(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(text) => matches!(
            text.as_str(),
            "[REDACTED]"
                | "[REDACTED_URL]"
                | "[REDACTED_SECRET]"
                | "[REDACTED TAILSCALE CREDENTIAL]"
        ),
        serde_yaml::Value::Tagged(tagged) => is_redacted_placeholder_value(&tagged.value),
        _ => false,
    }
}

fn unwrap_yaml_tagged(value: &serde_yaml::Value) -> &serde_yaml::Value {
    match value {
        serde_yaml::Value::Tagged(tagged) => unwrap_yaml_tagged(&tagged.value),
        other => other,
    }
}

fn mapping_str_field<'a>(map: &'a serde_yaml::Mapping, key: &str) -> Option<&'a str> {
    map.get(serde_yaml::Value::String(key.into()))
        .and_then(yaml_key_as_str)
}

fn mapping_server_port(map: &serde_yaml::Mapping) -> Option<(String, u64)> {
    let server = mapping_str_field(map, "server")?;
    let port = map
        .get(serde_yaml::Value::String("port".into()))
        .map(unwrap_yaml_tagged)
        .and_then(serde_yaml::Value::as_u64)?;
    Some((server.to_owned(), port))
}

fn restore_redacted_yaml_value(
    original: &serde_yaml::Value,
    candidate: &mut serde_yaml::Value,
) -> usize {
    if is_redacted_placeholder_value(candidate) {
        *candidate = original.clone();
        return 1;
    }
    let original_unwrapped = unwrap_yaml_tagged(original);
    match (original_unwrapped, candidate) {
        (_, serde_yaml::Value::Tagged(tagged)) => {
            restore_redacted_yaml_value(original_unwrapped, &mut tagged.value)
        }
        (serde_yaml::Value::Mapping(orig_map), serde_yaml::Value::Mapping(cand_map)) => {
            let mut restored = 0;
            for (key, cand_val) in cand_map.iter_mut() {
                let Some(orig_val) = orig_map.get(key) else {
                    continue;
                };
                if is_redacted_placeholder_value(cand_val) {
                    *cand_val = orig_val.clone();
                    restored += 1;
                } else {
                    restored += restore_redacted_yaml_value(orig_val, cand_val);
                }
            }
            restored
        }
        (serde_yaml::Value::Sequence(orig_seq), serde_yaml::Value::Sequence(cand_seq)) => {
            let mut by_name: BTreeMap<&str, &serde_yaml::Value> = BTreeMap::new();
            let mut by_server_port: BTreeMap<(String, u64), &serde_yaml::Value> = BTreeMap::new();
            for item in orig_seq {
                if let Some(map) = unwrap_yaml_tagged(item).as_mapping() {
                    if let Some(name) = mapping_str_field(map, "name") {
                        by_name.insert(name, item);
                    } else if let Some(sp) = mapping_server_port(map) {
                        by_server_port.insert(sp, item);
                    }
                }
            }
            let mut restored = 0;
            for cand_item in cand_seq.iter_mut() {
                let matched_orig = match unwrap_yaml_tagged(cand_item).as_mapping() {
                    Some(map) => {
                        if let Some(name) = mapping_str_field(map, "name") {
                            by_name.get(name).copied()
                        } else if let Some(sp) = mapping_server_port(map) {
                            by_server_port.get(&sp).copied()
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                if let Some(orig_item) = matched_orig {
                    restored += restore_redacted_yaml_value(orig_item, cand_item);
                }
            }
            restored
        }
        _ => 0,
    }
}

fn ensure_no_redacted_placeholders(value: &serde_yaml::Value, path: &str) -> Result<(), AppError> {
    match value {
        serde_yaml::Value::String(text) => {
            if is_redacted_placeholder_str(text) {
                let loc = if path.is_empty() { "<root>" } else { path };
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "YAML contains unresolved redaction placeholder at '{loc}'; keep existing node/provider names unchanged to auto-preserve credentials, or supply real credentials for new or renamed entries"
                    ),
                ));
            }
            Ok(())
        }
        serde_yaml::Value::Mapping(map) => {
            for (key, val) in map {
                let key_display = yaml_key_as_str(key).unwrap_or("<key>");
                let next_path = if path.is_empty() {
                    key_display.to_owned()
                } else {
                    format!("{path}.{key_display}")
                };
                ensure_no_redacted_placeholders(key, &next_path)?;
                ensure_no_redacted_placeholders(val, &next_path)?;
            }
            Ok(())
        }
        serde_yaml::Value::Sequence(items) => {
            for (index, item) in items.iter().enumerate() {
                let label = unwrap_yaml_tagged(item)
                    .as_mapping()
                    .and_then(|map| mapping_str_field(map, "name"))
                    .map(|name| format!("{path}[{name}]"))
                    .unwrap_or_else(|| format!("{path}[{index}]"));
                ensure_no_redacted_placeholders(item, &label)?;
            }
            Ok(())
        }
        serde_yaml::Value::Tagged(tagged) => ensure_no_redacted_placeholders(&tagged.value, path),
        _ => Ok(()),
    }
}

pub(crate) fn restore_and_validate_profile_yaml(
    original_yaml: Option<&str>,
    candidate_yaml: &str,
) -> Result<String, AppError> {
    let mut candidate = parse_yaml_mapping(candidate_yaml)?;
    let restored = if let Some(original_str) = original_yaml {
        let original = parse_yaml_mapping(original_str)?;
        restore_redacted_yaml_value(&original, &mut candidate)
    } else {
        0
    };
    ensure_no_redacted_placeholders(&candidate, "")?;
    if restored > 0 {
        serde_yaml::to_string(&candidate).map_err(storage_error)
    } else {
        Ok(candidate_yaml.to_owned())
    }
}

/// Replace redaction placeholders with Mihomo-schema-compatible dummy values solely for
/// read-only `mihomo -t` validation during `verge_preview_script`. Real secrets never
/// enter this value.
pub(crate) fn sanitize_redacted_value_for_mihomo_check(
    value: &serde_yaml::Value,
) -> serde_yaml::Value {
    match value {
        serde_yaml::Value::Mapping(map) => {
            let mut out = serde_yaml::Mapping::with_capacity(map.len());
            for (key, val) in map {
                let key_name = yaml_key_as_str(key).unwrap_or_default();
                let compact: String = key_name
                    .bytes()
                    .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
                    .map(|byte| byte.to_ascii_lowercase() as char)
                    .collect();
                if is_redacted_placeholder_value(val) {
                    match compact.as_str() {
                        "tuicserver" | "ssconfig" | "vmessconfig" => continue,
                        "authentication" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                                    "redacted:redacted".into(),
                                )]),
                            );
                        }
                        "headers" | "header" | "wsheaders" | "httpheaders" | "h2headers" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
                            );
                        }
                        "url" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "https://redacted.invalid/placeholder".into(),
                                ),
                            );
                        }
                        "urls" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                                    "https://redacted.invalid/placeholder".into(),
                                )]),
                            );
                        }
                        "uuid" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "00000000-0000-0000-0000-000000000000".into(),
                                ),
                            );
                        }
                        "publickey" | "privatekey" | "presharedkey" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
                                ),
                            );
                        }
                        "shortid" => {
                            out.insert(key.clone(), serde_yaml::Value::String("00000000".into()));
                        }
                        _ => {
                            out.insert(key.clone(), val.clone());
                        }
                    }
                } else {
                    out.insert(key.clone(), sanitize_redacted_value_for_mihomo_check(val));
                }
            }
            serde_yaml::Value::Mapping(out)
        }
        serde_yaml::Value::Sequence(items) => serde_yaml::Value::Sequence(
            items
                .iter()
                .map(sanitize_redacted_value_for_mihomo_check)
                .collect(),
        ),
        serde_yaml::Value::Tagged(tagged) => {
            serde_yaml::Value::Tagged(Box::new(serde_yaml::value::TaggedValue {
                tag: tagged.tag.clone(),
                value: sanitize_redacted_value_for_mihomo_check(&tagged.value),
            }))
        }
        serde_yaml::Value::String(text) if text == "[REDACTED_URL]" => {
            serde_yaml::Value::String("https://redacted.invalid/placeholder".into())
        }
        other => other.clone(),
    }
}

pub(crate) fn redact_merge_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    max_chars: usize,
) -> Result<String, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(String::new());
    }
    if matches!(
        serde_yaml::from_str::<serde_yaml::Value>(cleaned),
        Ok(serde_yaml::Value::Null)
    ) {
        return Ok(String::new());
    }
    let (redacted, _, _, _) = redact_yaml_str(cleaned, secret, extra_sensitive, None, max_chars)?;
    Ok(redacted)
}

pub(crate) fn redact_dns_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    max_chars: usize,
) -> Result<String, AppError> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let parsed = parse_yaml_mapping(raw)?;
    let redacted_value = redact_yaml_value_in_context(&parsed, true);
    let rendered = serde_yaml::to_string(&redacted_value).map_err(storage_error)?;
    let scrubbed =
        crate::application::redact_sensitive_text(&rendered, secret, extra_sensitive).into_owned();
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        return Ok(scrubbed);
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    Ok(format!(
        "{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars)"
    ))
}

pub(crate) fn parse_yaml_mapping(raw: &str) -> Result<serde_yaml::Value, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid YAML: {error}"),
        )
    })?;
    if !value.is_mapping() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        ));
    }
    Ok(value)
}

pub(crate) fn summarize_yaml_counts(value: &serde_yaml::Value) -> (usize, usize, usize) {
    let Some(map) = value.as_mapping() else {
        return (0, 0, 0);
    };
    let count_seq = |key: &str| {
        map.get(serde_yaml::Value::String(key.into()))
            .and_then(serde_yaml::Value::as_sequence)
            .map_or(0, Vec::len)
    };
    (
        count_seq("proxies"),
        count_seq("proxy-groups"),
        count_seq("rules"),
    )
}

pub(crate) fn redact_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    section: Option<&str>,
    max_chars: usize,
) -> Result<(String, bool, usize, Vec<String>), AppError> {
    let parsed = parse_yaml_mapping(raw)?;
    let mut top_level_keys: Vec<String> = parsed
        .as_mapping()
        .into_iter()
        .flat_map(|map| map.keys())
        .filter_map(|key| key.as_str().map(str::to_owned))
        .collect();
    top_level_keys.sort();

    let target = if let Some(section_key) = section.map(str::trim).filter(|s| !s.is_empty()) {
        let map = parsed.as_mapping().expect("validated YAML mapping");
        let yaml_key = serde_yaml::Value::String(section_key.to_owned());
        let Some(section_val) = map.get(&yaml_key) else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                format!("top-level YAML section '{section_key}' not found"),
            ));
        };
        let mut wrapper = serde_yaml::Mapping::new();
        wrapper.insert(yaml_key, section_val.clone());
        serde_yaml::Value::Mapping(wrapper)
    } else {
        parsed
    };

    let redacted_value = redact_yaml_value(&target);
    let rendered = serde_yaml::to_string(&redacted_value).map_err(storage_error)?;
    let scrubbed =
        crate::application::redact_sensitive_text(&rendered, secret, extra_sensitive).into_owned();
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        return Ok((scrubbed, false, total_chars, top_level_keys));
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    let hint = if section.map(str::trim).is_some_and(|s| !s.is_empty()) {
        "increase `max_chars` (up to 262144) to inspect more of this section"
    } else {
        "pass `section` to inspect a specific top-level key or increase `max_chars` (up to 262144)"
    };
    Ok((
        format!("{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars; {hint})"),
        true,
        total_chars,
        top_level_keys,
    ))
}

fn ensure_protected_network_keys_unchanged(
    before: &serde_yaml::Value,
    after: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    for key in PROTECTED_AGENT_NETWORK_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        let before_val = before.as_mapping().and_then(|m| m.get(&yaml_key));
        let after_val = after.as_mapping().and_then(|m| m.get(&yaml_key));
        if before_val != after_val {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} would alter protected network setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

fn ensure_no_dangerous_inbound_keys_present(
    value: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    let Some(map) = value.as_mapping() else {
        return Ok(());
    };
    for key in DANGEROUS_AGENT_INBOUND_CONTROL_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        if map.get(&yaml_key).is_some_and(|val| !val.is_null()) {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} is not permitted to configure dangerous inbound/control setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

fn ensure_no_dangerous_inbound_keys_mutated(
    before: &serde_yaml::Value,
    after: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    for key in DANGEROUS_AGENT_INBOUND_CONTROL_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        let before_val = before.as_mapping().and_then(|m| m.get(&yaml_key));
        let after_val = after.as_mapping().and_then(|m| m.get(&yaml_key));
        if after_val.is_some_and(|val| !val.is_null()) && after_val != before_val {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} is not permitted to introduce or modify dangerous inbound/control setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

fn render_redacted_preview_for_key(
    key: &str,
    value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> String {
    if is_sensitive_preview_key(key) {
        return "[REDACTED]".into();
    }
    render_redacted_preview_value(value, secret, extra_sensitive)
}

fn render_redacted_preview_value(
    value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> String {
    let redacted_value = redact_yaml_value(value);
    let rendered = serde_yaml::to_string(&redacted_value).unwrap_or_default();
    let scrubbed =
        crate::application::redact_sensitive_text(rendered.trim_end(), secret, extra_sensitive)
            .into_owned();
    if scrubbed.len() <= MAX_PREVIEW_CHANGE_BYTES {
        return scrubbed;
    }
    let mut end = MAX_PREVIEW_CHANGE_BYTES;
    while end > 0 && !scrubbed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... (truncated)", &scrubbed[..end])
}

fn take_sequence(
    mapping: &mut serde_yaml::Mapping,
    key: &serde_yaml::Value,
    name: &str,
    op: &str,
) -> Result<Vec<serde_yaml::Value>, AppError> {
    match mapping.remove(key) {
        None => Ok(Vec::new()),
        Some(serde_yaml::Value::Sequence(items)) => Ok(items),
        Some(_) => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("merge {op} on '{name}' requires a sequence target"),
        )),
    }
}

fn merge_values(
    existing: serde_yaml::Value,
    incoming: &serde_yaml::Value,
    key: &str,
) -> Result<serde_yaml::Value, AppError> {
    match (existing, incoming) {
        (serde_yaml::Value::Mapping(mut base), serde_yaml::Value::Mapping(patch)) => {
            for (patch_key, patch_value) in patch {
                match base.remove(patch_key) {
                    Some(old) => {
                        let merged = merge_values(old, patch_value, key)?;
                        base.insert(patch_key.clone(), merged);
                    }
                    None => {
                        base.insert(patch_key.clone(), patch_value.clone());
                    }
                }
            }
            Ok(serde_yaml::Value::Mapping(base))
        }
        (serde_yaml::Value::Sequence(mut base), serde_yaml::Value::Sequence(patch)) => {
            for item in patch {
                let name = item.get("name").and_then(serde_yaml::Value::as_str);
                let position = name.and_then(|name| {
                    base.iter().position(|candidate| {
                        candidate.get("name").and_then(serde_yaml::Value::as_str) == Some(name)
                    })
                });
                match position {
                    Some(index) => {
                        base[index] = merge_values(base[index].clone(), item, key)?;
                    }
                    None => base.push(item.clone()),
                }
            }
            Ok(serde_yaml::Value::Sequence(base))
        }
        (existing, incoming)
            if !matches!(
                existing,
                serde_yaml::Value::Mapping(_) | serde_yaml::Value::Sequence(_)
            ) && !matches!(
                incoming,
                serde_yaml::Value::Mapping(_) | serde_yaml::Value::Sequence(_)
            ) =>
        {
            Ok(incoming.clone())
        }
        (existing, incoming) => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "merge key '{key}' type conflict: cannot merge {} into {}",
                yaml_kind(incoming),
                yaml_kind(&existing),
            ),
        )),
    }
}

fn yaml_kind(value: &serde_yaml::Value) -> &'static str {
    match value {
        serde_yaml::Value::Null => "null",
        serde_yaml::Value::Bool(_) => "boolean",
        serde_yaml::Value::Number(_) => "number",
        serde_yaml::Value::String(_) => "string",
        serde_yaml::Value::Sequence(_) => "sequence",
        serde_yaml::Value::Mapping(_) => "mapping",
        serde_yaml::Value::Tagged(_) => "tagged",
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SettingsFile {
    version: u32,
    settings: ApplicationSettings,
    /// Local restart intent, omitted from portable settings exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    system_proxy_enabled: Option<bool>,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            settings: ApplicationSettings::default(),
            system_proxy_enabled: None,
        }
    }
}

impl SettingsFile {
    fn load_checked(path: &Path) -> Result<(Self, bool), AppError> {
        let bytes = match read_bounded(path, SETTINGS_FILE_LIMIT) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), false));
            }
            Err(_) => return Err(storage_error("Cannot read application settings")),
        };
        let raw: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| storage_error("Invalid application settings file"))?;
        let has_legacy_ai = raw.as_object().is_some_and(|obj| obj.contains_key("ai"));
        let file: Self = serde_json::from_value(raw)
            .map_err(|_| storage_error("Invalid application settings file"))?;
        if file.version != SETTINGS_VERSION {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("unsupported settings version {}", file.version),
            ));
        }
        file.settings.validate()?;
        Ok((file, has_legacy_ai))
    }

    fn load(path: &Path) -> Result<Self, AppError> {
        Self::load_checked(path).map(|(file, _)| file)
    }

    pub(crate) fn persist(&self, path: &Path) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(self).map_err(storage_error)?;
        if bytes.len() > SETTINGS_FILE_LIMIT {
            return Err(storage_error("Application settings file is too large"));
        }
        atomic_write_private(path, &bytes).map_err(storage_error)
    }
}

/// Serialize read-modify-write operations on `settings.json`.
/// The stable lock file must not be renamed with settings.json.
pub(crate) fn with_settings_file<T>(
    directory: &Path,
    update: impl FnOnce(&mut SettingsFile, &Path) -> Result<T, AppError>,
) -> Result<T, AppError> {
    use fs2::FileExt;
    fs::create_dir_all(directory).map_err(storage_error)?;
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(directory.join("settings.lock"))
        .map_err(storage_error)?;
    lock.lock_exclusive().map_err(storage_error)?;
    let path = directory.join("settings.json");
    let mut file = SettingsFile::load(&path)?;
    update(&mut file, &path)
}

/// 逐字段(old→new)差异列表,供导入前预览。按 JSON 顶层键比较,
/// ApplicationSettings 新增字段时自动纳入。
pub fn diff_application_settings(
    current: &ApplicationSettings,
    incoming: &ApplicationSettings,
) -> Vec<SettingsFieldChange> {
    let current = serde_json::to_value(current).unwrap_or_default();
    let incoming = serde_json::to_value(incoming).unwrap_or_default();
    let (Some(current), Some(incoming)) = (current.as_object(), incoming.as_object()) else {
        return Vec::new();
    };
    let mut changes = incoming
        .iter()
        .filter(|(field, new)| current.get(*field) != Some(*new))
        .map(|(field, new)| SettingsFieldChange {
            field: field.clone(),
            old: current
                .get(field)
                .map_or_else(|| "null".into(), render_json_value),
            new: render_json_value(new),
        })
        .collect::<Vec<_>>();
    changes.sort_by(|left, right| left.field.cmp(&right.field));
    changes
}

fn render_json_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct FileSettingsStore {
    path: PathBuf,
    settings: ApplicationSettings,
    system_proxy_enabled: bool,
}

impl FileSettingsStore {
    pub fn open(data_directory: impl AsRef<Path>) -> Result<Self, AppError> {
        let directory = data_directory.as_ref();
        let path = directory.join("settings.json");
        let (mut file, has_legacy_ai) = SettingsFile::load_checked(&path)?;
        if has_legacy_ai {
            let (settings, system_proxy_enabled) =
                with_settings_file(directory, |latest, latest_path| {
                    latest.persist(latest_path)?;
                    Ok((latest.settings.clone(), latest.system_proxy_enabled))
                })?;
            file.settings = settings;
            file.system_proxy_enabled = system_proxy_enabled;
        }
        Ok(Self {
            path,
            settings: file.settings,
            system_proxy_enabled: file.system_proxy_enabled.unwrap_or(false),
        })
    }

    pub fn get(&self) -> &ApplicationSettings {
        &self.settings
    }

    pub fn update(&mut self, settings: ApplicationSettings) -> Result<(), AppError> {
        settings.validate()?;
        with_settings_file(self.path.parent().unwrap(), |file, path| {
            file.settings = settings.clone();
            file.persist(path)
        })?;
        self.settings = settings;
        Ok(())
    }

    pub(crate) fn system_proxy_enabled(&self) -> bool {
        self.system_proxy_enabled
    }

    pub(crate) fn set_system_proxy_enabled(&mut self, enabled: bool) -> Result<(), AppError> {
        if self.system_proxy_enabled != enabled {
            with_settings_file(self.path.parent().unwrap(), |file, path| {
                file.system_proxy_enabled = Some(enabled);
                file.persist(path)
            })?;
            self.system_proxy_enabled = enabled;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    selected: Option<ProfileId>,
    profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    global_merge_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    profile_merge_enabled: BTreeMap<String, bool>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: MANIFEST_VERSION,
            selected: None,
            profiles: Vec::new(),
            global_merge_enabled: None,
            profile_merge_enabled: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileProfileStore {
    root: PathBuf,
    manifest: Manifest,
    merge: MergeConfig,
    merge_draft: MergeConfig,
    profile_merges: BTreeMap<String, MergeConfig>,
    profile_merge_drafts: BTreeMap<String, MergeConfig>,
    network: Option<crate::domain::CoreNetworkSettings>,
    internal_socket: Option<PathBuf>,
    keychain_service: Option<String>,
    runtime_tun: Option<bool>,
    tun_device: Option<(String, bool)>,
    tap_injection: Option<crate::tap::TapRuntimeInjection>,
    dev_mode: bool,
    profile_instances: BTreeMap<String, (u64, i64)>,
    next_profile_instance: u64,
}

impl FileProfileStore {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        Self::open_inner(root.into(), None)
    }

    pub fn open_with_keychain(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        Self::open_inner(root.into(), Some("com.zzzgydi.verge.network".into()))
    }

    pub fn open_for_channel(
        root: impl Into<PathBuf>,
        channel: crate::identity::AppChannel,
    ) -> Result<Self, AppError> {
        let mut store = Self::open_inner(root.into(), Some(channel.network_service().into()))?;
        store.dev_mode = channel.is_dev();
        Ok(store)
    }

    fn open_inner(root: PathBuf, keychain_service: Option<String>) -> Result<Self, AppError> {
        fs::create_dir_all(root.join("profiles")).map_err(storage_error)?;
        fs::create_dir_all(root.join("snapshots")).map_err(storage_error)?;
        fs::create_dir_all(root.join("candidates")).map_err(storage_error)?;
        fs::create_dir_all(root.join("runtime")).map_err(storage_error)?;
        let path = root.join("profiles.json");
        let manifest = if path.exists() {
            let bytes = fs::read(&path).map_err(storage_error)?;
            let manifest: Manifest = serde_json::from_slice(&bytes).map_err(storage_error)?;
            validate_manifest(&manifest)?;
            manifest
        } else {
            Manifest::default()
        };
        let merge_path = root.join("merge.yaml");
        let merge_draft = if merge_path.exists() {
            let bytes = fs::read_to_string(&merge_path).map_err(storage_error)?;
            parse_merge_yaml(&bytes).map_err(|error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("invalid merge config: {}", error.message),
                )
            })?
        } else {
            MergeConfig::default()
        };
        let global_enabled = manifest
            .global_merge_enabled
            .unwrap_or(!merge_draft.rules.is_empty());
        let merge = if global_enabled {
            merge_draft.clone()
        } else {
            MergeConfig::default()
        };
        let mut profile_merges = BTreeMap::new();
        let mut profile_merge_drafts = BTreeMap::new();
        for profile in &manifest.profiles {
            let merge_file = root
                .join("profile-merges")
                .join(format!("{}.yaml", profile.id.as_str()));
            let legacy_pinned_file = root
                .join("profile-pinned")
                .join(format!("{}.yaml", profile.id.as_str()));
            let mut profile_merge = if merge_file.exists() {
                let content = fs::read_to_string(&merge_file).map_err(storage_error)?;
                parse_merge_yaml(&content).map_err(|error| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!("invalid profile merge config: {}", error.message),
                    )
                })?
            } else {
                MergeConfig::default()
            };
            if legacy_pinned_file.exists() {
                match migrate_legacy_profile_pinned_into(
                    &root,
                    &merge_file,
                    &legacy_pinned_file,
                    &mut profile_merge,
                ) {
                    Ok(()) => {}
                    Err(error) => {
                        eprintln!(
                            "warning: skipping legacy profile-pinned migration for '{}': {}",
                            profile.id.as_str(),
                            error.message
                        );
                    }
                }
            }
            if !profile_merge.rules.is_empty() {
                let key = profile.id.as_str().to_owned();
                let enabled = manifest
                    .profile_merge_enabled
                    .get(&key)
                    .copied()
                    .unwrap_or(true);
                if enabled {
                    profile_merges.insert(key.clone(), profile_merge.clone());
                }
                profile_merge_drafts.insert(key, profile_merge);
            }
        }
        let network = network::load(&root, keychain_service.as_deref())?;
        let mut profile_instances = BTreeMap::new();
        let mut next_profile_instance = 0u64;
        for profile in &manifest.profiles {
            next_profile_instance = next_profile_instance.saturating_add(1);
            profile_instances.insert(
                profile.id.as_str().to_owned(),
                (next_profile_instance, profile.updated_at),
            );
        }
        Ok(Self {
            root,
            manifest,
            merge,
            merge_draft,
            profile_merges,
            profile_merge_drafts,
            network,
            internal_socket: None,
            keychain_service,
            runtime_tun: None,
            tun_device: None,
            tap_injection: None,
            dev_mode: false,
            profile_instances,
            next_profile_instance,
        })
    }

    pub fn set_tap_injection(&mut self, injection: Option<crate::tap::TapRuntimeInjection>) {
        self.tap_injection = injection;
    }

    pub fn tap_injection(&self) -> Option<&crate::tap::TapRuntimeInjection> {
        self.tap_injection.as_ref()
    }

    pub(crate) fn profile_instance_meta(&self, id: &ProfileId) -> Option<(u64, i64)> {
        self.profile_instances.get(id.as_str()).copied()
    }

    pub fn list(&self) -> &[Profile] {
        &self.manifest.profiles
    }

    pub fn selected(&self) -> Option<&ProfileId> {
        self.manifest.selected.as_ref()
    }

    pub fn yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        self.require_profile(id)?;
        fs::read_to_string(self.profile_path(id)).map_err(storage_error)
    }

    pub fn yaml_path(&self, id: &ProfileId) -> Result<PathBuf, AppError> {
        self.require_profile(id)?;
        Ok(self.profile_path(id))
    }

    pub fn merge(&self) -> &MergeConfig {
        &self.merge
    }

    /// 判断全局覆写（Global Merge）是否处于启用状态。
    pub fn global_merge_enabled(&self) -> bool {
        self.manifest
            .global_merge_enabled
            .unwrap_or(!self.merge_draft.rules.is_empty())
    }

    /// 返回清单中显式记录的全局覆写启用覆盖值（`None` 表示尚未显式切换，按草稿非空默认生效）。
    pub fn global_merge_enabled_override(&self) -> Option<bool> {
        self.manifest.global_merge_enabled
    }

    fn sync_effective_global_merge(&mut self) {
        self.merge = if self.global_merge_enabled() {
            self.merge_draft.clone()
        } else {
            MergeConfig::default()
        };
    }

    /// 设置或清除清单中的全局覆写启用覆盖值；禁用时保留磁盘上的 `merge.yaml` 草稿但编译跳过。
    pub fn set_merge_enabled_override(&mut self, enabled: Option<bool>) -> Result<(), AppError> {
        for profile in self.list() {
            self.protect_compilation(&profile.id)?;
        }
        let previous_flag = self.manifest.global_merge_enabled;
        let previous_effective = self.merge.clone();
        self.manifest.global_merge_enabled = enabled;
        self.sync_effective_global_merge();
        if let Err(error) = self.save_manifest() {
            self.manifest.global_merge_enabled = previous_flag;
            self.merge = previous_effective;
            return Err(error);
        }
        Ok(())
    }

    /// 独立切换全局覆写启用状态；禁用时保留磁盘上的 `merge.yaml` 草稿但编译跳过。
    pub fn set_merge_enabled(&mut self, enabled: bool) -> Result<(), AppError> {
        self.set_merge_enabled_override(Some(enabled))
    }

    /// 供界面编辑的 merge 配置 YAML 文本（始终返回磁盘草稿，不受启用开关影响）。
    pub fn merge_yaml(&self) -> Result<String, AppError> {
        serde_yaml::to_string(&self.merge_draft).map_err(storage_error)
    }

    /// 解析并校验 merge 配置 YAML,原子写入后替换内存副本;失败时保持原配置。
    pub fn set_merge_yaml(&mut self, yaml: &str) -> Result<(), AppError> {
        let merge = parse_merge_yaml(yaml)?;
        let bytes = serde_yaml::to_string(&merge).map_err(storage_error)?;
        for profile in self.list() {
            self.protect_compilation(&profile.id)?;
        }
        let previous_draft = std::mem::replace(&mut self.merge_draft, merge);
        let previous_effective = self.merge.clone();
        self.sync_effective_global_merge();
        if let Err(error) = atomic_write(&self.root.join("merge.yaml"), bytes.as_bytes()) {
            self.merge_draft = previous_draft;
            self.merge = previous_effective;
            return Err(storage_error(error));
        }
        Ok(())
    }

    /// 读取单个配置的生效中专属覆写（Profile Merge）；未配置或已禁用时返回空 MergeConfig。
    pub fn profile_merge(&self, id: &ProfileId) -> MergeConfig {
        self.profile_merges
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    /// 读取单个配置保存在磁盘上的专属覆写草稿（不受启用开关影响）。
    pub fn profile_merge_draft(&self, id: &ProfileId) -> MergeConfig {
        self.profile_merge_drafts
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    /// 判断单个配置是否启用了专属覆写（Profile Merge）。
    pub fn profile_merge_enabled(&self, id: &ProfileId) -> bool {
        self.manifest
            .profile_merge_enabled
            .get(id.as_str())
            .copied()
            .unwrap_or_else(|| {
                self.profile_merge_drafts
                    .get(id.as_str())
                    .is_some_and(|merge| !merge.rules.is_empty())
            })
    }

    /// 返回清单中显式记录的单配置覆写启用覆盖值（`None` 表示尚未显式切换）。
    pub fn profile_merge_enabled_override(&self, id: &ProfileId) -> Option<bool> {
        self.manifest
            .profile_merge_enabled
            .get(id.as_str())
            .copied()
    }

    fn sync_effective_profile_merge(&mut self, id: &ProfileId) {
        let key = id.as_str();
        if self.profile_merge_enabled(id)
            && let Some(draft) = self.profile_merge_drafts.get(key)
            && !draft.rules.is_empty()
        {
            self.profile_merges.insert(key.to_owned(), draft.clone());
        } else {
            self.profile_merges.remove(key);
        }
    }

    /// 设置或清除清单中单个配置专属覆写的启用覆盖值；禁用时保留磁盘草稿但编译跳过。
    pub fn set_profile_merge_enabled_override(
        &mut self,
        id: &ProfileId,
        enabled: Option<bool>,
    ) -> Result<(), AppError> {
        self.require_profile(id)?;
        self.protect_compilation(id)?;
        let key = id.as_str().to_owned();
        let previous_flag = match enabled {
            Some(flag) => self
                .manifest
                .profile_merge_enabled
                .insert(key.clone(), flag),
            None => self.manifest.profile_merge_enabled.remove(&key),
        };
        let previous_effective = self.profile_merges.get(&key).cloned();
        self.sync_effective_profile_merge(id);
        if let Err(error) = self.save_manifest() {
            match previous_flag {
                Some(prev) => {
                    self.manifest
                        .profile_merge_enabled
                        .insert(key.clone(), prev);
                }
                None => {
                    self.manifest.profile_merge_enabled.remove(&key);
                }
            }
            match previous_effective {
                Some(prev) => {
                    self.profile_merges.insert(key, prev);
                }
                None => {
                    self.profile_merges.remove(&key);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// 独立切换单个配置专属覆写的启用状态；禁用时保留磁盘上的 YAML 草稿但编译跳过。
    pub fn set_profile_merge_enabled(
        &mut self,
        id: &ProfileId,
        enabled: bool,
    ) -> Result<(), AppError> {
        self.set_profile_merge_enabled_override(id, Some(enabled))
    }

    /// 读取单个配置的专属覆写（Profile Merge）YAML 文本（始终返回磁盘草稿）。
    pub fn profile_merge_yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        self.require_profile(id)?;
        serde_yaml::to_string(&self.profile_merge_draft(id)).map_err(storage_error)
    }

    /// 校验并原子持久化单个配置的专属覆写（Profile Merge）；规则列表为空时清理磁盘文件。
    pub fn set_profile_merge(
        &mut self,
        id: &ProfileId,
        merge: MergeConfig,
    ) -> Result<(), AppError> {
        self.require_profile(id)?;
        merge.validate()?;
        self.protect_compilation(id)?;
        let path = self.profile_merge_path(id);
        let key = id.as_str().to_owned();
        if merge.rules.is_empty() {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(storage_error(error)),
            }
            self.profile_merge_drafts.remove(&key);
            self.sync_effective_profile_merge(id);
            return Ok(());
        }
        fs::create_dir_all(self.root.join("profile-merges")).map_err(storage_error)?;
        let bytes = serde_yaml::to_string(&merge).map_err(storage_error)?;
        let previous_draft = self.profile_merge_drafts.insert(key.clone(), merge);
        let previous_effective = self.profile_merges.get(&key).cloned();
        self.sync_effective_profile_merge(id);
        if let Err(error) = atomic_write(&path, bytes.as_bytes()) {
            match previous_draft {
                Some(prev) => {
                    self.profile_merge_drafts.insert(key.clone(), prev);
                }
                None => {
                    self.profile_merge_drafts.remove(&key);
                }
            }
            match previous_effective {
                Some(prev) => {
                    self.profile_merges.insert(key, prev);
                }
                None => {
                    self.profile_merges.remove(&key);
                }
            }
            return Err(storage_error(error));
        }
        Ok(())
    }

    /// 解析 YAML 并持久化单个配置的专属覆写（Profile Merge）。
    pub fn set_profile_merge_yaml(&mut self, id: &ProfileId, yaml: &str) -> Result<(), AppError> {
        let merge = parse_merge_yaml(yaml)?;
        self.set_profile_merge(id, merge)
    }

    /// 源配置 → 全局覆写 → 配置覆写 → 全局脚本 → 配置脚本 → 网络/系统注入，供界面预览。
    pub fn merged_yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        let value = self.effective_value(id)?;
        serde_yaml::to_string(&value).map_err(storage_error)
    }

    /// 预览候选 Global Merge 草稿（始终按启用状态模拟候选草稿，同时尊重目标配置当前的 Profile Merge 启用状态，不落盘）。
    pub fn preview_merge(&self, id: &ProfileId, yaml: &str) -> Result<String, AppError> {
        let merge = parse_merge_yaml(yaml)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &self.yaml(id)?,
                &merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0;
        let value = self.apply_network(compiled)?;
        serde_yaml::to_string(&value).map_err(storage_error)
    }

    /// 预览将候选 Profile Merge 应用到单个配置后的完整合并结果（不落盘）。
    pub fn preview_profile_merge(&self, id: &ProfileId, yaml: &str) -> Result<String, AppError> {
        Ok(self.preview_profile_merge_compiled(id, yaml)?.1)
    }

    /// 预览候选 Profile Merge 草稿（始终按启用状态模拟候选草稿，同时尊重当前 Global Merge 启用状态）：
    /// 返回（脚本执行后/系统注入前的值，含网络与系统注入的最终 YAML）。
    pub(crate) fn preview_profile_merge_compiled(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<(serde_yaml::Value, String), AppError> {
        self.require_profile(id)?;
        let profile_merge = parse_merge_yaml(yaml)?;
        let post_script = self
            .compile(
                id,
                &self.yaml(id)?,
                &self.merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0;
        let value = self.apply_network(post_script.clone())?;
        let rendered = serde_yaml::to_string(&value).map_err(storage_error)?;
        Ok((post_script, rendered))
    }

    /// 计算脚本执行前的合并结果（Subscription Source → Global Merge → candidate Profile Merge）。
    pub(crate) fn preview_profile_merge_pre_script(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<serde_yaml::Value, AppError> {
        self.require_profile(id)?;
        let profile_merge = parse_merge_yaml(yaml)?;
        let source: serde_yaml::Value =
            serde_yaml::from_str(&self.yaml(id)?).map_err(storage_error)?;
        let after_global = apply_merge(&source, &self.merge)?;
        apply_merge(&after_global, &profile_merge)
    }

    /// Enforce agent-connection restrictions on `UpdateMergeConfig` (both structured Verge
    /// `MergeConfig` and standard Clash/Mihomo override YAML): blocks adding/modifying/removing
    /// non-allowlisted network/core merge rules, enforces reserved-key checks, and verifies
    /// effective network/listener/DNS/TUN fields do not change for any profile.
    pub fn validate_agent_merge_update(&self, yaml: &str) -> Result<(), AppError> {
        let next_merge = parse_merge_yaml(yaml)?;
        let current_restricted: Vec<&MergeRule> = self
            .merge_draft
            .rules
            .iter()
            .filter(|rule| !AGENT_ALLOWED_MERGE_KEYS.contains(&rule.key.as_str()))
            .collect();
        let next_restricted: Vec<&MergeRule> = next_merge
            .rules
            .iter()
            .filter(|rule| !AGENT_ALLOWED_MERGE_KEYS.contains(&rule.key.as_str()))
            .collect();
        if current_restricted != next_restricted {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "agent merge writes may only add, modify, or remove safe routing/runtime keys; network, listener, DNS, TUN, and core settings are restricted",
            ));
        }
        for profile in self.list() {
            let current_value = self.effective_value(&profile.id)?;
            let profile_merge = self.profile_merge(&profile.id);
            let next_value = self.apply_network(
                self.compile(
                    &profile.id,
                    &self.yaml(&profile.id)?,
                    &next_merge,
                    &profile_merge,
                    CompileMode::MergePreview,
                )?
                .0,
            )?;
            ensure_protected_network_keys_unchanged(
                &current_value,
                &next_value,
                "agent merge write",
                &profile.name,
            )?;
        }
        Ok(())
    }

    /// Enforce agent-connection restrictions on per-profile `Profile Merge` mutations
    /// (including Agent `PinConnectionRule`, `PreviewPinConnectionRule`, and MCP `ProfileMergeConfig` undo):
    /// blocks adding/modifying/removing non-allowlisted keys and verifies that effective protected
    /// network/listener/DNS/TUN/inbound fields do not change even when JS scripts are enabled.
    pub fn validate_agent_profile_merge_update(
        &self,
        id: &ProfileId,
        yaml: &str,
        action: &str,
    ) -> Result<(), AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let current_merge = self.profile_merge_draft(id);
        let next_merge = parse_merge_yaml(yaml)?;
        let current_restricted: Vec<&MergeRule> = current_merge
            .rules
            .iter()
            .filter(|rule| !AGENT_ALLOWED_MERGE_KEYS.contains(&rule.key.as_str()))
            .collect();
        let next_restricted: Vec<&MergeRule> = next_merge
            .rules
            .iter()
            .filter(|rule| !AGENT_ALLOWED_MERGE_KEYS.contains(&rule.key.as_str()))
            .collect();
        if current_restricted != next_restricted {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "agent profile merge writes may only add, modify, or remove safe routing/runtime keys; network, listener, DNS, TUN, and core settings are restricted",
            ));
        }
        let current_value = self.effective_value_ephemeral(id)?;
        let next_value = self.apply_network(
            self.compile_ephemeral(id, &self.yaml(id)?, &self.merge, &next_merge, None)?
                .0,
        )?;
        ensure_no_dangerous_inbound_keys_mutated(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        ensure_protected_network_keys_unchanged(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        Ok(())
    }

    /// Enforce agent-connection restrictions on switching active profiles:
    /// blocks switching if the target profile would alter any protected network/controller/DNS/TUN field
    /// relative to the currently active compiled configuration.
    pub fn validate_agent_profile_switch(&self, target_id: &ProfileId) -> Result<(), AppError> {
        let target = self
            .list()
            .iter()
            .find(|p| &p.id == target_id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let target_value = self.effective_value(target_id)?;
        if let Some(current_id) = self.selected() {
            if current_id == target_id {
                return Ok(());
            }
            let current_value = self.effective_value(current_id)?;
            ensure_protected_network_keys_unchanged(
                &current_value,
                &target_value,
                "agent profile switch",
                &target.name,
            )?;
        } else {
            let baseline = self.apply_network(serde_yaml::Value::Mapping(Default::default()))?;
            ensure_protected_network_keys_unchanged(
                &baseline,
                &target_value,
                "agent profile switch",
                &target.name,
            )?;
        }
        Ok(())
    }

    /// Enforce agent-connection restrictions on refreshing remote subscription YAML:
    /// blocks committing fetched YAML if it would alter any protected network/controller/DNS/TUN field.
    pub fn validate_agent_profile_yaml_update(
        &self,
        id: &ProfileId,
        next_yaml: &str,
    ) -> Result<(), AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let current_value = self.effective_value(id)?;
        let profile_merge = self.profile_merge(id);
        let next_value = self.apply_network(
            self.compile(
                id,
                next_yaml,
                &self.merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0,
        )?;
        ensure_protected_network_keys_unchanged(
            &current_value,
            &next_value,
            "agent profile refresh",
            &profile.name,
        )
    }

    pub(crate) fn validate_agent_create_local_profile(
        &self,
        id: &ProfileId,
        name: &str,
        yaml: &str,
        activate: bool,
    ) -> Result<serde_yaml::Value, AppError> {
        let parsed = parse_yaml_mapping(yaml)?;
        ensure_no_dangerous_inbound_keys_present(&parsed, "agent local profile creation", name)?;
        let mut merged = apply_merge(&parsed, &self.merge)?;
        if let Some(global_script) = self.script(None)?.active {
            let transformed = crate::script::transform(id, name, &merged, vec![global_script])?;
            merged = serde_yaml::from_str(&transformed.yaml).map_err(storage_error)?;
        }
        let compiled = self.apply_network(merged)?;
        let empty_merged =
            apply_merge(&serde_yaml::Value::Mapping(Default::default()), &self.merge)?;
        let baseline_after_network = self.apply_network(empty_merged)?;
        ensure_no_dangerous_inbound_keys_mutated(
            &baseline_after_network,
            &compiled,
            "agent local profile creation",
            name,
        )?;
        if activate {
            let baseline = if let Some(current_id) = self.selected() {
                self.effective_value_ephemeral(current_id)?
            } else {
                self.apply_network(serde_yaml::Value::Mapping(Default::default()))?
            };
            ensure_protected_network_keys_unchanged(
                &baseline,
                &compiled,
                "agent local profile activation",
                name,
            )?;
        }
        Ok(compiled)
    }

    pub(crate) fn validate_agent_profile_yaml_write(
        &self,
        id: &ProfileId,
        next_yaml: &str,
    ) -> Result<serde_yaml::Value, AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let previous_raw = parse_yaml_mapping(&self.yaml(id)?)?;
        let next_raw = parse_yaml_mapping(next_yaml)?;
        ensure_no_dangerous_inbound_keys_mutated(
            &previous_raw,
            &next_raw,
            "agent profile YAML update",
            &profile.name,
        )?;
        let before_effective = self.effective_value_ephemeral(id)?;
        let profile_merge = self.profile_merge(id);
        let after_effective = self.apply_network(
            self.compile_ephemeral(id, next_yaml, &self.merge, &profile_merge, None)?
                .0,
        )?;
        ensure_no_dangerous_inbound_keys_mutated(
            &before_effective,
            &after_effective,
            "agent profile YAML update",
            &profile.name,
        )?;
        if self.selected() == Some(id) {
            ensure_protected_network_keys_unchanged(
                &before_effective,
                &after_effective,
                "agent profile YAML update",
                &profile.name,
            )?;
        }
        Ok(after_effective)
    }

    pub(crate) fn validate_agent_script_write(
        &self,
        scope: Option<&ProfileId>,
        script: &str,
        enabled: bool,
    ) -> Result<Vec<(ProfileId, serde_yaml::Value, serde_yaml::Value)>, AppError> {
        if !script.trim().is_empty() {
            crate::script::validate_source(script)?;
        }
        let affected: Vec<Profile> = match scope {
            Some(target_id) => vec![
                self.list()
                    .iter()
                    .find(|p| &p.id == target_id)
                    .cloned()
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?,
            ],
            None => self.list().to_vec(),
        };
        if affected.is_empty() && !script.trim().is_empty() {
            let synthetic_id = ProfileId::parse("global-validation")?;
            let synthetic_yaml = parse_yaml_mapping("mode: rule\n")?;
            crate::script::transform(
                &synthetic_id,
                "global-validation",
                &synthetic_yaml,
                vec![script.to_owned()],
            )?;
            return Ok(Vec::new());
        }
        let action = if scope.is_some() {
            "agent profile script update"
        } else {
            "agent global script update"
        };
        let mut results = Vec::with_capacity(affected.len());
        for profile in &affected {
            let before_effective = self.effective_value_ephemeral(&profile.id)?;
            let source_yaml = self.yaml(&profile.id)?;
            let profile_merge = self.profile_merge(&profile.id);
            if !enabled && !script.trim().is_empty() {
                // Validate candidate draft syntax and sandbox execution before touching active state.
                self.compile_ephemeral(
                    &profile.id,
                    &source_yaml,
                    &self.merge,
                    &profile_merge,
                    Some((scope, Some(script))),
                )?;
            }
            let after_effective = self.apply_network(
                self.compile_ephemeral(
                    &profile.id,
                    &source_yaml,
                    &self.merge,
                    &profile_merge,
                    Some((scope, enabled.then_some(script))),
                )?
                .0,
            )?;
            ensure_no_dangerous_inbound_keys_mutated(
                &before_effective,
                &after_effective,
                action,
                &profile.name,
            )?;
            if self.selected() == Some(&profile.id) {
                ensure_protected_network_keys_unchanged(
                    &before_effective,
                    &after_effective,
                    action,
                    &profile.name,
                )?;
            }
            results.push((profile.id.clone(), before_effective, after_effective));
        }
        Ok(results)
    }

    /// Compute a redacted diff of only the top-level keys changed by a candidate merge YAML.
    /// Unchanged sections (such as `proxies` and `proxy-providers`) are never included, and any
    /// credential fields or provider URLs inside changed sections are recursively scrubbed.
    pub fn preview_merge_diff(
        &self,
        id: &ProfileId,
        yaml: &str,
        secret: &str,
        extra_sensitive: &[&str],
    ) -> Result<crate::domain::MergePreviewDiff, AppError> {
        let next_merge = parse_merge_yaml(yaml)?;
        let current_value = self.effective_value(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &self.yaml(id)?,
                &next_merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0;
        let next_value = self.apply_network(compiled)?;
        Ok(build_redacted_merge_diff(
            id,
            &current_value,
            &next_value,
            secret,
            extra_sensitive,
        ))
    }

    pub fn preview_profile_merge_diff(
        &self,
        id: &ProfileId,
        yaml: &str,
        secret: &str,
        extra_sensitive: &[&str],
    ) -> Result<crate::domain::MergePreviewDiff, AppError> {
        let next_profile_merge = parse_merge_yaml(yaml)?;
        let current_value = self.effective_value(id)?;
        let compiled = self
            .compile(
                id,
                &self.yaml(id)?,
                &self.merge,
                &next_profile_merge,
                CompileMode::MergePreview,
            )?
            .0;
        let next_value = self.apply_network(compiled)?;
        Ok(build_redacted_merge_diff(
            id,
            &current_value,
            &next_value,
            secret,
            extra_sensitive,
        ))
    }

    /// Preserve the proxy-group order declared by the selected source and Merge config.
    pub fn proxy_group_order(&self) -> Result<Vec<String>, AppError> {
        Ok(self.proxy_snapshot_metadata()?.group_order)
    }

    /// Extract declared group ordering and Tailscale `exit-node` metadata from the active config.
    pub fn proxy_snapshot_metadata(&self) -> Result<ProxySnapshotMetadata, AppError> {
        let Some(id) = self.selected() else {
            return Ok(ProxySnapshotMetadata::default());
        };
        let value = self.effective_value(id)?;
        let group_order = value
            .get("proxy-groups")
            .and_then(serde_yaml::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("name").and_then(serde_yaml::Value::as_str))
            .map(str::to_owned)
            .collect();
        let tailscale_exit_nodes = tailscale::exit_node_map(&value);
        Ok(ProxySnapshotMetadata {
            group_order,
            tailscale_exit_nodes,
        })
    }

    /// Read Tailscale `exit-node` configuration for the running config, falling back to effective YAML.
    pub(crate) fn tailscale_exit_nodes(&self) -> std::collections::HashMap<String, bool> {
        if let Ok(bytes) = self.runtime_bytes()
            && let Ok(yaml) = serde_yaml::from_slice::<serde_yaml::Value>(&bytes)
        {
            return tailscale::exit_node_map(&yaml);
        }
        self.proxy_snapshot_metadata()
            .map(|meta| meta.tailscale_exit_nodes)
            .unwrap_or_default()
    }

    /// Preferred proxy group ordering for Auto Smart Failover in Rule mode:
    /// prioritizes the active profile's `MATCH,<target>` default route group (if any),
    /// followed by the declared `proxy-groups` order.
    pub fn primary_route_groups(&self) -> Vec<String> {
        let Some(id) = self.selected() else {
            return Vec::new();
        };
        let Ok(value) = self.effective_value(id) else {
            return Vec::new();
        };
        let mut order = Vec::new();
        if let Some(rules) = value.get("rules").and_then(serde_yaml::Value::as_sequence) {
            for item in rules {
                if let Some(line) = item.as_str() {
                    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                    if parts.len() >= 2
                        && parts[0].eq_ignore_ascii_case("MATCH")
                        && !parts[1].is_empty()
                    {
                        let target = parts[1].to_owned();
                        if !order.contains(&target) {
                            order.push(target);
                        }
                        break;
                    }
                }
            }
        }
        for name in value
            .get("proxy-groups")
            .and_then(serde_yaml::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("name").and_then(serde_yaml::Value::as_str))
        {
            if !order.iter().any(|existing| existing == name) {
                order.push(name.to_owned());
            }
        }
        order
    }

    /// 合并后的配置写入独立候选文件,供无运行凭据时的内核校验使用。
    pub fn prepare_merge_candidate(&self, id: &ProfileId) -> Result<CandidateConfig, AppError> {
        self.require_profile(id)?;
        let yaml = self.merged_yaml(id)?;
        let path = self
            .root
            .join("candidates")
            .join(format!("{}.merge.yaml", id.as_str()));
        atomic_write(&path, yaml.as_bytes()).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    /// Subscription Source → Global Merge → Profile Merge → Global Script → Profile Script → System Inject / network overrides.
    pub(crate) fn effective_value(&self, id: &ProfileId) -> Result<serde_yaml::Value, AppError> {
        let source = self.yaml(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &source,
                &self.merge,
                &profile_merge,
                CompileMode::Runtime,
            )?
            .0;
        self.apply_network(compiled)
    }

    pub fn materialize_runtime(
        &self,
        id: &ProfileId,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<PathBuf, AppError> {
        let source = self.yaml(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &source,
                &self.merge,
                &profile_merge,
                CompileMode::Runtime,
            )?
            .0;
        let runtime = self.render_compiled_runtime(&compiled, controller, secret)?;
        let path = self.root.join("runtime-config.yaml");
        atomic_write_private(&path, runtime.as_bytes()).map_err(storage_error)?;
        Ok(path)
    }

    pub fn system_proxy_mixed_endpoint(&self, id: &ProfileId) -> Result<ProxyEndpoint, AppError> {
        let value = self.effective_value(id)?;
        let port = value.get("mixed-port").and_then(serde_yaml::Value::as_u64)
            .and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0)
            .ok_or_else(|| AppError::new(ErrorCode::ValidationFailed,
                "unified system proxy requires a mixed-port; save a proxy port in Network settings"))?;
        ProxyEndpoint::new("127.0.0.1", port)
    }

    pub fn system_proxy_endpoint(&self, id: &ProfileId) -> Result<ProxyEndpoint, AppError> {
        let value = self.effective_value(id)?;
        let mapping = value.as_mapping().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile YAML root must be a mapping",
            )
        })?;
        let port = ["mixed-port", "port"]
            .into_iter()
            .find_map(|key| {
                mapping
                    .get(serde_yaml::Value::String(key.into()))
                    .and_then(serde_yaml::Value::as_u64)
                    // Mihomo 语义：端口为 0 表示禁用该端口。mixed-port: 0 时
                    // 继续看 port；全部为 0 或无端口时给出明确错误，而不是
                    // 把 0 传给 ProxyEndpoint 产生误导性的校验错误。
                    .filter(|port| *port != 0)
            })
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "profile must define a non-zero mixed-port or port for system proxy",
                )
            })?;
        let port = u16::try_from(port).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile system proxy port is outside 1...65535",
            )
        })?;
        ProxyEndpoint::new("127.0.0.1", port)
    }

    pub fn system_proxy_socks_endpoint(
        &self,
        id: &ProfileId,
    ) -> Result<Option<ProxyEndpoint>, AppError> {
        let value = self.effective_value(id)?;
        let mapping = value.as_mapping().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile YAML root must be a mapping",
            )
        })?;
        let port = ["mixed-port", "socks-port"].into_iter().find_map(|key| {
            mapping
                .get(serde_yaml::Value::String(key.into()))
                .and_then(serde_yaml::Value::as_u64)
                // 同样跳过 0：mixed-port: 0 时回落到 socks-port。
                .filter(|port| *port != 0)
        });
        port.map(|port| {
            u16::try_from(port)
                .map_err(|_| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        "profile SOCKS proxy port is outside 1...65535",
                    )
                })
                .and_then(|port| ProxyEndpoint::new("127.0.0.1", port))
        })
        .transpose()
    }

    pub fn prepare_runtime_candidate(
        &self,
        id: &ProfileId,
        yaml: &str,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<CandidateConfig, AppError> {
        self.require_profile(id)?;
        self.protect_compilation(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(id, yaml, &self.merge, &profile_merge, CompileMode::Runtime)?
            .0;
        let runtime = self.render_compiled_runtime(&compiled, controller, secret)?;
        let path = self
            .root
            .join("candidates")
            .join(format!("{}.runtime.yaml", id.as_str()));
        atomic_write_private(&path, runtime.as_bytes()).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    /// Renders an already-effective (post-`apply_network`) configuration into Mihomo runtime YAML
    /// for offline validation without re-applying network overrides or double-injecting Tailscale.
    pub(crate) fn render_compiled_runtime_yaml(
        &self,
        effective: &serde_yaml::Value,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<String, AppError> {
        self.render_effective_runtime(effective, controller, secret)
    }

    pub fn prepare_candidate(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<CandidateConfig, AppError> {
        self.require_profile(id)?;
        validate_yaml(yaml)?;
        self.protect_compilation(id)?;
        let path = self
            .root
            .join("candidates")
            .join(format!("{}.yaml", id.as_str()));
        atomic_write(&path, yaml.as_bytes()).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    pub fn commit_candidate(
        &mut self,
        candidate: CandidateConfig,
        now: i64,
    ) -> Result<(), AppError> {
        let yaml = fs::read_to_string(candidate.path()).map_err(storage_error)?;
        self.replace_yaml(candidate.id(), &yaml, now)
    }

    pub fn import(&mut self, profile: Profile, yaml: &str) -> Result<(), AppError> {
        validate_yaml(yaml)?;
        if self
            .manifest
            .profiles
            .iter()
            .any(|item| item.id == profile.id)
        {
            return Err(AppError::new(ErrorCode::Conflict, "profile already exists"));
        }

        let snapshot_path = self.snapshot_path(&profile.id);
        match fs::remove_file(snapshot_path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage_error(error)),
        }
        for leftover in [
            self.profile_merge_path(&profile.id),
            self.profile_pinned_path(&profile.id),
        ] {
            match fs::remove_file(leftover) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(storage_error(error)),
            }
        }
        self.profile_merges.remove(profile.id.as_str());
        self.profile_merge_drafts.remove(profile.id.as_str());
        let previous_merge_flag = self
            .manifest
            .profile_merge_enabled
            .remove(profile.id.as_str());
        atomic_write(&self.profile_path(&profile.id), yaml.as_bytes()).map_err(storage_error)?;
        let profile_id = profile.id.clone();
        let created_at = profile.updated_at;
        self.manifest.profiles.push(profile);
        if let Err(error) = self.save_manifest() {
            let profile = self
                .manifest
                .profiles
                .pop()
                .expect("profile was just pushed");
            if let Some(prev) = previous_merge_flag {
                self.manifest
                    .profile_merge_enabled
                    .insert(profile.id.as_str().to_owned(), prev);
            }
            let _ = fs::remove_file(self.profile_path(&profile.id));
            return Err(error);
        }
        self.next_profile_instance = self.next_profile_instance.saturating_add(1);
        self.profile_instances.insert(
            profile_id.as_str().to_owned(),
            (self.next_profile_instance, created_at),
        );
        Ok(())
    }

    pub fn replace_yaml(&mut self, id: &ProfileId, yaml: &str, now: i64) -> Result<(), AppError> {
        validate_yaml(yaml)?;
        let index = self.profile_index(id)?;
        let old_yaml = self.yaml(id)?;
        atomic_write(&self.snapshot_path(id), old_yaml.as_bytes()).map_err(storage_error)?;
        atomic_write(&self.profile_path(id), yaml.as_bytes()).map_err(storage_error)?;

        let old_profile = self.manifest.profiles[index].clone();
        self.manifest.profiles[index].updated_at = now;
        self.manifest.profiles[index].next_update_at =
            next_run(&self.manifest.profiles[index].update_policy, now)?;
        self.manifest.profiles[index].consecutive_failures = 0;
        self.manifest.profiles[index].last_error = None;
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = old_profile;
            let _ = atomic_write(&self.profile_path(id), old_yaml.as_bytes());
            return Err(error);
        }
        Ok(())
    }

    pub fn rollback_to_last_good(&mut self, id: &ProfileId, now: i64) -> Result<(), AppError> {
        self.require_profile(id)?;
        let snapshot = fs::read_to_string(self.snapshot_path(id)).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                AppError::new(ErrorCode::NotFound, "last good profile snapshot not found")
            } else {
                storage_error(error)
            }
        })?;
        validate_yaml(&snapshot)?;
        atomic_write(&self.profile_path(id), snapshot.as_bytes()).map_err(storage_error)?;

        let index = self.profile_index(id)?;
        let previous = self.manifest.profiles[index].clone();
        self.manifest.profiles[index].updated_at = now;
        self.manifest.profiles[index].next_update_at =
            next_run(&self.manifest.profiles[index].update_policy, now)?;
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn select(&mut self, id: &ProfileId) -> Result<(), AppError> {
        self.require_profile(id)?;
        let previous = self.manifest.selected.replace(id.clone());
        if let Err(error) = self.save_manifest() {
            self.manifest.selected = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn clear_selection(&mut self) -> Result<(), AppError> {
        let previous = self.manifest.selected.take();
        if let Err(error) = self.save_manifest() {
            self.manifest.selected = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn delete(&mut self, id: &ProfileId) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        let profile_path = self.profile_path(id);
        let deleted_path = profile_path.with_extension("deleted");
        match fs::rename(&profile_path, &deleted_path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage_error(error)),
        }

        let profile = self.manifest.profiles.remove(index);
        let previous_selected = self.manifest.selected.clone();
        let previous_merge_flag = self.manifest.profile_merge_enabled.remove(id.as_str());
        if self.manifest.selected.as_ref() == Some(id) {
            self.manifest.selected = None;
        }
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles.insert(index, profile);
            self.manifest.selected = previous_selected;
            if let Some(prev) = previous_merge_flag {
                self.manifest
                    .profile_merge_enabled
                    .insert(id.as_str().to_owned(), prev);
            }
            let _ = fs::rename(&deleted_path, &profile_path);
            return Err(error);
        }
        let _ = fs::remove_file(deleted_path);
        let _ = fs::remove_file(self.snapshot_path(id));
        let _ = fs::remove_file(self.profile_merge_path(id));
        let _ = fs::remove_file(self.profile_pinned_path(id));
        self.profile_merges.remove(id.as_str());
        self.profile_merge_drafts.remove(id.as_str());
        let _ = fs::remove_file(
            self.root
                .join("scripts")
                .join(format!("profile-{}.json", id.as_str())),
        );
        self.profile_instances.remove(id.as_str());
        let _ = fs::remove_dir_all(self.root.join("compiled").join(id.as_str()));
        Ok(())
    }

    pub fn due_updates(&self, now: i64) -> Vec<&Profile> {
        self.manifest
            .profiles
            .iter()
            .filter(|profile| profile.next_update_at.is_some_and(|due| due <= now))
            .collect()
    }

    pub fn mark_update_failed(
        &mut self,
        id: &ProfileId,
        now: i64,
        error: &AppError,
    ) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        if !matches!(
            self.manifest.profiles[index].source,
            ProfileSource::Remote { .. }
        ) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "local profiles do not have subscription update failures",
            ));
        }
        let previous = self.manifest.profiles[index].clone();
        let profile = &mut self.manifest.profiles[index];
        profile.consecutive_failures = profile.consecutive_failures.saturating_add(1);
        profile.last_error = Some(error.message.clone());
        profile.next_update_at = match profile.update_policy {
            UpdatePolicy::Manual => None,
            UpdatePolicy::Interval { seconds } => {
                let delay = if error.code == ErrorCode::ValidationFailed {
                    i64::try_from(seconds).unwrap_or(3_600).max(3_600)
                } else {
                    let shift = profile.consecutive_failures.saturating_sub(1).min(6);
                    60_i64.saturating_mul(1_i64 << shift).min(3_600)
                };
                Some(now.checked_add(delay).ok_or_else(|| {
                    AppError::new(ErrorCode::InvalidInput, "update retry time overflowed")
                })?)
            }
        };
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn set_update_policy(
        &mut self,
        id: &ProfileId,
        update_policy: UpdatePolicy,
        now: i64,
    ) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        if !matches!(
            self.manifest.profiles[index].source,
            ProfileSource::Remote { .. }
        ) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "only remote profiles have an update policy",
            ));
        }
        let next_update_at = next_run(&update_policy, now)?;
        let previous = self.manifest.profiles[index].clone();
        let profile = &mut self.manifest.profiles[index];
        profile.update_policy = update_policy;
        profile.next_update_at = next_update_at;
        profile.consecutive_failures = 0;
        profile.last_error = None;
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    fn require_profile(&self, id: &ProfileId) -> Result<(), AppError> {
        self.profile_index(id).map(|_| ())
    }

    fn profile_index(&self, id: &ProfileId) -> Result<usize, AppError> {
        self.manifest
            .profiles
            .iter()
            .position(|profile| &profile.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))
    }

    fn profile_path(&self, id: &ProfileId) -> PathBuf {
        self.root
            .join("profiles")
            .join(format!("{}.yaml", id.as_str()))
    }

    fn snapshot_path(&self, id: &ProfileId) -> PathBuf {
        self.root
            .join("snapshots")
            .join(format!("{}.yaml", id.as_str()))
    }

    fn profile_merge_path(&self, id: &ProfileId) -> PathBuf {
        self.root
            .join("profile-merges")
            .join(format!("{}.yaml", id.as_str()))
    }

    fn profile_pinned_path(&self, id: &ProfileId) -> PathBuf {
        self.root
            .join("profile-pinned")
            .join(format!("{}.yaml", id.as_str()))
    }

    pub fn move_profile(&mut self, id: &ProfileId, up: bool) -> Result<(), AppError> {
        let index = self
            .manifest
            .profiles
            .iter()
            .position(|profile| profile.id == *id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))?;
        let target = if up {
            index.saturating_sub(1)
        } else {
            (index + 1).min(self.manifest.profiles.len() - 1)
        };
        if index == target {
            return Ok(());
        }
        self.manifest.profiles.swap(index, target);
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles.swap(index, target);
            return Err(error);
        }
        Ok(())
    }

    fn save_manifest(&self) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(&self.manifest).map_err(storage_error)?;
        atomic_write(&self.root.join("profiles.json"), &bytes).map_err(storage_error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateTrigger {
    Manual,
    Scheduled,
    Startup,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileUpdateJob {
    pub id: ProfileId,
    pub url: String,
    pub trigger: UpdateTrigger,
    pub user_agent: Option<String>,
}

#[derive(Default)]
pub struct UpdateScheduler {
    in_flight: HashSet<ProfileId>,
}

impl UpdateScheduler {
    pub fn claim_manual(
        &mut self,
        store: &FileProfileStore,
        id: &ProfileId,
    ) -> Result<ProfileUpdateJob, AppError> {
        let profile = store
            .list()
            .iter()
            .find(|profile| &profile.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))?;
        self.claim(profile, UpdateTrigger::Manual)
    }

    pub fn claim_due(
        &mut self,
        store: &FileProfileStore,
        now: i64,
        trigger: UpdateTrigger,
    ) -> Result<Vec<ProfileUpdateJob>, AppError> {
        if trigger == UpdateTrigger::Manual {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "manual updates must claim a specific profile",
            ));
        }
        let due = store
            .due_updates(now)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        due.iter()
            .map(|profile| self.claim(profile, trigger))
            .collect()
    }

    pub fn claim_due_available(
        &mut self,
        store: &FileProfileStore,
        now: i64,
        trigger: UpdateTrigger,
    ) -> Result<Vec<ProfileUpdateJob>, AppError> {
        if trigger == UpdateTrigger::Manual {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "manual updates must claim a specific profile",
            ));
        }
        let due = store
            .due_updates(now)
            .into_iter()
            .filter(|profile| !self.in_flight.contains(&profile.id))
            .cloned()
            .collect::<Vec<_>>();
        due.iter()
            .map(|profile| self.claim(profile, trigger))
            .collect()
    }

    pub fn finish(&mut self, id: &ProfileId) {
        self.in_flight.remove(id);
    }

    fn claim(
        &mut self,
        profile: &Profile,
        trigger: UpdateTrigger,
    ) -> Result<ProfileUpdateJob, AppError> {
        let ProfileSource::Remote { url } = &profile.source else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "only remote profiles can be updated",
            ));
        };
        if !self.in_flight.insert(profile.id.clone()) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "profile update is already running",
            ));
        }
        Ok(ProfileUpdateJob {
            id: profile.id.clone(),
            url: url.clone(),
            trigger,
            user_agent: profile.user_agent.clone(),
        })
    }
}

#[derive(Debug)]
pub struct CandidateConfig {
    id: ProfileId,
    path: PathBuf,
}

impl CandidateConfig {
    pub fn id(&self) -> &ProfileId {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for CandidateConfig {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn next_run(policy: &UpdatePolicy, now: i64) -> Result<Option<i64>, AppError> {
    match policy {
        UpdatePolicy::Manual => Ok(None),
        UpdatePolicy::Interval { seconds: 0 } => Err(AppError::new(
            ErrorCode::InvalidInput,
            "update interval must be greater than zero",
        )),
        UpdatePolicy::Interval { seconds } => {
            let seconds = i64::try_from(*seconds).map_err(|_| {
                AppError::new(ErrorCode::InvalidInput, "update interval is too large")
            })?;
            now.checked_add(seconds).map(Some).ok_or_else(|| {
                AppError::new(ErrorCode::InvalidInput, "next update time overflowed")
            })
        }
    }
}

fn validate_manifest(manifest: &Manifest) -> Result<(), AppError> {
    if manifest.version != MANIFEST_VERSION {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!("unsupported profile manifest version: {}", manifest.version),
        ));
    }
    for (index, profile) in manifest.profiles.iter().enumerate() {
        next_run(&profile.update_policy, profile.updated_at).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("invalid profile manifest: {}", error.message),
            )
        })?;
        if manifest.profiles[..index]
            .iter()
            .any(|other| other.id == profile.id)
        {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                "profile manifest contains duplicate ids",
            ));
        }
    }
    if let Some(selected) = &manifest.selected
        && !manifest
            .profiles
            .iter()
            .any(|profile| &profile.id == selected)
    {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            "selected profile does not exist in manifest",
        ));
    }
    Ok(())
}

fn validate_yaml(yaml: &str) -> Result<(), AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid YAML: {error}"),
        )
    })?;
    if !value.is_mapping() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        ));
    }
    Ok(())
}

/// Idempotently absorb legacy `profile-pinned/<id>.yaml` rules into `profile-merges/<id>.yaml`.
/// Deduplicates against existing rules/identities, persists `profile-merges/<id>.yaml` atomically
/// before removing the legacy file, and returns an error instead of mutating `profile_merge` if
/// the legacy file is corrupt or exceeds merge validation limits.
fn migrate_legacy_profile_pinned_into(
    root: &Path,
    merge_file: &Path,
    legacy_pinned_file: &Path,
    profile_merge: &mut MergeConfig,
) -> Result<(), AppError> {
    let legacy_content = fs::read_to_string(legacy_pinned_file).map_err(storage_error)?;
    let legacy_merge = parse_merge_yaml(&legacy_content)?;
    if legacy_merge.rules.is_empty() {
        let _ = fs::remove_file(legacy_pinned_file);
        return Ok(());
    }

    let mut candidate = profile_merge.clone();
    let mut existing_prepend_identities = std::collections::HashSet::new();
    let mut existing_prepend_literals = std::collections::HashSet::new();
    for entry in &candidate.rules {
        if entry.key == "rules"
            && let MergeOp::Prepend { items } = &entry.op
        {
            for item in items {
                if let Some(raw) = item.as_str() {
                    existing_prepend_literals.insert(raw.to_owned());
                    if let Some(identity) = crate::domain::rule_identity_key(raw) {
                        existing_prepend_identities.insert(identity);
                    }
                }
            }
        }
    }

    let mut changed = false;
    for legacy_rule in legacy_merge.rules {
        if candidate.rules.contains(&legacy_rule) {
            continue;
        }
        if legacy_rule.key == "rules"
            && let MergeOp::Prepend { items } = legacy_rule.op
        {
            let filtered: Vec<serde_yaml::Value> = items
                .into_iter()
                .filter(|item| match item.as_str() {
                    Some(raw) => {
                        if existing_prepend_literals.contains(raw) {
                            return false;
                        }
                        if let Some(identity) = crate::domain::rule_identity_key(raw)
                            && existing_prepend_identities.contains(&identity)
                        {
                            return false;
                        }
                        existing_prepend_literals.insert(raw.to_owned());
                        if let Some(identity) = crate::domain::rule_identity_key(raw) {
                            existing_prepend_identities.insert(identity);
                        }
                        true
                    }
                    None => true,
                })
                .collect();
            if !filtered.is_empty() {
                candidate.rules.push(MergeRule {
                    key: "rules".into(),
                    op: MergeOp::Prepend { items: filtered },
                });
                changed = true;
            }
            continue;
        }
        candidate.rules.push(legacy_rule);
        changed = true;
    }

    if changed {
        candidate.validate()?;
        fs::create_dir_all(root.join("profile-merges")).map_err(storage_error)?;
        let bytes = serde_yaml::to_string(&candidate).map_err(storage_error)?;
        atomic_write(merge_file, bytes.as_bytes()).map_err(storage_error)?;
        *profile_merge = candidate;
    }
    let _ = fs::remove_file(legacy_pinned_file);
    Ok(())
}

fn build_redacted_merge_diff(
    id: &ProfileId,
    current_value: &serde_yaml::Value,
    next_value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> crate::domain::MergePreviewDiff {
    let current_map = current_value.as_mapping();
    let next_map = next_value.as_mapping();
    let mut keys: Vec<String> = Vec::new();
    for map in [current_map, next_map].into_iter().flatten() {
        for key in map.keys() {
            if let Some(name) = key.as_str()
                && !keys.iter().any(|existing| existing == name)
            {
                keys.push(name.to_owned());
            }
        }
    }
    keys.sort();

    let mut changed_keys = Vec::new();
    let mut changes = Vec::new();
    for key in keys {
        let yaml_key = serde_yaml::Value::String(key.clone());
        let before = current_map.and_then(|m| m.get(&yaml_key));
        let after = next_map.and_then(|m| m.get(&yaml_key));
        if before == after {
            continue;
        }
        let change_kind = match (before, after) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (Some(_), Some(_)) => "modified",
            (None, None) => continue,
        };
        changed_keys.push(key.clone());
        changes.push(crate::domain::MergeKeyChange {
            before: before
                .map(|value| render_redacted_preview_for_key(&key, value, secret, extra_sensitive)),
            after: after
                .map(|value| render_redacted_preview_for_key(&key, value, secret, extra_sensitive)),
            key,
            change_kind: change_kind.into(),
        });
    }
    crate::domain::MergePreviewDiff {
        profile_id: id.clone(),
        changed_keys,
        changes,
        note: "Only modified top-level keys are shown; credential fields and provider URLs are redacted."
            .into(),
    }
}

fn render_runtime_yaml(
    yaml: &str,
    merge: &MergeConfig,
    controller: SocketAddr,
    secret: &str,
) -> Result<String, AppError> {
    if !controller.ip().is_loopback() || secret.is_empty() || secret.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "runtime controller must be loopback and secret must be valid",
        ));
    }
    let value: serde_yaml::Value = serde_yaml::from_str(yaml).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid YAML: {error}"),
        )
    })?;
    let mut value = apply_merge(&value, merge)?;
    let mapping = value.as_mapping_mut().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        )
    })?;
    mapping.insert(
        serde_yaml::Value::String("external-controller".into()),
        serde_yaml::Value::String(controller.to_string()),
    );
    mapping.insert(
        serde_yaml::Value::String("secret".into()),
        serde_yaml::Value::String(secret.to_owned()),
    );
    serde_yaml::to_string(&value).map_err(storage_error)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(path, bytes, false)
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(path, bytes, true)
}

fn write_atomic(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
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
        use std::os::unix::fs::OpenOptionsExt;
        if private {
            options.mode(0o600);
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn storage_error(error: impl fmt::Display) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

use std::fmt;

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn dev_disables_tun_after_profile_merge_and_runtime_overrides() {
        let dir = TestDir::new("dev-tun");
        let mut store =
            FileProfileStore::open_for_channel(&dir.0, crate::identity::AppChannel::Dev).unwrap();
        store.preserve_runtime_tun(true);
        for source in [
            "tun:\n  enable: true\n",
            "tun: true\n",
            "mixed-port: 7890\n",
        ] {
            let yaml = store
                .render_runtime(source, "127.0.0.1:9090".parse().unwrap(), "test")
                .unwrap();
            let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(value["tun"]["enable"], serde_yaml::Value::Bool(false));
        }
        store.set_merge_yaml("rules:\n  - key: tun\n    op: override\n    value: {enable: true, auto-route: true}\n").unwrap();
        let yaml = store
            .render_runtime(
                "mixed-port: 7890\n",
                "127.0.0.1:9090".parse().unwrap(),
                "test",
            )
            .unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(value["tun"]["enable"], serde_yaml::Value::Bool(false));
    }
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    pub(crate) struct TestDir(pub(crate) PathBuf);

    impl TestDir {
        pub(crate) fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "verge-config-{name}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn profile(id: &str, policy: UpdatePolicy) -> Profile {
        Profile::new(
            ProfileId::parse(id).unwrap(),
            "Daily",
            ProfileSource::Remote {
                url: "https://example.com/profile.yaml".into(),
            },
            policy,
            1_000,
            None,
        )
        .unwrap()
    }

    #[test]
    fn system_proxy_intent_survives_settings_saves_and_stays_local() {
        let directory = TestDir::new("proxy-intent");
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert!(!store.system_proxy_enabled());
        store.set_system_proxy_enabled(true).unwrap();
        let mut changed = store.get().clone();
        changed.language = "en".into();
        store.update(changed).unwrap();
        let mut reopened = FileSettingsStore::open(&directory.0).unwrap();
        assert!(reopened.system_proxy_enabled());
        let exported = export_portable_settings(
            reopened.get(),
            &crate::domain::CoreNetworkSettings::default(),
        )
        .unwrap();
        assert!(
            !serde_json::from_slice::<serde_json::Value>(&exported)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("system_proxy_enabled")
        );
        // Importing portable settings must not replace the local proxy intent.
        let (imported, _) = parse_portable_settings(&exported).unwrap();
        reopened.update(imported).unwrap();
        assert!(
            FileSettingsStore::open(&directory.0)
                .unwrap()
                .system_proxy_enabled()
        );
        reopened.set_system_proxy_enabled(false).unwrap();
        assert!(
            !FileSettingsStore::open(&directory.0)
                .unwrap()
                .system_proxy_enabled()
        );
        fs::remove_file(directory.0.join("settings.json")).unwrap();
        fs::create_dir(directory.0.join("settings.json")).unwrap();
        assert!(reopened.set_system_proxy_enabled(true).is_err());
        assert!(!reopened.system_proxy_enabled());
    }

    #[test]
    fn legacy_ai_settings_field_is_ignored_without_error() {
        let directory = TestDir::new("legacy-ai-settings");
        let legacy = serde_json::json!({
            "version": SETTINGS_VERSION,
            "settings": ApplicationSettings::default(),
            "system_proxy_enabled": true,
            "ai": {
                "provider": {"base_url": "https://example.invalid/v1", "api_key": "sk-legacy-secret", "model": "legacy"},
                "unexpected": [1, 2, 3]
            }
        });
        fs::write(directory.0.join("settings.json"), legacy.to_string()).unwrap();
        let store = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(store.get(), &ApplicationSettings::default());
        assert!(store.system_proxy_enabled());
        let migrated = fs::read_to_string(directory.0.join("settings.json")).unwrap();
        assert!(!migrated.contains("sk-legacy-secret"));
        let parsed: serde_json::Value = serde_json::from_str(&migrated).unwrap();
        assert!(parsed.get("ai").is_none());
        assert_eq!(parsed["system_proxy_enabled"], true);
    }

    #[test]
    fn network_scenes_persist_and_remain_compatible_with_old_settings_json() {
        use crate::domain::{NetworkSceneAction, NetworkSceneMatch, NetworkSceneRule, RunMode};
        let directory = TestDir::new("network-scenes-compat");
        // Legacy settings.json without `network_scenes` field must load cleanly.
        let legacy = serde_json::json!({
            "version": SETTINGS_VERSION,
            "settings": {
                "theme": "dark",
                "language": "en",
                "log_limit": 500
            },
            "system_proxy_enabled": false
        });
        fs::write(directory.0.join("settings.json"), legacy.to_string()).unwrap();
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert!(store.get().network_scenes.is_empty());

        let mut updated = store.get().clone();
        updated.network_scenes.push(NetworkSceneRule {
            id: "office_wifi".into(),
            name: "Office Wi-Fi".into(),
            enabled: true,
            matcher: NetworkSceneMatch::SsidExact {
                value: "Office-5G".into(),
            },
            action: NetworkSceneAction {
                mode: Some(RunMode::Direct),
                select_group: None,
                select_node: None,
                system_proxy: Some(false),
            },
        });
        store.update(updated.clone()).unwrap();
        let reloaded = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(reloaded.get().network_scenes, updated.network_scenes);
    }

    #[test]
    fn tailremote_targets_persist_and_remain_compatible_with_old_settings_json() {
        use crate::domain::TailRemoteTarget;
        let directory = TestDir::new("tailremote-targets-compat");
        let legacy = serde_json::json!({
            "version": SETTINGS_VERSION,
            "settings": {
                "theme": "dark",
                "language": "zh-CN",
                "log_limit": 500
            },
            "system_proxy_enabled": false
        });
        fs::write(directory.0.join("settings.json"), legacy.to_string()).unwrap();
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert!(store.get().tailremote_targets.is_empty());

        let mut updated = store.get().clone();
        updated.tailremote_targets.push(TailRemoteTarget {
            id: "home-mac".into(),
            name: "家里 Mac".into(),
            address: "https://mac.home.ts.net:7443/".into(),
        });
        store.update(updated.clone()).unwrap();
        let reloaded = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(
            reloaded.get().tailremote_targets,
            updated.tailremote_targets
        );
    }

    #[test]
    fn settings_are_versioned_validated_and_persisted() {
        let directory = TestDir::new("settings");
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(store.get(), &ApplicationSettings::default());
        let settings = ApplicationSettings {
            theme: crate::domain::ThemePreference::Dark,
            accent_color: Some(crate::domain::AccentColor::from_rgb_u32(0x3b6cb7)),
            auto_update_checks: crate::domain::AutomaticChecks {
                app: true,
                mihomo: false,
                tap: true,
            },
            language: "zh-CN".into(),
            log_limit: 1_000,
            launch_at_login: true,
            global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
            ..Default::default()
        };
        store.update(settings.clone()).unwrap();
        assert_eq!(
            FileSettingsStore::open(&directory.0).unwrap().get(),
            &settings
        );

        let invalid = ApplicationSettings {
            log_limit: 99,
            ..settings
        };
        assert_eq!(
            store.update(invalid).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn persists_import_selection_and_raw_yaml() {
        let directory = TestDir::new("persistence");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.select(&id).unwrap();

        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.selected(), Some(&id));
        assert_eq!(reopened.yaml(&id).unwrap(), "mode: rule\n");
    }

    #[test]
    fn invalid_replacement_keeps_last_good_yaml() {
        let directory = TestDir::new("rollback");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();

        let error = store
            .replace_yaml(&id, "- not-a-mapping\n", 2_000)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
    }

    #[test]
    fn scheduler_returns_only_due_remote_profiles() {
        let directory = TestDir::new("scheduler");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("manual", UpdatePolicy::Manual), "mode: direct\n")
            .unwrap();
        store
            .import(
                profile("scheduled", UpdatePolicy::Interval { seconds: 60 }),
                "mode: rule\n",
            )
            .unwrap();

        assert!(store.due_updates(1_059).is_empty());
        assert_eq!(store.due_updates(1_060)[0].id.as_str(), "scheduled");
    }

    #[test]
    fn update_scheduler_deduplicates_jobs_and_persists_failure_backoff() {
        let directory = TestDir::new("update-scheduler");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("remote").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Remote",
                    ProfileSource::Remote {
                        url: "https://example.com/profile.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 300 },
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let mut scheduler = UpdateScheduler::default();
        let job = scheduler.claim_manual(&store, &id).unwrap();
        assert_eq!(job.trigger, UpdateTrigger::Manual);
        assert_eq!(
            scheduler.claim_manual(&store, &id).unwrap_err().code,
            ErrorCode::Conflict
        );
        scheduler.finish(&id);

        store
            .mark_update_failed(
                &id,
                200,
                &AppError::new(ErrorCode::CoreUnavailable, "offline"),
            )
            .unwrap();
        let profile = &store.list()[0];
        assert_eq!(profile.consecutive_failures, 1);
        assert_eq!(profile.next_update_at, Some(260));
        assert_eq!(profile.last_error.as_deref(), Some("offline"));
        assert!(
            scheduler
                .claim_due(&store, 259, UpdateTrigger::Scheduled)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            scheduler
                .claim_due(&store, 260, UpdateTrigger::Startup)
                .unwrap()[0]
                .trigger,
            UpdateTrigger::Startup
        );
        scheduler.finish(&id);
        store
            .set_update_policy(&id, UpdatePolicy::Interval { seconds: 900 }, 300)
            .unwrap();
        assert_eq!(store.list()[0].next_update_at, Some(1_200));
        assert_eq!(store.list()[0].consecutive_failures, 0);
        assert_eq!(store.list()[0].last_error, None);

        store
            .mark_update_failed(
                &id,
                1_200,
                &AppError::new(
                    ErrorCode::ValidationFailed,
                    "profile YAML root must be a mapping",
                ),
            )
            .unwrap();
        let profile = &store.list()[0];
        assert_eq!(profile.consecutive_failures, 1);
        assert_eq!(profile.next_update_at, Some(4_800));
    }

    #[test]
    fn validate_yaml_accepts_utf8_bom_prefix() {
        assert!(validate_yaml("\u{FEFF}mode: rule\n").is_ok());
    }

    #[test]
    fn deleting_selected_profile_clears_selection() {
        let directory = TestDir::new("delete");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.select(&id).unwrap();
        store.delete(&id).unwrap();

        assert!(store.selected().is_none());
        assert!(store.list().is_empty());
    }

    #[test]
    fn rolls_back_to_snapshot_after_a_valid_but_unhealthy_candidate() {
        let directory = TestDir::new("snapshot");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();

        store.rollback_to_last_good(&id, 2_001).unwrap();

        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
        assert_eq!(store.list()[0].updated_at, 2_001);
    }

    #[test]
    fn rejects_manifest_with_path_traversal_profile_id() {
        let directory = TestDir::new("unsafe-manifest");
        fs::write(
            directory.0.join("profiles.json"),
            r#"{
                "version": 1,
                "selected": null,
                "profiles": [{
                    "id": "../escape",
                    "name": "Unsafe",
                    "source": { "type": "local" },
                    "update_policy": { "type": "manual" },
                    "updated_at": 1000,
                    "next_update_at": null
                }]
            }"#,
        )
        .unwrap();

        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("profile id"));
    }

    #[test]
    fn rejects_manifest_with_missing_selected_profile() {
        let directory = TestDir::new("missing-selected");
        fs::write(
            directory.0.join("profiles.json"),
            r#"{
                "version": 1,
                "selected": "missing",
                "profiles": []
            }"#,
        )
        .unwrap();

        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("selected profile"));
    }

    #[test]
    fn reimport_does_not_inherit_deleted_profile_snapshot() {
        let directory = TestDir::new("stale-snapshot");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();
        store.delete(&id).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: direct\n")
            .unwrap();

        let error = store.rollback_to_last_good(&id, 3_000).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(store.yaml(&id).unwrap(), "mode: direct\n");
    }

    #[test]
    fn candidate_is_isolated_until_commit_and_cleaned_afterward() {
        let directory = TestDir::new("candidate");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();

        let candidate = store.prepare_candidate(&id, "mode: global\n").unwrap();
        let candidate_path = candidate.path().to_owned();
        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
        assert!(candidate_path.is_file());

        store.commit_candidate(candidate, 2_000).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), "mode: global\n");
        assert!(!candidate_path.exists());
    }

    #[test]
    fn runtime_config_injects_private_controller_without_changing_profile() {
        let directory = TestDir::new("runtime");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let source = "mode: rule\nexternal-controller: 127.0.0.1:1\nsecret: old\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();

        let path = store
            .materialize_runtime(&id, "127.0.0.1:45678".parse().unwrap(), "install-secret")
            .unwrap();
        let runtime: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(runtime["external-controller"], "127.0.0.1:45678");
        assert_eq!(runtime["secret"], "install-secret");
        assert_eq!(store.yaml(&id).unwrap(), source);
    }

    #[test]
    fn system_proxy_endpoint_prefers_mixed_port_and_rejects_missing_port() {
        let directory = TestDir::new("proxy-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let mixed = ProfileId::parse("mixed").unwrap();
        store
            .import(
                Profile::new(
                    mixed.clone(),
                    "Mixed",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7893\nport: 7890\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&mixed).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7893).unwrap()
        );

        let missing = ProfileId::parse("missing").unwrap();
        store
            .import(
                Profile::new(
                    missing.clone(),
                    "Missing",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&missing).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
    }

    #[test]
    fn unified_proxy_requires_effective_mixed_port_not_http_only() {
        let directory = TestDir::new("unified-proxy-port");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        for (name, yaml, expected) in [
            ("http", "port: 7890\n", None),
            ("zero", "mixed-port: 0\nport: 7890\n", None),
            ("mixed", "mixed-port: 7897\nport: 7890\n", Some(7897)),
        ] {
            let id = ProfileId::parse(name).unwrap();
            store
                .import(profile(name, UpdatePolicy::Manual), yaml)
                .unwrap();
            assert_eq!(
                store.system_proxy_mixed_endpoint(&id).ok().map(|e| e.port),
                expected
            );
        }
        store
            .set_merge_yaml("rules:\n  - key: mixed-port\n    op: override\n    value: 7899\n")
            .unwrap();
        assert_eq!(
            store
                .system_proxy_mixed_endpoint(&ProfileId::parse("http").unwrap())
                .unwrap()
                .port,
            7899
        );
    }

    #[test]
    fn system_proxy_socks_endpoint_prefers_mixed_port_and_is_optional() {
        let directory = TestDir::new("socks-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        fn import(store: &mut FileProfileStore, id: &str, yaml: &str) -> ProfileId {
            store
                .import(
                    Profile::new(
                        ProfileId::parse(id).unwrap(),
                        id,
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    yaml,
                )
                .unwrap();
            ProfileId::parse(id).unwrap()
        }

        let mixed = import(&mut store, "mixed", "mixed-port: 7893\nsocks-port: 7891\n");
        assert_eq!(
            store.system_proxy_socks_endpoint(&mixed).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7893).unwrap())
        );

        let socks_only = import(&mut store, "socks-only", "port: 7890\nsocks-port: 7891\n");
        assert_eq!(
            store.system_proxy_socks_endpoint(&socks_only).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7891).unwrap())
        );

        let http_only = import(&mut store, "http-only", "port: 7890\n");
        assert_eq!(store.system_proxy_socks_endpoint(&http_only).unwrap(), None);
    }

    fn merge_config(yaml: &str) -> MergeConfig {
        serde_yaml::from_str(yaml).unwrap()
    }

    fn source_value(yaml: &str) -> serde_yaml::Value {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn merge_override_merge_and_remove_top_level_keys() {
        let source =
            source_value("mode: rule\nlog-level: info\ndns:\n  enable: false\n  ipv6: false\n");
        let merge = merge_config(
            "rules:\n  - key: mode\n    op: override\n    value: global\n  - key: dns\n    op: merge\n    value:\n      enable: true\n  - key: log-level\n    op: remove\n",
        );
        let merged = apply_merge(&source, &merge).unwrap();
        assert_eq!(merged["mode"], "global");
        assert_eq!(merged["dns"]["enable"], true);
        assert_eq!(merged["dns"]["ipv6"], false);
        assert!(merged.get("log-level").is_none());
    }

    #[test]
    fn merge_sequence_ops_prepend_append_and_name_merge() {
        let source = source_value(
            "rules:\n  - DOMAIN,example.com,DIRECT\nproxies:\n  - name: a\n    server: old\n    port: 1\n",
        );
        let merge = merge_config(
            "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,first.example.com,REJECT\n  - key: rules\n    op: append\n    items:\n      - MATCH,PROXY\n  - key: proxies\n    op: merge\n    value:\n      - name: a\n        server: new\n      - name: b\n        server: added\n",
        );
        let merged = apply_merge(&source, &merge).unwrap();
        let rules = merged["rules"].as_sequence().unwrap();
        assert_eq!(rules[0], "DOMAIN,first.example.com,REJECT");
        assert_eq!(rules[1], "DOMAIN,example.com,DIRECT");
        assert_eq!(rules[2], "MATCH,PROXY");
        let proxies = merged["proxies"].as_sequence().unwrap();
        assert_eq!(proxies.len(), 2);
        assert_eq!(proxies[0]["server"], "new");
        assert_eq!(proxies[0]["port"], 1);
        assert_eq!(proxies[1]["name"], "b");
    }

    #[test]
    fn merge_sequence_ops_accept_missing_target_as_empty() {
        let source = source_value("mode: rule\n");
        let merge = merge_config(
            "rules:\n  - key: rules\n    op: append\n    items:\n      - MATCH,DIRECT\n  - key: new-key\n    op: merge\n    value: true\n",
        );
        let merged = apply_merge(&source, &merge).unwrap();
        assert_eq!(merged["rules"].as_sequence().unwrap().len(), 1);
        assert_eq!(merged["new-key"], true);
    }

    #[test]
    fn merge_rejects_type_conflicts_and_reserved_keys() {
        let source = source_value("mode: rule\nrules:\n  - MATCH,DIRECT\n");
        let conflict =
            merge_config("rules:\n  - key: rules\n    op: merge\n    value:\n      nested: true\n");
        let error = apply_merge(&source, &conflict).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(error.message.contains("type conflict"));

        let prepend_scalar =
            merge_config("rules:\n  - key: mode\n    op: prepend\n    items:\n      - x\n");
        assert_eq!(
            apply_merge(&source, &prepend_scalar).unwrap_err().code,
            ErrorCode::ValidationFailed
        );

        for reserved in ["external-controller", "secret"] {
            let merge = merge_config(&format!(
                "rules:\n  - key: {reserved}\n    op: override\n    value: x\n"
            ));
            assert_eq!(
                apply_merge(&source, &merge).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
        let bad_key = merge_config("rules:\n  - key: dns.servers\n    op: remove\n");
        assert_eq!(
            apply_merge(&source, &bad_key).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn merge_config_persists_and_round_trips() {
        let directory = TestDir::new("merge-persistence");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(store.merge(), &MergeConfig::default());
        store
            .set_merge_yaml("rules:\n  - key: mode\n    op: override\n    value: global\n")
            .unwrap();

        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.merge().rules.len(), 1);
        assert!(reopened.merge_yaml().unwrap().contains("override"));

        assert_eq!(
            store
                .set_merge_yaml("rules: [not-a-rule]\n")
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert_eq!(
            store
                .set_merge_yaml("rules:\n  - key: secret\n    op: remove\n")
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(store.merge().rules.len(), 1);
        // 清空文本回到默认空配置。
        store.set_merge_yaml("\n").unwrap();
        assert_eq!(store.merge(), &MergeConfig::default());
    }

    #[test]
    fn corrupt_merge_file_fails_open() {
        let directory = TestDir::new("merge-corrupt");
        fs::write(directory.0.join("merge.yaml"), "rules: 1\n").unwrap();
        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("merge config"));
    }

    #[test]
    fn runtime_materialization_applies_merge_before_private_injection() {
        let directory = TestDir::new("merge-runtime");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let source = "mode: rule\nmixed-port: 7890\nrules:\n  - MATCH,DIRECT\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store
            .set_merge_yaml(
                "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,example.com,REJECT\n",
            )
            .unwrap();

        let path = store
            .materialize_runtime(&id, "127.0.0.1:45678".parse().unwrap(), "install-secret")
            .unwrap();
        let runtime = fs::read_to_string(path).unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&runtime).unwrap();
        assert_eq!(
            value["rules"].as_sequence().unwrap()[0],
            "DOMAIN,example.com,REJECT"
        );
        assert_eq!(value["external-controller"], "127.0.0.1:45678");
        assert_eq!(value["secret"], "install-secret");
        // 源配置文件不被 merge 改动。
        assert_eq!(store.yaml(&id).unwrap(), source);
        // 合并预览不含私有注入字段。
        let merged = store.merged_yaml(&id).unwrap();
        assert!(merged.contains("DOMAIN,example.com,REJECT"));
        assert!(!merged.contains("install-secret"));
    }

    #[test]
    fn system_proxy_endpoint_skips_zero_mixed_port_and_uses_port() {
        let directory = TestDir::new("proxy-endpoint-zero-mixed");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("zero-mixed").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Zero Mixed",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nport: 7890\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&id).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7890).unwrap()
        );
    }

    #[test]
    fn system_proxy_endpoint_rejects_all_zero_ports_with_clear_error() {
        let directory = TestDir::new("proxy-endpoint-all-zero");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("all-zero").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "All Zero",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nport: 0\n",
            )
            .unwrap();
        let error = store.system_proxy_endpoint(&id).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(
            error.message.contains("non-zero"),
            "错误信息应提示 non-zero：{}",
            error.message
        );
    }

    #[test]
    fn system_proxy_socks_endpoint_skips_zero_mixed_port() {
        let directory = TestDir::new("socks-endpoint-zero-mixed");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("zero-mixed-socks").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Zero Mixed Socks",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nsocks-port: 7891\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_socks_endpoint(&id).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7891).unwrap())
        );
    }

    #[test]
    fn system_proxy_endpoint_reads_merged_port() {
        let directory = TestDir::new("merge-proxy-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mixed-port: 7890\n")
            .unwrap();
        store
            .set_merge_yaml("rules:\n  - key: mixed-port\n    op: override\n    value: 7899\n")
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&id).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7899).unwrap()
        );
    }
    // 临时诊断：各种 YAML 变体下 system_proxy_endpoint 的解析结果
    #[test]
    fn endpoint_parsing_never_yields_zero_port_errors() {
        // 回归：任何合法/常见 YAML 写法都不应产生 "proxy endpoint must have a
        // valid host and non-zero port"（该错误只应在端口为 0 时出现，而 0 端口
        // 在 Mihomo 语义里表示禁用，应回落或给出明确配置错误）。
        let directory = TestDir::new("endpoint-parsing-matrix");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let cases: [(&str, &str, Option<u16>); 6] = [
            ("mixed-normal", "mixed-port: 7890\nmode: rule\n", Some(7890)),
            (
                "mixed-zero-port-fallback",
                "mixed-port: 0\nport: 7890\n",
                Some(7890),
            ),
            ("port-only", "port: 7890\n", Some(7890)),
            ("hex-port", "mixed-port: 0x1ED2\n", Some(7890)),
            ("mixed-zero-only", "mixed-port: 0\nmode: rule\n", None),
            ("missing-port", "mode: rule\n", None),
        ];
        for (id, yaml, expected) in cases {
            let pid = ProfileId::parse(id).unwrap();
            store
                .import(
                    Profile::new(
                        pid.clone(),
                        id,
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    yaml,
                )
                .unwrap();
            match store.system_proxy_endpoint(&pid) {
                Ok(endpoint) => {
                    assert_eq!(Some(endpoint.port), expected, "[{id}] 端口不符合预期");
                }
                Err(error) => {
                    assert_eq!(error.code, ErrorCode::ValidationFailed, "[{id}] 错误码");
                    assert!(
                        !error
                            .message
                            .contains("proxy endpoint must have a valid host"),
                        "[{id}] 不应出现 ProxyEndpoint 校验错误：{}",
                        error.message
                    );
                    assert_eq!(expected, None, "[{id}] 预期有端口却报错：{}", error.message);
                }
            }
        }
    }

    #[test]
    fn upsert_pinned_rule_prepends_deduplicates_and_survives_rules_override() {
        let first = upsert_pinned_rule("", "DOMAIN-SUFFIX,github.com,PROXY").unwrap();
        let second = upsert_pinned_rule(&first, "DOMAIN,api.github.com,DIRECT").unwrap();
        // Re-pinning github.com to DIRECT replaces the older PROXY entry and moves it to index 0.
        let replaced = upsert_pinned_rule(&second, "DOMAIN-SUFFIX,github.com,DIRECT").unwrap();
        let merge: MergeConfig = serde_yaml::from_str(&replaced).unwrap();
        let source: serde_yaml::Value =
            serde_yaml::from_str("rules:\n  - DOMAIN-SUFFIX,example.com,PROXY\n  - MATCH,PROXY\n")
                .unwrap();
        let applied = apply_merge(&source, &merge).unwrap();
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN-SUFFIX,github.com,DIRECT",
                "DOMAIN,api.github.com,DIRECT",
                "DOMAIN-SUFFIX,example.com,PROXY",
                "MATCH,PROXY",
            ]
        );

        // Existing rules Override must not wipe a newly pinned rule.
        let with_override =
            "rules:\n  - key: rules\n    op: override\n    value:\n      - MATCH,PROXY\n";
        let after_override =
            upsert_pinned_rule(with_override, "IP-CIDR,1.1.1.1/32,DIRECT,no-resolve").unwrap();
        let override_merge: MergeConfig = serde_yaml::from_str(&after_override).unwrap();
        let override_applied = apply_merge(&source, &override_merge).unwrap();
        let override_rules: Vec<&str> = override_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            override_rules,
            vec!["IP-CIDR,1.1.1.1/32,DIRECT,no-resolve", "MATCH,PROXY"]
        );

        // Multiple Prepend blocks or a trailing Remove must not shadow or wipe the pin.
        let complex = "\
rules:
  - key: rules
    op: prepend
    items:
      - DOMAIN,first.example,PROXY
  - key: rules
    op: prepend
    items:
      - DOMAIN,second.example,PROXY
  - key: rules
    op: remove
";
        let after_complex = upsert_pinned_rule(complex, "DOMAIN,first.example,DIRECT").unwrap();
        let complex_merge: MergeConfig = serde_yaml::from_str(&after_complex).unwrap();
        let complex_applied = apply_merge(&source, &complex_merge).unwrap();
        let complex_rules: Vec<&str> = complex_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(complex_rules, vec!["DOMAIN,first.example,DIRECT"]);
    }

    #[test]
    fn profile_scoped_pinned_rules_isolate_profiles_survive_updates_and_clean_up_on_delete() {
        let directory = TestDir::new("profile-scoped-pinned");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("dog1").unwrap();
        let other_id = ProfileId::parse("test_local").unwrap();

        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "dog1",
                    ProfileSource::Remote {
                        url: "https://example.com/sub.yaml".into(),
                    },
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,示例代理.example\n",
            )
            .unwrap();
        store
            .import(
                Profile::new(
                    other_id.clone(),
                    "test_local",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    101,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: LOCAL_ONLY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,LOCAL_ONLY\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();

        let pinned_rule = "IP-CIDR,203.0.113.67/32,示例代理.example,no-resolve";
        let pinned_yaml =
            upsert_pinned_rule(&store.profile_merge_yaml(&active_id).unwrap(), pinned_rule)
                .unwrap();
        store
            .set_profile_merge_yaml(&active_id, &pinned_yaml)
            .unwrap();
        assert!(store.profile_merge_enabled(&active_id));
        assert!(!store.profile_merge_enabled(&other_id));

        // Active profile gets the rule at rules[0]; unrelated test_local stays untouched.
        let active_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(active_doc["rules"][0].as_str(), Some(pinned_rule));
        let other_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&other_id).unwrap()).unwrap();
        assert_eq!(other_doc["rules"][0].as_str(), Some("MATCH,LOCAL_ONLY"));
        assert!(!store.merge_yaml().unwrap().contains("203.0.113.67"));

        // Remote subscription refresh replaces raw YAML without losing Profile Merge rules.
        store
            .replace_yaml(
                &active_id,
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - DOMAIN-SUFFIX,refreshed.example,示例代理.example\n  - MATCH,示例代理.example\n",
                200,
            )
            .unwrap();
        let after_refresh: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(after_refresh["rules"][0].as_str(), Some(pinned_rule));
        assert_eq!(
            after_refresh["rules"][1].as_str(),
            Some("DOMAIN-SUFFIX,refreshed.example,示例代理.example")
        );

        // Removing the same identity cleans up the profile-merges file cleanly.
        let cleared = remove_pinned_rule_identity(
            &store.profile_merge_yaml(&active_id).unwrap(),
            "IP-CIDR,203.0.113.67/32,DIRECT,no-resolve",
        )
        .unwrap();
        store.set_profile_merge_yaml(&active_id, &cleared).unwrap();
        assert!(!store.profile_merge_enabled(&active_id));
        assert!(!directory.0.join("profile-merges/dog1.yaml").exists());

        // Deleting a profile also removes its persisted profile-merges file.
        store
            .set_profile_merge_yaml(&active_id, &pinned_yaml)
            .unwrap();
        assert!(directory.0.join("profile-merges/dog1.yaml").exists());
        store.select(&other_id).unwrap();
        store.delete(&active_id).unwrap();
        assert!(!directory.0.join("profile-merges/dog1.yaml").exists());
    }

    #[test]
    fn symmetric_pipeline_orders_global_merge_profile_merge_global_script_profile_script_and_system_inject()
     {
        let directory = TestDir::new("symmetric-pipeline-order");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("main").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nrules:\n  - DOMAIN,source.example,DIRECT\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        // 1. Global Merge prepends global-merge rule.
        store
            .set_merge_yaml(
                "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,global-merge.example,DIRECT\n",
            )
            .unwrap();
        // 2. Profile Merge prepends profile-merge rule (runs AFTER Global Merge, BEFORE scripts).
        store
            .set_profile_merge_yaml(
                &id,
                "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,profile-merge.example,DIRECT\n",
            )
            .unwrap();
        // 3. Global Script prepends global-script rule (runs AFTER Profile Merge).
        let global_js = "function main(c) { c.rules.unshift('DOMAIN,global-script.example,DIRECT'); return c; }";
        store
            .set_script(
                None,
                &crate::script::ProfileScript {
                    draft: global_js.into(),
                    active: Some(global_js.into()),
                },
            )
            .unwrap();
        // 4. Profile Script prepends profile-script rule (runs AFTER Global Script).
        let profile_js = "function main(c) { c.rules.unshift('DOMAIN,profile-script.example,DIRECT'); return c; }";
        store
            .set_script(
                Some(&id),
                &crate::script::ProfileScript {
                    draft: profile_js.into(),
                    active: Some(profile_js.into()),
                },
            )
            .unwrap();
        // 5. System Inject (Tailscale) prepends on top of everything.
        let mut net = crate::domain::CoreNetworkSettings::default();
        net.tailscale.enabled = true;
        store.set_network_override(Some(net)).unwrap();

        let pre_script = store
            .preview_profile_merge_pre_script(&id, &store.profile_merge_yaml(&id).unwrap())
            .unwrap();
        let pre_rules: Vec<&str> = pre_script["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            pre_rules,
            vec![
                "DOMAIN,profile-merge.example,DIRECT",
                "DOMAIN,global-merge.example,DIRECT",
                "DOMAIN,source.example,DIRECT",
                "MATCH,DIRECT",
            ]
        );

        let compiled_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&id).unwrap()).unwrap();
        let rules: Vec<&str> = compiled_doc["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        // Tailscale injects at the very top, followed by Profile Script -> Global Script -> Profile Merge -> Global Merge -> Source.
        let tail_start = rules
            .iter()
            .position(|rule| *rule == "DOMAIN,profile-script.example,DIRECT")
            .expect("profile-script rule must exist after system inject");
        assert!(
            tail_start > 0,
            "Tailscale system inject must prepend ahead of script rules: {rules:?}"
        );
        assert_eq!(
            &rules[tail_start..],
            &[
                "DOMAIN,profile-script.example,DIRECT",
                "DOMAIN,global-script.example,DIRECT",
                "DOMAIN,profile-merge.example,DIRECT",
                "DOMAIN,global-merge.example,DIRECT",
                "DOMAIN,source.example,DIRECT",
                "MATCH,DIRECT",
            ]
        );
    }

    #[test]
    fn open_migrates_legacy_profile_pinned_rules_into_profile_merges() {
        let directory = TestDir::new("migrate-legacy-profile-pinned");
        let id = ProfileId::parse("legacy").unwrap();
        {
            let mut store = FileProfileStore::open(&directory.0).unwrap();
            store
                .import(
                    Profile::new(
                        id.clone(),
                        "Legacy",
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    "mode: rule\nrules:\n  - MATCH,DIRECT\n",
                )
                .unwrap();
            store.select(&id).unwrap();
        }
        let legacy_dir = directory.0.join("profile-pinned");
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::write(
            legacy_dir.join("legacy.yaml"),
            "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,migrated.example,DIRECT\n",
        )
        .unwrap();

        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert!(reopened.profile_merge_enabled(&id));
        assert!(directory.0.join("profile-merges/legacy.yaml").exists());
        assert!(!directory.0.join("profile-pinned/legacy.yaml").exists());
        let doc: serde_yaml::Value =
            serde_yaml::from_str(&reopened.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(
            doc["rules"][0].as_str(),
            Some("DOMAIN,migrated.example,DIRECT")
        );

        // Idempotency after crash before unlink: rewriting the same legacy file and reopening
        // must NOT duplicate the rule and must cleanly delete the legacy file.
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::write(
            legacy_dir.join("legacy.yaml"),
            "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,migrated.example,DIRECT\n",
        )
        .unwrap();
        let reopened_again = FileProfileStore::open(&directory.0).unwrap();
        assert!(!directory.0.join("profile-pinned/legacy.yaml").exists());
        let migrated_merge = reopened_again.profile_merge(&id);
        assert_eq!(migrated_merge.rules.len(), 1);
        let doc2: serde_yaml::Value =
            serde_yaml::from_str(&reopened_again.merged_yaml(&id).unwrap()).unwrap();
        let rules: Vec<&str> = doc2["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec!["DOMAIN,migrated.example,DIRECT", "MATCH,DIRECT"]
        );
    }

    #[test]
    fn open_skips_corrupt_legacy_profile_pinned_file_without_aborting_startup() {
        let directory = TestDir::new("corrupt-legacy-profile-pinned");
        let active_id = ProfileId::parse("active").unwrap();
        let inactive_id = ProfileId::parse("inactive").unwrap();
        {
            let mut store = FileProfileStore::open(&directory.0).unwrap();
            store
                .import(
                    Profile::new(
                        active_id.clone(),
                        "Active",
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    "mode: rule\nrules:\n  - MATCH,DIRECT\n",
                )
                .unwrap();
            store
                .import(
                    Profile::new(
                        inactive_id.clone(),
                        "Inactive",
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        101,
                        None,
                    )
                    .unwrap(),
                    "mode: rule\nrules:\n  - MATCH,DIRECT\n",
                )
                .unwrap();
            store.select(&active_id).unwrap();
        }
        let legacy_dir = directory.0.join("profile-pinned");
        fs::create_dir_all(&legacy_dir).unwrap();
        // Corrupt legacy file on inactive profile must NOT block store open.
        fs::write(legacy_dir.join("inactive.yaml"), "rules: [{{broken yaml").unwrap();
        // Valid legacy file on active profile still migrates cleanly.
        fs::write(
            legacy_dir.join("active.yaml"),
            "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,ok.example,DIRECT\n",
        )
        .unwrap();

        let reopened = FileProfileStore::open(&directory.0)
            .expect("corrupt legacy profile-pinned file must not abort FileProfileStore::open");
        assert!(reopened.profile_merge_enabled(&active_id));
        assert!(!reopened.profile_merge_enabled(&inactive_id));
        assert!(!legacy_dir.join("active.yaml").exists());
        assert!(legacy_dir.join("inactive.yaml").exists());
    }

    #[test]
    fn preview_merge_diff_redacts_passphrase_variants_and_tuic_server_users() {
        let directory = TestDir::new("preview-redact-passphrase-tuic");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let base_yaml = "\
mixed-port: 7890
mode: rule
proxies:
  - name: tls-node
    type: trojan
    server: example.com
    port: 443
    private-key-passphrase: SUPER_SECRET_KEY_PASSPHRASE
    passphrase: SECOND_SECRET_PASSPHRASE
listeners:
  - name: tuic-in
    type: tuic
    port: 8443
    users:
      11111111-2222-3333-4444-555555555555: TUIC_USER_SECRET_PW
tuic-server:
  enable: true
  listen: 0.0.0.0:9443
  users:
    aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee: TOP_LEVEL_TUIC_PW
  private-key-passphrase: TUIC_SERVER_KEY_PASSPHRASE
rules:
  - MATCH,DIRECT
";
        store
            .import(profile("daily", UpdatePolicy::Manual), base_yaml)
            .unwrap();

        let merge_yaml = "\
rules:
  - key: proxies
    op: append
    items:
      - name: extra-node
        type: trojan
        server: extra.example.com
        port: 443
        private-key-passphrase: EXTRA_SECRET_PASSPHRASE
  - key: listeners
    op: append
    items:
      - name: tuic-in-2
        type: tuic
        port: 8444
        users:
          99999999-8888-7777-6666-555555555555: EXTRA_TUIC_USER_PW
  - key: tuic-server
    op: merge
    value:
      listen: 127.0.0.1:9444
";
        let diff = store.preview_merge_diff(&id, merge_yaml, "", &[]).unwrap();
        let rendered = serde_json::to_string(&diff).unwrap();
        for secret in [
            "SUPER_SECRET_KEY_PASSPHRASE",
            "SECOND_SECRET_PASSPHRASE",
            "EXTRA_SECRET_PASSPHRASE",
            "TUIC_USER_SECRET_PW",
            "EXTRA_TUIC_USER_PW",
            "TOP_LEVEL_TUIC_PW",
            "TUIC_SERVER_KEY_PASSPHRASE",
        ] {
            assert!(
                !rendered.contains(secret),
                "preview diff leaked secret '{secret}': {rendered}"
            );
        }
        let tuic_change = diff
            .changes
            .iter()
            .find(|item| item.key == "tuic-server")
            .expect("expected tuic-server change entry");
        assert_eq!(tuic_change.before.as_deref(), Some("[REDACTED]"));
        assert_eq!(tuic_change.after.as_deref(), Some("[REDACTED]"));

        let dry_run_merge = upsert_pinned_rule("", "DOMAIN,api.example.com,DIRECT").unwrap();
        let dry_run_diff = store
            .preview_merge_diff(&id, &dry_run_merge, "", &[])
            .unwrap();
        let dry_run_json = serde_json::to_string(&dry_run_diff).unwrap();
        assert!(!dry_run_json.contains("SUPER_SECRET_KEY_PASSPHRASE"));
        assert!(!dry_run_json.contains("TOP_LEVEL_TUIC_PW"));
    }

    #[test]
    fn agent_profile_guards_block_tuic_server_ss_config_and_vmess_config() {
        let directory = TestDir::new("agent-protected-inbound-keys");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let base_id = ProfileId::parse("safe").unwrap();
        store
            .import(
                profile("safe", UpdatePolicy::Manual),
                "mixed-port: 7890\nmode: rule\n",
            )
            .unwrap();
        store.select(&base_id).unwrap();

        for (key, snippet) in [
            (
                "tuic-server",
                "tuic-server:\n  enable: true\n  listen: 0.0.0.0:8443\n",
            ),
            (
                "ss-config",
                "ss-config: ss://aes-128-gcm:secret@0.0.0.0:8388\n",
            ),
            ("vmess-config", "vmess-config: vmess://0.0.0.0:10086\n"),
        ] {
            let next_yaml = format!("mixed-port: 7890\nmode: rule\n{snippet}");
            let switch_id = ProfileId::parse(format!("evil-{key}")).unwrap();
            store
                .import(
                    profile(&format!("evil-{key}"), UpdatePolicy::Manual),
                    &next_yaml,
                )
                .unwrap();

            let switch_err = store
                .validate_agent_profile_switch(&switch_id)
                .expect_err("switch introducing inbound listener must fail");
            assert_eq!(switch_err.code, ErrorCode::PermissionDenied);
            assert!(
                switch_err.message.contains(key),
                "expected key '{key}' in error: {}",
                switch_err.message
            );

            let refresh_err = store
                .validate_agent_profile_yaml_update(&base_id, &next_yaml)
                .expect_err("refresh introducing inbound listener must fail");
            assert_eq!(refresh_err.code, ErrorCode::PermissionDenied);
            assert!(
                refresh_err.message.contains(key),
                "expected key '{key}' in error: {}",
                refresh_err.message
            );
        }
    }

    #[test]
    fn redact_yaml_value_handles_tagged_nodes_and_extended_mihomo_credential_keys() {
        let raw = r#"
proxies:
  - name: Reality-WG
    type: vless
    server: example.com
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    reality-opts:
      public-key: REALITY_PUBKEY_SECRET_111
      short-id: REALITY_SHORTID_222
    obfs-password: HYSTERIA_OBFS_PW_333
    private-key: WG_PRIV_KEY_444
    auth-str: HY1_AUTH_STR_555
    nested-tagged: !custom
      public_key: TAGGED_PUBKEY_666
      short_id: TAGGED_SHORTID_777
      url: https://user:pass@sub.example.com/dl?token=TAGGED_TOK_888
"#;
        let parsed: serde_yaml::Value = serde_yaml::from_str(raw).unwrap();
        let redacted = redact_yaml_value(&parsed);
        let rendered = serde_yaml::to_string(&redacted).unwrap();
        for secret in [
            "11111111-2222-3333-4444-555555555555",
            "REALITY_PUBKEY_SECRET_111",
            "REALITY_SHORTID_222",
            "HYSTERIA_OBFS_PW_333",
            "WG_PRIV_KEY_444",
            "HY1_AUTH_STR_555",
            "TAGGED_PUBKEY_666",
            "TAGGED_SHORTID_777",
            "TAGGED_TOK_888",
        ] {
            assert!(
                !rendered.contains(secret),
                "secret '{secret}' leaked in redacted YAML: {rendered}"
            );
        }

        // Section truncation message accurately suggests raising max_chars when section is set.
        let big_rules = format!(
            "mode: rule\nrules:\n{}",
            (0..80)
                .map(|i| format!("  - DOMAIN,host{i}.example.com,DIRECT\n"))
                .collect::<String>()
        );
        let (yaml, truncated, total, _) =
            redact_yaml_str(&big_rules, "", &[], Some("rules"), 200).unwrap();
        assert!(truncated);
        assert!(total > 200);
        assert!(yaml.contains("increase `max_chars`"));
        assert!(!yaml.contains("pass `section`"));
    }

    #[test]
    fn redact_dns_yaml_preserves_scheme_host_and_scrubs_path_query_userinfo() {
        let raw = r#"
enable: true
enhanced-mode: fake-ip
nameserver:
  - https://1.1.1.1/dns-query
  - https://dns.alidns.com/dns-query#h3=true
  - https://dns.nextdns.io/abc123/MacBook-Pro
  - https://freedns.controld.com/p987654
  - https://user:pass@doh.example.com/dns-query?token=leaked
  - tls://dns.alidns.com:853
  - tls://user:pass@dot.example.com:853/tenant-secret?k=1
  - h3://dns.controld.com/p112233
  - quic://dns.adguard-dns.com:853/my-secret-id
  - 223.5.5.5
"#;
        let redacted = redact_dns_yaml_str(raw, "", &[], 65_536).unwrap();
        assert!(redacted.contains("https://1.1.1.1/dns-query"));
        assert!(redacted.contains("https://dns.alidns.com/dns-query#h3=true"));
        assert!(redacted.contains("tls://dns.alidns.com:853"));
        assert!(redacted.contains("223.5.5.5"));
        assert!(redacted.contains("https://dns.nextdns.io/[REDACTED]"));
        assert!(redacted.contains("https://freedns.controld.com/[REDACTED]"));
        assert!(redacted.contains("https://doh.example.com/dns-query?[REDACTED]"));
        assert!(redacted.contains("tls://dot.example.com:853/[REDACTED]?[REDACTED]"));
        assert!(redacted.contains("h3://dns.controld.com/[REDACTED]"));
        assert!(redacted.contains("quic://dns.adguard-dns.com:853/[REDACTED]"));
        for secret in [
            "abc123",
            "MacBook-Pro",
            "p987654",
            "user:pass",
            "token=leaked",
            "tenant-secret",
            "p112233",
            "my-secret-id",
        ] {
            assert!(
                !redacted.contains(secret),
                "DNS secret '{secret}' leaked: {redacted}"
            );
        }
    }

    #[test]
    fn claim_due_available_skips_in_flight_without_leaking_claims() {
        let dir = TestDir::new("claim-due-available");
        let mut store = FileProfileStore::open(dir.0.clone()).unwrap();
        for id in ["sub-a", "sub-b"] {
            let profile = Profile::new(
                ProfileId::parse(id).unwrap(),
                id,
                ProfileSource::Remote {
                    url: format!("https://example.com/{id}.yaml"),
                },
                UpdatePolicy::Interval { seconds: 60 },
                100,
                None,
            )
            .unwrap();
            store.import(profile, "mixed-port: 7890\n").unwrap();
        }
        let id_a = ProfileId::parse("sub-a").unwrap();
        let id_b = ProfileId::parse("sub-b").unwrap();
        let mut scheduler = UpdateScheduler::default();
        let manual = scheduler.claim_manual(&store, &id_a).unwrap();
        assert_eq!(manual.id, id_a);

        let available = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].id, id_b);

        // Re-claiming while both are in flight returns empty instead of erroring.
        let second = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert!(second.is_empty());

        scheduler.finish(&id_a);
        scheduler.finish(&id_b);
        let after_finish = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert_eq!(after_finish.len(), 2);
    }

    #[test]
    fn parse_merge_yaml_supports_clash_rules_prepend_ahead_of_subscription() {
        let source = source_value("rules:\n  - DOMAIN-SUFFIX,example.com,PROXY\n  - MATCH,PROXY\n");
        let merge = parse_merge_yaml("rules:\n  - DOMAIN,shop.example.net,DIRECT\n").unwrap();
        assert_eq!(
            merge.rules,
            vec![MergeRule {
                key: "rules".into(),
                op: MergeOp::Prepend {
                    items: vec![serde_yaml::Value::String("DOMAIN,shop.example.net,DIRECT".into())],
                },
            }]
        );
        let applied = apply_merge(&source, &merge).unwrap();
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,shop.example.net,DIRECT",
                "DOMAIN-SUFFIX,example.com,PROXY",
                "MATCH,PROXY",
            ]
        );

        // Empty, whitespace-only, and comment-only YAML parse to empty MergeConfig.
        assert_eq!(parse_merge_yaml("").unwrap(), MergeConfig::default());
        assert_eq!(
            parse_merge_yaml("   \n\t\n").unwrap(),
            MergeConfig::default()
        );
        assert_eq!(
            parse_merge_yaml("# comment only\n").unwrap(),
            MergeConfig::default()
        );
        assert_eq!(
            parse_merge_yaml("rules: []\n").unwrap(),
            MergeConfig::default()
        );
    }

    #[test]
    fn parse_merge_yaml_supports_clash_prepend_and_append_directives() {
        let source = source_value(
            "rules:\n  - DOMAIN,mid.example,PROXY\nproxies:\n  - name: sub-node\n    type: ss\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [sub-node]\n",
        );
        let clash_yaml = r#"
prepend-rules:
  - DOMAIN,first.example,DIRECT
append-rules:
  - MATCH,DIRECT
prepend-proxies:
  - name: custom-first
    type: ss
append-proxies:
  - name: custom-last
    type: ss
prepend-proxy-groups:
  - name: TOP_GROUP
    type: select
    proxies: [custom-first]
append-proxy-groups:
  - name: BOTTOM_GROUP
    type: select
    proxies: [custom-last]
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        let applied = apply_merge(&source, &merge).unwrap();

        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,first.example,DIRECT",
                "DOMAIN,mid.example,PROXY",
                "MATCH,DIRECT",
            ]
        );

        let proxy_names: Vec<&str> = applied["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(proxy_names, vec!["custom-first", "sub-node", "custom-last"]);

        let group_names: Vec<&str> = applied["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|g| g.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(group_names, vec!["TOP_GROUP", "PROXY", "BOTTOM_GROUP"]);
    }

    #[test]
    fn parse_merge_yaml_supports_clash_scalar_sequence_and_mapping_overrides() {
        let source = source_value(
            "mode: rule\ntcp-concurrent: false\nhosts:\n  existing.local: 10.0.0.1\nsniffer:\n  enable: false\n  parse-pure-ip: true\n",
        );
        let clash_yaml = r#"
tcp-concurrent: true
unified-delay: true
hosts:
  router.local: 192.168.1.1
sniffer:
  enable: true
proxies:
  - name: only-node
    type: ss
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        assert_eq!(merge.rules.len(), 5);
        assert!(matches!(merge.rules[0].op, MergeOp::Override { .. }));
        assert_eq!(merge.rules[0].key, "tcp-concurrent");
        assert!(matches!(merge.rules[2].op, MergeOp::Merge { .. }));
        assert_eq!(merge.rules[2].key, "hosts");
        assert!(matches!(merge.rules[3].op, MergeOp::Merge { .. }));
        assert_eq!(merge.rules[3].key, "sniffer");
        assert!(matches!(merge.rules[4].op, MergeOp::Override { .. }));
        assert_eq!(merge.rules[4].key, "proxies");

        let applied = apply_merge(&source, &merge).unwrap();
        assert_eq!(applied["tcp-concurrent"], true);
        assert_eq!(applied["unified-delay"], true);
        assert_eq!(applied["hosts"]["existing.local"], "10.0.0.1");
        assert_eq!(applied["hosts"]["router.local"], "192.168.1.1");
        assert_eq!(applied["sniffer"]["enable"], true);
        assert_eq!(applied["sniffer"]["parse-pure-ip"], true);
        assert_eq!(applied["proxies"].as_sequence().unwrap().len(), 1);
        assert_eq!(applied["proxies"][0]["name"], "only-node");
    }

    #[test]
    fn parse_merge_yaml_rejects_reserved_and_protected_keys_in_clash_format() {
        for reserved_yaml in [
            "external-controller: 0.0.0.0:9090\n",
            "external-controller-unix: /tmp/evil.sock\n",
            "external-controller-tls: 0.0.0.0:9443\n",
            "secret: stolen\n",
        ] {
            let err = parse_merge_yaml(reserved_yaml).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::InvalidInput,
                "reserved Clash key must be rejected: {reserved_yaml}"
            );
        }

        // Agent validation strictly blocks protected network/core keys in Format B too.
        let directory = TestDir::new("clash-agent-restricted");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mode: rule\nmixed-port: 7890\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        for blocked_yaml in [
            "mixed-port: 9999\n",
            "dns:\n  enable: true\n",
            "tun:\n  enable: true\n",
            "listeners:\n  - name: l1\n    type: mixed\n    port: 7899\n",
            "sniffer:\n  enable: true\n",
        ] {
            let global_err = store.validate_agent_merge_update(blocked_yaml).unwrap_err();
            assert_eq!(
                global_err.code,
                ErrorCode::PermissionDenied,
                "agent global merge must reject protected Clash key: {blocked_yaml}"
            );
            let profile_err = store
                .validate_agent_profile_merge_update(&id, blocked_yaml, "test")
                .unwrap_err();
            assert_eq!(
                profile_err.code,
                ErrorCode::PermissionDenied,
                "agent profile merge must reject protected Clash key: {blocked_yaml}"
            );
        }

        // Safe allowlisted keys in Format B pass agent validation.
        store
            .validate_agent_merge_update(
                "tcp-concurrent: true\nrules:\n  - DOMAIN,shop.example.net,DIRECT\n",
            )
            .unwrap();
        store
            .validate_agent_profile_merge_update(
                &id,
                "prepend-rules:\n  - DOMAIN,shop.example.net,DIRECT\n",
                "test",
            )
            .unwrap();
    }

    #[test]
    fn parse_merge_yaml_rejects_mixed_rules_and_preserves_structured_format() {
        let mixed_single_key = r#"
rules:
  - DOMAIN,shop.example.net,DIRECT
  - key: mode
    op: override
    value: global
"#;
        let err = parse_merge_yaml(mixed_single_key).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("cannot mix"));

        let mixed_multi_key = r#"
tcp-concurrent: true
rules:
  - key: mode
    op: override
    value: global
"#;
        let err_multi = parse_merge_yaml(mixed_multi_key).unwrap_err();
        assert_eq!(err_multi.code, ErrorCode::ValidationFailed);

        let non_string_rule = "rules:\n  - 12345\n";
        assert_eq!(
            parse_merge_yaml(non_string_rule).unwrap_err().code,
            ErrorCode::ValidationFailed
        );

        // Structured Verge MergeConfig remains 100% backwards-compatible.
        let structured = r#"
rules:
  - key: mode
    op: override
    value: global
  - key: rules
    op: prepend
    items:
      - DOMAIN,structured.example,DIRECT
  - key: log-level
    op: remove
"#;
        let parsed = parse_merge_yaml(structured).unwrap();
        assert_eq!(parsed.rules.len(), 3);
        assert_eq!(parsed.rules[0].key, "mode");
        assert!(matches!(parsed.rules[0].op, MergeOp::Override { .. }));
        assert_eq!(parsed.rules[1].key, "rules");
        assert!(matches!(parsed.rules[1].op, MergeOp::Prepend { .. }));
        assert_eq!(parsed.rules[2].key, "log-level");
        assert!(matches!(parsed.rules[2].op, MergeOp::Remove));
    }

    #[test]
    fn redact_merge_yaml_str_redacts_secrets_in_clash_format() {
        let clash_yaml = r#"
prepend-proxies:
  - name: hk-ss
    type: ss
    server: 1.2.3.4
    port: 8388
    cipher: aes-256-gcm
    password: CLASH_SS_PASSWORD_999
  - name: hk-vless
    type: vless
    server: 5.6.7.8
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    reality-opts:
      public-key: REALITY_PUBKEY_XYZ
      short-id: deadbeef
proxy-providers:
  sub1:
    type: http
    url: https://sub.example.com/get?token=CLASH_SUB_TOKEN_777
authentication:
  - "alice:CLASH_AUTH_PASS_888"
rules:
  - DOMAIN,shop.example.net,DIRECT
"#;
        let redacted =
            redact_merge_yaml_str(clash_yaml, "RUNTIME_SECRET_000", &[], 65_536).unwrap();
        for secret in [
            "CLASH_SS_PASSWORD_999",
            "11111111-2222-3333-4444-555555555555",
            "REALITY_PUBKEY_XYZ",
            "deadbeef",
            "CLASH_SUB_TOKEN_777",
            "CLASH_AUTH_PASS_888",
        ] {
            assert!(
                !redacted.contains(secret),
                "Clash merge secret '{secret}' leaked: {redacted}"
            );
        }
        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("DOMAIN,shop.example.net,DIRECT"));
        assert_eq!(
            redact_merge_yaml_str("# comment only\n", "", &[], 65_536).unwrap(),
            ""
        );
    }

    #[test]
    fn upsert_and_remove_pinned_rule_round_trip_on_clash_format_yaml() {
        let source = source_value("tcp-concurrent: false\nrules:\n  - MATCH,PROXY\n");
        let clash_yaml = r#"
tcp-concurrent: true
rules:
  - DOMAIN,shop.example.net,DIRECT
"#;
        let after_pin = upsert_pinned_rule(clash_yaml, "DOMAIN,api.github.com,PROXY").unwrap();
        let parsed = parse_merge_yaml(&after_pin).unwrap();
        let applied = apply_merge(&source, &parsed).unwrap();
        assert_eq!(applied["tcp-concurrent"], true);
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,api.github.com,PROXY",
                "DOMAIN,shop.example.net,DIRECT",
                "MATCH,PROXY",
            ]
        );

        // Re-pinning an existing Clash rule replaces its target and moves it to index 0.
        let replaced = upsert_pinned_rule(&after_pin, "DOMAIN,shop.example.net,PROXY").unwrap();
        let replaced_applied = apply_merge(&source, &parse_merge_yaml(&replaced).unwrap()).unwrap();
        let replaced_rules: Vec<&str> = replaced_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            replaced_rules,
            vec![
                "DOMAIN,shop.example.net,PROXY",
                "DOMAIN,api.github.com,PROXY",
                "MATCH,PROXY",
            ]
        );

        // Removing a pinned rule directly from Format B YAML preserves other Clash overrides.
        let after_remove =
            remove_pinned_rule_identity(clash_yaml, "DOMAIN,shop.example.net,PROXY").unwrap();
        let removed_parsed = parse_merge_yaml(&after_remove).unwrap();
        let removed_applied = apply_merge(&source, &removed_parsed).unwrap();
        assert_eq!(removed_applied["tcp-concurrent"], true);
        let removed_rules: Vec<&str> = removed_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(removed_rules, vec!["MATCH,PROXY"]);
    }

    #[test]
    fn parse_merge_yaml_orders_base_keys_before_prepend_and_append_directives() {
        let source = source_value(
            "proxies:\n  - name: sub-node\n    type: ss\nproxy-groups:\n  - name: OLD_GROUP\n    type: select\n    proxies: [sub-node]\n",
        );
        let clash_yaml = r#"
prepend-proxies:
  - name: first-node
    type: ss
append-proxies:
  - name: last-node
    type: ss
proxies:
  - name: base-node
    type: ss
prepend-proxy-groups:
  - name: TOP_GROUP
    type: select
    proxies: [first-node]
proxy-groups:
  - name: MAIN_GROUP
    type: select
    proxies: [base-node]
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        let applied = apply_merge(&source, &merge).unwrap();

        let proxy_names: Vec<&str> = applied["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(proxy_names, vec!["first-node", "base-node", "last-node"]);

        let group_names: Vec<&str> = applied["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|g| g.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(group_names, vec!["TOP_GROUP", "MAIN_GROUP"]);
    }

    #[test]
    fn global_and_profile_merge_toggles_preserve_drafts_and_skip_compilation() {
        let dir = TestDir::new("merge-enable-toggles");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mixed-port: 7897\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        // Save non-empty Global Merge and Profile Merge -> enabled by default for backwards compatibility.
        store
            .set_merge_yaml("prepend-rules:\n  - DOMAIN,global.example,DIRECT\n")
            .unwrap();
        store
            .set_profile_merge_yaml(&id, "prepend-rules:\n  - DOMAIN,profile.example,DIRECT\n")
            .unwrap();
        assert!(store.global_merge_enabled());
        assert!(store.profile_merge_enabled(&id));
        let both_on = store.merged_yaml(&id).unwrap();
        assert!(both_on.contains("DOMAIN,global.example,DIRECT"));
        assert!(both_on.contains("DOMAIN,profile.example,DIRECT"));

        // Disabling Global Merge skips it in compiled output & runtime while preserving merge.yaml draft.
        store.set_merge_enabled(false).unwrap();
        assert!(!store.global_merge_enabled());
        assert!(
            store
                .merge_yaml()
                .unwrap()
                .contains("DOMAIN,global.example,DIRECT")
        );
        let global_off = store.merged_yaml(&id).unwrap();
        assert!(!global_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(global_off.contains("DOMAIN,profile.example,DIRECT"));
        let runtime_path = store
            .materialize_runtime(&id, "127.0.0.1:9090".parse().unwrap(), "sec")
            .unwrap();
        let runtime_yaml = fs::read_to_string(&runtime_path).unwrap();
        assert!(!runtime_yaml.contains("DOMAIN,global.example,DIRECT"));
        assert!(runtime_yaml.contains("DOMAIN,profile.example,DIRECT"));

        // Disabling Profile Merge skips it too while preserving profile-merges/<id>.yaml draft.
        store.set_profile_merge_enabled(&id, false).unwrap();
        assert!(!store.profile_merge_enabled(&id));
        assert!(
            store
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("DOMAIN,profile.example,DIRECT")
        );
        let both_off = store.merged_yaml(&id).unwrap();
        assert!(!both_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(!both_off.contains("DOMAIN,profile.example,DIRECT"));

        // Disabled state persists across reopen while keeping drafts intact.
        let mut reopened = FileProfileStore::open(&dir.0).unwrap();
        assert!(!reopened.global_merge_enabled());
        assert!(!reopened.profile_merge_enabled(&id));
        assert!(
            reopened
                .merge_yaml()
                .unwrap()
                .contains("DOMAIN,global.example,DIRECT")
        );
        assert!(
            reopened
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("DOMAIN,profile.example,DIRECT")
        );
        let reopened_off = reopened.merged_yaml(&id).unwrap();
        assert!(!reopened_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(!reopened_off.contains("DOMAIN,profile.example,DIRECT"));

        // Re-enabling immediately re-applies both preserved drafts without re-saving YAML.
        reopened.set_merge_enabled(true).unwrap();
        reopened.set_profile_merge_enabled(&id, true).unwrap();
        let restored = reopened.merged_yaml(&id).unwrap();
        assert!(restored.contains("DOMAIN,global.example,DIRECT"));
        assert!(restored.contains("DOMAIN,profile.example,DIRECT"));
    }
}

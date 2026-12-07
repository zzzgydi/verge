use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{AppError, ErrorCode, RunMode};

pub const MAX_NETWORK_SCENES: usize = 32;
const MAX_SCENE_TEXT_LEN: usize = 64;
const MAX_PROXY_NAME_LEN: usize = 128;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkContext {
    pub primary_service: Option<String>,
    pub primary_interface: Option<String>,
    pub wifi_ssid: Option<String>,
}

impl NetworkContext {
    pub fn is_empty(&self) -> bool {
        self.primary_service.is_none()
            && self.primary_interface.is_none()
            && self.wifi_ssid.is_none()
    }

    pub fn display_label(&self) -> String {
        match (self.primary_service.as_deref(), self.wifi_ssid.as_deref()) {
            (Some(service), Some(ssid)) if !service.eq_ignore_ascii_case(ssid) => {
                format!("{service} · {ssid}")
            }
            (_, Some(ssid)) => ssid.to_owned(),
            (Some(service), None) => service.to_owned(),
            (None, None) => self.primary_interface.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSceneStatus {
    pub context: NetworkContext,
    pub matched_rule_id: Option<String>,
    pub matched_rule_name: Option<String>,
    pub last_applied_at: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NetworkSceneMatch {
    SsidExact { value: String },
    SsidPrefix { value: String },
    ServiceName { value: String },
}

impl NetworkSceneMatch {
    pub fn validate(&self) -> Result<(), AppError> {
        let (value, allow_outer_space) = match self {
            Self::SsidExact { value } | Self::SsidPrefix { value } => (value, true),
            Self::ServiceName { value } => (value, false),
        };
        let effective = if allow_outer_space {
            value.as_str()
        } else {
            value.trim()
        };
        if effective.is_empty()
            || effective.trim().is_empty()
            || effective.len() > MAX_SCENE_TEXT_LEN
            || effective.chars().any(char::is_control)
            || (!allow_outer_space && value != effective)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "network scene match value must be 1..=64 printable characters",
            ));
        }
        Ok(())
    }

    /// Higher score means higher matching specificity (`SsidExact` > longer `SsidPrefix` > `ServiceName`).
    pub fn match_priority(&self, context: &NetworkContext) -> Option<(u8, usize)> {
        match self {
            Self::SsidExact { value } => {
                context
                    .wifi_ssid
                    .as_deref()
                    .filter(|ssid| *ssid == value.as_str())
                    .map(|_| (3, value.len()))
            }
            Self::SsidPrefix { value } => {
                context
                    .wifi_ssid
                    .as_deref()
                    .filter(|ssid| ssid.starts_with(value.as_str()))
                    .map(|_| (2, value.len()))
            }
            Self::ServiceName { value } => {
                let target = value.trim();
                context
                    .primary_service
                    .as_deref()
                    .filter(|service| service.eq_ignore_ascii_case(target))
                    .map(|_| (1, target.len()))
            }
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSceneAction {
    pub mode: Option<RunMode>,
    pub select_group: Option<String>,
    pub select_node: Option<String>,
    pub system_proxy: Option<bool>,
}

impl NetworkSceneAction {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self.select_group.is_none()
            && self.select_node.is_none()
            && self.system_proxy.is_none()
    }

    pub fn validate(&self) -> Result<(), AppError> {
        if self.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "network scene rule must configure at least one action",
            ));
        }
        match (&self.select_group, &self.select_node) {
            (Some(group), Some(node)) => {
                for (label, value) in [("group", group), ("node", node)] {
                    let trimmed = value.trim();
                    if trimmed.is_empty()
                        || trimmed.len() > MAX_PROXY_NAME_LEN
                        || trimmed.chars().any(char::is_control)
                    {
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            format!("network scene proxy {label} must be 1..=128 printable characters"),
                        ));
                    }
                }
            }
            (None, None) => {}
            _ => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "network scene proxy selection requires both group and node",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NetworkSceneRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub matcher: NetworkSceneMatch,
    pub action: NetworkSceneAction,
}

fn default_enabled() -> bool {
    true
}

impl NetworkSceneRule {
    pub fn validate(&self) -> Result<(), AppError> {
        let id = self.id.trim();
        if id.is_empty()
            || id.len() > MAX_SCENE_TEXT_LEN
            || id != self.id
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "network scene id must contain only ASCII letters, numbers, '-' or '_'",
            ));
        }
        let name = self.name.trim();
        if name.is_empty()
            || name.len() > MAX_SCENE_TEXT_LEN
            || name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "network scene name must be 1..=64 printable characters",
            ));
        }
        self.matcher.validate()?;
        self.action.validate()
    }
}

pub fn validate_network_scenes(rules: &[NetworkSceneRule]) -> Result<(), AppError> {
    if rules.len() > MAX_NETWORK_SCENES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("at most {MAX_NETWORK_SCENES} network scene rules are supported"),
        ));
    }
    let mut seen = HashSet::with_capacity(rules.len());
    for rule in rules {
        rule.validate()?;
        if !seen.insert(rule.id.as_str()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate network scene id '{}'", rule.id),
            ));
        }
    }
    Ok(())
}

/// Find the highest-priority enabled rule matching `context`.
/// Priority order: `SsidExact` > longest `SsidPrefix` > `ServiceName`, then rule order.
pub fn match_network_scene<'a>(
    rules: &'a [NetworkSceneRule],
    context: &NetworkContext,
) -> Option<&'a NetworkSceneRule> {
    if context.is_empty() {
        return None;
    }
    let mut best: Option<((u8, usize), &'a NetworkSceneRule)> = None;
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        if let Some(score) = rule.matcher.match_priority(context)
            && best.as_ref().is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, rule));
        }
    }
    best.map(|(_, rule)| rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, matcher: NetworkSceneMatch) -> NetworkSceneRule {
        NetworkSceneRule {
            id: id.into(),
            name: id.into(),
            enabled: true,
            matcher,
            action: NetworkSceneAction {
                mode: Some(RunMode::Rule),
                ..Default::default()
            },
        }
    }

    #[test]
    fn matches_ssid_exact_over_prefix_and_service_name() {
        let ctx = NetworkContext {
            primary_service: Some("Wi-Fi".into()),
            primary_interface: Some("en0".into()),
            wifi_ssid: Some("Corp-Guest-5G".into()),
        };
        let rules = vec![
            rule(
                "svc",
                NetworkSceneMatch::ServiceName {
                    value: "wi-fi".into(),
                },
            ),
            rule(
                "prefix-short",
                NetworkSceneMatch::SsidPrefix {
                    value: "Corp-".into(),
                },
            ),
            rule(
                "prefix-long",
                NetworkSceneMatch::SsidPrefix {
                    value: "Corp-Guest".into(),
                },
            ),
            rule(
                "exact",
                NetworkSceneMatch::SsidExact {
                    value: "Corp-Guest-5G".into(),
                },
            ),
        ];
        assert_eq!(match_network_scene(&rules, &ctx).unwrap().id, "exact");
        assert_eq!(
            match_network_scene(&rules[..3], &ctx).unwrap().id,
            "prefix-long"
        );
        assert_eq!(match_network_scene(&rules[..1], &ctx).unwrap().id, "svc");
    }

    #[test]
    fn ssid_exact_match_preserves_whitespace() {
        let trailing_space_ctx = NetworkContext {
            primary_service: Some("Wi-Fi".into()),
            primary_interface: Some("en0".into()),
            wifi_ssid: Some("Office ".into()),
        };
        let rules = vec![rule(
            "office-trimmed",
            NetworkSceneMatch::SsidExact {
                value: "Office".into(),
            },
        )];
        assert!(match_network_scene(&rules, &trailing_space_ctx).is_none());

        let exact_space = vec![rule(
            "office-space",
            NetworkSceneMatch::SsidExact {
                value: "Office ".into(),
            },
        )];
        assert_eq!(
            match_network_scene(&exact_space, &trailing_space_ctx)
                .unwrap()
                .id,
            "office-space"
        );
    }

    #[test]
    fn rejects_empty_action_partial_proxy_pair_and_duplicate_ids() {
        let mut empty = rule(
            "empty",
            NetworkSceneMatch::ServiceName {
                value: "Wi-Fi".into(),
            },
        );
        empty.action = NetworkSceneAction::default();
        assert_eq!(empty.validate().unwrap_err().code, ErrorCode::InvalidInput);

        let mut partial = rule(
            "partial",
            NetworkSceneMatch::ServiceName {
                value: "Wi-Fi".into(),
            },
        );
        partial.action = NetworkSceneAction {
            select_group: Some("PROXY".into()),
            select_node: None,
            ..Default::default()
        };
        assert_eq!(
            partial.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let dup_a = rule(
            "same",
            NetworkSceneMatch::ServiceName {
                value: "Wi-Fi".into(),
            },
        );
        let dup_b = rule(
            "same",
            NetworkSceneMatch::ServiceName {
                value: "Ethernet".into(),
            },
        );
        assert_eq!(
            validate_network_scenes(&[dup_a, dup_b]).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }
}

//! JSON Schema Draft 2020-12 generator for `pipeline.yaml` v1.
//!
//! Used to emit `pipeline.schema.json` in `profiles/` and each profile
//! subdirectory for editor IntelliSense (VS Code YAML language server), and to
//! provide `schemars::JsonSchema` implementations reused by MCP tool inputs.

use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde_json::{Map, Value, json};

use crate::domain::{AppError, ErrorCode};

use super::{
    PIPELINE_GROUP_NAME_LIMIT, PIPELINE_JS_CODE_LIMIT, PIPELINE_JS_FILE_PATH_LIMIT,
    PIPELINE_NODE_ID_LIMIT, PIPELINE_OVERRIDE_EXPR_LIMIT, PIPELINE_PROXY_URI_LIMIT,
    PIPELINE_RAW_YAML_LIMIT, PIPELINE_SCHEMA_VERSION, PIPELINE_STEP_ID_LIMIT, PIPELINE_STEP_LIMIT,
    PIPELINE_STEP_NAME_LIMIT, PipelineConfig, PipelineStep,
};

/// Filename written alongside `global-pipeline.yaml` (`profiles/pipeline.schema.json`)
/// and each profile's `pipeline.yaml` (`profiles/<id>/pipeline.schema.json`).
pub const PIPELINE_SCHEMA_FILENAME: &str = "pipeline.schema.json";

/// Render [`pipeline_json_schema`] as pretty-printed JSON with a trailing newline.
pub fn pipeline_json_schema_pretty() -> String {
    let mut rendered = serde_json::to_string_pretty(&pipeline_json_schema())
        .expect("pipeline JSON schema serialization cannot fail");
    rendered.push('\n');
    rendered
}

/// Ensure `<dir>/pipeline.schema.json` exists and matches the current
/// `pipeline.yaml` v1 Draft 2020-12 JSON Schema.
///
/// Writes atomically only when missing, stale, or not a regular file (such as a
/// symlink), so repeated `open()` calls perform zero unnecessary writes.
pub fn ensure_pipeline_schema_file(dir: &Path) -> Result<PathBuf, AppError> {
    let path = dir.join(PIPELINE_SCHEMA_FILENAME);
    static SCHEMA: LazyLock<String> = LazyLock::new(pipeline_json_schema_pretty);
    let bytes = SCHEMA.as_bytes();
    let up_to_date = fs::symlink_metadata(&path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_file())
        && fs::read(&path).is_ok_and(|existing| existing == bytes);
    if up_to_date {
        return Ok(path);
    }
    crate::config::atomic_write_private(&path, bytes).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to write pipeline schema '{}': {error}",
                path.display()
            ),
        )
    })?;
    Ok(path)
}

impl JsonSchema for PipelineStep {
    fn schema_name() -> Cow<'static, str> {
        "pipelineStep".into()
    }

    fn schema_id() -> Cow<'static, str> {
        concat!(module_path!(), "::PipelineStep").into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let Value::Object(mut defs) = defs_schema() else {
            unreachable!("pipeline $defs schema must be an object");
        };
        if generator.settings().inline_subschemas {
            let mut step_schema = defs
                .get("pipelineStep")
                .cloned()
                .expect("pipelineStep definition must exist");
            inline_local_refs(&mut step_schema, &defs);
            return Schema::try_from(step_schema)
                .expect("inlined pipelineStep schema must be an object");
        }

        let ref_prefix = generator_ref_prefix(generator);
        let mut step_schema = defs
            .remove("pipelineStep")
            .expect("pipelineStep definition must exist");
        for (name, mut def_val) in defs {
            rewrite_ref_prefix(&mut def_val, &ref_prefix);
            generator.definitions_mut().entry(name).or_insert(def_val);
        }
        rewrite_ref_prefix(&mut step_schema, &ref_prefix);
        Schema::try_from(step_schema).expect("pipelineStep schema must be an object")
    }
}

impl JsonSchema for PipelineConfig {
    fn schema_name() -> Cow<'static, str> {
        "PipelineConfig".into()
    }

    fn schema_id() -> Cow<'static, str> {
        concat!(module_path!(), "::PipelineConfig").into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let step_schema = generator.subschema_for::<PipelineStep>();
        let value = json!({
            "title": "Verge Pipeline Configuration (v1)",
            "description": "Structured kebab-case Clash/Mihomo compilation pipeline for Verge v0.2.0.",
            "type": "object",
            "additionalProperties": false,
            "required": ["version", "steps"],
            "properties": {
                "version": {
                    "type": "integer",
                    "const": PIPELINE_SCHEMA_VERSION,
                    "description": "Pipeline schema version (must be 1)."
                },
                "steps": {
                    "type": "array",
                    "maxItems": PIPELINE_STEP_LIMIT,
                    "description": "Ordered list of deterministic transformation steps.",
                    "items": step_schema
                }
            }
        });
        Schema::try_from(value).expect("PipelineConfig schema must be an object")
    }
}

fn generator_ref_prefix(generator: &SchemaGenerator) -> String {
    let path = generator.settings().definitions_path.as_ref();
    let path = path.strip_prefix('#').unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.starts_with('/') {
        format!("#{path}/")
    } else {
        format!("#/{path}/")
    }
}

fn rewrite_ref_prefix(value: &mut Value, ref_prefix: &str) {
    if ref_prefix == "#/$defs/" {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get_mut("$ref")
                && let Some(def_name) = reference.strip_prefix("#/$defs/")
            {
                *reference = format!("{ref_prefix}{def_name}");
            }
            for child in map.values_mut() {
                rewrite_ref_prefix(child, ref_prefix);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_ref_prefix(item, ref_prefix);
            }
        }
        _ => {}
    }
}

fn inline_local_refs(value: &mut Value, defs: &Map<String, Value>) {
    if let Value::Object(map) = value
        && let Some(reference) = map.get("$ref").and_then(Value::as_str)
        && let Some(def_name) = reference.strip_prefix("#/$defs/")
        && let Some(target) = defs.get(def_name)
    {
        let mut resolved = target.clone();
        inline_local_refs(&mut resolved, defs);
        if let Value::Object(mut resolved_map) = resolved {
            for (k, v) in map.iter() {
                if k != "$ref" {
                    let mut sibling = v.clone();
                    inline_local_refs(&mut sibling, defs);
                    resolved_map.insert(k.clone(), sibling);
                }
            }
            *value = Value::Object(resolved_map);
            return;
        }
    }
    match value {
        Value::Object(map) => {
            for child in map.values_mut() {
                inline_local_refs(child, defs);
            }
        }
        Value::Array(items) => {
            for item in items {
                inline_local_refs(item, defs);
            }
        }
        _ => {}
    }
}

/// Build the JSON Schema Draft 2020-12 document describing `pipeline.yaml` v1
/// (`version: 1`, `steps[]`, and all 9 orthogonal `kebab-case` operations).
pub fn pipeline_json_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://verge.dev/schemas/pipeline.v1.schema.json",
        "title": "Verge Pipeline Configuration (v1)",
        "description": "Structured kebab-case Clash/Mihomo compilation pipeline for Verge v0.2.0.",
        "type": "object",
        "additionalProperties": false,
        "required": ["version", "steps"],
        "properties": {
            "version": {
                "type": "integer",
                "const": PIPELINE_SCHEMA_VERSION,
                "description": "Pipeline schema version (must be 1)."
            },
            "steps": {
                "type": "array",
                "maxItems": PIPELINE_STEP_LIMIT,
                "description": "Ordered list of deterministic transformation steps.",
                "items": {
                    "$ref": "#/$defs/pipelineStep"
                }
            }
        },
        "$defs": defs_schema()
    })
}

fn defs_schema() -> Value {
    json!({
        "stepId": {
            "type": "string",
            "minLength": 1,
            "maxLength": PIPELINE_STEP_ID_LIMIT,
            "pattern": "^[A-Za-z0-9_-]+$",
            "description": "Unique step identifier within this pipeline file. 'verge-pinned-routes' is reserved for prepend-rules pinned routes."
        },
        "stepName": {
            "type": "string",
            "minLength": 1,
            "maxLength": PIPELINE_STEP_NAME_LIMIT,
            "description": "Human-readable step title."
        },
        "onMissing": {
            "type": "string",
            "enum": ["error", "warn"],
            "default": "error",
            "description": "Behavior when a referenced target (such as a proxy group) is missing."
        },
        "proxyGroupType": {
            "type": "string",
            "enum": ["select", "url-test", "fallback", "load-balance", "relay", "smart"]
        },
        "groupName": {
            "type": "string",
            "minLength": 1,
            "maxLength": PIPELINE_GROUP_NAME_LIMIT
        },
        "nonEmptyStringList": {
            "type": "array",
            "items": {
                "type": "string",
                "minLength": 1
            }
        },
        "ruleStringList": {
            "type": "array",
            "items": {
                "type": "string",
                "minLength": 3,
                "pattern": "^[^,]+,.+$"
            }
        },
        "rulePosition": {
            "type": "string",
            "enum": ["prepend", "append"],
            "default": "prepend",
            "description": "Insertion position when adding a managed proxy to target groups."
        },
        "proxyNodeTarget": proxy_node_target_schema(),
        "pipelineStep": {
            "oneOf": [
                { "$ref": "#/$defs/proxyNodeStep" },
                { "$ref": "#/$defs/chainProviderStep" },
                { "$ref": "#/$defs/upsertGroupStep" },
                { "$ref": "#/$defs/filterGroupStep" },
                { "$ref": "#/$defs/prependRulesStep" },
                { "$ref": "#/$defs/appendRulesStep" },
                { "$ref": "#/$defs/removeRulesStep" },
                { "$ref": "#/$defs/rawYamlStep" },
                { "$ref": "#/$defs/jsStep" }
            ]
        },
        "proxyNodeStep": step_variant_schema("proxy-node", "#/$defs/proxyNodeWith"),
        "chainProviderStep": step_variant_schema("chain-provider", "#/$defs/chainProviderWith"),
        "upsertGroupStep": step_variant_schema("upsert-group", "#/$defs/upsertGroupWith"),
        "filterGroupStep": step_variant_schema("filter-group", "#/$defs/filterGroupWith"),
        "prependRulesStep": step_variant_schema("prepend-rules", "#/$defs/prependRulesWith"),
        "appendRulesStep": step_variant_schema("append-rules", "#/$defs/appendRulesWith"),
        "removeRulesStep": step_variant_schema("remove-rules", "#/$defs/removeRulesWith"),
        "rawYamlStep": step_variant_schema("raw-yaml", "#/$defs/rawYamlWith"),
        "jsStep": step_variant_schema("js", "#/$defs/jsWith"),
        "proxyNodeWith": proxy_node_with_schema(),
        "chainProviderWith": chain_provider_with_schema(),
        "upsertGroupWith": upsert_group_with_schema(),
        "filterGroupWith": filter_group_with_schema(),
        "prependRulesWith": rules_with_schema(),
        "appendRulesWith": rules_with_schema(),
        "removeRulesWith": remove_rules_with_schema(),
        "rawYamlWith": raw_yaml_with_schema(),
        "jsWith": js_with_schema()
    })
}

fn proxy_node_target_schema() -> Value {
    json!({
        "description": "Mutually-exclusive 4-way proxy target: node-id, static proxy name, inline Mihomo proxy mapping, or single proxy URI.",
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["node-id"],
                "properties": {
                    "node-id": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": PIPELINE_NODE_ID_LIMIT,
                        "pattern": "^[A-Za-z0-9_-]+$",
                        "description": "Stable opaque manual node pool ID (e.g. 'nd_01jh8k3m9x2q4w')."
                    }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["proxy"],
                "properties": {
                    "proxy": {
                        "$ref": "#/$defs/groupName",
                        "description": "Name of an existing static proxy in the profile's proxies list."
                    }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["inline"],
                "properties": {
                    "inline": {
                        "type": "object",
                        "required": ["type", "server", "port"],
                        "additionalProperties": true,
                        "description": "Inline Mihomo proxy definition mapping (cannot also set dialer-proxy when with.dialer is set).",
                        "properties": {
                            "type": { "type": "string", "minLength": 1 },
                            "server": { "type": "string", "minLength": 1 },
                            "port": { "type": "integer", "minimum": 1, "maximum": 65535 }
                        }
                    }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["uri"],
                "properties": {
                    "uri": {
                        "type": "string",
                        "minLength": 4,
                        "maxLength": PIPELINE_PROXY_URI_LIMIT,
                        "pattern": "^[A-Za-z][A-Za-z0-9+.-]*://.+$",
                        "description": "Single proxy URI (e.g. socks5://, vless://, ss://)."
                    }
                }
            }
        ]
    })
}

fn proxy_node_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["target"],
        "properties": {
            "target": { "$ref": "#/$defs/proxyNodeTarget" },
            "alias": {
                "$ref": "#/$defs/groupName",
                "description": "Optional display name override for the injected or updated proxy."
            },
            "dialer": {
                "$ref": "#/$defs/groupName",
                "description": "Optional upstream proxy or proxy-group name written to 'dialer-proxy'. Omit for pure injection."
            },
            "groups": {
                "$ref": "#/$defs/nonEmptyStringList",
                "description": "Target proxy-groups to insert this proxy into (skips duplicates and include-all groups)."
            },
            "position": { "$ref": "#/$defs/rulePosition" }
        }
    })
}

fn chain_provider_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["provider"],
        "anyOf": [
            { "required": ["dialer"] },
            { "required": ["override-expr"] }
        ],
        "properties": {
            "provider": {
                "$ref": "#/$defs/groupName",
                "description": "Target proxy-provider key under top-level 'proxy-providers'."
            },
            "dialer": {
                "$ref": "#/$defs/groupName",
                "description": "Upstream proxy or proxy-group written to 'override.dialer-proxy'."
            },
            "override-expr": {
                "type": "string",
                "minLength": 1,
                "maxLength": PIPELINE_OVERRIDE_EXPR_LIMIT,
                "description": "Mihomo v1.19.36 native conditional expression written to 'override.override-expr'."
            }
        }
    })
}

fn upsert_group_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["group", "type"],
        "properties": {
            "group": { "$ref": "#/$defs/groupName" },
            "type": { "$ref": "#/$defs/proxyGroupType" },
            "proxies": {
                "$ref": "#/$defs/nonEmptyStringList",
                "description": "Explicit proxy members. Omit to preserve existing; pass [] to clear."
            },
            "use": {
                "$ref": "#/$defs/nonEmptyStringList",
                "description": "Proxy provider names. Omit to preserve existing; pass [] to clear."
            },
            "include-regex": {
                "type": "string",
                "description": "Regex mapped to Mihomo group 'filter'. Pass empty string to clear."
            },
            "exclude-regex": {
                "type": "string",
                "description": "Regex mapped to Mihomo group 'exclude-filter'. Pass empty string to clear."
            },
            "url": {
                "type": "string",
                "description": "Health-check URL (only valid for health-check group types)."
            },
            "interval": {
                "type": "integer",
                "minimum": 1,
                "description": "Health-check interval in seconds (only valid for health-check group types)."
            }
        }
    })
}

fn filter_group_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["group"],
        "anyOf": [
            { "required": ["include-regex"] },
            { "required": ["exclude-regex"] },
            { "required": ["add"] },
            { "required": ["remove"] }
        ],
        "properties": {
            "group": { "$ref": "#/$defs/groupName" },
            "include-regex": {
                "type": "string",
                "minLength": 1
            },
            "exclude-regex": {
                "type": "string",
                "minLength": 1
            },
            "add": { "$ref": "#/$defs/nonEmptyStringList" },
            "remove": { "$ref": "#/$defs/nonEmptyStringList" }
        }
    })
}

fn rules_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["rules"],
        "properties": {
            "rules": { "$ref": "#/$defs/ruleStringList" }
        }
    })
}

fn remove_rules_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "anyOf": [
            { "required": ["rules"] },
            { "required": ["contains"] }
        ],
        "properties": {
            "rules": {
                "$ref": "#/$defs/ruleStringList",
                "minItems": 1
            },
            "contains": {
                "$ref": "#/$defs/nonEmptyStringList",
                "minItems": 1
            },
            "allow-remove-match": {
                "type": "boolean",
                "default": false,
                "description": "Must be true to allow removing a MATCH fallback rule."
            }
        }
    })
}

fn raw_yaml_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["yaml"],
        "properties": {
            "yaml": {
                "type": "string",
                "maxLength": PIPELINE_RAW_YAML_LIMIT,
                "description": "Verbatim Clash/Mihomo YAML patch preserving comments and formatting on disk."
            }
        }
    })
}

fn js_with_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "oneOf": [
            {
                "required": ["code"],
                "not": { "required": ["file"] }
            },
            {
                "required": ["file"],
                "not": { "required": ["code"] }
            }
        ],
        "properties": {
            "code": {
                "type": "string",
                "minLength": 1,
                "maxLength": PIPELINE_JS_CODE_LIMIT,
                "description": "Inline JavaScript defining function main(config)."
            },
            "file": {
                "type": "string",
                "minLength": 1,
                "maxLength": PIPELINE_JS_FILE_PATH_LIMIT,
                "description": "Safe relative path under the pipeline scripts root (`profiles/` for global pipeline, `profiles/<profile_id>/` for profile pipeline; no '..' or absolute prefix)."
            }
        }
    })
}

fn step_variant_schema(op_name: &str, with_ref: &str) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["id", "name", "op", "with"],
        "properties": {
            "id": { "$ref": "#/$defs/stepId" },
            "name": { "$ref": "#/$defs/stepName" },
            "enabled": { "type": "boolean", "default": true },
            "on-missing": { "$ref": "#/$defs/onMissing" },
            "op": { "const": op_name },
            "with": { "$ref": with_ref }
        }
    })
}

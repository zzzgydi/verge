//! JSON Schema Draft 2020-12 generator for `pipeline.yaml` v1.
//!
//! Used to emit `pipeline.schema.json` for editor IntelliSense (VS Code YAML
//! language server) and MCP tool input schema validation.

use serde_json::{Value, json};

use super::{
    PIPELINE_GROUP_NAME_LIMIT, PIPELINE_JS_CODE_LIMIT, PIPELINE_JS_FILE_PATH_LIMIT,
    PIPELINE_RAW_YAML_LIMIT, PIPELINE_SCHEMA_VERSION, PIPELINE_STEP_ID_LIMIT, PIPELINE_STEP_LIMIT,
    PIPELINE_STEP_NAME_LIMIT,
};

/// Build the JSON Schema Draft 2020-12 document describing `pipeline.yaml` v1
/// (`version: 1`, `steps[]`, and all 7 Phase-1 `kebab-case` operations).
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
        "pipelineStep": {
            "oneOf": [
                { "$ref": "#/$defs/upsertGroupStep" },
                { "$ref": "#/$defs/filterGroupStep" },
                { "$ref": "#/$defs/prependRulesStep" },
                { "$ref": "#/$defs/appendRulesStep" },
                { "$ref": "#/$defs/removeRulesStep" },
                { "$ref": "#/$defs/rawYamlStep" },
                { "$ref": "#/$defs/jsStep" }
            ]
        },
        "upsertGroupStep": step_variant_schema("upsert-group", "#/$defs/upsertGroupWith"),
        "filterGroupStep": step_variant_schema("filter-group", "#/$defs/filterGroupWith"),
        "prependRulesStep": step_variant_schema("prepend-rules", "#/$defs/prependRulesWith"),
        "appendRulesStep": step_variant_schema("append-rules", "#/$defs/appendRulesWith"),
        "removeRulesStep": step_variant_schema("remove-rules", "#/$defs/removeRulesWith"),
        "rawYamlStep": step_variant_schema("raw-yaml", "#/$defs/rawYamlWith"),
        "jsStep": step_variant_schema("js", "#/$defs/jsWith"),
        "upsertGroupWith": upsert_group_with_schema(),
        "filterGroupWith": filter_group_with_schema(),
        "prependRulesWith": rules_with_schema(),
        "appendRulesWith": rules_with_schema(),
        "removeRulesWith": remove_rules_with_schema(),
        "rawYamlWith": raw_yaml_with_schema(),
        "jsWith": js_with_schema()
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
                "description": "Safe relative path under the profiles directory (no '..' or absolute prefix)."
            }
        }
    })
}

fn step_variant_schema(op_name: &str, with_ref: &str) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["id", "name", "enabled", "op", "with"],
        "properties": {
            "id": { "$ref": "#/$defs/stepId" },
            "name": { "$ref": "#/$defs/stepName" },
            "enabled": { "type": "boolean" },
            "on-missing": { "$ref": "#/$defs/onMissing" },
            "op": { "const": op_name },
            "with": { "$ref": with_ref }
        }
    })
}

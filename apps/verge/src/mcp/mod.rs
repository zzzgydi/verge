//! Standard JSON-RPC 2.0 stdio Model Context Protocol (MCP) server for Verge.
//!
//! Framing: newline-delimited JSON-RPC 2.0 over stdin/stdout.
//! Safety: stdout is strictly reserved for JSON-RPC protocol frames; diagnostics go to stderr.

use std::{
    collections::HashSet,
    io::{self, BufRead, Write},
    path::PathBuf,
};

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::cli::{
    client::{DaemonClient, resolve_socket_path},
    ops::{
        self, DEFAULT_CONNECTIONS_LIMIT, DEFAULT_LOGS_LIMIT, DEFAULT_RULES_LIMIT, parse_run_mode,
    },
};
use crate::domain::{AppError, ErrorCode};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const MAX_LINE_BYTES: usize = 1024 * 1024;
const SERVER_NAME: &str = "verge";

pub fn run_main(args: &[String]) -> i32 {
    let socket = match parse_mcp_args(args) {
        Ok(McpAction::Help) => {
            let _ = write!(io::stdout(), "{}", mcp_help_text());
            return 0;
        }
        Ok(McpAction::Serve { socket }) => socket,
        Err(error) => {
            eprintln!("[verge-mcp] {:?}: {}", error.code, error.message);
            return 2;
        }
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(error) = serve_mcp_io(stdin.lock(), stdout.lock(), socket) {
        eprintln!("[verge-mcp] fatal I/O error: {error}");
        return 1;
    }
    0
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum McpAction {
    Help,
    Serve { socket: Option<PathBuf> },
}

fn parse_mcp_args(args: &[String]) -> Result<McpAction, AppError> {
    let mut socket = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(McpAction::Help),
            "--socket" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    AppError::new(ErrorCode::InvalidInput, "--socket requires a path")
                })?;
                socket = Some(PathBuf::from(value));
                i += 2;
            }
            other if other.starts_with("--socket=") => {
                let value = other.trim_start_matches("--socket=");
                if value.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "--socket requires a non-empty path",
                    ));
                }
                socket = Some(PathBuf::from(value));
                i += 1;
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected argument '{other}' for 'mcp'; run 'verge-gpui mcp --help'"),
                ));
            }
        }
    }
    Ok(McpAction::Serve { socket })
}

fn mcp_help_text() -> &'static str {
    "Usage: verge-gpui mcp [--socket <path>]\n\
\n\
Runs a standard newline-delimited JSON-RPC 2.0 stdio MCP server backed by the local Verge daemon.\n\
\n\
Options:\n\
  --socket <path>  Override Verge daemon.sock path (or set VERGE_DAEMON_SOCKET)\n\
  -h, --help       Show this help message\n"
}

pub fn serve_mcp_io(
    mut reader: impl BufRead,
    mut writer: impl Write,
    socket: Option<PathBuf>,
) -> io::Result<()> {
    let mut server = McpServer {
        socket,
        client: None,
    };
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = read_bounded_line(&mut reader, &mut buf, MAX_LINE_BYTES)?;
        if read == 0 {
            break;
        }
        if buf.len() > MAX_LINE_BYTES {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "JSON-RPC request exceeds 1 MiB frame limit",
            );
            write_json_line(&mut writer, &err)?;
            continue;
        }
        let line = match std::str::from_utf8(&buf) {
            Ok(text) => text.trim(),
            Err(_) => {
                let err = jsonrpc_error(Value::Null, -32700, "invalid UTF-8 in JSON-RPC request");
                write_json_line(&mut writer, &err)?;
                continue;
            }
        };
        if line.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                let err = jsonrpc_error(Value::Null, -32700, &format!("parse error: {error}"));
                write_json_line(&mut writer, &err)?;
                continue;
            }
        };
        if let Some(response) = server.handle_message(request) {
            write_json_line(&mut writer, &response)?;
        }
    }
    Ok(())
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<usize> {
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        if let Some(newline_pos) = available.iter().position(|&b| b == b'\n') {
            let slice = &available[..=newline_pos];
            if out.len() <= max_bytes {
                let keep = slice.len().min(max_bytes + 1 - out.len());
                out.extend_from_slice(&slice[..keep]);
            }
            let consumed = slice.len();
            reader.consume(consumed);
            total += consumed;
            return Ok(total);
        }
        if out.len() <= max_bytes {
            let keep = available.len().min(max_bytes + 1 - out.len());
            out.extend_from_slice(&available[..keep]);
        }
        let consumed = available.len();
        reader.consume(consumed);
        total += consumed;
    }
}

fn write_json_line(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, value)
        .map_err(|error| io::Error::other(error.to_string()))?;
    writer.write_all(b"\n")?;
    writer.flush()
}

struct McpServer {
    socket: Option<PathBuf>,
    client: Option<DaemonClient>,
}

impl McpServer {
    fn handle_message(&mut self, message: Value) -> Option<Value> {
        if let Value::Array(items) = message {
            if items.is_empty() {
                return Some(jsonrpc_error(
                    Value::Null,
                    -32600,
                    "JSON-RPC batch must not be empty",
                ));
            }
            let mut responses = Vec::with_capacity(items.len());
            for item in items {
                if let Some(response) = self.handle_single_message(item) {
                    responses.push(response);
                }
            }
            return (!responses.is_empty()).then_some(Value::Array(responses));
        }
        self.handle_single_message(message)
    }

    fn handle_single_message(&mut self, message: Value) -> Option<Value> {
        let Some(obj) = message.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "JSON-RPC request must be a JSON object",
            ));
        };
        let id = obj.get("id").cloned();
        let is_notification = id.is_none();
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return (!is_notification).then(|| {
                jsonrpc_error(
                    id.unwrap_or(Value::Null),
                    -32600,
                    "jsonrpc field must be \"2.0\"",
                )
            });
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return (!is_notification).then(|| {
                jsonrpc_error(
                    id.unwrap_or(Value::Null),
                    -32600,
                    "missing or non-string method field",
                )
            });
        };
        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

        if is_notification {
            return None;
        }
        let id = id.unwrap_or(Value::Null);

        match method {
            "initialize" => Some(jsonrpc_result(id, handle_initialize(&params))),
            "ping" => Some(jsonrpc_result(id, json!({}))),
            "tools/list" => Some(jsonrpc_result(id, json!({ "tools": tool_definitions() }))),
            "tools/call" => Some(self.handle_tools_call(id, &params)),
            _ => Some(jsonrpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            )),
        }
    }

    fn handle_tools_call(&mut self, id: Value, params: &Value) -> Value {
        let Some(params_obj) = params.as_object() else {
            return jsonrpc_error(id, -32602, "tools/call params must be an object");
        };
        let Some(name) = params_obj.get("name").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "tools/call requires a string 'name'");
        };
        let arguments = match params_obj.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return jsonrpc_error(id, -32602, "tools/call 'arguments' must be an object");
            }
        };

        if !tool_exists(name) {
            return jsonrpc_error(id, -32602, &format!("unknown tool: {name}"));
        }

        let validated = match parse_tool_call(name, &arguments) {
            Ok(call) => call,
            Err(error) => return jsonrpc_result(id, tool_error_result(&error)),
        };

        let result = self.execute_with_reconnect(validated);
        match result {
            Ok(payload) => jsonrpc_result(id, tool_ok_result(payload)),
            Err(error) => jsonrpc_result(id, tool_error_result(&error)),
        }
    }

    fn execute_with_reconnect(&mut self, call: ToolCall) -> Result<Value, AppError> {
        let can_retry = call.is_read_only();
        for attempt in 0..2 {
            let had_existing = self.client.is_some();
            if self.client.is_none() {
                let socket_path = resolve_socket_path(self.socket.as_deref())?;
                self.client = Some(DaemonClient::connect(&socket_path)?);
            }
            let client = self.client.as_mut().expect("client initialized");
            match execute_tool_call(client, &call) {
                Ok(value) => return Ok(value),
                Err(error)
                    if attempt == 0
                        && had_existing
                        && can_retry
                        && error.code == ErrorCode::CoreUnavailable =>
                {
                    self.client = None;
                    continue;
                }
                Err(error) => {
                    if matches!(
                        error.code,
                        ErrorCode::CoreUnavailable | ErrorCode::RequestTimeout
                    ) {
                        self.client = None;
                    }
                    return Err(error);
                }
            }
        }
        unreachable!("loop returns within two attempts")
    }
}

enum ToolCall {
    Status,
    Proxies,
    Connections {
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
    },
    Rules {
        query: Option<String>,
        limit: usize,
    },
    Logs {
        level: Option<String>,
        limit: usize,
    },
    Doctor,
    DelayTest {
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    },
    ExplainRule {
        target: String,
    },
    MergePreview {
        yaml: String,
    },
    SetMode {
        mode: crate::domain::RunMode,
    },
    SelectProxy {
        group: String,
        proxy: String,
    },
    AddRule {
        rule: String,
        dry_run: bool,
    },
    MergeApply {
        yaml: String,
    },
}

impl ToolCall {
    fn is_read_only(&self) -> bool {
        matches!(
            self,
            Self::Status
                | Self::Proxies
                | Self::Connections { .. }
                | Self::Rules { .. }
                | Self::Logs { .. }
                | Self::Doctor
                | Self::ExplainRule { .. }
                | Self::MergePreview { .. }
        )
    }
}

fn execute_tool_call(client: &mut DaemonClient, call: &ToolCall) -> Result<Value, AppError> {
    match call {
        ToolCall::Status => to_json_value(ops::run_status(client)?),
        ToolCall::Proxies => to_json_value(ops::run_proxies(client)?),
        ToolCall::Connections { host, chain, limit } => to_json_value(ops::run_connections(
            client,
            host.as_deref(),
            chain.as_deref(),
            *limit,
        )?),
        ToolCall::Rules { query, limit } => {
            to_json_value(ops::run_rules(client, query.as_deref(), *limit)?)
        }
        ToolCall::Logs { level, limit } => {
            to_json_value(ops::run_logs(client, level.clone(), *limit)?)
        }
        ToolCall::Doctor => to_json_value(ops::run_doctor(client)?),
        ToolCall::DelayTest {
            proxy,
            url,
            timeout_ms,
        } => to_json_value(ops::run_delay_test(
            client,
            proxy,
            url.as_deref(),
            *timeout_ms,
        )?),
        ToolCall::ExplainRule { target } => to_json_value(ops::run_explain_rule(client, target)?),
        ToolCall::MergePreview { yaml } => to_json_value(ops::run_merge_preview(client, yaml)?),
        ToolCall::SetMode { mode } => to_json_value(ops::run_set_mode(client, *mode)?),
        ToolCall::SelectProxy { group, proxy } => {
            to_json_value(ops::run_select_proxy(client, group, proxy)?)
        }
        ToolCall::AddRule { rule, dry_run } => {
            to_json_value(ops::run_add_rule(client, rule, *dry_run)?)
        }
        ToolCall::MergeApply { yaml } => to_json_value(ops::run_merge_apply(client, yaml)?),
    }
}

fn parse_tool_call(name: &str, args: &Map<String, Value>) -> Result<ToolCall, AppError> {
    match name {
        "verge_status" => {
            check_allowed_keys(args, &[])?;
            Ok(ToolCall::Status)
        }
        "verge_proxies" => {
            check_allowed_keys(args, &[])?;
            Ok(ToolCall::Proxies)
        }
        "verge_connections" => {
            check_allowed_keys(args, &["host", "chain", "limit"])?;
            let host = optional_string(args, "host")?;
            let chain = optional_string(args, "chain")?;
            let limit = optional_usize(args, "limit")?.unwrap_or(DEFAULT_CONNECTIONS_LIMIT);
            Ok(ToolCall::Connections { host, chain, limit })
        }
        "verge_rules" => {
            check_allowed_keys(args, &["query", "limit"])?;
            let query = optional_string(args, "query")?;
            let limit = optional_usize(args, "limit")?.unwrap_or(DEFAULT_RULES_LIMIT);
            Ok(ToolCall::Rules { query, limit })
        }
        "verge_logs" => {
            check_allowed_keys(args, &["level", "limit"])?;
            let level = optional_string(args, "level")?;
            let limit = optional_usize(args, "limit")?.unwrap_or(DEFAULT_LOGS_LIMIT);
            Ok(ToolCall::Logs { level, limit })
        }
        "verge_doctor" => {
            check_allowed_keys(args, &[])?;
            Ok(ToolCall::Doctor)
        }
        "verge_delay_test" => {
            check_allowed_keys(args, &["proxy", "url", "timeout_ms"])?;
            let proxy = required_string(args, "proxy")?;
            let url = optional_string(args, "url")?;
            let timeout_ms = optional_u32(args, "timeout_ms")?;
            Ok(ToolCall::DelayTest {
                proxy,
                url,
                timeout_ms,
            })
        }
        "verge_explain_rule" => {
            check_allowed_keys(args, &["target"])?;
            let target = required_string(args, "target")?;
            Ok(ToolCall::ExplainRule { target })
        }
        "verge_merge_preview" => {
            check_allowed_keys(args, &["yaml"])?;
            let yaml = required_string(args, "yaml")?;
            Ok(ToolCall::MergePreview { yaml })
        }
        "verge_set_mode" => {
            check_allowed_keys(args, &["mode"])?;
            let mode_str = required_string(args, "mode")?;
            let mode = parse_run_mode(&mode_str)?;
            Ok(ToolCall::SetMode { mode })
        }
        "verge_select_proxy" => {
            check_allowed_keys(args, &["group", "proxy"])?;
            let group = required_string(args, "group")?;
            let proxy = required_string(args, "proxy")?;
            Ok(ToolCall::SelectProxy { group, proxy })
        }
        "verge_add_rule" => {
            check_allowed_keys(args, &["rule", "dry_run"])?;
            let rule = required_string(args, "rule")?;
            let dry_run = optional_bool(args, "dry_run")?.unwrap_or(false);
            Ok(ToolCall::AddRule { rule, dry_run })
        }
        "verge_merge_apply" => {
            check_allowed_keys(args, &["yaml"])?;
            let yaml = required_string(args, "yaml")?;
            Ok(ToolCall::MergeApply { yaml })
        }
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unknown tool: {other}"),
        )),
    }
}

fn check_allowed_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), AppError> {
    let allowed_set: HashSet<&str> = allowed.iter().copied().collect();
    for key in args.keys() {
        if !allowed_set.contains(key.as_str()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("unexpected argument '{key}'"),
            ));
        }
    }
    Ok(())
}

fn required_string(args: &Map<String, Value>, key: &str) -> Result<String, AppError> {
    match args.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("missing or non-string required argument '{key}'"),
        )),
    }
}

fn optional_string(args: &Map<String, Value>, key: &str) -> Result<Option<String>, AppError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("argument '{key}' must be a string"),
        )),
    }
}

fn optional_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, AppError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("argument '{key}' must be a boolean"),
        )),
    }
}

fn optional_usize(args: &Map<String, Value>, key: &str) -> Result<Option<usize>, AppError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("argument '{key}' must be a non-negative integer"),
                )
            }),
        Some(_) => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("argument '{key}' must be an integer"),
        )),
    }
}

fn optional_u32(args: &Map<String, Value>, key: &str) -> Result<Option<u32>, AppError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("argument '{key}' must be a non-negative 32-bit integer"),
                )
            }),
        Some(_) => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("argument '{key}' must be an integer"),
        )),
    }
}

fn handle_initialize(params: &Value) -> Value {
    let negotiated = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|requested| SUPPORTED_PROTOCOL_VERSIONS.contains(requested))
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    json!({
        "protocolVersion": negotiated,
        "capabilities": {
            "tools": {
                "listChanged": false
            }
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

fn tool_exists(name: &str) -> bool {
    matches!(
        name,
        "verge_status"
            | "verge_proxies"
            | "verge_connections"
            | "verge_rules"
            | "verge_logs"
            | "verge_doctor"
            | "verge_delay_test"
            | "verge_explain_rule"
            | "verge_merge_preview"
            | "verge_set_mode"
            | "verge_select_proxy"
            | "verge_add_rule"
            | "verge_merge_apply"
    )
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "verge_status",
            "description": "Get Verge core status, Mihomo version, run mode, network/TUN settings, system proxy state, helper status, and active profile.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_proxies",
            "description": "List proxy groups, selected nodes, and latest recorded node latencies.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_connections",
            "description": "List active Mihomo connections with optional host, proxy chain, and limit filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Case-insensitive substring match against host or destination." },
                    "chain": { "type": "string", "description": "Case-insensitive substring match against proxy chain entries." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Maximum number of connections to return (default 50)." }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_rules",
            "description": "List active Mihomo routing rules with optional substring query and limit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Case-insensitive substring match against rule type, payload, or proxy target." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Maximum number of rules to return (default 100)." }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_logs",
            "description": "Read recent redacted logs from the Verge daemon ring buffer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "level": { "type": "string", "enum": ["debug", "info", "warning", "error"], "description": "Minimum log severity level." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Maximum number of recent log lines (default 50)." }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_doctor",
            "description": "Read local deterministic Network Doctor status, latest health findings, static runtime YAML audit, and smart failover history.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_delay_test",
            "description": "Measure HTTP latency of a specific Mihomo proxy node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "proxy": { "type": "string", "description": "Exact proxy node name." },
                    "url": { "type": "string", "description": "Probe URL (default https://www.gstatic.com/generate_204)." },
                    "timeout_ms": { "type": "integer", "minimum": 100, "maximum": 30000, "description": "Probe timeout in milliseconds (default 5000)." }
                },
                "required": ["proxy"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }),
        json!({
            "name": "verge_explain_rule",
            "description": "Simulate local deterministic rule matching against active Mihomo rules for a domain, URL, or IP address.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Domain, URL, IPv4, or IPv6 address (optional port)." }
                },
                "required": ["target"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_merge_preview",
            "description": "Preview a redacted diff of only the top-level keys changed on the active profile by a candidate MergeConfig YAML (`rules: [...]`), without saving or exposing credentials.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "yaml": { "type": "string", "description": "Candidate MergeConfig YAML document (structured `rules: [{key, op, ...}]`)." }
                },
                "required": ["yaml"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_set_mode",
            "description": "Switch Mihomo run mode between rule, global, and direct.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string", "enum": ["rule", "global", "direct"], "description": "Target Mihomo run mode." }
                },
                "required": ["mode"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_select_proxy",
            "description": "Switch a Mihomo selector proxy group to a specific node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "group": { "type": "string", "description": "Proxy group name." },
                    "proxy": { "type": "string", "description": "Target proxy node name." }
                },
                "required": ["group", "proxy"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_add_rule",
            "description": "Safely prepend or update a pinned routing rule (DOMAIN, DOMAIN-SUFFIX, IP-CIDR, IP-CIDR6) in global merge config with full Mihomo validation and rollback protection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "rule": { "type": "string", "description": "Rule specification, e.g. 'DOMAIN-SUFFIX,github.com,PROXY' or 'IP-CIDR,1.1.1.1/32,DIRECT,no-resolve'." },
                    "dry_run": { "type": "boolean", "description": "When true, validate and preview the updated merge YAML without modifying saved config." }
                },
                "required": ["rule"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "verge_merge_apply",
            "description": "Validate and atomically apply a MergeConfig YAML (`rules: [...]`) for safe routing/runtime keys (network, listener, DNS, TUN, and core settings are restricted), with Mihomo validation and automatic rollback on failure.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "yaml": { "type": "string", "description": "MergeConfig YAML content (`rules: [{key, op, ...}]`) to validate and apply." }
                },
                "required": ["yaml"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
    ]
}

fn to_json_value<T: Serialize>(value: T) -> Result<Value, AppError> {
    serde_json::to_value(value).map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_ok_result(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_error_result(error: &AppError) -> Value {
    let payload = json!({
        "code": error.code,
        "message": error.message
    });
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| error.message.clone());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn supports_jsonrpc_batches_when_negotiating_2025_03_26() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            "\n",
            r#"[{"jsonrpc":"2.0","id":10,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":11,"method":"ping"}]"#,
            "\n",
            "[]\n",
            r#"[{"jsonrpc":"2.0","method":"notifications/initialized"}]"#,
            "\n"
        );
        let mut output = Vec::new();
        serve_mcp_io(Cursor::new(input.as_bytes()), &mut output, None).unwrap();
        let lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        let batch = lines[1].as_array().expect("batch response array");
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0]["id"], 10);
        assert_eq!(batch[0]["result"], json!({}));
        assert_eq!(batch[1]["id"], 11);
        assert_eq!(batch[1]["result"], json!({}));
        assert_eq!(lines[2]["error"]["code"], -32600);
    }
}

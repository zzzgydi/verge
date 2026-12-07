# Verge Local CLI & MCP Server

Verge exposes local CLI subcommands (`verge-gpui cli ...`) and a standard JSON-RPC 2.0 stdio MCP server (`verge-gpui mcp`) backed by the running Verge daemon over Unix socket `daemon.sock`.

Both interfaces run under the daemon's `CommandActor::Agent` boundary:
- Read-only inspection commands require no host privileges.
- Controlled write commands (`mode`, `select`, `add-rule`, `merge apply`) pass full Mihomo validation with automatic rollback on failure.
- `merge preview` returns a redacted diff of only the changed top-level keys (credentials and provider URLs are scrubbed). `merge apply` uses Verge's structured `MergeConfig` schema (`rules: [{ key, op, ... }]`) and rejects unknown top-level keys or changes to restricted network/listener/DNS/TUN/core settings.
- High-risk host operations (privileged helper install/uninstall, system proxy toggling, TUN/core network changes, profile deletion, app updates/quit) are blocked at the daemon boundary.

## Socket Resolution

By default, CLI and MCP resolve `daemon.sock` from the active Verge data directory (or `VERGE_DATA_DIR`). You can override the socket explicitly with:
- `--socket /path/to/daemon.sock`
- `VERGE_DAEMON_SOCKET=/path/to/daemon.sock`

## CLI Usage

All commands support `--json` for machine-readable output.

```bash
# Read-only inspection
verge-gpui cli status --json
verge-gpui cli proxies
verge-gpui cli connections --host github --limit 20
verge-gpui cli rules --query openai --limit 50
verge-gpui cli logs --level warning --limit 50
verge-gpui cli doctor --json
verge-gpui cli delay-test "HK-01" --timeout-ms 4000
verge-gpui cli explain-rule https://api.github.com/repos

# Controlled writes (validated with rollback)
verge-gpui cli mode rule
verge-gpui cli select PROXY "HK-01"
verge-gpui cli add-rule "DOMAIN-SUFFIX,github.com,PROXY" --dry-run
verge-gpui cli add-rule "DOMAIN-SUFFIX,github.com,PROXY"
verge-gpui cli merge preview --file ./merge.yaml
verge-gpui cli merge apply --file ./merge.yaml
```

Example `merge.yaml`:

```yaml
rules:
  - key: tcp-concurrent
    op: override
    value: true
```

## MCP Server Setup

Binary path (macOS `.app` bundle example):
`/Applications/Verge.app/Contents/MacOS/verge-gpui`

### Codex (`~/.codex/config.toml`)

```toml
[mcp_servers.verge]
command = "/Applications/Verge.app/Contents/MacOS/verge-gpui"
args = ["mcp"]
```

### Claude Code (`~/.claude.json` or project `.mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "command": "/Applications/Verge.app/Contents/MacOS/verge-gpui",
      "args": ["mcp"]
    }
  }
}
```

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "command": "/Applications/Verge.app/Contents/MacOS/verge-gpui",
      "args": ["mcp"]
    }
  }
}
```

### Exposed MCP Tools

- Read-only: `verge_status`, `verge_proxies`, `verge_connections`, `verge_rules`, `verge_logs`, `verge_doctor`, `verge_delay_test`, `verge_explain_rule`, `verge_merge_preview`
- Controlled writes: `verge_set_mode`, `verge_select_proxy`, `verge_add_rule`, `verge_merge_apply`

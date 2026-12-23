# Verge Local CLI & MCP Server

Verge exposes:
- Local CLI subcommands (`verge-gpui cli ...`) backed by the running Verge daemon over Unix socket `daemon.sock`.
- A built-in local Streamable HTTP MCP server (`http://127.0.0.1:<port>/mcp`, default port `31415`) managed in **Settings → MCP** with OAuth 2.1 (PKCE S256 + DCR + CIMD + native Verge GUI approval) and optional Static Bearer Token authentication.

Both interfaces run under the daemon's `CommandActor::Agent` boundary:
- Read-only inspection commands require no host privileges and work in the default Read-only mode.
- Controlled write commands (`mode`, `select`, `select_fastest`, `close_connections`, `switch_profile`, `update_profile`, `add-rule`, `merge apply`) require **Read & Write** mode in Verge Settings (plus `verge:write` scope for OAuth clients), run through the daemon write mutex with full Mihomo validation and rollback, and reject changes to protected network/listener/controller/DNS/TUN fields.
- `merge preview` and `verge_add_rule(dry_run=true)` return only redacted diffs of changed top-level keys (credentials, `authentication`, secrets, headers, and provider URLs are scrubbed).
- High-risk host operations (privileged helper install/uninstall, system proxy toggling, TUN/core network changes, profile deletion, app updates/quit) are blocked at the daemon boundary.

## CLI Socket Resolution

By default, the CLI resolves `daemon.sock` from the active Verge data directory (or `VERGE_DATA_DIR`). You can override the socket explicitly with:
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

## Streamable HTTP MCP Server Setup

Enable the local MCP server in **Verge → Settings → MCP**. The server binds strictly to `127.0.0.1:<port>` (default `http://127.0.0.1:31415/mcp`) and never listens on LAN interfaces.

### Authentication Modes

1. **Zero-Config Local OAuth 2.1 (Recommended)**
   - Point any OAuth-capable MCP client directly at `http://127.0.0.1:31415/mcp`.
   - Discovery (`/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server`), Dynamic Client Registration (`/oauth/register`), CIMD metadata URLs, PKCE `S256`, and refresh token rotation with replay protection are built in.
   - When a client opens `/oauth/authorize`, Verge shows a native confirmation dialog inside the Verge desktop app (and a fallback approval row at the top of **Settings → MCP**) so no background process can self-approve access.
2. **Optional Static Bearer Token**
   - When **Static Access Token** is enabled in **Settings → MCP**, you can copy ready-to-use snippets with an `Authorization: Bearer <token>` header or rotate the token anytime.

### Codex (`~/.codex/config.toml`)

OAuth 2.1 (no static token):

```toml
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
```

Static Bearer token:

```toml
[mcp_servers.verge]
url = "http://127.0.0.1:31415/mcp"
http_headers = { Authorization = "Bearer <YOUR_STATIC_TOKEN>" }
```

### Claude Code (`~/.claude.json` or project `.mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "type": "http",
      "url": "http://127.0.0.1:31415/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_STATIC_TOKEN>"
      }
    }
  }
}
```

(Omit `"headers"` to use zero-config OAuth 2.1.)

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "verge": {
      "url": "http://127.0.0.1:31415/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_STATIC_TOKEN>"
      }
    }
  }
}
```

### Browser MCP Inspector

Trusted loopback origins (`http://127.0.0.1:*`, `http://localhost:*`, `http://[::1]:*`) are supported with `OPTIONS` CORS preflight and `WWW-Authenticate` / `Mcp-Session-Id` header exposure so browser-based MCP Inspector can connect directly to `http://127.0.0.1:31415/mcp`.

### Exposed MCP Surface

- **Read-only tools (`verge:read`)**: `verge_status`, `verge_proxies`, `verge_connections`, `verge_rules`, `verge_logs`, `verge_doctor`, `verge_tailscale_status`, `verge_profiles`, `verge_delay_test`, `verge_test_group_delay`, `verge_explain_rule`, `verge_merge_preview`, `verge_run_diagnostics` (and `verge_add_rule` with `dry_run: true`)
- **Controlled write tools (`verge:write` + global Read & Write mode)**: `verge_set_mode`, `verge_select_proxy`, `verge_select_fastest_proxy`, `verge_close_connections`, `verge_switch_profile`, `verge_update_profile`, `verge_add_rule`, `verge_merge_apply`
- **Resources**: `verge://status`, `verge://proxies`, `verge://diagnostics/latest`, `verge://rules/summary`
- **Prompts**: `diagnose_website`, `pick_best_node`, `route_domain`

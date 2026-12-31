---
title: CLI and local MCP
description: Check a routing rule from the terminal or let an AI assistant investigate a connection. Start Verge before using either option.
---

## Look up a rule from the terminal

The CLI can estimate which proxy group a site would use. These examples assume Verge is installed in Applications on macOS.

```bash
VERGE="/Applications/Verge.app/Contents/MacOS/verge-gpui"
"$VERGE" cli status
"$VERGE" cli explain-rule https://example.com
```

Replace the example URL with the site you’re checking. `status` reports your profile and mode. `explain-rule` only checks static rules locally. It skips `RULE-SET`, `GEOSITE`, `GEOIP` and rules that depend on a process or port.

To confirm the actual route, visit the site and look in **Connections**, or filter open connections with this command.

```bash
"$VERGE" cli connections --host example.com --limit 20
```

In the extracted portable folder, replace `"$VERGE"` with `./verge-gpui` on Linux or `.\verge-gpui.exe` in Windows PowerShell. For a per-user Linux installation, try `~/.local/bin/verge cli status`. Append `--json` for output a script can read.

## Give an assistant read-only access

MCP is off by default and listens only on this computer. The CLI works without it.

1. Open **Settings → MCP**, enable the local server and keep read-only access selected.
2. In an OAuth-capable AI client, enter the server address shown in Verge. The default is `http://127.0.0.1:31415/mcp`. You can also use a client preset in Verge.
3. Check the client and requested permissions in Verge. Approve only a request you initiated.

Try asking “Which rule matched example.com? Explain the result without changing my settings.” If there’s no connection to inspect, visit the site once in your browser.

## Preview a change before applying it

An assistant can review the following in read-only mode.

- Check node sources and cached exit data with `verge_nodes_list`. Use `verge_get_composition` to find missing nodes in a [composed profile](/en/docs/profiles/).
- Ask for the steps and warnings from `verge_pipeline_get` for a global or profile pipeline. Review the result and validation errors with `verge_pipeline_preview`.
- Check rule set references with `verge_rulesets_list`. To preview a pinned route, ask the assistant to call `verge_add_rule` with `dry_run: true`. This tool targets the active profile only.

To make changes, enable **Read & Write** in Verge and grant the client `verge:write`. Ask the assistant to explain any operation that could interrupt connectivity or delete data and wait for your approval. Some actions, including regenerating a composed profile, cannot be undone through MCP.

OAuth clients can connect without a static token. If you need a **Static Access Token**, keep the copied client configuration private and rotate the token if exposed.

## Revoke access

Review calls in **Settings → MCP**. Revoke an authorized client there, or turn off the server entirely when you’re done.

Even in read-only mode, the AI client may send results to its model provider. Keep secrets out of scripts, rewrite rules and configuration comments.

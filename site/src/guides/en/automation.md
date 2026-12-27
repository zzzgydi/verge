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

In the extracted portable folder, replace `"$VERGE"` with `./verge-gpui` on Linux or `.\verge-gpui.exe` in Windows PowerShell. Append `--json` for output a script can read.

## Give an assistant read-only access

MCP is off by default and listens only on this computer. The CLI works without it.

1. Open **Settings → MCP**, enable the local server and keep read-only access selected.
2. In an OAuth-capable AI client, enter the server address shown in Verge. The default is `http://127.0.0.1:31415/mcp`. You can also use a client preset in Verge.
3. Check the client and requested permissions in Verge. Approve only a request you initiated.

Try asking “Which rule matched example.com? Explain the result without changing my settings.” If there’s no connection to inspect, visit the site once in your browser.

## Revoke access

Review calls in **Settings → MCP**. Revoke an authorized client there, or turn off the server entirely when you’re done.

Grant write access only when the assistant needs to make changes. Even in read-only mode, the AI client may send results to its model provider. Keep secrets out of scripts, rewrite rules and configuration comments.

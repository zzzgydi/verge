# IPC compatibility

`PROTOCOL_VERSION` identifies an incompatible wire generation, not an application
release or feature revision. Generation **12** requires a confirmed version for application and core installs.
Update checks are separate read-only commands. Restart the GUI and daemon together.
Log entries optionally include `source` (`mihomo`, `app`, or `tap`). Readers
default untagged entries to the legacy Mihomo stream. Older readers ignore
the new field. Tap snapshots still use their separate request.
Generation 11 adds Tailscale settings and the GUI-only
connection probe. Older clients reject unknown fields in `CoreNetworkSettings`.
Restart both the daemon and GUI after updating. Existing network settings load
with Tailscale disabled. Generation 10 removed the legacy built-in AI commands; external AI assistants now
integrate through the local Streamable HTTP + OAuth 2.1 MCP server (see
`docs/cli-and-mcp.md`). Generation 7 removed encrypted-backup commands and
responses. Old GUI and daemon binaries must not mix: fully restart Verge after
upgrading. Do not accept older generations.

The GUI and daemon run separately. A window can reconnect to a daemon left running
by an earlier build. A changed wire generation fails the handshake so requests
cannot cross incompatible binaries; additive changes within a generation must
remain safe in both directions.

`Hello.channel` and `Hello.maintenance` are required. Daemons reject a different
channel before claiming or activating the primary window. Dev also requires
`dev_instance_v1` in the welcome snapshot; this identifies the build channel
independently of debug or release optimization.

Dev accepts a maintenance connection alongside its primary GUI and limits it
to `QuitApplication`. `make dev-stop` checks the Dev capability before sending
that request, then waits for graceful shutdown, socket removal and release of the
instance lock. Stable daemons reject maintenance connections.

| Change | Handling |
| --- | --- |
| UI, timeout, implementation, or bug fix | Keep the version. |
| New error code | Keep the version. `ErrorCode::Unknown` preserves the enclosing error and its message. Do not infer recovery actions or core health from it. |
| New response metadata or optional field | Keep the version if older readers can ignore it and newer readers have a safe default when it is absent. Add a compatibility fixture. |
| New command option | Keep the version only if omission preserves old behavior and an old daemon ignoring it is safe. Security, confirmation, or correctness requirements must not depend on an ignored field. |
| New command, result variant, or required behavior | Negotiate support before using it, or bump the generation. `InitialSnapshot.capabilities` advertises supported additions; missing means none. Unknown commands must never become successful no-ops. |
| Removed/renamed required field, changed wire shape, or incompatible semantics | Bump the generation and document the migration. |

Serde already ignores extra struct fields. Use `Option<T>` or field-level
`#[serde(default)]` for additive fields that can be omitted. Do not default whole
requests or required identifiers: malformed operations must remain errors.

`compatibility_tests.rs` covers missing optional metadata, future fields and error
codes, preserved request IDs, and rejection of missing required data. The client
socket test ensures a future error does not terminate the event stream. Keep these
fixtures when evolving the protocol; a round trip through one version alone does
not establish compatibility. The privileged helper has its own separate protocol.

General application setting writes preserve proxy preferences, which are edited
through a separate command. The wire protocol no longer accepts encrypted-backup
requests or responses.

## Runtime recovery

The GUI preserves its window and drafts after an unexpected EOF, retries the same socket with a 250 ms to 5 s backoff, and replaces the request sender only after a fresh handshake. It never unlinks the socket or spawns another daemon during recovery. If the daemon crashed, reopen Verge to start it; the retained window reconnects when it becomes available. Normal shutdown sends `Closed { reason: "daemon_shutdown" }`; protocol rejection leaves a visible message instead of silently discarding drafts.

Each socket session owns its reader, writer, subscriptions and command failure state. GUI requests are bounded to 32 queued/pending items and use nonblocking sends. On disconnect, pending UI operations are cleared and old responses are fenced out; fresh reads and subscriptions replace state. Unconfirmed writes are never replayed. Reopening a loading editor is required after a failed load; an already loaded draft remains editable.

Disk logs use a bounded local socket and writer thread. All GUI/daemon writers lock a shared file before opening and appending to the active log, so rotation cannot strand another writer on an old inode. Current log plus three archives are capped at 2 MiB each. Abrupt process exit may lose the final buffered log bytes.

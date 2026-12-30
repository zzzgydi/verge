use super::*;
use crate::domain::{McpAccessMode, McpSettings};
use crate::ipc::IpcServer;
use std::fs;

fn make_rw_auth(backend: &Backend) -> AuthContext {
    backend
        .mcp
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            access_mode: McpAccessMode::ReadWrite,
            static_token_enabled: true,
            ..McpSettings::default()
        })
        .unwrap();
    backend
        .mcp
        .shared_state()
        .set_runtime_status(Some(McpSettings::default().port), None);
    let token = backend
        .mcp
        .shared_state()
        .ensure_static_token()
        .unwrap()
        .unwrap();
    backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap()
}

fn seed_basic_profile(backend: &mut Backend, id_str: &str) -> ProfileId {
    let id = ProfileId::parse(id_str).unwrap();
    let yaml = "\
mixed-port: 7897
mode: rule
proxies:
  - name: HK-01
    type: socks5
    server: 198.51.100.1
    port: 1080
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - HK-01
      - DIRECT
rules:
  - DOMAIN,base.example,DIRECT
  - MATCH,PROXY
";
    let profile = Profile::new(
        id.clone(),
        "Daily",
        ProfileSource::Local,
        UpdatePolicy::Manual,
        1_700_000_000,
        None,
    )
    .unwrap();
    backend.profiles.import(profile, yaml).unwrap();
    backend.profiles.select(&id).unwrap();
    id
}

#[test]
fn open_and_import_materialize_editor_pipeline_schema_files() {
    let (mut backend, dir) = super::super::tests::test_backend("pipeline-schema-emit");
    let profiles_dir = backend.profiles.paths().profiles_dir();
    let global_schema = profiles_dir.join(crate::config::pipeline::PIPELINE_SCHEMA_FILENAME);
    assert!(global_schema.is_file());
    let expected = crate::config::pipeline::pipeline_json_schema_pretty();
    assert_eq!(fs::read_to_string(&global_schema).unwrap(), expected);

    let id = seed_basic_profile(&mut backend, "daily");
    let profile_schema = backend
        .profiles
        .paths()
        .profile_dir(id.as_str())
        .join(crate::config::pipeline::PIPELINE_SCHEMA_FILENAME);
    assert!(profile_schema.is_file());
    assert_eq!(fs::read_to_string(&profile_schema).unwrap(), expected);

    // Removing the profile schema and re-opening restores it automatically.
    fs::remove_file(&profile_schema).unwrap();
    let _reopened = crate::config::FileProfileStore::open(&dir).unwrap();
    assert!(profile_schema.is_file());
    assert_eq!(fs::read_to_string(&profile_schema).unwrap(), expected);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_pipeline_js_crud_toggle_reorder_placeholder_guards_and_undo() {
    let (mut backend, dir) = super::super::tests::test_backend("mcp-pipeline-js");
    backend.config.binary = super::super::tests::test_validator_binary(&dir, true);
    let id = seed_basic_profile(&mut backend, "daily");
    let auth = make_rw_auth(&backend);

    // 1. Add inline `op: js` step (`code`) to profile pipeline; response redacts code.
    let js_v1 = "function main(config) {\n  config.rules = ['DOMAIN,js1.example,DIRECT'].concat(config.rules || []);\n  return config;\n}";
    let inserted = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        serde_json::json!({
            "id": "stp-js-code",
            "name": "Inline JS",
            "enabled": true,
            "op": "js",
            "with": { "code": js_v1 }
        }),
        None,
        None,
    )
    .unwrap();
    assert_eq!(inserted.action, "inserted");
    assert!(inserted.undo_snapshot_id.is_some());
    let rendered_json = serde_json::to_string(&inserted.pipeline).unwrap();
    assert!(!rendered_json.contains("js1.example"));
    assert!(rendered_json.contains("[REDACTED JS:"));
    let merged = backend.profiles.merged_yaml(&id).unwrap();
    assert!(merged.contains("DOMAIN,js1.example,DIRECT"));

    // 2. Toggle `enabled: false` keeping the exact `[REDACTED JS: ...]` placeholder preserves real code.
    let got = handle_pipeline_get(&backend, "profile", Some(id.as_str())).unwrap();
    let placeholder = got.pipeline["steps"][0]["with"]["code"]
        .as_str()
        .unwrap()
        .to_owned();
    let toggled = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        serde_json::json!({
            "id": "stp-js-code",
            "name": "Inline JS (Disabled)",
            "enabled": false,
            "op": "js",
            "with": { "code": placeholder }
        }),
        None,
        Some(&got.revision),
    )
    .unwrap();
    assert_eq!(toggled.action, "updated");
    let saved_draft = backend.profiles.profile_merge_draft(&id);
    let crate::config::pipeline::PipelineOp::Js(ref saved_js) = saved_draft.steps[0].op else {
        panic!("expected js step");
    };
    assert_eq!(saved_js.code.as_deref(), Some(js_v1));
    assert!(!saved_draft.steps[0].enabled);

    // 3. Fabricated/mismatched `[REDACTED JS: ...]` placeholder fails closed.
    let bad_placeholder_err = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        serde_json::json!({
            "id": "stp-js-code",
            "name": "Inline JS",
            "enabled": true,
            "op": "js",
            "with": { "code": "[REDACTED JS: 99 lines, 999 bytes]" }
        }),
        None,
        Some(&toggled.revision),
    )
    .unwrap_err();
    assert_eq!(bad_placeholder_err.code, ErrorCode::ValidationFailed);

    // 4. Modify inline JS code + add a scoped `op: js` (`file`) step under `profiles/<id>/`.
    let hooks_dir = backend
        .profiles
        .paths()
        .profile_dir(id.as_str())
        .join("hooks");
    fs::create_dir_all(&hooks_dir).unwrap();
    fs::write(
            hooks_dir.join("tag.js"),
            "function main(config) {\n  config.rules = ['DOMAIN,jsfile.example,DIRECT'].concat(config.rules || []);\n  return config;\n}\n",
        )
        .unwrap();
    let file_added = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        serde_json::json!({
            "id": "stp-js-file",
            "name": "Scoped File JS",
            "enabled": true,
            "op": "js",
            "with": { "file": "hooks/tag.js" }
        }),
        None,
        Some(&toggled.revision),
    )
    .unwrap();
    assert_eq!(file_added.step_count, 2);
    let merged_with_file = backend.profiles.merged_yaml(&id).unwrap();
    assert!(merged_with_file.contains("DOMAIN,jsfile.example,DIRECT"));

    // 5. Preview works with both inline JS and scoped JS file without modifying disk.
    let preview = handle_pipeline_preview(
            &backend,
            "profile",
            Some(id.as_str()),
            None,
            Some(vec![serde_json::json!({
                "id": "stp-preview-js",
                "name": "Preview JS",
                "enabled": true,
                "op": "js",
                "with": { "code": "function main(c) { c.rules = ['DOMAIN,preview.example,DIRECT'].concat(c.rules || []); return c; }" }
            })]),
        )
        .unwrap();
    assert!(preview.mihomo_valid);
    assert!(preview.changed_keys.iter().any(|k| k == "rules"));

    // 6. Reorder `op: js` steps freely.
    let reordered = handle_pipeline_reorder(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        &["stp-js-file".into(), "stp-js-code".into()],
        Some(&file_added.revision),
    )
    .unwrap();
    assert_eq!(reordered.action, "reordered");
    let after_reorder = backend.profiles.profile_merge_draft(&id);
    let ids: Vec<&str> = after_reorder.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["stp-js-file", "stp-js-code"]);

    // 7. Remove an `op: js` step and restore it via UndoRing v2.
    let removed = handle_pipeline_remove_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        "stp-js-file",
        Some(&reordered.revision),
    )
    .unwrap();
    assert_eq!(removed.step_count, 1);
    let undo_id = removed.undo_snapshot_id.clone().unwrap();

    let socket = super::super::tests::temp_socket_dir().join(format!(
        "vmcp-js-undo-{}-{}.sock",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = std::sync::mpsc::channel();
    let (tx, rx) = tokio::sync::oneshot::channel();
    handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: Some(undo_id),
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    let restored = backend.profiles.profile_merge_draft(&id);
    assert_eq!(restored.steps.len(), 2);
    assert_eq!(restored.steps[0].id, "stp-js-file");

    // 8. Enforce authorization (`ReadOnly` blocked), Boa/security guards (even disabled), and JS path scope.
    // 8a. Control-plane/network mutations blocked (both enabled and disabled).
    for (step_id, code, enabled, expected_code) in [
        (
            "stp-js-ctrl",
            "function main(c) { c['external-controller'] = '0.0.0.0:9090'; return c; }",
            true,
            ErrorCode::ValidationFailed,
        ),
        (
            "stp-js-dns-disabled",
            "function main(c) { c.dns = { enable: true }; return c; }",
            false,
            ErrorCode::PermissionDenied,
        ),
        (
            "stp-js-syntax",
            "function main(c) { return ( ; }",
            false,
            ErrorCode::ValidationFailed,
        ),
    ] {
        let err = handle_pipeline_upsert_step(
            &mut backend,
            &auth,
            "profile",
            Some(id.as_str()),
            serde_json::json!({
                "id": step_id,
                "name": "Blocked JS",
                "enabled": enabled,
                "op": "js",
                "with": { "code": code }
            }),
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(
            err.code, expected_code,
            "unexpected error for {step_id}: {}",
            err.message
        );
    }

    let exception = handle_pipeline_upsert_step(
            &mut backend, &auth, "profile", Some(id.as_str()),
            serde_json::json!({
                "id": "exception", "name": "Exception", "enabled": true,
                "op": "js", "with": { "code": "function main(c) { throw new Error('private runtime value'); }" }
            }), None, None,
        ).unwrap_err();
    assert!(!exception.message.contains("private runtime value"));

    // 8b. Path traversal, missing file, and out-of-scope global file rejected (zero files created).
    let global_js = backend
        .profiles
        .paths()
        .profiles_dir()
        .join("global-only.js");
    fs::write(&global_js, "function main(c) { return c; }\n").unwrap();
    for bad_file in ["../global-only.js", "hooks/does-not-exist.js", "/etc/hosts"] {
        let err = handle_pipeline_upsert_step(
            &mut backend,
            &auth,
            "profile",
            Some(id.as_str()),
            serde_json::json!({
                "id": "stp-js-bad-file",
                "name": "Bad File JS",
                "enabled": false,
                "op": "js",
                "with": { "file": bad_file }
            }),
            None,
            None,
        )
        .unwrap_err();
        assert!(
            matches!(
                err.code,
                ErrorCode::ValidationFailed | ErrorCode::InvalidInput | ErrorCode::NotFound
            ),
            "expected rejection for '{bad_file}', got {:?}",
            err
        );
    }
    assert!(
        !backend
            .profiles
            .paths()
            .profile_dir(id.as_str())
            .join("hooks/does-not-exist.js")
            .exists()
    );

    #[cfg(unix)]
    {
        let escape_link = hooks_dir.join("escape.js");
        std::os::unix::fs::symlink(&global_js, &escape_link).unwrap();
        let symlink_err = handle_pipeline_upsert_step(
            &mut backend,
            &auth,
            "profile",
            Some(id.as_str()),
            serde_json::json!({
                "id": "stp-js-symlink",
                "name": "Symlink Escape JS",
                "enabled": false,
                "op": "js",
                "with": { "file": "hooks/escape.js" }
            }),
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(symlink_err.code, ErrorCode::PermissionDenied);
    }

    // Global pipeline CAN reference `profiles/global-only.js`.
    let global_added = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "global",
        None,
        serde_json::json!({
            "id": "stp-global-js-file",
            "name": "Global Scoped JS",
            "enabled": true,
            "op": "js",
            "with": { "file": "global-only.js" }
        }),
        None,
        None,
    )
    .unwrap();
    assert_eq!(global_added.scope, "global");
    assert_eq!(global_added.step_count, 1);

    // 8c. Switching MCP access mode to ReadOnly blocks JS writes via live revalidation.
    backend
        .mcp
        .shared_state()
        .update_settings(McpSettings {
            enabled: true,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
            ..McpSettings::default()
        })
        .unwrap();
    let ro_err = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "profile",
        Some(id.as_str()),
        serde_json::json!({
            "id": "stp-js-ro",
            "name": "Blocked RO",
            "enabled": true,
            "op": "js",
            "with": { "code": "function main(c) { return c; }" }
        }),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(ro_err.code, ErrorCode::PermissionDenied);

    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_global_pipeline_js_validates_even_with_zero_profiles() {
    let (mut backend, dir) = super::super::tests::test_backend("mcp-global-js-empty");
    let auth = make_rw_auth(&backend);
    assert!(backend.profiles.list().is_empty());

    let dns_err = handle_pipeline_upsert_step(
        &mut backend,
        &auth,
        "global",
        None,
        serde_json::json!({
            "id": "stp-global-dns",
            "name": "Forbidden Global JS",
            "enabled": true,
            "op": "js",
            "with": { "code": "function main(c) { c.dns = { enable: true }; return c; }" }
        }),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(dns_err.code, ErrorCode::PermissionDenied);

    let ok = handle_pipeline_upsert_step(
            &mut backend,
            &auth,
            "global",
            None,
            serde_json::json!({
                "id": "stp-global-ok",
                "name": "Safe Global JS",
                "enabled": true,
                "op": "js",
                "with": { "code": "function main(c) { c.rules = ['DOMAIN,global.example,DIRECT'].concat(c.rules || []); return c; }" }
            }),
            None,
            None,
        )
        .unwrap();
    assert_eq!(ok.step_count, 1);

    let _ = fs::remove_dir_all(&dir);
}

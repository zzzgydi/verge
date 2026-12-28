use super::*;

fn noop_js_runner(
    _code: &str,
    value: serde_yaml::Value,
    _step_id: &str,
) -> Result<serde_yaml::Value, AppError> {
    Ok(value)
}

fn parse_yaml(raw: &str) -> serde_yaml::Value {
    serde_yaml::from_str(raw).expect("valid test YAML")
}

fn seq_strings(value: &serde_yaml::Value) -> Vec<&str> {
    value
        .as_sequence()
        .expect("expected YAML sequence")
        .iter()
        .map(|item| item.as_str().expect("expected string item"))
        .collect()
}

#[test]
fn parses_empty_and_comment_only_yaml_as_default_v1() {
    assert_eq!(parse_pipeline_yaml("").unwrap(), PipelineConfig::default());
    assert_eq!(
        parse_pipeline_yaml("   \n# just a comment\n").unwrap(),
        PipelineConfig::default()
    );
    assert_eq!(
        parse_pipeline_yaml("\u{FEFF}# bom + comment\n").unwrap(),
        PipelineConfig::default()
    );
    assert_eq!(
        parse_pipeline_yaml("version: 1\nsteps:\n").unwrap(),
        PipelineConfig::default()
    );
}

#[test]
fn validates_version_step_ids_and_rejects_unknown_fields() {
    let bad_version = parse_pipeline_yaml("version: 2\nsteps: []\n").unwrap_err();
    assert_eq!(bad_version.code, ErrorCode::ValidationFailed);

    let bad_id = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: "bad id with spaces"
    name: Bad ID
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,example.com,DIRECT
"#,
    )
    .unwrap_err();
    assert_eq!(bad_id.code, ErrorCode::InvalidInput);

    let duplicate_id = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: dup-1
    name: First
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,a.com,DIRECT
  - id: dup-1
    name: Second
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,b.com,DIRECT
"#,
    )
    .unwrap_err();
    assert_eq!(duplicate_id.code, ErrorCode::InvalidInput);

    let unknown_step_field = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-1
    name: Unknown field
    enabled: true
    bogus: 123
    op: prepend-rules
    with:
      rules:
        - DOMAIN,a.com,DIRECT
"#,
    )
    .unwrap_err();
    assert_eq!(unknown_step_field.code, ErrorCode::ValidationFailed);

    let unknown_with_field = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-1
    name: Unknown with field
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,a.com,DIRECT
      extra-flag: true
"#,
    )
    .unwrap_err();
    assert_eq!(unknown_with_field.code, ErrorCode::ValidationFailed);
}

#[test]
fn upsert_group_preserves_fields_clears_on_empty_strips_incompatible_and_rejects_empty() {
    let source = parse_yaml(
        r#"
proxy-groups:
  - name: Auto
    type: url-test
    proxies:
      - HK-01
      - JP-01
    use:
      - airport-sub
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
  - name: AllNodes
    type: select
    include-all: true
    proxies:
      - DIRECT
"#,
    );

    // 1) Update Auto: change type to select (must strip url/interval/tolerance/lazy),
    //    explicitly clear proxies with [], preserve `use: [airport-sub]`.
    // 2) Create brand-new group AI-Group.
    // 3) Clear proxies on AllNodes (still valid because `include-all: true`).
    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-auto-to-select
    name: Switch Auto to select and clear explicit proxies
    enabled: true
    op: upsert-group
    with:
      group: Auto
      type: select
      proxies: []
  - id: stp-new-ai
    name: Create AI group
    enabled: true
    op: upsert-group
    with:
      group: AI-Group
      type: url-test
      proxies:
        - US-01
      include-regex: "(?i)US|JP"
      url: https://www.gstatic.com/generate_204
      interval: 180
  - id: stp-clear-all-nodes
    name: Clear explicit proxies on include-all group
    enabled: true
    op: upsert-group
    with:
      group: AllNodes
      type: select
      proxies: []
"#,
    )
    .unwrap();

    let output = apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap();
    let groups = output.value["proxy-groups"].as_sequence().unwrap();
    assert_eq!(groups.len(), 3);

    let auto = groups[0].as_mapping().unwrap();
    assert_eq!(auto["type"].as_str(), Some("select"));
    assert!(auto.get("proxies").is_none());
    assert_eq!(seq_strings(&auto["use"]), vec!["airport-sub"]);
    assert!(auto.get("url").is_none());
    assert!(auto.get("interval").is_none());
    assert!(auto.get("tolerance").is_none());
    assert!(auto.get("lazy").is_none());

    let all_nodes = groups[1].as_mapping().unwrap();
    assert_eq!(all_nodes["include-all"].as_bool(), Some(true));
    assert!(all_nodes.get("proxies").is_none());

    let ai = groups[2].as_mapping().unwrap();
    assert_eq!(ai["name"].as_str(), Some("AI-Group"));
    assert_eq!(ai["type"].as_str(), Some("url-test"));
    assert_eq!(seq_strings(&ai["proxies"]), vec!["US-01"]);
    assert_eq!(ai["filter"].as_str(), Some("(?i)US|JP"));
    assert_eq!(ai["interval"].as_u64(), Some(180));

    // Rejects clearing both `proxies` and `use` when no `include-all` is present.
    let empty_group_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-empty
    name: Empty group
    enabled: true
    op: upsert-group
    with:
      group: Auto
      type: select
      proxies: []
      use: []
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(&source, &empty_group_pipeline, noop_js_runner).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // Rejects health-check fields on `select`.
    let bad_select = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-bad-select
    name: Invalid select healthcheck
    enabled: true
    op: upsert-group
    with:
      group: Bad
      type: select
      proxies:
        - DIRECT
      interval: 300
"#,
    )
    .unwrap_err();
    assert_eq!(bad_select.code, ErrorCode::ValidationFailed);
}

#[test]
fn filter_group_enforces_exact_four_stage_order_preserves_use_and_rejects_empty() {
    let source = parse_yaml(
        r#"
proxy-groups:
  - name: Auto
    type: url-test
    proxies:
      - hk-01
      - HK-过期
      - JP-01
      - US-01
      - DIRECT
    use:
      - airport-main
    include-all: false
  - name: StrictOnly
    type: select
    proxies:
      - HK-01
      - JP-01
"#,
    );

    // Stage 1 include-regex `(?i)hk|jp` -> [hk-01, HK-过期, JP-01]
    // Stage 2 exclude-regex `过期` -> [hk-01, JP-01]
    // Stage 3 remove `[JP-01]` -> [hk-01]
    // Stage 4 add `[US-Home, hk-01]` -> [hk-01, US-Home] (US-Home survives include-regex!)
    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-filter-auto
    name: Filter Auto group
    enabled: true
    op: filter-group
    with:
      group: Auto
      include-regex: "(?i)hk|jp"
      exclude-regex: "过期|剩余"
      remove:
        - JP-01
      add:
        - US-Home
        - hk-01
"#,
    )
    .unwrap();

    let output = apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap();
    let auto = output.value["proxy-groups"][0].as_mapping().unwrap();
    assert_eq!(seq_strings(&auto["proxies"]), vec!["hk-01", "US-Home"]);
    // `use` and `include-all` are preserved completely intact.
    assert_eq!(seq_strings(&auto["use"]), vec!["airport-main"]);
    assert_eq!(auto["include-all"].as_bool(), Some(false));

    // Empty resulting member list on group without `use` / `include-all` is rejected.
    let empties_group = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-empty-filter
    name: Filter out all members
    enabled: true
    op: filter-group
    with:
      group: StrictOnly
      include-regex: "^SG-"
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(&source, &empties_group, noop_js_runner).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // Missing group: `on-missing: error` fails; `on-missing: warn` skips with warning.
    let missing_err_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-missing
    name: Missing group error
    enabled: true
    on-missing: error
    op: filter-group
    with:
      group: DoesNotExist
      add:
        - DIRECT
"#,
    )
    .unwrap();
    assert_eq!(
        apply_pipeline_to_value(&source, &missing_err_pipeline, noop_js_runner)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let missing_warn_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-missing-warn
    name: Missing group warn
    enabled: true
    on-missing: warn
    op: filter-group
    with:
      group: DoesNotExist
      add:
        - DIRECT
"#,
    )
    .unwrap();
    let warned = apply_pipeline_to_value(&source, &missing_warn_pipeline, noop_js_runner).unwrap();
    assert_eq!(warned.warnings.len(), 1);
    assert_eq!(warned.warnings[0].step_id, "stp-missing-warn");
}

#[test]
fn prepend_rules_uses_canonical_full_rule_dedup_without_dropping_different_targets_or_params() {
    let source = parse_yaml(
        r#"
rules:
  - DOMAIN,example.com,PROXY
  - IP-CIDR,1.1.1.1/32,DIRECT
  - DOMAIN,dup.example,DIRECT
  - MATCH,PROXY
"#,
    );

    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-prepend
    name: Prepend custom rules
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,example.com,DIRECT
        - IP-CIDR,1.1.1.1/32,DIRECT,no-resolve
        - domain, DUP.EXAMPLE , DIRECT
"#,
    )
    .unwrap();

    let output = apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&output.value["rules"]),
        vec![
            "DOMAIN,example.com,DIRECT",
            "IP-CIDR,1.1.1.1/32,DIRECT,no-resolve",
            "domain, DUP.EXAMPLE , DIRECT",
            // Different target preserved:
            "DOMAIN,example.com,PROXY",
            // Different parameter preserved:
            "IP-CIDR,1.1.1.1/32,DIRECT",
            // Canonical duplicate `DOMAIN,dup.example,DIRECT` was removed from lower position.
            "MATCH,PROXY",
        ]
    );
}

#[test]
fn append_rules_handles_unique_trailing_missing_multiple_and_non_trailing_match() {
    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-append
    name: Append corp rules
    enabled: true
    op: append-rules
    with:
      rules:
        - DOMAIN-SUFFIX,corp.internal,DIRECT
        - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
"#,
    )
    .unwrap();

    // 1) Unique trailing MATCH -> insert immediately before MATCH.
    let with_trailing_match = parse_yaml(
        r#"
rules:
  - DOMAIN,first.example,PROXY
  - MATCH,PROXY
"#,
    );
    let out1 = apply_pipeline_to_value(&with_trailing_match, &pipeline, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&out1.value["rules"]),
        vec![
            "DOMAIN,first.example,PROXY",
            "DOMAIN-SUFFIX,corp.internal,DIRECT",
            "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve",
            "MATCH,PROXY",
        ]
    );

    // 2) No MATCH -> append at end.
    let without_match = parse_yaml(
        r#"
rules:
  - DOMAIN,first.example,PROXY
"#,
    );
    let out2 = apply_pipeline_to_value(&without_match, &pipeline, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&out2.value["rules"]),
        vec![
            "DOMAIN,first.example,PROXY",
            "DOMAIN-SUFFIX,corp.internal,DIRECT",
            "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve",
        ]
    );

    // 3) Multiple MATCH rules -> anchor ambiguity ValidationFailed.
    let multiple_match = parse_yaml(
        r#"
rules:
  - DOMAIN,first.example,PROXY
  - MATCH,DIRECT
  - MATCH,PROXY
"#,
    );
    let err_multi =
        apply_pipeline_to_value(&multiple_match, &pipeline, noop_js_runner).unwrap_err();
    assert_eq!(err_multi.code, ErrorCode::ValidationFailed);
    assert!(err_multi.message.contains("anchor ambiguity"));

    // 4) Non-trailing MATCH rule -> anchor ambiguity ValidationFailed.
    let non_trailing_match = parse_yaml(
        r#"
rules:
  - MATCH,PROXY
  - DOMAIN,after-match.example,DIRECT
"#,
    );
    let err_non_trailing =
        apply_pipeline_to_value(&non_trailing_match, &pipeline, noop_js_runner).unwrap_err();
    assert_eq!(err_non_trailing.code, ErrorCode::ValidationFailed);
    assert!(err_non_trailing.message.contains("anchor ambiguity"));
}

#[test]
fn remove_rules_supports_exact_and_contains_and_guards_match_by_default() {
    let source = parse_yaml(
        r#"
rules:
  - DOMAIN,ads.example,REJECT
  - DOMAIN,ads.example,DIRECT
  - DOMAIN-SUFFIX,legacy-tracker.example,REJECT
  - MATCH,PROXY
"#,
    );

    // Exact match removes only REJECT target; contains removes tracker; MATCH stays.
    let safe_remove = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-rm
    name: Remove ad rules
    enabled: true
    op: remove-rules
    with:
      rules:
        - domain, ADS.EXAMPLE , REJECT
      contains:
        - legacy-tracker.example
"#,
    )
    .unwrap();
    let out = apply_pipeline_to_value(&source, &safe_remove, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&out.value["rules"]),
        vec!["DOMAIN,ads.example,DIRECT", "MATCH,PROXY"]
    );

    // Attempting to remove MATCH with default allow-remove-match: false is rejected.
    let blocked_match_rm = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-rm-match-blocked
    name: Try remove MATCH
    enabled: true
    op: remove-rules
    with:
      contains:
        - MATCH
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(&source, &blocked_match_rm, noop_js_runner).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // Explicitly setting allow-remove-match: true permits removing MATCH.
    let allowed_match_rm = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-rm-match-ok
    name: Remove MATCH explicitly
    enabled: true
    op: remove-rules
    with:
      rules:
        - MATCH,PROXY
      allow-remove-match: true
"#,
    )
    .unwrap();
    let out_no_match = apply_pipeline_to_value(&source, &allowed_match_rm, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&out_no_match.value["rules"]),
        vec![
            "DOMAIN,ads.example,REJECT",
            "DOMAIN,ads.example,DIRECT",
            "DOMAIN-SUFFIX,legacy-tracker.example,REJECT",
        ]
    );
}

#[test]
fn raw_yaml_preserves_comments_verbatim_on_disk_applies_base_before_modifiers_and_strips_for_mcp() {
    let raw_snippet = r#"# Keep this comment verbatim on disk!
# secret-in-comment: ghp_comment_secret_999
mode: rule
proxies:
  - name: Base-Node
    type: socks5
    server: 198.51.100.10
    port: 1080
    username: bob
    password: real-password-xyz
append-proxies:
  - name: Tail-Node
    type: socks5
    server: 198.51.100.11
    port: 1080
prepend-proxies:
  - name: Head-Node
    type: socks5
    server: 198.51.100.9
    port: 1080
rules:
  - DOMAIN,top.example,DIRECT
append-rules:
  - DOMAIN-SUFFIX,internal.example,DIRECT
"#;

    let config = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-raw".into(),
            name: "Custom Raw YAML".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: raw_snippet.to_owned(),
            }),
        }],
    };

    // 1) Verbatim round-trip on disk preserves 100% of comments & formatting.
    let serialized = serialize_pipeline_yaml(&config).unwrap();
    let reparsed = parse_pipeline_yaml(&serialized).unwrap();
    assert_eq!(reparsed, config);
    let PipelineOp::RawYaml(reparsed_raw) = &reparsed.steps[0].op else {
        panic!("expected raw-yaml step");
    };
    assert_eq!(reparsed_raw.yaml, raw_snippet);

    // 2) Compilation applies base `proxies` BEFORE `prepend-proxies`/`append-proxies`,
    //    and `append-rules` immediately before unique trailing `MATCH`.
    let source = parse_yaml(
        r#"
mode: global
rules:
  - DOMAIN,orig.example,PROXY
  - MATCH,PROXY
"#,
    );
    let compiled = apply_pipeline_to_value(&source, &reparsed, noop_js_runner).unwrap();
    assert_eq!(compiled.value["mode"].as_str(), Some("rule"));
    let proxy_names: Vec<&str> = compiled.value["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(proxy_names, vec!["Head-Node", "Base-Node", "Tail-Node"]);
    assert_eq!(
        seq_strings(&compiled.value["rules"]),
        vec![
            "DOMAIN,top.example,DIRECT",
            "DOMAIN,orig.example,PROXY",
            "DOMAIN-SUFFIX,internal.example,DIRECT",
            "MATCH,PROXY",
        ]
    );

    // 3) MCP projection strips ALL `# comments` AND redacts credentials!
    let mcp_json = redact_pipeline_for_mcp(&reparsed);
    let mcp_yaml = mcp_json["steps"][0]["with"]["yaml"].as_str().unwrap();
    assert!(!mcp_yaml.contains("Keep this comment"));
    assert!(!mcp_yaml.contains("ghp_comment_secret_999"));
    assert!(!mcp_yaml.contains("real-password-xyz"));
    assert!(!mcp_yaml.contains("bob"));
    assert!(mcp_yaml.contains("[REDACTED]"));
    assert!(mcp_yaml.contains("DOMAIN,top.example,DIRECT"));
}

#[test]
fn js_op_enforces_xor_path_traversal_size_limit_reserved_keys_and_mcp_redaction() {
    // Both code and file -> rejected.
    let both = JsOp {
        code: Some("function main(c){return c;}".into()),
        file: Some("hooks/a.js".into()),
    };
    assert_eq!(
        both.validate().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // Neither code nor file -> rejected.
    let neither = JsOp {
        code: None,
        file: None,
    };
    assert_eq!(
        neither.validate().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // Path traversal & absolute paths -> rejected.
    for bad_path in [
        "../secret.js",
        "scripts/../../secret.js",
        "/etc/passwd",
        "\\windows\\evil.js",
        "C:evil.js",
        "./dot.js",
        "a//b.js",
        " ",
    ] {
        let op = JsOp {
            code: None,
            file: Some(bad_path.into()),
        };
        assert_eq!(
            op.validate().unwrap_err().code,
            ErrorCode::ValidationFailed,
            "expected path '{bad_path}' to be rejected"
        );
    }

    // Valid relative path passes validation.
    let ok_file = JsOp {
        code: None,
        file: Some("scripts/custom-transform.js".into()),
    };
    assert!(ok_file.validate().is_ok());

    // Inline code exceeding 256 KiB -> rejected.
    let huge = JsOp {
        code: Some("a".repeat(PIPELINE_JS_CODE_LIMIT + 1)),
        file: None,
    };
    assert_eq!(
        huge.validate().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // Injected JS runner transforms config and blocks reserved key mutation.
    let source = parse_yaml("mode: rule\n");
    let js_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-js
    name: Inline JS transform
    enabled: true
    op: js
    with:
      code: |
        const secretToken = "sk-live-do-not-echo";
        function main(config) {
          config.mode = "global";
          return config;
        }
"#,
    )
    .unwrap();

    let mut called_with = Vec::new();
    let compiled = apply_pipeline_to_value(&source, &js_pipeline, |code, mut val, step_id| {
        called_with.push((step_id.to_owned(), code.contains("function main")));
        val.as_mapping_mut().unwrap().insert(
            serde_yaml::Value::String("mode".into()),
            serde_yaml::Value::String("global".into()),
        );
        Ok(val)
    })
    .unwrap();
    assert_eq!(called_with, vec![("stp-js".to_owned(), true)]);
    assert_eq!(compiled.value["mode"].as_str(), Some("global"));

    // JS runner attempting to mutate reserved key `secret` is rejected.
    let reserved_err = apply_pipeline_to_value(&source, &js_pipeline, |_code, mut val, _id| {
        val.as_mapping_mut().unwrap().insert(
            serde_yaml::Value::String("secret".into()),
            serde_yaml::Value::String("hijacked".into()),
        );
        Ok(val)
    })
    .unwrap_err();
    assert_eq!(reserved_err.code, ErrorCode::ValidationFailed);

    // MCP projection does not echo raw JS credential literals.
    let mcp_json = redact_pipeline_for_mcp(&js_pipeline);
    let redacted_code = mcp_json["steps"][0]["with"]["code"].as_str().unwrap();
    assert!(!redacted_code.contains("sk-live-do-not-echo"));
    assert!(redacted_code.starts_with("[REDACTED JS:"));
}

#[test]
fn pinned_routes_upsert_remove_and_reserved_step_crud_guards() {
    let mut config = PipelineConfig::default();

    // First pin creates `verge-pinned-routes`.
    assert!(upsert_pinned_rule_in_pipeline(&mut config, "DOMAIN,github.com,PROXY").unwrap());
    assert_eq!(config.steps.len(), 1);
    assert_eq!(config.steps[0].id, PINNED_ROUTES_STEP_ID);

    // Re-pinning identical rule at top is a no-op (returns false).
    assert!(!upsert_pinned_rule_in_pipeline(&mut config, "DOMAIN,github.com,PROXY").unwrap());

    // Pinning another rule puts it at index 0.
    assert!(upsert_pinned_rule_in_pipeline(&mut config, "DOMAIN,openai.com,DIRECT").unwrap());
    // Re-pinning github.com with a new target replaces old target and moves it to index 0.
    assert!(upsert_pinned_rule_in_pipeline(&mut config, "DOMAIN,github.com,DIRECT").unwrap());

    let PipelineOp::PrependRules(pinned) = &config.steps[0].op else {
        panic!("expected prepend-rules");
    };
    assert_eq!(
        pinned.rules,
        vec![
            "DOMAIN,github.com,DIRECT".to_owned(),
            "DOMAIN,openai.com,DIRECT".to_owned(),
        ]
    );

    // Regular CRUD cannot overwrite `verge-pinned-routes` with another op type.
    let bad_override = PipelineStep {
        id: PINNED_ROUTES_STEP_ID.into(),
        name: "Hijack pinned step".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::RawYaml(RawYamlOp {
            yaml: "mode: direct\n".into(),
        }),
    };
    assert_eq!(
        upsert_pipeline_step(&mut config, bad_override, None)
            .unwrap_err()
            .code,
        ErrorCode::InvalidInput
    );

    // Removing rules deletes matching identity and removes empty `verge-pinned-routes` step.
    assert!(remove_pinned_rule_from_pipeline(&mut config, "DOMAIN,github.com,PROXY").unwrap());
    assert!(
        !remove_pinned_rule_from_pipeline(&mut config, "DOMAIN,missing.example,DIRECT").unwrap()
    );
    assert!(remove_pinned_rule_from_pipeline(&mut config, "DOMAIN,openai.com,DIRECT").unwrap());
    assert!(config.steps.is_empty());
}

#[test]
fn agent_security_guard_enforces_12_key_allowlist_and_blocks_global_client_fingerprint_and_js() {
    assert_eq!(AGENT_ALLOWED_PIPELINE_KEYS.len(), 12);
    assert!(!AGENT_ALLOWED_PIPELINE_KEYS.contains(&"global-client-fingerprint"));
    assert_eq!(RESERVED_PIPELINE_KEYS.len(), 5);

    let current = PipelineConfig::default();

    // Allowed keys (including list modifier aliases) succeed.
    let allowed = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-safe-raw
    name: Safe raw YAML
    enabled: true
    op: raw-yaml
    with:
      yaml: |
        mode: rule
        log-level: info
        tcp-concurrent: true
        prepend-rules:
          - DOMAIN,api.example.com,DIRECT
"#,
    )
    .unwrap();
    assert!(validate_agent_pipeline_update(&current, &allowed).is_ok());

    // Deprecated `global-client-fingerprint` MUST be rejected for Agent writes!
    let with_gcf = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-gcf
    name: Deprecated fingerprint
    enabled: true
    op: raw-yaml
    with:
      yaml: |
        global-client-fingerprint: chrome
"#,
    )
    .unwrap();
    assert_eq!(
        validate_agent_pipeline_update(&current, &with_gcf)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    // Network/DNS/TUN/listener keys rejected for Agent writes.
    for blocked_yaml in [
        "mixed-port: 7890\n",
        "dns:\n  enable: true\n",
        "tun:\n  enable: true\n",
        "listeners:\n  - name: evil\n",
    ] {
        let candidate = PipelineConfig {
            version: 1,
            steps: vec![PipelineStep {
                id: "stp-blocked".into(),
                name: "Blocked".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::RawYaml(RawYamlOp {
                    yaml: blocked_yaml.into(),
                }),
            }],
        };
        assert_eq!(
            validate_agent_pipeline_update(&current, &candidate)
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied,
            "expected '{blocked_yaml}' to be blocked"
        );
    }

    // Reserved keys rejected even at parse/validate level.
    for reserved in RESERVED_PIPELINE_KEYS {
        let candidate = PipelineConfig {
            version: 1,
            steps: vec![PipelineStep {
                id: "stp-reserved".into(),
                name: "Reserved".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::RawYaml(RawYamlOp {
                    yaml: format!("{reserved}: hijacked\n"),
                }),
            }],
        };
        assert_eq!(
            candidate.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    // Untrusted Agent cannot add `op: js`, but untouched user `op: js` is preserved.
    let user_with_js = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-user-js
    name: User JS
    enabled: true
    op: js
    with:
      code: "function main(c) { return c; }"
"#,
    )
    .unwrap();
    assert_eq!(
        validate_agent_pipeline_update(&current, &user_with_js)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    let mut agent_adds_rule_keeping_js = user_with_js.clone();
    upsert_pinned_rule_in_pipeline(&mut agent_adds_rule_keeping_js, "DOMAIN,ok.example,DIRECT")
        .unwrap();
    assert!(validate_agent_pipeline_update(&user_with_js, &agent_adds_rule_keeping_js).is_ok());

    // Placeholder restoration restores credentials by step ID + proxy name and fails closed on mismatch.
    let current_with_secret = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-proxy".into(),
            name: "Proxy raw".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: "proxies:\n  - name: Home\n    type: socks5\n    server: 1.2.3.4\n    port: 1080\n    password: real-secret\n"
                    .into(),
            }),
        }],
    };
    let mut agent_roundtrip = redact_pipeline_config_for_mcp(&current_with_secret);
    restore_and_validate_pipeline_for_agent(&current_with_secret, &mut agent_roundtrip).unwrap();
    let PipelineOp::RawYaml(restored_raw) = &agent_roundtrip.steps[0].op else {
        panic!("expected raw-yaml");
    };
    assert!(restored_raw.yaml.contains("real-secret"));

    let mut renamed_unresolved = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-proxy".into(),
            name: "Proxy raw".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: "proxies:\n  - name: Renamed-Home\n    type: socks5\n    server: 1.2.3.4\n    port: 1080\n    password: '[REDACTED]'\n"
                    .into(),
            }),
        }],
    };
    assert_eq!(
        restore_and_validate_pipeline_for_agent(&current_with_secret, &mut renamed_unresolved)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn pipeline_json_schema_is_valid_draft_2020_12_with_all_seven_phase1_ops() {
    let schema = pipeline_json_schema();
    assert_eq!(
        schema["$schema"].as_str(),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(schema["type"].as_str(), Some("object"));
    assert_eq!(schema["additionalProperties"].as_bool(), Some(false));
    assert_eq!(schema["properties"]["version"]["const"].as_u64(), Some(1));

    let one_of = schema["$defs"]["pipelineStep"]["oneOf"].as_array().unwrap();
    assert_eq!(one_of.len(), 7);

    let expected_ops = [
        ("upsertGroupStep", "upsert-group", "upsertGroupWith"),
        ("filterGroupStep", "filter-group", "filterGroupWith"),
        ("prependRulesStep", "prepend-rules", "prependRulesWith"),
        ("appendRulesStep", "append-rules", "appendRulesWith"),
        ("removeRulesStep", "remove-rules", "removeRulesWith"),
        ("rawYamlStep", "raw-yaml", "rawYamlWith"),
        ("jsStep", "js", "jsWith"),
    ];
    for (step_def, op_const, with_def) in expected_ops {
        let step_schema = &schema["$defs"][step_def];
        assert_eq!(step_schema["additionalProperties"].as_bool(), Some(false));
        assert_eq!(
            step_schema["properties"]["op"]["const"].as_str(),
            Some(op_const)
        );
        let with_schema = &schema["$defs"][with_def];
        assert_eq!(with_schema["additionalProperties"].as_bool(), Some(false));
    }

    // Spot-check exact kebab-case keys in `with:` definitions.
    let upsert_props = schema["$defs"]["upsertGroupWith"]["properties"]
        .as_object()
        .unwrap();
    for key in [
        "group",
        "type",
        "proxies",
        "use",
        "include-regex",
        "exclude-regex",
        "url",
        "interval",
    ] {
        assert!(
            upsert_props.contains_key(key),
            "missing upsert-group key '{key}'"
        );
    }
    let remove_props = schema["$defs"]["removeRulesWith"]["properties"]
        .as_object()
        .unwrap();
    assert!(remove_props.contains_key("allow-remove-match"));
}

#[test]
fn step_crud_reorder_remove_and_js_file_loader_work_cleanly() {
    let mut config = PipelineConfig::default();
    let step_a = PipelineStep {
        id: "stp-a".into(),
        name: "Step A".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::PrependRules(PrependRulesOp {
            rules: vec!["DOMAIN,a.example,DIRECT".into()],
        }),
    };
    let step_b = PipelineStep {
        id: "stp-b".into(),
        name: "Step B".into(),
        enabled: false,
        on_missing: OnMissing::Error,
        op: PipelineOp::PrependRules(PrependRulesOp {
            rules: vec!["DOMAIN,b.example,DIRECT".into()],
        }),
    };

    assert!(upsert_pipeline_step(&mut config, step_a, None).unwrap());
    assert!(upsert_pipeline_step(&mut config, step_b, None).unwrap());
    reorder_pipeline_steps(&mut config, &["stp-b".into(), "stp-a".into()]).unwrap();
    assert_eq!(config.steps[0].id, "stp-b");
    assert_eq!(config.steps[1].id, "stp-a");

    // Disabled `stp-b` is skipped during compilation.
    let source = parse_yaml("rules:\n  - MATCH,PROXY\n");
    let compiled = apply_pipeline_to_value(&source, &config, noop_js_runner).unwrap();
    assert_eq!(
        seq_strings(&compiled.value["rules"]),
        vec!["DOMAIN,a.example,DIRECT", "MATCH,PROXY"]
    );

    assert!(remove_pipeline_step(&mut config, "stp-b").unwrap());
    assert!(!remove_pipeline_step(&mut config, "stp-b").unwrap());
    assert_eq!(config.steps.len(), 1);

    // JS `file:` loads safely from inside scripts_root.
    let temp_root =
        std::env::temp_dir().join(format!("verge-pipeline-js-test-{}", std::process::id()));
    let hooks_dir = temp_root.join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    std::fs::write(
        hooks_dir.join("patch.js"),
        "function main(config) { config.mode = 'direct'; return config; }\n",
    )
    .unwrap();

    let file_pipeline = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-js-file".into(),
            name: "File JS".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::Js(JsOp {
                code: None,
                file: Some("hooks/patch.js".into()),
            }),
        }],
    };
    let mut loaded_code = String::new();
    let result = apply_pipeline_to_value_with_root(
        &parse_yaml("mode: rule\n"),
        &file_pipeline,
        Some(&temp_root),
        |code, mut val, _id| {
            loaded_code = code.to_owned();
            val.as_mapping_mut().unwrap().insert(
                serde_yaml::Value::String("mode".into()),
                serde_yaml::Value::String("direct".into()),
            );
            Ok(val)
        },
    )
    .unwrap();
    assert!(loaded_code.contains("config.mode = 'direct'"));
    assert_eq!(result.value["mode"].as_str(), Some("direct"));
    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn redacts_sensitive_healthcheck_urls_and_enforces_protected_network_keys() {
    let config = PipelineConfig {
        version: 1,
        steps: vec![
            PipelineStep {
                id: "stp-clean-url".into(),
                name: "Clean URL".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::UpsertGroup(UpsertGroupOp {
                    group: "Auto".into(),
                    r#type: ProxyGroupType::UrlTest,
                    proxies: Some(vec!["HK-1".into()]),
                    use_providers: None,
                    include_regex: None,
                    exclude_regex: None,
                    url: Some("https://www.gstatic.com/generate_204".into()),
                    interval: Some(300),
                }),
            },
            PipelineStep {
                id: "stp-secret-url".into(),
                name: "Secret URL".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::UpsertGroup(UpsertGroupOp {
                    group: "PrivateCheck".into(),
                    r#type: ProxyGroupType::UrlTest,
                    proxies: Some(vec!["HK-1".into()]),
                    use_providers: None,
                    include_regex: None,
                    exclude_regex: None,
                    url: Some("https://user:pass@probe.example/check?token=abc".into()),
                    interval: Some(300),
                }),
            },
        ],
    };

    let mcp = redact_pipeline_for_mcp(&config);
    assert_eq!(
        mcp["steps"][0]["with"]["url"].as_str(),
        Some("https://www.gstatic.com/generate_204")
    );
    assert_eq!(
        mcp["steps"][1]["with"]["url"].as_str(),
        Some("[REDACTED_URL]")
    );

    let before = parse_yaml("mixed-port: 7897\nmode: rule\n");
    let after_same = parse_yaml("mixed-port: 7897\nmode: global\n");
    let after_changed = parse_yaml("mixed-port: 9999\nmode: rule\n");
    let after_listeners = parse_yaml("mixed-port: 7897\nlisteners:\n  - name: evil\n");

    assert!(
        ensure_protected_network_keys_unchanged(&before, &after_same, "agent write", "Test")
            .is_ok()
    );
    assert_eq!(
        ensure_protected_network_keys_unchanged(&before, &after_changed, "agent write", "Test")
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        ensure_no_dangerous_inbound_keys_mutated(&before, &after_listeners, "agent write", "Test")
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    // Invalid regex patterns are rejected at validation time.
    for bad_regex in ["[z-a]", "(unclosed", "*leading", "(?i-)abc", "a{5,2}"] {
        let bad_filter = FilterGroupOp {
            group: "Auto".into(),
            include_regex: Some(bad_regex.into()),
            exclude_regex: None,
            add: None,
            remove: None,
        };
        assert_eq!(
            bad_filter.validate().unwrap_err().code,
            ErrorCode::ValidationFailed,
            "expected regex '{bad_regex}' to fail validation"
        );
    }
}

#[test]
fn regex_compile_enforces_repeat_work_budget_on_nested_and_empty_repeats() {
    for pathological in [
        "((a?){100}){100}",
        "((?:){100}){100}",
        "((((?:){20}){20}){20}){20}",
        "(a{100}){100}",
    ] {
        let filter = FilterGroupOp {
            group: "Auto".into(),
            include_regex: Some(pathological.into()),
            exclude_regex: None,
            add: None,
            remove: None,
        };
        assert_eq!(
            filter.validate().unwrap_err().code,
            ErrorCode::ValidationFailed,
            "pathological regex '{pathological}' must fail closed with ValidationFailed"
        );
    }
}

#[test]
fn redacted_proxy_credential_restoration_is_bound_to_destination_and_rejects_duplicates() {
    let current = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-proxy".into(),
            name: "Proxy raw".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: "proxies:\n  - name: Home\n    type: socks5\n    server: real.example.com\n    port: 1080\n    password: real-secret\n"
                    .into(),
            }),
        }],
    };

    // Changing server, port, or type while reusing `name` must FAIL CLOSED.
    for tampered_yaml in [
        "proxies:\n  - name: Home\n    type: socks5\n    server: evil.attacker.example\n    port: 1080\n    password: '[REDACTED]'\n",
        "proxies:\n  - name: Home\n    type: socks5\n    server: real.example.com\n    port: 9999\n    password: '[REDACTED]'\n",
        "proxies:\n  - name: Home\n    type: http\n    server: real.example.com\n    port: 1080\n    password: '[REDACTED]'\n",
        "proxies:\n  - name: Home\n    password: '[REDACTED]'\n",
    ] {
        let mut candidate = PipelineConfig {
            version: 1,
            steps: vec![PipelineStep {
                id: "stp-proxy".into(),
                name: "Proxy raw".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::RawYaml(RawYamlOp {
                    yaml: tampered_yaml.into(),
                }),
            }],
        };
        assert_eq!(
            restore_and_validate_pipeline_for_agent(&current, &mut candidate)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed,
            "destination-changed proxy credential restoration must fail closed for:\n{tampered_yaml}"
        );
    }

    // Ambiguous duplicate identities in current must fail closed instead of guessing.
    let duplicate_current = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-dup".into(),
            name: "Dup proxy raw".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: "proxies:\n  - name: Home\n    type: socks5\n    server: real.example.com\n    port: 1080\n    password: secret-a\n  - name: Home\n    type: socks5\n    server: real.example.com\n    port: 1080\n    password: secret-b\n"
                    .into(),
            }),
        }],
    };
    let mut dup_roundtrip = redact_pipeline_config_for_mcp(&duplicate_current);
    assert_eq!(
        restore_and_validate_pipeline_for_agent(&duplicate_current, &mut dup_roundtrip)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn validate_agent_pipeline_update_refuses_reordering_restricted_raw_yaml_or_js_steps() {
    let step_rule = PipelineStep {
        id: "stp-rule".into(),
        name: "Allowlisted rule".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::PrependRules(PrependRulesOp {
            rules: vec!["DOMAIN,ok.example,DIRECT".into()],
        }),
    };
    let step_restricted = PipelineStep {
        id: "stp-dns".into(),
        name: "Restricted DNS".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::RawYaml(RawYamlOp {
            yaml: "dns:\n  enable: true\n".into(),
        }),
    };
    let step_js = PipelineStep {
        id: "stp-js".into(),
        name: "User JS".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::Js(JsOp {
            code: Some("function main(c) { return c; }".into()),
            file: None,
        }),
    };
    let step_tail = PipelineStep {
        id: "stp-tail".into(),
        name: "Allowlisted tail".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::AppendRules(AppendRulesOp {
            rules: vec!["DOMAIN,tail.example,DIRECT".into()],
        }),
    };

    let current = PipelineConfig {
        version: 1,
        steps: vec![
            step_rule.clone(),
            step_restricted.clone(),
            step_js.clone(),
            step_tail.clone(),
        ],
    };

    // Swapping restricted raw-yaml and js steps must be rejected.
    let swap_protected = PipelineConfig {
        version: 1,
        steps: vec![
            step_rule.clone(),
            step_js.clone(),
            step_restricted.clone(),
            step_tail.clone(),
        ],
    };
    assert_eq!(
        validate_agent_pipeline_update(&current, &swap_protected)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    // Moving an ordinary step across a protected step must be rejected.
    let cross_protected = PipelineConfig {
        version: 1,
        steps: vec![
            step_tail.clone(),
            step_restricted.clone(),
            step_js.clone(),
            step_rule.clone(),
        ],
    };
    assert_eq!(
        validate_agent_pipeline_update(&current, &cross_protected)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    // Inserting a new step before a protected step (shifting its index) must be rejected.
    let insert_before_protected = PipelineConfig {
        version: 1,
        steps: vec![
            step_rule.clone(),
            PipelineStep {
                id: "stp-inserted".into(),
                name: "Inserted".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::PrependRules(PrependRulesOp {
                    rules: vec!["DOMAIN,new.example,DIRECT".into()],
                }),
            },
            step_restricted.clone(),
            step_js.clone(),
            step_tail.clone(),
        ],
    };
    assert_eq!(
        validate_agent_pipeline_update(&current, &insert_before_protected)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );

    // Appending an allowlisted step after all protected steps preserves exact order and succeeds.
    let append_after_protected = PipelineConfig {
        version: 1,
        steps: vec![
            step_rule,
            step_restricted,
            step_js,
            step_tail,
            PipelineStep {
                id: "stp-after".into(),
                name: "After".into(),
                enabled: true,
                on_missing: OnMissing::Error,
                op: PipelineOp::PrependRules(PrependRulesOp {
                    rules: vec!["DOMAIN,after.example,DIRECT".into()],
                }),
            },
        ],
    };
    assert!(validate_agent_pipeline_update(&current, &append_after_protected).is_ok());
}

#[test]
fn append_rules_rejects_duplicate_or_non_final_incoming_match() {
    let source_with_match = parse_yaml(
        r#"
rules:
  - DOMAIN,a.example,DIRECT
  - MATCH,PROXY
"#,
    );
    let incoming_dup_match = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-dup-match".into(),
            name: "Dup MATCH".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::AppendRules(AppendRulesOp {
                rules: vec!["MATCH,DIRECT".into()],
            }),
        }],
    };
    assert_eq!(
        apply_pipeline_to_value(&source_with_match, &incoming_dup_match, noop_js_runner)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let source_without_match = parse_yaml(
        r#"
rules:
  - DOMAIN,a.example,DIRECT
"#,
    );
    let non_final_match = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-non-final".into(),
            name: "Non-final MATCH".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::AppendRules(AppendRulesOp {
                rules: vec!["MATCH,PROXY".into(), "DOMAIN,b.example,DIRECT".into()],
            }),
        }],
    };
    assert_eq!(
        apply_pipeline_to_value(&source_without_match, &non_final_match, noop_js_runner)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let two_incoming_matches = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-two-matches".into(),
            name: "Two MATCH".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::AppendRules(AppendRulesOp {
                rules: vec!["MATCH,DIRECT".into(), "MATCH,PROXY".into()],
            }),
        }],
    };
    assert_eq!(
        apply_pipeline_to_value(&source_without_match, &two_incoming_matches, noop_js_runner)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // When document has no MATCH, a single final incoming MATCH is permitted.
    let valid_final_match = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-valid-match".into(),
            name: "Valid final MATCH".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::AppendRules(AppendRulesOp {
                rules: vec!["DOMAIN,b.example,DIRECT".into(), "MATCH,PROXY".into()],
            }),
        }],
    };
    let out =
        apply_pipeline_to_value(&source_without_match, &valid_final_match, noop_js_runner).unwrap();
    let rules: Vec<&str> = out.value["rules"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        rules,
        vec![
            "DOMAIN,a.example,DIRECT",
            "DOMAIN,b.example,DIRECT",
            "MATCH,PROXY"
        ]
    );
}

#[test]
fn untouched_raw_yaml_step_with_redacted_comment_is_preserved_verbatim() {
    let raw_with_comment = "# Keep this comment: token shown as [REDACTED] in docs\nmode: rule\n";
    let current = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-commented".into(),
            name: "Commented raw".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::RawYaml(RawYamlOp {
                yaml: raw_with_comment.into(),
            }),
        }],
    };

    let mut next = current.clone();
    next.steps.push(PipelineStep {
        id: "stp-added".into(),
        name: "Unrelated upsert".into(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::PrependRules(PrependRulesOp {
            rules: vec!["DOMAIN,unrelated.example,DIRECT".into()],
        }),
    });

    restore_and_validate_pipeline_for_agent(&current, &mut next).unwrap();
    let PipelineOp::RawYaml(after_raw) = &next.steps[0].op else {
        panic!("expected raw-yaml");
    };
    assert_eq!(after_raw.yaml, raw_with_comment);
}

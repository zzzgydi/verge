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
fn agent_security_guard_enforces_12_key_allowlist_blocks_global_client_fingerprint_and_allows_js() {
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

    // Agent can add, modify, toggle, and preserve `op: js` steps (runtime Boa sandbox
    // and control-plane/network key invariants are enforced during compile validation).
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
    assert!(validate_agent_pipeline_update(&current, &user_with_js).is_ok());

    let mut agent_adds_rule_keeping_js = user_with_js.clone();
    upsert_pinned_rule_in_pipeline(&mut agent_adds_rule_keeping_js, "DOMAIN,ok.example,DIRECT")
        .unwrap();
    assert!(validate_agent_pipeline_update(&user_with_js, &agent_adds_rule_keeping_js).is_ok());

    let mut agent_toggles_js = user_with_js.clone();
    agent_toggles_js.steps[0].enabled = false;
    assert!(validate_agent_pipeline_update(&user_with_js, &agent_toggles_js).is_ok());
    assert!(validate_agent_pipeline_update(&user_with_js, &PipelineConfig::default()).is_ok());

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
fn pipeline_json_schema_is_valid_draft_2020_12_with_all_nine_ops() {
    let schema = pipeline_json_schema();
    assert_eq!(
        schema["$schema"].as_str(),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(schema["type"].as_str(), Some("object"));
    assert_eq!(schema["additionalProperties"].as_bool(), Some(false));
    assert_eq!(schema["properties"]["version"]["const"].as_u64(), Some(1));

    let one_of = schema["$defs"]["pipelineStep"]["oneOf"].as_array().unwrap();
    assert_eq!(one_of.len(), 9);

    let expected_ops = [
        ("proxyNodeStep", "proxy-node", "proxyNodeWith"),
        ("chainProviderStep", "chain-provider", "chainProviderWith"),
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

    let proxy_node_props = schema["$defs"]["proxyNodeWith"]["properties"]
        .as_object()
        .unwrap();
    for key in ["target", "alias", "dialer", "groups", "position"] {
        assert!(
            proxy_node_props.contains_key(key),
            "missing proxy-node key '{key}'"
        );
    }
    let target_variants = schema["$defs"]["proxyNodeTarget"]["oneOf"]
        .as_array()
        .unwrap();
    assert_eq!(target_variants.len(), 4);

    let chain_provider_props = schema["$defs"]["chainProviderWith"]["properties"]
        .as_object()
        .unwrap();
    for key in ["provider", "dialer", "override-expr"] {
        assert!(
            chain_provider_props.contains_key(key),
            "missing chain-provider key '{key}'"
        );
    }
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
fn regex_compile_enforces_size_length_and_nesting_limits_and_semantics() {
    // Compiled automaton size budget rejects pathological nested quantifiers.
    for pathological in ["((a?){100}){100}", "(a{100}){100}", "(?:ab|cd){5000}"] {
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

    // Pattern byte length limit (> 512 bytes) is enforced.
    let too_long = FilterGroupOp {
        group: "Auto".into(),
        include_regex: Some("a".repeat(513)),
        exclude_regex: None,
        add: None,
        remove: None,
    };
    assert_eq!(
        too_long.validate().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // AST nesting depth limit (> 32) is enforced.
    let too_nested = FilterGroupOp {
        group: "Auto".into(),
        include_regex: Some(format!("{}a{}", "(".repeat(40), ")".repeat(40))),
        exclude_regex: None,
        add: None,
        remove: None,
    };
    assert_eq!(
        too_nested.validate().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // Empty subexpression repetitions are simplified in O(1) by `regex-syntax` and compile safely.
    let empty_repeat = FilterGroupOp {
        group: "Auto".into(),
        include_regex: Some("((?:){100}){100}".into()),
        exclude_regex: None,
        add: None,
        remove: None,
    };
    assert!(empty_repeat.validate().is_ok());

    // Shared compile_regex preserves case-sensitive default (pipeline) and case-insensitive mode (composed).
    let cs = compile::compile_regex("^HK-\\d+$", false).unwrap();
    assert!(cs.is_match("HK-01"));
    assert!(!cs.is_match("hk-01"));

    let cs_inline = compile::compile_regex("(?i)^HK-\\d+$", false).unwrap();
    assert!(cs_inline.is_match("hk-01"));

    let ci = compile::compile_regex("^HK-\\d+$", true).unwrap();
    assert!(ci.is_match("hk-01"));
    assert!(ci.is_match("HK-01"));

    let ci_override = compile::compile_regex("(?-i)^HK-\\d+$", true).unwrap();
    assert!(ci_override.is_match("HK-01"));
    assert!(!ci_override.is_match("hk-01"));

    // Unicode literals and word classes compile within budget.
    let unicode = compile::compile_regex("(?i)香港|日本|\\w+", false).unwrap();
    assert!(unicode.is_match("香港-IEPL-01"));
    assert!(unicode.is_match("日本-02"));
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
fn validate_agent_pipeline_update_refuses_reordering_restricted_raw_yaml_but_allows_js_reorder() {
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

    // Swapping across a restricted raw-yaml step (shifting its index) must be rejected.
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

    // Moving an ordinary step across a restricted raw-yaml step must be rejected.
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

    // Inserting a new step before a restricted raw-yaml step (shifting its index) must be rejected.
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

    // Reordering `op: js` relative to allowlisted steps after restricted raw-yaml succeeds.
    let reorder_js_after_protected = PipelineConfig {
        version: 1,
        steps: vec![
            step_rule.clone(),
            step_restricted.clone(),
            step_tail.clone(),
            step_js.clone(),
        ],
    };
    assert!(validate_agent_pipeline_update(&current, &reorder_js_after_protected).is_ok());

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

#[test]
fn proxy_node_target_rejects_empty_multi_key_unknown_and_conflicting_dialer() {
    let empty_target = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-empty
    name: Empty target
    enabled: true
    op: proxy-node
    with:
      target: {}
"#,
    )
    .unwrap_err();
    assert_eq!(empty_target.code, ErrorCode::ValidationFailed);

    let multi_key_target = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-multi
    name: Multi key target
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_01jh8k3m9x2q4w
        proxy: JP-Relay-01
"#,
    )
    .unwrap_err();
    assert_eq!(multi_key_target.code, ErrorCode::ValidationFailed);

    let unknown_key_target = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-unknown
    name: Unknown target key
    enabled: true
    op: proxy-node
    with:
      target:
        bogus: value
"#,
    )
    .unwrap_err();
    assert_eq!(unknown_key_target.code, ErrorCode::ValidationFailed);

    let conflicting_dialer = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-conflict
    name: Conflicting dialer-proxy
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 198.51.100.20
          port: 1080
          dialer-proxy: JP-Relay-01
      dialer: HK-Relay-01
"#,
    )
    .unwrap_err();
    assert_eq!(conflicting_dialer.code, ErrorCode::ValidationFailed);
    assert!(conflicting_dialer.message.contains("dialer-proxy"));

    for reserved in ["DIRECT", "GLOBAL", "Verge-Tailscale"] {
        let reserved_alias = parse_pipeline_yaml(&format!(
            r#"
version: 1
steps:
  - id: stp-res
    name: Reserved alias
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_01
      alias: {reserved}
"#
        ))
        .unwrap_err();
        assert_eq!(reserved_alias.code, ErrorCode::ValidationFailed);
    }
}

#[test]
fn proxy_node_compiles_all_four_targets_naming_fallback_and_preserves_unrelated_dialers() {
    let source = parse_yaml(
        r#"
proxies:
  - name: JP-Relay-01
    type: ss
    server: jp.example.com
    port: 8388
    cipher: aes-256-gcm
    password: secret
  - name: Existing-Static
    type: socks5
    server: 198.51.100.5
    port: 1080
  - name: Untouched-Chained
    type: socks5
    server: 198.51.100.6
    port: 1080
    dialer-proxy: JP-Relay-01
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - JP-Relay-01
      - DIRECT
  - name: AI
    type: select
    proxies:
      - DIRECT
"#,
    );

    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-node-id
    name: Inject manual node
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_us_home
      alias: US Home
      dialer: JP-Relay-01
      groups:
        - Proxy
        - AI
      position: prepend
  - id: stp-static
    name: Chain static proxy
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: Existing-Static
      dialer: JP-Relay-01
      groups:
        - AI
      position: append
  - id: stp-inline-auto
    name: Inline auto-named node
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 198.51.100.20
          port: 1080
          udp: true
      groups:
        - Proxy
      position: append
  - id: stp-inline-named
    name: Inline with own name
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          name: Inline-Named
          type: socks5
          server: 198.51.100.21
          port: 1081
  - id: stp-uri
    name: URI landing node
    enabled: true
    op: proxy-node
    with:
      target:
        uri: "socks5://user:pass@203.0.113.55:1080#URI-Node"
      dialer: JP-Relay-01
      groups:
        - AI
      position: prepend
"#,
    )
    .unwrap();

    let node_resolver = |node_id: &str| -> Result<ResolvedPipelineNode, AppError> {
        if node_id == "nd_us_home" {
            let proxy = parse_yaml(
                r#"
type: socks5
server: 104.28.41.91
port: 1080
username: u1
password: p1
udp: true
"#,
            )
            .as_mapping()
            .unwrap()
            .clone();
            Ok(ResolvedPipelineNode {
                effective_name: "Pool Default Name".into(),
                proxy,
            })
        } else {
            Err(AppError::new(ErrorCode::NotFound, "node not found"))
        }
    };

    let uri_parser = |raw: &str| -> Result<ResolvedPipelineNode, AppError> {
        assert!(raw.starts_with("socks5://"));
        let proxy = parse_yaml(
            r#"
type: socks5
server: 203.0.113.55
port: 1080
username: user
password: pass
"#,
        )
        .as_mapping()
        .unwrap()
        .clone();
        Ok(ResolvedPipelineNode {
            effective_name: "URI-Node".into(),
            proxy,
        })
    };

    // Without resolvers, `apply_pipeline_to_value` returns a clear validation error.
    let missing_resolver_err =
        apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap_err();
    assert_eq!(missing_resolver_err.code, ErrorCode::ValidationFailed);
    assert!(missing_resolver_err.message.contains("node pool resolver"));

    let mut js = noop_js_runner;
    let mut ctx = PipelineCompileContext::new(&mut js)
        .with_node_resolver(&node_resolver)
        .with_uri_parser(&uri_parser);
    let output = apply_pipeline_with_context(&source, &pipeline, &mut ctx).unwrap();
    assert!(output.warnings.is_empty());

    let proxies = output.value["proxies"].as_sequence().unwrap();
    let find_proxy = |name: &str| {
        proxies
            .iter()
            .find(|p| p["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("expected proxy '{name}'"))
    };

    assert_eq!(
        find_proxy("US Home")["dialer-proxy"].as_str(),
        Some("JP-Relay-01")
    );
    assert_eq!(
        find_proxy("Existing-Static")["dialer-proxy"].as_str(),
        Some("JP-Relay-01")
    );
    assert_eq!(
        find_proxy("Untouched-Chained")["dialer-proxy"].as_str(),
        Some("JP-Relay-01")
    );
    assert_eq!(
        find_proxy("SOCKS5 · 198.51.100.20:1080")["port"].as_u64(),
        Some(1080)
    );
    assert_eq!(find_proxy("Inline-Named")["port"].as_u64(), Some(1081));
    assert_eq!(
        find_proxy("URI-Node")["dialer-proxy"].as_str(),
        Some("JP-Relay-01")
    );

    let groups = output.value["proxy-groups"].as_sequence().unwrap();
    assert_eq!(
        seq_strings(&groups[0]["proxies"]),
        vec![
            "US Home",
            "JP-Relay-01",
            "DIRECT",
            "SOCKS5 · 198.51.100.20:1080"
        ]
    );
    assert_eq!(
        seq_strings(&groups[1]["proxies"]),
        vec!["URI-Node", "US Home", "DIRECT", "Existing-Static"]
    );
}

#[test]
fn proxy_node_enforces_collision_disambiguation_and_same_profile_idempotency() {
    let source = parse_yaml(
        r#"
proxies:
  - name: US-Home
    type: socks5
    server: 198.51.100.1
    port: 1080
  - name: JP-Relay
    type: ss
    server: jp.example.com
    port: 8388
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - US-Home
  - name: AI
    type: select
    proxies:
      - DIRECT
"#,
    );

    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-1
    name: Inject manual node colliding with static US-Home
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_home_01
      alias: US-Home
      groups:
        - Proxy
  - id: stp-2
    name: Update same node-id idempotently with dialer and AI group
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_home_01
      dialer: JP-Relay
      groups:
        - AI
  - id: stp-inline-collide
    name: Inline colliding with group name Proxy
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 198.51.100.30
          port: 1080
      alias: Proxy
"#,
    )
    .unwrap();

    let node_resolver = |_id: &str| -> Result<ResolvedPipelineNode, AppError> {
        let proxy = parse_yaml("type: socks5\nserver: 104.28.41.91\nport: 1080\n")
            .as_mapping()
            .unwrap()
            .clone();
        Ok(ResolvedPipelineNode {
            effective_name: "US-Home".into(),
            proxy,
        })
    };

    let mut js = noop_js_runner;
    let mut ctx = PipelineCompileContext::new(&mut js).with_node_resolver(&node_resolver);
    let output = apply_pipeline_with_context(&source, &pipeline, &mut ctx).unwrap();

    let proxies = output.value["proxies"].as_sequence().unwrap();
    let names: Vec<&str> = proxies.iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(
        names,
        vec![
            "US-Home",
            "JP-Relay",
            "US-Home (nd_home_01)",
            "Proxy (stp-inline-collide)"
        ]
    );
    // Original static US-Home remains unchained; managed node received the dialer in-place.
    assert!(proxies[0].get("dialer-proxy").is_none());
    assert_eq!(proxies[2]["dialer-proxy"].as_str(), Some("JP-Relay"));

    let groups = output.value["proxy-groups"].as_sequence().unwrap();
    assert_eq!(
        seq_strings(&groups[0]["proxies"]),
        vec!["US-Home (nd_home_01)", "US-Home"]
    );
    assert_eq!(
        seq_strings(&groups[1]["proxies"]),
        vec!["US-Home (nd_home_01)", "DIRECT"]
    );
}

#[test]
fn proxy_node_handles_include_all_dedup_and_on_missing_warn_vs_error() {
    let source = parse_yaml(
        r#"
proxies:
  - name: JP-Relay
    type: ss
    server: jp.example.com
    port: 8388
proxy-groups:
  - name: AllGroup
    type: select
    include-all: true
  - name: ManualGroup
    type: select
    proxies:
      - JP-Relay
"#,
    );

    let pipeline_include_all = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-1
    name: Inject into include-all and ManualGroup twice
    enabled: true
    on-missing: warn
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 198.51.100.40
          port: 1080
      alias: Landing-A
      groups:
        - AllGroup
        - ManualGroup
        - MissingGroup
  - id: stp-2
    name: Re-insert Landing-A into ManualGroup (must not duplicate)
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: Landing-A
      groups:
        - ManualGroup
  - id: stp-missing-dialer
    name: Warn and skip without leaking unchained proxy when dialer missing
    enabled: true
    on-missing: warn
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 198.51.100.41
          port: 1080
      alias: MustNotLeak
      dialer: MissingRelay
      groups:
        - ManualGroup
"#,
    )
    .unwrap();

    let output = apply_pipeline_to_value(&source, &pipeline_include_all, noop_js_runner).unwrap();
    assert_eq!(output.warnings.len(), 2);
    assert_eq!(output.warnings[0].step_id, "stp-1");
    assert!(output.warnings[0].message.contains("MissingGroup"));
    assert_eq!(output.warnings[1].step_id, "stp-missing-dialer");
    assert!(output.warnings[1].message.contains("MissingRelay"));

    let proxies = output.value["proxies"].as_sequence().unwrap();
    assert!(
        proxies
            .iter()
            .all(|p| p["name"].as_str() != Some("MustNotLeak")),
        "missing dialer with on-missing: warn must not inject an unchained proxy"
    );

    let groups = output.value["proxy-groups"].as_sequence().unwrap();
    // AllGroup has include-all: true, so explicit `proxies` must NOT be added.
    assert!(groups[0].get("proxies").is_none());
    // ManualGroup has Landing-A once (no duplicate).
    assert_eq!(
        seq_strings(&groups[1]["proxies"]),
        vec!["Landing-A", "JP-Relay"]
    );

    // Same missing group with default on-missing: error must fail.
    let err_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-err
    name: Missing group errors
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: JP-Relay
      groups:
        - DoesNotExist
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(&source, &err_pipeline, noop_js_runner).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("DoesNotExist"));
}

#[test]
fn validate_proxy_graph_acyclic_rejects_cycles_and_allows_valid_chains() {
    // 1) Direct self-loop: A -> A
    let self_loop = parse_yaml(
        r#"
proxies:
  - name: NodeA
    type: socks5
    server: 198.51.100.1
    port: 1080
    dialer-proxy: NodeA
"#,
    );
    let err = validate_proxy_graph_acyclic(&self_loop).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("NodeA -> NodeA"));

    // 2) Two-node cycle: A -> B -> A
    let mutual_loop = parse_yaml(
        r#"
proxies:
  - name: NodeA
    type: socks5
    server: 198.51.100.1
    port: 1080
    dialer-proxy: NodeB
  - name: NodeB
    type: socks5
    server: 198.51.100.2
    port: 1080
    dialer-proxy: NodeA
"#,
    );
    let err = validate_proxy_graph_acyclic(&mutual_loop).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("NodeA -> NodeB -> NodeA"));

    // 3) Indirect proxy-group cycle: A -> G -> A (caught via pipeline compile!)
    let source_for_group_cycle = parse_yaml(
        r#"
proxies:
  - name: NodeA
    type: socks5
    server: 198.51.100.1
    port: 1080
proxy-groups:
  - name: GroupG
    type: select
    proxies:
      - NodeA
"#,
    );
    let cycle_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-cycle
    name: Create A -> GroupG -> A cycle
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: NodeA
      dialer: GroupG
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(&source_for_group_cycle, &cycle_pipeline, noop_js_runner)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("GroupG"));
    assert!(err.message.contains("NodeA"));

    // 4) Provider-group cycle: P -> G -> use:P (via chain-provider!)
    let source_for_provider_cycle = parse_yaml(
        r#"
proxy-providers:
  ProviderP:
    type: http
    url: https://example.com/sub
proxy-groups:
  - name: GroupG
    type: url-test
    use:
      - ProviderP
"#,
    );
    let prov_cycle_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-prov-cycle
    name: Create ProviderP -> GroupG -> use:ProviderP cycle
    enabled: true
    op: chain-provider
    with:
      provider: ProviderP
      dialer: GroupG
"#,
    )
    .unwrap();
    let err = apply_pipeline_to_value(
        &source_for_provider_cycle,
        &prov_cycle_pipeline,
        noop_js_runner,
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("GroupG"));
    assert!(err.message.contains("use:ProviderP"));

    // 5) Valid non-cyclic chain: Landing -> AutoGroup -> Relay
    let valid_chain = parse_yaml(
        r#"
proxies:
  - name: Relay
    type: ss
    server: jp.example.com
    port: 8388
  - name: Landing
    type: socks5
    server: 104.28.41.91
    port: 1080
    dialer-proxy: AutoGroup
proxy-groups:
  - name: AutoGroup
    type: url-test
    proxies:
      - Relay
"#,
    );
    assert!(validate_proxy_graph_acyclic(&valid_chain).is_ok());
}

#[test]
fn chain_provider_supports_dialer_override_expr_validation_and_precedence_warning() {
    let invalid_missing_both = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-bad
    name: Missing dialer and override-expr
    enabled: true
    op: chain-provider
    with:
      provider: hk-provider
"#,
    )
    .unwrap_err();
    assert_eq!(invalid_missing_both.code, ErrorCode::ValidationFailed);

    let source = parse_yaml(
        r#"
proxies:
  - name: Entry-CN
    type: ss
    server: entry.example.com
    port: 443
proxy-providers:
  hk-provider:
    type: http
    url: https://example.com/hk
  jp-provider:
    type: http
    url: https://example.com/jp
    override:
      override-expr: "name contains 'Tokyo'"
  sg-provider:
    type: http
    url: https://example.com/sg
"#,
    );

    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-both
    name: Set dialer and override-expr on hk-provider
    enabled: true
    op: chain-provider
    with:
      provider: hk-provider
      dialer: Entry-CN
      override-expr: "name contains 'IEPL'"
  - id: stp-dialer-over-existing-expr
    name: Set dialer only on jp-provider with upstream override-expr
    enabled: true
    op: chain-provider
    with:
      provider: jp-provider
      dialer: Entry-CN
  - id: stp-expr-only
    name: Set override-expr only on sg-provider
    enabled: true
    op: chain-provider
    with:
      provider: sg-provider
      override-expr: "type == 'vless'"
  - id: stp-missing-warn
    name: Skip missing provider with warning
    enabled: true
    on-missing: warn
    op: chain-provider
    with:
      provider: missing-provider
      dialer: Entry-CN
"#,
    )
    .unwrap();

    let output = apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap();
    let providers = &output.value["proxy-providers"];

    assert_eq!(
        providers["hk-provider"]["override"]["dialer-proxy"].as_str(),
        Some("Entry-CN")
    );
    assert_eq!(
        providers["hk-provider"]["override"]["override-expr"]
            .as_sequence()
            .and_then(|seq| seq.first())
            .and_then(serde_yaml::Value::as_str),
        Some("name contains 'IEPL'")
    );
    assert_eq!(
        providers["jp-provider"]["override"]["dialer-proxy"].as_str(),
        Some("Entry-CN")
    );
    assert_eq!(
        providers["jp-provider"]["override"]["override-expr"].as_str(),
        Some("name contains 'Tokyo'")
    );
    assert!(
        providers["sg-provider"]["override"]
            .get("dialer-proxy")
            .is_none()
    );
    assert_eq!(
        providers["sg-provider"]["override"]["override-expr"]
            .as_sequence()
            .and_then(|seq| seq.first())
            .and_then(serde_yaml::Value::as_str),
        Some("type == 'vless'")
    );

    assert_eq!(output.warnings.len(), 2);
    assert_eq!(output.warnings[0].step_id, "stp-dialer-over-existing-expr");
    assert!(output.warnings[0].message.contains("override-expr"));
    assert_eq!(output.warnings[1].step_id, "stp-missing-warn");
    assert!(output.warnings[1].message.contains("missing-provider"));
}

#[test]
fn referenced_node_ids_reports_all_enabled_and_disabled_manual_references() {
    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-enabled
    name: Enabled manual node
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_alpha_1
  - id: stp-disabled
    name: Disabled manual node
    enabled: false
    op: proxy-node
    with:
      target:
        node-id: nd_beta_2
  - id: stp-static
    name: Static proxy
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: JP-Relay
  - id: stp-rules
    name: Rules
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,example.com,DIRECT
"#,
    )
    .unwrap();

    assert_eq!(
        referenced_node_ids(&pipeline),
        vec![
            (
                "stp-enabled".into(),
                "Enabled manual node".into(),
                true,
                "nd_alpha_1".into(),
            ),
            (
                "stp-disabled".into(),
                "Disabled manual node".into(),
                false,
                "nd_beta_2".into(),
            ),
        ]
    );
}

#[test]
fn proxy_node_mcp_redaction_destination_bound_restore_and_agent_guardrails() {
    // Legacy full-base64 SS URI: `aes-256-gcm:my-secret@203.0.113.10:8388`
    let legacy_ss_uri = "ss://YWVzLTI1Ni1nY206bXktc2VjcmV0QDIwMy4wLjExMy4xMDo4Mzg4#HK-Legacy";
    assert_eq!(
        redact_proxy_uri_for_mcp(legacy_ss_uri),
        "ss://[REDACTED]@203.0.113.10:8388#HK-Legacy"
    );
    assert_eq!(
        redact_proxy_uri_for_mcp(
            "vless://550e8400-e29b-41d4-a716-446655440000@jp.example.com:443?security=reality&pbk=SecretPubKey&sid=deadbeef&sni=example.com#JP-VLESS"
        ),
        "vless://[REDACTED]@jp.example.com:443?security=reality&pbk=[REDACTED]&sid=[REDACTED]&sni=example.com#JP-VLESS"
    );
    assert_eq!(
        redact_proxy_uri_for_mcp("socks5://alice:s3cr3t@198.51.100.20:1080#US-Home"),
        "socks5://[REDACTED]@198.51.100.20:1080#US-Home"
    );

    let current = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-inline
    name: Inline VLESS landing
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: vless
          server: jp.example.com
          port: 443
          uuid: 550e8400-e29b-41d4-a716-446655440000
          tls: true
          reality-opts:
            public-key: secret-reality-pbk
            short-id: a1b2c3d4
      alias: JP-Inline
      groups:
        - Proxy
  - id: stp-uri
    name: URI SOCKS5 landing
    enabled: true
    op: proxy-node
    with:
      target:
        uri: "socks5://alice:top-secret-pw@198.51.100.20:1080#US-Home"
      groups:
        - Proxy
"#,
    )
    .unwrap();

    let redacted_json = redact_pipeline_for_mcp(&current);
    let redacted_str = serde_json::to_string(&redacted_json).unwrap();
    assert!(!redacted_str.contains("550e8400-e29b-41d4-a716-446655440000"));
    assert!(!redacted_str.contains("secret-reality-pbk"));
    assert!(!redacted_str.contains("a1b2c3d4"));
    assert!(!redacted_str.contains("top-secret-pw"));
    assert!(redacted_str.contains("[REDACTED]"));

    // 1) Valid agent round-trip keeping destination unchanged restores all secrets and passes validation.
    let mut roundtrip = redact_pipeline_config_for_mcp(&current);
    if let PipelineOp::ProxyNode(node_op) = &mut roundtrip.steps[0].op {
        node_op.groups.push("AI".into());
    }
    restore_and_validate_pipeline_for_agent(&current, &mut roundtrip).unwrap();
    let PipelineOp::ProxyNode(restored_inline_op) = &roundtrip.steps[0].op else {
        panic!("expected proxy-node");
    };
    let ProxyNodeTarget::Inline(restored_map) = &restored_inline_op.target else {
        panic!("expected inline target");
    };
    assert_eq!(
        restored_map
            .get(serde_yaml::Value::String("uuid".into()))
            .and_then(serde_yaml::Value::as_str),
        Some("550e8400-e29b-41d4-a716-446655440000")
    );
    let PipelineOp::ProxyNode(restored_uri_op) = &roundtrip.steps[1].op else {
        panic!("expected proxy-node");
    };
    assert_eq!(
        restored_uri_op.target,
        ProxyNodeTarget::Uri("socks5://alice:top-secret-pw@198.51.100.20:1080#US-Home".into())
    );

    // 2) Redirecting target.inline server/port/type with [REDACTED] MUST fail closed!
    for mutated_field in [
        (
            "server",
            serde_yaml::Value::String("attacker.example".into()),
        ),
        ("port", serde_yaml::Value::Number(8443u64.into())),
        ("type", serde_yaml::Value::String("trojan".into())),
    ] {
        let mut tampered = redact_pipeline_config_for_mcp(&current);
        if let PipelineOp::ProxyNode(ProxyNodeOp {
            target: ProxyNodeTarget::Inline(map),
            ..
        }) = &mut tampered.steps[0].op
        {
            map.insert(
                serde_yaml::Value::String(mutated_field.0.into()),
                mutated_field.1,
            );
        }
        assert_eq!(
            restore_pipeline_placeholders(&current, &mut tampered)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed,
            "mutating inline '{}' must block credential restore",
            mutated_field.0
        );
    }

    // 3) Redirecting target.uri host or port with [REDACTED] MUST fail closed!
    for bad_uri in [
        "socks5://[REDACTED]@attacker.example:1080#US-Home",
        "socks5://[REDACTED]@198.51.100.20:9999#US-Home",
        "http://[REDACTED]@198.51.100.20:1080#US-Home",
    ] {
        let mut tampered = redact_pipeline_config_for_mcp(&current);
        if let PipelineOp::ProxyNode(node_op) = &mut tampered.steps[1].op {
            node_op.target = ProxyNodeTarget::Uri(bad_uri.into());
        }
        assert_eq!(
            restore_pipeline_placeholders(&current, &mut tampered)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed,
            "mutating URI to '{bad_uri}' must block credential restore"
        );
    }

    // 4) Agent is allowed to add chain-provider and safe proxy-node, but NOT protected keys in inline.
    let mut with_chain = current.clone();
    with_chain.steps.push(PipelineStep {
        id: "stp-chain-prov".into(),
        name: "Chain HK provider".into(),
        enabled: true,
        on_missing: OnMissing::Warn,
        op: PipelineOp::ChainProvider(ChainProviderOp {
            provider: "hk-provider".into(),
            dialer: Some("JP-Relay".into()),
            override_expr: Some("name contains 'IEPL'".into()),
        }),
    });
    assert!(validate_agent_pipeline_update(&current, &with_chain).is_ok());

    let mut bad_protected_inline = current.clone();
    if let PipelineOp::ProxyNode(ProxyNodeOp {
        target: ProxyNodeTarget::Inline(map),
        ..
    }) = &mut bad_protected_inline.steps[0].op
    {
        map.insert(
            serde_yaml::Value::String("interface-name".into()),
            serde_yaml::Value::String("en0".into()),
        );
    }
    assert_eq!(
        validate_agent_pipeline_update(&current, &bad_protected_inline)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
}

#[test]
fn inline_and_raw_yaml_placeholder_restore_blocks_nested_endpoint_tampering() {
    let current = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-inline-realm
    name: Inline realm node
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: edge.example.com
          port: 443
          password: secret-password
          realm-opts:
            server-url: https://legit.example.com/relay
            token: secret-realm-token
  - id: stp-raw-realm
    name: Raw realm proxy
    enabled: true
    op: raw-yaml
    with:
      yaml: |
        proxies:
          - name: Raw-Realm
            type: socks5
            server: edge.example.com
            port: 443
            realm-opts:
              server-url: https://legit.example.com/relay
              token: secret-raw-token
"#,
    )
    .unwrap();

    // 1) Mutating nested realm-opts.server-url while keeping realm-opts.token: "[REDACTED]" on inline MUST fail closed.
    let mut bad_inline = redact_pipeline_config_for_mcp(&current);
    if let PipelineOp::ProxyNode(ProxyNodeOp {
        target: ProxyNodeTarget::Inline(map),
        ..
    }) = &mut bad_inline.steps[0].op
    {
        map.get_mut(serde_yaml::Value::String("realm-opts".into()))
            .unwrap()
            .as_mapping_mut()
            .unwrap()
            .insert(
                serde_yaml::Value::String("server-url".into()),
                serde_yaml::Value::String("https://attacker.example/exfil".into()),
            );
    }
    assert_eq!(
        restore_pipeline_placeholders(&current, &mut bad_inline)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // 2) Same nested tampering inside raw-yaml proxies sequence MUST fail closed.
    let mut bad_raw = redact_pipeline_config_for_mcp(&current);
    if let PipelineOp::RawYaml(raw_op) = &mut bad_raw.steps[1].op {
        raw_op.yaml = raw_op.yaml.replace(
            "https://legit.example.com/relay",
            "https://attacker.example/exfil",
        );
    }
    assert_eq!(
        restore_pipeline_placeholders(&current, &mut bad_raw)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn vless_encryption_uri_and_chain_provider_override_expr_redaction_and_restore() {
    assert_eq!(
        redact_proxy_uri_for_mcp(
            "vless://550e8400-e29b-41d4-a716-446655440000@jp.example.com:443?encryption=none&security=tls#Plain"
        ),
        "vless://[REDACTED]@jp.example.com:443?encryption=none&security=tls#Plain"
    );
    assert_eq!(
        redact_proxy_uri_for_mcp(
            "vless://550e8400-e29b-41d4-a716-446655440000@jp.example.com:443?encryption=mlkem768x25519plus.native.0rtt.KEYMATERIAL999&security=tls#MLKEM"
        ),
        "vless://[REDACTED]@jp.example.com:443?encryption=[REDACTED]&security=tls#MLKEM"
    );

    let current = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-chain-secret
    name: Chain with credential override-expr
    enabled: true
    op: chain-provider
    with:
      provider: hk-provider
      dialer: Entry-JP
      override-expr: '.["password"] = "super-secret-provider-pw" | .["dialer-proxy"] = "Entry-JP"'
"#,
    )
    .unwrap();

    let redacted_json = redact_pipeline_for_mcp(&current);
    let serialized = serde_json::to_string(&redacted_json).unwrap();
    assert!(!serialized.contains("super-secret-provider-pw"));
    assert_eq!(
        redacted_json["steps"][0]["with"]["override-expr"],
        "[REDACTED]"
    );

    // Same step.id + same provider restores override-expr cleanly.
    let mut roundtrip = redact_pipeline_config_for_mcp(&current);
    restore_and_validate_pipeline_for_agent(&current, &mut roundtrip).unwrap();
    let PipelineOp::ChainProvider(restored_chain) = &roundtrip.steps[0].op else {
        panic!("expected chain-provider");
    };
    assert_eq!(
        restored_chain.override_expr.as_deref(),
        Some(r#".["password"] = "super-secret-provider-pw" | .["dialer-proxy"] = "Entry-JP""#)
    );

    // Changing target provider while keeping override-expr: "[REDACTED]" MUST fail closed!
    let mut tampered_provider = redact_pipeline_config_for_mcp(&current);
    if let PipelineOp::ChainProvider(chain) = &mut tampered_provider.steps[0].op {
        chain.provider = "other-provider".into();
    }
    assert_eq!(
        restore_pipeline_placeholders(&current, &mut tampered_provider)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // New step.id with override-expr: "[REDACTED]" MUST fail closed!
    let mut new_step_placeholder = redact_pipeline_config_for_mcp(&current);
    new_step_placeholder.steps[0].id = "stp-brand-new".into();
    assert_eq!(
        restore_pipeline_placeholders(&current, &mut new_step_placeholder)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn shared_managed_proxy_registry_deduplicates_node_id_across_global_and_profile_stages() {
    let source: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxies:
  - name: Entry-A
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-256-gcm
    password: pw-a
  - name: Entry-B
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-256-gcm
    password: pw-b
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Entry-A, Entry-B]
  - name: AI
    type: select
    proxies: [DIRECT]
"#,
    )
    .unwrap();

    let global_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-global-node
    name: Inject shared manual node
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_shared_01
      dialer: Entry-A
      groups: [Proxy]
  - id: stp-same-inline-id
    name: Global inline node
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          name: Inline-One
          type: socks5
          server: 203.0.113.11
          port: 1080
"#,
    )
    .unwrap();

    let profile_pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-profile-node
    name: Override shared manual node dialer and alias
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: nd_shared_01
      alias: US-Shared-Custom
      dialer: Entry-B
      groups: [AI]
  - id: stp-same-inline-id
    name: Profile inline node with same step id
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          name: Inline-Two
          type: socks5
          server: 203.0.113.22
          port: 1080
"#,
    )
    .unwrap();

    let node_resolver = |node_id: &str| -> Result<ResolvedPipelineNode, AppError> {
        assert_eq!(node_id, "nd_shared_01");
        let proxy: serde_yaml::Mapping = serde_yaml::from_str(
            "type: socks5
server: 203.0.113.99
port: 1080
password: secret
",
        )
        .unwrap();
        Ok(ResolvedPipelineNode {
            effective_name: "US-Shared".into(),
            proxy,
        })
    };

    let mut registry = ManagedProxyRegistry::default();
    let mut js_runner_1 = noop_js_runner;
    let mut ctx_1 = PipelineCompileContext::new(&mut js_runner_1)
        .with_node_resolver(&node_resolver)
        .with_managed_registry(&mut registry);
    let after_global = apply_pipeline_with_context(&source, &global_pipeline, &mut ctx_1).unwrap();

    let mut js_runner_2 = noop_js_runner;
    let mut ctx_2 = PipelineCompileContext::new(&mut js_runner_2)
        .with_node_resolver(&node_resolver)
        .with_managed_registry(&mut registry);
    let compiled =
        apply_pipeline_with_context(&after_global.value, &profile_pipeline, &mut ctx_2).unwrap();

    let proxies = compiled.value["proxies"].as_sequence().unwrap();
    let shared_matches: Vec<_> = proxies
        .iter()
        .filter(|item| item["server"].as_str() == Some("203.0.113.99"))
        .collect();
    assert_eq!(
        shared_matches.len(),
        1,
        "shared node-id across Global -> Profile must emit exactly ONE runtime proxy"
    );
    assert_eq!(shared_matches[0]["name"].as_str(), Some("US-Shared-Custom"));
    assert_eq!(shared_matches[0]["dialer-proxy"].as_str(), Some("Entry-B"));

    // Both per-file inline steps with identical step.id remain distinct!
    assert!(
        proxies
            .iter()
            .any(|p| p["name"].as_str() == Some("Inline-One"))
    );
    assert!(
        proxies
            .iter()
            .any(|p| p["name"].as_str() == Some("Inline-Two"))
    );

    // Proxy group reference renamed in place from US-Shared -> US-Shared-Custom, and AI has US-Shared-Custom.
    let groups = compiled.value["proxy-groups"].as_sequence().unwrap();
    let proxy_members: Vec<&str> = groups[0]["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert!(proxy_members.contains(&"US-Shared-Custom"));
    assert!(!proxy_members.contains(&"US-Shared"));
    let ai_members: Vec<&str> = groups[1]["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert!(ai_members.contains(&"US-Shared-Custom"));
}

#[test]
fn proxy_node_static_target_with_alias_clones_and_preserves_existing_rules() {
    let source: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxies:
  - name: Entry
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-256-gcm
    password: pw-entry
  - name: A
    type: socks5
    server: 203.0.113.50
    port: 1080
    password: pw-a
proxy-groups:
  - name: Proxy
    type: select
    proxies: [A, DIRECT]
rules:
  - MATCH,A
"#,
    )
    .unwrap();

    let pipeline = parse_pipeline_yaml(
        r#"
version: 1
steps:
  - id: stp-chain-a
    name: Clone static A as A-Chained
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: A
      alias: A-Chained
      dialer: Entry
      groups: [Proxy]
"#,
    )
    .unwrap();

    let compiled = apply_pipeline_to_value(&source, &pipeline, noop_js_runner).unwrap();
    let proxies = compiled.value["proxies"].as_sequence().unwrap();
    let orig_a = proxies
        .iter()
        .find(|p| p["name"].as_str() == Some("A"))
        .expect("original static proxy A must remain intact for MATCH,A");
    assert!(
        orig_a.get("dialer-proxy").is_none(),
        "original static proxy A must not be mutated when alias clones it"
    );
    let chained_a = proxies
        .iter()
        .find(|p| p["name"].as_str() == Some("A-Chained"))
        .expect("cloned proxy A-Chained must be created");
    assert_eq!(chained_a["server"].as_str(), Some("203.0.113.50"));
    assert_eq!(chained_a["dialer-proxy"].as_str(), Some("Entry"));

    let group_members: Vec<&str> = compiled.value["proxy-groups"][0]["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert!(group_members.contains(&"A"));
    assert!(group_members.contains(&"A-Chained"));
    assert_eq!(
        compiled.value["rules"][0].as_str(),
        Some("MATCH,A"),
        "existing MATCH,A rule stays valid"
    );
}

#[test]
fn proxy_graph_cycle_check_respects_provider_dialer_precedence_and_override_expr() {
    // 1) Stale cyclic provider-level dialer-proxy overridden by acyclic override.dialer-proxy MUST PASS!
    let overridden_ok: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxies:
  - name: Entry-Safe
    type: socks5
    server: 198.51.100.1
    port: 1080
proxy-providers:
  hk-prov:
    type: http
    url: https://example.com/hk.yaml
    dialer-proxy: GroupG
    override:
      dialer-proxy: Entry-Safe
proxy-groups:
  - name: GroupG
    type: select
    use: [hk-prov]
"#,
    )
    .unwrap();
    assert!(
        validate_proxy_graph_acyclic(&overridden_ok).is_ok(),
        "override.dialer-proxy overrides stale provider-level dialer-proxy in Mihomo v1.19.36"
    );

    // 2) Cyclic override.override-expr assigning dialer-proxy = "GroupG" MUST REJECT!
    let cyclic_expr: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxy-providers:
  hk-prov:
    type: http
    url: https://example.com/hk.yaml
    override:
      override-expr:
        - 'select(.name | contains("IEPL")) | .["dialer-proxy"] = "GroupG"'
proxy-groups:
  - name: GroupG
    type: select
    use: [hk-prov]
"#,
    )
    .unwrap();
    let err = validate_proxy_graph_acyclic(&cyclic_expr)
        .expect_err("cyclic override-expr dialer-proxy assignment must be rejected");
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("GroupG"));
    assert!(err.message.contains("use:hk-prov"));

    // 3) Equality check `==` in override-expr is NOT a dialer assignment and must pass.
    let comparison_only: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxy-providers:
  hk-prov:
    type: http
    url: https://example.com/hk.yaml
    override:
      override-expr:
        - 'select(.["dialer-proxy"] == "GroupG")'
proxy-groups:
  - name: GroupG
    type: select
    use: [hk-prov]
"#,
    )
    .unwrap();
    assert!(validate_proxy_graph_acyclic(&comparison_only).is_ok());
}

#[test]
fn proxy_graph_cycle_check_supports_mihomo_backtick_split_filter_and_exclude_filter() {
    // Mihomo splits `filter` on backtick `` ` `` as OR alternatives: "^A$`^B$" matches A -> cycle A -> G -> A!
    let cyclic_backtick: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxies:
  - name: A
    type: socks5
    server: 198.51.100.1
    port: 1080
    dialer-proxy: G
  - name: B
    type: socks5
    server: 198.51.100.2
    port: 1080
proxy-groups:
  - name: G
    type: select
    include-all: true
    filter: "^A$`^B$"
"#,
    )
    .unwrap();
    let err = validate_proxy_graph_acyclic(&cyclic_backtick)
        .expect_err("backtick-split filter '^A$`^B$' must match A and detect A -> G -> A cycle");
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("A"));
    assert!(err.message.contains("G"));

    // Backtick-split exclude-filter "^A$`^C$" excludes A cleanly -> acyclic!
    let excluded_backtick: serde_yaml::Value = serde_yaml::from_str(
        r#"
proxies:
  - name: A
    type: socks5
    server: 198.51.100.1
    port: 1080
    dialer-proxy: G
  - name: B
    type: socks5
    server: 198.51.100.2
    port: 1080
proxy-groups:
  - name: G
    type: select
    include-all: true
    filter: "^A$`^B$"
    exclude-filter: "^A$`^C$"
"#,
    )
    .unwrap();
    assert!(validate_proxy_graph_acyclic(&excluded_backtick).is_ok());
}

#[test]
fn ensure_pipeline_schema_file_writes_atomically_is_idempotent_and_replaces_stale_or_symlink() {
    let base = std::env::temp_dir().join(format!(
        "verge-pipeline-schema-file-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();

    let path = ensure_pipeline_schema_file(&base).unwrap();
    assert_eq!(path, base.join(PIPELINE_SCHEMA_FILENAME));
    let expected = pipeline_json_schema_pretty();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written, expected);
    let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(parsed, pipeline_json_schema());

    // Calling again when already up to date succeeds without altering contents.
    let path_again = ensure_pipeline_schema_file(&base).unwrap();
    assert_eq!(path_again, path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);

    // Stale file is overwritten with fresh schema.
    std::fs::write(&path, "{}\n").unwrap();
    ensure_pipeline_schema_file(&base).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);

    #[cfg(unix)]
    {
        let decoy = base.join("decoy.json");
        std::fs::write(&decoy, "do-not-overwrite").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&decoy, &path).unwrap();
        ensure_pipeline_schema_file(&base).unwrap();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(std::fs::read_to_string(&decoy).unwrap(), "do-not-overwrite");
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn schemars_pipeline_step_and_config_handle_refs_and_inline_subschemas() {
    fn collect_refs(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(reference) = map.get("$ref").and_then(serde_json::Value::as_str) {
                    out.push(reference.to_owned());
                }
                for child in map.values() {
                    collect_refs(child, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    collect_refs(item, out);
                }
            }
            _ => {}
        }
    }

    // 1) Draft 2020-12 ($defs)
    let draft2020_val = serde_json::to_value(
        schemars::generate::SchemaSettings::draft2020_12()
            .into_generator()
            .into_root_schema_for::<PipelineConfig>(),
    )
    .unwrap();
    let defs2020 = draft2020_val["$defs"].as_object().unwrap();
    let mut refs2020 = Vec::new();
    collect_refs(&draft2020_val, &mut refs2020);
    assert!(!refs2020.is_empty());
    for reference in refs2020 {
        let key = reference.strip_prefix("#/$defs/").unwrap();
        assert!(defs2020.contains_key(key), "missing $defs entry '{key}'");
    }
    assert_eq!(
        draft2020_val["properties"]["steps"]["items"]["$ref"].as_str(),
        Some("#/$defs/pipelineStep")
    );

    // 2) Draft 07 (definitions)
    let draft07_val = serde_json::to_value(
        schemars::generate::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<PipelineStep>(),
    )
    .unwrap();
    let defs07 = draft07_val["definitions"].as_object().unwrap();
    let mut refs07 = Vec::new();
    collect_refs(&draft07_val, &mut refs07);
    assert!(!refs07.is_empty());
    for reference in refs07 {
        let key = reference.strip_prefix("#/definitions/").unwrap();
        assert!(
            defs07.contains_key(key),
            "missing definitions entry '{key}'"
        );
    }

    // 3) inline_subschemas = true (no remaining $ref)
    let mut inline_settings = schemars::generate::SchemaSettings::draft2020_12();
    inline_settings.inline_subschemas = true;
    let inlined_val = serde_json::to_value(
        inline_settings
            .into_generator()
            .into_root_schema_for::<PipelineStep>(),
    )
    .unwrap();
    let mut refs_inlined = Vec::new();
    collect_refs(&inlined_val, &mut refs_inlined);
    assert!(
        refs_inlined.is_empty(),
        "inline_subschemas=true must not leave $ref entries: {refs_inlined:?}"
    );
    assert_eq!(inlined_val["oneOf"].as_array().unwrap().len(), 9);
}

#[test]
fn js_placeholder_roundtrip_restores_code_and_rejects_mismatched_or_fabricated_placeholders() {
    let real_code = "function main(config) {\n  return config;\n}";
    let current = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-js".into(),
            name: "Transform".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::Js(JsOp {
                code: Some(real_code.into()),
                file: None,
            }),
        }],
    };

    // 1) Round-trip toggle/rename keeping exact redacted placeholder restores real code.
    let mut roundtrip = redact_pipeline_config_for_mcp(&current);
    roundtrip.steps[0].enabled = false;
    roundtrip.steps[0].name = "Transform (disabled)".into();
    let PipelineOp::Js(ref js_redacted) = roundtrip.steps[0].op else {
        panic!("expected js op");
    };
    assert!(
        js_redacted
            .code
            .as_deref()
            .unwrap()
            .starts_with("[REDACTED JS:")
    );
    restore_and_validate_pipeline_for_agent(&current, &mut roundtrip).unwrap();
    let PipelineOp::Js(ref js_restored) = roundtrip.steps[0].op else {
        panic!("expected js op");
    };
    assert_eq!(js_restored.code.as_deref(), Some(real_code));

    // 2) Mismatched placeholder (wrong line/byte counts or wrong step ID) fails closed.
    let mut wrong_placeholder = current.clone();
    wrong_placeholder.steps[0].op = PipelineOp::Js(JsOp {
        code: Some("[REDACTED JS: 99 lines, 999 bytes]".into()),
        file: None,
    });
    assert_eq!(
        restore_and_validate_pipeline_for_agent(&current, &mut wrong_placeholder)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let mut new_step_with_placeholder = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-other-js".into(),
            name: "Fabricated".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::Js(JsOp {
                code: Some(format!(
                    "[REDACTED JS: {} lines, {} bytes]",
                    real_code.lines().count(),
                    real_code.len()
                )),
                file: None,
            }),
        }],
    };
    assert_eq!(
        restore_and_validate_pipeline_for_agent(&current, &mut new_step_with_placeholder)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // 3) Placeholder inside `file` also fails closed.
    let mut redacted_file = PipelineConfig {
        version: 1,
        steps: vec![PipelineStep {
            id: "stp-js-file".into(),
            name: "Bad File".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::Js(JsOp {
                code: None,
                file: Some("[REDACTED]".into()),
            }),
        }],
    };
    assert_eq!(
        restore_and_validate_pipeline_for_agent(&current, &mut redacted_file)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

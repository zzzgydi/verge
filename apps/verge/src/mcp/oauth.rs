use std::{collections::HashMap, convert::Infallible, sync::Arc, time::Duration};

use bytes::Bytes;
use http::{HeaderMap, Method, Response, StatusCode, header};
use http_body_util::{BodyExt as _, Full, combinators::BoxBody};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    config::{MAX_CLIENT_NAME_CHARS, MAX_CLIENT_REDIRECT_URIS},
    domain::{ErrorCode, MCP_SCOPE_READ, MCP_SCOPE_WRITE},
};

use super::{
    security::{
        CIMD_TIMEOUT, CimdClientMetadata, canonical_issuer_uri, canonical_resource_uri,
        generate_random_token, html_escape, is_cimd_client_id, redirect_uri_matches,
        sanitize_client_name, validate_redirect_uri, validate_resource_param, verify_pkce_s256,
    },
    state::{McpSharedState, NewPendingAuth, PendingAuthPollStatus},
};

pub type HttpBoxResponse = Response<BoxBody<Bytes, Infallible>>;

#[derive(Debug, Deserialize)]
struct DcrRequest {
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    token_endpoint_auth_method: Option<String>,
}

pub fn protected_resource_metadata(port: u16) -> HttpBoxResponse {
    let payload = json!({
        "resource": canonical_resource_uri(port),
        "authorization_servers": [canonical_issuer_uri(port)],
        "scopes_supported": [MCP_SCOPE_READ, MCP_SCOPE_WRITE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Verge Local MCP Server"
    });
    json_response(StatusCode::OK, &payload)
}

pub fn authorization_server_metadata(port: u16) -> HttpBoxResponse {
    let issuer = canonical_issuer_uri(port);
    let payload = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/oauth/authorize"),
        "token_endpoint": format!("{issuer}/oauth/token"),
        "registration_endpoint": format!("{issuer}/oauth/register"),
        "revocation_endpoint": format!("{issuer}/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": [MCP_SCOPE_READ, MCP_SCOPE_WRITE],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true
    });
    json_response(StatusCode::OK, &payload)
}

pub fn handle_register(state: &Arc<McpSharedState>, body: &[u8]) -> HttpBoxResponse {
    let request: DcrRequest = match serde_json::from_slice(body) {
        Ok(req) => req,
        Err(error) => {
            return oauth_error_json(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                &format!("invalid JSON body: {error}"),
            );
        }
    };
    if let Some(auth_method) = request.token_endpoint_auth_method.as_deref()
        && auth_method != "none"
    {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "only public clients with token_endpoint_auth_method='none' are supported",
        );
    }
    if request.redirect_uris.is_empty() || request.redirect_uris.len() > MAX_CLIENT_REDIRECT_URIS {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            &format!("redirect_uris must contain between 1 and {MAX_CLIENT_REDIRECT_URIS} URIs"),
        );
    }
    if let Some(raw_name) = request.client_name.as_deref()
        && raw_name.trim().chars().count() > MAX_CLIENT_NAME_CHARS
    {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            &format!("client_name must not exceed {MAX_CLIENT_NAME_CHARS} characters"),
        );
    }
    let mut validated_uris = Vec::with_capacity(request.redirect_uris.len());
    for uri in &request.redirect_uris {
        if let Err(reason) = validate_redirect_uri(uri) {
            return oauth_error_json(StatusCode::BAD_REQUEST, "invalid_redirect_uri", &reason);
        }
        validated_uris.push(uri.clone());
    }
    let client_name = request
        .client_name
        .as_deref()
        .map(sanitize_client_name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "MCP Client".into());
    let registered = match state.register_client(client_name, validated_uris) {
        Ok(client) => client,
        Err(error) if error.code == ErrorCode::InvalidInput => {
            return oauth_error_json(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                &error.message,
            );
        }
        Err(error) => {
            return oauth_error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                &error.message,
            );
        }
    };
    json_response(
        StatusCode::CREATED,
        &json!({
            "client_id": registered.client_id,
            "client_name": registered.client_name,
            "redirect_uris": registered.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "client_id_issued_at": registered.created_at
        }),
    )
}

pub async fn handle_authorize_get(
    state: Arc<McpSharedState>,
    port: u16,
    query: Option<&str>,
) -> HttpBoxResponse {
    let params = parse_query_params(query.unwrap_or_default());
    let client_id = match params.get("client_id").map(String::as_str) {
        Some(value) if !value.trim().is_empty() => value.trim().to_owned(),
        _ => {
            return html_error_page(
                StatusCode::BAD_REQUEST,
                "缺少 client_id 参数 / Missing client_id",
            );
        }
    };
    let redirect_uri = match params.get("redirect_uri").map(String::as_str) {
        Some(value) if !value.trim().is_empty() => value.trim().to_owned(),
        _ => {
            return html_error_page(
                StatusCode::BAD_REQUEST,
                "缺少 redirect_uri 参数 / Missing redirect_uri",
            );
        }
    };
    if let Err(reason) = validate_redirect_uri(&redirect_uri) {
        return html_error_page(StatusCode::BAD_REQUEST, &reason);
    }

    let client_name = if is_cimd_client_id(&client_id) {
        let resolved = resolve_cimd_with_timeout(
            &state,
            client_id.clone(),
            redirect_uri.clone(),
            CIMD_TIMEOUT,
        )
        .await;
        match resolved {
            Ok(Ok(meta)) => meta.client_name,
            Ok(Err(reason)) => return html_error_page(StatusCode::BAD_REQUEST, &reason),
            Err(_) => {
                return html_error_page(
                    StatusCode::GATEWAY_TIMEOUT,
                    "CIMD metadata resolution timed out",
                );
            }
        }
    } else {
        let Some(registered) = state.registered_client(&client_id) else {
            return html_error_page(
                StatusCode::BAD_REQUEST,
                "未注册的客户端 client_id / Unknown client_id",
            );
        };
        if !registered
            .redirect_uris
            .iter()
            .any(|uri| redirect_uri_matches(uri, &redirect_uri))
        {
            return html_error_page(
                StatusCode::BAD_REQUEST,
                "redirect_uri 与已注册客户端不匹配 / redirect_uri mismatch",
            );
        }
        registered.client_name
    };

    let state_param = params.get("state").cloned();
    if params.get("response_type").map(String::as_str) != Some("code") {
        return redirect_with_error(
            &redirect_uri,
            port,
            "unsupported_response_type",
            "response_type must be 'code'",
            state_param.as_deref(),
        );
    }
    if params.get("code_challenge_method").map(String::as_str) != Some("S256") {
        return redirect_with_error(
            &redirect_uri,
            port,
            "invalid_request",
            "PKCE with code_challenge_method=S256 is required",
            state_param.as_deref(),
        );
    }
    let code_challenge = match params.get("code_challenge").map(String::as_str) {
        Some(value) if value.len() >= 43 && value.len() <= 128 => value.to_owned(),
        _ => {
            return redirect_with_error(
                &redirect_uri,
                port,
                "invalid_request",
                "valid PKCE code_challenge is required",
                state_param.as_deref(),
            );
        }
    };
    let resource = match validate_resource_param(params.get("resource").map(String::as_str), port) {
        Ok(res) => res,
        Err(reason) => {
            return redirect_with_error(
                &redirect_uri,
                port,
                "invalid_target",
                &reason,
                state_param.as_deref(),
            );
        }
    };
    let requested_scopes = match parse_requested_scopes(params.get("scope").map(String::as_str)) {
        Ok(scopes) => scopes,
        Err(reason) => {
            return redirect_with_error(
                &redirect_uri,
                port,
                "invalid_scope",
                &reason,
                state_param.as_deref(),
            );
        }
    };

    let bound_resource = Some(resource.unwrap_or_else(|| canonical_resource_uri(port)));
    let created = match state.create_pending_auth(NewPendingAuth {
        port,
        client_id,
        client_name,
        redirect_uri,
        code_challenge,
        requested_scopes,
        state: state_param,
        resource: bound_resource,
    }) {
        Ok(created) => created,
        Err(error) => return html_error_page(StatusCode::INTERNAL_SERVER_ERROR, &error.message),
    };
    let nonce = match generate_random_token("", 16) {
        Ok(nonce) => nonce,
        Err(error) => return html_error_page(StatusCode::INTERNAL_SERVER_ERROR, &error.message),
    };
    let html = render_waiting_page(
        &created.request_id,
        &created.poll_token,
        &created.request.client_name,
        &created.request.requested_scopes,
        &nonce,
    );
    html_waiting_response(StatusCode::OK, html, &nonce)
}

pub(crate) async fn resolve_cimd_with_timeout(
    state: &Arc<McpSharedState>,
    client_id: String,
    redirect_uri: String,
    timeout: Duration,
) -> Result<Result<CimdClientMetadata, String>, tokio::time::error::Elapsed> {
    let semaphore = state.cimd_semaphore();
    let state_clone = state.clone();
    tokio::time::timeout(timeout, async move {
        let permit = semaphore
            .acquire_owned()
            .await
            .map_err(|_| "CIMD resolver is shutting down".to_owned())?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            state_clone.resolve_cimd_client(&client_id, &redirect_uri)
        })
        .await
        .map_err(|_| "CIMD metadata resolution failed".to_owned())?
    })
    .await
}

pub fn handle_authorize_status(
    state: &Arc<McpSharedState>,
    query: Option<&str>,
) -> HttpBoxResponse {
    let params = parse_query_params(query.unwrap_or_default());
    let Some(request_id) = params
        .get("id")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
    else {
        return oauth_error_json(StatusCode::BAD_REQUEST, "invalid_request", "missing id");
    };
    let Some(poll_token) = params
        .get("poll_token")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
    else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing poll_token",
        );
    };
    match state.poll_pending_auth(request_id, poll_token) {
        PendingAuthPollStatus::Pending => {
            json_no_store_response(StatusCode::OK, &json!({ "status": "pending" }))
        }
        PendingAuthPollStatus::Approved { redirect_url } => json_no_store_response(
            StatusCode::OK,
            &json!({ "status": "approved", "redirect_url": redirect_url }),
        ),
        PendingAuthPollStatus::Denied { redirect_url } => json_no_store_response(
            StatusCode::OK,
            &json!({ "status": "denied", "redirect_url": redirect_url }),
        ),
        PendingAuthPollStatus::Expired => {
            json_no_store_response(StatusCode::OK, &json!({ "status": "expired" }))
        }
        PendingAuthPollStatus::Forbidden => {
            oauth_error_json(StatusCode::FORBIDDEN, "access_denied", "invalid poll_token")
        }
    }
}

pub fn handle_token(
    state: &Arc<McpSharedState>,
    port: u16,
    headers: &HeaderMap,
    body: &[u8],
) -> HttpBoxResponse {
    let params = parse_token_params(headers, body);
    let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
    match grant_type {
        "authorization_code" => handle_token_authorization_code(state, port, &params),
        "refresh_token" => handle_token_refresh(state, port, &params),
        _ => oauth_error_json(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "supported grant_types are authorization_code and refresh_token",
        ),
    }
}

fn handle_token_authorization_code(
    state: &Arc<McpSharedState>,
    port: u16,
    params: &HashMap<String, String>,
) -> HttpBoxResponse {
    let Some(code) = params.get("code").filter(|v| !v.is_empty()) else {
        return oauth_error_json(StatusCode::BAD_REQUEST, "invalid_request", "missing code");
    };
    let Some(code_verifier) = params.get("code_verifier").filter(|v| !v.is_empty()) else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing code_verifier",
        );
    };
    let Some(client_id) = params.get("client_id").filter(|v| !v.is_empty()) else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing client_id",
        );
    };
    let Some(redirect_uri) = params.get("redirect_uri").filter(|v| !v.is_empty()) else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing redirect_uri",
        );
    };
    let requested_resource =
        match validate_resource_param(params.get("resource").map(String::as_str), port) {
            Ok(resource) => resource,
            Err(reason) => {
                return oauth_error_json(StatusCode::BAD_REQUEST, "invalid_target", &reason);
            }
        };
    let Some(issued) = state.consume_auth_code(code) else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "authorization code is invalid, expired, or already used",
        );
    };
    if issued.client_id != *client_id {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "client_id does not match authorization code",
        );
    }
    if issued.redirect_uri != *redirect_uri {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "redirect_uri does not match authorization code",
        );
    }
    if let (Some(bound), Some(req)) = (&issued.resource, &requested_resource)
        && bound != req
    {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "resource does not match authorization code",
        );
    }
    if !verify_pkce_s256(code_verifier, &issued.code_challenge) {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "PKCE S256 verification failed",
        );
    }
    let bound_resource = Some(
        issued
            .resource
            .or(requested_resource)
            .unwrap_or_else(|| canonical_resource_uri(port)),
    );
    let scope_str = issued.scopes.join(" ");
    let (access_token, refresh_token, expires_in) = match state.issue_oauth_tokens(
        issued.client_id,
        issued.client_name,
        issued.scopes,
        bound_resource,
    ) {
        Ok(tokens) => tokens,
        Err(error) => {
            return oauth_error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                &error.message,
            );
        }
    };
    json_no_store_response(
        StatusCode::OK,
        &json!({
            "access_token": access_token,
            "token_type": "Bearer",
            "expires_in": expires_in,
            "refresh_token": refresh_token,
            "scope": scope_str
        }),
    )
}

fn handle_token_refresh(
    state: &Arc<McpSharedState>,
    port: u16,
    params: &HashMap<String, String>,
) -> HttpBoxResponse {
    let Some(refresh_token) = params.get("refresh_token").filter(|v| !v.is_empty()) else {
        return oauth_error_json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing refresh_token",
        );
    };
    let resource = match validate_resource_param(params.get("resource").map(String::as_str), port) {
        Ok(resource) => resource,
        Err(reason) => {
            return oauth_error_json(StatusCode::BAD_REQUEST, "invalid_target", &reason);
        }
    };
    match state.refresh_oauth_tokens(
        refresh_token,
        params.get("client_id").map(String::as_str),
        resource.as_deref(),
        port,
    ) {
        Ok((access_token, next_refresh, scopes, expires_in)) => json_no_store_response(
            StatusCode::OK,
            &json!({
                "access_token": access_token,
                "token_type": "Bearer",
                "expires_in": expires_in,
                "refresh_token": next_refresh,
                "scope": scopes.join(" ")
            }),
        ),
        Err(code) => {
            let status = if code == "server_error" {
                StatusCode::INTERNAL_SERVER_ERROR
            } else {
                StatusCode::BAD_REQUEST
            };
            oauth_error_json(
                status,
                code,
                "refresh token is invalid, expired, or revoked",
            )
        }
    }
}

pub fn handle_revoke(
    state: &Arc<McpSharedState>,
    headers: &HeaderMap,
    body: &[u8],
) -> HttpBoxResponse {
    let params = parse_token_params(headers, body);
    if let Some(token) = params.get("token").filter(|v| !v.is_empty())
        && let Err(error) = state.revoke_token(token)
    {
        return oauth_error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            &error.message,
        );
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::new()).boxed())
        .expect("valid revoke response")
}

pub fn method_not_allowed(allowed: &str) -> HttpBoxResponse {
    Response::builder()
        .status(StatusCode::METHOD_NOT_ALLOWED)
        .header(header::ALLOW, allowed)
        .body(Full::new(Bytes::from("Method Not Allowed")).boxed())
        .expect("valid 405 response")
}

pub fn is_post(method: &Method) -> bool {
    *method == Method::POST
}

fn parse_requested_scopes(raw: Option<&str>) -> Result<Vec<String>, String> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(vec![MCP_SCOPE_READ.to_owned()]);
    };
    let mut has_read = false;
    let mut has_write = false;
    for token in raw.split_whitespace() {
        match token {
            MCP_SCOPE_READ => has_read = true,
            MCP_SCOPE_WRITE => {
                has_read = true;
                has_write = true;
            }
            other => return Err(format!("unsupported scope '{other}'")),
        }
    }
    let mut scopes = Vec::new();
    if has_read {
        scopes.push(MCP_SCOPE_READ.to_owned());
    }
    if has_write {
        scopes.push(MCP_SCOPE_WRITE.to_owned());
    }
    if scopes.is_empty() {
        scopes.push(MCP_SCOPE_READ.to_owned());
    }
    Ok(scopes)
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect()
}

fn parse_form_body(body: &[u8]) -> HashMap<String, String> {
    form_urlencoded::parse(body).into_owned().collect()
}

fn parse_token_params(headers: &HeaderMap, body: &[u8]) -> HashMap<String, String> {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/json"));
    if is_json && let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(body) {
        return map
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_owned())))
            .collect();
    }
    parse_form_body(body)
}

fn render_waiting_page(
    request_id: &str,
    poll_token: &str,
    client_name: &str,
    requested_scopes: &[String],
    csp_nonce: &str,
) -> String {
    use crate::appearance::{BRAND_PURPLE_DARK, BRAND_PURPLE_LIGHT};

    let escaped_client = html_escape(client_name);
    let scopes_text = html_escape(&requested_scopes.join(" "));
    let status_url = {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        serializer.append_pair("id", request_id);
        serializer.append_pair("poll_token", poll_token);
        format!("/oauth/authorize/status?{}", serializer.finish())
    };
    let status_url_json = serde_json::to_string(&status_url).unwrap_or_else(|_| "\"\"".into());
    let escaped_nonce = html_escape(csp_nonce);
    format!(
        r##"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>等待在 Verge 中确认授权 / Waiting for Verge</title>
  <style>
    :root {{
      color-scheme: light dark;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      --bg: #f3f5fb;
      --card: #fdfeff;
      --meta-bg: #eef0f7;
      --text: #161922;
      --muted: #5b6478;
      --accent: #{BRAND_PURPLE_LIGHT:06x};
      --on-accent: #ffffff;
      --border: #e2e5ec;
      --shadow: 0 18px 48px rgba(22, 25, 34, 0.08);
    }}
    @media (prefers-color-scheme: dark) {{
      :root {{
        --bg: #0f1115;
        --card: #171b22;
        --meta-bg: #1d222b;
        --text: #eceff4;
        --muted: #9aa4b6;
        --accent: #{BRAND_PURPLE_DARK:06x};
        --on-accent: #21182b;
        --border: #2b313d;
        --shadow: 0 18px 48px rgba(0, 0, 0, 0.36);
      }}
    }}
    * {{ box-sizing: border-box; }}
    body {{ margin: 0; min-height: 100vh; display: grid; place-items: center; background: var(--bg); color: var(--text); padding: 24px; }}
    .card {{ width: 100%; max-width: 460px; background: var(--card); border: 1px solid var(--border); border-radius: 16px; padding: 24px; box-shadow: var(--shadow); }}
    h1 {{ margin: 0 0 8px; font-size: 20px; color: var(--text); }}
    p {{ margin: 0 0 14px; font-size: 14px; line-height: 1.55; color: var(--muted); }}
    p strong {{ color: var(--text); }}
    .client {{ font-weight: 600; color: var(--accent); }}
    .meta {{ padding: 12px 14px; border: 1px solid var(--border); border-radius: 10px; background: var(--meta-bg); color: var(--text); font-size: 13px; margin: 14px 0 18px; }}
    .meta div {{ margin: 4px 0; }}
    .status {{ font-size: 14px; font-weight: 600; margin-top: 8px; color: var(--text); }}
    .fallback {{ display: none; margin-top: 16px; text-align: center; padding: 10px 14px; border-radius: 10px; background: var(--accent); color: var(--on-accent); text-decoration: none; font-size: 14px; font-weight: 600; }}
  </style>
</head>
<body>
  <main class="card">
    <h1>等待在 Verge 中确认授权</h1>
    <p>请切换到 <strong>Verge</strong> 桌面应用窗口，在原生授权对话框（或「设置 → MCP」顶部）中批准或拒绝客户端 <span class="client">{escaped_client}</span> 的连接请求。</p>
    <p>Please switch to the <strong>Verge</strong> desktop app to approve or deny access for <span class="client">{escaped_client}</span>.</p>
    <div class="meta">
      <div><strong>Client:</strong> {escaped_client}</div>
      <div><strong>Requested scopes:</strong> {scopes_text}</div>
    </div>
    <div id="status" class="status">正在等待 Verge 确认… / Waiting for confirmation in Verge…</div>
    <a id="fallback" class="fallback" href="#">返回客户端 / Return to client</a>
  </main>
  <script nonce="{escaped_nonce}">
    (function () {{
      var statusUrl = {status_url_json};
      var statusEl = document.getElementById("status");
      var fallbackEl = document.getElementById("fallback");
      function poll() {{
        fetch(statusUrl, {{ cache: "no-store" }})
          .then(function (resp) {{ return resp.json(); }})
          .then(function (data) {{
            if (data.status === "approved" || data.status === "denied") {{
              statusEl.textContent = data.status === "approved"
                ? "已批准，正在返回客户端… / Approved, redirecting…"
                : "已拒绝，正在返回客户端… / Denied, redirecting…";
              if (data.redirect_url) {{
                fallbackEl.href = data.redirect_url;
                fallbackEl.style.display = "block";
                window.location.replace(data.redirect_url);
              }}
              return;
            }}
            if (data.status === "expired") {{
              statusEl.textContent = "授权请求已过期，请在客户端重新发起连接。 / Request expired. Please retry from your client.";
              return;
            }}
            setTimeout(poll, 1000);
          }})
          .catch(function () {{
            setTimeout(poll, 1500);
          }});
      }}
      setTimeout(poll, 600);
    }})();
  </script>
</body>
</html>"##
    )
}

fn redirect_with_error(
    redirect_uri: &str,
    port: u16,
    error: &str,
    description: &str,
    state: Option<&str>,
) -> HttpBoxResponse {
    let mut location = match Url::parse(redirect_uri) {
        Ok(url) => url,
        Err(_) => return html_error_page(StatusCode::BAD_REQUEST, description),
    };
    {
        let mut pairs = location.query_pairs_mut();
        pairs.append_pair("error", error);
        pairs.append_pair("error_description", description);
        if let Some(st) = state {
            pairs.append_pair("state", st);
        }
        pairs.append_pair("iss", &canonical_issuer_uri(port));
    }
    redirect_response(location.as_str())
}

fn redirect_response(location: &str) -> HttpBoxResponse {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::new()).boxed())
        .expect("valid redirect response")
}

fn html_waiting_response(status: StatusCode, body: String, csp_nonce: &str) -> HttpBoxResponse {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Frame-Options", "DENY")
        .header(
            "Content-Security-Policy",
            format!(
                "default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{csp_nonce}'; connect-src 'self'; frame-ancestors 'none'"
            ),
        )
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid html response")
}

fn html_response(status: StatusCode, body: String) -> HttpBoxResponse {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Frame-Options", "DENY")
        .header(
            "Content-Security-Policy",
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'",
        )
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid html response")
}

fn html_error_page(status: StatusCode, message: &str) -> HttpBoxResponse {
    let escaped = html_escape(message);
    html_response(
        status,
        format!(
            r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>Verge MCP 授权错误</title></head><body><h2>授权请求无效</h2><p>{escaped}</p></body></html>"#
        ),
    )
}

pub fn json_response(status: StatusCode, value: &Value) -> HttpBoxResponse {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid json response")
}

fn json_no_store_response(status: StatusCode, value: &Value) -> HttpBoxResponse {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::PRAGMA, "no-cache")
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid json response")
}

fn oauth_error_json(status: StatusCode, error: &str, description: &str) -> HttpBoxResponse {
    json_no_store_response(
        status,
        &json!({
            "error": error,
            "error_description": description
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::render_waiting_page;

    #[test]
    fn waiting_page_defaults_to_light_theme_tokens_and_overrides_in_dark_media_query() {
        let html = render_waiting_page(
            "req-1",
            "tok-1",
            "Test <Client>",
            &["read:status".to_string(), "write:proxies".to_string()],
            "nonce-1",
        );

        assert!(html.contains("--bg: #f3f5fb;"));
        assert!(html.contains("--card: #fdfeff;"));
        assert!(html.contains("--meta-bg: #eef0f7;"));
        assert!(html.contains("--text: #161922;"));
        assert!(html.contains("--accent: #796295;"));
        assert!(html.contains("--accent: #c9abe6;"));
        assert!(html.contains("background: var(--accent); color: var(--on-accent);"));
        assert!(html.contains("@media (prefers-color-scheme: dark)"));
        assert!(
            !html.contains("@media (prefers-color-scheme: light)"),
            "light theme must be the base :root token set rather than an earlier media query"
        );
        assert!(html.contains("background: var(--card);"));
        assert!(html.contains("background: var(--meta-bg);"));
        assert!(html.contains("Test &lt;Client&gt;"));
    }
}

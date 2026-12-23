use std::{convert::Infallible, sync::Arc};

use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Incoming;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder as AutoConnBuilder,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::domain::{MCP_SCOPE_WRITE, McpAccessMode, McpCallKind};

use super::{
    backend::McpBackend,
    oauth::{
        HttpBoxResponse, authorization_server_metadata, handle_authorize_get,
        handle_authorize_status, handle_register, handle_revoke, handle_token, is_post,
        json_response, method_not_allowed, protected_resource_metadata,
    },
    security::{
        canonical_issuer_uri, extract_trusted_loopback_origin, validate_host_header,
        validate_origin_header,
    },
    server::{VergeMcpHandler, is_write_tool},
    state::{AuthContext, McpSharedState},
};

const MAX_OAUTH_BODY_BYTES: usize = 64 * 1024;
const MAX_MCP_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
struct HttpRouterState {
    port: u16,
    state: Arc<McpSharedState>,
    mcp_service: StreamableHttpService<VergeMcpHandler, NeverSessionManager>,
}

pub async fn serve_listener(
    listener: TcpListener,
    port: u16,
    state: Arc<McpSharedState>,
    backend: Arc<dyn McpBackend>,
    shutdown: CancellationToken,
) {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(shutdown.child_token())
        .with_allowed_hosts(["localhost", "127.0.0.1", "::1"])
        .with_allowed_origins([
            "http://127.0.0.1:*",
            "http://localhost:*",
            "http://[::1]:*",
            "https://127.0.0.1:*",
            "https://localhost:*",
            "https://[::1]:*",
        ]);
    let factory_state = state.clone();
    let factory_backend = backend.clone();
    let mcp_service = StreamableHttpService::new(
        move || {
            Ok(VergeMcpHandler::new(
                factory_state.clone(),
                factory_backend.clone(),
            ))
        },
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let router = Arc::new(HttpRouterState {
        port,
        state,
        mcp_service,
    });

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                break;
            }
            accepted = listener.accept() => {
                let Ok((stream, _peer)) = accepted else {
                    continue;
                };
                let router = router.clone();
                let conn_cancel = shutdown.child_token();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let service = hyper::service::service_fn(move |req: Request<Incoming>| {
                        let router = router.clone();
                        async move {
                            Ok::<_, Infallible>(route_request(router, req).await)
                        }
                    });
                    let builder = AutoConnBuilder::new(TokioExecutor::new());
                    let conn = builder.serve_connection_with_upgrades(io, service);
                    tokio::pin!(conn);
                    tokio::select! {
                        _ = conn.as_mut() => {}
                        _ = conn_cancel.cancelled() => {
                            conn.as_mut().graceful_shutdown();
                        }
                    }
                });
            }
        }
    }
}

async fn route_request(router: Arc<HttpRouterState>, req: Request<Incoming>) -> HttpBoxResponse {
    if let Err(reason) = validate_host_header(req.headers()) {
        return forbidden_response(reason);
    }
    if let Err(reason) = validate_origin_header(req.headers()) {
        return forbidden_response(reason);
    }
    let trusted_origin = extract_trusted_loopback_origin(req.headers());

    let path = req.uri().path().to_owned();
    let method = req.method().clone();
    if method == Method::OPTIONS {
        return cors_preflight_response(trusted_origin.as_deref());
    }
    let mut response = match path.as_str() {
        "/.well-known/oauth-protected-resource" | "/.well-known/oauth-protected-resource/mcp" => {
            if method == Method::GET {
                protected_resource_metadata(router.port)
            } else {
                method_not_allowed("GET")
            }
        }
        "/.well-known/oauth-authorization-server" => {
            if method == Method::GET {
                authorization_server_metadata(router.port)
            } else {
                method_not_allowed("GET")
            }
        }
        "/oauth/register" => {
            if !is_post(&method) {
                method_not_allowed("POST")
            } else {
                match read_bounded_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
                    Ok(bytes) => handle_register(&router.state, &bytes),
                    Err(resp) => *resp,
                }
            }
        }
        "/oauth/authorize" => match method {
            Method::GET => {
                let query = req.uri().query().map(str::to_owned);
                handle_authorize_get(router.state.clone(), router.port, query.as_deref()).await
            }
            _ => method_not_allowed("GET"),
        },
        "/oauth/authorize/status" => {
            if method == Method::GET {
                let query = req.uri().query().map(str::to_owned);
                handle_authorize_status(&router.state, query.as_deref())
            } else {
                method_not_allowed("GET")
            }
        }
        "/oauth/token" => {
            if !is_post(&method) {
                method_not_allowed("POST")
            } else {
                let headers = req.headers().clone();
                match read_bounded_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
                    Ok(bytes) => handle_token(&router.state, router.port, &headers, &bytes),
                    Err(resp) => *resp,
                }
            }
        }
        "/oauth/revoke" => {
            if !is_post(&method) {
                method_not_allowed("POST")
            } else {
                let headers = req.headers().clone();
                match read_bounded_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
                    Ok(bytes) => handle_revoke(&router.state, &headers, &bytes),
                    Err(resp) => *resp,
                }
            }
        }
        "/mcp" => handle_mcp_request(router, req).await,
        _ => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Full::new(Bytes::from("Not Found")).boxed())
            .expect("valid 404 response"),
    };
    if let Some(origin) = trusted_origin.as_deref() {
        apply_cors_headers(response.headers_mut(), origin);
    }
    response
}

async fn handle_mcp_request(
    router: Arc<HttpRouterState>,
    mut req: Request<Incoming>,
) -> HttpBoxResponse {
    let Some(token) = extract_bearer_token(req.headers()) else {
        return unauthorized_response(router.port);
    };
    let Some(auth) = router.state.authenticate_bearer(token) else {
        return unauthorized_response(router.port);
    };

    if req.method() == Method::POST {
        let (mut parts, body) = req.into_parts();
        let bytes = match read_bounded_body(body, MAX_MCP_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(resp) => return *resp,
        };
        if let Some(write_tool) = inspect_write_tool_call(&bytes)
            && !auth.effective_write
        {
            let summary = if auth.global_access_mode == McpAccessMode::ReadOnly {
                "Blocked write tool while Verge MCP is in read_only mode"
            } else {
                "Blocked write tool due to missing verge:write scope"
            };
            router
                .state
                .record_audit(&auth, McpCallKind::Tool, &write_tool, true, false, summary);
            return insufficient_scope_response(router.port, &auth, &write_tool);
        }
        parts.extensions.insert(auth);
        let rebuilt = Request::from_parts(parts, Full::new(bytes));
        return router.mcp_service.handle(rebuilt).await;
    }

    req.extensions_mut().insert(auth);
    router.mcp_service.handle(req).await
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

fn inspect_write_tool_call(body: &[u8]) -> Option<String> {
    let parsed: Value = serde_json::from_slice(body).ok()?;
    if let Value::Array(items) = parsed {
        return items.iter().find_map(extract_write_tool_from_rpc);
    }
    extract_write_tool_from_rpc(&parsed)
}

fn extract_write_tool_from_rpc(message: &Value) -> Option<String> {
    if message.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let params = message.get("params")?;
    let name = params.get("name").and_then(Value::as_str)?;
    if !is_write_tool(name) {
        return None;
    }
    if name == "verge_add_rule"
        && params
            .get("arguments")
            .and_then(|args| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return None;
    }
    Some(name.to_owned())
}

async fn read_bounded_body(body: Incoming, limit: usize) -> Result<Bytes, Box<HttpBoxResponse>> {
    let limited = Limited::new(body, limit);
    match limited.collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(error) => {
            if error.is::<http_body_util::LengthLimitError>() {
                Err(Box::new(
                    Response::builder()
                        .status(StatusCode::PAYLOAD_TOO_LARGE)
                        .body(Full::new(Bytes::from("Payload Too Large")).boxed())
                        .expect("valid 413 response"),
                ))
            } else {
                Err(Box::new(
                    Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Full::new(Bytes::from("Failed to read request body")).boxed())
                        .expect("valid 400 response"),
                ))
            }
        }
    }
}

fn resource_metadata_url(port: u16) -> String {
    format!(
        "{}/.well-known/oauth-protected-resource",
        canonical_issuer_uri(port)
    )
}

fn unauthorized_response(port: u16) -> HttpBoxResponse {
    let challenge = format!(
        r#"Bearer resource_metadata="{}""#,
        resource_metadata_url(port)
    );
    let body = serde_json::to_vec(&json!({
        "error": "invalid_token",
        "error_description": "Missing or invalid Bearer token"
    }))
    .unwrap_or_default();
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::WWW_AUTHENTICATE, challenge)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid 401 response")
}

fn insufficient_scope_response(port: u16, auth: &AuthContext, tool_name: &str) -> HttpBoxResponse {
    let challenge = format!(
        r#"Bearer error="insufficient_scope", scope="{MCP_SCOPE_WRITE}", resource_metadata="{}""#,
        resource_metadata_url(port)
    );
    let (reason, description) = if auth.global_access_mode == McpAccessMode::ReadOnly {
        (
            "read_only_mode",
            format!(
                "Verge MCP is currently in read_only mode; enable ReadWrite access in Verge Settings to execute '{tool_name}'."
            ),
        )
    } else {
        (
            "insufficient_scope",
            format!("Scope '{MCP_SCOPE_WRITE}' is required to execute '{tool_name}'."),
        )
    };
    let body = serde_json::to_vec(&json!({
        "error": "insufficient_scope",
        "reason": reason,
        "required_scope": MCP_SCOPE_WRITE,
        "error_description": description
    }))
    .unwrap_or_default();
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header(header::WWW_AUTHENTICATE, challenge)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body)).boxed())
        .expect("valid 403 response")
}

fn cors_preflight_response(trusted_origin: Option<&str>) -> HttpBoxResponse {
    let mut builder = Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(header::VARY, "Origin")
        .header(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            "GET, POST, DELETE, OPTIONS",
        )
        .header(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            "authorization, content-type, mcp-session-id, mcp-protocol-version",
        )
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "WWW-Authenticate, Mcp-Session-Id",
        )
        .header(header::ACCESS_CONTROL_MAX_AGE, "600");
    if let Some(origin) = trusted_origin {
        builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    builder
        .body(Full::new(Bytes::new()).boxed())
        .expect("valid preflight response")
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: &str) {
    if let Ok(value) = header::HeaderValue::from_str(origin) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    headers.insert(header::VARY, header::HeaderValue::from_static("Origin"));
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        header::HeaderValue::from_static("WWW-Authenticate, Mcp-Session-Id"),
    );
}

fn forbidden_response(reason: &str) -> HttpBoxResponse {
    json_response(
        StatusCode::FORBIDDEN,
        &json!({
            "error": "forbidden",
            "error_description": reason
        }),
    )
}

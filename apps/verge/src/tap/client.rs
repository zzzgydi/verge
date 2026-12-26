use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::types::{
        TapBodyChunk, TapBreakpointEdit, TapCertificateInfo, TapComposeRequest, TapComposeResponse,
        TapFlowDetail, TapFlowFilter, TapFlowSummary, TapFlowsPage, TapLiveUpdate,
        TapPendingBreakpoint, TapRuleset, TapSettingsPatch, TapStatusResponse, TapStreamEvent,
        TapWsFramesPage,
    },
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder, Response},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const SSE_READ_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_ERROR_DETAIL_CHARS: usize = 256;

#[derive(Clone)]
pub struct TapClient {
    api_addr: String,
    ui_token: String,
    http: Client,
}

impl TapClient {
    pub fn new(api_addr: impl Into<String>, ui_token: impl Into<String>) -> Result<Self, AppError> {
        let api_addr = api_addr.into().trim().to_owned();
        let ui_token = ui_token.into().trim().to_owned();

        if api_addr.is_empty()
            || api_addr
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
            || api_addr.contains('/')
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "tap api_addr must be a valid host:port",
            ));
        }
        let parsed = Url::parse(&format!("http://{api_addr}")).map_err(|error| {
            AppError::new(
                ErrorCode::InvalidInput,
                format!("invalid tap api_addr {api_addr:?}: {error}"),
            )
        })?;
        if parsed.host_str().is_none() || parsed.port().is_none() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("tap api_addr must include host and port: {api_addr:?}"),
            ));
        }
        if ui_token.is_empty() || ui_token.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "tap ui_token must be non-empty and free of control characters",
            ));
        }

        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(transport_error)?;
        Ok(Self {
            api_addr,
            ui_token,
            http,
        })
    }

    pub fn status(&self) -> Result<TapStatusResponse, AppError> {
        let url = self.endpoint("/api/status")?;
        self.get_json(&url)
    }

    pub fn list_flows(&self, filter: &TapFlowFilter) -> Result<TapFlowsPage, AppError> {
        let mut url = self.endpoint("/api/flows")?;
        append_filter_query(&mut url, filter, true);
        self.get_json(&url)
    }

    pub fn list_flow_metadata(&self, filter: &TapFlowFilter) -> Result<TapFlowsPage, AppError> {
        let mut url = self.endpoint("/api/flows")?;
        append_filter_query(&mut url, filter, true);
        url.query_pairs_mut().append_pair("view", "metadata");
        self.get_json(&url)
    }

    pub fn get_flow_metadata<T: DeserializeOwned>(&self, id: i64) -> Result<T, AppError> {
        validate_flow_id(id)?;
        let mut url = self.endpoint(&format!("/api/flows/{id}"))?;
        url.query_pairs_mut().append_pair("view", "metadata");
        self.get_json(&url)
    }

    pub fn get_flow(&self, id: i64) -> Result<TapFlowDetail, AppError> {
        validate_flow_id(id)?;
        let url = self.endpoint(&format!("/api/flows/{id}"))?;
        self.get_json(&url)
    }

    pub fn inspect_flow<T: DeserializeOwned>(
        &self,
        selection: &impl Serialize,
    ) -> Result<T, AppError> {
        let url = self.endpoint("/api/inspect")?;
        let response = self.send(
            self.http
                .post(url)
                .header("Content-Type", "application/json")
                .body(serialize_json(selection)?),
        )?;
        parse_json_response(response)
    }

    pub fn get_body(
        &self,
        id: i64,
        side: &str,
        offset: i64,
        limit: usize,
        decode: bool,
    ) -> Result<TapBodyChunk, AppError> {
        validate_flow_id(id)?;
        if !matches!(side, "request" | "response") {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "body side must be \"request\" or \"response\"",
            ));
        }
        if offset < 0 || limit == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "body offset must be non-negative and limit must be positive",
            ));
        }
        let mut url = self.endpoint(&format!("/api/flows/{id}/body"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("side", side);
            query.append_pair("offset", &offset.to_string());
            query.append_pair("limit", &limit.to_string());
            if decode {
                query.append_pair("decode", "true");
            }
        }
        self.get_json(&url)
    }

    pub fn get_curl(&self, id: i64) -> Result<String, AppError> {
        validate_flow_id(id)?;
        let url = self.endpoint(&format!("/api/flows/{id}/curl"))?;
        let response = self.send(self.http.get(url.as_str()))?;
        response.text().map_err(transport_error)
    }

    pub fn get_ws_frames(
        &self,
        id: i64,
        after_seq: i64,
        limit: usize,
    ) -> Result<TapWsFramesPage, AppError> {
        validate_flow_id(id)?;
        if after_seq < 0 || limit == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "ws-frames after_seq must be non-negative and limit must be positive",
            ));
        }
        let mut url = self.endpoint(&format!("/api/flows/{id}/ws-frames"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("after_seq", &after_seq.to_string());
            query.append_pair("limit", &limit.to_string());
        }
        self.get_json(&url)
    }

    pub fn clear_flows(&self) -> Result<(), AppError> {
        let url = self.endpoint("/api/flows/clear")?;
        let _ = self.send(self.http.post(url.as_str()))?;
        Ok(())
    }

    pub fn patch_settings(&self, patch: &TapSettingsPatch) -> Result<(), AppError> {
        let url = self.endpoint("/api/settings")?;
        let body = serialize_json(patch)?;
        let _ = self.send(
            self.http
                .patch(url.as_str())
                .header("Content-Type", "application/json")
                .body(body),
        )?;
        Ok(())
    }

    pub fn get_certificate(&self) -> Result<TapCertificateInfo, AppError> {
        let url = self.endpoint("/api/settings/certificate")?;
        self.get_json(&url)
    }

    pub fn get_rules(&self) -> Result<TapRuleset, AppError> {
        let url = self.endpoint("/api/rules")?;
        self.get_json(&url)
    }

    pub fn put_rules(&self, ruleset: &TapRuleset) -> Result<TapRuleset, AppError> {
        let url = self.endpoint("/api/rules")?;
        let body = serialize_json(ruleset)?;
        let response = self.send(
            self.http
                .put(url.as_str())
                .header("Content-Type", "application/json")
                .body(body),
        )?;
        parse_json_response(response)
    }

    pub fn list_pending_breakpoints(&self) -> Result<Vec<TapPendingBreakpoint>, AppError> {
        let url = self.endpoint("/api/breakpoints/pending")?;
        let response = self.send(self.http.get(url.as_str()))?;
        let text = response.text().map_err(transport_error)?;
        let parsed: Option<Vec<TapPendingBreakpoint>> =
            serde_json::from_str(&text).map_err(decode_error)?;
        Ok(parsed.unwrap_or_default())
    }

    pub fn resume_breakpoint(&self, id: &str, edit: &TapBreakpointEdit) -> Result<(), AppError> {
        let encoded_id = encode_segment(id, "breakpoint id")?;
        let url = self.endpoint(&format!("/api/breakpoints/pending/{encoded_id}/resume"))?;
        let body = serialize_json(edit)?;
        let _ = self.send(
            self.http
                .post(url.as_str())
                .header("Content-Type", "application/json")
                .body(body),
        )?;
        Ok(())
    }

    pub fn abort_breakpoint(&self, id: &str) -> Result<(), AppError> {
        let encoded_id = encode_segment(id, "breakpoint id")?;
        let url = self.endpoint(&format!("/api/breakpoints/pending/{encoded_id}/abort"))?;
        let _ = self.send(self.http.post(url.as_str()))?;
        Ok(())
    }

    pub fn compose(&self, req: &TapComposeRequest) -> Result<TapComposeResponse, AppError> {
        let url = self.endpoint("/api/compose")?;
        let body = serialize_json(req)?;
        let response = self.send(
            self.http
                .post(url.as_str())
                .header("Content-Type", "application/json")
                .body(body),
        )?;
        parse_json_response(response)
    }

    pub fn stream_events(
        &self,
        after_seq: i64,
        filter: &TapFlowFilter,
        include_breakpoints: bool,
        stop: Arc<AtomicBool>,
        mut on_event: impl FnMut(TapStreamEvent) -> bool,
    ) -> Result<(), AppError> {
        if after_seq < 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "after_seq must be non-negative",
            ));
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        let mut url = self.endpoint("/api/events")?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("after_seq", &after_seq.to_string());
        }
        append_filter_query(&mut url, filter, false);

        let mut reader = self.open_sse_stream(&url, &stop)?;
        let mut line = String::new();
        let mut event_name = String::new();
        let mut data_lines: Vec<String> = Vec::new();

        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let read = reader.read_line(&mut line, &stop)?;
            if read == 0 || stop.load(Ordering::Relaxed) {
                return Ok(());
            }

            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                if !data_lines.is_empty() {
                    let payload = data_lines.join("\n");
                    if let Some(event) = parse_sse_frame(&event_name, &payload)
                        && (include_breakpoints
                            || !matches!(event, TapStreamEvent::Breakpoints { .. }))
                        && !on_event(event)
                    {
                        return Ok(());
                    }
                }
                event_name.clear();
                data_lines.clear();
                continue;
            }
            if trimmed.starts_with(':') {
                continue;
            }
            let (field, raw_value) = match trimmed.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (trimmed, ""),
            };
            match field {
                "event" => {
                    event_name.clear();
                    event_name.push_str(raw_value);
                }
                "data" => data_lines.push(raw_value.to_owned()),
                _ => {}
            }
        }
    }

    fn endpoint(&self, path: &str) -> Result<Url, AppError> {
        Url::parse(&format!("http://{}{path}", self.api_addr)).map_err(|error| {
            AppError::new(
                ErrorCode::InvalidInput,
                format!("invalid tapd endpoint {path}: {error}"),
            )
        })
    }

    fn send(&self, builder: RequestBuilder) -> Result<Response, AppError> {
        let response = builder
            .header("Host", &self.api_addr)
            .header("X-Tap-Token", &self.ui_token)
            .send()
            .map_err(transport_error)?;
        check_status(response)
    }

    fn get_json<T: DeserializeOwned>(&self, url: &Url) -> Result<T, AppError> {
        let response = self.send(self.http.get(url.as_str()))?;
        parse_json_response(response)
    }

    fn open_sse_stream(&self, url: &Url, stop: &AtomicBool) -> Result<SseBodyReader, AppError> {
        let addr = self
            .api_addr
            .to_socket_addrs()
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("failed to resolve tapd address: {error}"),
                )
            })?
            .next()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    "tapd api_addr resolved to no addresses",
                )
            })?;
        let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed to connect to tapd event stream: {error}"),
            )
        })?;
        stream
            .set_read_timeout(Some(SSE_READ_TIMEOUT))
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("failed to configure tapd SSE read timeout: {error}"),
                )
            })?;
        stream
            .set_write_timeout(Some(CONNECT_TIMEOUT))
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("failed to configure tapd SSE write timeout: {error}"),
                )
            })?;

        let target = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: {}\r\nX-Tap-Token: {}\r\nAccept: text/event-stream\r\nConnection: close\r\n\r\n",
            self.api_addr, self.ui_token
        );
        stream.write_all(request.as_bytes()).map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed to send tapd SSE request: {error}"),
            )
        })?;

        let mut reader = BufReader::new(stream);
        let header_deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut status_line = String::new();
        read_header_line(&mut reader, &mut status_line, stop, header_deadline)?;
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    "invalid HTTP status line from tapd event stream",
                )
            })?;

        let mut chunked = false;
        let mut header_line = String::new();
        loop {
            read_header_line(&mut reader, &mut header_line, stop, header_deadline)?;
            let trimmed = header_line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((name, value)) = trimmed.split_once(':')
                && name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("chunked"))
            {
                chunked = true;
            }
        }

        if !(200..300).contains(&status_code) {
            let status =
                StatusCode::from_u16(status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            return Err(AppError::new(
                status_error_code(status),
                format!("tapd event stream failed with HTTP {status_code}"),
            ));
        }

        Ok(if chunked {
            SseBodyReader::Chunked {
                reader,
                remaining: 0,
                eof: false,
                pending: Vec::new(),
            }
        } else {
            SseBodyReader::Identity(reader)
        })
    }
}

enum SseBodyReader {
    Identity(BufReader<TcpStream>),
    Chunked {
        reader: BufReader<TcpStream>,
        remaining: usize,
        eof: bool,
        pending: Vec<u8>,
    },
}

impl SseBodyReader {
    fn read_line(&mut self, out: &mut String, stop: &AtomicBool) -> Result<usize, AppError> {
        out.clear();
        match self {
            Self::Identity(reader) => read_line_interruptible(reader, out, stop),
            Self::Chunked {
                reader,
                remaining,
                eof,
                pending,
            } => loop {
                if let Some(pos) = pending.iter().position(|&byte| byte == b'\n') {
                    let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
                    let text = String::from_utf8_lossy(&line_bytes);
                    out.push_str(&text);
                    return Ok(out.len());
                }
                if *eof {
                    if !pending.is_empty() {
                        let rest = std::mem::take(pending);
                        let text = String::from_utf8_lossy(&rest);
                        out.push_str(&text);
                        return Ok(out.len());
                    }
                    return Ok(0);
                }
                if stop.load(Ordering::Relaxed) {
                    return Ok(0);
                }
                if *remaining == 0 {
                    let mut size_line = String::new();
                    let n = read_line_interruptible(reader, &mut size_line, stop)?;
                    if n == 0 || stop.load(Ordering::Relaxed) {
                        *eof = true;
                        continue;
                    }
                    let hex_size = size_line
                        .trim_end_matches(['\r', '\n'])
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim();
                    let chunk_len = usize::from_str_radix(hex_size, 16).map_err(|_| {
                        AppError::new(
                            ErrorCode::CoreUnavailable,
                            "malformed chunked transfer-encoding from tapd event stream",
                        )
                    })?;
                    if chunk_len == 0 {
                        *eof = true;
                        continue;
                    }
                    *remaining = chunk_len;
                }

                let mut buf = [0u8; 4096];
                let to_read = (*remaining).min(buf.len());
                match reader.read(&mut buf[..to_read]) {
                    Ok(0) => {
                        *eof = true;
                    }
                    Ok(count) => {
                        pending.extend_from_slice(&buf[..count]);
                        *remaining -= count;
                        if *remaining == 0 {
                            let mut crlf = String::new();
                            let _ = read_line_interruptible(reader, &mut crlf, stop)?;
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) =>
                    {
                        if stop.load(Ordering::Relaxed) {
                            return Ok(0);
                        }
                    }
                    Err(error) => {
                        if stop.load(Ordering::Relaxed) {
                            return Ok(0);
                        }
                        return Err(AppError::new(
                            ErrorCode::CoreUnavailable,
                            format!("tapd event stream read error: {error}"),
                        ));
                    }
                }
            },
        }
    }
}

fn read_line_interruptible(
    reader: &mut BufReader<TcpStream>,
    out: &mut String,
    stop: &AtomicBool,
) -> Result<usize, AppError> {
    let mut raw = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(0);
        }
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => {
                if !raw.is_empty() {
                    out.push_str(&String::from_utf8_lossy(&raw));
                    return Ok(out.len());
                }
                return Ok(0);
            }
            Ok(_) => {
                out.push_str(&String::from_utf8_lossy(&raw));
                if raw.ends_with(b"\n") {
                    return Ok(out.len());
                }
                raw.clear();
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                if stop.load(Ordering::Relaxed) {
                    return Ok(0);
                }
            }
            Err(error) => {
                if stop.load(Ordering::Relaxed) {
                    return Ok(0);
                }
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("tapd event stream read error: {error}"),
                ));
            }
        }
    }
}

fn read_header_line(
    reader: &mut BufReader<TcpStream>,
    out: &mut String,
    stop: &AtomicBool,
    deadline: Instant,
) -> Result<(), AppError> {
    out.clear();
    let mut raw = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "tapd event stream cancelled",
            ));
        }
        if Instant::now() >= deadline {
            return Err(AppError::new(
                ErrorCode::RequestTimeout,
                "timed out waiting for tapd event stream headers",
            ));
        }
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => {
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    "tapd event stream closed before sending headers",
                ));
            }
            Ok(_) if raw.ends_with(b"\n") => {
                out.push_str(&String::from_utf8_lossy(&raw));
                return Ok(());
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => {
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("tapd event stream header read error: {error}"),
                ));
            }
        }
    }
}

pub fn parse_sse_frame(event_name: &str, data: &str) -> Option<TapStreamEvent> {
    #[derive(Deserialize)]
    struct SeqPayload {
        commit_seq: i64,
    }

    #[derive(Deserialize)]
    struct BreakpointsPayload {
        pending_count: usize,
    }

    match event_name {
        "flow" => serde_json::from_str::<TapFlowSummary>(data)
            .ok()
            .map(TapStreamEvent::Flow),
        "sse" => serde_json::from_str::<TapLiveUpdate>(data)
            .ok()
            .map(TapStreamEvent::Sse),
        "ws" => serde_json::from_str::<TapLiveUpdate>(data)
            .ok()
            .map(TapStreamEvent::Ws),
        "cursor" => serde_json::from_str::<SeqPayload>(data)
            .ok()
            .map(|payload| TapStreamEvent::Cursor {
                commit_seq: payload.commit_seq,
            }),
        "reset" => serde_json::from_str::<SeqPayload>(data)
            .ok()
            .map(|payload| TapStreamEvent::Reset {
                commit_seq: payload.commit_seq,
            }),
        "breakpoints" => serde_json::from_str::<BreakpointsPayload>(data)
            .ok()
            .map(|payload| TapStreamEvent::Breakpoints {
                pending_count: payload.pending_count,
            }),
        _ => None,
    }
}

fn append_filter_query(url: &mut Url, filter: &TapFlowFilter, include_pagination: bool) {
    let mut query = url.query_pairs_mut();
    if let Some(host) = filter.host.as_deref().filter(|value| !value.is_empty()) {
        query.append_pair("host", host);
    }
    if let Some(path) = filter.path.as_deref().filter(|value| !value.is_empty()) {
        query.append_pair("path", path);
    }
    if let Some(method) = filter.method.as_deref().filter(|value| !value.is_empty()) {
        query.append_pair("method", method);
    }
    if let Some(status) = filter.status {
        query.append_pair("status", &status.to_string());
    }
    if let Some(keyword) = filter.keyword.as_deref().filter(|value| !value.is_empty()) {
        query.append_pair("keyword", keyword);
    }
    if let Some(kind) = filter.kind.as_deref().filter(|value| !value.is_empty()) {
        query.append_pair("kind", kind);
    }
    if include_pagination {
        if let Some(limit) = filter.limit {
            query.append_pair("limit", &limit.to_string());
        }
        if let Some(cursor) = filter.cursor {
            query.append_pair("cursor", &cursor.to_string());
        }
    }
}

fn validate_flow_id(id: i64) -> Result<(), AppError> {
    if id < 1 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "flow id must be positive",
        ));
    }
    Ok(())
}

fn encode_segment(value: &str, kind: &str) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{kind} must not be empty"),
        ));
    }
    Ok(utf8_percent_encode(trimmed, NON_ALPHANUMERIC).to_string())
}

fn serialize_json<T: Serialize>(value: &T) -> Result<Vec<u8>, AppError> {
    serde_json::to_vec(value).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("failed to serialize tap request body: {error}"),
        )
    })
}

fn parse_json_response<T: DeserializeOwned>(response: Response) -> Result<T, AppError> {
    let text = response.text().map_err(transport_error)?;
    serde_json::from_str(&text).map_err(decode_error)
}

fn status_error_code(status: StatusCode) -> ErrorCode {
    match status {
        StatusCode::BAD_REQUEST
        | StatusCode::UNSUPPORTED_MEDIA_TYPE
        | StatusCode::UNPROCESSABLE_ENTITY => ErrorCode::InvalidInput,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ErrorCode::PermissionDenied,
        StatusCode::NOT_FOUND => ErrorCode::NotFound,
        StatusCode::CONFLICT => ErrorCode::Conflict,
        _ => ErrorCode::CoreUnavailable,
    }
}

fn check_status(response: Response) -> Result<Response, AppError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().unwrap_or_default();
    let detail: String = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_ERROR_DETAIL_CHARS)
        .collect();
    let code = status_error_code(status);
    let message = if detail.is_empty() {
        format!("tapd request failed with HTTP {}", status.as_u16())
    } else {
        format!("tapd HTTP {}: {detail}", status.as_u16())
    };
    Err(AppError::new(code, message))
}

fn transport_error(error: reqwest::Error) -> AppError {
    let code = if error.is_timeout() {
        ErrorCode::RequestTimeout
    } else {
        ErrorCode::CoreUnavailable
    };
    AppError::new(
        code,
        format!("tapd request failed: {}", error.without_url()),
    )
}

fn decode_error(error: serde_json::Error) -> AppError {
    AppError::new(
        ErrorCode::CoreUnavailable,
        format!("invalid JSON from tapd: {error}"),
    )
}

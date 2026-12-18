//! Hardened STDIO and loopback-only Streamable HTTP transports for Clipnic MCP 2.0.
//!
//! - STDIO enforces a 262,144-byte line cap with full oversized-line smuggling drain.
//! - HTTP permits loopback binds ONLY (`127.0.0.1` or `::1`), validates `Host` and
//!   `Origin` against DNS rebinding, rejects `Transfer-Encoding`, `Content-Encoding`,
//!   duplicate headers, and non-ASCII `Content-Length`, supports optional constant-time
//!   Bearer auth, enforces a wall-clock read deadline, and bounds concurrent connections,
//!   in-flight requests, and HTTP long-polls.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::protocol::{handle_raw_json, jsonrpc_error};
use super::{
    MAX_BODY_BYTES, MAX_CONCURRENT_HTTP_CONNECTIONS, MAX_CONCURRENT_HTTP_LONG_POLLS,
    MAX_CONCURRENT_HTTP_REQUESTS, McpServerState, PROTOCOL_VERSION,
};

const MAX_HEADER_BYTES: usize = 32 * 1024;
const KEEP_ALIVE_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves MCP 2.0 JSON-RPC 2.0 over stdin/stdout with oversized-line smuggling drain.
pub fn serve_stdio(state: &McpServerState) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out_lock = stdout.lock();
    serve_stdio_with_io(stdin.lock(), &mut out_lock, state)
}

/// Testable STDIO transport operating on arbitrary `BufRead` / `Write` streams.
///
/// Any input line exceeding `MAX_BODY_BYTES` (262,144 bytes) is drained completely to
/// the next `\n` (or EOF) without executing any trailing bytes, emitting exactly one
/// `-32600` `{ "reason": "payload_too_large" }` error before resuming cleanly.
pub fn serve_stdio_with_io<R: BufRead, W: Write>(
    mut reader: R,
    writer: &mut W,
    state: &McpServerState,
) -> io::Result<()> {
    loop {
        match read_bounded_line(&mut reader, MAX_BODY_BYTES)? {
            LineRead::Eof => break,
            LineRead::Oversized => {
                let err = jsonrpc_error(
                    Value::Null,
                    -32600,
                    "Invalid Request",
                    Some(json!({ "reason": "payload_too_large" })),
                );
                let line = serde_json::to_string(&err).map_err(io::Error::other)?;
                writer.write_all(line.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
            LineRead::Line(bytes) => {
                if bytes.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                if let Some(resp) = handle_raw_json(&bytes, None, state) {
                    let line = serde_json::to_string(&resp).map_err(io::Error::other)?;
                    writer.write_all(line.as_bytes())?;
                    writer.write_all(b"\n")?;
                    writer.flush()?;
                }
            }
        }
    }
    Ok(())
}

enum LineRead {
    Eof,
    Oversized,
    Line(Vec<u8>),
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<LineRead> {
    let mut buf = Vec::new();
    let mut oversized = false;
    let mut saw_any = false;

    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if !saw_any {
                return Ok(LineRead::Eof);
            }
            if oversized {
                return Ok(LineRead::Oversized);
            }
            trim_trailing_crlf(&mut buf);
            if buf.len() > max_bytes {
                return Ok(LineRead::Oversized);
            }
            return Ok(LineRead::Line(buf));
        }

        saw_any = true;
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            if !oversized {
                let slice = &available[..nl_pos];
                if buf.len().saturating_add(slice.len()) > max_bytes.saturating_add(1) {
                    oversized = true;
                } else {
                    buf.extend_from_slice(slice);
                }
            }
            reader.consume(nl_pos + 1);
            if oversized {
                return Ok(LineRead::Oversized);
            }
            trim_trailing_crlf(&mut buf);
            if buf.len() > max_bytes {
                return Ok(LineRead::Oversized);
            }
            return Ok(LineRead::Line(buf));
        }

        let chunk_len = available.len();
        if !oversized {
            if buf.len().saturating_add(chunk_len) > max_bytes.saturating_add(1) {
                oversized = true;
                buf.clear();
            } else {
                buf.extend_from_slice(available);
            }
        }
        reader.consume(chunk_len);
    }
}

fn trim_trailing_crlf(buf: &mut Vec<u8>) {
    while matches!(buf.last(), Some(b'\r' | b'\n')) {
        buf.pop();
    }
}

struct StateCounterGuard {
    state: Arc<McpServerState>,
    kind: CounterKind,
}

#[derive(Clone, Copy)]
enum CounterKind {
    Connection,
    Request,
    LongPoll,
}

impl StateCounterGuard {
    fn try_acquire(state: &Arc<McpServerState>, kind: CounterKind, max: usize) -> Option<Self> {
        let counter = match kind {
            CounterKind::Connection => &state.active_http_connections,
            CounterKind::Request => &state.active_http_requests,
            CounterKind::LongPoll => &state.active_http_long_polls,
        };
        let mut current = counter.load(Ordering::Acquire);
        loop {
            if current >= max {
                return None;
            }
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Self {
                        state: Arc::clone(state),
                        kind,
                    });
                }
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for StateCounterGuard {
    fn drop(&mut self) {
        let counter = match self.kind {
            CounterKind::Connection => &self.state.active_http_connections,
            CounterKind::Request => &self.state.active_http_requests,
            CounterKind::LongPoll => &self.state.active_http_long_polls,
        };
        counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Validates that an `Origin` header is strictly `http://(127.0.0.1|localhost|[::1]):<bound_port>`
/// with no userinfo, path, query, or fragment.
pub fn validate_origin(origin: &str, bound_port: u16) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("http://") else {
        return false;
    };
    if rest.contains('@')
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.chars().any(char::is_whitespace)
    {
        return false;
    }

    let expected_v4 = format!("127.0.0.1:{bound_port}");
    let expected_lh = format!("localhost:{bound_port}");
    let expected_v6 = format!("[::1]:{bound_port}");
    rest.eq_ignore_ascii_case(&expected_v4)
        || rest.eq_ignore_ascii_case(&expected_lh)
        || rest.eq_ignore_ascii_case(&expected_v6)
}

/// Constant-time byte comparison for Bearer auth token verification.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_ascii_digits_only(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit)
}

fn trim_http_ows(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    &bytes[start..end]
}

fn is_http_long_poll_body(raw_body: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<Value>(raw_body) else {
        return false;
    };
    if val.get("method").and_then(Value::as_str) != Some("tools/call") {
        return false;
    }
    let Some(params) = val.get("params").and_then(Value::as_object) else {
        return false;
    };
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let action = params
        .get("arguments")
        .and_then(|a| a.get("action"))
        .and_then(Value::as_str)
        .unwrap_or("");
    matches!(
        (name, action),
        ("studio_task", "wait") | ("studio_chat", "wait_answer") | ("hub_wait", _)
    )
}

fn http_status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    body_obj: Option<&Value>,
    extra_headers: &[(&str, &str)],
    close_conn: bool,
    is_head: bool,
) -> io::Result<()> {
    let raw_body: Vec<u8> = match body_obj {
        Some(v) => serde_json::to_vec(v).map_err(io::Error::other)?,
        None => Vec::new(),
    };
    let reason = http_status_reason(status);
    let conn_hdr = if close_conn || status >= 400 {
        "close"
    } else {
        "keep-alive"
    };

    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Cache-Control: no-store\r\n\
         MCP-Protocol-Version: {PROTOCOL_VERSION}\r\n\
         Connection: {conn_hdr}\r\n",
        raw_body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");

    stream.write_all(head.as_bytes())?;
    if !is_head && !raw_body.is_empty() {
        stream.write_all(&raw_body)?;
    }
    stream.flush()
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

enum HeaderReadOutcome {
    Eof,
    Timeout,
    TooLarge,
    Ok(Vec<u8>),
}

fn read_header_block(
    stream: &mut TcpStream,
    pending: &mut Vec<u8>,
    first_request: bool,
    deadline_ms: u64,
) -> HeaderReadOutcome {
    if let Some(pos) = find_header_end(pending) {
        let block = pending[..pos].to_vec();
        pending.drain(..pos + 4);
        return HeaderReadOutcome::Ok(block);
    }

    let idle_wait = if first_request {
        Duration::from_millis(deadline_ms.max(50))
    } else {
        KEEP_ALIVE_IDLE_TIMEOUT
    };
    let mut deadline: Option<Instant> = if first_request {
        Some(Instant::now() + idle_wait)
    } else {
        None
    };

    let mut chunk = [0u8; 4096];
    loop {
        let timeout = if let Some(dl) = deadline {
            let now = Instant::now();
            if now >= dl {
                return HeaderReadOutcome::Timeout;
            }
            dl.saturating_duration_since(now)
        } else {
            idle_wait
        };

        if stream.set_read_timeout(Some(timeout)).is_err() {
            return HeaderReadOutcome::Eof;
        }

        match stream.read(&mut chunk) {
            Ok(0) => {
                if pending.is_empty() {
                    return HeaderReadOutcome::Eof;
                }
                return HeaderReadOutcome::Timeout;
            }
            Ok(n) => {
                if deadline.is_none() {
                    deadline = Some(Instant::now() + Duration::from_millis(deadline_ms.max(50)));
                }
                pending.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_header_end(pending) {
                    let block = pending[..pos].to_vec();
                    pending.drain(..pos + 4);
                    return HeaderReadOutcome::Ok(block);
                }
                if pending.len() > MAX_HEADER_BYTES {
                    return HeaderReadOutcome::TooLarge;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if pending.is_empty() && !first_request {
                    return HeaderReadOutcome::Eof;
                }
                return HeaderReadOutcome::Timeout;
            }
            Err(_) => return HeaderReadOutcome::Eof,
        }
    }
}

fn read_exact_body_with_deadline(
    stream: &mut TcpStream,
    pending: &mut Vec<u8>,
    content_length: usize,
    deadline: Instant,
) -> Option<Vec<u8>> {
    let mut body = Vec::with_capacity(content_length.min(MAX_BODY_BYTES));
    if !pending.is_empty() {
        let take = pending.len().min(content_length);
        body.extend_from_slice(&pending[..take]);
        pending.drain(..take);
    }

    let mut chunk = [0u8; 8192];
    while body.len() < content_length {
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let rem = deadline.saturating_duration_since(now);
        if stream.set_read_timeout(Some(rem)).is_err() {
            return None;
        }
        let need = (content_length - body.len()).min(chunk.len());
        match stream.read(&mut chunk[..need]) {
            Ok(0) => return None,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(body)
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    version: String,
    headers: Vec<(String, Vec<u8>)>,
}

fn is_http_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_'
                | b'`' | b'|' | b'~'
        )
}

fn split_strict_crlf(block: &[u8]) -> Option<Vec<&[u8]>> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < block.len() {
        match block[i] {
            b'\r' => {
                if block.get(i + 1) != Some(&b'\n') {
                    return None;
                }
                lines.push(&block[start..i]);
                i += 2;
                start = i;
            }
            b'\n' => return None,
            _ => i += 1,
        }
    }
    lines.push(&block[start..]);
    Some(lines)
}

fn parse_header_block(block: &[u8]) -> Option<ParsedHttpRequest> {
    let lines = split_strict_crlf(block)?;
    let mut line_iter = lines.into_iter();
    let first_line = line_iter.next()?;
    let req_line = std::str::from_utf8(first_line).ok()?;
    let mut parts = req_line.split(' ');
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let version = parts.next()?.to_owned();
    if parts.next().is_some()
        || method.is_empty()
        || path.is_empty()
        || !method.bytes().all(is_http_tchar)
    {
        return None;
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return None;
    }

    let mut headers = Vec::new();
    for line in line_iter {
        if line.is_empty() {
            return None;
        }
        let colon = line.iter().position(|&b| b == b':')?;
        let name_bytes = &line[..colon];
        if name_bytes.is_empty() || !name_bytes.iter().copied().all(is_http_tchar) {
            return None;
        }
        let name = std::str::from_utf8(name_bytes).ok()?.to_ascii_lowercase();
        let val = trim_http_ows(&line[colon + 1..]).to_vec();
        headers.push((name, val));
    }

    Some(ParsedHttpRequest {
        method,
        path,
        version,
        headers,
    })
}

fn header_values<'a>(headers: &'a [(String, Vec<u8>)], name: &str) -> Vec<&'a [u8]> {
    headers
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_slice())
        .collect()
}

fn handle_http_connection(
    mut stream: TcpStream,
    bound_port: u16,
    state: &Arc<McpServerState>,
    _conn_guard: StateCounterGuard,
) {
    let _ = stream.set_nodelay(true);
    let mut pending = Vec::new();
    let mut first_request = true;

    loop {
        let block = match read_header_block(&mut stream, &mut pending, first_request, state.http_deadline_ms)
        {
            HeaderReadOutcome::Eof => break,
            HeaderReadOutcome::Timeout | HeaderReadOutcome::TooLarge => {
                let err = jsonrpc_error(Value::Null, -32600, "Invalid Request", None);
                let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
                break;
            }
            HeaderReadOutcome::Ok(b) => b,
        };
        first_request = false;
        let body_deadline = Instant::now() + Duration::from_millis(state.http_deadline_ms.max(50));

        let Some(req) = parse_header_block(&block) else {
            let err = jsonrpc_error(Value::Null, -32600, "Invalid Request", None);
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        };

        let client_wants_close = req.version == "HTTP/1.0"
            || header_values(&req.headers, "connection").iter().any(|v| {
                std::str::from_utf8(v)
                    .is_ok_and(|s| s.to_ascii_lowercase().contains("close"))
            });

        // Known non-POST HTTP verbs vs unknown verbs (never reflect raw verb!).
        match req.method.as_str() {
            "GET" | "HEAD" | "PUT" | "DELETE" | "PATCH" | "OPTIONS" => {
                let is_head = req.method == "HEAD";
                if req.path == "/mcp" {
                    let body = json!({ "error": "Method Not Allowed" });
                    let _ = write_http_response(
                        &mut stream,
                        405,
                        Some(&body),
                        &[("Allow", "POST")],
                        true,
                        is_head,
                    );
                } else {
                    let body = json!({ "error": "Not Found" });
                    let _ = write_http_response(&mut stream, 404, Some(&body), &[], true, is_head);
                }
                break;
            }
            "POST" => {}
            _ => {
                let body = json!({ "error": "Not Implemented" });
                let _ = write_http_response(&mut stream, 501, Some(&body), &[], true, false);
                break;
            }
        }

        let Some(_req_guard) = StateCounterGuard::try_acquire(
            state,
            CounterKind::Request,
            MAX_CONCURRENT_HTTP_REQUESTS,
        ) else {
            let err = jsonrpc_error(Value::Null, -32603, "Service Unavailable", None);
            let _ = write_http_response(&mut stream, 503, Some(&err), &[], true, false);
            break;
        };

        if req.path != "/mcp" {
            let body = json!({ "error": "Not Found" });
            let _ = write_http_response(&mut stream, 404, Some(&body), &[], true, false);
            break;
        }

        // DNS-rebinding defense: require single valid loopback Host header.
        let host_vals = header_values(&req.headers, "host");
        if host_vals.len() != 1 {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request",
                Some(json!({ "reason": "invalid_host" })),
            );
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }
        let host_str = std::str::from_utf8(host_vals[0])
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let allowed_v4 = format!("127.0.0.1:{bound_port}");
        let allowed_lh = format!("localhost:{bound_port}");
        let allowed_v6 = format!("[::1]:{bound_port}");
        if host_str != allowed_v4 && host_str != allowed_lh && host_str != allowed_v6 {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Forbidden",
                Some(json!({ "reason": "disallowed_host" })),
            );
            let _ = write_http_response(&mut stream, 403, Some(&err), &[], true, false);
            break;
        }

        // Origin validation (reject duplicates -> 400; invalid/evil origin -> 403).
        let origin_vals = header_values(&req.headers, "origin");
        if origin_vals.len() > 1 {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request",
                Some(json!({ "reason": "duplicate_origin" })),
            );
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }
        if origin_vals.len() == 1 {
            let origin_ok = std::str::from_utf8(origin_vals[0])
                .is_ok_and(|o| validate_origin(o, bound_port));
            if !origin_ok {
                let err = jsonrpc_error(
                    Value::Null,
                    -32600,
                    "Forbidden",
                    Some(json!({ "reason": "disallowed_origin" })),
                );
                let _ = write_http_response(&mut stream, 403, Some(&err), &[], true, false);
                break;
            }
        }

        // Optional constant-time Bearer token auth (never echo tokens!).
        if let Some(ref expected_token) = state.auth_token {
            let auth_vals = header_values(&req.headers, "authorization");
            let authed = auth_vals.len() == 1
                && auth_vals[0]
                    .strip_prefix(b"Bearer ")
                    .is_some_and(|tok| constant_time_eq(tok, expected_token.as_bytes()));
            if !authed {
                let body = json!({ "error": "Unauthorized" });
                let _ = write_http_response(
                    &mut stream,
                    401,
                    Some(&body),
                    &[("WWW-Authenticate", "Bearer")],
                    true,
                    false,
                );
                break;
            }
        }

        // Single Content-Type: application/json (optional charset=utf-8).
        let ct_vals = header_values(&req.headers, "content-type");
        if ct_vals.len() != 1 {
            let err = jsonrpc_error(Value::Null, -32600, "Unsupported Media Type", None);
            let _ = write_http_response(&mut stream, 415, Some(&err), &[], true, false);
            break;
        }
        let ct_ok = std::str::from_utf8(ct_vals[0]).is_ok_and(|ct| {
            let parts: Vec<String> = ct
                .split(';')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect();
            parts.first().is_some_and(|first| first == "application/json")
                && parts
                    .iter()
                    .skip(1)
                    .all(|p| p == "charset=utf-8" || p == "charset=\"utf-8\"")
        });
        if !ct_ok {
            let err = jsonrpc_error(Value::Null, -32600, "Unsupported Media Type", None);
            let _ = write_http_response(&mut stream, 415, Some(&err), &[], true, false);
            break;
        }

        // Reject Transfer-Encoding (400) and Content-Encoding (415).
        if !header_values(&req.headers, "transfer-encoding").is_empty() {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request",
                Some(json!({ "reason": "transfer_encoding_not_supported" })),
            );
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }
        if !header_values(&req.headers, "content-encoding").is_empty() {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Unsupported Media Type",
                Some(json!({ "reason": "content_encoding_not_supported" })),
            );
            let _ = write_http_response(&mut stream, 415, Some(&err), &[], true, false);
            break;
        }

        // Require single strict ASCII digits Content-Length.
        let content_len_vals = header_values(&req.headers, "content-length");
        if content_len_vals.len() != 1 || !is_ascii_digits_only(content_len_vals[0]) {
            let err = jsonrpc_error(Value::Null, -32600, "Length Required", None);
            let _ = write_http_response(&mut stream, 411, Some(&err), &[], true, false);
            break;
        }
        let Ok(content_length) = std::str::from_utf8(content_len_vals[0])
            .unwrap_or("")
            .parse::<usize>()
        else {
            let err = jsonrpc_error(Value::Null, -32600, "Payload Too Large", None);
            let _ = write_http_response(&mut stream, 413, Some(&err), &[], true, false);
            break;
        };
        if content_length == 0 {
            let err = jsonrpc_error(Value::Null, -32700, "Parse error", None);
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }
        if content_length > MAX_BODY_BYTES {
            let err = jsonrpc_error(Value::Null, -32600, "Payload Too Large", None);
            let _ = write_http_response(&mut stream, 413, Some(&err), &[], true, false);
            break;
        }

        // Collect unique Mcp-* headers (reject duplicates -> 400).
        let mut mcp_hdrs = BTreeMap::new();
        let mut seen_mcp = BTreeSet::new();
        let mut dup_mcp = false;
        let mut bad_utf8_mcp = false;
        for (k, v) in &req.headers {
            if k.starts_with("mcp-") {
                if !seen_mcp.insert(k.clone()) {
                    dup_mcp = true;
                    break;
                }
                if let Ok(s) = std::str::from_utf8(v) {
                    mcp_hdrs.insert(k.clone(), s.trim().to_owned());
                } else {
                    bad_utf8_mcp = true;
                    break;
                }
            }
        }
        if dup_mcp {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request",
                Some(json!({ "reason": "duplicate_mcp_header" })),
            );
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }
        if bad_utf8_mcp {
            let err = jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request",
                Some(json!({ "reason": "malformed_mcp_header" })),
            );
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        }

        // Read exact body bytes within the wall-clock deadline.
        let Some(raw_body) =
            read_exact_body_with_deadline(&mut stream, &mut pending, content_length, body_deadline)
        else {
            let err = jsonrpc_error(Value::Null, -32700, "Parse error", None);
            let _ = write_http_response(&mut stream, 400, Some(&err), &[], true, false);
            break;
        };

        // Long-poll concurrency cap (max 3 concurrent HTTP wait calls -> 429 Retry-After: 2).
        let _long_poll_guard = if is_http_long_poll_body(&raw_body) {
            if let Some(g) = StateCounterGuard::try_acquire(
                state,
                CounterKind::LongPoll,
                MAX_CONCURRENT_HTTP_LONG_POLLS,
            ) {
                Some(g)
            } else {
                let err = jsonrpc_error(
                    Value::Null,
                    -32000,
                    "Too Many Requests",
                    Some(json!({ "reason": "long_poll_limit_exceeded" })),
                );
                let _ = write_http_response(
                    &mut stream,
                    429,
                    Some(&err),
                    &[("Retry-After", "2")],
                    true,
                    false,
                );
                break;
            }
        } else {
            None
        };

        let resp_opt = handle_raw_json(&raw_body, Some(&mcp_hdrs), state);
        match resp_opt {
            None => {
                if write_http_response(&mut stream, 202, None, &[], client_wants_close, false)
                    .is_err()
                    || client_wants_close
                {
                    break;
                }
            }
            Some(resp) => {
                let mut status = 200u16;
                if let Some(code) = resp.pointer("/error/code").and_then(Value::as_i64)
                    && (code == -32700 || code == -32600)
                {
                    status = 400;
                }
                let close = client_wants_close || status >= 400;
                if write_http_response(&mut stream, status, Some(&resp), &[], close, false)
                    .is_err()
                    || close
                {
                    break;
                }
            }
        }
    }
}

/// Loopback-only Streamable HTTP MCP 2.0 server (`127.0.0.1` or `::1`).
pub struct McpHttpServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    state: Arc<McpServerState>,
}

/// Background server handle that cleanly stops the accept loop and joins its thread on shutdown/drop.
pub struct McpHttpHandle {
    local_addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl McpHttpHandle {
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    /// Signals the accept loop to stop and joins the accept thread cleanly.
    pub fn shutdown(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for McpHttpHandle {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

impl McpHttpServer {
    /// Binds the loopback HTTP server on `127.0.0.1` or `::1`. Any non-loopback host is refused.
    pub fn bind(host: &str, port: u16, state: Arc<McpServerState>) -> anyhow::Result<Self> {
        let addr = match host {
            "127.0.0.1" => SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            "::1" => SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
            _ => {
                anyhow::bail!(
                    "HTTP transport only permits loopback bind (127.0.0.1 or ::1); refused host"
                );
            }
        };
        let listener = TcpListener::bind(addr)?;
        let local_addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            local_addr,
            state,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    /// Starts accepting connections on a background thread and returns a clean shutdown handle.
    pub fn start_background(self) -> McpHttpHandle {
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_flag = Arc::clone(&shutdown);
        let local_addr = self.local_addr;
        let bound_port = local_addr.port();
        let listener = self.listener;
        let state = self.state;

        let handle = thread::spawn(move || {
            let mut failures = 0;
            while !shutdown_flag.load(Ordering::Acquire) {
                let accepted = listener.accept();
                if accepted.is_ok()
                    || matches!(&accepted, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
                {
                    failures = 0;
                }
                match accepted {
                    Ok((mut stream, _peer)) => {
                        let _ = stream.set_nonblocking(false);
                        let Some(conn_guard) = StateCounterGuard::try_acquire(
                            &state,
                            CounterKind::Connection,
                            MAX_CONCURRENT_HTTP_CONNECTIONS,
                        ) else {
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                            let err = json!({ "error": "Service Unavailable" });
                            let _ =
                                write_http_response(&mut stream, 503, Some(&err), &[], true, false);
                            continue;
                        };
                        let st = Arc::clone(&state);
                        thread::spawn(move || {
                            handle_http_connection(stream, bound_port, &st, conn_guard);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => {
                        if shutdown_flag.load(Ordering::Acquire) {
                            break;
                        }
                        failures += 1;
                        let Some(delay) = accept_retry_delay(failures) else {
                            eprintln!("MCP HTTP accept stopped after {failures} failures: {err}");
                            break;
                        };
                        thread::sleep(delay);
                    }
                }
            }
        });

        McpHttpHandle {
            local_addr,
            shutdown,
            accept_thread: Some(handle),
        }
    }

    /// Runs the accept loop synchronously in the calling thread until `shutdown` is set.
    pub fn serve_until(self, shutdown: &AtomicBool) -> io::Result<()> {
        let bound_port = self.local_addr.port();
        while !shutdown.load(Ordering::Acquire) {
            match self.listener.accept() {
                Ok((mut stream, _peer)) => {
                    let _ = stream.set_nonblocking(false);
                    let Some(conn_guard) = StateCounterGuard::try_acquire(
                        &self.state,
                        CounterKind::Connection,
                        MAX_CONCURRENT_HTTP_CONNECTIONS,
                    ) else {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                        let err = json!({ "error": "Service Unavailable" });
                        let _ = write_http_response(&mut stream, 503, Some(&err), &[], true, false);
                        continue;
                    };
                    let st = Arc::clone(&self.state);
                    thread::spawn(move || {
                        handle_http_connection(stream, bound_port, &st, conn_guard);
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// Runs the loopback Streamable HTTP server in the foreground (used by `clipnic-mcp` and `clipnic mcp`).
pub fn serve_http(host: &str, port: u16, state: Arc<McpServerState>) -> anyhow::Result<()> {
    let server = McpHttpServer::bind(host, port, state)?;
    let addr = server.local_addr();
    let disp = if addr.is_ipv6() {
        format!("[{}]:{}", addr.ip(), addr.port())
    } else {
        addr.to_string()
    };
    eprintln!(
        "Clipnic stateless MCP 2.0 HTTP server listening on http://{disp}/mcp (spec {PROTOCOL_VERSION})"
    );
    let shutdown = AtomicBool::new(false);
    server.serve_until(&shutdown)?;
    Ok(())
}

fn accept_retry_delay(failures: u32) -> Option<Duration> {
    (failures < 8).then(|| Duration::from_millis((20 << (failures - 1)).min(500)))
}

#[test]
fn w3_persistent_accept_errors_back_off_and_stop() {
    let delays: Vec<_> = (1..=8).map(accept_retry_delay).collect();
    assert!(delays[1] > delays[0], "{delays:?}");
    assert_eq!(delays[7], None);
}

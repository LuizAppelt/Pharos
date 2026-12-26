use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
    BufReader as TokioBufReader,
};

/// Maximum accepted HTTP request body size (4 MiB) to protect against malformed input.
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Maximum HTTP header lines per request.
const MAX_HEADER_LINES: usize = 128;

/// Minimal parsed HTTP/1.1 request.
#[derive(Debug, Clone)]
pub struct RawHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl RawHttpRequest {
    pub fn wants_close(&self) -> bool {
        self.headers
            .get("connection")
            .map(|v| v.eq_ignore_ascii_case("close"))
            .unwrap_or(false)
    }
}

/// Minimal HTTP/1.1 response returned by the IPC router.
#[derive(Debug, Clone)]
pub struct RawHttpResponse {
    pub status_code: u16,
    pub reason_phrase: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl RawHttpResponse {
    pub fn json<T: Serialize>(status_code: u16, payload: &T) -> Self {
        let body = serde_json::to_vec(payload)
            .unwrap_or_else(|_| b"{\"error\":\"serialization_failed\"}".to_vec());
        Self {
            status_code,
            reason_phrase: reason_for_status(status_code),
            content_type: "application/json",
            body,
        }
    }

    pub fn error_json(status_code: u16, message: &str) -> Self {
        let payload = serde_json::json!({ "error": message });
        Self::json(status_code, &payload)
    }
}

fn reason_for_status(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

/// Reads a single HTTP/1.1 request from an async Tokio stream.
/// Returns `Ok(None)` on clean EOF before the request line.
pub async fn read_async_http_request<R, W>(
    reader: &mut TokioBufReader<R>,
    writer: &mut W,
) -> io::Result<Option<RawHttpRequest>>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut request_line = String::new();
    loop {
        request_line.clear();
        let n = reader.read_line(&mut request_line).await?;
        if n == 0 {
            return Ok(None);
        }
        if !request_line.trim().is_empty() {
            break;
        }
    }

    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing HTTP method"))?
        .to_ascii_uppercase();
    let raw_target = parts
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing HTTP path"))?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_string();

    let mut headers = HashMap::new();
    let mut line = String::new();
    for _ in 0..MAX_HEADER_LINES {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF in HTTP headers",
            ));
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if headers
        .get("expect")
        .map(|v| v.eq_ignore_ascii_case("100-continue"))
        .unwrap_or(false)
    {
        writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        writer.flush().await?;
    }

    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);

    let body = if is_chunked {
        read_async_chunked_body(reader).await?
    } else if let Some(len_str) = headers.get("content-length") {
        let len: usize = len_str.parse().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length header")
        })?;
        if len > MAX_HTTP_BODY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP payload exceeds 4 MiB limit",
            ));
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).await?;
        buf
    } else {
        Vec::new()
    };

    Ok(Some(RawHttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

async fn read_async_chunked_body<R: AsyncRead + Unpin>(
    reader: &mut TokioBufReader<R>,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut size_line = String::new();
    loop {
        size_line.clear();
        let n = reader.read_line(&mut size_line).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF in chunked body",
            ));
        }
        let hex_part = size_line
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex_part, 16).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid hex chunk length")
        })?;
        if chunk_len == 0 {
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer).await?;
            break;
        }
        if out.len().saturating_add(chunk_len) > MAX_HTTP_BODY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "chunked body exceeds 4 MiB limit",
            ));
        }
        let prev_len = out.len();
        out.resize(prev_len + chunk_len, 0);
        reader.read_exact(&mut out[prev_len..]).await?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).await?;
    }
    Ok(out)
}

/// Writes an HTTP/1.1 response onto an async Tokio stream.
pub async fn write_async_http_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    resp: &RawHttpResponse,
    close_conn: bool,
) -> io::Result<()> {
    let conn_hdr = if close_conn { "close" } else { "keep-alive" };
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n",
        resp.status_code,
        resp.reason_phrase,
        resp.content_type,
        resp.body.len(),
        conn_hdr
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(&resp.body).await?;
    writer.flush().await
}

/// Synchronous ultra-low-latency HTTP/1.1 JSON client used by `ilha-hook` so the CLI
/// never needs to boot an async runtime or TLS stack on agent hot paths.
#[derive(Debug, Clone)]
pub struct BlockingIpcClient {
    addr: SocketAddr,
    connect_timeout: Duration,
    read_timeout: Duration,
}

impl BlockingIpcClient {
    pub fn new(
        addr: impl ToSocketAddrs,
        connect_timeout: Duration,
        read_timeout: Duration,
    ) -> io::Result<Self> {
        let resolved = addr
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "no socket address"))?;
        Ok(Self {
            addr: resolved,
            connect_timeout,
            read_timeout,
        })
    }

    pub fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        payload: &Req,
    ) -> io::Result<Resp> {
        let body = serde_json::to_vec(payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let (status, resp_bytes) = self.send_raw("POST", path, Some(&body))?;
        if !(200..300).contains(&status) {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("IPC HTTP status {status}"),
            ));
        }
        serde_json::from_slice(&resp_bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn get_json<Resp: DeserializeOwned>(&self, path: &str) -> io::Result<Resp> {
        let (status, resp_bytes) = self.send_raw("GET", path, None)?;
        if !(200..300).contains(&status) {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("IPC HTTP status {status}"),
            ));
        }
        serde_json::from_slice(&resp_bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> io::Result<(u16, Vec<u8>)> {
        let mut stream = TcpStream::connect_timeout(&self.addr, self.connect_timeout)?;
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(self.read_timeout))?;
        stream.set_write_timeout(Some(self.connect_timeout.max(Duration::from_secs(2))))?;

        let payload = body.unwrap_or(&[]);
        let req_head = if body.is_some() {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                self.addr,
                payload.len()
            )
        } else {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                self.addr
            )
        };

        stream.write_all(req_head.as_bytes())?;
        if !payload.is_empty() {
            stream.write_all(payload)?;
        }
        stream.flush()?;

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        let n = reader.read_line(&mut status_line)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "empty HTTP response",
            ));
        }

        let status_code: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP status line"))?;

        let mut content_len: Option<usize> = None;
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_len = v.trim().parse().ok();
                }
            }
        }

        let mut resp_body = Vec::new();
        if let Some(exact) = content_len {
            if exact > MAX_HTTP_BODY_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "IPC response exceeds 4 MiB",
                ));
            }
            resp_body.resize(exact, 0);
            reader.read_exact(&mut resp_body)?;
        } else {
            reader
                .take(MAX_HTTP_BODY_BYTES as u64)
                .read_to_end(&mut resp_body)?;
        }

        Ok((status_code, resp_body))
    }
}

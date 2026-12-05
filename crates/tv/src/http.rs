//! Minimal HTTP/1.1 GET over a plain tokio `TcpStream`.
//!
//! The TVs' REST info endpoints are tiny JSON documents on the LAN, so a full
//! HTTP client would be dead weight. This sends one request with
//! `Connection: close`, reads until EOF (capped), and handles both
//! `Content-Length` and `Transfer-Encoding: chunked` bodies.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{Result, TvError};

/// Largest response we accept; device info is a few KiB.
const MAX_RESPONSE: u64 = 256 * 1024;

/// Outcome of a GET that distinguishes "nobody there" from "bad answer".
#[derive(Debug)]
pub enum GetOutcome {
    /// The server answered 200 with this body.
    Body(String),
    /// Nothing answered in time (connection refused, unreachable or timeout).
    Unreachable,
}

/// GETs `path` from `addr` with an overall `timeout`.
///
/// Connect failures and timeouts map to [`GetOutcome::Unreachable`]; a
/// malformed response or a non-200 status is an error.
pub async fn get(addr: SocketAddr, path: &str, timeout: Duration) -> Result<GetOutcome> {
    match tokio::time::timeout(timeout, get_inner(addr, path)).await {
        Err(_elapsed) => Ok(GetOutcome::Unreachable),
        Ok(Err(TvError::Io(_))) => Ok(GetOutcome::Unreachable),
        Ok(other) => other.map(GetOutcome::Body),
    }
}

async fn get_inner(addr: SocketAddr, path: &str) -> Result<String> {
    let mut stream = TcpStream::connect(addr).await?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\n\
         User-Agent: sofa\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await?;
    let mut raw = Vec::new();
    (&mut stream)
        .take(MAX_RESPONSE)
        .read_to_end(&mut raw)
        .await?;
    parse_response(&raw)
}

/// Parses a raw HTTP/1.x response and returns the body of a 200 answer.
pub fn parse_response(raw: &[u8]) -> Result<String> {
    String::from_utf8(parse_response_bytes(raw)?)
        .map_err(|_| TvError::Http("body is not UTF-8".into()))
}

/// [`parse_response`] for binary bodies (images).
pub fn parse_response_bytes(raw: &[u8]) -> Result<Vec<u8>> {
    let split = find(raw, b"\r\n\r\n")
        .ok_or_else(|| TvError::Http("response has no header terminator".into()))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = &raw[split + 4..];

    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| TvError::Http(format!("bad status line {status_line:?}")))?;
    if status != 200 {
        return Err(TvError::Http(format!("status {status}")));
    }

    let mut chunked = false;
    let mut length: Option<usize> = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().ok();
        }
    }

    if chunked {
        decode_chunked(body)
    } else if let Some(len) = length {
        Ok(body
            .get(..len)
            .ok_or_else(|| TvError::Http("body shorter than Content-Length".into()))?
            .to_vec())
    } else {
        Ok(body.to_vec())
    }
}

/// Decodes a `Transfer-Encoding: chunked` body (trailers ignored).
fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>> {
    let bad = || TvError::Http("malformed chunked body".into());
    let mut out = Vec::new();
    loop {
        let line_end = find(data, b"\r\n").ok_or_else(bad)?;
        let size_text = std::str::from_utf8(&data[..line_end]).map_err(|_| bad())?;
        let size_hex = size_text.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| bad())?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        out.extend_from_slice(data.get(..size).ok_or_else(bad)?);
        data = data.get(size + 2..).ok_or_else(bad)?;
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_length_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n{}{}junk";
        assert_eq!(parse_response(raw).unwrap(), "{}{}");
    }

    #[test]
    fn chunked_body() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{\"a\r\n4;x=y\r\n\":1}\r\n0\r\n\r\n";
        assert_eq!(parse_response(raw).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn body_until_eof() {
        let raw = b"HTTP/1.0 200 OK\r\nServer: x\r\n\r\nhello";
        assert_eq!(parse_response(raw).unwrap(), "hello");
    }

    #[test]
    fn non_200_is_error() {
        let raw = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        assert!(matches!(parse_response(raw), Err(TvError::Http(_))));
    }

    #[test]
    fn garbage_is_error() {
        assert!(parse_response(b"nope").is_err());
        assert!(
            parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err()
        );
    }

    #[tokio::test]
    async fn get_against_local_server_and_closed_port() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0; 1024];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .await
                .unwrap();
            req
        });
        let out = get(addr, "/api/v2/", Duration::from_secs(5)).await.unwrap();
        assert!(matches!(out, GetOutcome::Body(ref b) if b == "{}"));
        let req = server.await.unwrap();
        assert!(req.starts_with("GET /api/v2/ HTTP/1.1\r\n"));
        assert!(req.contains("Connection: close"));

        // A port nobody listens on is "unreachable", not an error.
        let closed = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap()
        };
        let out = get(closed, "/", Duration::from_secs(5)).await.unwrap();
        assert!(matches!(out, GetOutcome::Unreachable));
    }
}

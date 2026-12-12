//! Ephemeral localhost loopback HTTP server for OAuth 2.0 PKCE callbacks
//! (`http://127.0.0.1:<port>/callback`), per ADR 0004.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// One-shot localhost HTTP listener waiting for the browser OAuth redirect.
pub struct LoopbackServer {
    listener: TcpListener,
    addr: SocketAddr,
}

impl LoopbackServer {
    /// Binds to an ephemeral port on `127.0.0.1`.
    pub async fn bind() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("failed to bind OAuth loopback listener on 127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        Ok(Self { listener, addr })
    }

    /// Returns the `redirect_uri` to pass to the authorization endpoint.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.addr.port())
    }

    /// Waits for a single `/callback` request, verifies the CSRF `state`, sends
    /// a friendly HTML confirmation page, and returns the authorization `code`.
    pub async fn wait_for_callback(
        self,
        expected_state: &str,
        timeout: Duration,
    ) -> Result<String> {
        let (mut stream, _) = tokio::time::timeout(timeout, self.listener.accept())
            .await
            .context("timed out waiting for browser OAuth callback")?
            .context("failed accepting OAuth callback connection")?;

        let (reader_half, mut writer_half) = stream.split();
        let mut reader = BufReader::new(reader_half);
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .await
            .context("failed reading HTTP request line from OAuth callback")?;

        // Drain request headers briefly so the browser sees a clean response.
        loop {
            let mut header_line = String::new();
            let n = reader.read_line(&mut header_line).await.unwrap_or(0);
            if n == 0 || header_line.trim().is_empty() {
                break;
            }
        }

        let target = request_line.split_whitespace().nth(1).unwrap_or("");
        let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
        let params = parse_query(query);

        if let Some(err) = params.get("error") {
            write_html_response(
                &mut writer_half,
                "400 Bad Request",
                "Cobalt Sign-In Failed",
                &format!("Provider returned an error: {err}. You may close this window."),
            )
            .await;
            bail!("OAuth provider error: {err}");
        }

        let state = params.get("state").map(String::as_str).unwrap_or("");
        if state != expected_state {
            write_html_response(
                &mut writer_half,
                "400 Bad Request",
                "Cobalt Sign-In Rejected",
                "Invalid OAuth CSRF state parameter. Please retry sign-in from Cobalt.",
            )
            .await;
            bail!("OAuth CSRF state mismatch");
        }

        let Some(code) = params.get("code").filter(|c| !c.is_empty()) else {
            write_html_response(
                &mut writer_half,
                "400 Bad Request",
                "Cobalt Sign-In Failed",
                "Missing authorization code in callback.",
            )
            .await;
            bail!("missing authorization code in OAuth callback");
        };

        write_html_response(
            &mut writer_half,
            "200 OK",
            "Signed in to Cobalt",
            "Authentication succeeded. You can close this browser tab and return to Cobalt.",
        )
        .await;

        Ok(code.clone())
    }
}

async fn write_html_response(
    writer: &mut tokio::net::tcp::WriteHalf<'_>,
    status: &str,
    title: &str,
    message: &str,
) {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
        <style>body{{font-family:-apple-system,BlinkMacSystemFont,sans-serif;\
        background:#0f1117;color:#e5e7eb;display:flex;align-items:center;\
        justify-content:center;height:100vh;margin:0;}}main{{background:#161b22;\
        border:1px solid #30363d;border-radius:12px;padding:32px;max-width:420px;}}\
        h1{{margin:0 0 8px;font-size:20px;}}p{{margin:0;color:#9ca3af;line-height:1.5;}}\
        </style></head><body><main><h1>{title}</h1><p>{message}</p></main></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = writer.write_all(response.as_bytes()).await;
    let _ = writer.flush().await;
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(val) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(val);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpStream;

    #[tokio::test]
    async fn loopback_extracts_code_and_rejects_state_mismatch() {
        let server = LoopbackServer::bind().await.unwrap();
        let uri = server.redirect_uri();
        let addr = uri
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix("/callback")
            .unwrap()
            .to_string();

        let handle = tokio::spawn(async move {
            server
                .wait_for_callback("expected-state", Duration::from_secs(2))
                .await
        });

        let mut client = TcpStream::connect(&addr).await.unwrap();
        client
            .write_all(
                b"GET /callback?code=auth_code_123&state=expected-state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .await
            .unwrap();
        let mut buf = String::new();
        let _ = client.read_to_string(&mut buf).await;
        assert!(buf.contains("200 OK"));
        assert_eq!(handle.await.unwrap().unwrap(), "auth_code_123");

        // Now verify CSRF mismatch rejection
        let server2 = LoopbackServer::bind().await.unwrap();
        let uri2 = server2.redirect_uri();
        let addr2 = uri2
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix("/callback")
            .unwrap()
            .to_string();
        let handle2 = tokio::spawn(async move {
            server2
                .wait_for_callback("expected-state", Duration::from_secs(2))
                .await
        });

        let mut client2 = TcpStream::connect(&addr2).await.unwrap();
        client2
            .write_all(
                b"GET /callback?code=auth_code_123&state=wrong-state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .await
            .unwrap();
        let mut buf2 = String::new();
        let _ = client2.read_to_string(&mut buf2).await;
        assert!(buf2.contains("400 Bad Request"));
        assert!(handle2.await.unwrap().is_err());
    }
}

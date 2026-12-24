//! Lightweight reachability probes (mockable).

use std::net::SocketAddr;
use std::time::Duration;

use smartlink_core::ReachabilityState;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::error::{MonitorError, Result};

/// Mockable reachability probe.
pub trait ReachabilityProbe: Send + Sync {
    /// Probe host:port; returns (state, latency_ms).
    fn probe_sync(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)>;
}

/// Default mock probe for unit tests — never opens sockets.
#[derive(Debug, Clone)]
pub struct MockProbe {
    pub state: ReachabilityState,
    pub latency_ms: Option<f64>,
}

impl Default for MockProbe {
    fn default() -> Self {
        Self {
            state: ReachabilityState::Ok,
            latency_ms: Some(12.0),
        }
    }
}

impl ReachabilityProbe for MockProbe {
    fn probe_sync(
        &self,
        _host: &str,
        _port: u16,
        _timeout: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        Ok((self.state, self.latency_ms))
    }
}

/// Real TCP connect probe using tokio (not invoked by unit tests).
#[derive(Debug, Clone)]
pub struct TcpProbe {
    /// Endpoints tried in order, e.g. `1.1.1.1:443`.
    pub endpoints: Vec<(String, u16)>,
}

impl Default for TcpProbe {
    fn default() -> Self {
        Self {
            endpoints: vec![
                ("1.1.1.1".into(), 443),
                ("8.8.8.8".into(), 443),
                ("9.9.9.9".into(), 443),
            ],
        }
    }
}

impl TcpProbe {
    pub fn new(endpoints: Vec<(String, u16)>) -> Self {
        Self { endpoints }
    }

    /// Async TCP connect with timeout.
    pub async fn probe_async(
        &self,
        host: &str,
        port: u16,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        let addr = format!("{host}:{port}");
        let start = std::time::Instant::now();
        match timeout(timeout_dur, TcpStream::connect(addr.as_str())).await {
            Ok(Ok(_stream)) => {
                let latency = start.elapsed().as_secs_f64() * 1000.0;
                Ok((ReachabilityState::Ok, Some(latency)))
            }
            Ok(Err(e)) => {
                let msg = e.to_string().to_lowercase();
                if msg.contains("name or service") || msg.contains("dns") {
                    Ok((ReachabilityState::DnsFailure, None))
                } else {
                    Ok((ReachabilityState::NoRoute, None))
                }
            }
            Err(_) => Ok((ReachabilityState::Timeout, None)),
        }
    }

    pub async fn probe_default(
        &self,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        let (host, port) = self
            .endpoints
            .first()
            .cloned()
            .unwrap_or_else(|| ("1.1.1.1".into(), 443));
        self.probe_async(&host, port, timeout_dur).await
    }
}

impl ReachabilityProbe for TcpProbe {
    fn probe_sync(
        &self,
        host: &str,
        port: u16,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| MonitorError::Probe(e.to_string()))?;
        rt.block_on(self.probe_async(host, port, timeout_dur))
    }
}

/// Parse `host:port`; defaults port to 443.
pub fn parse_endpoint(endpoint: &str) -> Result<(String, u16)> {
    if let Ok(addr) = endpoint.parse::<SocketAddr>() {
        return Ok((addr.ip().to_string(), addr.port()));
    }
    if let Some((host, port)) = endpoint.rsplit_once(':') {
        let port: u16 = port
            .parse()
            .map_err(|e| MonitorError::Probe(format!("bad port: {e}")))?;
        return Ok((host.to_string(), port));
    }
    Ok((endpoint.to_string(), 443))
}

/// Lightweight HTTP captive-portal check (`generate_204`-style) without following redirects.
///
/// Only `http://` URLs are permitted (no TLS/crate overhead; detects redirects immediately).
pub fn check_captive_portal_http(url: &str, timeout_dur: Duration) -> ReachabilityState {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;

    let Some(rest) = url.strip_prefix("http://") else {
        return ReachabilityState::Unknown;
    };
    let (host_port, path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => match p.parse::<u16>() {
            Ok(port) => (h, port),
            Err(_) => return ReachabilityState::Unknown,
        },
        None => (host_port, 80),
    };
    let Ok(mut addrs) = (host, port).to_socket_addrs() else {
        return ReachabilityState::DnsFailure;
    };
    let Some(addr) = addrs.next() else {
        return ReachabilityState::DnsFailure;
    };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, timeout_dur) else {
        return ReachabilityState::Timeout;
    };
    let _ = stream.set_read_timeout(Some(timeout_dur));
    let _ = stream.set_write_timeout(Some(timeout_dur));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nUser-Agent: SmartLink/0.2\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return ReachabilityState::NoRoute;
    }
    let mut buf = [0u8; 512];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return ReachabilityState::Timeout,
    };
    parse_captive_status_line(&String::from_utf8_lossy(&buf[..n]))
}

/// Classify an HTTP response status line for captive-portal detection.
pub fn parse_captive_status_line(head: &str) -> ReachabilityState {
    let code = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok());
    match code {
        Some(204) => ReachabilityState::Ok,
        Some(200 | 301 | 302 | 303 | 307 | 308) => ReachabilityState::CaptivePortal,
        _ => ReachabilityState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn captive_status_classification() {
        assert_eq!(
            parse_captive_status_line("HTTP/1.1 204 No Content\r\n"),
            ReachabilityState::Ok
        );
        assert_eq!(
            parse_captive_status_line("HTTP/1.1 302 Found\r\nLocation: http://login/\r\n"),
            ReachabilityState::CaptivePortal
        );
        assert_eq!(
            parse_captive_status_line("HTTP/1.1 200 OK\r\n"),
            ReachabilityState::CaptivePortal
        );
    }

    #[test]
    fn captive_check_rejects_non_http_and_handles_local_server() {
        assert_eq!(
            check_captive_portal_http("file:///etc/passwd", Duration::from_secs(1)),
            ReachabilityState::Unknown
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 256];
            let _ = s.read(&mut req);
            let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://portal.local/\r\n\r\n");
        });
        let url = format!("http://127.0.0.1:{}/generate_204", addr.port());
        assert_eq!(
            check_captive_portal_http(&url, Duration::from_secs(2)),
            ReachabilityState::CaptivePortal
        );
        handle.join().unwrap();
    }
}

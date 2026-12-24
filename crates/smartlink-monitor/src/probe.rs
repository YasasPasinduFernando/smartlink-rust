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

/// Result of a capped payload-timed HTTP download sample.
#[derive(Debug, Clone)]
pub struct CapacitySample {
    /// Payload-only throughput in Mbps (first byte → last byte), excluding setup.
    pub download_mbps: Option<f64>,
    pub wall_mbps: Option<f64>,
    pub setup_ms: Option<f64>,
    pub latency_ms: Option<f64>,
    pub bytes_consumed: u64,
    pub reachability: ReachabilityState,
    pub notes: String,
}

/// True when the first sample sits near the min/recovery decision thresholds.
pub fn needs_confirmation_sample(mbps: Option<f64>, min_mbps: f64, recovery_mbps: f64) -> bool {
    let Some(speed) = mbps else {
        return false;
    };
    let low = (min_mbps - 3.0).max(0.5);
    let high = recovery_mbps + 4.0;
    speed >= low && speed <= high
}

fn parse_http_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host_port, path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (host_port.to_string(), 80),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port, path))
}

/// Capped HTTP/1.1 payload-timed download sample.
///
/// - `http://` URLs use pure `std::net::TcpStream` with payload-only timing
///   (first body byte → last body byte) excluding TCP/header setup.
/// - `https://` URLs fall back to `curl` write-out metrics (`time_starttransfer`,
///   `time_total`, `size_download`) when available so no heavy TLS crate is needed.
/// - All other URL schemes are rejected immediately.
pub fn sample_http_download(url: &str, max_bytes: u64, timeout_dur: Duration) -> CapacitySample {
    let cap = max_bytes.max(16_384);
    if url.starts_with("http://") {
        sample_http_plain(url, cap, timeout_dur)
    } else if url.starts_with("https://") {
        sample_https_via_curl(url, cap, timeout_dur)
    } else {
        CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::Unknown,
            notes: "unsupported probe URL scheme (only http/https allowed)".into(),
        }
    }
}

fn sample_http_plain(url: &str, max_bytes: u64, timeout_dur: Duration) -> CapacitySample {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;

    let Some((host, port, path)) = parse_http_url(url) else {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::Unknown,
            notes: "invalid http probe URL".into(),
        };
    };
    let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() else {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::DnsFailure,
            notes: "DNS resolution failed".into(),
        };
    };
    let Some(addr) = addrs.next() else {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::DnsFailure,
            notes: "no resolved address".into(),
        };
    };
    let start = std::time::Instant::now();
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, timeout_dur) else {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::Timeout,
            notes: "connect timeout".into(),
        };
    };
    let latency_ms = start.elapsed().as_secs_f64() * 1000.0;
    let _ = stream.set_read_timeout(Some(timeout_dur));
    let _ = stream.set_write_timeout(Some(timeout_dur));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUser-Agent: SmartLink/0.2\r\nRange: bytes=0-{}\r\nConnection: close\r\n\r\n",
        max_bytes.saturating_sub(1)
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: Some(latency_ms),
            bytes_consumed: 0,
            reachability: ReachabilityState::NoRoute,
            notes: "write failed".into(),
        };
    }

    let mut header_buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 16_384];
    let mut first_byte: Option<std::time::Instant> = None;
    let mut consumed: u64 = 0;
    let mut in_body = false;

    while consumed < max_bytes {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                if !in_body {
                    header_buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = header_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        in_body = true;
                        let body_start = pos + 4;
                        let head = String::from_utf8_lossy(&header_buf[..pos]);
                        let status_code = head
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .and_then(|s| s.parse::<u16>().ok());
                        if matches!(status_code, Some(301 | 302 | 303 | 307 | 308)) {
                            return CapacitySample {
                                download_mbps: None,
                                wall_mbps: None,
                                setup_ms: None,
                                latency_ms: Some(latency_ms),
                                bytes_consumed: 0,
                                reachability: ReachabilityState::CaptivePortal,
                                notes: "redirect received during capacity probe".into(),
                            };
                        }
                        let initial = (header_buf.len() - body_start) as u64;
                        if initial > 0 {
                            first_byte = Some(std::time::Instant::now());
                            consumed = initial.min(max_bytes);
                        }
                    } else if header_buf.len() > 16_384 {
                        break;
                    }
                } else {
                    if first_byte.is_none() {
                        first_byte = Some(std::time::Instant::now());
                    }
                    let remain = max_bytes.saturating_sub(consumed);
                    consumed = consumed.saturating_add((n as u64).min(remain));
                }
            }
            Err(_) => break,
        }
    }

    let end = std::time::Instant::now();
    if consumed == 0 {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: Some(latency_ms),
            bytes_consumed: 0,
            reachability: ReachabilityState::Timeout,
            notes: "empty HTTP capacity response".into(),
        };
    }

    let wall_secs = end.duration_since(start).as_secs_f64().max(1e-6);
    let wall_mbps = (consumed as f64 * 8.0) / wall_secs / 1_000_000.0;
    let (payload_mbps, setup_ms) = match first_byte {
        Some(fb) => {
            let payload_secs = end.duration_since(fb).as_secs_f64().max(1e-4);
            let setup = fb.duration_since(start).as_secs_f64() * 1000.0;
            (
                (consumed as f64 * 8.0) / payload_secs / 1_000_000.0,
                Some(setup),
            )
        }
        None => (wall_mbps, None),
    };
    let round3 = |v: f64| (v * 1000.0).round() / 1000.0;
    CapacitySample {
        download_mbps: Some(round3(payload_mbps)),
        wall_mbps: Some(round3(wall_mbps)),
        setup_ms: setup_ms.map(|v| (v * 10.0).round() / 10.0),
        latency_ms: Some((latency_ms * 10.0).round() / 10.0),
        bytes_consumed: consumed,
        reachability: ReachabilityState::Ok,
        notes: format!(
            "payload-timed HTTP sample capped at {max_bytes} bytes; wall={wall_mbps:.2} Mbps"
        ),
    }
}

fn sample_https_via_curl(url: &str, max_bytes: u64, timeout_dur: Duration) -> CapacitySample {
    let range = format!("0-{}", max_bytes.saturating_sub(1));
    let max_time = timeout_dur.as_secs().max(2).to_string();
    let out = std::process::Command::new("curl")
        .args([
            "-sS",
            "--max-redirs",
            "0",
            "--max-time",
            &max_time,
            "-r",
            &range,
            "-o",
            "/dev/null",
            "-w",
            "%{http_code} %{size_download} %{time_connect} %{time_starttransfer} %{time_total}",
            url,
        ])
        .output();
    let Ok(output) = out else {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::Unknown,
            notes: "curl unavailable for HTTPS capacity sample".into(),
        };
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() < 5 {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::Timeout,
            notes: "HTTPS capacity sample failed".into(),
        };
    }
    let code: u16 = parts[0].parse().unwrap_or(0);
    if matches!(code, 301 | 302 | 303 | 307 | 308) {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: 0,
            reachability: ReachabilityState::CaptivePortal,
            notes: "redirect received during HTTPS probe".into(),
        };
    }
    let bytes: u64 = parts[1].parse().unwrap_or(0);
    let t_conn: f64 = parts[2].parse().unwrap_or(0.0);
    let t_ttfb: f64 = parts[3].parse().unwrap_or(0.0);
    let t_total: f64 = parts[4].parse().unwrap_or(0.0);
    if bytes == 0 || t_total <= 0.0 {
        return CapacitySample {
            download_mbps: None,
            wall_mbps: None,
            setup_ms: None,
            latency_ms: None,
            bytes_consumed: bytes,
            reachability: ReachabilityState::Timeout,
            notes: "empty HTTPS capacity response".into(),
        };
    }
    let wall_mbps = (bytes as f64 * 8.0) / t_total.max(1e-6) / 1_000_000.0;
    let payload_secs = (t_total - t_ttfb).max(1e-4);
    let payload_mbps = (bytes as f64 * 8.0) / payload_secs / 1_000_000.0;
    let round3 = |v: f64| (v * 1000.0).round() / 1000.0;
    CapacitySample {
        download_mbps: Some(round3(payload_mbps)),
        wall_mbps: Some(round3(wall_mbps)),
        setup_ms: Some((t_ttfb * 10000.0).round() / 10.0),
        latency_ms: Some((t_conn * 10000.0).round() / 10.0),
        bytes_consumed: bytes,
        reachability: ReachabilityState::Ok,
        notes: format!(
            "payload-timed HTTPS sample via curl capped at {max_bytes} bytes; wall={wall_mbps:.2} Mbps"
        ),
    }
}

/// Adaptive capacity sampler: takes a first sample capped at `max_bytes`. If the
/// result lands near the decision thresholds and the link is unlimited, takes one
/// conservative confirmation sample capped at `confirm_bytes`.
pub fn adaptive_capacity_sample(
    url: &str,
    max_bytes: u64,
    confirm_bytes: u64,
    limited: bool,
    min_mbps: f64,
    recovery_mbps: f64,
    timeout_dur: Duration,
) -> CapacitySample {
    let mut first = sample_http_download(url, max_bytes, timeout_dur);
    if limited || !needs_confirmation_sample(first.download_mbps, min_mbps, recovery_mbps) {
        first.notes.push_str("; adaptive: single sample");
        return first;
    }
    let second = sample_http_download(url, confirm_bytes, timeout_dur);
    let chosen = match (first.download_mbps, second.download_mbps) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    CapacitySample {
        download_mbps: chosen,
        wall_mbps: second.wall_mbps.or(first.wall_mbps),
        setup_ms: second.setup_ms.or(first.setup_ms),
        latency_ms: second.latency_ms.or(first.latency_ms),
        bytes_consumed: first.bytes_consumed.saturating_add(second.bytes_consumed),
        reachability: if second.reachability != ReachabilityState::Ok {
            second.reachability
        } else {
            first.reachability
        },
        notes: format!(
            "adaptive confirm: first={:?} second={:?} chosen={:?}; bytes={}",
            first.download_mbps,
            second.download_mbps,
            chosen,
            first.bytes_consumed.saturating_add(second.bytes_consumed)
        ),
    }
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

    #[test]
    fn confirmation_band_and_scheme_validation() {
        assert!(needs_confirmation_sample(Some(7.0), 7.0, 10.0));
        assert!(needs_confirmation_sample(Some(12.0), 7.0, 10.0));
        assert!(!needs_confirmation_sample(Some(25.0), 7.0, 10.0));
        assert!(!needs_confirmation_sample(Some(2.0), 7.0, 10.0));
        assert!(!needs_confirmation_sample(None, 7.0, 10.0));

        let bad = sample_http_download("file:///etc/passwd", 32_768, Duration::from_secs(1));
        assert_eq!(bad.reachability, ReachabilityState::Unknown);
        assert_eq!(bad.bytes_consumed, 0);
    }

    #[test]
    fn payload_timed_http_download_caps_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let body = vec![b'a'; 64_000];
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(hdr.as_bytes());
            let _ = s.write_all(&body);
        });
        let url = format!("http://127.0.0.1:{}/__down", addr.port());
        let res = sample_http_download(&url, 32_768, Duration::from_secs(2));
        assert_eq!(res.reachability, ReachabilityState::Ok);
        assert_eq!(res.bytes_consumed, 32_768);
        assert!(res.download_mbps.unwrap_or(0.0) > 0.0);
        handle.join().unwrap();
    }
}

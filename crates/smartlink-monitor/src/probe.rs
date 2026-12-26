//! Lightweight reachability probes and payload-timed capacity sampling.
//!
//! Strict interface binding: whenever an `interface` name is provided, probes
//! validate the interface via sysfs (`/sys/class/net/<iface>`) and bind sockets
//! with `SO_BINDTODEVICE` (or `curl --interface if!<iface>` for HTTPS). If the
//! interface does not exist, is down, has no carrier, or binding fails, probes
//! **fail closed** with 0 bytes consumed and never fall back to another route.
//!
//! DNS note: hostname resolution uses the OS resolver; pass IPv4/IPv6 literals
//! when strict per-interface DNS isolation is required.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use smartlink_core::ReachabilityState;

use crate::error::{MonitorError, Result};

const SYS_CLASS_NET: &str = "/sys/class/net";
const IFF_UP: u64 = 0x1;

/// Validate that a Linux interface name is ASCII, 1..=15 bytes, and safe for sysfs/SO_BINDTODEVICE.
pub fn is_valid_ifname(interface: &str) -> bool {
    if interface.is_empty() || interface == "." || interface == ".." {
        return false;
    }
    let bytes = interface.as_bytes();
    if bytes.len() >= 16 {
        return false;
    }
    bytes.iter().all(|&b| (33..=126).contains(&b) && b != b'/')
}

/// Validate that `interface` exists in `sys_net`, has `IFF_UP`, is `up`/`unknown`, and has carrier.
pub fn validate_interface_in(sys_net: &Path, interface: &str) -> std::result::Result<(), String> {
    if !is_valid_ifname(interface) {
        return Err(format!("invalid interface name: {interface:?}"));
    }
    let if_dir = sys_net.join(interface);
    if !if_dir.exists() {
        return Err(format!("interface '{interface}' does not exist"));
    }
    if let Ok(flags_text) = std::fs::read_to_string(if_dir.join("flags")) {
        let trimmed = flags_text.trim();
        let hex = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"));
        let parsed = match hex {
            Some(h) => u64::from_str_radix(h, 16).ok(),
            None => trimmed.parse::<u64>().ok(),
        };
        if let Some(flags) = parsed {
            if flags & IFF_UP == 0 {
                return Err(format!("interface '{interface}' is down (IFF_UP not set)"));
            }
        }
    }
    if let Ok(operstate) = std::fs::read_to_string(if_dir.join("operstate")) {
        let state = operstate.trim().to_ascii_lowercase();
        if !matches!(state.as_str(), "up" | "unknown") {
            return Err(format!(
                "interface '{interface}' is not up (operstate={state})"
            ));
        }
    }
    if let Ok(carrier) = std::fs::read_to_string(if_dir.join("carrier")) {
        if carrier.trim() == "0" {
            return Err(format!(
                "interface '{interface}' has no carrier (disconnected)"
            ));
        }
    }
    Ok(())
}

/// Validate a Linux network interface against the live kernel network namespace
/// (`if_nametoindex`) and `/sys/class/net` (only when `ifindex` matches, avoiding
/// stale host `/sys` inside an unmounted network namespace).
pub fn validate_interface(interface: &str) -> std::result::Result<(), String> {
    if !is_valid_ifname(interface) {
        return Err(format!("invalid interface name: {interface:?}"));
    }
    #[cfg(unix)]
    {
        let c_iface = std::ffi::CString::new(interface)
            .map_err(|_| format!("invalid interface name: {interface:?}"))?;
        let kernel_ifindex = unsafe { libc::if_nametoindex(c_iface.as_ptr()) };
        if kernel_ifindex == 0 {
            return Err(format!("interface '{interface}' does not exist"));
        }
        let sys_dir = Path::new(SYS_CLASS_NET).join(interface);
        let sysfs_matches = std::fs::read_to_string(sys_dir.join("ifindex"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(|idx| idx == kernel_ifindex);
        if sysfs_matches {
            return validate_interface_in(Path::new(SYS_CLASS_NET), interface);
        }
        // Inside an unmounted netns, check IFF_UP directly via ioctl(SIOCGIFFLAGS).
        #[cfg(target_os = "linux")]
        {
            let fd =
                unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
            if fd >= 0 {
                let mut ifr: libc::ifreq = unsafe { std::mem::zeroed() };
                for (i, b) in interface.bytes().enumerate().take(libc::IFNAMSIZ - 1) {
                    ifr.ifr_name[i] = b as libc::c_char;
                }
                let rc = unsafe { libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &mut ifr) };
                unsafe { libc::close(fd) };
                if rc == 0 {
                    let flags = unsafe { ifr.ifr_ifru.ifru_flags } as i32;
                    if (flags & libc::IFF_UP) == 0 {
                        return Err(format!("interface '{interface}' is down (IFF_UP not set)"));
                    }
                    if (flags & libc::IFF_RUNNING) == 0 {
                        return Err(format!(
                            "interface '{interface}' has no carrier (disconnected)"
                        ));
                    }
                }
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        validate_interface_in(Path::new(SYS_CLASS_NET), interface)
    }
}

/// Open a blocking TCP connection (IPv4 or IPv6), strictly bound via `SO_BINDTODEVICE`
/// when `interface` is `Some`. Never falls back to an unbound socket.
pub fn connect_bound_tcp(
    addr: &SocketAddr,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> std::io::Result<TcpStream> {
    if let Some(iface) = interface {
        validate_interface(iface)
            .map_err(|msg| std::io::Error::new(std::io::ErrorKind::NotFound, msg))?;
    }

    #[cfg(unix)]
    {
        connect_bound_tcp_unix(addr, interface, timeout_dur)
    }
    #[cfg(not(unix))]
    {
        if interface.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "interface binding is only supported on Unix/Linux",
            ));
        }
        let stream = TcpStream::connect_timeout(addr, timeout_dur)?;
        let _ = stream.set_read_timeout(Some(timeout_dur));
        let _ = stream.set_write_timeout(Some(timeout_dur));
        Ok(stream)
    }
}

#[cfg(unix)]
fn connect_bound_tcp_unix(
    addr: &SocketAddr,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> std::io::Result<TcpStream> {
    use std::ffi::CString;
    use std::os::unix::io::FromRawFd;

    let domain = match addr {
        SocketAddr::V4(_) => libc::AF_INET,
        SocketAddr::V6(_) => libc::AF_INET6,
    };
    let fd = unsafe {
        libc::socket(
            domain,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }

    // RAII guard ensures fd is closed on any early error return.
    struct FdGuard(libc::c_int);
    impl Drop for FdGuard {
        fn drop(&mut self) {
            if self.0 >= 0 {
                unsafe {
                    libc::close(self.0);
                }
            }
        }
    }
    let mut guard = FdGuard(fd);

    if let Some(iface) = interface {
        let c_iface = CString::new(iface)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid iface"))?;
        #[cfg(target_os = "linux")]
        {
            let rc = unsafe {
                libc::setsockopt(
                    guard.0,
                    libc::SOL_SOCKET,
                    libc::SO_BINDTODEVICE,
                    c_iface.as_ptr() as *const libc::c_void,
                    c_iface.as_bytes_with_nul().len() as libc::socklen_t,
                )
            };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                return Err(std::io::Error::new(
                    err.kind(),
                    format!("cannot bind probe socket to '{iface}': {err}"),
                ));
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = c_iface;
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "SO_BINDTODEVICE requires Linux",
            ));
        }
    }

    let rc = match addr {
        SocketAddr::V4(v4) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: v4.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(v4.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            unsafe {
                libc::connect(
                    guard.0,
                    &sin as *const libc::sockaddr_in as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                )
            }
        }
        SocketAddr::V6(v6) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: v6.port().to_be(),
                sin6_flowinfo: v6.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: v6.ip().octets(),
                },
                sin6_scope_id: v6.scope_id(),
            };
            unsafe {
                libc::connect(
                    guard.0,
                    &sin6 as *const libc::sockaddr_in6 as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                )
            }
        }
    };

    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(err);
        }
        let timeout_ms = timeout_dur.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: guard.0,
            events: libc::POLLOUT,
            revents: 0,
        };
        let poll_rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if poll_rc == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connect timeout",
            ));
        }
        if poll_rc < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut so_err: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        let gso = unsafe {
            libc::getsockopt(
                guard.0,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                &mut so_err as *mut libc::c_int as *mut libc::c_void,
                &mut len,
            )
        };
        if gso != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if so_err != 0 {
            return Err(std::io::Error::from_raw_os_error(so_err));
        }
    }

    // Restore blocking mode so standard read/write timeouts behave cleanly.
    let flags = unsafe { libc::fcntl(guard.0, libc::F_GETFL, 0) };
    if flags >= 0 {
        unsafe {
            libc::fcntl(guard.0, libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
    }

    let raw_fd = guard.0;
    guard.0 = -1;
    let stream = unsafe { TcpStream::from_raw_fd(raw_fd) };
    let _ = stream.set_read_timeout(Some(timeout_dur));
    let _ = stream.set_write_timeout(Some(timeout_dur));
    Ok(stream)
}

/// Mockable reachability probe.
pub trait ReachabilityProbe: Send + Sync {
    /// Probe host:port; returns (state, latency_ms).
    fn probe_sync(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)>;

    /// Interface-bound probe; implementations talking to real sockets MUST bind strictly.
    fn probe_on_interface_sync(
        &self,
        host: &str,
        port: u16,
        _interface: Option<&str>,
        timeout: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        self.probe_sync(host, port, timeout)
    }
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

/// Real TCP connect probe (strictly binds via `SO_BINDTODEVICE` when `interface` is given).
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

    /// Async TCP connect with timeout (unbound unless calling `probe_on_interface_sync`).
    pub async fn probe_async(
        &self,
        host: &str,
        port: u16,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        self.probe_on_interface_async(host, port, None, timeout_dur)
            .await
    }

    /// Async interface-bound TCP connect via `spawn_blocking`.
    pub async fn probe_on_interface_async(
        &self,
        host: &str,
        port: u16,
        interface: Option<&str>,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        let host = host.to_string();
        let iface = interface.map(str::to_string);
        tokio::task::spawn_blocking(move || {
            probe_tcp_blocking(&host, port, iface.as_deref(), timeout_dur)
        })
        .await
        .map_err(|e| MonitorError::Probe(e.to_string()))?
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

fn probe_tcp_blocking(
    host: &str,
    port: u16,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> Result<(ReachabilityState, Option<f64>)> {
    if let Some(iface) = interface {
        if validate_interface(iface).is_err() {
            return Ok((ReachabilityState::NoRoute, None));
        }
    }
    let addrs = match (host, port).to_socket_addrs() {
        Ok(iter) => iter.collect::<Vec<_>>(),
        Err(_) => return Ok((ReachabilityState::DnsFailure, None)),
    };
    let Some(addr) = addrs.first() else {
        return Ok((ReachabilityState::DnsFailure, None));
    };
    let start = std::time::Instant::now();
    match connect_bound_tcp(addr, interface, timeout_dur) {
        Ok(_stream) => {
            let latency = start.elapsed().as_secs_f64() * 1000.0;
            Ok((ReachabilityState::Ok, Some(latency)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            Ok((ReachabilityState::Timeout, None))
        }
        Err(_) => Ok((ReachabilityState::NoRoute, None)),
    }
}

impl ReachabilityProbe for TcpProbe {
    fn probe_sync(
        &self,
        host: &str,
        port: u16,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        probe_tcp_blocking(host, port, None, timeout_dur)
    }

    fn probe_on_interface_sync(
        &self,
        host: &str,
        port: u16,
        interface: Option<&str>,
        timeout_dur: Duration,
    ) -> Result<(ReachabilityState, Option<f64>)> {
        probe_tcp_blocking(host, port, interface, timeout_dur)
    }
}

/// Parse `host:port` (supports bracketed IPv6 like `[::1]:443`); defaults port to 443.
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

/// Parse an `http://` URL into `(host, port, path, host_header)` supporting IPv4, hostnames, and IPv6 literals.
fn parse_http_url(url: &str) -> Option<(String, u16, String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host_port, path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    if let Some(after_bracket) = host_port.strip_prefix('[') {
        let (host, tail) = after_bracket.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else if tail.is_empty() {
            80
        } else {
            return None;
        };
        return Some((host.to_string(), port, path, format!("[{host}]:{port}")));
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (host_port.to_string(), 80),
    };
    if host.is_empty() {
        return None;
    }
    let host_header = format!("{host}:{port}");
    Some((host, port, path, host_header))
}

fn fail_sample(reachability: ReachabilityState, notes: impl Into<String>) -> CapacitySample {
    CapacitySample {
        download_mbps: None,
        wall_mbps: None,
        setup_ms: None,
        latency_ms: None,
        bytes_consumed: 0,
        reachability,
        notes: notes.into(),
    }
}

/// Capped HTTP/1.1 payload-timed download sample.
///
/// When `interface` is `Some`, validates the interface and binds strictly via
/// `SO_BINDTODEVICE` (`http://`) or `curl --interface if!<iface>` (`https://`).
/// Never falls back to an unrelated route.
pub fn sample_http_download(
    url: &str,
    max_bytes: u64,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> CapacitySample {
    if let Some(iface) = interface {
        if let Err(reason) = validate_interface(iface) {
            return fail_sample(ReachabilityState::NoRoute, reason);
        }
    }
    let cap = max_bytes.max(16_384);
    if url.starts_with("http://") {
        sample_http_plain(url, cap, interface, timeout_dur)
    } else if url.starts_with("https://") {
        sample_https_via_curl(url, cap, interface, timeout_dur)
    } else {
        fail_sample(
            ReachabilityState::Unknown,
            "unsupported probe URL scheme (only http/https allowed)",
        )
    }
}

fn sample_http_plain(
    url: &str,
    max_bytes: u64,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> CapacitySample {
    use std::io::{Read, Write};

    let Some((host, port, path, host_header)) = parse_http_url(url) else {
        return fail_sample(ReachabilityState::Unknown, "invalid http probe URL");
    };
    let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() else {
        return fail_sample(ReachabilityState::DnsFailure, "DNS resolution failed");
    };
    let Some(addr) = addrs.next() else {
        return fail_sample(ReachabilityState::DnsFailure, "no resolved address");
    };
    let start = std::time::Instant::now();
    let mut stream = match connect_bound_tcp(&addr, interface, timeout_dur) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return fail_sample(ReachabilityState::Timeout, format!("connect timeout: {e}"))
        }
        Err(e) => return fail_sample(ReachabilityState::NoRoute, e.to_string()),
    };
    let latency_ms = start.elapsed().as_secs_f64() * 1000.0;
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: SmartLink/0.2\r\nRange: bytes=0-{}\r\nConnection: close\r\n\r\n",
        max_bytes.saturating_sub(1)
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return CapacitySample {
            latency_ms: Some(latency_ms),
            ..fail_sample(ReachabilityState::NoRoute, "write failed")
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
                                latency_ms: Some(latency_ms),
                                ..fail_sample(
                                    ReachabilityState::CaptivePortal,
                                    "redirect received during capacity probe; not followed",
                                )
                            };
                        }
                        if !matches!(status_code, Some(200 | 206)) {
                            return CapacitySample {
                                latency_ms: Some(latency_ms),
                                ..fail_sample(
                                    ReachabilityState::Unknown,
                                    format!("unexpected HTTP status {status_code:?}"),
                                )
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
            latency_ms: Some(latency_ms),
            ..fail_sample(ReachabilityState::Timeout, "empty HTTP capacity response")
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
    let bound_note = match interface {
        Some(i) => format!("bound={i}"),
        None => "unbound".into(),
    };
    CapacitySample {
        download_mbps: Some(round3(payload_mbps)),
        wall_mbps: Some(round3(wall_mbps)),
        setup_ms: setup_ms.map(|v| (v * 10.0).round() / 10.0),
        latency_ms: Some((latency_ms * 10.0).round() / 10.0),
        bytes_consumed: consumed,
        reachability: ReachabilityState::Ok,
        notes: format!(
            "payload-timed HTTP sample ({bound_note}) capped at {max_bytes} bytes; wall={wall_mbps:.2} Mbps"
        ),
    }
}

fn sample_https_via_curl(
    url: &str,
    max_bytes: u64,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> CapacitySample {
    let range = format!("0-{}", max_bytes.saturating_sub(1));
    let max_time = timeout_dur.as_secs().max(2).to_string();
    let mut cmd = std::process::Command::new("curl");
    cmd.args([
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
    ]);
    if let Some(iface) = interface {
        // `if!` forces strict SO_BINDTODEVICE in curl (no silent fallback to source IP/default route).
        cmd.arg("--interface").arg(format!("if!{iface}"));
    }
    cmd.arg(url);
    let Ok(output) = cmd.output() else {
        return fail_sample(
            ReachabilityState::Unknown,
            "curl unavailable for HTTPS capacity sample",
        );
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let state = match output.status.code() {
            Some(28) => ReachabilityState::Timeout,
            Some(6) => ReachabilityState::DnsFailure,
            _ => ReachabilityState::NoRoute,
        };
        return fail_sample(
            state,
            if stderr.is_empty() {
                format!("curl failed with status {}", output.status)
            } else {
                stderr
            },
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() < 5 {
        return fail_sample(ReachabilityState::Timeout, "HTTPS capacity sample failed");
    }
    let code: u16 = parts[0].parse().unwrap_or(0);
    if matches!(code, 301 | 302 | 303 | 307 | 308) {
        return fail_sample(
            ReachabilityState::CaptivePortal,
            "redirect received during HTTPS probe; not followed",
        );
    }
    if !matches!(code, 200 | 206) {
        return fail_sample(
            ReachabilityState::Unknown,
            format!("unexpected HTTPS status {code}"),
        );
    }
    let bytes: u64 = parts[1].parse().unwrap_or(0);
    let t_conn: f64 = parts[2].parse().unwrap_or(0.0);
    let t_ttfb: f64 = parts[3].parse().unwrap_or(0.0);
    let t_total: f64 = parts[4].parse().unwrap_or(0.0);
    if bytes == 0 || t_total <= 0.0 {
        return fail_sample(ReachabilityState::Timeout, "empty HTTPS capacity response");
    }
    let wall_mbps = (bytes as f64 * 8.0) / t_total.max(1e-6) / 1_000_000.0;
    let payload_secs = (t_total - t_ttfb).max(1e-4);
    let payload_mbps = (bytes as f64 * 8.0) / payload_secs / 1_000_000.0;
    let round3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let bound_note = match interface {
        Some(i) => format!("bound={i}"),
        None => "unbound".into(),
    };
    CapacitySample {
        download_mbps: Some(round3(payload_mbps)),
        wall_mbps: Some(round3(wall_mbps)),
        setup_ms: Some((t_ttfb * 10000.0).round() / 10.0),
        latency_ms: Some((t_conn * 10000.0).round() / 10.0),
        bytes_consumed: bytes,
        reachability: ReachabilityState::Ok,
        notes: format!(
            "payload-timed HTTPS sample via curl ({bound_note}) capped at {max_bytes} bytes; wall={wall_mbps:.2} Mbps"
        ),
    }
}

/// Adaptive capacity sampler: takes a first sample capped at `max_bytes`. If the
/// result lands near the decision thresholds and the link is unlimited, takes one
/// conservative confirmation sample capped at `confirm_bytes`.
#[allow(clippy::too_many_arguments)]
pub fn adaptive_capacity_sample(
    url: &str,
    max_bytes: u64,
    confirm_bytes: u64,
    interface: Option<&str>,
    limited: bool,
    min_mbps: f64,
    recovery_mbps: f64,
    timeout_dur: Duration,
) -> CapacitySample {
    let mut first = sample_http_download(url, max_bytes, interface, timeout_dur);
    if limited || !needs_confirmation_sample(first.download_mbps, min_mbps, recovery_mbps) {
        first.notes.push_str("; adaptive: single sample");
        return first;
    }
    let second = sample_http_download(url, confirm_bytes, interface, timeout_dur);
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
/// When `interface` is `Some`, binds strictly via `SO_BINDTODEVICE`.
pub fn check_captive_portal_http(
    url: &str,
    interface: Option<&str>,
    timeout_dur: Duration,
) -> ReachabilityState {
    use std::io::{Read, Write};

    if let Some(iface) = interface {
        if validate_interface(iface).is_err() {
            return ReachabilityState::NoRoute;
        }
    }
    let Some((host, port, path, host_header)) = parse_http_url(url) else {
        return ReachabilityState::Unknown;
    };
    let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() else {
        return ReachabilityState::DnsFailure;
    };
    let Some(addr) = addrs.next() else {
        return ReachabilityState::DnsFailure;
    };
    let mut stream = match connect_bound_tcp(&addr, interface, timeout_dur) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return ReachabilityState::Timeout,
        Err(_) => return ReachabilityState::NoRoute,
    };
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: SmartLink/0.2\r\nConnection: close\r\n\r\n"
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
            check_captive_portal_http("file:///etc/passwd", None, Duration::from_secs(1)),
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
            check_captive_portal_http(&url, None, Duration::from_secs(2)),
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

        let bad = sample_http_download("file:///etc/passwd", 32_768, None, Duration::from_secs(1));
        assert_eq!(bad.reachability, ReachabilityState::Unknown);
        assert_eq!(bad.bytes_consumed, 0);
    }

    #[test]
    fn nonexistent_interface_fails_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://127.0.0.1:{}/__down", addr.port());
        let cap_url = format!("http://127.0.0.1:{}/generate_204", addr.port());

        let sample =
            sample_http_download(&url, 32_768, Some("nonexistent0"), Duration::from_secs(1));
        assert_eq!(sample.reachability, ReachabilityState::NoRoute);
        assert_eq!(sample.download_mbps, None);
        assert_eq!(sample.bytes_consumed, 0);
        assert!(sample.notes.contains("does not exist"));

        assert_eq!(
            check_captive_portal_http(&cap_url, Some("nonexistent0"), Duration::from_secs(1)),
            ReachabilityState::NoRoute
        );
        let probe = TcpProbe::default()
            .probe_on_interface_sync(
                "127.0.0.1",
                addr.port(),
                Some("nonexistent0"),
                Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(probe.0, ReachabilityState::NoRoute);
        assert_eq!(probe.1, None);
        assert!(!is_valid_ifname("../etc"));
        assert!(!is_valid_ifname(""));
        assert!(!is_valid_ifname("this_ifname_is_too_long"));
    }

    #[test]
    fn parses_ipv6_http_urls() {
        let (host, port, path, hdr) = parse_http_url("http://[fd00:1::1]:8080/__down?x=1").unwrap();
        assert_eq!(host, "fd00:1::1");
        assert_eq!(port, 8080);
        assert_eq!(path, "/__down?x=1");
        assert_eq!(hdr, "[fd00:1::1]:8080");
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
        let res = sample_http_download(&url, 32_768, None, Duration::from_secs(2));
        assert_eq!(res.reachability, ReachabilityState::Ok);
        assert_eq!(res.bytes_consumed, 32_768);
        assert!(res.download_mbps.unwrap_or(0.0) > 0.0);
        handle.join().unwrap();
    }
}

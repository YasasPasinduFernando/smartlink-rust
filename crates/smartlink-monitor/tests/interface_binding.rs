//! Isolated Linux network-namespace regression tests for strict SO_BINDTODEVICE binding.
//!
//! Bug reported by Yash Parmar against Python v0.4.2-beta.1; audited and fixed in Rust too.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use smartlink_core::ReachabilityState;
use smartlink_monitor::{
    check_captive_portal_http, sample_http_download, validate_interface_in, ReachabilityProbe,
    TcpProbe,
};

#[test]
fn validate_interface_rejects_missing_down_and_no_carrier() {
    let dir = std::env::temp_dir().join(format!("smartlink-sysnet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    assert!(validate_interface_in(&dir, "nonexistent0")
        .unwrap_err()
        .contains("does not exist"));

    let down = dir.join("wlan0");
    std::fs::create_dir_all(&down).unwrap();
    std::fs::write(down.join("flags"), "0x1002\n").unwrap();
    std::fs::write(down.join("operstate"), "down\n").unwrap();
    assert!(validate_interface_in(&dir, "wlan0").is_err());

    let nocarr = dir.join("eth0");
    std::fs::create_dir_all(&nocarr).unwrap();
    std::fs::write(nocarr.join("flags"), "0x1003\n").unwrap();
    std::fs::write(nocarr.join("operstate"), "up\n").unwrap();
    std::fs::write(nocarr.join("carrier"), "0\n").unwrap();
    assert!(validate_interface_in(&dir, "eth0")
        .unwrap_err()
        .contains("no carrier"));

    let up = dir.join("usb0");
    std::fs::create_dir_all(&up).unwrap();
    std::fs::write(up.join("flags"), "0x1003\n").unwrap();
    std::fs::write(up.join("operstate"), "up\n").unwrap();
    std::fs::write(up.join("carrier"), "1\n").unwrap();
    assert!(validate_interface_in(&dir, "usb0").is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bound_ipv4_and_ipv6_loopback_and_redirect_rejection() {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut s, _)) = listener.accept() {
                let mut req = [0u8; 512];
                let _ = s.read(&mut req);
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let text = String::from_utf8_lossy(&req);
                if text.starts_with("GET /redirect ") {
                    let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://login/\r\n\r\n");
                } else {
                    let body = vec![b'z'; 160_000];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(&body);
                }
            }
        }
    });

    // Strict bound download on lo succeeds and caps at exact 128,000 bytes
    let ok = sample_http_download(
        &format!("http://127.0.0.1:{port}/__down"),
        128_000,
        Some("lo"),
        Duration::from_secs(2),
    );
    assert_eq!(ok.reachability, ReachabilityState::Ok);
    assert_eq!(ok.bytes_consumed, 128_000);
    assert!(ok.download_mbps.unwrap_or(0.0) > 0.0);

    // Redirect is rejected as CaptivePortal with 0 bytes consumed
    let redir = sample_http_download(
        &format!("http://127.0.0.1:{port}/redirect"),
        128_000,
        Some("lo"),
        Duration::from_secs(2),
    );
    assert_eq!(redir.reachability, ReachabilityState::CaptivePortal);
    assert_eq!(redir.download_mbps, None);
    assert_eq!(redir.bytes_consumed, 0);

    // Nonexistent interface never hits the server
    let before = hits.load(Ordering::SeqCst);
    let bad = sample_http_download(
        &format!("http://127.0.0.1:{port}/__down"),
        128_000,
        Some("nonexistent0"),
        Duration::from_secs(1),
    );
    assert_eq!(bad.reachability, ReachabilityState::NoRoute);
    assert_eq!(bad.bytes_consumed, 0);
    assert_eq!(hits.load(Ordering::SeqCst), before);

    // Also verify strict SO_BINDTODEVICE over IPv6 loopback when available
    if let Ok(v6_listener) = TcpListener::bind("[::1]:0") {
        let v6_port = v6_listener.local_addr().unwrap().port();
        let v6_handle = std::thread::spawn(move || {
            if let Ok((mut s, _)) = v6_listener.accept() {
                let mut req = [0u8; 512];
                let _ = s.read(&mut req);
                let body = vec![b'v'; 160_000];
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        let ok_v6 = sample_http_download(
            &format!("http://[::1]:{v6_port}/__down"),
            128_000,
            Some("lo"),
            Duration::from_secs(2),
        );
        assert_eq!(ok_v6.reachability, ReachabilityState::Ok);
        assert_eq!(ok_v6.bytes_consumed, 128_000);
        assert!(ok_v6.download_mbps.unwrap_or(0.0) > 0.0);
        v6_handle.join().unwrap();
    }

    handle.join().unwrap();
}

#[test]
fn isolated_netns_zero_cross_interface_leak_if_supported() {
    let ok = Command::new("unshare")
        .args(["-r", "-n", "true"])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("skipping netns test: unshare -r -n unavailable");
        return;
    }

    // Re-exec only this inner check inside an isolated network namespace when env flag isn't set.
    if std::env::var("SMARTLINK_IN_NETNS").as_deref() != Ok("1") {
        let exe = std::env::current_exe().unwrap();
        let status = Command::new("unshare")
            .args(["-r", "-n", "bash", "-c"])
            .arg(format!(
                "set -euo pipefail; \
                 ip link set lo up; \
                 ip link add hotspot0 type veth peer name hotspot_peer; \
                 ip addr add 198.51.100.1/24 dev hotspot0; \
                 ip link set hotspot0 up; ip link set hotspot_peer up; \
                 ip link add wifi_standby0 type dummy; ip link set wifi_standby0 up; \
                 ip link add wifi_down0 type dummy; \
                 SMARTLINK_IN_NETNS=1 \"{}\" --exact isolated_netns_zero_cross_interface_leak_if_supported --nocapture",
                exe.display()
            ))
            .status()
            .unwrap();
        assert!(status.success(), "netns inner check failed");
        return;
    }

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);
    let listener = TcpListener::bind("198.51.100.1:18090").unwrap();
    let _srv = std::thread::spawn(move || {
        while let Ok((mut s, _)) = listener.accept() {
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let body = vec![b'a'; 160_000];
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(hdr.as_bytes());
            let _ = s.write_all(&body);
        }
    });

    for bad_iface in ["nonexistent0", "wifi_standby0", "wifi_down0"] {
        let r = sample_http_download(
            "http://198.51.100.1:18090/__down",
            128_000,
            Some(bad_iface),
            Duration::from_millis(1200),
        );
        assert!(
            matches!(
                r.reachability,
                ReachabilityState::NoRoute | ReachabilityState::Timeout
            ),
            "bad_iface={bad_iface} got {:?}",
            r
        );
        assert_eq!(r.download_mbps, None, "bad_iface={bad_iface}");
        assert_eq!(r.bytes_consumed, 0, "bad_iface={bad_iface}");

        let c = check_captive_portal_http(
            "http://198.51.100.1:18090/generate_204",
            Some(bad_iface),
            Duration::from_millis(1200),
        );
        assert!(
            matches!(c, ReachabilityState::NoRoute | ReachabilityState::Timeout),
            "captive bad_iface={bad_iface} got {c:?}"
        );

        let p = TcpProbe::default()
            .probe_on_interface_sync(
                "198.51.100.1",
                18090,
                Some(bad_iface),
                Duration::from_millis(1200),
            )
            .unwrap();
        assert!(
            matches!(p.0, ReachabilityState::NoRoute | ReachabilityState::Timeout),
            "tcp bad_iface={bad_iface} got {p:?}"
        );
        assert_eq!(p.1, None);
        println!(
            "AFTER rust iface={bad_iface}: download=(mbps={:?}, bytes={}, reach={:?}), captive={c:?}, tcp={p:?}",
            r.download_mbps, r.bytes_consumed, r.reachability
        );
    }

    let final_hits = hits.load(Ordering::SeqCst);
    println!("AFTER rust hotspot server hits: {final_hits}");
    assert_eq!(
        final_hits, 0,
        "standby/nonexistent interface leaked requests to hotspot0!"
    );

    // HTTPS curl strict binding check (`if!nonexistent0` must fail closed)
    let https_bad = sample_http_download(
        "https://198.51.100.1:18090/__down",
        128_000,
        Some("nonexistent0"),
        Duration::from_secs(2),
    );
    assert_eq!(https_bad.reachability, ReachabilityState::NoRoute);
    assert_eq!(https_bad.bytes_consumed, 0);
}

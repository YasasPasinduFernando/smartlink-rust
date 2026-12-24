//! Read-only route, VPN, and standby-leak inspection.
//!
//! SmartLink never rewrites firewall rules or VPN routes.

use std::process::Command;

/// Parsed IPv4 or IPv6 default route entry from `ip route show default`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultRoute {
    pub family: &'static str,
    pub interface: String,
    pub gateway: Option<String>,
    pub metric: Option<u32>,
}

/// Result of a read-only standby limited-interface leak check.
#[derive(Debug, Clone, Default)]
pub struct StandbyLeakReport {
    pub vpn_interfaces: Vec<String>,
    pub vpn_owns_default: bool,
    pub leak_risk_ipv4: bool,
    pub leak_risk_ipv6: bool,
    pub detail: String,
}

fn run_ip(args: &[&str]) -> String {
    Command::new("ip")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Parse default route entries from `ip -4/-6 route show default` output.
pub fn parse_default_routes(output: &str, family: &'static str) -> Vec<DefaultRoute> {
    let mut routes = Vec::new();
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        if tokens.next() != Some("default") {
            continue;
        }
        let mut iface = None;
        let mut gateway = None;
        let mut metric = None;
        while let Some(tok) = tokens.next() {
            match tok {
                "dev" => iface = tokens.next().map(String::from),
                "via" => gateway = tokens.next().map(String::from),
                "metric" => metric = tokens.next().and_then(|v| v.parse::<u32>().ok()),
                _ => {}
            }
        }
        if let Some(interface) = iface {
            routes.push(DefaultRoute {
                family,
                interface,
                gateway,
                metric,
            });
        }
    }
    routes
}

/// Parse VPN/tunnel interface names from `ip -br link show` output.
pub fn parse_vpn_interfaces(link_output: &str) -> Vec<String> {
    const PREFIXES: &[&str] = &["tun", "tap", "wg", "proton", "nordlynx", "ppp"];
    let mut found = Vec::new();
    for line in link_output.lines() {
        let Some(name) = line.split_whitespace().next() else {
            continue;
        };
        let base = name.split('@').next().unwrap_or(name);
        if PREFIXES.iter().any(|p| base.starts_with(p)) || matches!(base, "utun" | "ipsec0") {
            found.push(base.to_string());
        }
    }
    found
}

/// Return True if a VPN/tunnel interface owns an IPv4 or IPv6 default route.
pub fn vpn_owns_default_from(v4: &[DefaultRoute], v6: &[DefaultRoute], vpn: &[String]) -> bool {
    if vpn.is_empty() {
        return false;
    }
    v4.iter().chain(v6.iter()).any(|r| {
        vpn.iter()
            .any(|v| r.interface == *v || r.interface.starts_with(v))
    })
}

fn has_standby_leak(
    routes: &[DefaultRoute],
    preferred_iface: Option<&str>,
    limited_iface: &str,
) -> bool {
    routes
        .iter()
        .filter(|r| r.interface == limited_iface)
        .any(|lim| match preferred_iface {
            None => true,
            Some(pref_name) => match routes.iter().find(|r| r.interface == pref_name) {
                None => true,
                Some(pref) => lim.metric.unwrap_or(0) <= pref.metric.unwrap_or(0),
            },
        })
}

/// Perform a read-only check for active VPN default routes and standby limited leaks.
pub fn inspect_standby_leak(
    preferred_iface: Option<&str>,
    limited_iface: Option<&str>,
) -> StandbyLeakReport {
    let v4 = parse_default_routes(&run_ip(&["-4", "route", "show", "default"]), "ipv4");
    let v6 = parse_default_routes(&run_ip(&["-6", "route", "show", "default"]), "ipv6");
    let vpn_interfaces = parse_vpn_interfaces(&run_ip(&["-br", "link", "show"]));
    let vpn_owns_default = vpn_owns_default_from(&v4, &v6, &vpn_interfaces);

    let (leak_risk_ipv4, leak_risk_ipv6) = match limited_iface {
        Some(lim) => (
            has_standby_leak(&v4, preferred_iface, lim),
            has_standby_leak(&v6, preferred_iface, lim),
        ),
        None => (false, false),
    };

    let detail = if vpn_owns_default {
        "VPN/tunnel owns a default route; SmartLink will not alter VPN routing.".into()
    } else if leak_risk_ipv4 || leak_risk_ipv6 {
        "Standby limited interface holds an active default route with equal or lower metric.".into()
    } else if !vpn_interfaces.is_empty() {
        "VPN/tunnel interface present (not holding default route).".into()
    } else {
        "No VPN default route or standby limited leak detected.".into()
    };

    StandbyLeakReport {
        vpn_interfaces,
        vpn_owns_default,
        leak_risk_ipv4,
        leak_risk_ipv6,
        detail,
    }
}

/// Convenience read-only check for whether a VPN/tunnel currently owns the default route.
pub fn vpn_owns_default_route() -> bool {
    let vpn = parse_vpn_interfaces(&run_ip(&["-br", "link", "show"]));
    if vpn.is_empty() {
        return false;
    }
    let v4 = parse_default_routes(&run_ip(&["-4", "route", "show", "default"]), "ipv4");
    let v6 = parse_default_routes(&run_ip(&["-6", "route", "show", "default"]), "ipv6");
    vpn_owns_default_from(&v4, &v6, &vpn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v4_and_v6_default_routes() {
        let v4 = parse_default_routes(
            "default via 192.0.2.1 dev wlan0 proto dhcp metric 600\n\
             default via 198.51.100.1 dev usb0 proto dhcp metric 100\n",
            "ipv4",
        );
        assert_eq!(v4.len(), 2);
        assert_eq!(v4[0].interface, "wlan0");
        assert_eq!(v4[0].metric, Some(600));
        assert_eq!(v4[1].interface, "usb0");
        assert_eq!(v4[1].metric, Some(100));
        assert!(has_standby_leak(&v4, Some("wlan0"), "usb0"));
        assert!(!has_standby_leak(&v4, Some("usb0"), "wlan0"));
    }

    #[test]
    fn detects_vpn_default_route() {
        let links = "lo UNKNOWN\nwlan0 UP\nwg0 UNKNOWN\n";
        let vpn = parse_vpn_interfaces(links);
        assert_eq!(vpn, vec!["wg0"]);
        let v4 = parse_default_routes("default dev wg0 scope link\n", "ipv4");
        assert!(vpn_owns_default_from(&v4, &[], &vpn));
        let non_vpn = parse_default_routes("default via 192.0.2.1 dev wlan0 metric 600\n", "ipv4");
        assert!(!vpn_owns_default_from(&non_vpn, &[], &vpn));
    }
}

//! Private launch mode (relic code).
//!
//! Turned on at launch by `--private` or `RELIC_PRIVATE=1`. While it is on,
//! no MCP servers are loaded, network tools are not offered to the model, no
//! vendor endpoints are contacted, and only an OpenAI-compatible provider on
//! a loopback or private address may be used.
//!
//! The decision lives in the environment variable so that every process
//! started from this one (the shared server, swarm workers, reloads) sees the
//! same answer without any extra plumbing.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, Ordering};

/// Environment variable that turns private mode on (`1`, `true`, `yes`, `on`).
pub const PRIVATE_ENV: &str = "RELIC_PRIVATE";

/// Proxy that every non-private HTTP request is routed to while private mode
/// is on. Nothing listens on the discard port, so such requests fail fast.
pub const BLACKHOLE_PROXY: &str = "http://127.0.0.1:9";

/// Hosts and ranges that bypass the black-hole proxy.
pub const PRIVATE_NO_PROXY: &str = "localhost,.localhost,127.0.0.0/8,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,fc00::/7,fe80::/10";

static FORCED: AtomicBool = AtomicBool::new(false);

/// Error text used when a feature is refused because of private mode.
pub fn refusal(what: &str) -> String {
    format!("{what} is disabled in private mode (relic code was started with --private or RELIC_PRIVATE=1)")
}

fn flag_is_on(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Whether private mode is on for this process.
pub fn private_mode() -> bool {
    FORCED.load(Ordering::Relaxed)
        || std::env::var(PRIVATE_ENV)
            .map(|value| flag_is_on(&value))
            .unwrap_or(false)
}

/// Turn private mode on for this process and every child it starts.
///
/// Call once at startup, before any HTTP client is built. Besides recording
/// the flag, it points the standard proxy variables at a dead local port and
/// exempts loopback and private ranges, so any HTTP client that honors the
/// usual proxy variables cannot reach a public host. `extra_no_proxy_host`
/// is the provider host, added when it is a name rather than an address.
pub fn enable(extra_no_proxy_host: Option<&str>) {
    FORCED.store(true, Ordering::Relaxed);
    crate::env::set_var(PRIVATE_ENV, "1");
    // A socket named by the environment could be a normal daemon's. Private
    // sessions always use their own (see `default_socket_path`).
    crate::env::remove_var("JCODE_SOCKET");
    let mut no_proxy = PRIVATE_NO_PROXY.to_string();
    if let Some(host) = extra_no_proxy_host.map(str::trim).filter(|h| !h.is_empty()) {
        no_proxy.push(',');
        no_proxy.push_str(host);
    }
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        crate::env::set_var(key, BLACKHOLE_PROXY);
    }
    crate::env::set_var("NO_PROXY", &no_proxy);
    crate::env::set_var("no_proxy", &no_proxy);
}

/// Whether an IP address is loopback, private, unique-local or link-local.
pub fn ip_is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => ipv4_is_private(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return ipv4_is_private(v4);
            }
            ipv6_is_private(v6)
        }
    }
}

fn ipv4_is_private(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

fn ipv6_is_private(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    ip.is_loopback()
        // fc00::/7 unique local
        || (first & 0xfe00) == 0xfc00
        // fe80::/10 link local
        || (first & 0xffc0) == 0xfe80
}

/// Whether a host name or address literal is loopback or private.
///
/// Names other than `localhost` are resolved through the system resolver and
/// only count as private when every address they resolve to is private.
pub fn host_is_private(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return ip_is_private(ip);
    }
    let lower = host.to_ascii_lowercase();
    let lower = lower.trim_end_matches('.');
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    use std::net::ToSocketAddrs;
    match (lower, 0u16).to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<_> = addrs.collect();
            !addrs.is_empty() && addrs.iter().all(|addr| ip_is_private(addr.ip()))
        }
        Err(_) => false,
    }
}

/// The host part of an `http(s)://` URL, without brackets or port.
pub fn url_host(url: &str) -> Option<String> {
    let url = url.trim();
    // A backslash, a space or a control character is read differently by
    // different parsers, so a url with one is never trusted.
    if url
        .chars()
        .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // No user:password part: it is where a second host name hides.
    if authority.contains('@') {
        return None;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Whether a URL points at a loopback or private host.
pub fn url_is_private(url: &str) -> bool {
    url_host(url).is_some_and(|host| host_is_private(&host))
}

#[cfg(test)]
#[path = "private_mode_tests.rs"]
mod private_mode_tests;

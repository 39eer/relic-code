use super::*;

#[test]
fn flag_values() {
    for on in ["1", "true", "TRUE", " yes ", "on"] {
        assert!(flag_is_on(on), "{on:?} should turn private mode on");
    }
    for off in ["", "0", "false", "no", "off", "2"] {
        assert!(!flag_is_on(off), "{off:?} should not turn private mode on");
    }
}

#[test]
fn private_ipv4_ranges() {
    for ip in [
        "127.0.0.1",
        "127.5.6.7",
        "10.0.0.5",
        "172.16.0.1",
        "172.31.255.254",
        "192.168.0.10",
        "169.254.1.1",
    ] {
        assert!(host_is_private(ip), "{ip} should be private");
    }
    for ip in ["8.8.8.8", "172.32.0.1", "192.0.2.10", "1.1.1.1", "0.0.0.0"] {
        assert!(!host_is_private(ip), "{ip} should not be private");
    }
}

#[test]
fn private_ipv6_ranges() {
    for ip in ["::1", "[::1]", "fd00::5", "fc12::1", "fe80::1", "::ffff:10.0.0.5"] {
        assert!(host_is_private(ip), "{ip} should be private");
    }
    for ip in ["2001:db8::1", "2606:4700::1111", "::ffff:8.8.8.8"] {
        assert!(!host_is_private(ip), "{ip} should not be private");
    }
}

#[test]
fn localhost_names_are_private() {
    assert!(host_is_private("localhost"));
    assert!(host_is_private("LOCALHOST."));
    assert!(host_is_private("box.localhost"));
    assert!(!host_is_private(""));
}

#[test]
fn url_host_parsing() {
    assert_eq!(
        url_host("http://10.0.0.5:8080/v1").as_deref(),
        Some("10.0.0.5")
    );
    assert_eq!(url_host("https://[::1]:8443/v1").as_deref(), Some("::1"));
    assert_eq!(url_host("http://user:pw@localhost/v1"), None);
    assert_eq!(url_host("https://evil.example\\@127.0.0.1/v1"), None);
    assert_eq!(url_host("http://127.0.0.1 /v1"), None);
    assert_eq!(url_host("ftp://10.0.0.5/"), None);
    assert_eq!(url_host("not a url"), None);
}

#[test]
fn url_privacy() {
    assert!(url_is_private("http://127.0.0.1:8080/v1"));
    assert!(url_is_private("http://10.0.0.5:8080/v1"));
    assert!(url_is_private("http://[fd00::5]:8080/v1"));
    assert!(!url_is_private("http://192.0.2.10:8080/v1"));
    assert!(!url_is_private("https://8.8.8.8/v1"));
    assert!(!url_is_private(""));
}

#[test]
fn refusal_names_private_mode() {
    assert!(refusal("MCP").contains("private mode"));
}

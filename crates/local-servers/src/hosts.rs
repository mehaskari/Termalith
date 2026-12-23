//! Which `Host` names an HTTP share without a login answers to.
//!
//! A web page can point its own domain at 127.0.0.1 or a local address (DNS
//! rebinding) and then read, or with uploads on write, the share from the
//! visitor's browser. Such a request still carries the page's domain in
//! `Host`, so only names that public DNS cannot give to a stranger are
//! accepted: addresses, names without a dot, local-only domains (mDNS
//! `name.local`) and this computer's own search domains. Clients without a
//! `Host` header (HTTP/1.0 devices) are fine: browsers always send one.

use std::net::{Ipv4Addr, Ipv6Addr};

/// Top-level names that are not delegated in public DNS.
const LOCAL_DOMAINS: &[&str] = &["local", "localhost", "internal", "home.arpa", "lan"];

/// Whether `host` (a `Host` header) can only mean this computer's network.
pub(crate) fn is_local(host: &str) -> bool {
    is_local_in(host, search_domains)
}

fn is_local_in(host: &str, search: impl FnOnce() -> Vec<String>) -> bool {
    let host = host.trim();
    if let Some(v6) = host.strip_prefix('[') {
        // `[fe80::1]:8080`, possibly with a zone.
        return v6
            .split_once(']')
            .is_some_and(|(a, _)| a.split('%').next().unwrap_or(a).parse::<Ipv6Addr>().is_ok());
    }
    if host.parse::<Ipv6Addr>().is_ok() {
        return true;
    }
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.parse::<Ipv4Addr>().is_ok() || !name.contains('.') {
        return true;
    }
    let inside = |domain: &str| {
        let domain = domain.trim_matches('.').to_ascii_lowercase();
        !domain.is_empty()
            && name
                .strip_suffix(&domain)
                .is_some_and(|rest| rest.ends_with('.'))
    };
    LOCAL_DOMAINS.iter().any(|d| inside(d)) || search().iter().any(|d| inside(d))
}

/// The domains this computer completes short names with, so that
/// `pc.corp.example.com` works like `pc` does.
fn search_domains() -> Vec<String> {
    if cfg!(windows) {
        std::env::var("USERDNSDOMAIN").into_iter().collect()
    } else {
        parse_resolv_conf(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default())
    }
}

fn parse_resolv_conf(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            matches!(words.next(), Some("search" | "domain")).then_some(words)
        })
        .flatten()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_a_stranger_cannot_own() {
        let none = Vec::new;
        for ok in [
            "127.0.0.1",
            "10.0.0.5:8080",
            "[::1]:8080",
            "[fe80::1%25en0]:8080",
            "::1",
            "localhost:8080",
            "PC-01",
            "pc-01.local:8080",
            "pc-01.LOCAL.",
            "app.localhost",
            "host.docker.internal:80",
            "",
        ] {
            assert!(is_local_in(ok, none), "{ok:?}");
        }
        for bad in [
            "evil.example:8080",
            "127.0.0.1.evil.example",
            "local.evil.example",
            "evillocal.example",
            "notlocal.xlocal",
            "a.b.c:80",
            "[evil.example]:80",
            "127.0.0.1:80@evil.example",
        ] {
            assert!(!is_local_in(bad, none), "{bad:?}");
        }
    }

    #[test]
    fn the_search_domains_count_as_local() {
        let text = "# comment\nnameserver 10.0.0.1\nsearch corp.example.com lab.example\n";
        let corp = || parse_resolv_conf(text);
        assert_eq!(corp(), ["corp.example.com", "lab.example"]);
        assert!(is_local_in("pc.corp.example.com:8080", corp));
        assert!(is_local_in("sw.lab.example.", corp));
        assert!(!is_local_in("evilcorp.example.com", corp));
        assert!(!is_local_in("corp.example.com.evil.example", corp));
    }
}

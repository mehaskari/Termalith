//! This computer's network interfaces and addresses (Tools → This
//! computer), read from the operating system; nothing is sent.

use std::net::{IpAddr, Ipv4Addr};

use serde::Serialize;

/// One address of one interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetAddress {
    /// Interface name, e.g. `en0`, `eth0`, `Ethernet`.
    pub interface: String,
    pub address: String,
    /// Prefix length (`24` for 255.255.255.0).
    pub prefix: u8,
    pub ipv6: bool,
    pub loopback: bool,
    /// IPv6 link-local (`fe80::/10`) or IPv4 link-local (`169.254/16`).
    pub link_local: bool,
}

/// Number of leading one bits in a netmask.
fn prefix_of(mask: IpAddr) -> u8 {
    match mask {
        IpAddr::V4(m) => u32::from(m).leading_ones() as u8,
        IpAddr::V6(m) => u128::from(m).leading_ones() as u8,
    }
}

fn link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// Sorted for reading: real interfaces before loopback, IPv4 before IPv6,
/// then by interface name.
pub fn sort_addresses(list: &mut [NetAddress]) {
    list.sort_by(|a, b| {
        (a.loopback, a.ipv6, a.link_local, &a.interface, &a.address).cmp(&(
            b.loopback,
            b.ipv6,
            b.link_local,
            &b.interface,
            &b.address,
        ))
    });
}

/// Every address of every interface that is up.
pub fn local_addresses() -> Vec<NetAddress> {
    let mut out: Vec<NetAddress> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| {
            let ip = i.ip();
            let mask = match &i.addr {
                if_addrs::IfAddr::V4(a) => IpAddr::V4(a.netmask),
                if_addrs::IfAddr::V6(a) => IpAddr::V6(a.netmask),
            };
            NetAddress {
                address: ip.to_string(),
                prefix: prefix_of(mask),
                ipv6: ip.is_ipv6(),
                loopback: i.is_loopback(),
                link_local: link_local(ip),
                interface: i.name,
            }
        })
        .collect();
    sort_addresses(&mut out);
    out
}

/// The LAN scan's suggestion for `ip` with `prefix`: the interface's own
/// subnet when it is /22 to /30 (what the scan accepts), else the /24
/// around the address.
pub fn scan_subnet(ip: Ipv4Addr, prefix: u8) -> String {
    let prefix = if (22..=30).contains(&prefix) {
        prefix
    } else {
        24
    };
    let mask = u32::MAX << (32 - prefix);
    let network = Ipv4Addr::from(u32::from(ip) & mask);
    format!("{network}/{prefix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_from_netmasks() {
        assert_eq!(prefix_of(IpAddr::V4(Ipv4Addr::new(255, 255, 255, 0))), 24);
        assert_eq!(prefix_of(IpAddr::V4(Ipv4Addr::new(255, 255, 252, 0))), 22);
        assert_eq!(prefix_of(IpAddr::V4(Ipv4Addr::UNSPECIFIED)), 0);
        assert_eq!(prefix_of("ffff:ffff:ffff:ffff::".parse().unwrap()), 64);
    }

    #[test]
    fn scan_subnet_uses_the_real_prefix_when_it_fits() {
        let ip = Ipv4Addr::new(10, 1, 7, 42);
        assert_eq!(scan_subnet(ip, 22), "10.1.4.0/22");
        assert_eq!(scan_subnet(ip, 27), "10.1.7.32/27");
        assert_eq!(scan_subnet(ip, 16), "10.1.7.0/24", "too big: /24 around it");
        assert_eq!(scan_subnet(ip, 32), "10.1.7.0/24");
    }

    #[test]
    fn real_interfaces_come_first_and_loopback_last() {
        let a = |interface: &str, address: &str, ipv6, loopback| NetAddress {
            interface: interface.into(),
            address: address.into(),
            prefix: 24,
            ipv6,
            loopback,
            link_local: address.starts_with("fe80"),
        };
        let mut list = vec![
            a("lo0", "127.0.0.1", false, true),
            a("en0", "fe80::1", true, false),
            a("en0", "2001:db8::5", true, false),
            a("en0", "192.168.1.5", false, false),
        ];
        sort_addresses(&mut list);
        let order: Vec<&str> = list.iter().map(|x| x.address.as_str()).collect();
        assert_eq!(
            order,
            ["192.168.1.5", "2001:db8::5", "fe80::1", "127.0.0.1"]
        );
    }

    #[test]
    fn this_computer_has_at_least_loopback() {
        let list = local_addresses();
        assert!(list.iter().any(|a| a.loopback), "{list:?}");
    }
}

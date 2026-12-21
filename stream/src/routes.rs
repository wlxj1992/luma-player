//! Only the two public bootstrap names built into librqbit are resolved here.
//! No user-provided names, peer identities or torrent identifiers go to DoH.
use std::{
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};
use tokio::{net::lookup_host, time::timeout};
use windows_sys::Win32::{
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::AF_INET,
};

const ROOTS: [(&str, u16); 2] = [
    ("dht.libtorrent.org", 25401),
    ("dht.transmissionbt.com", 6881),
];

fn real(ip: Ipv4Addr) -> bool {
    // In addition to RFC 2544 addresses, some TUN clients hand out 28.x
    // placeholder records for unrelated names.
    ip.octets()[0] != 28 && crate::link::public(ip)
}

fn answers(data: &[u8]) -> Option<Vec<Ipv4Addr>> {
    let json: serde_json::Value = serde_json::from_slice(data).ok()?;
    if json["Status"].as_u64() != Some(0) {
        return None;
    }
    Some(
        json["Answer"]
            .as_array()?
            .iter()
            .filter(|a| a["type"].as_u64() == Some(1))
            .filter_map(|a| a["data"].as_str()?.parse::<Ipv4Addr>().ok())
            .filter(|&ip| real(ip))
            .take(6)
            .collect(),
    )
}

async fn https_lookup(host: &'static str) -> Option<Vec<Ipv4Addr>> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(3300))
        .build()
        .ok()?;
    let mut response = client
        .get(format!("https://dns.google/resolve?name={host}&type=A"))
        .header("accept", "application/dns-json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if data.len() + chunk.len() > 16384 {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    answers(&data)
}

async fn resolve((host, port): (&'static str, u16), direct: bool) -> Vec<String> {
    let mut roots = Vec::new();
    if let Ok(Ok(list)) = timeout(Duration::from_millis(1000), lookup_host((host, port))).await {
        for addr in list {
            match addr.ip() {
                IpAddr::V4(ip) if real(ip) => roots.push(addr.to_string()),
                IpAddr::V6(ip)
                    if !direct
                        && !ip.is_loopback()
                        && !ip.is_unspecified()
                        && !ip.is_unique_local()
                        && !ip.is_multicast()
                        && !ip.is_unicast_link_local()
                        && ip.to_ipv4_mapped().is_none() =>
                {
                    roots.push(addr.to_string())
                }
                _ => (),
            }
        }
    }
    if !roots.iter().any(|n| !n.starts_with('['))
        && let Some(ips) = https_lookup(host).await
    {
        roots.extend(ips.into_iter().map(|ip| format!("{ip}:{port}")));
    }
    if roots.is_empty() && !direct {
        // Keep the system resolver as a last resort if HTTPS is unavailable.
        roots.push(format!("{host}:{port}"));
    }
    roots.truncate(8);
    roots
}

pub async fn bootstrap(direct: bool) -> Vec<String> {
    let (mut a, b) = tokio::join!(resolve(ROOTS[0], direct), resolve(ROOTS[1], direct));
    a.extend(b);
    a.sort_unstable();
    a.dedup();
    a
}

pub fn physical_interface() -> Option<u32> {
    // The IP Helper table is allocated by Windows. Only consider live hardware
    // Ethernet/WLAN adapters with an actual IPv4 default route.
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetIpForwardTable2(AF_INET, &mut table) != 0 || table.is_null() {
            return None;
        }
        let entries =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let result = entries
            .iter()
            .filter(|r| {
                r.DestinationPrefix.PrefixLength == 0
                    && !r.Loopback
                    && r.InterfaceIndex != 0
                    && r.ValidLifetime > 0
            })
            .filter_map(|r| {
                let mut adapter = MIB_IF_ROW2 {
                    InterfaceIndex: r.InterfaceIndex,
                    ..Default::default()
                };
                if GetIfEntry2(&mut adapter) != 0
                    || adapter.OperStatus != IfOperStatusUp
                    || (adapter.InterfaceAndOperStatusFlags._bitfield & 1) == 0
                    || !matches!(adapter.Type, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
                {
                    return None;
                }
                let mut v4 = MIB_IPINTERFACE_ROW {
                    Family: AF_INET,
                    InterfaceIndex: r.InterfaceIndex,
                    ..Default::default()
                };
                if GetIpInterfaceEntry(&mut v4) != 0 {
                    return None;
                }
                Some((r.Metric.saturating_add(v4.Metric), r.InterfaceIndex))
            })
            .min()
            .map(|(_, index)| index);
        FreeMibTable(table.cast());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_bootstrap_records() {
        let raw = br#"{"Status":0,"Answer":[{"type":1,"data":"127.0.0.1"},{"type":1,"data":"28.0.2.8"},{"type":1,"data":"198.18.0.33"},{"type":5,"data":"4.3.2.1"},{"type":1,"data":"1.2.3.4"}]}"#;
        assert_eq!(answers(raw).unwrap(), [Ipv4Addr::new(1, 2, 3, 4)]);
        assert_eq!(answers(br#"{"Status":2,"Answer":[]}"#), None);
    }
}

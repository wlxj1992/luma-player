use librqbit_core::Id20;
use std::{net::Ipv4Addr, time::Duration};
use tokio::{
    net::lookup_host,
    task::JoinSet,
    time::{Instant, timeout_at},
};
use url::Url;

pub const MAX_INPUT: usize = 65_536;
pub const INVALID: &str = "请粘贴包含 BTIH 的有效磁力链接。";
const V2_ONLY: &str = "暂不支持仅含 BTMH 的链接，请使用包含 BTIH 的磁力链接。";

pub struct Link {
    hash: Id20,
    trackers: Vec<(String, u16)>,
}

// Never hand an unchecked magnet to a generic torrent/file/URL parser.
// Keep only one content id and public UDP tracker endpoints, dropping
// web seeds, display names, forced peers and potentially huge file ranges.
impl Link {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        let input = input.trim();
        if input.len() > MAX_INPUT
            || !input
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"))
        {
            return Err(INVALID);
        }
        let mut hash = None;
        let mut v2 = false;
        let mut trackers = Vec::new();
        let parsed = Url::parse(input).map_err(|_| INVALID)?;
        for (n, (key, value)) in parsed.query_pairs().enumerate() {
            if n >= 1024 {
                return Err(INVALID);
            }
            if key.eq_ignore_ascii_case("xt") {
                let value = value.to_ascii_uppercase();
                if let Some(h) = value.strip_prefix("URN:BTIH:") {
                    let id: Id20 = h.parse().map_err(|_| INVALID)?;
                    if hash.replace(id).is_some_and(|old| old != id) {
                        return Err(INVALID);
                    }
                } else if value.starts_with("URN:BTMH:1220") {
                    v2 = true;
                }
            } else if key.eq_ignore_ascii_case("tr")
                && trackers.len() < 12
                && let Some(t) = tracker(&value)
                && !trackers.contains(&t)
            {
                trackers.push(t);
            }
        }
        Ok(Self {
            hash: hash.ok_or(if v2 { V2_ONLY } else { INVALID })?,
            trackers,
        })
    }

    pub async fn resolve(self, direct: bool) -> String {
        let mut link = format!("magnet:?xt=urn:btih:{:?}", self.hash);
        let mut tasks = JoinSet::new();
        for (host, port) in self.trackers {
            tasks.spawn(async move {
                lookup_host((host, port)).await.ok()?.find_map(|addr| {
                    if let std::net::SocketAddr::V4(v4) = addr
                        && public(*v4.ip())
                        && (!direct || v4.ip().octets()[0] != 28)
                    {
                        Some(v4)
                    } else {
                        None
                    }
                })
            });
        }
        let deadline = Instant::now() + Duration::from_millis(1350);
        while let Ok(Some(result)) = timeout_at(deadline, tasks.join_next()).await {
            if let Ok(Some(addr)) = result {
                link.push_str(&format!("&tr=udp://{addr}/announce"));
            }
        }
        link
    }
}

fn tracker(s: &str) -> Option<(String, u16)> {
    if s.len() > 2048 {
        return None;
    }
    let url = Url::parse(s).ok()?;
    if url.scheme() != "udp"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let port = url.port()?;
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if port == 0
        || !host.contains('.')
        || host.len() > 253
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
        || [
            ".local",
            ".localhost",
            ".localdomain",
            ".internal",
            ".lan",
            ".onion",
        ]
        .iter()
        .any(|s| host.ends_with(s))
    {
        return None;
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>()
        && !public(ip)
    {
        return None;
    }
    Some((host, port))
}

pub(crate) fn public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_documentation()
        && !ip.is_link_local()
        && a != 0
        && a < 224
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 192 && b == 0 && c == 0)
        && !(a == 198 && (18..=19).contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sanitize() {
        let clean = "magnet:?xt=urn:btih:1111111111111111111111111111111111111111";
        let mixed = format!(
            "{clean}&xt=urn:btmh:1220{}&so=1-5000000000&tr=http://example.org&tr=udp://127.0.0.1:8&ws=http://localhost&x.pe=127.0.0.1:80",
            "a".repeat(64)
        );
        assert_eq!(Link::parse(&mixed).unwrap().resolve(false).await, clean);
        let fake = format!("{clean}&tr=udp://28.0.0.5:6881");
        assert_eq!(Link::parse(&fake).unwrap().resolve(true).await, clean);
        assert!(Link::parse("magnet:?xt=urn:btih:abcdefghijklmnopqrstuvwx234567ab").is_ok());
        assert!(Link::parse("https://example.org").is_err());
        assert!(Link::parse("magnet:?xt=urn:btih:bad").is_err());
        assert_eq!(
            Link::parse("magnet:?xt=urn:btmh:1220abc").err(),
            Some(V2_ONLY)
        );
        for url in [
            "ftp://example.org",
            "udp://localhost:1234",
            "http://10.0.0.3:89",
            "udp://192.168.0.1:4321",
            "udp://169.254.2.3:80",
        ] {
            assert!(tracker(url).is_none());
        }
        assert!(tracker("udp://tracker.example.org:6969/announce").is_some());
    }
}

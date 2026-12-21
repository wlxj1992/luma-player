//! Progress for a single lookup. Never put addresses, file names or hashes in diagnostics.
use crate::{NETWORK, emit};
use librqbit::Session;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

pub enum Phase<'a> {
    Init,
    Discover {
        session: &'a Session,
        has_tracker: bool,
    },
}

pub fn routes(session: &Session) -> usize {
    session.get_dht().map_or(0, |dht| dht.responsive_nodes())
}

// Routing entries describe the DHT network. Connection counters are cumulative
// transport events, not the live peer count reported by Bridge after "ready".
#[derive(Default)]
struct Counts {
    dht: usize,
    attempts: u64,
    connected: u64,
}

impl Counts {
    fn read(session: &Session) -> Self {
        let c = session.stats_snapshot().connections;
        let mut counts = Self {
            dht: routes(session),
            ..Self::default()
        };
        for transport in [c.tcp, c.utp, c.socks] {
            for family in [transport.v4, transport.v6] {
                counts.attempts += family.attempts;
                counts.connected += family.successes;
            }
        }
        counts
    }

    fn stage(&self, has_tracker: bool) -> (&'static str, &'static str) {
        if self.connected > 0 {
            ("metadata", "正在获取文件列表")
        } else if self.attempts > 0 {
            ("connect", "正在连接资源节点")
        } else if self.dht > 0 || has_tracker {
            ("search", "正在查找资源节点")
        } else {
            ("dht", "正在接入 DHT 网络")
        }
    }

    fn loading(&self, elapsed: u64, (stage, message): (&str, &str)) -> Value {
        json!({
            "state": "loading", "stage": stage, "message": message, "elapsed": elapsed,
            "dht": self.dht, "attempts": self.attempts, "connected": self.connected,
        })
    }

    fn timeout(&self, elapsed: u64, has_tracker: bool, saw_routes: bool) -> Option<&'static str> {
        // Stop early only if discovery has never had a usable path.
        if elapsed >= 30
            && !has_tracker
            && !saw_routes
            && self.dht == 0
            && self.attempts == 0
            && self.connected == 0
        {
            return Some("DHT 接入超时，请检查网络或代理是否支持 UDP。");
        }
        if elapsed < 90 {
            return None;
        }
        Some(if self.connected > 0 {
            "已连上资源节点，但获取文件列表超时。"
        } else if self.attempts > 0 {
            "已发现资源节点，建立 TCP 或 µTP 连接超时。"
        } else if self.dht == 0 && !saw_routes {
            "DHT 未响应，Tracker 也未提供可连接的节点。"
        } else {
            "资源查找超时，暂未找到可连接的资源节点。"
        })
    }
}

// Keep one pinned operation across heartbeats. Cancellation of run() drops
// both the operation and timer without leaving a lookup task behind.
pub async fn observe<T>(
    started: Instant,
    phase: Phase<'_>,
    work: impl Future<Output = anyhow::Result<T>>,
) -> Result<T, &'static str> {
    tokio::pin!(work);
    let period = Duration::from_secs(1);
    let mut ticks = interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut saw_routes = false;
    loop {
        let elapsed = started.elapsed().as_secs();
        match phase {
            Phase::Init => {
                if elapsed >= 10 {
                    return Err("初始化磁力网络超时，请检查网络和 DNS 设置。");
                }
                emit(Counts::default().loading(elapsed, ("init", "正在初始化磁力网络")))?;
            }
            Phase::Discover {
                session,
                has_tracker,
            } => {
                let counts = Counts::read(session);
                saw_routes |= counts.dht > 0;
                emit(counts.loading(elapsed, counts.stage(has_tracker)))?;
                if let Some(reason) = counts.timeout(elapsed, has_tracker, saw_routes) {
                    return Err(reason);
                }
            }
        }
        tokio::select! {
            biased;
            result = &mut work => return result.map_err(|_| NETWORK),
            _ = ticks.tick() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_timeout_requires_no_discovery_path() {
        let counts = Counts::default();
        assert_eq!(counts.stage(false).0, "dht");
        assert!(counts.timeout(29, false, false).is_none());
        assert!(counts.timeout(30, false, false).unwrap().contains("UDP"));
        assert!(counts.timeout(30, false, true).is_none());
        assert_eq!(counts.stage(true).0, "search");
        assert!(counts.timeout(89, true, false).is_none());
        assert!(counts.timeout(90, true, false).unwrap().contains("Tracker"));
    }

    #[test]
    fn distinguish_routing_connections_and_metadata() {
        let mut counts = Counts {
            dht: 24,
            ..Counts::default()
        };
        assert_eq!(counts.stage(false).0, "search");
        assert!(counts.timeout(89, false, true).is_none());
        assert!(counts.timeout(90, false, true).unwrap().contains("查找"));
        counts.dht = 0;
        counts.attempts = 5;
        assert_eq!(counts.stage(false).0, "connect");
        assert!(counts.timeout(30, false, false).is_none());
        assert!(counts.timeout(90, false, false).unwrap().contains("TCP"));
        counts.connected = 2;
        assert!(
            counts
                .timeout(90, false, false)
                .unwrap()
                .contains("文件列表")
        );
        let event = counts.loading(42, counts.stage(false));
        assert_eq!(event["state"], "loading");
        assert_eq!(event["stage"], "metadata");
        assert_eq!(event["elapsed"], 42);
        assert_eq!(event["dht"], 0);
        assert_eq!(event["attempts"], 5);
        assert_eq!(event["connected"], 2);
        assert!(event.get("peers").is_none());
    }
}

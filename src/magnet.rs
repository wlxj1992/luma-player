//! Session-only state. Retain a failed request in memory just until the
//! user retries it, cancels it, or opens another source.
use crate::{App, Dialog, Stream};
use serde_json::Value;
use std::{
    sync::mpsc::TryRecvError,
    thread,
    time::{Duration, Instant},
};

pub struct Transfer {
    pub uri: String,
    pub direct: bool,
    pub title: String,
    pub reason: String,
    pub dht: u64,
    pub attempts: u64,
    pub connections: u64,
    pub peers: u64,
    pub seeds: u64,
    pub received: u64,
    pub fetched: u64,
    pub rate: f64,
    pub elapsed: u64,
    pub listed: bool,
    pub started: bool,
    pub buffering: bool,
    begin: Instant,
    last_activity: Instant,
    buffering_since: Instant,
    last_message: Instant,
    pub selection: Option<usize>,
}

impl Transfer {
    fn new(uri: String, direct: bool, selection: Option<usize>) -> Self {
        let now = Instant::now();
        Self {
            uri,
            direct,
            title: "正在初始化磁力网络".into(),
            reason: String::new(),
            dht: 0,
            attempts: 0,
            connections: 0,
            peers: 0,
            seeds: 0,
            received: 0,
            fetched: 0,
            rate: 0.,
            elapsed: 0,
            listed: false,
            started: false,
            buffering: false,
            begin: now,
            last_activity: now,
            buffering_since: now,
            last_message: now,
            selection,
        }
    }
    pub fn failed(&self) -> bool {
        !self.reason.is_empty()
    }
    pub fn route(&self) -> &'static str {
        if self.direct {
            "本次直连"
        } else {
            "系统网络"
        }
    }
    pub fn reset_video(&mut self, selection: usize) {
        self.selection = Some(selection);
        self.listed = true;
        self.started = false;
        self.buffering = true;
        self.title = "正在缓冲视频".into();
        self.rate = 0.;
        self.received = 0;
        self.last_activity = Instant::now();
        self.buffering_since = self.last_activity;
    }
    fn update(&mut self, event: &Value, now: Instant) {
        self.last_message = now;
        self.dht = event["dht"].as_u64().unwrap_or(self.dht);
        if event["state"] == "loading" {
            self.title = event["message"].as_str().unwrap_or("正在连接").to_owned();
            self.attempts = event["attempts"].as_u64().unwrap_or(0);
            self.connections = event["connected"].as_u64().unwrap_or(0);
        } else if event["state"] == "progress" {
            self.peers = event["peers"].as_u64().unwrap_or_default();
            self.seeds = event["seeds"].as_u64().unwrap_or_default().min(self.peers);
            self.rate = event["speed"].as_f64().unwrap_or_default() / 1048576.;
            let count = event["bytes"].as_u64().unwrap_or_default();
            let fetched = event["fetched"].as_u64().unwrap_or_default();
            if count > self.received || fetched > self.fetched {
                self.last_activity = now;
            }
            self.fetched = fetched;
            self.received = count;
        }
    }
    pub fn buffering_info(&self) -> String {
        if self.last_activity.elapsed() >= Duration::from_secs(30) {
            return if self.peers == 0 {
                "暂无传输节点，仍在查找。可重试或更改连接选项。".into()
            } else {
                "节点暂未发送新数据，仍在等待。可重试或更改连接选项。".into()
            };
        }
        let size = if self.fetched > 0 && self.fetched < 1048576 {
            format!("{} KiB", self.fetched / 1024)
        } else {
            format!("{:.1} MiB", self.fetched as f64 / 1048576.)
        };
        format!(
            "完整种子 {}    ·    本次已收 {size}    ·    等待可播放片段",
            self.seeds
        )
    }
    fn timeout(&self, now: Instant) -> Option<&'static str> {
        if now.duration_since(self.last_message) > Duration::from_secs(16) {
            return Some("磁力组件已停止响应，请重试。");
        }
        if self.buffering && now.duration_since(self.buffering_since) >= Duration::from_secs(120) {
            return Some("缓冲超时，120 秒内未能凑齐播放所需的片段。");
        }
        if self.buffering && now.duration_since(self.last_activity) >= Duration::from_secs(90) {
            return Some(if self.peers == 0 {
                "缓冲超时，当前没有已连接的资源节点。"
            } else if self.seeds == 0 {
                "缓冲超时，90 秒未收到新数据，当前没有完整做种节点。"
            } else {
                "缓冲超时，已连接节点，但 90 秒未收到新数据。"
            });
        }
        None
    }
}

impl App {
    pub fn transfer_card(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|t| !self.ended && (!t.started || t.failed()))
    }
    pub fn start_transfer(&mut self, uri: String, direct: bool, selection: Option<usize>) {
        self.dialog(Dialog::None);
        self.clear(true);
        self.active = true;
        self.opened = Instant::now();
        self.transfer = Some(Transfer::new(uri, direct, selection));
        if self.engine.is_none() && self.setup.is_none() && self.mp.is_none() {
            self.transfer_error("播放引擎不可用，请检查安装后重启。");
            return;
        }
        let current = self.transfer.as_ref().unwrap();
        match Stream::start(&current.uri, direct) {
            Ok(stream) => self.stream = Some(stream),
            Err(reason) => self.transfer_error(reason),
        }
        self.wake()
    }
    pub fn retry_transfer(&mut self) {
        if let Some(t) = self.transfer.take() {
            self.start_transfer(t.uri, t.direct, t.selection)
        }
    }
    pub fn transfer_error(&mut self, reason: &str) {
        let Some(t) = self.transfer.as_mut() else {
            return;
        };
        t.reason = reason.to_owned();
        t.title = if reason.contains("缓冲超时") {
            "视频缓冲超时"
        } else if reason.contains("超时") {
            "连接超时"
        } else {
            "磁力播放未完成"
        }
        .into();
        t.elapsed = t.begin.elapsed().as_secs();
        self.network.clear();
        self.id = -1;
        self.ready = false;
        self.ended = false;
        self.queue = false;
        self.items.clear();
        self.index = 0;
        self.click = None;
        if let Some(mut s) = self.stream.take() {
            s.request_stop();
            self.cleaners.push(thread::spawn(move || drop(s)));
        }
        self.command(&["stop"]);
        self.wake();
    }
    pub fn poll_stream(&mut self) {
        while let Some(stream) = &self.stream {
            let event = match stream.updates.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => break,
                Err(_) => {
                    self.transfer_error("磁力连接中断，请重试。");
                    break;
                }
            };
            let Some(t) = self.transfer.as_mut() else {
                break;
            };
            t.update(&event, Instant::now());
            self.dirty = true;
            match event["state"].as_str().unwrap_or_default() {
                "ready" => {
                    self.items = crate::media::stream_files(&event);
                    if self.items.is_empty() {
                        self.transfer_error("没有可播放的视频。");
                        break;
                    }
                    let max = self.items.iter().map(|i| i.size).max().unwrap_or_default();
                    let index = t
                        .selection
                        .filter(|&i| i < self.items.len())
                        .or_else(|| self.items.iter().position(|i| i.size >= max / 2 + max / 20))
                        .unwrap_or_default();
                    self.play(index);
                }
                "progress" => {
                    if t.started && !self.ended {
                        let waiting = !self.paused
                            && self.mp.as_ref().is_some_and(|m| m.flag("paused-for-cache"));
                        if waiting && !t.buffering {
                            t.last_activity = Instant::now();
                            t.buffering_since = t.last_activity;
                        }
                        t.buffering = waiting;
                    }
                    let percent = (t.received as f64 * 100.
                        / event["total"].as_f64().unwrap_or_default().max(1.))
                    .min(100.);
                    let state = if self.ended {
                        "已结束"
                    } else if self.paused {
                        "已暂停"
                    } else if t.buffering {
                        "缓冲中"
                    } else {
                        "播放中"
                    };
                    self.network = format!(
                        "{} · {}    DHT {}  ·  传输节点 {}  ·  完整种子 {}  ·  {:.2} MiB/s  ·  已缓存 {percent:.1}%",
                        t.route(), state, t.dht, t.peers, t.seeds, t.rate
                    );
                }
                "error" => {
                    self.transfer_error(event["message"].as_str().unwrap_or("磁力播放失败。"));
                    break;
                }
                _ => (),
            }
        }
        if let Some(t) = self.transfer.as_mut().filter(|t| !t.failed()) {
            let now = Instant::now();
            t.elapsed = now.duration_since(t.begin).as_secs();
            if let Some(reason) = t.timeout(now) {
                self.transfer_error(reason)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connection_events_are_not_live_seeds() {
        let mut t = Transfer::new(String::new(), false, None);
        t.update(
            &serde_json::json!({"state":"loading","dht":89,"attempts":7,"connected":3}),
            Instant::now(),
        );
        assert_eq!((t.dht, t.attempts, t.connections, t.peers), (89, 7, 3, 0));
        t.reset_video(0);
        let now = Instant::now();
        t.update(
            &serde_json::json!({"state":"progress","peers":2,"bytes":123}),
            now,
        );
        assert_eq!(t.peers, 2);
        assert!(t.timeout(now).is_none());
        t.last_message = now + Duration::from_secs(65);
        assert!(t.timeout(t.last_message).is_none());
        t.last_message = now + Duration::from_secs(90);
        assert!(t.timeout(t.last_message).unwrap().contains("缓冲超时"));
        t.buffering = false;
        assert!(t.timeout(t.last_message).is_none());
    }

    #[test]
    fn stopped_helper_and_no_peers_report_distinct_problems() {
        let mut t = Transfer::new(String::new(), false, None);
        assert!(t
            .timeout(t.begin + Duration::from_secs(17))
            .unwrap()
            .contains("停止响应"));
        t.reset_video(0);
        t.last_message = t.last_activity + Duration::from_secs(91);
        assert!(t.timeout(t.last_message).unwrap().contains("没有已连接"));
        t.peers = 1;
        t.seeds = 1;
        assert!(t.timeout(t.last_message).unwrap().contains("90 秒未收到"));
    }

    #[test]
    fn partial_bytes_cannot_extend_initial_buffering_forever() {
        let mut t = Transfer::new(String::new(), true, None);
        t.reset_video(3);
        let now = t.buffering_since + Duration::from_secs(120);
        t.update(
            &serde_json::json!({"state":"progress","peers":3,"seeds":1,"fetched":32}),
            now,
        );
        assert!(t.timeout(now).unwrap().contains("120 秒"));
        assert_eq!((t.seeds, t.selection), (1, Some(3)));
    }
}

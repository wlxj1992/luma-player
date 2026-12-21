//! Read a magnet and cancellation from stdin. The UI owns the temporary
//! working directory and consumes the JSON-lines status channel on stdout.
mod bridge;
mod cache;
mod discovery;
mod link;
#[cfg(test)]
mod loopback;
mod routes;

use bridge::Bridge;
use cache::CacheIn;
use discovery::{Phase, observe};
use librqbit::{
    AddTorrent, AddTorrentOptions, DhtSessionConfig, ManagedTorrent, Session, SessionOptions,
    storage::StorageFactoryExt,
};
use link::Link;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};
#[cfg(test)]
use tokio::time::timeout;
use tokio::{
    sync::oneshot,
    time::{Instant, interval},
};

type Outcome = Result<(), &'static str>;
const NETWORK: &str = "无法建立磁力播放连接，请检查网络并重试。";
const CACHE: &str = "无法读取磁力缓存，请检查临时目录及可用磁盘空间。";

fn emit(event: Value) -> Outcome {
    let mut pipe = std::io::stdout().lock();
    writeln!(pipe, "{event}")
        .and_then(|_| pipe.flush())
        .map_err(|_| "播放器已关闭。")
}

fn input() -> Result<Link, &'static str> {
    let mut first = String::new();
    let count = std::io::stdin()
        .lock()
        .take((link::MAX_INPUT + 3) as u64)
        .read_line(&mut first)
        .map_err(|_| link::INVALID)?;
    if count > link::MAX_INPUT + 2 {
        return Err(link::INVALID);
    }
    Link::parse(&first)
}

fn stop_signal() -> oneshot::Receiver<()> {
    let (tx, rx) = oneshot::channel();
    // Blocking reads stay out of the async runtime so a failed connection
    // can exit without awaiting another line from the parent.
    std::thread::spawn(move || {
        let mut stop = String::new();
        let _ = std::io::stdin().lock().take(32).read_line(&mut stop);
        let _ = tx.send(());
    });
    rx
}

fn main() {
    let result = input().and_then(|link| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|_| NETWORK)?;
        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                _ = stop_signal() => Ok(()),
                result = run(link) => result,
            }
        });
        runtime.shutdown_timeout(Duration::from_millis(250));
        result
    });
    if let Err(message) = result {
        let _ = emit(json!({"state":"error","message":message}));
        std::process::exit(1);
    }
}

fn options(dir: &Path) -> AddTorrentOptions {
    AddTorrentOptions {
        // Empty selection: wait for the first HTTP GET to select a file.
        only_files: Some(Vec::new()),
        storage_factory: Some(CacheIn(dir.to_owned()).boxed()),
        output_folder: Some(dir.to_string_lossy().into_owned()),
        peer_limit: Some(110),
        peer_opts: Some(librqbit::PeerConnectionOptions {
            connect_timeout: Some(Duration::from_secs(6)),
            read_write_timeout: Some(Duration::from_secs(25)),
            max_request_window: Some(24),
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn add(
    session: &Arc<Session>,
    link: String,
    options: AddTorrentOptions,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    let added = session
        .add_torrent(AddTorrent::from_url(link), Some(options))
        .await?;
    let handle = added
        .into_handle()
        .ok_or_else(|| anyhow::anyhow!("missing torrent handle"))?;
    handle.wait_until_initialized().await?;
    Ok(handle)
}

async fn run(link: Link) -> Outcome {
    let started = Instant::now();
    // Direct mode is never derived from untrusted magnet parameters.
    let direct = std::env::args_os().nth(1).is_some_and(|v| v == "--direct");
    let device = if direct {
        Some(
            routes::physical_interface()
                .ok_or("找不到联网的 Wi-Fi 或有线网卡，请取消直连后重试。")?,
        )
    } else {
        None
    };
    emit(
        json!({"state":"loading","stage":"init","message":"正在解析 DHT 入口","elapsed":0,"dht":0,"attempts":0,"connected":0}),
    )?;
    let seeds = routes::bootstrap(direct).await;
    if seeds.is_empty() {
        return Err("DHT 入口解析失败，请检查 DNS 或切换网络后重试。");
    }
    let dir = std::env::current_dir().map_err(|_| CACHE)?;
    let mut ranges = tempfile::NamedTempFile::new_in(&dir).map_err(|_| CACHE)?;
    ranges
        .write_all(include_bytes!("reserved.txt"))
        .map_err(|_| CACHE)?;
    let blocklist_url = url::Url::from_file_path(ranges.path()).map_err(|_| CACHE)?;
    let opts = SessionOptions {
        bind_device_name: device.map(|n| n.to_string()),
        ipv4_only: direct,
        dht: Some(DhtSessionConfig {
            bootstrap_addrs: Some(seeds),
            persistence: None,
            ..Default::default()
        }),
        persistence: None,
        fastresume: false,
        listen: Some(librqbit::ListenerOptions {
            mode: librqbit::ListenerMode::UtpOnly,
            ipv4_only: direct,
            enable_upnp_port_forwarding: false,
            ..Default::default()
        }),
        disable_local_service_discovery: true,
        disable_upload: true,
        blocklist_url: Some(blocklist_url.to_string()),
        ..Default::default()
    };
    let (session, link) = observe(started, Phase::Init, async {
        let (session, uri) = tokio::join!(
            Session::new_with_opts(dir.clone(), opts),
            link.resolve(direct)
        );
        Ok((session?, uri))
    })
    .await?;
    drop(ranges);
    // Only trackers that survived filtering and DNS resolution are usable.
    let phase = Phase::Discover {
        session: &session,
        has_tracker: link.contains("&tr="),
    };
    let handle = observe(started, phase, add(&session, link, options(&dir))).await?;
    let (listener, bridge) = Bridge::bind(session.clone(), handle)
        .await
        .map_err(|_| "无法开始播放，请确认资源中含有支持的视频。")?;
    emit(bridge.ready())?;
    let mut status = interval(Duration::from_millis(700));
    let serve = bridge.clone().serve(listener);
    tokio::pin!(serve);
    loop {
        tokio::select! {
            _ = &mut serve => return Err(NETWORK),
            _ = status.tick() => {
                let mut progress = bridge.progress().map_err(|_| CACHE)?;
                progress["dht"] = discovery::routes(&session).into();
                emit(progress)?;
            }
        }
    }
}

//! Read a magnet and cancellation from stdin. The UI owns the temporary
//! working directory and consumes the JSON-lines status channel on stdout.
mod bridge;
mod cache;
mod link;
#[cfg(test)]
mod loopback;

use bridge::Bridge;
use cache::CacheIn;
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
use tokio::{
    sync::oneshot,
    time::{interval, timeout},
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
        peer_limit: Some(80),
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
    emit(json!({"state":"loading","message":"正在查找节点并获取视频列表…"}))?;
    let dir = std::env::current_dir().map_err(|_| CACHE)?;
    let mut ranges = tempfile::NamedTempFile::new_in(&dir).map_err(|_| CACHE)?;
    ranges
        .write_all(include_bytes!("reserved.txt"))
        .map_err(|_| CACHE)?;
    let blocklist_url = url::Url::from_file_path(ranges.path()).map_err(|_| CACHE)?;
    let opts = SessionOptions {
        dht: Some(DhtSessionConfig {
            persistence: None,
            ..Default::default()
        }),
        persistence: None,
        fastresume: false,
        listen: None,
        disable_local_service_discovery: true,
        disable_upload: true,
        blocklist_url: Some(blocklist_url.to_string()),
        ..Default::default()
    };
    let session = Session::new_with_opts(dir.clone(), opts)
        .await
        .map_err(|_| NETWORK)?;
    drop(ranges);
    let link = link.resolve().await;
    let handle = timeout(Duration::from_secs(150), add(&session, link, options(&dir)))
        .await
        .map_err(|_| "暂时没有节点提供视频列表，请更换片源或稍后重试。")?
        .map_err(|_| NETWORK)?;
    let (listener, bridge) = Bridge::bind(session, handle)
        .await
        .map_err(|_| "无法开始播放，请确认资源中含有支持的视频。")?;
    emit(bridge.ready())?;
    let mut status = interval(Duration::from_millis(700));
    let serve = bridge.clone().serve(listener);
    tokio::pin!(serve);
    loop {
        tokio::select! {
            _ = &mut serve => return Err(NETWORK),
            _ = status.tick() => emit(bridge.progress().map_err(|_| CACHE)?)?,
        }
    }
}

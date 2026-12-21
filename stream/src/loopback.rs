//! Two local peers exchange metadata & pieces without external trackers,
//! DHT, LAN discovery, UPnP or a public listener.
use super::*;
use anyhow::{Context, Result};
use librqbit::{
    CreateTorrentOptions, ListenerOptions, create_torrent, spawn_utils::BlockingSpawner,
};
use std::{fs, net::Ipv4Addr};

fn isolated() -> SessionOptions {
    SessionOptions {
        dht: None,
        disable_local_service_discovery: true,
        disable_trackers: true,
        ipv4_only: true,
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_blocklist() -> Result<()> {
    let dir = tempfile::Builder::new().prefix("播放 测试").tempdir()?;
    let mut ranges = tempfile::NamedTempFile::new_in(dir.path())?;
    ranges.write_all(include_bytes!("reserved.txt"))?;
    let url = url::Url::from_file_path(ranges.path()).expect("absolute temp path");
    let session = Session::new_with_opts(
        dir.path().into(),
        SessionOptions {
            blocklist_url: Some(url.to_string()),
            ..isolated()
        },
    )
    .await?;
    drop(ranges);
    assert_eq!(
        session.blocklist.len(),
        include_str!("reserved.txt").lines().count()
    );
    for addr in ["127.0.0.1", "192.168.2.3", "169.254.3.5", "::1", "fd00::12"] {
        assert!(session.blocklist.has(addr.parse()?));
    }
    session.stop().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn local_magnet_to_http() -> Result<()> {
    let seed = tempfile::tempdir()?;
    let cache = tempfile::tempdir()?;
    let media = std::env::var_os("LUMA_TEST_MP4");
    let clip1: Vec<u8> = if let Some(path) = media.as_ref() {
        fs::read(path)?
    } else {
        (0..1_147_512).map(|i| (i % 227) as u8).collect()
    };
    let clip2: Vec<u8> = (0..2_084_129).map(|i| (i % 251) as u8).collect();
    fs::write(seed.path().join("01.mp4"), &clip1)?;
    fs::write(seed.path().join("02.mkv"), &clip2)?;
    fs::write(seed.path().join("other.txt"), b"unselected")?;
    let torrent = create_torrent(
        seed.path(),
        CreateTorrentOptions {
            piece_length: Some(65536),
            ..Default::default()
        },
        &BlockingSpawner::new(2),
    )
    .await?;
    let server = Session::new_with_opts(
        seed.path().into(),
        SessionOptions {
            listen: Some(ListenerOptions {
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..isolated()
        },
    )
    .await?;
    let seeded = server
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes()?),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(seed.path().display().to_string()),
                ..Default::default()
            }),
        )
        .await?
        .into_handle()
        .context("seed")?;
    timeout(Duration::from_secs(10), seeded.wait_until_completed())
        .await
        .context("seed init")??;
    let client = Session::new_with_opts(
        cache.path().into(),
        SessionOptions {
            disable_upload: true,
            ..isolated()
        },
    )
    .await?;
    let mut opts = options(cache.path());
    opts.initial_peers = Some(vec![server.listen_addr().context("listen")?]);
    let uri = format!("magnet:?xt=urn:btih:{:?}", torrent.info_hash());
    let parsed = Link::parse(&uri).unwrap().resolve(false).await;
    let fetching = timeout(Duration::from_secs(12), add(&client, parsed, opts))
        .await
        .context("metadata")??;
    let (listener, bridge) = Bridge::bind(client.clone(), fetching.clone()).await?;
    let ready = bridge.ready();
    let mut videos = ready["files"].as_array().unwrap().clone();
    videos.sort_by_key(|f| f["name"].to_string());
    assert_eq!(videos.len(), 2);
    assert_eq!(videos[0]["name"], "01.mp4");
    let url1 = videos[0]["url"].as_str().unwrap();
    let url2 = videos[1]["url"].as_str().unwrap();
    let serving = tokio::spawn(bridge.clone().serve(listener));
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()?;
    assert_eq!(http.get(format!("{url1}x")).send().await?.status(), 404);
    assert_eq!(
        http.get(url1)
            .header("Range", "bytes=999999999-")
            .send()
            .await?
            .status(),
        416
    );
    let head = http.head(url1).send().await?;
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["content-length"], clip1.len().to_string());
    for (url, range, expected) in [
        (url1, "bytes=0-19999", &clip1[0..20000]),
        (url1, "bytes=-15000", &clip1[clip1.len() - 15000..]),
        (url2, "bytes=800000-889999", &clip2[800000..890000]),
        (url1, "bytes=60000-99000", &clip1[60000..99001]),
    ] {
        let response = http.get(url).header("Range", range).send().await?;
        assert_eq!(response.status(), 206);
        let data = response
            .bytes()
            .await
            .with_context(|| format!("read {range}, {:?}", bridge.progress()))?;
        assert_eq!(data.len(), expected.len());
        assert!(data == expected);
    }
    assert!(
        http.get(url2)
            .send()
            .await?
            .bytes()
            .await
            .with_context(|| format!("full reading {:?}", fetching.stats()))?
            == clip2
    );
    assert_eq!(bridge.progress()?["total"], clip2.len() as u64);
    assert_eq!(fetching.stats().uploaded_bytes, 0);
    if let (Some(_), Some(exe)) = (media, std::env::var_os("LUMA_TEST_FFMPEG")) {
        let status = std::process::Command::new(exe)
            .args([
                "-v",
                "error",
                "-nostdin",
                "-ss",
                "1",
                "-i",
                url1,
                "-frames:v",
                "1",
                "-f",
                "null",
                "-",
            ])
            .env("no_proxy", "127.0.0.1")
            .status()?;
        assert!(status.success());
        println!("FFmpeg seek and decode passed");
    }
    assert!(!cache.path().join("01.mp4").exists());
    assert!(!cache.path().join("02.mkv").exists());
    serving.abort();
    drop(fetching);
    drop(bridge);
    tokio::join!(server.stop(), client.stop());
    drop(client);
    drop(server);
    drop(seeded);
    Ok(())
}

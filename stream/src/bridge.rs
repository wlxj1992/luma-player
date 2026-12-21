//! Single-purpose loopback server: a fresh capability path per file, no file
//! system routes, redirects, URL proxying, directory listing or write methods.

use anyhow::{Result, ensure};
use librqbit::{ManagedTorrent, Session};
use serde_json::{Value, json};
use std::{
    io::SeekFrom,
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};
use uuid::Uuid;

const VIDEO: &str = "mp4 mkv avi mov wmv webm flv f4v m4v mpg mpeg mpe m1v m2v m2p mp2v mpv2 mpv mpeg1 mpeg2 mpeg4 mpg2 m2ts mts m2t mp2t ts vob asf 3gp 3gp2 3g2 3gpp 3gpp2 rm rmvb rv rmv qt dv divx ogv ogm av1 h264 h265 264 265 hevc mpegts mjpg mjpeg ivf y4m mxf wtv dvr-ms amv nsv mk3d hdmov ismv f4p trp tod bik smk evo vro tp wm";

pub struct Media {
    pub index: usize,
    pub name: String,
    pub size: u64,
    path: String,
}

pub struct Bridge {
    session: Arc<Session>,
    torrent: Arc<ManagedTorrent>,
    authority: String,
    videos: Vec<Media>,
    active: AtomicUsize,
}

impl Bridge {
    pub async fn bind(
        session: Arc<Session>,
        torrent: Arc<ManagedTorrent>,
    ) -> Result<(TcpListener, Arc<Self>)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let authority = listener.local_addr()?.to_string();
        let videos: Vec<Media> = torrent.with_metadata(|meta| {
            meta.file_infos
                .iter()
                .enumerate()
                .filter_map(|(index, file)| {
                    if file.len == 0 || file.attrs.symlink || file.attrs.padding {
                        return None;
                    }
                    let ext = file
                        .relative_filename
                        .extension()?
                        .to_str()?
                        .to_ascii_lowercase();
                    if !VIDEO.split_ascii_whitespace().any(|v| v == ext) {
                        return None;
                    }
                    let name = file
                        .relative_filename
                        .file_name()?
                        .to_string_lossy()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(256)
                        .collect();
                    Some(Media {
                        index,
                        name,
                        size: file.len,
                        path: format!("/{}.{ext}", Uuid::new_v4().simple()),
                    })
                })
                .collect()
        })?;
        ensure!(!videos.is_empty(), "no video");
        Ok((
            listener,
            Arc::new(Self {
                session,
                torrent,
                authority,
                videos,
                active: AtomicUsize::new(usize::MAX),
            }),
        ))
    }

    pub fn ready(&self) -> Value {
        let files: Vec<_> = self
            .videos
            .iter()
            .map(|v| {
                json!({
                    "name": v.name,
                    "size": v.size,
                    "url": format!("http://{}{}", self.authority, v.path),
                })
            })
            .collect();
        json!({"state":"ready","files":files})
    }

    pub fn progress(&self) -> Result<Value> {
        let stats = self.torrent.stats();
        ensure!(stats.error.is_none(), "transfer error");
        let (speed, peers, seeds, fetched) = stats
            .live
            .map(|v| {
                (
                    v.download_speed.as_bytes(),
                    v.snapshot.peer_stats.live,
                    v.snapshot.peer_stats.live_seeders,
                    v.snapshot.fetched_bytes,
                )
            })
            .unwrap_or_default();
        let item = self.videos.get(self.active.load(Ordering::Relaxed));
        let total = item.map_or(0, |i| i.size);
        let bytes = item
            .and_then(|i| stats.file_progress.get(i.index))
            .copied()
            .unwrap_or(0);
        Ok(
            json!({"state":"progress", "bytes":bytes, "total":total, "peers":peers, "seeds":seeds, "speed":speed, "fetched":fetched}),
        )
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) -> Result<()> {
        // Each open stream uses a blocking permit. Leave two of the default
        // eight available for incoming pieces even during repeated seeks.
        let limit = Arc::new(Semaphore::new(6));
        loop {
            let (socket, _) = listener.accept().await?;
            let Ok(permit) = limit.clone().try_acquire_owned() else {
                continue;
            };
            let this = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                // Closing an old response midway is normal when seeking.
                let _ = this.respond(socket).await;
            });
        }
    }

    async fn respond(&self, mut socket: TcpStream) -> Result<()> {
        let mut request = [0; 8192];
        let mut used = 0;
        timeout(Duration::from_secs(4), async {
            while !request[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                let read = socket.read(&mut request[used..]).await?;
                ensure!(read > 0, "incomplete or oversized request");
                used += read;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        let mut lines = std::str::from_utf8(&request[..used])?.lines();
        let parts: Vec<_> = lines
            .next()
            .unwrap_or("")
            .split_ascii_whitespace()
            .collect();
        let mut range = None;
        let mut host = None;
        for line in lines.take_while(|s| !s.is_empty()) {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            if key.eq_ignore_ascii_case("Range") {
                ensure!(range.is_none(), "duplicate range");
                range = Some(value.trim());
            }
            if key.eq_ignore_ascii_case("Host") {
                ensure!(host.is_none(), "duplicate host");
                host = Some(value.trim());
            }
        }
        let video = self
            .videos
            .iter()
            .enumerate()
            .find(|(_, v)| Some(&v.path.as_str()) == parts.get(1));
        let Some((n, v)) = video.filter(|_| {
            host == Some(&self.authority) && matches!(parts.first(), Some(&"GET" | &"HEAD"))
        }) else {
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
            return Ok(());
        };
        let Some((start, end)) = bounds(range, v.size) else {
            let header = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                v.size
            );
            socket.write_all(header.as_bytes()).await?;
            return Ok(());
        };
        let status = if range.is_some() {
            format!(
                "206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}",
                v.size
            )
        } else {
            "200 OK".to_owned()
        };
        let length = end - start + 1;
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
        );
        socket.write_all(header.as_bytes()).await?;
        if parts[0] == "HEAD" {
            return Ok(());
        }
        if self.active.load(Ordering::Relaxed) != n {
            // Restrict background work to the chosen episode. Its open
            // streaming ranges still receive priority over the rest.
            self.session
                .update_only_files(&self.torrent, &[v.index].into())
                .await?;
            self.active.store(n, Ordering::Relaxed);
        }
        let (mut rx, mut tx) = socket.split();
        let mut signal = [0u8; 1];
        tokio::select! {
            // Drop the old torrent stream immediately on seek/disconnect,
            // even if the peer never supplies its next piece.
            _ = rx.read(&mut signal) => Ok(()),
            result = async {
                let mut stream = self.torrent.clone().stream(v.index).await?;
                stream.seek(SeekFrom::Start(start)).await?;
                let mut remaining = length;
                let mut buf = vec![0u8; 128 * 1024];
                while remaining != 0 {
                    let max = remaining.min(buf.len() as u64) as usize;
                    let n = stream.read(&mut buf[..max]).await?;
                    ensure!(n != 0, "premature EOF");
                    tx.write_all(&buf[..n]).await?;
                    remaining -= n as u64;
                }
                tx.shutdown().await?;
                Ok(())
            } => result,
        }
    }
}

fn bounds(range: Option<&str>, size: u64) -> Option<(u64, u64)> {
    let last = size.checked_sub(1)?;
    let Some(s) = range else {
        return Some((0, last));
    };
    let (unit, value) = s.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (a, b) = value.trim().split_once('-')?;
    let number = |s: &str| -> Option<u64> {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    if a.is_empty() {
        let suffix = number(b)?;
        return (suffix != 0).then_some((size.saturating_sub(suffix), last));
    }
    let start = number(a)?;
    let end = if b.is_empty() {
        last
    } else {
        number(b)?.min(last)
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_byte_ranges() {
        assert_eq!(bounds(None, 321), Some((0, 320)));
        assert_eq!(bounds(Some("bytes=0-0"), 321), Some((0, 0)));
        assert_eq!(bounds(Some("bytes=319-"), 321), Some((319, 320)));
        assert_eq!(bounds(Some("bytes=3-421"), 321), Some((3, 320)));
        assert_eq!(bounds(Some("bytes=-12"), 321), Some((309, 320)));
        assert_eq!(bounds(Some("bytes=-9999"), 321), Some((0, 320)));
        for bad in [
            "bytes=-0",
            "bytes=-",
            "bytes=3-1",
            "bytes=321-",
            "bytes=0-2,4-8",
            "bytes=+3-",
            "x=3-4",
        ] {
            assert!(bounds(Some(bad), 321).is_none());
        }
    }
}

use crate::platform::wide;
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::Shell::StrCmpLogicalW};
pub const VIDEO:&str="mp4 mkv avi mov wmv webm flv f4v m4v mpg mpeg mpe m1v m2v m2p mp2v mpv2 mpv mpeg1 mpeg2 mpeg4 mpg2 m2ts mts m2t mp2t ts vob asf 3gp 3gp2 3g2 3gpp 3gpp2 rm rmvb rv rmv qt dv divx ogv ogm av1 h264 h265 264 265 hevc mpegts mjpg mjpeg ivf y4m mxf wtv dvr-ms amv nsv mk3d hdmov ismv f4p trp tod bik smk evo vro tp wm dat mod rec fli flc bink m4s rmp4 vdr dav mj2 nut dpg";
pub fn subtitle(path: &str) -> bool {
    let ext = extension(Path::new(path));
    "srt ass ssa sub idx vtt sup smi lrc"
        .split_whitespace()
        .any(|s| s == ext)
}
fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
#[derive(Clone, Debug)]
pub struct Item {
    pub title: String,
    pub src: String,
    pub size: u64,
}
impl Item {
    pub fn local(p: &Path) -> Self {
        Self {
            title: p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            src: p.to_string_lossy().into_owned(),
            size: 0,
        }
    }
}
pub fn sort(items: &mut [Item]) {
    items.sort_by_cached_key(|i| Natural(wide(&i.title)));
}
#[derive(Eq, PartialEq)]
struct Natural(Vec<u16>);
impl Ord for Natural {
    fn cmp(&self, b: &Self) -> std::cmp::Ordering {
        unsafe {
            StrCmpLogicalW(self.0.as_ptr(), b.0.as_ptr())
                .cmp(&0)
                .then_with(|| self.0.cmp(&b.0))
        }
    }
}
impl PartialOrd for Natural {
    fn partial_cmp(&self, b: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(b))
    }
}
pub fn scan(path: PathBuf, folder: bool) -> Receiver<(Vec<Item>, usize)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let dir = if folder {
            &path
        } else {
            path.parent().unwrap_or(&path)
        };
        let mut items = vec![];
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let file = entry.path();
            let ext = extension(&file);
            if !VIDEO.split_whitespace().any(|e| e == ext)
                || !entry.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            if ext == "dat" {
                use std::io::Read;
                let mut data = [0u8; 16];
                if fs::File::open(&file)
                    .and_then(|mut f| f.read_exact(&mut data))
                    .is_err()
                    || !(&data[..4] == b"\x00\x00\x01\xba" || &data[8..12] == b"CDXA")
                {
                    continue;
                }
            }
            items.push(Item::local(&file));
        }
        let target = path.to_string_lossy();
        let matches = |i: &Item| i.src.eq_ignore_ascii_case(&target);
        if !folder && !items.iter().any(matches) {
            items.push(Item::local(&path))
        }
        sort(&mut items);
        let index = items.iter().position(matches).unwrap_or_default();
        let _ = tx.send((items, index));
    });
    rx
}
pub fn clock(secs: f64) -> String {
    let n = secs.max(0.) as u64;
    if n >= 3600 {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    } else {
        format!("{:02}:{:02}", n / 60, n % 60)
    }
}
const MARK: &[u8] = b"Luma temporary media v1\n";
fn purge(dir: &Path) {
    if dir.parent() != Some(std::env::temp_dir().as_path())
        || fs::symlink_metadata(dir)
            .map_or(true, |d| !d.is_dir() || d.file_attributes() & 0x400 != 0)
    {
        return;
    }
    let m = dir.join(".luma");
    if fs::symlink_metadata(&m).map_or(true, |d| {
        !d.is_file() || d.file_attributes() & 0x400 != 0 || d.len() != MARK.len() as u64
    }) || fs::read(&m).unwrap_or_default() != MARK
    {
        return;
    }
    for _ in 0..20 {
        let cache = dir.join("cache");
        if (!cache.exists() || fs::remove_dir_all(cache).is_ok())
            && fs::read_dir(dir).is_ok_and(|items| items.flatten().all(|x| x.path() == m))
        {
            let _ = fs::remove_file(&m);
            let _ = fs::remove_dir(dir);
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}
pub fn clean_abandoned() {
    for path in fs::read_dir(std::env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|x| x.path())
    {
        let Some(s) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("Luma-stream-"))
        else {
            continue;
        };
        let Some((pid, stamp)) = s.split_once('-') else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if stamp.parse::<u128>().is_err() || pid == 0 {
            continue;
        }
        unsafe {
            let h = OpenProcess(0x00100000, 0, pid);
            let dead = if h.is_null() {
                GetLastError() == ERROR_INVALID_PARAMETER
            } else {
                let ok = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
                CloseHandle(h);
                ok
            };
            if dead {
                purge(&path)
            }
        }
    }
}
pub struct Stream {
    pub updates: Receiver<Value>,
    child: Child,
    dir: PathBuf,
}
impl Stream {
    pub fn start(uri: &str, direct: bool) -> Result<Self, &'static str> {
        if uri.len() > 65536
            || uri.contains(['\r', '\n', '\0'])
            || !uri.to_ascii_lowercase().starts_with("magnet:?")
        {
            return Err("磁力链接格式无效");
        }
        let key = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("Luma-stream-{}-{key}", std::process::id()));
        let path = std::env::current_exe()
            .map_err(|_| "无法定位程序目录")?
            .with_file_name("luma-stream.exe");
        if !path.is_file() {
            return Err("缺少 luma-stream.exe，请解压完整安装包");
        }
        let error = "无法启动磁力播放，请检查临时目录和播放组件";
        fs::create_dir(&dir).map_err(|_| error)?;
        let cache = dir.join("cache");
        let marker = dir.join(".luma");
        if fs::write(&marker, MARK)
            .and_then(|_| fs::create_dir(&cache))
            .is_err()
        {
            let _ = fs::remove_file(&marker);
            let _ = fs::remove_dir(&dir);
            return Err(error);
        }
        let mut command = Command::new(path);
        if direct {
            command.arg("--direct");
        }
        let mut child = command
            .creation_flags(0x08000000)
            .current_dir(&cache)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| {
                purge(&dir);
                error
            })?;
        let (tx, updates) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
        });
        let mut stream = Self {
            updates,
            child,
            dir,
        };
        writeln!(stream.child.stdin.as_mut().unwrap(), "{uri}").map_err(|_| error)?;
        Ok(stream)
    }
    pub fn request_stop(&mut self) {
        if let Some(mut input) = self.child.stdin.take() {
            let _ = writeln!(input, "stop");
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.request_stop();
        let start = Instant::now();
        while !matches!(self.child.try_wait(), Ok(Some(_))) {
            if start.elapsed() > Duration::from_secs(4) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        purge(&self.dir)
    }
}
pub fn stream_files(status: &Value) -> Vec<Item> {
    let mut list = vec![];
    for f in status["files"].as_array().into_iter().flatten() {
        let Some(url) = f["url"].as_str() else {
            continue;
        };
        let Some((port, path)) = url
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.split_once('/'))
        else {
            continue;
        };
        let Some((token, ext)) = path.split_once('.') else {
            continue;
        };
        if !matches!(port.parse::<u16>(), Ok(1..))
            || !port.bytes().all(|v| v.is_ascii_digit())
            || token.len() != 32
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
            || !VIDEO
                .split_whitespace()
                .any(|e| e.eq_ignore_ascii_case(ext))
        {
            continue;
        }
        let title = f["name"].as_str().unwrap_or("视频").to_owned();
        list.push(Item {
            title,
            src: url.to_owned(),
            size: f["size"].as_u64().unwrap_or_default(),
        });
    }
    sort(&mut list);
    list
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        assert_eq!(clock(3661.9), "1:01:01");
        assert_eq!(clock(62.55), "01:02");
        assert_eq!(clock(-1.), "00:00")
    }
    #[test]
    fn folders() {
        let mut items = ["E10.mp4", "E1.mkv", "E2.avi"].map(|s| Item::local(Path::new(s)));
        sort(&mut items);
        assert_eq!(items[1].title, "E2.avi");
        assert!(subtitle("clip.SRT"));
    }
    #[test]
    fn only_local() {
        let x = serde_json::json!({"files":[
            {"name":"A","url":"http://127.0.0.1:9090/0123456789abcdef0123456789abcdef.mp4"},
            {"name":"B","url":"http://127.0.0.1:0/0123456789abcdef0123456789abcdef.mp4"},
            {"name":"C","url":"http://127.0.0.1:90/abc.mkv"},
            {"name":"D","url":"http://127.0.0.1:90/0123456789abcdef0123456789abcdef.m3u8"},
            {"name":"X","url":"http://127.0.0.1:90@elsewhere.com/0123456789abcdef0123456789abcdef.mp4"}
        ]});
        let items = stream_files(&x);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "A");
    }
}

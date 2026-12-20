#![windows_subsystem = "windows"]
//! Luma. Win32's message loop owns the UI and one reusable mpv client.
mod draw;
mod media;
mod mpv;
mod platform;
mod ui;

use media::{Item, Stream};
use mpv::{Event, Mpv};
use platform::*;
use std::{
    mem::zeroed,
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use ui::{Action, Dialog, Pane};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Com::*,
        UI::{
            Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

type Listing = Receiver<(Vec<Item>, usize)>;
struct App {
    hwnd: HWND,
    panes: Vec<Pane>,
    surface: Pane,
    edit: Pane,
    font: HFONT,
    born: Instant,
    w: f32,
    h: f32,
    scale: f32,
    mp: Option<Mpv>,
    engine: Option<Receiver<Result<Mpv, String>>>,
    init: Option<thread::JoinHandle<()>>,
    setup: Option<Installer>,
    error: String,
    active: bool,
    ready: bool,
    paused: bool,
    ended: bool,
    volume: i32,
    muted: bool,
    angle: i32,
    speed: f64,
    items: Vec<Item>,
    index: usize,
    id: i64,
    stamp: u64,
    scan: Option<Listing>,
    folder: bool,
    stream: Option<Stream>,
    cleaners: Vec<thread::JoinHandle<()>>,
    network: String,
    pos: f64,
    duration: f64,
    last_read: Instant,
    opened: Instant,
    queue: bool,
    scroll: usize,
    dialog: Dialog,
    bars: bool,
    full: bool,
    zoom: bool,
    normal: RECT,
    previous_zoom: bool,
    exit: bool,
    drag: Action,
    mouse: (f32, f32),
    down: (f32, f32),
    last_motion: Instant,
    hits: Vec<(Action, f32, f32, f32, f32)>,
    click: Option<Instant>,
    message: String,
    until: Instant,
    dirty: bool,
}
impl App {
    unsafe fn create(hwnd: HWND) -> Self {
        // Keep letter shortcuts independent of the IME. The separate edit control
        // retains its own normal text input context.
        windows_sys::Win32::UI::Input::Ime::ImmAssociateContext(hwnd, null_mut());
        let now = Instant::now();
        let surface = Pane::new(child(hwnd, 0));
        let mut panes = vec![Pane::new(hwnd)];
        for id in 1..=5 {
            panes.push(Pane::new(child(hwnd, id)))
        }
        let edit = Pane::new(child(hwnd, 6));
        let font = CreateFontW(-17, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
        SendMessageW(edit.hwnd, WM_SETFONT, font as _, 0);
        SendMessageW(edit.hwnd, EM_SETLIMITTEXT, 32760, 0);
        SendMessageW(
            edit.hwnd,
            EM_SETCUEBANNER,
            1,
            w!("magnet:?xt=urn:btih:…") as _,
        );
        Self {
            hwnd,
            surface,
            panes,
            edit,
            font,
            born: now,
            w: 0.,
            h: 0.,
            scale: 1.,
            mp: None,
            engine: None,
            init: None,
            setup: None,
            error: String::new(),
            active: false,
            ready: false,
            paused: false,
            ended: false,
            volume: volume(),
            muted: false,
            angle: 0,
            speed: 1.,
            items: vec![],
            index: 0,
            id: -1,
            stamp: 0,
            scan: None,
            folder: false,
            stream: None,
            cleaners: vec![],
            network: String::new(),
            pos: 0.,
            duration: 0.,
            last_read: now,
            opened: now,
            queue: false,
            scroll: 0,
            dialog: Dialog::None,
            bars: true,
            full: false,
            zoom: false,
            normal: zeroed(),
            previous_zoom: false,
            exit: false,
            drag: Action::None,
            mouse: (-1., -1.),
            down: (0., 0.),
            last_motion: now,
            hits: vec![],
            click: None,
            message: String::new(),
            until: now,
            dirty: true,
        }
    }
    fn initialize(&mut self) {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let install = !dir.join("libmpv-2.dll").is_file();
        if install {
            self.paint();
            if !dir.join("luma-setup.exe").is_file()
                || unsafe {
                    MessageBoxW(self.hwnd,
              w!("首次播放需要从 GitHub 下载约 31 MB 的 mpv 播放组件。校验后会保存在 Luma 程序目录，之后可离线播放。\n\n现在下载吗？"),
              w!("Luma · 播放组件"),MB_YESNO|MB_ICONINFORMATION)
                } != IDYES
            {
                self.error = "缺少 libmpv-2.dll，请补齐组件并重新打开 Luma".into();
                return;
            }
            self.error = "正在下载并校验播放组件，请稍候…".into();
            self.setup = Installer::start(&dir);
            if self.setup.is_none() {
                self.error = "无法启动播放组件安装工具，请检查目录权限".into();
            }
            self.dirty = true;
            return;
        }
        self.start_engine();
    }
    fn start_engine(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.engine = Some(rx);
        let host = self.surface.hwnd as isize;
        let v = self.volume;
        self.init = Some(thread::spawn(move || {
            let _ = tx.send(Mpv::new(host, v));
        }));
    }
    fn notice(&mut self, s: impl Into<String>) {
        self.message = s.into();
        self.until = Instant::now() + Duration::from_millis(1500);
        self.dirty = true;
    }
    fn status(&self) -> String {
        if !self.message.is_empty() && Instant::now() < self.until {
            return self.message.clone();
        }
        if !self.error.is_empty() {
            return self.error.clone();
        }
        if self.active {
            if self.ended {
                return "播放结束，按空格重新播放".into();
            }
            if self.items.is_empty() && self.stream.is_some() {
                return "正在获取磁力视频列表…  ·  Esc 取消".into();
            }
            if !self.ready && self.opened.elapsed().as_millis() > 1000 {
                return if self.stream.is_some() {
                    "正在缓冲视频…  ·  Esc 取消"
                } else {
                    "正在打开视频…"
                }
                .into();
            }
        }
        String::new()
    }
    fn dialog(&mut self, value: Dialog) {
        unsafe {
            SetWindowTextW(self.edit.hwnd, w!(""));
        }
        self.dialog = value;
        self.queue = false;
        self.wake();
        self.click = None;
        self.paint();
        unsafe {
            SetFocus(if value == Dialog::Magnet {
                self.edit.hwnd
            } else {
                self.hwnd
            });
        }
    }
    fn magnet_prompt(&mut self, uri: &str) {
        self.dialog(Dialog::Magnet);
        unsafe {
            SetWindowTextW(self.edit.hwnd, wide(uri.trim()).as_ptr());
            SendMessageW(self.edit.hwnd, EM_SETSEL, 0, -1);
        }
    }
    fn wake(&mut self) {
        self.last_motion = Instant::now();
        self.bars = true;
        self.dirty = true;
    }
    fn clear(&mut self, stop: bool) {
        self.id = -1;
        self.ready = false;
        self.ended = false;
        self.queue = false;
        self.active = false;
        self.click = None;
        self.drag = Action::None;
        self.scan = None;
        self.items.clear();
        self.network.clear();
        self.message.clear();
        self.pos = 0.;
        self.duration = 0.;
        self.index = 0;
        self.scroll = 0;
        if self.mp.is_some() {
            self.error.clear()
        }
        if let Some(stream) = self.stream.take() {
            self.cleaners.push(thread::spawn(move || drop(stream)))
        }
        if stop {
            self.command(&["stop"])
        }
        self.wake();
    }
    fn open(&mut self, path: String) {
        if path.is_empty() {
            self.wake();
            return;
        }
        if path.to_ascii_lowercase().starts_with("magnet:?") {
            self.magnet_prompt(&path);
            return;
        }
        let p = Path::new(&path);
        if !p.is_file() && !p.is_dir() {
            self.notice("找不到该文件");
            return;
        }
        if self.dialog != Dialog::None {
            self.dialog(Dialog::None)
        }
        if p.is_file() && media::subtitle(&path) {
            if self.ready {
                self.command(&["sub-add", &path, "select"]);
                self.notice("已载入字幕")
            } else {
                self.notice("请先打开视频")
            }
            return;
        }
        let folder = p.is_dir();
        self.clear(folder);
        self.active = true;
        self.folder = folder;
        self.opened = Instant::now();
        if !folder {
            self.items.push(Item::local(p));
            self.play(0);
        }
        self.scan = Some(media::scan(p.to_owned(), folder));
    }
    fn open_magnet(&mut self) {
        let text = window_text(self.edit.hwnd);
        let uri = text.trim();
        if !uri.to_ascii_lowercase().starts_with("magnet:?") {
            unsafe {
                MessageBoxW(
                    self.hwnd,
                    w!("请粘贴完整的 magnet:? 链接。"),
                    w!("Luma"),
                    MB_ICONINFORMATION,
                );
                SetFocus(self.edit.hwnd);
            }
            return;
        }
        match Stream::start(uri) {
            Ok(s) => {
                self.dialog(Dialog::None);
                self.clear(true);
                self.active = true;
                self.stream = Some(s);
                self.opened = Instant::now();
            }
            Err(e) => {
                self.dialog(Dialog::None);
                self.notice(e);
            }
        }
    }
    fn command(&self, args: &[&str]) {
        if let Some(m) = &self.mp {
            let _ = m.command(args);
        }
    }
    fn set(&self, key: &str, v: &str) {
        if let Some(m) = &self.mp {
            m.set(key, v)
        }
    }
    fn focus_item(&mut self) {
        self.scroll = self
            .index
            .saturating_sub(self.rows() / 2)
            .min(self.items.len().saturating_sub(self.rows()));
    }
    fn play(&mut self, index: usize) {
        if index >= self.items.len() {
            return;
        }
        self.index = index;
        self.focus_item();
        self.click = None;
        self.drag = Action::None;
        self.ready = false;
        self.ended = false;
        self.paused = false;
        self.angle = 0;
        self.duration = 0.;
        self.pos = 0.;
        self.id = -1;
        self.opened = Instant::now();
        self.wake();
        if let Some(m) = &self.mp {
            self.error.clear();
            match m.load(&self.items[index].src) {
                Ok(id) => {
                    self.id = id;
                    m.set("video-rotate", "0");
                    m.set("pause", "no");
                    m.set("sid", "auto");
                    m.set("aid", "auto");
                    m.set("sub-visibility", "yes");
                }
                Err(_) => {
                    self.command(&["stop"]);
                    self.fail("无法打开视频，请检查文件")
                }
            }
        }
    }
    fn fail(&mut self, why: &str) {
        if self.stream.is_some() {
            self.clear(true);
            self.notice(why);
            self.until = Instant::now() + Duration::from_secs(5);
            return;
        }
        self.ready = false;
        self.ended = true;
        self.error = why.into();
        self.wake()
    }
    fn step(&mut self, inc: isize) {
        let i = self.index as isize + inc;
        if i >= 0 && (i as usize) < self.items.len() {
            self.play(i as usize)
        } else {
            self.notice(if inc > 0 {
                "已经是最后一集"
            } else {
                "已经是第一集"
            })
        }
    }
    fn play_pause(&mut self) {
        if self.ended {
            self.play(self.index)
        } else if self.ready {
            self.paused = !self.paused;
            self.set("pause", if self.paused { "yes" } else { "no" });
            if !self.bars {
                self.notice(if self.paused {
                    "已暂停"
                } else {
                    "继续播放"
                })
            }
            self.dirty = true;
        }
    }
    fn rotate(&mut self, d: i32) {
        if !self.ready {
            return;
        }
        self.angle = (self.angle + d).rem_euclid(360);
        self.set("video-rotate", &self.angle.to_string());
        self.notice(format!("旋转  {}°", self.angle));
    }
    fn seek(&mut self, t: f64) {
        if !self.ready || self.duration <= 0. {
            return;
        }
        self.pos = t.clamp(0., (self.duration - 0.08).max(0.));
        self.command(&["seek", &self.pos.to_string(), "absolute+exact"]);
        self.dirty = true;
    }
    fn audio(&mut self, value: i32) {
        let v = value.clamp(0, 100);
        self.muted = false;
        self.set("volume", &v.to_string());
        self.set("mute", "no");
        if self.volume != v {
            self.volume = v;
            save_volume(v)
        }
        self.notice(format!("音量  {v}%"));
    }
    fn drag_audio(&mut self) {
        self.audio(((self.mouse.0 - ui::VOL_X) * 100. / self.vol_w()).round() as i32)
    }
    fn picker(&mut self, sub: bool) {
        let resume = self.ready && !self.paused;
        if resume {
            self.set("pause", "yes")
        }
        let path = choose(self.hwnd, sub);
        if resume {
            self.set("pause", "no")
        }
        if let Some(p) = path {
            self.open(p)
        }
        self.wake()
    }
    fn poll_stream(&mut self) {
        while let Some(stream) = &self.stream {
            let event = match stream.updates.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => break,
                Err(_) => {
                    self.clear(true);
                    self.notice("磁力连接中断，请重试");
                    break;
                }
            };
            match event["state"].as_str().unwrap_or_default() {
                "ready" => {
                    self.items = media::stream_files(&event);
                    if self.items.is_empty() {
                        self.clear(true);
                        self.notice("没有可播放的视频");
                        break;
                    }
                    let max = self.items.iter().map(|i| i.size).max().unwrap_or_default();
                    let i = self
                        .items
                        .iter()
                        .position(|i| i.size >= max / 2 + max / 20)
                        .unwrap_or(0);
                    self.play(i);
                }
                "progress" => {
                    let n = event["peers"].as_u64().unwrap_or(0);
                    let rate = event["speed"].as_f64().unwrap_or(0.) / 1048576.;
                    let percent = event["bytes"].as_f64().unwrap_or_default() * 100.
                        / event["total"].as_f64().unwrap_or_default().max(1.);
                    self.network=format!("磁力播放     {n} 个节点    ·    {rate:.2} MB/s    ·    已缓存 {percent:.1}%");
                }
                "error" => {
                    self.clear(true);
                    self.notice(event["message"].as_str().unwrap_or("磁力播放失败"));
                    self.until = Instant::now() + Duration::from_secs(5);
                    break;
                }
                _ => {}
            }
        }
    }
    fn tick(&mut self) {
        let now = Instant::now();
        if let Some(done) = self.setup.as_mut().and_then(Installer::finished) {
            self.setup = None;
            if done {
                self.error.clear();
                self.start_engine();
            } else {
                self.error = "播放组件下载失败，请检查网络和目录权限后重启".into();
            }
            self.dirty = true;
        }
        if let Some(Ok(res)) = self.engine.as_ref().map(Receiver::try_recv) {
            self.engine = None;
            match res {
                Ok(mp) => {
                    self.error.clear();
                    self.mp = Some(mp);
                    self.set("volume", &self.volume.to_string());
                    self.set("mute", if self.muted { "yes" } else { "no" });
                    self.set("speed", &self.speed.to_string());
                    if !self.items.is_empty() {
                        self.play(self.index)
                    }
                }
                Err(e) => self.error = e,
            }
            self.dirty = true;
        }
        if let Some(Ok((items, index))) = self.scan.as_ref().map(Receiver::try_recv) {
            self.scan = None;
            if !items.is_empty() {
                self.items = items;
                self.index = index;
                self.focus_item();
                if self.folder {
                    self.play(0)
                } else if self.ended && self.error.is_empty() && self.index + 1 < self.items.len() {
                    self.step(1)
                }
            } else if self.folder {
                self.clear(true);
                self.notice("此目录没有可播放的视频")
            }
            self.dirty = true;
        }
        self.poll_stream();
        self.cleaners.retain(|h| !h.is_finished());
        if let Some(mp) = &self.mp {
            for ev in mp.poll() {
                match ev {
                    Event::Loaded(n) if n == self.id => {
                        self.ready = true;
                        self.ended = false;
                        self.wake()
                    }
                    Event::Ended(n, why) if n == self.id => {
                        if why == 0 {
                            if self.index + 1 < self.items.len() {
                                self.step(1)
                            } else {
                                self.ended = true;
                                self.ready = false;
                                self.pos = self.duration;
                                self.wake()
                            }
                        } else if why == 4 || why == 5 {
                            self.fail("无法播放当前视频，请检查片源或选择其他文件")
                        }
                    }
                    Event::Shutdown => self.exit = true,
                    _ => {}
                }
            }
        }
        if self.click.is_some_and(|t| now >= t) {
            self.click = None;
            self.play_pause()
        }
        if !self.message.is_empty() && self.until <= now {
            self.message.clear();
            self.dirty = true
        }
        if unsafe { IsIconic(self.hwnd) != 0 } {
            return;
        }
        if self.active {
            let pt = local(self.hwnd);
            let point = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
            if self.mouse != point {
                self.mouse = point;
                if self.within() && unsafe { GetForegroundWindow() == self.hwnd } {
                    self.wake()
                }
            }
            let pinned = self.dialog != Dialog::None
                || self.queue
                || self.drag != Action::None
                || !self.ready;
            let in_bar = self.mouse.1 < 52. || self.mouse.1 >= self.h - 90.;
            if self.bars
                && !pinned
                && (!self.within() || (!in_bar && self.last_motion.elapsed().as_millis() >= 1900))
            {
                self.bars = false;
                self.dirty = true;
            }
            if self.last_read.elapsed().as_millis() >= 85 {
                self.last_read = now;
                if self.bars || self.ready && self.duration == 0. {
                    if self.ready {
                        if let Some(mp) = &self.mp {
                            self.pos = mp.number("time-pos");
                            self.duration = mp.number("duration");
                            self.paused = mp.flag("pause");
                        }
                    }
                    self.dirty = true
                }
            }
        } else {
            self.dirty = true
        }
    }
    fn toggle_full(&mut self) {
        unsafe {
            let win = self.hwnd;
            if !self.full {
                self.previous_zoom = IsZoomed(win) != 0;
                if self.previous_zoom {
                    ShowWindow(win, SW_RESTORE);
                }
                self.normal = bounds(win);
                self.full = true;
                fullscreen(true);
                let r = monitor(win).rcMonitor;
                SetWindowPos(
                    win,
                    HWND_TOP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED,
                );
            } else {
                self.full = false;
                fullscreen(false);
                let r = self.normal;
                SetWindowPos(
                    win,
                    HWND_TOP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED,
                );
                if self.previous_zoom {
                    ShowWindow(win, SW_SHOWMAXIMIZED);
                }
            }
            self.wake()
        }
    }
    fn action(&mut self, a: Action) {
        use Action::*;
        match a {
            Open => self.picker(false),
            Magnet => self.magnet_prompt(""),
            Start => self.open_magnet(),
            Cancel => self.dialog(Dialog::None),
            Privacy => self.dialog(Dialog::Privacy),
            Help => self.dialog(Dialog::Help),
            Min => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Max => {
                if self.full {
                    self.toggle_full()
                } else {
                    unsafe {
                        ShowWindow(
                            self.hwnd,
                            if self.zoom {
                                SW_RESTORE
                            } else {
                                SW_SHOWMAXIMIZED
                            },
                        );
                    }
                }
            }
            Exit => self.exit = true,
            Home => self.clear(true),
            Prev => self.step(-1),
            Next => self.step(1),
            Play => self.play_pause(),
            Mute => {
                self.muted = !self.muted;
                self.set("mute", if self.muted { "yes" } else { "no" });
                self.notice(if self.muted {
                    "静音"
                } else {
                    "已取消静音"
                })
            }
            Rotate => self.rotate(90),
            Full => self.toggle_full(),
            Queue => {
                if !self.items.is_empty() {
                    self.queue = !self.queue;
                    self.focus_item();
                    self.wake()
                }
            }
            Pick(i) => self.play(i),
            Tracks => self.tracks(),
            Speed => self.speeds(),
            _ => {}
        }
        self.dirty = true;
    }
    fn speeds(&mut self) {
        let rates = [0.5, 0.75, 1., 1.25, 1.5, 1.75, 2., 3.];
        let list = rates
            .iter()
            .enumerate()
            .map(|(i, &v)| (i as u32 + 1, format!("{v}×"), v == self.speed))
            .collect::<Vec<_>>();
        let n = popup(self.hwnd, &list);
        if n != 0 {
            self.speed = rates[n as usize - 1];
            self.set("speed", &self.speed.to_string());
        }
    }
    fn tracks(&mut self) {
        let Some(m) = &self.mp else { return };
        let mut entries = vec![];
        let mut options = vec![];
        let count = (m.number("track-list/count") as usize).min(256);
        for (kind, key, title) in [("sub", "sid", "字幕"), ("audio", "aid", "音轨")] {
            if !entries.is_empty() {
                entries.push((0, String::new(), false))
            }
            for i in 0..count {
                let track = |p: &str| m.get(&format!("track-list/{i}/{p}"));
                if track("type") != kind {
                    continue;
                }
                let id = track("id");
                let label = format!("{title}  {id}   {}  {}", track("lang"), track("title"));
                options.push((key, id));
                entries.push((
                    options.len() as u32,
                    label.replace('&', "&&"),
                    track("selected") == "yes",
                ));
            }
            if kind == "sub" {
                entries.push((501, "关闭字幕".into(), m.get("sid") == "no"));
                entries.push((502, "载入字幕文件…".into(), false));
            }
        }
        match popup(self.hwnd, &entries) {
            0 => {}
            501 => self.set("sid", "no"),
            502 => self.picker(true),
            n => {
                let (key, value) = &options[n as usize - 1];
                self.set(key, value);
            }
        }
    }
    fn menu(&mut self) {
        let mut list = vec![
            (Action::Open, "打开视频\tCtrl+O"),
            (Action::Magnet, "打开磁力链接\tCtrl+M"),
        ];
        if self.active {
            list.extend([
                (Action::Play, "播放 / 暂停\t空格"),
                (Action::Queue, "播放列表\tL"),
                (Action::Rotate, "顺时针旋转\tR"),
                (Action::Speed, "播放速度"),
                (Action::Tracks, "字幕和音轨"),
                (Action::Full, "切换全屏\tF"),
                (Action::Home, "返回首页\tCtrl+W"),
            ])
        }
        list.extend([
            (Action::Privacy, "播放隐私"),
            (Action::Help, "快捷键\tF1"),
            (Action::Exit, "退出\tAlt+F4"),
        ]);
        let names = list
            .iter()
            .enumerate()
            .map(|(n, (_, s))| (n as u32 + 1, s.to_string(), false))
            .collect::<Vec<_>>();
        let selected = popup(self.hwnd, &names);
        if selected != 0 {
            self.action(list[selected as usize - 1].0)
        }
    }

    fn key(&mut self, k: u16, ctrl: bool, shift: bool) {
        if self.dialog != Dialog::None {
            match k {
                VK_ESCAPE => self.dialog(Dialog::None),
                VK_RETURN if self.dialog == Dialog::Magnet => self.open_magnet(),
                _ => {}
            }
            return;
        }
        if ctrl {
            match k {
                VK_O => return self.picker(false),
                VK_M => return self.magnet_prompt(""),
                VK_W => return self.clear(true),
                VK_V => {
                    let p = clipboard(self.hwnd);
                    let s = p.trim().trim_matches('"');
                    if !s.is_empty() {
                        self.open(s.into())
                    }
                    return;
                }
                _ => {}
            }
        }
        match k {
            VK_ESCAPE => {
                if self.queue {
                    self.queue = false;
                    self.wake()
                } else if self.full {
                    self.toggle_full()
                } else if self.active && !self.ready {
                    self.clear(true)
                }
            }
            VK_F1 => self.action(Action::Help),
            VK_F | VK_F11 | VK_RETURN => self.toggle_full(),
            VK_L => self.action(Action::Queue),
            VK_M => self.action(Action::Mute),
            VK_SPACE | VK_MEDIA_PLAY_PAUSE => self.play_pause(),
            VK_R => self.rotate(if shift { -90 } else { 90 }),
            VK_0 => self.rotate(-self.angle),
            VK_LEFT | VK_RIGHT => {
                let delta = if ctrl { 30. } else { 5. };
                if self.ready {
                    if let Some(mp) = &self.mp {
                        if !mp.flag("seeking") {
                            self.pos = mp.number("time-pos");
                        }
                        self.duration = mp.number("duration");
                    }
                }
                self.seek(self.pos + if k == VK_LEFT { -delta } else { delta });
                if self.ready {
                    self.notice(media::clock(self.pos))
                }
            }
            VK_UP | VK_DOWN => self.audio(self.volume + if k == VK_UP { 5 } else { -5 }),
            VK_NEXT | VK_MEDIA_NEXT_TRACK => self.step(1),
            VK_PRIOR | VK_MEDIA_PREV_TRACK => self.step(-1),
            VK_S | VK_A if self.ready => {
                let (prop, title) = if k == VK_S {
                    ("sid", "字幕")
                } else {
                    ("aid", "音轨")
                };
                self.command(&["cycle", prop]);
                let n = self.mp.as_ref().unwrap().get(prop);
                self.notice(format!("{title}   {}", if n == "no" { "关闭" } else { &n }));
            }
            _ => {}
        }
    }
    fn input(&mut self, e: Msg) {
        match e {
            Msg::Exit => {
                self.exit = true;
                return;
            }
            Msg::Tick => {
                self.tick();
                return;
            }
            Msg::Layout => {
                self.zoom = unsafe { IsZoomed(self.hwnd) != 0 };
                self.dirty = true;
                return;
            }
            Msg::Repaint => {
                self.dirty = true;
                return;
            }
            Msg::Key(k, c, s) => {
                self.key(k, c, s);
                return;
            }
            Msg::File(path, stamp) => {
                if !path.is_empty() && stamp > 0 {
                    if stamp < self.stamp {
                        return;
                    }
                    self.stamp = stamp
                }
                unsafe {
                    if IsIconic(self.hwnd) != 0 {
                        ShowWindow(self.hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(self.hwnd);
                    SetFocus(self.hwnd);
                }
                self.open(path);
                return;
            }
            Msg::Cancel => {
                self.drag = Action::None;
                return;
            }
            _ => {}
        }
        let pt = local(self.hwnd);
        let old = self.mouse;
        self.mouse = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
        if matches!(e, Msg::Move) && old == self.mouse {
            return;
        }
        let show = !self.bars;
        self.wake();
        if show {
            self.paint()
        }
        let a = self.hit();
        match e {
            Msg::Down | Msg::Double => {
                if a == Action::Edit {
                    return;
                }
                if self.dialog == Dialog::None {
                    unsafe {
                        SetFocus(self.hwnd);
                    }
                }
                if matches!(e, Msg::Double) && matches!(a, Action::Screen | Action::Drag) {
                    self.click = None;
                    if a == Action::Screen {
                        self.toggle_full()
                    } else {
                        self.action(Action::Max)
                    }
                    return;
                }
                self.drag = a;
                self.down = self.mouse;
                unsafe {
                    SetCapture(self.hwnd);
                }
                if a == Action::Volume {
                    self.drag_audio()
                }
            }
            Msg::Up => {
                let pressed = std::mem::replace(&mut self.drag, Action::None);
                unsafe {
                    ReleaseCapture();
                }
                match pressed {
                    Action::Seek => self.seek(self.duration * self.seek_pos()),
                    Action::Volume => self.drag_audio(),
                    Action::Screen if a == pressed => {
                        if self.queue {
                            self.queue = false
                        } else if self.click.is_some() {
                            self.click = None;
                            self.toggle_full()
                        } else {
                            self.click = Some(Instant::now() + Duration::from_millis(235))
                        }
                    }
                    _ if a == pressed => self.action(a),
                    _ => {}
                }
            }
            Msg::Move => {
                if self.drag == Action::Volume {
                    self.drag_audio()
                } else if matches!(self.drag, Action::Screen | Action::Drag)
                    && !self.full
                    && (self.down.0 - self.mouse.0).abs() + (self.down.1 - self.mouse.1).abs() > 6.
                {
                    self.drag = Action::None;
                    unsafe {
                        ReleaseCapture();
                        SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    }
                }
            }
            Msg::Menu if self.dialog == Dialog::None => self.menu(),
            Msg::Wheel(n) if self.dialog == Dialog::None => {
                if self.queue && self.mouse.0 >= self.w - self.side_w() {
                    self.scroll = self
                        .scroll
                        .saturating_add_signed(if n > 0 { -3 } else { 3 })
                        .min(self.items.len().saturating_sub(self.rows()));
                } else if self.active {
                    self.audio(self.volume + if n > 0 { 4 } else { -4 })
                }
            }
            _ => {}
        }
    }
    fn update_cursor(&self) {
        if !self.within() || unsafe { GetForegroundWindow() != self.hwnd } {
            return;
        }
        let pointer = if self.active && !self.bars {
            null()
        } else {
            match self.hit() {
                Action::None | Action::Drag | Action::Screen => IDC_ARROW,
                Action::Edit => IDC_IBEAM,
                _ => IDC_HAND,
            }
        };
        unsafe {
            SetCursor(if pointer.is_null() {
                null_mut()
            } else {
                LoadCursorW(null_mut(), pointer)
            });
        }
    }
    unsafe fn run(&mut self, path: String) {
        let hwnd = self.hwnd;
        if !path.is_empty() && !path.to_ascii_lowercase().starts_with("magnet:?") {
            self.open(path.clone())
        }
        ShowWindow(hwnd, SW_SHOWNORMAL);
        self.initialize();
        self.paint();
        if path.to_ascii_lowercase().starts_with("magnet:?") {
            self.magnet_prompt(&path)
        }
        SetTimer(hwnd, 1, 33, None);
        let mut msg: MSG = zeroed();
        while !self.exit && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == self.edit.hwnd
                && msg.message == WM_KEYDOWN
                && matches!(msg.wParam as u16, VK_RETURN | VK_ESCAPE)
            {
                push(Msg::Key(msg.wParam as u16, false, false));
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Some(e) = next() {
                self.input(e);
                if self.exit {
                    break;
                }
            }
            if self.dirty && !self.exit {
                self.dirty = false;
                self.paint();
                self.update_cursor()
            }
        }
        KillTimer(hwnd, 1);
        ShowWindow(hwnd, SW_HIDE);
        self.setup = None;
        if let Some(stream) = self.stream.as_mut() {
            stream.request_stop();
        }
        let m = self.mp.take();
        let rx = self.engine.take();
        let init = self.init.take();
        let jobs = std::mem::take(&mut self.cleaners);
        let stream = self.stream.take();
        let closing = thread::spawn(move || {
            drop(m);
            drop(stream);
            drop(rx);
            if let Some(t) = init {
                let _ = t.join();
            }
            for t in jobs {
                let _ = t.join();
            }
        });
        // libmpv may send messages to its parent while retiring a D3D swapchain.
        while !closing.is_finished() {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = closing.join();
        self.panes.clear();
        DestroyWindow(hwnd);
        DeleteObject(self.font);
    }
}
fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(|s| {
            if s.to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("magnet:?")
            {
                s.to_string_lossy().into_owned()
            } else {
                std::path::absolute(&s)
                    .unwrap_or_else(|_| s.into())
                    .to_string_lossy()
                    .into_owned()
            }
        })
        .unwrap_or_default();
    let _owner = match single(&path) {
        Ok(Some(lock)) => lock,
        Ok(None) => return,
        Err(e) => {
            alert(&e);
            return;
        }
    };
    for k in ["http_proxy", "https_proxy", "all_proxy"] {
        std::env::remove_var(k)
    }
    std::env::set_var("NO_PROXY", "localhost,127.0.0.1,::1");
    thread::spawn(media::clean_abandoned);
    unsafe {
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let hwnd = make_window();
        if hwnd.is_null() {
            alert("无法创建 Luma 窗口");
            return;
        }
        App::create(hwnd).run(path);
        if com >= 0 {
            CoUninitialize();
        }
    }
}

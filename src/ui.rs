use crate::{draw::Canvas, media::clock, platform::*, App};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Drag,
    Screen,
    Prev,
    Next,
    Play,
    Mute,
    Seek,
    Volume,
    Speed,
    Tracks,
    Rotate,
    Queue,
    Full,
    Home,
    Open,
    Magnet,
    Help,
    Privacy,
    Min,
    Max,
    Exit,
    Cancel,
    Start,
    Retry,
    Configure,
    Direct,
    Edit,
    Pick(usize),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    None,
    Help,
    Privacy,
    Magnet,
}
type Hit = (Action, f32, f32, f32, f32);
const INK: u32 = 0xff123047;
const SUB: u32 = 0xff536f83;
const WHITE: u32 = 0xfff7fafc;
const DIM: u32 = 0xffa8bbca;
const BG: u32 = 0xff101923;
const TEAL: u32 = 0xff55dfce;
const BLUE: u32 = 0xff047a8d;
const BAR_HEIGHT: f32 = 108.;
const TOP_HEIGHT: f32 = 52.;
const CW: f32 = 504.;
const CH: f32 = 300.;
pub const SEEK_Y: f32 = 34.;
pub const SEEK_X: f32 = 23.;
pub const VOL_X: f32 = 189.;

pub struct Pane {
    pub hwnd: HWND,
    target: Option<Canvas>,
    pub shown: bool,
    bounds: (i32, i32, i32, i32),
}
impl Pane {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            target: None,
            shown: false,
            bounds: (0, 0, 0, 0),
        }
    }
    pub fn set(&mut self, show: bool, pos: (i32, i32, i32, i32)) {
        if self.shown == show && self.bounds == pos {
            return;
        }
        self.shown = show;
        self.bounds = pos;
        let (x, y, w, h) = pos;
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                x,
                y,
                w.max(1),
                h.max(1),
                SWP_NOZORDER | SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW },
            );
        }
    }
}
impl App {
    pub fn vol_w(&self) -> f32 {
        if self.w < 780. {
            50.
        } else {
            84.
        }
    }
    pub fn rows(&self) -> usize {
        ((self.h - BAR_HEIGHT - TOP_HEIGHT - 70.) / 40.)
            .floor()
            .max(1.) as usize
    }
    pub fn side_w(&self) -> f32 {
        (self.w * 0.31).clamp(300., 390.)
    }
    pub fn within(&self) -> bool {
        let (x, y) = self.mouse;
        x >= 0. && y >= 0. && x < self.w && y < self.h
    }
    pub fn seek_pos(&self) -> f64 {
        ((self.mouse.0 - SEEK_X) / (self.w - 2. * SEEK_X)).clamp(0., 1.) as f64
    }
    pub fn hit(&self) -> Action {
        let (x, y) = self.mouse;
        if !self.within() {
            return Action::None;
        }
        for &(a, b, c, w, h) in self.hits.iter().rev() {
            if x >= b && x < b + w && y >= c && y < c + h {
                return a;
            }
        }
        if self.dialog != Dialog::None || self.transfer_card() {
            return Action::None;
        }
        if self.active {
            if self.queue && x >= self.w - self.side_w()
                || self.bars && !(TOP_HEIGHT..self.h - BAR_HEIGHT).contains(&y)
            {
                return if y < TOP_HEIGHT {
                    Action::Drag
                } else {
                    Action::None
                };
            }
            Action::Screen
        } else {
            Action::Drag
        }
    }
    fn windows(&mut self) {
        let r = area(self.hwnd);
        let (w, h) = (r.right, r.bottom);
        if w < 1 || h < 1 {
            return;
        }
        let s = unsafe { GetDpiForWindow(self.hwnd).max(96) } as f32 / 96.;
        self.scale = s;
        self.w = w as f32 / s;
        self.h = h as f32 / s;
        let px = |d: f32| (d * s).round() as i32;
        let (top, bar) = (px(TOP_HEIGHT), px(BAR_HEIGHT));
        let connecting = self.transfer_card();
        let show = self.active && self.bars && !connecting;
        let sw = px(self.side_w());
        let (cw, ch) = (px(CW), px(CH));
        let (cx, cy) = ((w - cw) / 2, (h - ch) / 2);
        let now = self.status();
        let nw = px((now.chars().count() as f32 * 14. + 55.)
            .clamp(104., 570.)
            .min(self.w));
        // Child HWNDs are siblings of the native video output. Avoid changing
        // video dimensions when controls appear or disappear.
        self.surface.set(self.active && !connecting, (0, 0, w, h));
        self.panes[TOP as usize].set(show, (0, 0, w, top));
        self.panes[BAR as usize].set(show, (0, h - bar, w, bar));
        self.panes[SIDE as usize].set(
            (show || connecting) && self.queue,
            (w - sw, top, sw, h - bar - top),
        );
        self.panes[CARD as usize].set(
            self.dialog != Dialog::None || (connecting && !self.queue),
            (cx, cy, cw, ch),
        );
        self.panes[NOTE as usize].set(
            self.dialog == Dialog::None && !now.is_empty(),
            ((w - nw) / 2, px(self.h * 0.215), nw, px(42.)),
        );
        self.edit.set(
            self.dialog == Dialog::Magnet,
            (cx + px(30.), cy + px(101.), cw - px(60.), px(28.)),
        );
    }
    pub fn paint(&mut self) {
        if unsafe { IsIconic(self.hwnd) != 0 } {
            return;
        }
        self.windows();
        let connecting = self.transfer_card();
        self.hits.clear();
        for idx in 0..self.panes.len() {
            if (idx == 0 && self.active && !connecting) || (idx != 0 && !self.panes[idx].shown) {
                continue;
            }
            let hwnd = self.panes[idx].hwnd;
            let r = area(hwnd);
            if r.right <= 0 || r.bottom <= 0 {
                continue;
            }
            let Some(mut c) = self.panes[idx]
                .target
                .take()
                .or_else(|| Canvas::new(hwnd as isize).ok())
            else {
                continue;
            };
            c.begin(r.right as u32, r.bottom as u32, self.scale);
            let w = r.right as f32 / self.scale;
            let h = r.bottom as f32 / self.scale;
            let mut ui = Ui {
                c: &c,
                hits: &mut self.hits,
                mouse: self.mouse,
                ox: self.panes[idx].bounds.0 as f32 / self.scale,
                oy: self.panes[idx].bounds.1 as f32 / self.scale,
            };
            match idx as i32 {
                0 if connecting => {
                    c.background(w, h, 0.28);
                    c.icon("play", 24., 17., 22., BLUE);
                    c.text("Luma", 54., 7., 120., 40., 19., true, 0, INK);
                    ui.frame(w, self.full || self.zoom, true);
                }
                0 => {
                    c.background(w, h, (self.born.elapsed().as_secs_f32() / 19.).fract());
                    let x = (w * 0.105).max(46.);
                    let y = (h * 0.51 - 116.).max(52.);
                    c.rect(x, y + 7., 68., 68., 19., 0xff057e9e);
                    c.rect(x + 1., y + 8., 66., 39., 18., 0x1affffff);
                    c.icon("play", x + 15., y + 20., 42., 0xffffffff);
                    c.text("Luma", x + 86., y - 5., 245., 88., 56., true, 0, INK);
                    ui.pill(
                        Action::Open,
                        "folder-open",
                        "打开视频",
                        x,
                        y + 119.,
                        158.,
                        48.,
                        true,
                    );
                    ui.pill(
                        Action::Magnet,
                        "magnet",
                        "磁力链接",
                        x + 172.,
                        y + 119.,
                        154.,
                        48.,
                        false,
                    );
                    c.text(
                        "也可以将视频文件或文件夹拖到这里",
                        x + 1.,
                        y + 178.,
                        340.,
                        30.,
                        14.,
                        false,
                        0,
                        SUB,
                    );
                    ui.foot(
                        Action::Privacy,
                        "shield-check",
                        "不保留播放记录",
                        24.,
                        h - 50.,
                        148.,
                    );
                    ui.foot(Action::Help, "keyboard", "快捷键", w - 111., h - 50., 92.);
                    ui.frame(w, self.full || self.zoom, true);
                }
                TOP => {
                    c.clear(BG);
                    ui.icon(Action::Home, "arrow-left", 26., 26., 21., true);
                    c.text(
                        self.items
                            .get(self.index)
                            .map_or("磁力播放", |i| i.title.as_str()),
                        54.,
                        0.,
                        w - 347.,
                        h,
                        15.,
                        false,
                        0,
                        WHITE,
                    );
                    ui.icon(Action::Open, "folder-open", w - 247., 26., 19., true);
                    ui.icon(Action::Magnet, "magnet", w - 205., 26., 19., true);
                    ui.icon(Action::Help, "keyboard", w - 163., 26., 19., true);
                    c.rect(w - 139., 18., 1., 16., 0., 0x35ffffff);
                    ui.frame(w, self.full || self.zoom, false);
                }
                BAR => {
                    c.clear(BG);
                    let (x, y) = (SEEK_X, SEEK_Y);
                    let len = w - 2. * x;
                    let seeking = self.drag == Action::Seek;
                    let hover = self.ready
                        && self.duration > 0.
                        && ui.region(Action::Seek, x - 6., y - 16., len + 12., 32.);
                    let fraction = if seeking {
                        (self.mouse.0 - x) / len
                    } else if self.duration > 0. {
                        (self.pos / self.duration) as f32
                    } else {
                        0.
                    }
                    .clamp(0., 1.);
                    let t = if hover || seeking { 5. } else { 3. };
                    c.rect(x, y - t / 2., len, t, t / 2., 0x42ffffff);
                    c.rect(x, y - t / 2., len * fraction, t, t / 2., TEAL);
                    if self.ready {
                        c.circle(
                            x + len * fraction,
                            y,
                            if hover || seeking { 6. } else { 4. },
                            WHITE,
                        )
                    }
                    if hover || seeking {
                        let f = ((self.mouse.0 - x) / len).clamp(0., 1.);
                        let time = clock(self.duration * f as f64);
                        let tw = if time.len() > 5 { 80. } else { 57. };
                        let tx = (x + len * f - tw / 2.).clamp(5., (w - tw - 5.).max(5.));
                        // Pure drawing, not a separate tooltip or hit region.
                        c.rect(tx, 0., tw, 18., 5., 0xff273746);
                        c.text(&time, tx, 0., tw, 18., 12., true, 1, WHITE);
                    } else {
                        c.text(&self.network, x, 2., len, 22., 12., false, 0, DIM);
                    }
                    let py = 72.;
                    ui.icon(Action::Prev, "skip-back", 32., py, 20., self.index > 0);
                    ui.icon(
                        Action::Play,
                        if self.paused || self.ended {
                            "play"
                        } else {
                            "pause"
                        },
                        76.,
                        py,
                        27.,
                        !self.items.is_empty(),
                    );
                    ui.icon(
                        Action::Next,
                        "skip-forward",
                        120.,
                        py,
                        20.,
                        self.index + 1 < self.items.len(),
                    );
                    ui.icon(
                        Action::Mute,
                        if self.muted || self.volume == 0 {
                            "volume-x"
                        } else {
                            "volume-2"
                        },
                        162.,
                        py,
                        20.,
                        true,
                    );
                    let vw = if w < 780. { 50. } else { 84. };
                    let vol = if self.muted {
                        0.
                    } else {
                        self.volume as f32 / 100.
                    };
                    let hovered = ui.region(Action::Volume, VOL_X - 5., py - 14., vw + 10., 28.);
                    c.rect(VOL_X, py - 1.5, vw, 3., 1.5, 0x50ffffff);
                    c.rect(VOL_X, py - 1.5, vw * vol, 3., 1.5, WHITE);
                    c.circle(VOL_X + vw * vol, py, if hovered { 5. } else { 4. }, WHITE);
                    let tx = VOL_X + vw + 17.;
                    let pr = if w < 780. { 41. } else { 47. };
                    let end = w - 33. - 4. * pr - 7.;
                    c.text(
                        &format!(
                            "{}  /  {}",
                            clock(if seeking {
                                self.duration * fraction as f64
                            } else {
                                self.pos
                            }),
                            clock(self.duration)
                        ),
                        tx,
                        py - 20.,
                        end - tx - 33.,
                        40.,
                        13.,
                        false,
                        0,
                        DIM,
                    );
                    let on = ui.region(Action::Speed, end - 28., py - 18., 56., 36.);
                    if on {
                        c.rect(end - 28., py - 18., 56., 36., 7., 0x20ffffff)
                    }
                    c.text(
                        &format!("{}×", self.speed),
                        end - 28.,
                        py - 18.,
                        56.,
                        36.,
                        14.,
                        true,
                        1,
                        WHITE,
                    );
                    ui.icon(
                        Action::Tracks,
                        "captions",
                        w - 33. - 3. * pr,
                        py,
                        21.,
                        self.ready,
                    );
                    ui.icon(
                        Action::Rotate,
                        "rotate-cw",
                        w - 33. - 2. * pr,
                        py,
                        21.,
                        self.ready,
                    );
                    ui.icon(
                        Action::Queue,
                        "list-video",
                        w - 33. - pr,
                        py,
                        22.,
                        !self.items.is_empty(),
                    );
                    ui.icon(
                        Action::Full,
                        if self.full { "shrink" } else { "expand" },
                        w - 33.,
                        py,
                        21.,
                        true,
                    );
                }
                SIDE => {
                    c.clear(0xff141f2c);
                    c.text(
                        &format!("播放列表    {}", self.items.len()),
                        22.,
                        5.,
                        w - 75.,
                        46.,
                        17.,
                        true,
                        0,
                        WHITE,
                    );
                    ui.icon(Action::Queue, "x", w - 26., 28., 17., true);
                    let rows = ((h - 70.) / 40.).floor().max(1.) as usize;
                    for (row, (n, item)) in self
                        .items
                        .iter()
                        .enumerate()
                        .skip(self.scroll)
                        .take(rows)
                        .enumerate()
                    {
                        let y = 54. + row as f32 * 40.;
                        let on = ui.region(Action::Pick(n), 10., y, w - 20., 39.);
                        let selected = n == self.index;
                        if selected || on {
                            c.rect(
                                10.,
                                y,
                                w - 20.,
                                38.,
                                7.,
                                if selected { 0x243de1c5 } else { 0x12ffffff },
                            );
                        }
                        if selected {
                            c.icon("play", 21., y + 11., 15., TEAL)
                        } else {
                            c.text(&(n + 1).to_string(), 11., y, 34., 38., 12., false, 1, DIM)
                        }
                        c.text(
                            &item.title,
                            48.,
                            y,
                            w - 68.,
                            38.,
                            14.,
                            false,
                            0,
                            if selected { TEAL } else { WHITE },
                        );
                    }
                    if self.items.len() > rows {
                        let travel = h - 68.;
                        let ratio = travel / self.items.len() as f32;
                        c.rect(
                            w - 5.,
                            56. + self.scroll as f32 * ratio,
                            3.,
                            (rows as f32 * ratio).max(4.),
                            1.,
                            0x70ffffff,
                        );
                    }
                }
                CARD if self.dialog == Dialog::None && connecting => {
                    let t = self.transfer.as_ref().unwrap();
                    ui.hits.retain(|(action, ..)| {
                        matches!(action, Action::Exit | Action::Min | Action::Max)
                    });
                    c.clear(0xfffbfdff);
                    c.rect(
                        0.,
                        0.,
                        w,
                        3.,
                        0.,
                        if t.failed() { 0xffca7956 } else { BLUE },
                    );
                    c.rect(24., 23., 41., 41., 12., 0xffe0f5f4);
                    c.icon("magnet", 34., 33., 21., BLUE);
                    c.text(&t.title, 78., 16., w - 142., 36., 19., true, 0, INK);
                    if self.items.len() > 1 {
                        if ui.region(Action::Queue, w - 177., 16., 117., 40.) {
                            c.rect(w - 177., 16., 117., 40., 9., 0xffe6f4f7);
                        }
                        c.text(
                            &format!("选集  {} / {}", self.index + 1, self.items.len()),
                            w - 177.,
                            16.,
                            117.,
                            40.,
                            14.,
                            true,
                            1,
                            BLUE,
                        );
                    }
                    c.text(
                        &format!(
                            "{}    ·    已用 {} 秒{}",
                            t.route(),
                            t.elapsed,
                            if t.failed() && (t.listed || t.dht > 0 || t.attempts > 0) {
                                "    ·    断开前数据"
                            } else {
                                ""
                            }
                        ),
                        78.,
                        46.,
                        w - 112.,
                        25.,
                        12.,
                        false,
                        0,
                        SUB,
                    );
                    if ui.region(Action::Home, w - 53., 10., 44., 46.) {
                        c.rect(w - 49., 16., 34., 34., 8., 0x0d123047);
                    }
                    c.icon("x", w - 41., 24., 18., INK);
                    let stats = if t.listed {
                        [
                            ("DHT 节点", t.dht.to_string()),
                            ("传输节点", t.peers.to_string()),
                            ("速度 · MiB/s", format!("{:.2}", t.rate)),
                        ]
                    } else {
                        [
                            ("DHT 节点", t.dht.to_string()),
                            ("连接尝试", t.attempts.to_string()),
                            ("累计连通", t.connections.to_string()),
                        ]
                    };
                    c.rect(24., 85., w - 48., 80., 12., 0xffedf5f8);
                    for (i, (label, v)) in stats.iter().enumerate() {
                        let col = (w - 48.) / 3.;
                        let x = 24. + i as f32 * col;
                        if i > 0 {
                            c.rect(x, 104., 1., 42., 0., 0xffd0e1e8);
                        }
                        c.text(v, x, 91., col, 37., 22., true, 1, BLUE);
                        c.text(label, x, 127., col, 25., 13., false, 1, SUB);
                    }
                    let info = if t.failed() {
                        t.reason.clone()
                    } else if t.listed {
                        t.buffering_info()
                    } else if t.connections > 0 {
                        "已建立网络连接，正在向资源节点请求文件列表。".into()
                    } else if t.attempts > 0 {
                        "正在尝试通过 TCP 或 µTP 连接资源节点。".into()
                    } else if t.dht == 0 && t.elapsed >= 8 && !t.direct {
                        "暂无 DHT 响应。可在「连接选项」中尝试本次直连。".into()
                    } else if t.dht == 0 {
                        "正在连接分布式网络，查找可提供视频的节点。".into()
                    } else {
                        "DHT 已连接，正在查找提供这个资源的节点。".into()
                    };
                    c.text(
                        &info,
                        25.,
                        173.,
                        w - 50.,
                        40.,
                        14.,
                        false,
                        0,
                        if t.failed() { 0xffab4a2b } else { SUB },
                    );
                    if ui.region(Action::Configure, 18., 224., 110., 54.) {
                        c.rect(18., 229., 106., 44., 10., 0xffe6f4f7);
                    }
                    c.text("连接选项", 26., 230., 76., 42., 14., true, 0, BLUE);
                    c.icon("chevron-right", 92., 243., 16., BLUE);
                    ui.pill(Action::Home, "", "取消", w - 252., 230., 100., 42., false);
                    ui.pill(Action::Retry, "", "重试", w - 142., 230., 117., 42., true);
                }
                CARD => {
                    ui.hits.retain(|(action, ..)| {
                        matches!(action, Action::Exit | Action::Min | Action::Max)
                    });
                    c.clear(0xfff8fbff);
                    for (x, y, bw, bh) in [
                        (0., 0., w, 1.),
                        (0., 0., 1., h),
                        (w - 1., 0., 1., h),
                        (0., h - 1., w, 1.),
                    ] {
                        c.rect(x, y, bw, bh, 0., 0xffc5dbe5)
                    }
                    let title = match self.dialog {
                        Dialog::Magnet => "打开磁力链接",
                        Dialog::Privacy => "播放隐私",
                        _ => "快捷键",
                    };
                    c.text(title, 24., 12., w - 78., 46., 20., true, 0, INK);
                    if ui.region(Action::Cancel, w - 55., 7., 46., 46.) {
                        c.rect(w - 49., 13., 34., 34., 8., 0x0d123047)
                    }
                    c.icon("x", w - 41., 21., 18., INK);
                    if self.dialog == Dialog::Magnet {
                        c.text(
                            "粘贴 magnet:? 开头的链接",
                            25.,
                            55.,
                            w - 50.,
                            32.,
                            14.,
                            false,
                            0,
                            SUB,
                        );
                        c.rect(24., 93., w - 48., 43., 8., 0xffb7cfdc);
                        c.rect(25., 94., w - 50., 41., 7., 0xffffffff);
                        ui.region(Action::Edit, 25., 94., w - 50., 41.);
                        let on = self.direct_choice;
                        let hovered = ui.region(Action::Direct, 24., 141., w - 48., 38.);
                        c.rect(
                            26.,
                            153.,
                            17.,
                            17.,
                            4.,
                            if on || hovered { BLUE } else { 0xff7894a8 },
                        );
                        if on {
                            c.icon("check", 27., 154., 15., WHITE);
                        } else {
                            c.rect(27., 154., 15., 15., 3., WHITE);
                        }
                        c.text(
                            "仅本次磁力播放直连（Wi-Fi 或有线网络）",
                            53.,
                            144.,
                            w - 80.,
                            34.,
                            14.,
                            true,
                            0,
                            INK,
                        );
                        c.text(
                            if on {
                                "直连会向 BT 节点公开真实出口 IP。其他应用仍按原网络连接。"
                            } else {
                                "默认跟随系统网络。请仅播放有权使用的内容，对端可见出口 IP。"
                            },
                            25.,
                            176.,
                            w - 50.,
                            28.,
                            13.,
                            false,
                            0,
                            if on { 0xffab4a2b } else { SUB },
                        );
                        ui.pill(Action::Cancel, "", "取消", w - 269., 233., 99., 42., false);
                        ui.pill(
                            Action::Start,
                            "play",
                            "开始播放",
                            w - 159.,
                            233.,
                            134.,
                            42.,
                            true,
                        );
                    } else if self.dialog == Dialog::Privacy {
                        for (i, s) in [
                            "只记住播放器音量，不保存播放历史、进度或播放列表。",
                            "本地播放不需要网络。磁力播放会连接其他节点。",
                            "返回首页、切换片源或退出后会清理磁力缓存。",
                            "若意外中断，下次启动会重试清理。",
                            "系统和其他应用可能另有独立记录。",
                        ]
                        .iter()
                        .enumerate()
                        {
                            c.text(
                                s,
                                25.,
                                63. + i as f32 * 31.,
                                w - 50.,
                                30.,
                                14.,
                                false,
                                0,
                                SUB,
                            )
                        }
                        ui.pill(
                            Action::Cancel,
                            "",
                            "知道了",
                            w - 134.,
                            232.,
                            109.,
                            43.,
                            true,
                        );
                    } else {
                        for (i, (a, b)) in [
                            ("打开视频", "Ctrl + O"),
                            ("磁力链接", "Ctrl + M"),
                            ("播放 / 暂停", "空格"),
                            ("全屏", "F / 双击"),
                            ("退出全屏", "Esc"),
                            ("播放列表", "L"),
                            ("快退 / 快进", "← / →"),
                            ("音量 / 静音", "↑ ↓ / M"),
                            ("顺逆时针旋转", "R / Shift + R"),
                            ("还原方向", "0"),
                            ("上一集 / 下一集", "PgUp / PgDn"),
                            ("字幕 / 音轨", "S / A"),
                            ("返回首页", "Ctrl + W"),
                            ("退出", "Alt + F4"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            let x = 25. + (i % 2) as f32 * 238.;
                            let y = 58. + (i / 2) as f32 * 31.;
                            c.text(a, x, y, 111., 31., 13., false, 0, SUB);
                            c.text(b, x + 110., y, 104., 31., 13., true, 2, BLUE);
                        }
                    }
                }
                NOTE => {
                    c.clear(0xff172633);
                    c.text(&self.status(), 10., 0., w - 20., h, 14., false, 1, WHITE);
                }
                _ => {}
            }
            if c.end() {
                self.panes[idx].target = Some(c)
            }
        }
    }
}
struct Ui<'a> {
    c: &'a Canvas,
    hits: &'a mut Vec<Hit>,
    mouse: (f32, f32),
    ox: f32,
    oy: f32,
}
impl Ui<'_> {
    fn region(&mut self, a: Action, x: f32, y: f32, w: f32, h: f32) -> bool {
        let x = x + self.ox;
        let y = y + self.oy;
        self.hits.push((a, x, y, w, h));
        self.mouse.0 >= x && self.mouse.0 < x + w && self.mouse.1 >= y && self.mouse.1 < y + h
    }
    fn frame(&mut self, w: f32, restore: bool, light: bool) {
        for (i, (a, name)) in [
            (Action::Exit, "x"),
            (Action::Max, if restore { "copy" } else { "square" }),
            (Action::Min, "minus"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = w - 50. - i as f32 * 41.;
            let over = self.region(a, x, 0., if i == 0 { 50. } else { 41. }, 46.);
            if over {
                self.c.rect(
                    x,
                    7.,
                    40.,
                    37.,
                    8.,
                    if i == 0 {
                        0xffd44458
                    } else if light {
                        0x12133756
                    } else {
                        0x22ffffff
                    },
                )
            }
            self.c.icon(
                name,
                x + 12.,
                18.,
                16.,
                if over && i == 0 || !light { WHITE } else { INK },
            );
        }
    }
    fn icon(&mut self, a: Action, name: &str, x: f32, y: f32, s: f32, enabled: bool) {
        let over = enabled && self.region(a, x - 19., y - 19., 38., 38.);
        if over {
            self.c.rect(x - 19., y - 19., 38., 38., 8., 0x21ffffff)
        }
        self.c.icon(
            name,
            x - s / 2.,
            y - s / 2.,
            s,
            if enabled { WHITE } else { 0x50ffffff },
        );
    }
    fn foot(&mut self, a: Action, name: &str, label: &str, x: f32, y: f32, w: f32) {
        let fg = if self.region(a, x, y, w, 36.) {
            BLUE
        } else {
            SUB
        };
        self.c.icon(name, x + 5., y + 10., 17., fg);
        self.c
            .text(label, x + 30., y, w - 30., 36., 13., false, 0, fg)
    }
    #[allow(clippy::too_many_arguments)]
    fn pill(
        &mut self,
        a: Action,
        icon: &str,
        label: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        primary: bool,
    ) {
        let on = self.region(a, x, y, w, h);
        let fg = if primary { WHITE } else { INK };
        self.c.rect(
            x,
            y,
            w,
            h,
            12.,
            if primary {
                if on {
                    0xff046577
                } else {
                    BLUE
                }
            } else {
                0xffbfd5e0
            },
        );
        if !primary {
            self.c.rect(
                x + 1.,
                y + 1.,
                w - 2.,
                h - 2.,
                11.,
                if on { 0xffffffff } else { 0xfff6fbfe },
            );
        }
        if !icon.is_empty() {
            self.c
                .icon(icon, x + w / 2. - 46., y + h / 2. - 10., 20., fg)
        }
        self.c.text(
            label,
            x + if icon.is_empty() { 0. } else { 14. },
            y,
            w,
            h,
            15.,
            true,
            1,
            fg,
        )
    }
}

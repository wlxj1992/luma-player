//! Thin Windows boundary. Window procedures queue input, avoiding re-entrant borrows of the player.
use std::{
    cell::RefCell,
    collections::VecDeque,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::*, Memory::*, Registry::*, Threading::*},
        UI::{
            Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
};
pub const TOP: i32 = 1;
pub const BAR: i32 = 2;
pub const SIDE: i32 = 3;
pub const CARD: i32 = 4;
pub const NOTE: i32 = 5;
pub const WAKE: u32 = WM_APP + 8;
const CLASS: *const u16 = w!("Luma.NativePlayer.2");
const TAG: usize = 0x4c554d41;
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn window_text(hwnd: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}
pub fn alert(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            w!("Luma"),
            MB_ICONERROR | MB_OK,
        );
    }
}
pub struct Owner(HANDLE);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
fn created() -> u64 {
    unsafe {
        let mut ft: FILETIME = zeroed();
        GetProcessTimes(
            GetCurrentProcess(),
            &mut ft,
            &mut zeroed(),
            &mut zeroed(),
            &mut zeroed(),
        );
        ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
    }
}
pub fn single(path: &str) -> Result<Option<Owner>, String> {
    unsafe {
        let h = CreateMutexW(null(), 0, w!("Local\\Luma.Player.Session.v2"));
        if h.is_null() {
            return Err("无法初始化窗口。".into());
        }
        let until = Instant::now() + Duration::from_secs(12);
        let s = wide(path);
        let data = COPYDATASTRUCT {
            dwData: TAG,
            cbData: (s.len() * 2) as u32,
            lpData: s.as_ptr() as _,
        };
        let stamp = created();
        loop {
            match WaitForSingleObject(h, 0) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => return Ok(Some(Owner(h))),
                WAIT_TIMEOUT => {}
                _ => break,
            }
            let wnd = FindWindowW(CLASS, null());
            if !wnd.is_null() && IsWindowVisible(wnd) != 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(wnd, &mut pid);
                if pid != 0 {
                    AllowSetForegroundWindow(pid);
                }
                let mut reply = 0;
                if SendMessageTimeoutW(
                    wnd,
                    WM_COPYDATA,
                    stamp as usize,
                    &data as *const _ as isize,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    1200,
                    &mut reply,
                ) != 0
                    && reply == 1
                {
                    CloseHandle(h);
                    return Ok(None);
                }
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        CloseHandle(h);
        Err("正在运行的 Luma 暂时没有响应。".into())
    }
}
#[derive(Debug)]
pub enum Msg {
    Repaint,
    Layout,
    Exit,
    File(String, u64),
    Key(u16, bool, bool),
    Down,
    Up,
    Double,
    Menu,
    Wheel(i32),
    Move,
    Tick,
    Cancel,
}
thread_local! {static EVENTS:RefCell<VecDeque<Msg>>=const{RefCell::new(VecDeque::new())};static FULL:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
pub fn fullscreen(value: bool) {
    FULL.set(value)
}
pub fn push(e: Msg) {
    EVENTS.with_borrow_mut(|events| events.push_back(e))
}
pub fn next() -> Option<Msg> {
    EVENTS.with_borrow_mut(|events| events.pop_front())
}
pub fn held(k: u16) -> bool {
    unsafe { GetKeyState(k as i32) < 0 }
}
pub fn shift(p: isize) -> (i32, i32) {
    (p as i16 as i32, (p >> 16) as i16 as i32)
}
pub fn area(h: HWND) -> RECT {
    unsafe {
        let mut r = zeroed();
        GetClientRect(h, &mut r);
        r
    }
}
pub fn bounds(h: HWND) -> RECT {
    unsafe {
        let mut r = zeroed();
        GetWindowRect(h, &mut r);
        r
    }
}
pub fn monitor(h: HWND) -> MONITORINFO {
    unsafe {
        let mut i: MONITORINFO = zeroed();
        i.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i);
        i
    }
}
pub fn cursor() -> POINT {
    unsafe {
        let mut p = zeroed();
        GetCursorPos(&mut p);
        p
    }
}
pub fn local(h: HWND) -> POINT {
    unsafe {
        let mut p = cursor();
        ScreenToClient(h, &mut p);
        p
    }
}
pub fn drop_file(h: HDROP) -> String {
    unsafe {
        let mut b = vec![0; 32769];
        let len = DragQueryFileW(h, 0, b.as_mut_ptr(), 32768);
        DragFinish(h);
        String::from_utf16_lossy(&b[..len as usize])
    }
}
pub fn clipboard(hwnd: HWND) -> String {
    unsafe {
        let mut s = String::new();
        if OpenClipboard(hwnd) != 0 {
            let m = GetClipboardData(13);
            if !m.is_null() {
                let text = GlobalLock(m) as *const u16;
                if !text.is_null() {
                    let buf = std::slice::from_raw_parts(text, (GlobalSize(m) / 2).min(65536));
                    s = String::from_utf16_lossy(
                        &buf[..buf.iter().position(|&a| a == 0).unwrap_or(buf.len())],
                    );
                    GlobalUnlock(m);
                }
            }
            CloseClipboard();
        }
        s
    }
}
pub fn volume() -> i32 {
    unsafe {
        let mut v = 70u32;
        let mut n = 4u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Luma\\Player"),
            w!("Volume"),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut v as *mut _ as _,
            &mut n,
        ) == 0
            && v <= 100
        {
            v as i32
        } else {
            70
        }
    }
}
pub fn save_volume(v: i32) {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Luma\\Player"),
            w!("Volume"),
            REG_DWORD,
            &v as *const _ as _,
            4,
        );
    }
}
pub fn choose(hwnd: HWND, sub: bool) -> Option<String> {
    unsafe {
        let mut b = vec![0u16; 32768];
        let mut f: OPENFILENAMEW = zeroed();
        let kinds = if sub {
            "字幕文件\0*.srt;*.ass;*.ssa;*.vtt;*.sub;*.idx;*.sup;*.smi;*.lrc\0所有文件\0*.*\0"
                .to_owned()
        } else {
            format!(
                "视频文件\0{}\0所有文件\0*.*\0",
                crate::media::VIDEO
                    .split_whitespace()
                    .map(|x| format!("*.{x}"))
                    .collect::<Vec<_>>()
                    .join(";")
            )
        };
        let filter = wide(&kinds);
        f.lStructSize = size_of::<OPENFILENAMEW>() as _;
        f.hwndOwner = hwnd;
        f.lpstrFile = b.as_mut_ptr();
        f.nMaxFile = b.len() as _;
        f.lpstrTitle = if sub {
            w!("载入字幕")
        } else {
            w!("打开视频")
        };
        f.lpstrFilter = filter.as_ptr();
        f.nFilterIndex = 1;
        f.Flags = OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut f) != 0 {
            Some(String::from_utf16_lossy(
                &b[..b.iter().position(|&x| x == 0).unwrap_or(b.len())],
            ))
        } else {
            None
        }
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COPYDATA if lp != 0 => {
            let d = &*(lp as *const COPYDATASTRUCT);
            if d.dwData != TAG
                || d.cbData < 2
                || d.cbData > 65536
                || d.cbData % 2 != 0
                || d.lpData.is_null()
            {
                return 0;
            }
            let b = std::slice::from_raw_parts(d.lpData as *const u16, (d.cbData / 2) as usize);
            if b.last() != Some(&0) {
                return 0;
            }
            let path = String::from_utf16_lossy(&b[..b.len() - 1]);
            if path.contains('\0') {
                return 0;
            }
            push(Msg::File(path, wp as u64));
            PostMessageW(hwnd, WAKE, 0, 0);
            return 1;
        }
        WM_DROPFILES => push(Msg::File(drop_file(wp as _), 0)),
        WM_CLOSE => push(Msg::Exit),
        WM_TIMER => push(Msg::Tick),
        WM_PAINT => {
            let mut ps = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            push(Msg::Repaint);
        }
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => push(Msg::Move),
        WM_LBUTTONDOWN => push(Msg::Down),
        WM_LBUTTONUP => push(Msg::Up),
        WM_LBUTTONDBLCLK => push(Msg::Double),
        WM_RBUTTONUP => push(Msg::Menu),
        WM_CANCELMODE | WM_CAPTURECHANGED => push(Msg::Cancel),
        WM_MOUSEWHEEL => push(Msg::Wheel((wp >> 16) as i16 as i32)),
        WM_KEYDOWN => push(Msg::Key(wp as u16, held(VK_CONTROL), held(VK_SHIFT))),
        WM_GETMINMAXINFO => {
            let mm = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            mm.ptMinTrackSize = POINT {
                x: 660 * dpi / 96,
                y: 390 * dpi / 96,
            };
            let m = monitor(hwnd);
            let r = m.rcWork;
            mm.ptMaxPosition = POINT {
                x: r.left - m.rcMonitor.left,
                y: r.top - m.rcMonitor.top,
            };
            mm.ptMaxSize = POINT {
                x: r.right - r.left,
                y: r.bottom - r.top,
            };
            return 0;
        }
        WM_NCHITTEST
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD == 0
                && !FULL.get()
                && IsZoomed(hwnd) == 0 =>
        {
            let r = bounds(hwnd);
            let (x, y) = shift(lp);
            let b = (GetDpiForWindow(hwnd) * 6 / 96) as i32;
            if x >= r.right - b * 8 && y < r.top + b * 7 {
                return HTCLIENT as _;
            }
            return match (
                x < r.left + b,
                x >= r.right - b,
                y < r.top + b,
                y >= r.bottom - b,
            ) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => HTCLIENT,
            } as isize;
        }
        WM_SIZE | WM_DISPLAYCHANGE => push(Msg::Layout),
        WM_DPICHANGED => {
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD == 0 {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                push(Msg::Layout)
            }
        }
        WM_SETCURSOR if (lp & 0xffff) == HTCLIENT as isize => return 1,
        WAKE => {}
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
pub unsafe fn make_window() -> HWND {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let h = GetModuleHandleW(null());
    let mut wc: WNDCLASSW = zeroed();
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = h;
    wc.hIcon = LoadIconW(h, 1 as _);
    wc.lpszClassName = CLASS;
    RegisterClassW(&wc);
    wc.lpszClassName = w!("Luma.Control");
    RegisterClassW(&wc);
    let dpi = GetDpiForSystem() as i32;
    let work = monitor(null_mut()).rcWork;
    let (w, hg) = (work.right - work.left, work.bottom - work.top);
    let width = (1152 * dpi / 96)
        .min(w * 79 / 100)
        .min(hg * 137 / 100)
        .max(660);
    let height = width * 9 / 16;
    let hwnd = CreateWindowExW(
        WS_EX_ACCEPTFILES,
        CLASS,
        w!("Luma"),
        WS_POPUP | WS_CLIPCHILDREN | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
        work.left + (w - width) / 2,
        work.top + (hg - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        h,
        null(),
    );
    SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
    hwnd
}
pub unsafe fn child(main: HWND, id: i32) -> HWND {
    let mut style = WS_CHILD | WS_CLIPCHILDREN;
    let class = match id {
        0 => {
            style |= WS_DISABLED | WS_CLIPSIBLINGS;
            w!("STATIC")
        }
        6 => {
            style |= ES_AUTOHSCROLL as u32 | WS_TABSTOP;
            w!("EDIT")
        }
        _ => {
            style |= WS_CLIPSIBLINGS;
            w!("Luma.Control")
        }
    };
    let wnd = CreateWindowExW(
        0,
        class,
        null(),
        style,
        0,
        0,
        1,
        1,
        main,
        id as _,
        GetModuleHandleW(null()),
        null(),
    );
    SetWindowPos(
        wnd,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE,
    );
    wnd
}
pub fn popup(hwnd: HWND, items: &[(u32, String, bool)]) -> u32 {
    unsafe {
        let menu = CreatePopupMenu();
        for (i, label, checked) in items {
            let flags = if *i == 0 {
                MF_SEPARATOR
            } else if *checked {
                MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, *i as usize, wide(label).as_ptr());
        }
        let pt = cursor();
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        id as u32
    }
}

// Scope the optional setup helper and its curl child to this player process.
// Closing the main window must not wait for network retry timeouts.
pub struct Installer {
    child: std::process::Child,
    job: HANDLE,
    stage: std::path::PathBuf,
}
impl Installer {
    pub fn start(dir: &std::path::Path) -> Option<Self> {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows_sys::Win32::System::JobObjects::*;
        let mut child = std::process::Command::new(dir.join("luma-setup.exe"))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        let job = unsafe {
            let job = CreateJobObjectW(null(), null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if job.is_null()
                || SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as _,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as _,
                ) == 0
                || AssignProcessToJobObject(job, child.as_raw_handle()) == 0
            {
                if !job.is_null() {
                    CloseHandle(job);
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            job
        };
        let stage = dir.join(format!(".luma-decoder-{}.tmp", child.id()));
        Some(Self { child, job, stage })
    }
    pub fn finished(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(status.success()),
            Err(_) => Some(false),
        }
    }
}
impl Drop for Installer {
    fn drop(&mut self) {
        let cancel = self.finished().is_none();
        unsafe {
            CloseHandle(self.job);
        }
        if cancel {
            let _ = self.child.wait();
            let _ = std::fs::remove_file(&self.stage);
        }
    }
}

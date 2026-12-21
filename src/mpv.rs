//! A single owner of a libmpv 2.x client, including the DLL that backs it.
//! ABI definitions follow mpv's include/mpv/client.h. No link-time SDK needed.

use libloading::os::windows::{
    Library, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

type Handle = *mut c_void;
type Text = *const c_char;

#[repr(C)]
struct RawEvent {
    kind: i32,
    error: i32,
    userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct EndFile {
    reason: i32,
    error: i32,
    id: i64,
    insert_id: i64,
    insert_count: i32,
}

#[repr(C)]
union Value {
    integer: i64,
    list: *const NodeList,
}

#[repr(C)]
struct Node {
    value: Value,
    format: i32,
}

#[repr(C)]
struct NodeList {
    count: i32,
    values: *const Node,
    keys: *const Text,
}

const FORMAT_FLAG: i32 = 3;
const FORMAT_INT64: i32 = 4;
const FORMAT_DOUBLE: i32 = 5;
const FORMAT_NODE_MAP: i32 = 8;

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+
            _dll: Library,
        }

        impl Api {
            fn load() -> Result<Self, String> {
                let file = std::env::current_exe()
                    .map_err(|_| "无法定位播放器目录")?
                    .with_file_name("libmpv-2.dll");
                // Restrict dependent DLL lookup to the application and System32.
                unsafe {
                    let dll = Library::load_with_flags(
                        file, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                    ).map_err(|_| "无法加载 libmpv-2.dll，请将完整的播放器压缩包解压到同一目录。")?;
                    let api = Self {
                        $($name: *dll.get(concat!("mpv_", stringify!($name), "\0").as_bytes())
                            .map_err(|_| "播放引擎接口不匹配，请使用随附的解码库。")?,)+
                        _dll: dll,
                    };
                    if (api.client_api_version)() >> 16 != 2 {
                        return Err("播放引擎版本不匹配".into());
                    }
                    Ok(api)
                }
            }
        }
    };
}

api! {
    client_api_version() -> u32;
    create() -> Handle;
    initialize(Handle) -> i32;
    terminate_destroy(Handle);
    set_option_string(Handle, Text, Text) -> i32;
    set_property_string(Handle, Text, Text) -> i32;
    get_property_string(Handle, Text) -> *mut c_char;
    get_property(Handle, Text, i32, *mut c_void) -> i32;
    command_ret(Handle, *const Text, *mut Node) -> i32;
    free_node_contents(*mut Node);
    wait_event(Handle, f64) -> *const RawEvent;
    error_string(i32) -> Text;
    free(*mut c_void);
}

#[derive(Debug)]
pub enum Event {
    Loaded(i64),
    Playing(i64),
    Ended(i64, i32),
    Shutdown,
}

pub struct Mpv {
    api: Api,
    handle: Handle,
    started: Cell<i64>,
}

// SAFETY: libmpv's initialized client can be transferred to a different
// thread. Cell deliberately makes Mpv !Sync: only one event consumer is valid.
unsafe impl Send for Mpv {}

impl Mpv {
    pub fn new(hwnd: isize, volume: i32) -> Result<Self, String> {
        if hwnd == 0 || hwnd == -1 {
            return Err("无效的视频窗口".into());
        }
        let api = Api::load()?;
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("无法创建播放引擎".into());
        }
        let mp = Self {
            api,
            handle,
            started: Cell::new(-1),
        };
        // mpv expects the unsigned low 32 bits of a Win32 HWND, even on x64.
        mp.option("wid", &(hwnd as u32).to_string())?;
        mp.option("volume", &volume.clamp(0, 100).to_string())?;
        for (key, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("osc", "no"),
            ("ytdl", "no"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("input-builtin-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("input-cursor", "no"),
            ("window-dragging", "no"),
            ("drag-and-drop", "no"),
            ("taskbar-progress", "no"),
            ("media-controls", "no"),
            ("osd-level", "0"),
            ("osd-bar", "no"),
            ("load-unsafe-playlists", "no"),
            ("access-references", "no"),
            ("resume-playback", "no"),
            ("save-position-on-quit", "no"),
            ("save-watch-history", "no"),
            ("write-filename-in-watch-later-config", "no"),
            ("cache-on-disk", "no"),
            ("gpu-shader-cache", "no"),
            ("icc-cache", "no"),
            ("vo", "gpu,direct3d"),
            ("gpu-context", "d3d11"),
            // A blit-model swap chain respects overlapping Win32 control HWNDs.
            ("d3d11-flip", "no"),
            ("hwdec", "auto-safe"),
            // The host stays hidden until playback. Warm the swap chain on
            // the initialization thread while the user browses the home UI.
            ("force-window", "immediate"),
            ("idle", "yes"),
            ("keep-open", "no"),
            ("volume-max", "100"),
            ("cache", "auto"),
            ("cache-secs", "24"),
            ("demuxer-max-bytes", "64MiB"),
            ("demuxer-max-back-bytes", "24MiB"),
            ("network-timeout", "125"),
            ("http-proxy", ""),
            ("sub-auto", "exact"),
            ("sub-font", "Microsoft YaHei UI"),
            ("sub-font-size", "38"),
            ("sub-margin-y", "36"),
            ("audio-file-auto", "no"),
            ("alang", "zh,chi,zho,cmn,en,eng"),
            ("slang", "zh,chi,zho,chs,cht,en,eng"),
        ] {
            mp.option(key, value)?;
        }
        mp.check(unsafe { (mp.api.initialize)(mp.handle) })?;
        Ok(mp)
    }

    fn check(&self, status: i32) -> Result<(), String> {
        if status < 0 {
            let message = unsafe { CStr::from_ptr((self.api.error_string)(status)) };
            Err(message.to_string_lossy().into_owned())
        } else {
            Ok(())
        }
    }

    fn option(&self, key: &str, value: &str) -> Result<(), String> {
        let name = CString::new(key).map_err(|_| "无效的播放选项")?;
        let val = CString::new(value).map_err(|_| "无效的播放选项")?;
        self.check(unsafe {
            (self.api.set_option_string)(self.handle, name.as_ptr(), val.as_ptr())
        })
        .map_err(|err| format!("引擎选项 {key} 设置失败 ({err})"))
    }

    fn run(&self, args: &[&str], result: *mut Node) -> Result<(), String> {
        if args.is_empty() {
            return Err("空播放指令".into());
        }
        // Use pre-split UTF-8 arguments, never input.conf command strings.
        let strings: Vec<_> = args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<Result<_, _>>()
            .map_err(|_| "无效的播放指令")?;
        let mut argv: Vec<_> = strings.iter().map(|s| s.as_ptr()).collect();
        argv.push(ptr::null());
        self.check(unsafe { (self.api.command_ret)(self.handle, argv.as_ptr(), result) })
    }

    pub fn load(&self, source: &str) -> Result<i64, String> {
        let mut result = Node {
            format: 0,
            value: Value { integer: 0 },
        };
        self.run(&["loadfile", source, "replace"], &mut result)?;
        let mut id = None;
        // SAFETY: on success, a map owns count key/value pairs until free.
        unsafe {
            if result.format == FORMAT_NODE_MAP {
                let entries = &*result.value.list;
                for i in 0..entries.count as usize {
                    let key = CStr::from_ptr(*entries.keys.add(i));
                    let node = &*entries.values.add(i);
                    if key.to_bytes() == b"playlist_entry_id" && node.format == FORMAT_INT64 {
                        id = Some(node.value.integer);
                        break;
                    }
                }
            }
            (self.api.free_node_contents)(&mut result);
        }
        id.ok_or_else(|| "播放引擎未返回播放条目编号".into())
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        self.run(args, ptr::null_mut())
    }

    pub fn set(&self, key: &str, val: &str) {
        if let (Ok(key), Ok(val)) = (CString::new(key), CString::new(val)) {
            unsafe { (self.api.set_property_string)(self.handle, key.as_ptr(), val.as_ptr()) };
        }
    }

    pub fn get(&self, key: &str) -> String {
        let Ok(key) = CString::new(key) else {
            return String::new();
        };
        unsafe {
            let text = (self.api.get_property_string)(self.handle, key.as_ptr());
            if text.is_null() {
                return String::new();
            }
            let value = CStr::from_ptr(text).to_string_lossy().into_owned();
            (self.api.free)(text.cast());
            value
        }
    }

    pub fn number(&self, key: &str) -> f64 {
        let Ok(key) = CString::new(key) else {
            return 0.0;
        };
        let mut n = 0.0_f64;
        let status = unsafe {
            (self.api.get_property)(
                self.handle,
                key.as_ptr(),
                FORMAT_DOUBLE,
                ptr::addr_of_mut!(n).cast(),
            )
        };
        if status >= 0 && n.is_finite() {
            n
        } else {
            0.0
        }
    }

    pub fn flag(&self, key: &str) -> bool {
        let Ok(key) = CString::new(key) else {
            return false;
        };
        let mut n = 0_i32;
        let status = unsafe {
            (self.api.get_property)(
                self.handle,
                key.as_ptr(),
                FORMAT_FLAG,
                ptr::addr_of_mut!(n).cast(),
            )
        };
        status >= 0 && n != 0
    }

    pub fn poll(&self) -> Vec<Event> {
        let mut events = Vec::new();
        // mpv owns each payload only until the next call to wait_event.
        // FILE_LOADED carries no ID, so pair it with START_FILE in queue order.
        loop {
            let event = unsafe { &*(self.api.wait_event)(self.handle, 0.0) };
            match event.kind {
                0 => break,
                1 => {
                    events.push(Event::Shutdown);
                    break;
                }
                6 if !event.data.is_null() => {
                    self.started.set(unsafe { *event.data.cast::<i64>() });
                }
                7 if !event.data.is_null() => {
                    let end = unsafe { &*event.data.cast::<EndFile>() };
                    events.push(Event::Ended(end.id, end.reason));
                }
                8 => events.push(Event::Loaded(self.started.get())),
                21 => events.push(Event::Playing(self.started.get())),
                _ => {}
            }
        }
        events
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // The DLL must stay loaded through the last core and VO worker exit.
        unsafe { (self.api.terminate_destroy)(self.handle) };
    }
}

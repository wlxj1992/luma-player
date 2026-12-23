//! DPI-aware Direct2D canvas. Windows on the same UI thread share path
//! geometry and font formats, but their brushes belong to each render target.

use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows::{
    core::{w, Result as WinResult, PCWSTR},
    Foundation::Numerics::Matrix3x2,
    Win32::{
        Foundation::{HINSTANCE, HWND, RECT},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
                WICConvertBitmapSource,
            },
        },
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::{
            DestroyIcon, GetClientRect, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR,
        },
    },
};

#[path = "breeze.rs"]
mod breeze;

#[derive(Clone, Copy)]
enum Command {
    Move(f32, f32),
    Line(f32, f32),
    Arc(f32, f32, bool, bool, f32, f32),
    Curve(f32, f32, f32, f32, f32, f32),
    Close,
}
include!("../icons/lucide.rs");

fn color(value: u32) -> D2D1_COLOR_F {
    let [a, r, g, b] = value.to_be_bytes();
    D2D1_COLOR_F {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    }
}

fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn bounds(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn matrix(sx: f32, sy: f32, x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: sx,
        M12: 0.,
        M21: 0.,
        M22: sy,
        M31: x,
        M32: y,
    }
}

fn cubic(a: D2D_POINT_2F, b: D2D_POINT_2F, c: D2D_POINT_2F) -> D2D1_BEZIER_SEGMENT {
    D2D1_BEZIER_SEGMENT {
        point1: a,
        point2: b,
        point3: c,
    }
}

struct Resources {
    d2d: ID2D1Factory,
    write: IDWriteFactory,
    round: ID2D1StrokeStyle,
    icons: RefCell<HashMap<String, ID2D1PathGeometry>>,
    formats: RefCell<HashMap<(u32, bool, i32, bool), IDWriteTextFormat>>,
}

impl Resources {
    fn shared() -> WinResult<Rc<Self>> {
        thread_local! {
            static SHARED: RefCell<Weak<Resources>> = const { RefCell::new(Weak::new()) };
        }
        SHARED.with(|slot| {
            if let Some(existing) = slot.borrow().upgrade() {
                return Ok(existing);
            }
            let d2d: ID2D1Factory =
                unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
            let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
            let round = unsafe {
                d2d.CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.,
                        ..Default::default()
                    },
                    None,
                )?
            };
            let result = Rc::new(Self {
                d2d,
                write,
                round,
                icons: RefCell::default(),
                formats: RefCell::default(),
            });
            *slot.borrow_mut() = Rc::downgrade(&result);
            Ok(result)
        })
    }

    fn format(
        &self,
        size: f32,
        bold: bool,
        align: i32,
        latin: bool,
    ) -> WinResult<IDWriteTextFormat> {
        let key = (size.to_bits(), bold, align, latin);
        if let Some(cached) = self.formats.borrow().get(&key) {
            return Ok(cached.clone());
        }
        let family = if latin {
            w!("Segoe UI")
        } else {
            w!("Microsoft YaHei UI")
        };
        let weight = match (bold, latin, size >= 32.) {
            (false, _, _) => DWRITE_FONT_WEIGHT_NORMAL,
            (true, true, false) => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            _ => DWRITE_FONT_WEIGHT_BOLD,
        };
        let fmt = unsafe {
            let fmt = self.write.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            fmt.SetTextAlignment(match align {
                1 => DWRITE_TEXT_ALIGNMENT_CENTER,
                2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            })?;
            let marker = self.write.CreateEllipsisTrimmingSign(&fmt)?;
            fmt.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &marker,
            )?;
            fmt
        };
        self.formats.borrow_mut().insert(key, fmt.clone());
        Ok(fmt)
    }

    fn icon(&self, name: &str) -> WinResult<ID2D1PathGeometry> {
        if let Some(cached) = self.icons.borrow().get(name) {
            return Ok(cached.clone());
        }
        let mut open = false;
        // Exactly one EndFigure per BeginFigure, including unclosed SVG paths.
        let geometry = unsafe {
            let geometry = self.d2d.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            for &op in glyph(name) {
                match op {
                    Command::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_HOLLOW);
                        open = true;
                    }
                    Command::Line(x, y) => sink.AddLine(pt(x, y)),
                    Command::Close => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    Command::Curve(x1, y1, x2, y2, x3, y3) => {
                        sink.AddBezier(&cubic(pt(x1, y1), pt(x2, y2), pt(x3, y3)))
                    }
                    Command::Arc(width, height, large, cw, x, y) => {
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: pt(x, y),
                            size: D2D_SIZE_F { width, height },
                            rotationAngle: 0.,
                            sweepDirection: if cw {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        })
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            geometry
        };
        self.icons
            .borrow_mut()
            .insert(name.to_owned(), geometry.clone());
        Ok(geometry)
    }
}

// Read the same icon group that Windows uses for the executable. A private
// HICON avoids LR_SHARED returning a cached, smaller window-class icon.
fn logo_source(pixels: i32) -> WinResult<windows::Win32::Graphics::Imaging::IWICBitmapSource> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let module = GetModuleHandleW(None)?;
        let handle = LoadImageW(
            HINSTANCE(module.0),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            pixels,
            pixels,
            LR_DEFAULTCOLOR,
        )?;
        let icon = HICON(handle.0);
        let bitmap = factory.CreateBitmapFromHICON(icon);
        let _ = DestroyIcon(icon);
        WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &bitmap?)
    }
}

pub struct Canvas {
    resources: Rc<Resources>,
    target: ID2D1HwndRenderTarget,
    ink: ID2D1SolidColorBrush,
    size: D2D_SIZE_U,
    dpi: f32,
    valid: bool,
    background: OnceCell<breeze::Breeze>,
    logos: [OnceCell<Option<ID2D1Bitmap>>; 2],
}

impl Canvas {
    pub fn new(hwnd: isize) -> Result<Self, String> {
        Self::init(HWND(hwnd as *mut _)).map_err(|err| err.to_string())
    }

    fn init(hwnd: HWND) -> WinResult<Self> {
        let resources = Resources::shared()?;
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(hwnd, &mut rect)?;
        }
        let size = D2D_SIZE_U {
            width: rect.right.max(1) as u32,
            height: rect.bottom.max(1) as u32,
        };
        let target = unsafe {
            resources.d2d.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    // Avoid opening a second GPU device for the chrome. mpv
                    // owns the hardware video output in a separate HWND.
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: size,
                    presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
                },
            )?
        };
        unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        let ink = unsafe { target.CreateSolidColorBrush(&color(0xff000000), None)? };
        Ok(Self {
            resources,
            target,
            ink,
            size,
            dpi: 96.,
            valid: true,
            background: OnceCell::new(),
            logos: Default::default(),
        })
    }

    pub fn begin(&mut self, width: u32, height: u32, scale: f32) {
        let requested = D2D_SIZE_U {
            width: width.max(1),
            height: height.max(1),
        };
        let dpi = 96. * scale.max(0.25);
        unsafe {
            if self.size != requested {
                self.valid = self.target.Resize(&requested).is_ok();
                self.size = requested;
            }
            if self.dpi != dpi {
                self.target.SetDpi(dpi, dpi);
                self.dpi = dpi;
            }
            self.target.BeginDraw();
        }
    }

    pub fn end(&mut self) -> bool {
        unsafe { self.target.EndDraw(None, None).is_ok() && self.valid }
    }

    fn brush(&self, c: u32) -> &ID2D1SolidColorBrush {
        unsafe {
            self.ink.SetColor(&color(c));
        }
        &self.ink
    }

    pub fn clear(&self, c: u32) {
        unsafe {
            self.target.Clear(Some(&color(c)));
        }
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, c: u32) {
        if w <= 0. || h <= 0. {
            return;
        }
        let rect = bounds(x, y, w, h);
        let r = radius.min(w * 0.5).min(h * 0.5);
        unsafe {
            if r <= 0. {
                self.target.FillRectangle(&rect, self.brush(c));
            } else {
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect,
                        radiusX: r,
                        radiusY: r,
                    },
                    self.brush(c),
                );
            }
        }
    }

    pub fn circle(&self, x: f32, y: f32, r: f32, c: u32) {
        if r <= 0. {
            return;
        }
        unsafe {
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(x, y),
                    radiusX: r,
                    radiusY: r,
                },
                self.brush(c),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        bold: bool,
        align: i32,
        c: u32,
    ) {
        if text.is_empty() || w <= 0. || h <= 0. || size <= 0. {
            return;
        }
        let Ok(fmt) = self.resources.format(size, bold, align, text.is_ascii()) else {
            return;
        };
        let chars: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.target.DrawText(
                &chars,
                &fmt,
                &bounds(x, y, w, h),
                self.brush(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn icon(&self, name: &str, x: f32, y: f32, size: f32, c: u32) {
        if size <= 0. {
            return;
        }
        let Ok(path) = self.resources.icon(name) else {
            return;
        };
        let s = size / 24.;
        unsafe {
            self.target.SetTransform(&matrix(s, s, x, y));
            self.target
                .DrawGeometry(&path, self.brush(c), 2., &self.resources.round);
            self.target.SetTransform(&matrix(1., 1., 0., 0.));
        }
    }

    pub fn logo(&self, x: f32, y: f32, size: f32) {
        // Lazy creation keeps local video startup free of logo decoding.
        // Bitmap lifetimes are tied to this render target, like the brushes.
        let large = size > 48.;
        let texture = self.logos[large as usize].get_or_init(|| {
            let source = logo_source(if large { 128 } else { 48 }).ok()?;
            unsafe { self.target.CreateBitmapFromWicBitmap(&source, None).ok() }
        });
        if let Some(bitmap) = texture {
            unsafe {
                self.target.DrawBitmap(
                    bitmap,
                    Some(&bounds(x, y, size, size)),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            self.icon("play", x, y, size, 0xff047a8d);
        }
    }

    pub fn background(&self, w: f32, h: f32, phase: f32) {
        self.clear(0xfff4f9fc);
        if w <= 0. || h <= 0. {
            return;
        }
        if self.background.get().is_none() {
            let Ok(scene) = breeze::Breeze::new(&self.target) else {
                return;
            };
            let _ = self.background.set(scene);
        }
        if let Some(scene) = self.background.get() {
            unsafe {
                self.target
                    .SetTransform(&matrix(w / 1200., h / 675., 0., 0.));
            }
            let _ = scene.paint(self, w, phase);
            unsafe {
                self.target.SetTransform(&matrix(1., 1., 0., 0.));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_logo_has_transparent_edges_and_play_cutout() -> WinResult<()> {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let result = (|| -> WinResult<()> {
            for size in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
                let bitmap = logo_source(size)?;
                let (mut w, mut h) = (0, 0);
                unsafe { bitmap.GetSize(&mut w, &mut h)? };
                assert_eq!((w, h), (size as u32, size as u32));
                let mut data = vec![0; (4 * w * h) as usize];
                unsafe { bitmap.CopyPixels(std::ptr::null(), 4 * w, &mut data)? };
                let alpha = |x: u32, y: u32| data[((y * w + x) * 4 + 3) as usize];
                assert!(
                    alpha(0, 0) < 8 && alpha(w / 2, h / 2) < 40,
                    "alpha at {size}px"
                );
                assert!(alpha(w / 5, h / 2) > 200, "ribbon at {size}px");
            }
            Ok(())
        })();
        unsafe { CoUninitialize() };
        result
    }

    #[test]
    fn lucide_paths_fit_their_viewport() -> WinResult<()> {
        let resources = Resources::shared()?;
        let names = "clapperboard play pause skip-back skip-forward folder-open magnet \
                     volume-2 volume-x list-video rotate-cw maximize minimize x minus square \
                     copy arrow-left keyboard shield-check captions check chevron-right \
                     circle-help ellipsis film expand shrink";
        for name in names.split_whitespace() {
            let path = resources.icon(name)?;
            assert!(unsafe { path.GetSegmentCount()? } > 0, "{name}");
            let rect = unsafe { path.GetWidenedBounds(2., &resources.round, None, 0.1)? };
            assert!(
                rect.left >= 0.
                    && rect.top >= 0.
                    && rect.right <= 24.
                    && rect.bottom <= 24.
                    && rect.left < rect.right
                    && rect.top < rect.bottom,
                "{name} {rect:?}"
            );
        }
        Ok(())
    }
}

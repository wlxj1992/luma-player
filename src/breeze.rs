//! A looping set of cubic ribbons on a 1200 × 675 design grid.
//! The paths change with time. The gradient brushes live for the entire target.

use super::*;

type Point = D2D_POINT_2F;
type Linear = ID2D1LinearGradientBrush;

pub(super) struct Breeze {
    surface: OnceCell<Option<ID2D1BitmapRenderTarget>>,
    base: Linear,
    pools: [ID2D1RadialGradientBrush; 3],
    shine: Linear,
    layers: [Linear; 4],
    fade: [Linear; 2],
}

fn stops(rt: &ID2D1RenderTarget, colors: &[(f32, u32)]) -> WinResult<ID2D1GradientStopCollection> {
    let values: Vec<_> = colors
        .iter()
        .map(|&(position, c)| D2D1_GRADIENT_STOP {
            position,
            color: color(c),
        })
        .collect();
    unsafe { rt.CreateGradientStopCollection(&values, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
}

impl Breeze {
    pub(super) fn new(rt: &ID2D1RenderTarget) -> WinResult<Self> {
        let ramp = |from: Point, to: Point, colors: &[(f32, u32)]| unsafe {
            rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: from,
                    endPoint: to,
                },
                None,
                &stops(rt, colors)?,
            )
        };
        let glow = |x: f32, y: f32, r: f32, c: u32| unsafe {
            rt.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: pt(x, y),
                    gradientOriginOffset: pt(0., 0.),
                    radiusX: r,
                    radiusY: r,
                },
                None,
                &stops(rt, &[(0., c), (1., c & 0xffffff)])?,
            )
        };
        let mist = [(0., 0xa4f6fbfe), (0.55, 0x4af8fcff), (1., 0x00f8fcff)];
        Ok(Self {
            surface: OnceCell::new(),
            base: ramp(
                pt(50., 10.),
                pt(1150., 660.),
                &[
                    (0., 0xfff7fcff),
                    (0.30, 0xfff4f9fc),
                    (0.65, 0xffe6f4fb),
                    (1., 0xffdaedfb),
                ],
            )?,
            pools: [
                glow(1040., 50., 525., 0xadbffaff)?,
                glow(750., 350., 356., 0xaafffdf7)?,
                glow(1130., 460., 465., 0xa6b9ceff)?,
            ],
            shine: ramp(
                pt(360., 450.),
                pt(1190., 150.),
                &[
                    (0., 0x00ffffff),
                    (0.56, 0x9dffffff),
                    (0.83, 0xfaffffff),
                    (1., 0x70f7fbff),
                ],
            )?,
            layers: [
                ramp(
                    pt(883., 255.),
                    pt(1101., 367.),
                    &[
                        (0., 0x05ffffff),
                        (0.19, 0x89ffffff),
                        (0.52, 0x868ed2f7),
                        (0.84, 0x4299a7ed),
                        (1., 0x10b9b7fa),
                    ],
                )?,
                ramp(
                    pt(555., 337.),
                    pt(996., 615.),
                    &[
                        (0., 0x0df3fbff),
                        (0.21, 0x64b1f6f1),
                        (0.38, 0xc073ebdf),
                        (0.54, 0xab4cbad6),
                        (0.67, 0x8c7ba4ec),
                        (0.83, 0x8ed1ceff),
                        (1., 0x26fffffb),
                    ],
                )?,
                ramp(
                    pt(768., 294.),
                    pt(1136., 539.),
                    &[
                        (0., 0x05ffffff),
                        (0.26, 0xb4f4ffff),
                        (0.36, 0xce98f2f4),
                        (0.52, 0xb451d0e0),
                        (0.70, 0xaf5c9be9),
                        (0.88, 0x71889ee9),
                        (1., 0x10a3b4f7),
                    ],
                )?,
                ramp(
                    pt(738., 378.),
                    pt(930., 734.),
                    &[
                        (0., 0x15e7fffb),
                        (0.31, 0x61ddf6ff),
                        (0.5, 0xc4d9e4ff),
                        (0.74, 0xb1c9d9ff),
                        (0.92, 0x50f8ffff),
                        (1., 0x11ffffff),
                    ],
                )?,
            ],
            fade: [
                ramp(pt(200., 0.), pt(665., 0.), &mist)?,
                ramp(pt(200., 0.), pt(857., 0.), &mist)?,
            ],
        })
    }

    pub(super) fn paint(&self, cv: &Canvas, width: f32, phase: f32) -> WinResult<()> {
        // Cap work for decorative gradients on large displays. The interactive
        // layer, text and icons always render at native DPI.
        if u64::from(cv.size.width) * u64::from(cv.size.height) > 1_600_000 {
            let surface = self.surface.get_or_init(|| unsafe {
                cv.target
                    .CreateCompatibleRenderTarget(
                        Some(&D2D_SIZE_F {
                            width: 1200.,
                            height: 675.,
                        }),
                        Some(&D2D_SIZE_U {
                            width: 1200,
                            height: 675,
                        }),
                        None,
                        D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                    )
                    .ok()
            });
            if let Some(buffer) = surface {
                unsafe {
                    buffer.BeginDraw();
                }
                let pass = self.paint_into(cv, buffer, width, phase);
                unsafe {
                    if buffer.EndDraw(None, None).is_ok() && pass.is_ok() {
                        cv.target.DrawBitmap(
                            &buffer.GetBitmap()?,
                            Some(&bounds(0., 0., 1200., 675.)),
                            1.,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                        return Ok(());
                    }
                }
            }
        }
        self.paint_into(cv, &cv.target, width, phase)
    }

    fn paint_into(
        &self,
        cv: &Canvas,
        rt: &ID2D1RenderTarget,
        width: f32,
        phase: f32,
    ) -> WinResult<()> {
        let viewport = bounds(0., 0., 1200., 675.);
        unsafe {
            rt.FillRectangle(&viewport, &self.base);
            for pool in &self.pools {
                let p = pool.GetCenter();
                let r = pool.GetRadiusX();
                rt.FillRectangle(&bounds(p.x - r, p.y - r, r * 2., r * 2.), pool);
            }
        }
        let angle = phase * std::f32::consts::TAU;
        let (a, b) = angle.sin_cos();
        let c = (2. * angle - 0.97).sin();
        let d = (2. * angle + 0.56).cos();
        self.strand(
            cv,
            rt,
            0,
            0,
            [
                pt(340., 750.),
                pt(700., 680.),
                pt(827. + 38. * b, 476.),
                pt(934. + 30. * b, 229. + 20. * c),
                pt(1015., 40. + 22. * a),
                pt(1129. + 30. * a, 37.),
                pt(1260., 126. + 37. * b),
            ],
            [
                pt(340., 810.),
                pt(640., 770.),
                pt(905., 594.),
                pt(1070. + 50. * a, 322.),
                pt(1132., 238.),
                pt(1184., 152.),
                pt(1260., 165.),
            ],
        )?;
        let rise = 240. + 28. * b;
        self.strand(
            cv,
            rt,
            1,
            14,
            [
                pt(-85., 532. + 10. * a),
                pt(286., 688. + 32. * c),
                pt(480. + 34. * b, 626. + 49. * a),
                pt(615. + 21. * b, 430. + 25. * a),
                pt(703. + 36. * b, 297. + 15. * c),
                pt(717. + 35. * a, rise),
                pt(813. + 44. * a, rise),
                pt(977. + 23. * a, rise),
                pt(1030. + 18. * b, 492. + 24. * b),
                pt(1300., 335. + 34. * d),
            ],
            [
                pt(-85., 684.),
                pt(164., 740.),
                pt(432., 762.),
                pt(700., 531. + 46. * b),
                pt(781., 458. + 15. * a),
                pt(850. + 18. * a, 339. + 28. * d),
                pt(956. + 17. * d, 359. + 23. * c),
                pt(1049., 376. + 23. * c),
                pt(1188., 499.),
                pt(1300., 450. + 16. * a),
            ],
        )?;
        self.strand(
            cv,
            rt,
            2,
            7,
            [
                pt(-120., 567. + 24. * c),
                pt(273., 628. + 7. * b),
                pt(546., 776.),
                pt(837. + 38. * b, 411. + 39. * a),
                pt(959. + 58. * b, 252. + 22. * d),
                pt(1016. + 21. * b, 78. + 49. * a),
                pt(1282., 91. + 14. * a),
            ],
            [
                pt(-120., 630.),
                pt(253., 664.),
                pt(660., 778.),
                pt(951. + 22. * b, 512. + 33. * c),
                pt(1111., 367.),
                pt(1149., 211. + 23. * d),
                pt(1282., 198. + 33. * a),
            ],
        )?;
        self.strand(
            cv,
            rt,
            3,
            5,
            [
                pt(-95., 566. + 16. * c),
                pt(172., 622. + 12. * a),
                pt(487., 651. + 45. * a),
                pt(770. + 32. * b, 577. + 30. * b),
                pt(981. + 27. * b, 522. + 23. * c),
                pt(1090., 316. + 43. * a),
                pt(1280., 324. + 24. * c),
            ],
            [
                pt(-95., 640.),
                pt(191., 635.),
                pt(449., 667.),
                pt(690., 705.),
                pt(925., 738.),
                pt(1040., 698. + 43. * a),
                pt(1280., 596.),
            ],
        )?;
        unsafe {
            rt.FillRectangle(&viewport, &self.fade[usize::from(width <= 840.)]);
        }
        Ok(())
    }

    fn strand<const N: usize>(
        &self,
        cv: &Canvas,
        rt: &ID2D1RenderTarget,
        layer: usize,
        threads: usize,
        mut top: [Point; N],
        mut bottom: [Point; N],
    ) -> WinResult<()> {
        smooth(&mut top);
        smooth(&mut bottom);
        let factory = &cv.resources.d2d;
        unsafe {
            let fill = factory.CreatePathGeometry()?;
            let sink = fill.Open()?;
            sink.BeginFigure(top[0], D2D1_FIGURE_BEGIN_FILLED);
            trace(&sink, &top);
            sink.AddLine(bottom[N - 1]);
            for i in (0..N - 1).step_by(3).rev() {
                sink.AddBezier(&cubic(bottom[i + 2], bottom[i + 1], bottom[i]));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            rt.FillGeometry(&fill, &self.layers[layer], None);

            let edge = factory.CreatePathGeometry()?;
            let sink = edge.Open()?;
            line(&sink, &top);
            sink.Close()?;
            rt.DrawGeometry(&edge, &self.shine, 1.15, None);

            // Put all the fine highlights in one geometry per ribbon.
            if threads > 0 {
                let lines = factory.CreatePathGeometry()?;
                let sink = lines.Open()?;
                for i in 1..=threads {
                    let t = (i as f32 / (threads + 1) as f32).powf(1.55);
                    let branch: [Point; N] = std::array::from_fn(|j| {
                        let (a, b) = (top[j], bottom[j]);
                        pt(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y))
                    });
                    line(&sink, &branch);
                }
                sink.Close()?;
                rt.DrawGeometry(&lines, cv.brush(0x49ffffff), 0.7, None);
            }
        }
        Ok(())
    }
}

fn trace(sink: &ID2D1GeometrySink, points: &[Point]) {
    for seg in points[1..].chunks_exact(3) {
        unsafe {
            sink.AddBezier(&cubic(seg[0], seg[1], seg[2]));
        }
    }
}

fn line(sink: &ID2D1GeometrySink, points: &[Point]) {
    unsafe {
        sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_HOLLOW);
    }
    trace(sink, points);
    unsafe {
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
    }
}

// Collinear handles keep the animated cubic joins tangent-continuous.
fn smooth(path: &mut [Point]) {
    for k in (3..path.len() - 1).step_by(3) {
        let (a, p, b) = (path[k - 1], path[k], path[k + 1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = dx.hypot(dy).max(1.);
        let u = (p.x - a.x).hypot(p.y - a.y) / length;
        let v = (b.x - p.x).hypot(b.y - p.y) / length;
        path[k - 1] = pt(p.x - u * dx, p.y - u * dy);
        path[k + 1] = pt(p.x + v * dx, p.y + v * dy);
    }
}

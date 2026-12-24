//! The PowerUp sweep behind the onboarding intro: a palette pours down the window in OKLab under a soft mask, then is
//! blurred by 24 points and laid over a solid background. Everything in it is smooth and the blur is wide, so the CPU
//! works it out on a coarse grid each frame and GPUI scales the picture up. The same code draws it on every desktop.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Corners, IntoElement, Pixels, RenderImage, Styled, Window, canvas, px, size,
};

use crate::color;

/// How long the sweep runs; it holds its last frame after.
pub const DURATION: f32 = 3.75;
/// Standard deviation of the blur, in points.
const BLUR: f32 = 24.;
/// Grid cells across the widest picture; cells are never smaller than `MIN_CELL` points.
const MAX_COLUMNS: f32 = 160.;
const MIN_CELL: f32 = 6.;
/// Samples down each cell, so the pouring edge moves smoothly between cells.
const ROW_SAMPLES: usize = 4;

/// A palette and pace for the sweep.
#[derive(Clone, Debug)]
pub struct PowerUp {
    /// The palette in OKLab.
    palette: Vec<[f32; 3]>,
    speed: f32,
}

/// One frame: `width` × `height` cells of `cell` points, opaque BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub cell: f32,
    pub bgra: Vec<u8>,
}

impl PowerUp {
    /// `colors` are `#RRGGBB` stops in order; `speed` scales how fast the palette pours.
    pub fn new(colors: &[&str], speed: f32) -> Self {
        let palette = colors
            .iter()
            .map(|hex| {
                let c = color(hex);
                oklab([c.r, c.g, c.b])
            })
            .collect::<Vec<_>>();
        assert!(!palette.is_empty(), "a sweep needs at least one colour");
        Self { palette, speed }
    }

    /// The sweep `time` seconds in over a `width` × `height` point area: `background` (sRGB, 0–1) with the blurred
    /// sweep over it at `strength`.
    pub fn picture(
        &self,
        time: f32,
        width: f32,
        height: f32,
        background: [f32; 3],
        strength: f32,
    ) -> Picture {
        let cell = (width.max(height) / MAX_COLUMNS).max(MIN_CELL);
        let columns = (width / cell).ceil().max(1.) as usize;
        let rows = (height / cell).ceil().max(1.) as usize;
        let mut field = self.field(time, columns, rows, cell / width, cell / height);
        blur(&mut field, columns, rows, BLUR / cell);
        let mut bgra = Vec::with_capacity(columns * rows * 4);
        for [r, g, b, a] in field {
            let over = |c: f32, bg: f32| {
                ((c * strength + bg * (1. - a * strength)).clamp(0., 1.) * 255.).round() as u8
            };
            bgra.extend_from_slice(&[
                over(b, background[2]),
                over(g, background[1]),
                over(r, background[0]),
                255,
            ]);
        }
        Picture {
            width: columns,
            height: rows,
            cell,
            bgra,
        }
    }

    /// The sweep before blurring: premultiplied sRGB and alpha per cell, each cell `du` × `dv` of the area.
    fn field(&self, time: f32, columns: usize, rows: usize, du: f32, dv: f32) -> Vec<[f32; 4]> {
        let time = time.clamp(0., DURATION);
        let t = time * 0.75 * self.speed + 0.45;
        let mut fade = (time * 10.).clamp(0., 1.);
        if t > 1. {
            fade *= 1. - ((t - 1.) / 2.).clamp(0., 1.);
        }
        // The middle of the cross axis lags behind the sides: one pour per lag.
        let pours = [0., 0.025, 0.05].map(|lag| Pour::new(t - lag));
        let n1 = self.palette.len() - 1;
        let mut out = vec![[0.; 4]; columns * rows];
        if fade <= 0. {
            return out;
        }
        for x in 0..columns {
            let u = (x as f32 + 0.5) * du;
            let pour = &pours[lag_band(u)];
            let bend = (1. - ((u - 0.5).abs() + 0.5).powi(5)) * -0.05;
            for y in 0..rows {
                // Average the cell's samples in OKLab, weighted by alpha, then convert once.
                let (mut lab, mut alpha) = ([0.; 3], 0.);
                for s in 0..ROW_SAMPLES {
                    let screen_v = (y as f32 + (s as f32 + 0.5) / ROW_SAMPLES as f32) * dv;
                    let v = ((screen_v - 0.2) * 1.25).clamp(0., 1.);
                    let ([l, a, b], opacity) = pour.color(&self.palette, n1, bend, v * 0.4);
                    let weight = opacity * mask(u, v);
                    lab[0] += l * weight;
                    lab[1] += a * weight;
                    lab[2] += b * weight;
                    alpha += weight;
                }
                if alpha <= 0. {
                    continue;
                }
                let rgb = oklab_to_srgb(lab.map(|c| c / alpha));
                // The shader's 10% strength and the fades; colour is stored premultiplied and clamped like a texture.
                let a = (alpha / ROW_SAMPLES as f32 * 0.1 * fade).clamp(0., 1.);
                out[y * columns + x] = [
                    (rgb[0] * a).clamp(0., 1.),
                    (rgb[1] * a).clamp(0., 1.),
                    (rgb[2] * a).clamp(0., 1.),
                    a,
                ];
            }
        }
        out
    }
}

/// Which pour a column follows: the middle fifth lags most, its neighbours half as much, the outer fifths not at all.
fn lag_band(u: f32) -> usize {
    if (0.4..0.6).contains(&u) {
        2
    } else if (0.2..0.8).contains(&u) {
        1
    } else {
        0
    }
}

/// The pour at one lag: where its head is and how its trail fades.
struct Pour {
    progress: f32,
    head: f32,
    edge: f32,
}

impl Pour {
    fn new(progress: f32) -> Self {
        let p = progress.clamp(0., 1.);
        let ease_in_out_quart = if p < 0.5 {
            8. * p.powi(4)
        } else {
            1. - (-2. * p + 2.).powi(4) * 0.5
        };
        let ease_out_expo = |t: f32| {
            if t == 1. {
                1.
            } else {
                1. - 2f32.powf(-10. * t)
            }
        };
        Self {
            progress: p,
            head: 1. - ease_in_out_quart * 0.95,
            edge: ease_out_expo(1. - p) * 0.05,
        }
    }

    /// OKLab colour and alpha `along` the travel axis (0–0.4).
    fn color(&self, palette: &[[f32; 3]], n1: usize, bend: f32, along: f32) -> ([f32; 3], f32) {
        let p = self.progress;
        let head_alpha = p * 0.5 + 0.5;
        if along <= self.head {
            let lab = sample(palette, n1, (bend + along / self.head).max(0.));
            return (lab, head_alpha);
        }
        // Past the head: the palette's last stop, giving way to the trail just behind the edge.
        let trail = sample(palette, n1, (bend + along).max(0.));
        let trail_alpha = p * 0.5;
        let k = ((along - self.head) / self.edge).clamp(0., 1.);
        (
            lerp3(palette[n1], trail, k),
            head_alpha + (trail_alpha - head_alpha) * k,
        )
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Evenly spaced stops, smoothstepped between neighbours.
fn sample(palette: &[[f32; 3]], n1: usize, v: f32) -> [f32; 3] {
    let f = n1 as f32 * v;
    let i = (f.floor() as usize).min(n1);
    let k = smoothstep(0., 1., f - i as f32);
    lerp3(palette[i], palette[(i + 1).min(n1)], k)
}

fn lerp3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
    ]
}

/// A soft window: wide sides sheared with the travel, a short fade in at the top and out at the bottom.
fn mask(u: f32, v: f32) -> f32 {
    let k = (v - 0.5) * 0.25;
    let left = smoothstep(0., 0.45, u + k);
    let right = 1. - smoothstep(0.55, 1., u - k);
    let top = smoothstep(0., 0.2, v);
    let bottom = 1. - smoothstep(0.85, 1., v);
    left * right * top * bottom
}

/// sRGB (0–1) to OKLab.
fn oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let lin = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab to sRGB, sign-preserving so out-of-gamut colours clamp later like the shader's.
fn oklab_to_srgb([l, a, b]: [f32; 3]) -> [f32; 3] {
    let cube = |x: f32| x * x * x;
    let lms = [
        cube(l + 0.396_337_78 * a + 0.215_803_76 * b),
        cube(l - 0.105_561_346 * a - 0.063_854_17 * b),
        cube(l - 0.089_484_18 * a - 1.291_485_5 * b),
    ];
    let lin = [
        4.076_741_7 * lms[0] - 3.307_711_6 * lms[1] + 0.230_969_94 * lms[2],
        -1.268_438 * lms[0] + 2.609_757_4 * lms[1] - 0.341_319_38 * lms[2],
        -0.004_196_086_3 * lms[0] - 0.703_418_6 * lms[1] + 1.707_614_7 * lms[2],
    ];
    lin.map(|c| {
        let ac = c.abs();
        if ac <= 0.003_130_8 {
            c * 12.92
        } else {
            c.signum() * (ac.powf(1. / 2.4) * 1.055 - 0.055)
        }
    })
}

/// A separable Gaussian of `sigma` cells; outside the grid is transparent.
fn blur(field: &mut [[f32; 4]], columns: usize, rows: usize, sigma: f32) {
    let radius = (sigma * 3.).ceil() as isize;
    let kernel: Vec<f32> = (-radius..=radius)
        .map(|i| (-((i * i) as f32) / (2. * sigma * sigma)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / total).collect();
    let pass =
        |field: &mut [[f32; 4]], len: usize, lines: usize, at: &dyn Fn(usize, usize) -> usize| {
            let mut line = vec![[0.; 4]; len];
            for j in 0..lines {
                for (i, out) in line.iter_mut().enumerate() {
                    let mut sum = [0.; 4];
                    for (k, weight) in kernel.iter().enumerate() {
                        let from = i as isize + k as isize - radius;
                        if (0..len as isize).contains(&from) {
                            let c = field[at(from as usize, j)];
                            for ch in 0..4 {
                                sum[ch] += c[ch] * weight;
                            }
                        }
                    }
                    *out = sum;
                }
                for (i, c) in line.iter().enumerate() {
                    field[at(i, j)] = *c;
                }
            }
        };
    pass(field, columns, rows, &|x, y| y * columns + x);
    pass(field, rows, columns, &|y, x| y * columns + x);
}

/// The atlas entry a sweep last painted, so each new frame frees the one before.
#[derive(Clone, Default)]
pub struct PowerUpImage(Rc<RefCell<Option<Arc<RenderImage>>>>);

impl PowerUpImage {
    /// Frees the last frame; call once the sweep is gone.
    pub fn release(&self, cx: &mut App) {
        if let Some(image) = self.0.borrow_mut().take() {
            cx.drop_image(image, None);
        }
    }
}

/// The sweep `time` seconds in, filling its parent: `background` with the sweep at `strength` over it.
pub fn power_up(
    sweep: Rc<PowerUp>,
    slot: PowerUpImage,
    time: f32,
    background: &str,
    strength: f32,
) -> impl IntoElement {
    let bg = color(background);
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window: &mut Window, _| {
            let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
            if width <= 0. || height <= 0. {
                return;
            }
            let picture = sweep.picture(time, width, height, [bg.r, bg.g, bg.b], strength);
            let Some(buffer) = image::RgbaImage::from_raw(
                picture.width as u32,
                picture.height as u32,
                picture.bgra,
            ) else {
                return;
            };
            let frame = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
                buffer
            )]));
            if let Some(old) = slot.0.borrow_mut().replace(frame.clone()) {
                window.drop_image(old).ok();
            }
            let covered = Bounds {
                origin: bounds.origin,
                size: size(
                    px(picture.width as f32 * picture.cell),
                    px(picture.height as f32 * picture.cell),
                ),
            };
            let _ = window.paint_image(bounds, covered, Corners::default(), frame, 0, false);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips_srgb() {
        for rgb in [[0.0118, 0.3451, 0.9686], [1., 0.8314, 0.], [0.5, 0.5, 0.5]] {
            let back = oklab_to_srgb(oklab(rgb));
            for (a, b) in rgb.iter().zip(back) {
                assert!((a - b).abs() < 1e-3, "{rgb:?} came back as {back:?}");
            }
        }
    }

    #[test]
    fn blur_keeps_the_total_away_from_the_edges() {
        let (columns, rows) = (40, 40);
        let mut field = vec![[0.; 4]; columns * rows];
        field[20 * columns + 20] = [1.; 4];
        blur(&mut field, columns, rows, 2.);
        let total: f32 = field.iter().map(|c| c[3]).sum();
        assert!((total - 1.).abs() < 1e-4, "{total}");
        assert!(field[20 * columns + 20][3] > field[20 * columns + 24][3]);
    }

    const PALETTE: [&str; 6] = [
        "#0358F7", "#5092C7", "#E1E1FE", "#FFD400", "#FA3D1D", "#FD02F5",
    ];
    const BLACK: [f32; 3] = [0., 0., 0.];

    fn frame(time: f32) -> Picture {
        PowerUp::new(&PALETTE, 0.8).picture(time, 900., 600., BLACK, 0.9)
    }

    fn pixel(p: &Picture, x: usize, y: usize) -> [u8; 4] {
        let at = (y * p.width + x) * 4;
        p.bgra[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn picture_sweeps_over_background_and_holds_last_frame() {
        let start = frame(0.);
        assert!(
            start
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| *px == [0, 0, 0, 255])
        );

        let mid = frame(1.4);
        assert!(mid.width as f32 * mid.cell >= 900. && mid.height as f32 * mid.cell >= 600.);
        assert_eq!(mid.bgra.len(), mid.width * mid.height * 4);
        assert!(mid.bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        let middle = pixel(&mid, mid.width / 2, mid.height * 2 / 3);
        assert!(middle[..3].iter().any(|&c| c > 3), "{middle:?}");
        assert_eq!(pixel(&mid, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&mid, mid.width - 1, 0), [0, 0, 0, 255]);

        assert_eq!(frame(DURATION), frame(DURATION + 2.));
        assert_ne!(frame(1.), frame(2.));

        let light =
            PowerUp::new(&PALETTE, 0.8).picture(1.4, 900., 600., [254. / 255., 1., 1.], 0.6);
        assert_eq!(pixel(&light, 0, 0), [255, 255, 254, 255]);
        assert_ne!(
            pixel(&light, light.width / 2, light.height * 2 / 3),
            [255, 255, 254, 255]
        );
    }
}

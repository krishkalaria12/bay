//! The start page's wallpaper: how a colour from the wheel and the grain's level are drawn, and one stable set of
//! controls for a photo. The hosts decode and sample a photo once per file, then reuse the result on the start screen,
//! switcher, card previews and swipe gestures.

use crate::store::types::{WALLPAPER_GRAIN, WallpaperColor};

#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct WallpaperContrast {
    /// Light ink on black paper, or dark ink on white paper.
    pub dark_surface: bool,
    /// A wash of the paper colour over the image, strongest for high-detail photos.
    pub wash: f32,
}

fn luminance(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb.map(|c| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Check the softer secondary label, composited at 70% using Bay's foreground tokens.
fn readable(pixel: u32, dark: bool, wash: f32) -> bool {
    let [a, r, g, b] = pixel.to_be_bytes().map(|v| f32::from(v) / 255.);
    let paper = if dark { 0. } else { 1. };
    let ink = if dark { 252. } else { 27. } / 255.;
    let surface = [r, g, b].map(|c| paper + (c - paper) * a * (1. - wash));
    let text = luminance(surface.map(|c| 0.7 * ink + 0.3 * c));
    let background = luminance(surface);
    (text.max(background) + 0.05) / (text.min(background) + 0.05) >= 4.5
}

/// Straight-alpha sRGB samples in 0xAARRGGBB order. Fully transparent photos fall back to
/// the solid theme background. Transparent regions show the chosen paper colour.
#[uniffi::export]
pub fn wallpaper_contrast(samples: Vec<u32>) -> Option<WallpaperContrast> {
    let mut sum = 0.;
    let mut weight = 0.;
    for pixel in &samples {
        let [a, r, g, b] = pixel.to_be_bytes().map(|v| f32::from(v) / 255.);
        sum += luminance([r, g, b]) * a;
        weight += a;
    }
    if weight == 0. {
        return None;
    }
    let dark_surface = sum / weight < 0.24;
    // Find the smallest wash that protects every sampled location, including saturated patches
    // on an otherwise dark photo. Keep the unmodified photo when it already has enough contrast.
    let mut wash = 0.;
    for pixel in samples {
        if !readable(pixel, dark_surface, wash) {
            let mut high = 1.;
            for _ in 0..8 {
                let mid = (wash + high) / 2.;
                if readable(pixel, dark_surface, mid) {
                    high = mid;
                } else {
                    wash = mid;
                }
            }
            wash = high;
        }
    }
    Some(WallpaperContrast { dark_surface, wash })
}

/// A wash in the wheel's colour, top to bottom (0xAARRGGBB), as Bay's own wallpapers have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct WallpaperWash {
    pub top: u32,
    pub middle: u32,
    pub bottom: u32,
}

/// How far the wash's hue turns by its bottom, in degrees.
const HUE_DRIFT: f32 = 38.;

fn hsl(hue: f32, saturation: f32, lightness: f32) -> u32 {
    let reach = saturation * lightness.min(1. - lightness);
    let channel = |n: f32| {
        let k = (n + hue / 30.).rem_euclid(12.);
        let c = lightness - reach * (k - 3.).min(9. - k).clamp(-1., 1.);
        (c * 255.).round() as u8
    };
    u32::from_be_bytes([0xff, channel(0.), channel(8.), channel(4.)])
}

/// The wheel's colour as a wallpaper: deep in dark mode and pale in light, so the start page's own text always reads.
#[uniffi::export]
pub fn wallpaper_wash(color: WallpaperColor, dark: bool) -> WallpaperWash {
    let hue = color.hue as f32;
    let saturation = (color.saturation as f32).clamp(0., 1.);
    let stop = |turn: f32, strength: f32, lightness: f32| {
        let paper = if dark { 0. } else { 1. };
        // Some hues are lighter than others: move towards the paper until the softer labels read.
        (0..=20)
            .map(|step| lightness + (paper - lightness) * step as f32 / 20.)
            .map(|lightness| hsl(hue + turn, saturation * strength, lightness))
            .find(|&pixel| readable(pixel, dark, 0.))
            .unwrap_or(if dark { 0xff00_0000 } else { 0xffff_ffff })
    };
    if dark {
        WallpaperWash {
            top: stop(0., 0.62, 0.20),
            middle: stop(HUE_DRIFT / 2., 0.5, 0.145),
            bottom: stop(HUE_DRIFT, 0.42, 0.10),
        }
    } else {
        WallpaperWash {
            top: stop(0., 0.85, 0.81),
            middle: stop(HUE_DRIFT / 2., 0.75, 0.89),
            bottom: stop(HUE_DRIFT, 0.7, 0.92),
        }
    }
}

/// What a wallpaper's own grain is multiplied by at a level in percent: none at 0, itself at the default 50 and three
/// times itself at 100.
#[uniffi::export]
pub fn wallpaper_grain_scale(level: i64) -> f32 {
    let t = level.clamp(0, 100) as f32 / WALLPAPER_GRAIN as f32;
    t.midpoint(t * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wheel_colour_keeps_the_start_page_readable() {
        for dark in [true, false] {
            for hue in 0..360 {
                for saturation in [0., 0.25, 0.5, 0.75, 1.] {
                    let color = WallpaperColor {
                        hue: f64::from(hue),
                        saturation,
                    };
                    let wash = wallpaper_wash(color, dark);
                    for pixel in [wash.top, wash.middle, wash.bottom] {
                        assert!(readable(pixel, dark, 0.), "{color:?} {dark} {pixel:x}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_wash_follows_the_wheel() {
        let at = |hue, saturation| wallpaper_wash(WallpaperColor { hue, saturation }, true).top;
        let [_, r, g, b] = at(0., 1.).to_be_bytes();
        assert!(r > g && r > b);
        let [_, r, g, b] = at(240., 1.).to_be_bytes();
        assert!(b > r && b > g);
        // The wheel's middle has no hue.
        assert_eq!(at(0., 0.), at(200., 0.));
        assert_eq!(at(0., 1.), at(360., 1.));
    }

    #[test]
    fn the_default_level_draws_each_wallpapers_own_grain() {
        assert_eq!(wallpaper_grain_scale(0), 0.);
        assert_eq!(wallpaper_grain_scale(WALLPAPER_GRAIN), 1.);
        assert_eq!(wallpaper_grain_scale(100), 3.);
        assert_eq!(wallpaper_grain_scale(900), 3.);
    }

    #[test]
    fn chooses_ink_for_the_photo_independently_of_the_system_theme() {
        assert!(wallpaper_contrast(vec![0xff101010]).unwrap().dark_surface);
        assert!(!wallpaper_contrast(vec![0xffeeeeee]).unwrap().dark_surface);
        assert_eq!(wallpaper_contrast(vec![0xffffffff]).unwrap().wash, 0.);
        assert_eq!(wallpaper_contrast(vec![0xff000000]).unwrap().wash, 0.);
    }

    #[test]
    fn saturated_detail_retains_secondary_text_contrast() {
        for base in [0xffffffff, 0xff000000] {
            let samples = vec![base, base, base, 0xffff0000, 0xff00ff00, 0x660000ff];
            let chosen = wallpaper_contrast(samples.clone()).unwrap();
            for pixel in samples {
                assert!(readable(pixel, chosen.dark_surface, chosen.wash));
            }
        }
    }

    #[test]
    fn protects_detail_and_ignores_invisible_colour() {
        let mixed = wallpaper_contrast(vec![0xff000000, 0xffffffff]).unwrap();
        assert!(mixed.wash >= 0.65 && mixed.wash < 1.);
        assert_eq!(wallpaper_contrast(vec![]), None);
        assert_eq!(wallpaper_contrast(vec![0x00ffffff, 0x00000000]), None);
        let alpha = wallpaper_contrast(vec![0x00ffffff, 0x80000000]).unwrap();
        assert!(alpha.dark_surface);
        assert_eq!(alpha.wash, 0.);
    }
}

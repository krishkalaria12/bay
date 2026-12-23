//! Choose one stable set of controls for a photo. The hosts decode and sample once per file,
//! then reuse the result on the start screen, switcher, card previews and swipe gestures.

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

#[cfg(test)]
mod tests {
    use super::*;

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

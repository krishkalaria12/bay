//! Choose one stable set of controls for a photo. The hosts decode and sample once per file,
//! then reuse the result on the start screen, switcher, card previews and swipe gestures.

#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct WallpaperContrast {
    /// Light ink on black paper, or dark ink on white paper.
    pub dark_surface: bool,
    /// A wash of the paper colour over the image, strongest for high-detail photos.
    pub wash: f32,
}

/// Straight-alpha sRGB samples in 0xAARRGGBB order. Fully transparent photos fall back to
/// the solid theme background. Transparent regions show the chosen paper colour.
#[uniffi::export]
pub fn wallpaper_contrast(samples: Vec<u32>) -> Option<WallpaperContrast> {
    let mut sum = 0.;
    let mut weight = 0.;
    let mut lightest = 0_f32;
    let mut darkest = 1_f32;
    for pixel in samples {
        let [alpha, red, green, blue] = pixel.to_be_bytes().map(|v| f32::from(v) / 255.);
        let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        sum += luma * alpha;
        weight += alpha;
        // Composite against each candidate paper. Account for small bright and dark patches,
        // not just the average, since a title can sit anywhere after a rotation.
        lightest = lightest.max(luma * alpha);
        darkest = darkest.min(1. - (1. - luma) * alpha);
    }
    if weight == 0. {
        return None;
    }
    let dark_surface = sum / weight < 0.54;
    // Bound even the softened 70% secondary labels to a high-contrast range.
    let wash = if dark_surface {
        1. - 0.28 / lightest.max(0.28)
    } else {
        1. - 0.32 / (1. - darkest).max(0.32)
    };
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

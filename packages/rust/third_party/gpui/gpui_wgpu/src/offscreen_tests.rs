use super::*;
use gpui::{
    BorderStyle, ContentMask, Corners, Edges, HitboxId, Hsla, NativeViewId, PaintNativeView, Point,
    Quad,
};

fn size(width: i32, height: i32) -> Size<DevicePixels> {
    Size {
        width: DevicePixels(width),
        height: DevicePixels(height),
    }
}

fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
    Bounds {
        origin: Point {
            x: x.into(),
            y: y.into(),
        },
        size: Size {
            width: width.into(),
            height: height.into(),
        },
    }
}

fn quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
    Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask { bounds },
        background: color.into(),
        border_color: color,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

fn native_view(bounds: Bounds<ScaledPixels>) -> PaintNativeView {
    PaintNativeView::new(
        NativeViewId::for_test(0),
        HitboxId::placeholder(),
        bounds,
        ContentMask { bounds },
        gpui::red(),
    )
}

fn assert_pixel(frame: &OffscreenFrame, x: usize, y: usize, expected: [u8; 4]) {
    let offset = y * frame.stride_bytes + x * 4;
    let actual = &frame.rgba[offset..offset + 4];
    assert!(
        actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
        "pixel ({x}, {y}) was {actual:?}, expected {expected:?}"
    );
}

#[test]
fn offscreen_bytes_are_top_left_rgba8_srgb_and_premultiplied() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(1., 1., 3., 2.), gpui::red()));
    scene.insert_primitive(quad(bounds(5., 4., 3., 2.), gpui::blue()));
    scene.insert_primitive(quad(
        bounds(9., 1., 3., 2.),
        Hsla {
            h: 0.,
            s: 0.,
            l: 0.5,
            a: 0.5,
        },
    ));
    scene.finish();
    let frame = renderer.render_rgba8_blocking(&scene, size(13, 7))?;
    assert_eq!(
        (
            frame.pixel_width,
            frame.pixel_height,
            frame.stride_bytes,
            frame.rgba.len()
        ),
        (13, 7, 52, 364)
    );
    assert_pixel(&frame, 0, 0, [0, 0, 0, 0]);
    assert_pixel(&frame, 2, 1, [255, 0, 0, 255]);
    assert_pixel(&frame, 6, 5, [0, 0, 255, 255]);
    // 0.5 sRGB gray premultiplied by 0.5 alpha, without linearizing or unpremultiplying.
    assert_pixel(&frame, 10, 1, [64, 64, 64, 128]);
    assert_pixel(&frame, 2, 5, [0, 0, 0, 0]);
    Ok(())
}

#[test]
fn native_erase_replaces_earlier_content_and_preserves_later_opaque_and_alpha_content() -> Result<()>
{
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let mut scene = Scene::default();
    // Include a layer, as normal GPUI paints do. Its native-view boundary must split batches.
    scene.push_layer();
    scene.insert_primitive(quad(bounds(0., 0., 32., 24.), gpui::red()));
    scene.insert_primitive(native_view(bounds(4., 4., 24., 16.)));
    scene.insert_primitive(quad(bounds(8., 8., 4., 4.), gpui::blue()));
    scene.insert_primitive(quad(
        bounds(16., 8., 4., 4.),
        Hsla {
            h: 0.,
            s: 1.,
            l: 0.5,
            a: 0.5,
        },
    ));
    scene.pop_layer();
    scene.finish();
    let frame = renderer.render_rgba8_blocking(&scene, size(32, 24))?;
    assert_pixel(&frame, 2, 2, [255, 0, 0, 255]);
    assert_pixel(&frame, 5, 5, [0, 0, 0, 0]);
    assert_pixel(&frame, 10, 10, [0, 0, 255, 255]);
    assert_pixel(&frame, 18, 10, [128, 0, 0, 128]);
    assert_eq!(scene.attached_native_views().count(), 1);
    Ok(())
}

#[test]
fn erase_is_independent_of_page_opacity_including_zero() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    for opacity in [0., 0.25, 1.] {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 0., 16., 16.), gpui::red()));
        let mut view = native_view(bounds(4., 4., 8., 8.));
        view.opacity = opacity;
        scene.insert_primitive(view);
        scene.finish();
        let frame = renderer.render_rgba8_blocking(&scene, size(16, 16))?;
        assert_pixel(&frame, 8, 8, [0, 0, 0, 0]);
        assert_pixel(&frame, 2, 2, [255, 0, 0, 255]);
    }
    Ok(())
}

#[test]
fn rounded_erase_fragments_obey_content_mask_and_keep_corner_pixels() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0., 0., 32., 32.), gpui::red()));
    let mut view = native_view(bounds(4., 4., 24., 24.));
    view.corner_radii = Corners::all(ScaledPixels(8.));
    view.content_mask.bounds = bounds(8., 0., 16., 32.);
    scene.insert_primitive(view);
    scene.finish();
    assert!(
        scene.native_views.len() > 1,
        "rounded geometry must use scene erase fragments"
    );
    let frame = renderer.render_rgba8_blocking(&scene, size(32, 32))?;
    assert_pixel(&frame, 6, 16, [255, 0, 0, 255]);
    assert_pixel(&frame, 25, 16, [255, 0, 0, 255]);
    assert_pixel(&frame, 8, 4, [255, 0, 0, 255]);
    assert_pixel(&frame, 16, 16, [0, 0, 0, 0]);
    // Check every pixel against the supplied fragments, including clipped strip edges.
    for y in 0..32 {
        for x in 0..32 {
            let point = Point {
                x: ScaledPixels(x as f32 + 0.5),
                y: ScaledPixels(y as f32 + 0.5),
            };
            let erased = scene.native_views.iter().any(|fragment| {
                fragment.bounds.contains(&point) && fragment.content_mask.bounds.contains(&point)
            });
            assert_pixel(
                &frame,
                x,
                y,
                if erased {
                    [0, 0, 0, 0]
                } else {
                    [255, 0, 0, 255]
                },
            );
        }
    }
    Ok(())
}

#[test]
fn resize_clear_and_invalid_sizes_leave_owned_frames_and_renderer_usable() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0., 0., 13., 7.), gpui::red()));
    scene.finish();
    let first = renderer.render_rgba8_blocking(&scene, size(13, 7))?;
    for next_size in [size(13, 7), size(17, 9), size(4, 3)] {
        let frame = renderer.render_rgba8_blocking(&Scene::default(), next_size)?;
        assert_eq!(frame.pixel_width, next_size.width.0 as u32);
        assert_eq!(frame.pixel_height, next_size.height.0 as u32);
        assert_eq!(frame.stride_bytes, frame.pixel_width as usize * 4);
        assert_eq!(
            frame.rgba.len(),
            frame.stride_bytes * frame.pixel_height as usize
        );
        assert!(frame.rgba.iter().all(|byte| *byte == 0));
    }
    assert_pixel(&first, 12, 6, [255, 0, 0, 255]);
    let too_large = renderer.renderer.core.max_texture_size as i32 + 1;
    for invalid in [size(0, 8), size(8, 0), size(-1, 8), size(too_large, 8)] {
        assert!(renderer.render_rgba8_blocking(&scene, invalid).is_err());
    }
    let final_frame = renderer.render_rgba8_blocking(&Scene::default(), size(3, 2))?;
    assert!(final_frame.rgba.iter().all(|byte| *byte == 0));
    Ok(())
}

#[test]
fn special_cutouts_erase_without_becoming_page_placements() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0., 0., 20., 20.), gpui::red()));
    scene.insert_liquid_glass(gpui::LiquidGlassRegion {
        id: 7,
        order: 0,
        bounds: bounds(4., 4., 12., 12.),
        content_mask: bounds(8., 0., 12., 20.),
        corner_radius: ScaledPixels(0.),
        tint: None,
        style: gpui::LiquidGlassStyle::Regular,
        group_id: None,
        alpha: 0.,
    });
    scene.insert_primitive(quad(bounds(10., 10., 3., 3.), gpui::blue()));
    scene.finish();
    assert_eq!(scene.attached_native_views().count(), 0);
    assert!(!scene.native_views.is_empty());
    let frame = renderer.render_rgba8_blocking(&scene, size(20, 20))?;
    assert_pixel(&frame, 5, 5, [255, 0, 0, 255]);
    assert_pixel(&frame, 9, 5, [0, 0, 0, 0]);
    assert_pixel(&frame, 11, 11, [0, 0, 255, 255]);
    Ok(())
}

#[test]
fn bgra_target_readback_still_returns_rgba() -> Result<()> {
    let mut renderer = WgpuOffscreenRenderer::new()?;
    let core = &mut renderer.renderer.core;
    core.target_format = wgpu::TextureFormat::Bgra8Unorm;
    core.rebuild_pipelines(core.target_format, wgpu::CompositeAlphaMode::PreMultiplied);
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0., 0., 2., 2.), gpui::red()));
    scene.insert_primitive(quad(bounds(2., 0., 2., 2.), gpui::blue()));
    scene.finish();
    let frame = renderer.render_rgba8_blocking(&scene, size(4, 2))?;
    assert_pixel(&frame, 0, 0, [255, 0, 0, 255]);
    assert_pixel(&frame, 2, 0, [0, 0, 255, 255]);
    Ok(())
}

#[test]
fn native_view_record_matches_both_shader_transports() {
    let record = SurfaceParams {
        bounds: bounds(1., 2., 3., 4.).into(),
        content_mask: bounds(5., 6., 7., 8.).into(),
    };
    let words: &[f32] = bytemuck::cast_slice(std::slice::from_ref(&record));
    assert_eq!(words, &[1., 2., 3., 4., 5., 6., 7., 8.]);
    assert_eq!(std::mem::size_of::<SurfaceParams>(), 8 * 4);
}

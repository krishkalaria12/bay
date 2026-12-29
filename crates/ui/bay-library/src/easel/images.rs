//! Canvas rasters are shared by all visible Easels. A single worker decodes the current demand,
//! so dragging or zooming can't queue a backlog of obsolete full-size photos.

use std::collections::HashMap;
use std::sync::Arc;

use bay_runtime::easel::geometry::{Rect, item_rect};
use bay_runtime::library::doc::EaselItem;
use gpui::{App, EntityId, Global, RenderImage, Window};

const PIXELS: u64 = 64 * 1024 * 1024 / 4;
const WHOLE: Rect = Rect::new(0., 0., 1., 1.);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Size(u32, u32);

impl Size {
    fn area(self) -> u64 {
        u64::from(self.0) * u64::from(self.1)
    }

    fn fit(self, budget: u64) -> Self {
        let budget = budget.max(1);
        let scale = (budget as f64 / self.area() as f64).sqrt().min(1.);
        let edge = |n| (f64::from(n) * scale).clamp(1., 16384.) as u32;
        let width = edge(self.0).min(budget as u32);
        Self(width, edge(self.1).min(budget as u32 / width))
    }

    /// Align to source pixels. Keep an eighth of a viewport in reserve on either side.
    fn crop(self, clip: Rect) -> Option<(u32, u32, u32, u32)> {
        let span = |start: f64, length: f64, extent: u32| {
            let n = f64::from(extent);
            let a = ((start - length * 0.125) * n).floor().max(0.) as u32;
            let b = ((start + length * 1.125) * n).ceil().min(n) as u32;
            (a, b - a)
        };
        let (x, width) = span(clip.x, clip.width, self.0);
        let (y, height) = span(clip.y, clip.height, self.1);
        (width < self.0 || height < self.1).then_some((x, y, width, height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    size: Size,
    // The portion in view, relative to the image.
    clip: Rect,
}

impl Request {
    fn merge(&mut self, other: Self) {
        self.size.0 = self.size.0.max(other.size.0);
        self.size.1 = self.size.1.max(other.size.1);
        self.clip = self.clip.union(other.clip);
    }
}

type Requests = HashMap<String, Request>;

fn visible<'a>(items: impl Iterator<Item = &'a EaselItem>, view: Rect, scale: f64) -> Requests {
    let mut requests = Requests::new();
    for item in items.filter(|item| item.kind == "image") {
        let Some(path) = &item.path else { continue };
        let r = item_rect(item);
        let x = ((view.x - r.x) / r.width).max(0.);
        let y = ((view.y - r.y) / r.height).max(0.);
        let right = ((view.x + view.width - r.x) / r.width).min(1.);
        let bottom = ((view.y + view.height - r.y) / r.height).min(1.);
        if right <= x || bottom <= y {
            continue;
        }
        // Round up to avoid decoding for every small change of zoom.
        let pixels = |n: f64| ((n * scale / 128.).ceil() * 128.).max(1.) as u32;
        let request = Request {
            size: Size(pixels(r.width), pixels(r.height)),
            clip: Rect::new(x, y, right - x, bottom - y),
        };
        requests
            .entry(path.clone())
            .and_modify(|r| r.merge(request))
            .or_insert(request);
    }
    requests
}

#[derive(Clone)]
pub(super) struct Picture {
    pub image: Arc<RenderImage>,
    pub region: Rect,
}

impl Picture {
    fn covers(&self, clip: Rect) -> bool {
        let region = self.region.inset(-1e-9);
        clip.corners().into_iter().all(|p| region.contains(p))
    }
}

struct Raster {
    // The full image is also the fallback when a pan exposes an area outside the detail crop.
    whole: Picture,
    detail: Option<Picture>,
    source: Size,
    requested: Size,
    budget: u64,
}

impl Raster {
    fn picture(&self, clip: Rect) -> &Picture {
        self.detail
            .as_ref()
            .filter(|p| p.covers(clip))
            .unwrap_or(&self.whole)
    }

    fn pixels(&self) -> u64 {
        let cost = |p: &Picture| p.image.as_bytes(0).map_or(0, |b| b.len() as u64 / 4);
        cost(&self.whole) + self.detail.as_ref().map_or(0, cost)
    }

    fn fits(&self, request: Request, budget: u64) -> bool {
        let needed = Size(
            request.size.0.min(self.source.0),
            request.size.1.min(self.source.1),
        );
        if self.pixels() > budget || self.requested.0 < needed.0 || self.requested.1 < needed.1 {
            return false;
        }
        if self.requested.fit(self.budget) == self.requested {
            return true;
        }
        // A budget-limited overview may need an upgrade after a pan, or when another
        // window stops using its share. A crop stays valid while it covers the view.
        self.budget == budget
            && match &self.detail {
                Some(detail) => detail.covers(request.clip),
                None => self.source.crop(request.clip).is_none() || budget < 8,
            }
    }
}

fn picture(image: image::DynamicImage, size: Size, region: Rect) -> Picture {
    let mut pixels = if image.width() == size.0 && image.height() == size.1 {
        image.into_rgba8()
    } else {
        image.thumbnail_exact(size.0, size.1).into_rgba8()
    };
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Picture {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        region,
    }
}

fn raster(image: image::DynamicImage, request: Request, budget: u64) -> Raster {
    let source = Size(image.width(), image.height());
    let requested = Size(source.0.min(request.size.0), source.1.min(request.size.1));
    let mut whole = requested.fit(budget);
    let mut detail = None;
    // At high zoom spend the pixels on the visible portion, retaining a small whole-image
    // fallback while panning. The detail clip is drawn alone so translucent pixels stay correct.
    if whole != requested
        && budget >= 8
        && let Some((x, y, width, height)) = source.crop(request.clip)
    {
        let region = Rect::new(
            f64::from(x) / f64::from(source.0),
            f64::from(y) / f64::from(source.1),
            f64::from(width) / f64::from(source.0),
            f64::from(height) / f64::from(source.1),
        );
        whole = requested.fit((budget / 8).min(1024 * 1024));
        let extent = |width, wanted, original| {
            (u64::from(width) * u64::from(wanted)).div_ceil(u64::from(original)) as u32
        };
        let target = Size(
            extent(width, requested.0, source.0),
            extent(height, requested.1, source.1),
        );
        detail = Some(picture(
            image.crop_imm(x, y, width, height),
            target.fit(budget - whole.area()),
            region,
        ));
    }
    Raster {
        whole: picture(image, whole, WHOLE),
        detail,
        source,
        requested,
        budget,
    }
}

#[derive(Default)]
struct Images {
    canvases: HashMap<EntityId, Requests>,
    ready: HashMap<String, Option<Raster>>,
    running: bool,
}
impl Global for Images {}

impl Images {
    fn wanted(&self) -> Requests {
        let mut wanted = Requests::new();
        for (path, request) in self.canvases.values().flatten() {
            wanted
                .entry(path.clone())
                .and_modify(|r| r.merge(*request))
                .or_insert(*request);
        }
        wanted
    }

    fn next(&mut self) -> Option<(String, Request, u64)> {
        let wanted = self.wanted();
        // GPUI reaps the atlas tiles once the last reference to a rendered image drops.
        self.ready.retain(|path, _| wanted.contains_key(path));
        if self.running || wanted.is_empty() {
            return None;
        }
        let budget = (PIXELS / wanted.len() as u64).max(1);
        let (key, request) = wanted.into_iter().find(|(key, request)| {
            self.ready
                .get(key)
                .is_none_or(|cached| cached.as_ref().is_some_and(|r| !r.fits(*request, budget)))
        })?;
        self.running = true;
        Some((key, request, budget))
    }

    fn finish(&mut self, path: String, raster: Option<Raster>) {
        self.running = false;
        let wanted = self.wanted();
        if !wanted.contains_key(&path) {
            return;
        }
        let budget = (PIXELS / wanted.len() as u64).max(1);
        if raster.as_ref().is_some_and(|r| r.pixels() > budget) {
            return;
        }
        // A second image may have come into view since the first one was decoded.
        self.ready
            .retain(|_, r| r.as_ref().is_none_or(|r| r.pixels() <= budget));
        self.ready.insert(path, raster);
    }
}

fn load(cx: &mut App) {
    let Some((path, request, budget)) = cx.default_global::<Images>().next() else {
        return;
    };
    let input = path.clone();
    let task = cx.background_executor().spawn(async move {
        let image = image::ImageReader::open(input)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        Some(raster(image, request, budget))
    });
    cx.spawn(async move |cx| {
        let decoded = task.await;
        cx.update(|cx| {
            let cache = cx.default_global::<Images>();
            cache.finish(path.clone(), decoded);
            let changed: Vec<_> = cache
                .canvases
                .iter()
                .filter(|(_, requests)| requests.contains_key(&path))
                .map(|(&id, _)| id)
                .collect();
            for id in changed {
                cx.notify(id);
            }
            load(cx);
        });
    })
    .detach();
}

// A missing key is offscreen or loading. None is a completed load of an unreadable image.
pub(super) type Frame = HashMap<String, Option<Picture>>;

pub(super) fn prepare<'a>(
    items: impl Iterator<Item = &'a EaselItem>,
    view: Rect,
    zoom: f64,
    window: &mut Window,
    cx: &mut App,
) -> Frame {
    let wanted = visible(items, view, zoom * f64::from(window.scale_factor()));
    let key = ("easel-rasters", window.current_view());
    let owner = window.use_keyed_state(key, cx, |_, cx| {
        let id = cx.entity_id();
        cx.on_release(move |_: &mut (), cx| {
            cx.default_global::<Images>().canvases.remove(&id);
            load(cx);
        })
        .detach();
    });
    let cache = cx.default_global::<Images>();
    let frame = wanted
        .iter()
        .filter_map(|(path, request)| {
            let raster = cache.ready.get(path)?;
            Some((
                path.clone(),
                raster.as_ref().map(|r| r.picture(request.clip).clone()),
            ))
        })
        .collect();
    if cache.canvases.get(&owner.entity_id()) != Some(&wanted) {
        cache.canvases.insert(owner.entity_id(), wanted);
        load(cx);
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_runtime::easel::editor::new_item;
    use bay_runtime::easel::geometry::Point;
    use image::DynamicImage;

    fn item(path: &str, width: f64, height: f64) -> EaselItem {
        let mut item = new_item(path.to_owned(), "image", Point::default(), width, height);
        item.path = Some(path.to_owned());
        item
    }

    #[test]
    fn repeated_redraws_keep_two_photos_or_one_tall_capture_in_budget() {
        for (items, source, expected_pixels) in [
            (
                vec![item("a", 640., 480.), item("b", 640., 480.)],
                Size(4032, 3024),
                2 * 1280 * 1024,
            ),
            (
                vec![item("tall", 560., 1556.)],
                Size(2880, 8000),
                1152 * 3200,
            ),
        ] {
            let mut cache = Images::default();
            let mut decodes = 0;
            for _ in 0..12 {
                let view = Rect::new(0., 0., 1200., 800.);
                cache
                    .canvases
                    .insert(1.into(), visible(items.iter(), view, 2.));
                while let Some((path, request, budget)) = cache.next() {
                    assert!(cache.next().is_none(), "only one source decoded at a time");
                    decodes += 1;
                    assert!(decodes <= items.len(), "the working set must settle");
                    let image = DynamicImage::new_luma8(source.0, source.1);
                    cache.finish(path, Some(raster(image, request, budget)));
                }
            }
            let pixels: u64 = cache.ready.values().flatten().map(Raster::pixels).sum();
            assert_eq!(pixels, expected_pixels);
            assert!(pixels <= PIXELS);
            assert_eq!(decodes, items.len());
            let held: Vec<_> = cache
                .ready
                .values()
                .flatten()
                .map(|r| Arc::downgrade(&r.whole.image))
                .collect();
            assert_eq!(held.len(), items.len());
            cache.canvases.clear();
            assert!(cache.next().is_none());
            assert!(cache.ready.is_empty());
            assert!(held.iter().all(|image| image.upgrade().is_none()));
        }
    }

    #[test]
    fn visible_duplicates_share_the_largest_size_and_offscreen_items_do_no_work() {
        let mut hidden = item("hidden", 100., 200.);
        hidden.x = 201.0.into();
        let items = [item("same", 100., 200.), item("same", 200., 400.), hidden];
        let requests = visible(items.iter(), Rect::new(0., 0., 200., 100.), 2.);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests["same"].size, Size(512, 896));
        assert_eq!(requests["same"].clip, Rect::new(0., 0., 1., 0.5));
    }

    #[test]
    fn zoom_upgrades_resolution_and_panning_reuses_source_aligned_detail() {
        let source = || DynamicImage::new_rgba8(200, 800);
        let small = Request {
            size: Size(50, 200),
            clip: WHOLE,
        };
        let zoom = Request {
            size: Size(400, 1600),
            clip: Rect::new(0., 0.25, 1., 0.125),
        };
        let budget = 32_000;
        assert!(!raster(source(), small, budget).fits(zoom, budget));
        let drawn = raster(source(), zoom, budget);
        assert!(drawn.pixels() <= budget);
        let crop = drawn.picture(zoom.clip);
        assert_eq!(crop.image.size(0).width.0, 200);
        assert_eq!(crop.image.size(0).height.0, 126);
        assert!(drawn.fits(zoom, budget));
        let mut pan = zoom;
        pan.clip.y += 0.01;
        assert!(drawn.fits(pan, budget));
        pan.clip.y += 0.25;
        assert!(!drawn.fits(pan, budget));
        assert_eq!(drawn.picture(pan.clip).region, WHOLE);
        assert!(raster(source(), pan, budget).fits(pan, budget));
    }

    #[test]
    fn failed_and_stale_loads_do_not_loop_or_retain_a_closed_canvas() {
        let mut cache = Images::default();
        let items = [item("a", 100., 100.)];
        let wanted = visible(items.iter(), Rect::new(0., 0., 500., 500.), 1.);
        cache.canvases.insert(1.into(), wanted.clone());
        let (path, _, _) = cache.next().unwrap();
        cache.finish(path, None);
        assert!(cache.next().is_none());
        cache.canvases.clear();
        assert!(cache.next().is_none());
        cache.canvases.insert(2.into(), wanted);
        let (path, request, budget) = cache.next().unwrap();
        cache.canvases.clear();
        cache.finish(
            path,
            Some(raster(DynamicImage::new_luma8(4, 4), request, budget)),
        );
        assert!(cache.ready.is_empty());
    }

    #[test]
    fn an_oversized_whole_image_gains_detail_when_zoomed_or_released_from_pressure() {
        let mut request = Request {
            size: Size(200, 800),
            clip: WHOLE,
        };
        let overview = raster(DynamicImage::new_luma8(200, 800), request, 32_000);
        assert!(overview.fits(request, 32_000));
        assert!(!overview.fits(request, PIXELS));
        request.clip = Rect::new(0., 0., 1., 0.2);
        assert!(!overview.fits(request, 32_000));
    }

    #[test]
    fn native_pixels_keep_transparency_and_use_bgra_channel_order() {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 4]));
        let pic = picture(image.into(), Size(1, 1), WHOLE);
        assert_eq!(pic.image.as_bytes(0).unwrap(), &[3, 2, 1, 4]);
    }
}

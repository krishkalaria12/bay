//! Groups: what is drawn on its own and then laid into the scene as one picture, so its parts fade together and never
//! show through one another.

use super::{
    DrawOrder, LiquidGlassRegion, PaintNativeView, PaintOperation, PolychromeSprite, Primitive,
    PrimitiveKind, Scene, SpriteAnimation, VisualEffectRegion,
};
use crate::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, Corners, DevicePixels,
    ScaledPixels, Size, TileId, point, size,
};

/// A scene laid into another as one picture.
pub struct SceneGroup {
    /// The group's position among the scene's other primitives.
    pub order: DrawOrder,
    /// Where the group draws.
    pub bounds: Bounds<ScaledPixels>,
    /// How opaque the picture is, from 0 to 1.
    pub opacity: f32,
    /// What the picture is of, in the same coordinates as the scene around it.
    pub scene: Scene,
}

impl SceneGroup {
    /// Lays the group into its scene from a texture of `viewport`'s size that its own scene was drawn to.
    pub fn sprite(&self, viewport: Size<DevicePixels>) -> PolychromeSprite {
        let left = self.bounds.left().0.floor();
        let top = self.bounds.top().0.floor();
        let (width, height) = (
            self.bounds.right().0.ceil() - left,
            self.bounds.bottom().0.ceil() - top,
        );
        PolychromeSprite {
            order: self.order,
            pad: 0,
            tile: AtlasTile {
                texture_id: AtlasTextureId {
                    index: 0,
                    kind: AtlasTextureKind::Polychrome,
                },
                tile_id: TileId(0),
                padding: 0,
                bounds: Bounds {
                    origin: point(DevicePixels(left as i32), DevicePixels(top as i32)),
                    size: size(DevicePixels(width as i32), DevicePixels(height as i32)),
                },
            },
            grayscale: false.into(),
            opacity: self.opacity,
            bounds: Bounds {
                origin: point(ScaledPixels(left), ScaledPixels(top)),
                size: size(ScaledPixels(width), ScaledPixels(height)),
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                    size: size(viewport.width.into(), viewport.height.into()),
                },
            },
            corner_radii: Corners::default(),
        }
    }
}

/// The scene around a group that is still being painted.
pub(super) struct OpenGroup {
    around: Scene,
    opacity: f32,
    first_operation: usize,
}

/// What the platform shows beneath the window's content, lifted out of a group.
enum Beneath {
    NativeView(PaintNativeView),
    LiquidGlass(LiquidGlassRegion),
    VisualEffect(VisualEffectRegion),
}

impl Beneath {
    fn order(&self) -> DrawOrder {
        match self {
            Self::NativeView(view) => view.order,
            Self::LiquidGlass(region) => region.order,
            Self::VisualEffect(region) => region.order,
        }
    }
}

impl Scene {
    /// Draws what is inserted until the matching [`Self::pop_group`] as one picture, `opacity` opaque.
    pub fn push_group(&mut self, opacity: f32) {
        self.paint_operations
            .push(PaintOperation::StartGroup(opacity));
        let group = Scene {
            paint_operations: std::mem::take(&mut self.paint_operations),
            animations: std::mem::take(&mut self.animations),
            paint_transform: self.paint_transform,
            fade_ramps: self.fade_ramps.clone(),
            ..Scene::default()
        };
        let first_operation = group.paint_operations.len();
        let around = std::mem::replace(self, group);
        self.open_group = Some(Box::new(OpenGroup {
            around,
            opacity,
            first_operation,
        }));
    }

    /// Ends the group begun last.
    ///
    /// The platform's views and materials can't be drawn into a picture, so they are placed beneath the group and fade
    /// by themselves. Within the picture they still erase what was painted before them.
    pub fn pop_group(&mut self) {
        let Some(open) = self.open_group.take() else {
            debug_assert!(false, "a group ended that never began");
            return;
        };
        let OpenGroup {
            around,
            opacity,
            first_operation,
        } = *open;
        debug_assert!(self.layer_stack.is_empty(), "unbalanced group layers");
        let mut scene = std::mem::replace(self, around);
        self.paint_operations = std::mem::take(&mut scene.paint_operations);
        self.animations = std::mem::take(&mut scene.animations);
        let bounds = self.painted_bounds(first_operation);
        self.paint_operations.push(PaintOperation::EndGroup);

        for beneath in scene.take_beneath() {
            match beneath {
                Beneath::NativeView(mut view) => {
                    view.opacity *= opacity;
                    let order = self.primitive_bounds.insert(
                        view.bounds.intersect(&view.content_mask.bounds),
                        PrimitiveKind::NativeView,
                        PrimitiveKind::NativeView.max_shared_kind(),
                    );
                    self.push_primitive(view.into(), order);
                }
                Beneath::LiquidGlass(mut region) => {
                    region.alpha *= opacity;
                    self.place_liquid_glass(region);
                }
                Beneath::VisualEffect(region) => self.place_visual_effect(region),
            }
        }
        if bounds.is_empty() {
            return;
        }
        let order = self.primitive_bounds.insert(
            bounds,
            PrimitiveKind::Group,
            PrimitiveKind::Group.max_shared_kind(),
        );
        self.groups.push(SceneGroup {
            order,
            bounds,
            opacity,
            scene,
        });
    }

    /// Takes out what the platform shows beneath the scene, lowest first.
    fn take_beneath(&mut self) -> Vec<Beneath> {
        let mut beneath: Vec<Beneath> = std::mem::take(&mut self.attached_views)
            .into_iter()
            .map(Beneath::NativeView)
            .chain(
                std::mem::take(&mut self.liquid_glass_regions)
                    .into_iter()
                    .map(Beneath::LiquidGlass),
            )
            .chain(
                std::mem::take(&mut self.visual_effect_regions)
                    .into_iter()
                    .map(Beneath::VisualEffect),
            )
            .collect();
        beneath.sort_by_key(Beneath::order);
        beneath
    }

    /// Where the primitives painted since `first_operation` show.
    fn painted_bounds(&self, first_operation: usize) -> Bounds<ScaledPixels> {
        let mut painted = Bounds::default();
        for operation in &self.paint_operations[first_operation..] {
            let PaintOperation::Primitive(primitive) = operation else {
                continue;
            };
            let bounds = match primitive {
                Primitive::NativeView(_) => continue,
                // An animated sprite turns and grows about its center between draws.
                Primitive::MonochromeSprite(sprite)
                    if self.animations.get(sprite.animation.0 as usize).is_some() =>
                {
                    let bounds = primitive.clipped_bounds();
                    bounds
                        .dilate(bounds.size.width.max(bounds.size.height))
                        .intersect(&sprite.content_mask.bounds)
                }
                _ => primitive.clipped_bounds(),
            };
            painted = painted.join(&bounds);
        }
        painted
    }

    /// How many regions of liquid glass were painted so far, in this scene and those around it.
    pub(crate) fn liquid_glass_count(&self) -> usize {
        self.liquid_glass_regions.len() + self.around().map_or(0, Scene::liquid_glass_count)
    }

    /// How many system materials were painted so far, in this scene and those around it.
    pub(crate) fn visual_effect_count(&self) -> usize {
        self.visual_effect_regions.len() + self.around().map_or(0, Scene::visual_effect_count)
    }

    fn around(&self) -> Option<&Scene> {
        self.open_group.as_deref().map(|open| &open.around)
    }

    /// Sorts the groups and what's in them, and tells the animations which sprites are theirs there.
    pub(super) fn finish_groups(&mut self) {
        self.groups.sort_by_key(|group| group.order);
        for group in &mut self.groups {
            group.scene.finish();
            group.scene.share_animations(&self.animations);
        }
    }

    /// Takes from `animations`, the whole window's, those that move this group's sprites.
    fn share_animations(&mut self, animations: &[SpriteAnimation]) {
        for (index, sprite) in self.monochrome_sprites.iter().enumerate() {
            if let Some(animation) = animations.get(sprite.animation.0 as usize) {
                let mut animation = *animation;
                animation.sprite_index = index;
                self.animations.push(animation);
            }
        }
        for group in &mut self.groups {
            group.scene.share_animations(animations);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BorderStyle, Edges, Hsla, Quad, hsla, px};

    fn at(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    fn quad(bounds: Bounds<ScaledPixels>) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds,
            content_mask: ContentMask {
                bounds: at(0., 0., 100., 100.),
            },
            background: hsla(0., 0., 0., 1.).into(),
            border_color: Hsla::default(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn glass(bounds: Bounds<ScaledPixels>) -> LiquidGlassRegion {
        LiquidGlassRegion {
            id: 1,
            order: 0,
            bounds,
            content_mask: at(0., 0., 100., 100.),
            corner_radius: px(0.).scale(1.),
            tint: None,
            style: Default::default(),
            group_id: None,
            alpha: 0.5,
            backing: None,
            appearance: None,
        }
    }

    #[test]
    fn a_group_holds_what_is_painted_in_it() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(at(0., 0., 50., 50.)));
        scene.push_group(0.5);
        scene.insert_primitive(quad(at(10.5, 10., 20., 20.)));
        scene.insert_primitive(quad(at(20., 20., 20., 20.)));
        scene.pop_group();
        scene.insert_primitive(quad(at(30., 30., 20., 20.)));
        scene.finish();

        assert_eq!(scene.quads.len(), 2);
        let [group] = scene.groups.as_slice() else {
            panic!("one group");
        };
        assert_eq!(group.scene.quads.len(), 2);
        assert_eq!(group.bounds, at(10.5, 10., 29.5, 30.));
        assert!(scene.quads[0].order <= group.order && group.order < scene.quads[1].order);
        let sprite = group.sprite(size(DevicePixels(100), DevicePixels(100)));
        assert_eq!(sprite.bounds, at(10., 10., 30., 30.));
        assert_eq!(sprite.opacity, 0.5);
    }

    #[test]
    fn glass_in_a_group_goes_beneath_it_and_fades() {
        let mut scene = Scene::default();
        scene.push_group(0.5);
        scene.insert_liquid_glass(glass(at(10., 10., 20., 20.)));
        assert_eq!(scene.liquid_glass_count(), 1);
        scene.push_group(0.5);
        assert_eq!(scene.liquid_glass_count(), 1);
        scene.insert_primitive(quad(at(10., 10., 20., 20.)));
        scene.pop_group();
        scene.pop_group();
        scene.finish();

        let [region] = scene.liquid_glass_regions.as_slice() else {
            panic!("one region of glass");
        };
        assert_eq!(region.alpha, 0.25);
        assert!(region.order <= scene.groups[0].order);
        assert_eq!(scene.native_views.len(), 1, "the glass opens the window");
        assert_eq!(scene.groups[0].scene.groups.len(), 1);
    }

    #[test]
    fn an_empty_group_draws_nothing() {
        let mut scene = Scene::default();
        scene.push_group(0.5);
        scene.pop_group();
        scene.finish();
        assert!(scene.groups.is_empty());
    }

    #[test]
    fn a_replayed_group_is_the_same_group() {
        let mut before = Scene::default();
        before.push_group(0.5);
        before.insert_liquid_glass(glass(at(10., 10., 20., 20.)));
        before.insert_primitive(quad(at(10., 10., 20., 20.)));
        before.pop_group();
        let painted = 0..before.len();
        before.finish();

        let mut after = Scene::default();
        after.replay(painted, &before);
        after.finish();
        assert_eq!(after.groups.len(), 1);
        assert_eq!(after.groups[0].opacity, 0.5);
        assert_eq!(after.groups[0].scene.quads.len(), 1);
        assert_eq!(after.liquid_glass_regions[0].alpha, 0.25);
    }
}

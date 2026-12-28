use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use super::{
    PaintedPath, Primitive, Quad, SpriteAnimation, SpriteAnimationId, TransformationMatrix,
};
use crate::{
    AtlasTile, Axis, Background, BackgroundTag, Bounds, ContentMask, Corners, DevicePixels, Edges,
    FillRule, Pixels, Point, Radians, ScaledPixels, path_builder::Outline, point, px, size,
};

/// A scale along each axis and a turn about a point, in device pixels, that
/// the scene applies to every primitive inserted while it is active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaintTransform {
    scale: Point<f32>,
    linear: [[f32; 2]; 2],
    translation: Point<ScaledPixels>,
    clip: Bounds<ScaledPixels>,
}

impl PaintTransform {
    /// Scales by `scale.x` horizontally and `scale.y` vertically, and then
    /// turns clockwise by `rotation`, about `origin`, given in `parent`'s
    /// untransformed space if there is a parent. Nothing transformed shows
    /// outside `clip`, the content mask where the transform begins, in
    /// window space.
    pub(crate) fn about(
        origin: Point<ScaledPixels>,
        scale: Point<f32>,
        rotation: Radians,
        clip: Bounds<ScaledPixels>,
        parent: Option<Self>,
    ) -> Self {
        let linear = if rotation.0 == 0. {
            [[scale.x, 0.], [0., scale.y]]
        } else {
            let (sin, cos) = rotation.0.sin_cos();
            [
                [scale.x * cos, -scale.y * sin],
                [scale.x * sin, scale.y * cos],
            ]
        };
        let turned_origin = multiply(linear, origin);
        let local = Self {
            scale,
            linear,
            translation: point(
                ScaledPixels(origin.x.0 - turned_origin.x.0),
                ScaledPixels(origin.y.0 - turned_origin.y.0),
            ),
            clip,
        };
        let Some(parent) = parent else {
            return local;
        };
        let linear = compose(parent.linear, local.linear);
        let scale = if (parent.is_uniform() && local.is_uniform())
            || (!parent.rotates() && !local.rotates())
        {
            point(
                parent.scale.x * local.scale.x,
                parent.scale.y * local.scale.y,
            )
        } else {
            point(
                linear[0][0].hypot(linear[1][0]),
                linear[0][1].hypot(linear[1][1]),
            )
        };
        Self {
            scale,
            linear,
            translation: parent.point(local.translation),
            clip,
        }
    }

    /// How much the transform stretches lengths along its x and y axes.
    pub(crate) fn scale(&self) -> Point<f32> {
        self.scale
    }

    /// Whether the transform scales both axes alike.
    pub(crate) fn is_uniform(&self) -> bool {
        self.scale.x == self.scale.y
    }

    /// Whether `quad` can only be drawn as path fills under the transform:
    /// a turned quad, or a rounded one scaled unevenly, whose corners become
    /// elliptical.
    pub(crate) fn fills_quad_as_paths(&self, quad: &Quad) -> bool {
        self.rotates() || (!self.is_uniform() && quad.corner_radii != Corners::default())
    }

    /// Whether the transform turns what it draws, so that rectangles no
    /// longer stay axis-aligned.
    pub(crate) fn rotates(&self) -> bool {
        self.linear[0][1] != 0. || self.linear[1][0] != 0.
    }

    pub(crate) fn point(&self, point: Point<ScaledPixels>) -> Point<ScaledPixels> {
        if !self.rotates() {
            return Point::new(
                ScaledPixels(point.x.0 * self.scale.x + self.translation.x.0),
                ScaledPixels(point.y.0 * self.scale.y + self.translation.y.0),
            );
        }
        let turned = multiply(self.linear, point);
        Point::new(
            ScaledPixels(turned.x.0 + self.translation.x.0),
            ScaledPixels(turned.y.0 + self.translation.y.0),
        )
    }

    /// A length that has no direction, such as a corner radius or a blur,
    /// scaled by the smaller of the two axes so it still fits what it
    /// rounds or blurs.
    fn length(&self, length: ScaledPixels) -> ScaledPixels {
        ScaledPixels(length.0 * self.scale.x.min(self.scale.y))
    }

    fn size(&self, size: crate::Size<ScaledPixels>) -> crate::Size<ScaledPixels> {
        crate::size(
            ScaledPixels(size.width.0 * self.scale.x),
            ScaledPixels(size.height.0 * self.scale.y),
        )
    }

    /// The smallest axis-aligned bounds that contain `bounds` once it is
    /// transformed.
    pub(crate) fn bounds(&self, bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
        if self.rotates() {
            return self.matrix_of_transform().transform_bounds(bounds);
        }
        Bounds {
            origin: self.point(bounds.origin),
            size: self.size(bounds.size),
        }
    }

    /// `bounds` scaled about where its center moves to, without turning.
    fn upright_bounds(&self, bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
        let center = self.point(bounds.center());
        let size = self.size(bounds.size);
        Bounds {
            origin: point(center.x - size.width / 2., center.y - size.height / 2.),
            size,
        }
    }

    fn content_mask(&self, mask: ContentMask<ScaledPixels>) -> ContentMask<ScaledPixels> {
        ContentMask {
            bounds: self.bounds(mask.bounds).intersect(&self.clip),
        }
    }

    fn corners(&self, corners: Corners<ScaledPixels>) -> Corners<ScaledPixels> {
        corners.map(|radius| self.length(*radius))
    }

    /// Border widths, the left and right scaled horizontally and the top
    /// and bottom vertically.
    fn edges(&self, edges: Edges<ScaledPixels>) -> Edges<ScaledPixels> {
        Edges {
            top: ScaledPixels(edges.top.0 * self.scale.y),
            right: ScaledPixels(edges.right.0 * self.scale.x),
            bottom: ScaledPixels(edges.bottom.0 * self.scale.y),
            left: ScaledPixels(edges.left.0 * self.scale.x),
        }
    }

    /// The translation in logical pixels.
    pub(crate) fn logical_translation(&self, scale_factor: f32) -> Point<f32> {
        point(
            self.translation.x.0 / scale_factor,
            self.translation.y.0 / scale_factor,
        )
    }

    /// The linear part of the transform, which is the same in logical and
    /// device pixels.
    pub(crate) fn linear(&self) -> [[f32; 2]; 2] {
        self.linear
    }

    /// Bounds in logical pixels, untransformed: the smallest bounds whose
    /// transform covers `bounds`.
    pub(crate) fn inverse_logical_bounds(
        &self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
    ) -> Bounds<Pixels> {
        let bounds = bounds.scale(scale_factor);
        if self.rotates() {
            let [[a, b], [c, d]] = self.linear;
            let determinant = a * d - b * c;
            let inverse = TransformationMatrix {
                rotation_scale: [
                    [d / determinant, -b / determinant],
                    [-c / determinant, a / determinant],
                ],
                translation: [0., 0.],
            }
            .translate(point(-self.translation.x, -self.translation.y));
            return to_logical(inverse.transform_bounds(bounds), scale_factor);
        }
        let inverse = |value: f32, translation: f32, scale: f32| (value - translation) / scale;
        to_logical(
            Bounds {
                origin: point(
                    ScaledPixels(inverse(
                        bounds.origin.x.0,
                        self.translation.x.0,
                        self.scale.x,
                    )),
                    ScaledPixels(inverse(
                        bounds.origin.y.0,
                        self.translation.y.0,
                        self.scale.y,
                    )),
                ),
                size: size(
                    ScaledPixels(bounds.size.width.0 / self.scale.x),
                    ScaledPixels(bounds.size.height.0 / self.scale.y),
                ),
            },
            scale_factor,
        )
    }

    /// Bounds in logical pixels, transformed: the smallest axis-aligned
    /// bounds that contain `bounds` once it is transformed.
    pub(crate) fn logical_bounds(
        &self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
    ) -> Bounds<Pixels> {
        to_logical(self.bounds(bounds.scale(scale_factor)), scale_factor)
    }

    /// A content mask in logical pixels, transformed and clipped to where the
    /// transform began.
    pub(crate) fn logical_content_mask(
        &self,
        mask: ContentMask<Pixels>,
        scale_factor: f32,
    ) -> ContentMask<Pixels> {
        ContentMask {
            bounds: to_logical(
                self.content_mask(mask.scale(scale_factor)).bounds,
                scale_factor,
            ),
        }
    }

    /// The whole transform as a matrix in device pixels.
    fn matrix_of_transform(&self) -> TransformationMatrix {
        TransformationMatrix {
            rotation_scale: self.linear,
            translation: [self.translation.x.0, self.translation.y.0],
        }
    }

    /// The matrix that moves a sprite drawn into transformed bounds as
    /// `matrix` moved it in its original bounds, for a uniform transform
    /// that doesn't turn.
    fn matrix(&self, matrix: TransformationMatrix) -> TransformationMatrix {
        if matrix == TransformationMatrix::unit() {
            return matrix;
        }
        let [[xx, xy], [yx, yy]] = matrix.rotation_scale;
        let (tx, ty) = (self.translation.x.0, self.translation.y.0);
        TransformationMatrix {
            rotation_scale: matrix.rotation_scale,
            translation: [
                self.scale.x * matrix.translation[0] + tx - (xx * tx + xy * ty),
                self.scale.y * matrix.translation[1] + ty - (yx * tx + yy * ty),
            ],
        }
    }

    pub(crate) fn animation(&self, mut animation: SpriteAnimation) -> SpriteAnimation {
        if self.rotates() || !self.is_uniform() {
            animation.paint_matrix = Some(self.matrix_of_transform());
            return animation;
        }
        let scale_factor = animation.scale_factor * self.scale.x;
        animation.center = point(
            animation.center.x + px(self.translation.x.0 / scale_factor),
            animation.center.y + px(self.translation.y.0 / scale_factor),
        );
        animation.scale_factor = scale_factor;
        animation
    }

    /// Calls `insert` with what `primitive` becomes under the transform.
    ///
    /// Native views are platform views laid out by the platform, and paths
    /// are binned into device pixels when they are created, so the window
    /// transforms both before they get here.
    ///
    /// Scaled unevenly, rectangles stretch along each axis: borders take the
    /// scale of the axis they run across and underlines thicken vertically.
    /// Corner radii and blurs, which the GPU draws circular, take the
    /// smaller scale, except on quads, whose rounded corners turn into path
    /// fills of their elliptical shape. Monochrome and subpixel sprites
    /// stretch through their matrix.
    pub(crate) fn apply(&self, primitive: Primitive, insert: &mut impl FnMut(Primitive)) {
        if self.rotates() {
            self.apply_turned(primitive, insert);
            return;
        }
        if !self.is_uniform() {
            match primitive {
                Primitive::Quad(quad) if self.fills_quad_as_paths(&quad) => {
                    self.fill_quad(quad, insert);
                    return;
                }
                Primitive::MonochromeSprite(_) | Primitive::SubpixelSprite(_) => {
                    self.apply_turned(primitive, insert);
                    return;
                }
                _ => {}
            }
        }
        insert(match primitive {
            Primitive::Shadow(mut shadow) => {
                shadow.blur_radius = self.length(shadow.blur_radius);
                shadow.bounds = self.bounds(shadow.bounds);
                shadow.corner_radii = self.corners(shadow.corner_radii);
                shadow.content_mask = self.content_mask(shadow.content_mask);
                shadow.shape_bounds = self.bounds(shadow.shape_bounds);
                shadow.shape_corner_radii = self.corners(shadow.shape_corner_radii);
                Primitive::Shadow(shadow)
            }
            Primitive::Quad(mut quad) => {
                quad.bounds = self.bounds(quad.bounds);
                quad.content_mask = self.content_mask(quad.content_mask);
                quad.corner_radii = self.corners(quad.corner_radii);
                quad.border_widths = self.edges(quad.border_widths);
                Primitive::Quad(quad)
            }
            Primitive::Underline(mut underline) => {
                underline.bounds = self.bounds(underline.bounds);
                underline.content_mask = self.content_mask(underline.content_mask);
                underline.thickness = ScaledPixels(underline.thickness.0 * self.scale.y);
                Primitive::Underline(underline)
            }
            Primitive::MonochromeSprite(mut sprite) => {
                sprite.bounds = self.bounds(sprite.bounds);
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.transformation = self.matrix(sprite.transformation);
                Primitive::MonochromeSprite(sprite)
            }
            Primitive::SubpixelSprite(mut sprite) => {
                sprite.bounds = self.bounds(sprite.bounds);
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.transformation = self.matrix(sprite.transformation);
                Primitive::SubpixelSprite(sprite)
            }
            Primitive::PolychromeSprite(mut sprite) => {
                sprite.bounds = self.bounds(sprite.bounds);
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.corner_radii = self.corners(sprite.corner_radii);
                Primitive::PolychromeSprite(sprite)
            }
            Primitive::Surface(mut surface) => {
                surface.bounds = self.bounds(surface.bounds);
                surface.content_mask = self.content_mask(surface.content_mask);
                Primitive::Surface(surface)
            }
            primitive @ (Primitive::Path(_) | Primitive::NativeView(_)) => primitive,
        })
    }

    /// [`Self::apply`] for a transform that turns. Sprites with a matrix turn
    /// through it; quads and underlines become path fills of their turned
    /// shapes. Shadows, polychrome sprites and surfaces have no way to turn
    /// on the GPU, so they stay upright, scaled about where their center
    /// moves to. Content masks become the bounds of their turned rectangles.
    fn apply_turned(&self, primitive: Primitive, insert: &mut impl FnMut(Primitive)) {
        match primitive {
            Primitive::Shadow(mut shadow) => {
                shadow.blur_radius = self.length(shadow.blur_radius);
                shadow.bounds = self.upright_bounds(shadow.bounds);
                shadow.corner_radii = self.corners(shadow.corner_radii);
                shadow.content_mask = self.content_mask(shadow.content_mask);
                shadow.shape_bounds = self.upright_bounds(shadow.shape_bounds);
                shadow.shape_corner_radii = self.corners(shadow.shape_corner_radii);
                insert(Primitive::Shadow(shadow));
            }
            Primitive::Quad(quad) => self.fill_quad(quad, insert),
            Primitive::Underline(underline) => {
                let bounds = if underline.wavy.as_bool() {
                    let thickness = underline.thickness.min(underline.bounds.size.height);
                    Bounds {
                        origin: point(
                            underline.bounds.origin.x,
                            underline.bounds.center().y - thickness / 2.,
                        ),
                        size: size(underline.bounds.size.width, thickness),
                    }
                } else {
                    underline.bounds
                };
                let content_mask = self.content_mask(underline.content_mask);
                if let Some(path) =
                    self.fill(content_mask, underline.color.into(), false, |outline| {
                        self.rounded_rect(outline, bounds, Corners::default(), None)
                    })
                {
                    insert(path);
                }
            }
            Primitive::MonochromeSprite(mut sprite) => {
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.transformation = self.matrix_of_transform().compose(sprite.transformation);
                insert(Primitive::MonochromeSprite(sprite));
            }
            Primitive::SubpixelSprite(mut sprite) => {
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.transformation = self.matrix_of_transform().compose(sprite.transformation);
                insert(Primitive::SubpixelSprite(sprite));
            }
            Primitive::PolychromeSprite(mut sprite) => {
                sprite.bounds = self.upright_bounds(sprite.bounds);
                sprite.content_mask = self.content_mask(sprite.content_mask);
                sprite.corner_radii = self.corners(sprite.corner_radii);
                insert(Primitive::PolychromeSprite(sprite));
            }
            Primitive::Surface(mut surface) => {
                surface.bounds = self.upright_bounds(surface.bounds);
                surface.content_mask = self.content_mask(surface.content_mask);
                insert(Primitive::Surface(surface));
            }
            primitive @ (Primitive::Path(_) | Primitive::NativeView(_)) => insert(primitive),
        }
    }

    /// Inserts path fills of `quad`'s transformed background and border ring.
    fn fill_quad(&self, quad: Quad, insert: &mut impl FnMut(Primitive)) {
        let content_mask = self.content_mask(quad.content_mask);
        if !quad.background.is_transparent() {
            let background = self.turned_background(quad.background);
            if let Some(path) = self.fill(content_mask, background, false, |outline| {
                self.rounded_rect(outline, quad.bounds, quad.corner_radii, None)
            }) {
                insert(path);
            }
        }
        if quad.border_widths != Edges::default() && !quad.border_color.is_transparent() {
            let border = Background::from(quad.border_color);
            if let Some(path) = self.fill(content_mask, border, true, |outline| {
                self.rounded_rect(outline, quad.bounds, quad.corner_radii, None);
                self.rounded_rect(
                    outline,
                    quad.bounds,
                    quad.corner_radii,
                    Some(quad.border_widths),
                );
            }) {
                insert(path);
            }
        }
    }

    /// A linear gradient turned with the shape it fills. Its stops still span
    /// the bounds of the turned shape.
    fn turned_background(&self, mut background: Background) -> Background {
        if background.tag == BackgroundTag::LinearGradient {
            let turn = self.linear[1][0].atan2(self.linear[0][0]).to_degrees();
            background.gradient_angle_or_pattern_height += turn;
        }
        background
    }

    fn fill(
        &self,
        content_mask: ContentMask<ScaledPixels>,
        color: Background,
        even_odd: bool,
        build: impl FnOnce(&mut Outline),
    ) -> Option<Primitive> {
        let mut outline = Outline::default();
        build(&mut outline);
        let curves = outline.into_curves().ok()?;
        if curves.is_empty() {
            return None;
        }
        let fill_rule = if even_odd {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
        Some(Primitive::Path(PaintedPath::in_device_pixels(
            crate::Path::from_curves(curves, fill_rule),
            content_mask,
            color,
        )))
    }

    /// Adds the turned outline of a rounded rectangle, or of the inside of
    /// its border when `border_widths` are given.
    fn rounded_rect(
        &self,
        outline: &mut Outline,
        bounds: Bounds<ScaledPixels>,
        corner_radii: Corners<ScaledPixels>,
        border_widths: Option<Edges<ScaledPixels>>,
    ) {
        let limit = bounds.size.width.0.min(bounds.size.height.0).max(0.) / 2.;
        let radius = |radius: ScaledPixels| radius.0.clamp(0., limit);
        let insets = border_widths
            .unwrap_or_default()
            .map(|width| width.0.max(0.));
        let (left, top) = (bounds.left().0 + insets.left, bounds.top().0 + insets.top);
        let (right, bottom) = (
            bounds.right().0 - insets.right,
            bounds.bottom().0 - insets.bottom,
        );
        if right <= left || bottom <= top {
            return;
        }
        let corner = |radius: f32, horizontal: f32, vertical: f32| {
            ((radius - horizontal).max(0.), (radius - vertical).max(0.))
        };
        let top_left = corner(radius(corner_radii.top_left), insets.left, insets.top);
        let top_right = corner(radius(corner_radii.top_right), insets.right, insets.top);
        let bottom_right = corner(
            radius(corner_radii.bottom_right),
            insets.right,
            insets.bottom,
        );
        let bottom_left = corner(radius(corner_radii.bottom_left), insets.left, insets.bottom);
        let at = |x: f32, y: f32| {
            let moved = self.point(point(ScaledPixels(x), ScaledPixels(y)));
            point(moved.x.0, moved.y.0)
        };
        const ARC: f32 = 0.552_284_8;
        let arc = |outline: &mut Outline, from: [f32; 2], to: [f32; 2], corner: [f32; 2]| {
            if from == corner || to == corner {
                outline.line_to(at(corner[0], corner[1]));
                return;
            }
            let control = |start: [f32; 2]| {
                at(
                    start[0] + (corner[0] - start[0]) * ARC,
                    start[1] + (corner[1] - start[1]) * ARC,
                )
            };
            outline.cubic_to(at(to[0], to[1]), control(from), control(to));
        };
        outline.move_to(at(left + top_left.0, top));
        outline.line_to(at(right - top_right.0, top));
        arc(
            outline,
            [right - top_right.0, top],
            [right, top + top_right.1],
            [right, top],
        );
        outline.line_to(at(right, bottom - bottom_right.1));
        arc(
            outline,
            [right, bottom - bottom_right.1],
            [right - bottom_right.0, bottom],
            [right, bottom],
        );
        outline.line_to(at(left + bottom_left.0, bottom));
        arc(
            outline,
            [left + bottom_left.0, bottom],
            [left, bottom - bottom_left.1],
            [left, bottom],
        );
        outline.line_to(at(left, top + top_left.1));
        arc(
            outline,
            [left, top + top_left.1],
            [left + top_left.0, top],
            [left, top],
        );
        outline.close();
    }
}

fn multiply(linear: [[f32; 2]; 2], point: Point<ScaledPixels>) -> Point<ScaledPixels> {
    Point::new(
        ScaledPixels(linear[0][0] * point.x.0 + linear[0][1] * point.y.0),
        ScaledPixels(linear[1][0] * point.x.0 + linear[1][1] * point.y.0),
    )
}

fn compose(outer: [[f32; 2]; 2], inner: [[f32; 2]; 2]) -> [[f32; 2]; 2] {
    let cell = |row: usize, column: usize| {
        outer[row][0] * inner[0][column] + outer[row][1] * inner[1][column]
    };
    [[cell(0, 0), cell(0, 1)], [cell(1, 0), cell(1, 1)]]
}

fn to_logical(bounds: Bounds<ScaledPixels>, scale_factor: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            px(bounds.origin.x.0 / scale_factor),
            px(bounds.origin.y.0 / scale_factor),
        ),
        size: size(
            px(bounds.size.width.0 / scale_factor),
            px(bounds.size.height.0 / scale_factor),
        ),
    }
}

/// The edge of a [`FadeMask`] that content fades out toward.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum FadeEdge {
    /// The left edge.
    Leading,
    /// The right edge.
    #[default]
    Trailing,
    /// The top edge.
    Top,
    /// The bottom edge.
    Bottom,
}

/// Fades what is painted inside [`crate::Window::with_fade_mask`] out toward
/// one edge of `bounds`: content is untouched until `length` before the edge,
/// fades smoothly to transparent at the edge, and is dropped past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeMask {
    /// The bounds whose edge content fades toward. Only their extent along
    /// the faded axis matters.
    pub bounds: Bounds<Pixels>,
    /// The edge content fades toward.
    pub edge: FadeEdge,
    /// How far before the edge the fade begins.
    pub length: Pixels,
}

/// A [`FadeMask`] in device pixels: content is opaque on the side of `start`
/// away from `end`, transparent past `end`, and linearly faded between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FadeRamp {
    axis: Axis,
    start: f32,
    end: f32,
    direction: f32,
}

impl FadeRamp {
    pub(crate) fn new(
        mask: FadeMask,
        scale_factor: f32,
        transform: Option<PaintTransform>,
    ) -> Option<Self> {
        let bounds = mask.bounds.scale(scale_factor);
        let bounds = transform.map_or(bounds, |transform| transform.bounds(bounds));
        let (axis, end, direction) = match mask.edge {
            FadeEdge::Leading => (Axis::Horizontal, bounds.left().0, -1.),
            FadeEdge::Trailing => (Axis::Horizontal, bounds.right().0, 1.),
            FadeEdge::Top => (Axis::Vertical, bounds.top().0, -1.),
            FadeEdge::Bottom => (Axis::Vertical, bounds.bottom().0, 1.),
        };
        let scale = transform.map_or(1., |transform| match axis {
            Axis::Horizontal => transform.scale().x,
            Axis::Vertical => transform.scale().y,
        });
        let length = (mask.length.0 * scale_factor).max(0.) * scale;
        let ramp = Self {
            axis,
            start: end - direction * length,
            end,
            direction,
        };
        (ramp.start.is_finite() && ramp.end.is_finite()).then_some(ramp)
    }

    fn alpha(&self, position: f32) -> f32 {
        let remaining = (self.end - position) * self.direction;
        let length = (self.end - self.start) * self.direction;
        if length <= 0. {
            return if remaining > 0. { 1. } else { 0. };
        }
        (remaining / length).clamp(0., 1.)
    }

    fn range(bounds: &Bounds<ScaledPixels>, axis: Axis) -> (f32, f32) {
        match axis {
            Axis::Horizontal => (bounds.left().0, bounds.right().0),
            Axis::Vertical => (bounds.top().0, bounds.bottom().0),
        }
    }

    /// The pieces of `[low, high]` to keep, with their alpha: cut at `cuts`
    /// inside the ramp, the opaque pieces joined and the transparent dropped.
    fn pieces(
        &self,
        cuts: impl Iterator<Item = f32>,
        low: f32,
        high: f32,
    ) -> SmallVec<[(f32, f32, f32); 8]> {
        let mut pieces: SmallVec<[(f32, f32, f32); 8]> = SmallVec::new();
        let mut previous = low;
        for cut in cuts.filter(|cut| *cut > low && *cut < high).chain([high]) {
            if cut <= previous {
                continue;
            }
            let alpha = self.alpha((previous + cut) / 2.);
            match pieces.last_mut() {
                Some(last) if alpha >= 1. && last.2 >= 1. && last.1 == previous => last.1 = cut,
                _ if alpha <= 0. => {}
                _ => pieces.push((previous, cut, alpha)),
            }
            previous = cut;
        }
        pieces
    }

    fn pixel_cuts(&self, step: usize, low: f32, high: f32) -> impl Iterator<Item = f32> {
        let low = self.start.min(self.end).max(low).floor();
        let high = self.start.max(self.end).min(high).ceil();
        let count = (high - low).clamp(0., (1 + MAX_SLICES) as f32 * step as f32) as i32;
        stepped(0, count, step).map(move |index| low + index as f32)
    }

    /// Whether `primitive` crosses the ramp, so that the fade cuts it.
    fn crosses(&self, primitive: &Primitive) -> Option<(f32, f32)> {
        if let Primitive::NativeView(_) = primitive {
            return None;
        }
        let (low, high) = Self::range(&Self::extent(primitive), self.axis);
        let clear_side = |position: f32| (position - self.end) * self.direction >= 0.;
        let untouched = self.leaves_opaque(low, high);
        let dropped = clear_side(low) && clear_side(high);
        (!untouched && !dropped).then_some((low, high))
    }

    /// Whether `[low, high]` lies wholly before the fade begins.
    fn leaves_opaque(&self, low: f32, high: f32) -> bool {
        let opaque_side = |position: f32| (self.start - position) * self.direction >= 0.;
        opaque_side(low) && opaque_side(high)
    }

    fn extent(primitive: &Primitive) -> Bounds<ScaledPixels> {
        match primitive {
            Primitive::MonochromeSprite(sprite) if is_animated(primitive) => sprite.bounds,
            _ => primitive.clipped_bounds(),
        }
    }

    /// How many cuts the fade makes in `primitive` at full resolution: one
    /// per device pixel, or per atlas texel for a sprite.
    fn cut_count(&self, primitive: &Primitive) -> usize {
        let Some((low, high)) = self.crosses(primitive) else {
            return 0;
        };
        let (ramp_low, ramp_high) = (self.start.min(self.end), self.start.max(self.end));
        let (low, high) = (low.max(ramp_low), high.min(ramp_high));
        if high <= low {
            return 1;
        }
        let cut_size =
            TileSlicer::for_primitive(primitive).map_or(1., |sprite| sprite.texel_size(self));
        let count = (high / cut_size).ceil() - (low / cut_size).floor() + 1.;
        count.max(1.) as usize
    }

    /// How coarsely each of `ramps` cuts `primitive`, as a number of device
    /// pixels or atlas texels per piece, so that all of them together cut it
    /// into at most [`MAX_SLICES`] pieces. Ramps that make few cuts keep
    /// them, and the rest share what is left of the budget evenly.
    pub(crate) fn steps(ramps: &[FadeRamp], primitive: &Primitive) -> SmallVec<[usize; 2]> {
        let cuts = ramps
            .iter()
            .map(|ramp| ramp.cut_count(primitive))
            .collect::<SmallVec<[usize; 2]>>();
        let mut steps: SmallVec<[usize; 2]> = smallvec::smallvec![1; ramps.len()];
        let mut order = (0..ramps.len()).collect::<SmallVec<[usize; 2]>>();
        order.sort_by_key(|index| cuts[*index]);
        let mut budget = MAX_SLICES as f32;
        for (position, index) in order.into_iter().enumerate() {
            let cuts = cuts[index];
            if cuts == 0 {
                continue;
            }
            let ramps_left = (ramps.len() - position) as f32;
            let share = budget.powf(1. / ramps_left).floor().max(2.);
            let step = (cuts as f32 / (share - 1.)).ceil().max(1.) as usize;
            steps[index] = step;
            budget = (budget / (cuts.div_ceil(step) + 1) as f32).max(1.);
        }
        steps
    }

    /// Calls `insert` with what is left of `primitive` under the fade, cut
    /// every `step` device pixels or atlas texels.
    pub(crate) fn apply(
        &self,
        primitive: Primitive,
        step: usize,
        insert: &mut impl FnMut(Primitive),
    ) {
        if let Primitive::NativeView(_) = primitive {
            insert(primitive);
            return;
        }
        let Some((low, high)) = self.crosses(&primitive) else {
            let (low, high) = Self::range(&Self::extent(&primitive), self.axis);
            if self.leaves_opaque(low, high) {
                insert(primitive);
            }
            return;
        };
        if let Some(sprite) = TileSlicer::for_primitive(&primitive) {
            let sprite = if is_animated(&primitive) {
                Some(sprite)
            } else {
                sprite.cropped_to(primitive.content_mask().bounds)
            };
            if let Some(sprite) = sprite {
                sprite.slice(self, step, primitive, insert);
            }
            return;
        }
        for (piece_low, piece_high, alpha) in
            self.pieces(self.pixel_cuts(step, low, high), low, high)
        {
            let mut piece = primitive.clone();
            let mask = piece.content_mask_mut();
            mask.bounds =
                mask.bounds
                    .intersect(&with_range(mask.bounds, self.axis, piece_low, piece_high));
            if mask.bounds.is_empty() {
                continue;
            }
            if let Some(piece) = piece.with_alpha(alpha) {
                insert(piece);
            }
        }
    }
}

fn is_animated(primitive: &Primitive) -> bool {
    matches!(primitive, Primitive::MonochromeSprite(sprite) if sprite.animation != SpriteAnimationId::NONE)
}

/// The most pieces one primitive is cut into by every fade it is under.
const MAX_SLICES: usize = 4096;

/// `first`, every `step` after it before `last`, and `last`.
fn stepped(first: i32, last: i32, step: usize) -> impl Iterator<Item = i32> {
    (first..last)
        .step_by(step.max(1))
        .chain((last >= first).then_some(last))
}

fn with_range(
    bounds: Bounds<ScaledPixels>,
    axis: Axis,
    low: f32,
    high: f32,
) -> Bounds<ScaledPixels> {
    let (left, right, top, bottom) = match axis {
        Axis::Horizontal => (low, high, bounds.top().0, bounds.bottom().0),
        Axis::Vertical => (bounds.left().0, bounds.right().0, low, high),
    };
    Bounds::from_corners(
        point(ScaledPixels(left), ScaledPixels(top)),
        point(ScaledPixels(right), ScaledPixels(bottom)),
    )
}

/// Slices a sprite into strips of whole atlas texels, so each strip samples
/// exactly the part of the tile it covers and can take its own alpha.
struct TileSlicer {
    bounds: Bounds<ScaledPixels>,
    tile: AtlasTile,
}

impl TileSlicer {
    fn for_primitive(primitive: &Primitive) -> Option<Self> {
        let (bounds, tile) = match primitive {
            Primitive::MonochromeSprite(sprite)
                if sprite.transformation == TransformationMatrix::unit() =>
            {
                (sprite.bounds, sprite.tile)
            }
            Primitive::SubpixelSprite(sprite)
                if sprite.transformation == TransformationMatrix::unit() =>
            {
                (sprite.bounds, sprite.tile)
            }
            Primitive::PolychromeSprite(sprite) if sprite.corner_radii == Corners::default() => {
                (sprite.bounds, sprite.tile)
            }
            _ => return None,
        };
        (tile.bounds.size.width.0 > 0
            && tile.bounds.size.height.0 > 0
            && !bounds.size.width.0.is_nan()
            && !bounds.size.height.0.is_nan())
        .then_some(Self { bounds, tile })
    }

    fn texels(&self, axis: Axis) -> i32 {
        match axis {
            Axis::Horizontal => self.tile.bounds.size.width.0,
            Axis::Vertical => self.tile.bounds.size.height.0,
        }
    }

    fn texel_size(&self, ramp: &FadeRamp) -> f32 {
        self.texel_size_along(ramp.axis)
    }

    fn texel_size_along(&self, axis: Axis) -> f32 {
        let (low, high) = FadeRamp::range(&self.bounds, axis);
        (high - low) / self.texels(axis) as f32
    }

    /// The whole texels of the sprite that show inside `visible`, so that
    /// slicing walks only what can be seen.
    fn cropped_to(self, visible: Bounds<ScaledPixels>) -> Option<Self> {
        self.cropped_along(Axis::Horizontal, visible)?
            .cropped_along(Axis::Vertical, visible)
    }

    fn cropped_along(mut self, axis: Axis, visible: Bounds<ScaledPixels>) -> Option<Self> {
        let (low, high) = FadeRamp::range(&self.bounds, axis);
        let (visible_low, visible_high) = FadeRamp::range(&visible, axis);
        let texels = self.texels(axis);
        let texel_size = self.texel_size_along(axis);
        let texel_at = |position: f32| ((position - low) / texel_size).clamp(0., texels as f32);
        let start = texel_at(visible_low).floor() as i32;
        let end = texel_at(visible_high).ceil() as i32;
        if end <= start {
            return None;
        }
        let boundary = |texel: i32| match texel {
            0 => low,
            texel if texel == texels => high,
            texel => low + texel as f32 * texel_size,
        };
        self.bounds = with_range(self.bounds, axis, boundary(start), boundary(end));
        match axis {
            Axis::Horizontal => {
                self.tile.bounds.origin.x += DevicePixels(start);
                self.tile.bounds.size.width = DevicePixels(end - start);
            }
            Axis::Vertical => {
                self.tile.bounds.origin.y += DevicePixels(start);
                self.tile.bounds.size.height = DevicePixels(end - start);
            }
        }
        Some(self)
    }

    fn slice(
        &self,
        ramp: &FadeRamp,
        step: usize,
        primitive: Primitive,
        insert: &mut impl FnMut(Primitive),
    ) {
        let (low, high) = FadeRamp::range(&self.bounds, ramp.axis);
        let texels = self.texels(ramp.axis);
        let texel_size = self.texel_size(ramp);
        let boundary = |texel: i32| low + texel as f32 * texel_size;
        let texel_at = |position: f32| ((position - low) / texel_size).clamp(0., texels as f32);
        let (ramp_low, ramp_high) = (ramp.start.min(ramp.end), ramp.start.max(ramp.end));
        let first = texel_at(ramp_low).floor() as i32;
        let last = texel_at(ramp_high).ceil() as i32;
        let span = i32::try_from(MAX_SLICES.saturating_mul(step)).unwrap_or(i32::MAX);
        let last = last.min(first.saturating_add(span));
        let cuts = stepped(first, last, step).map(boundary);
        for (piece_low, piece_high, alpha) in ramp.pieces(cuts, low, high) {
            let start = ((piece_low - low) / texel_size).round() as i32;
            let end = ((piece_high - low) / texel_size).round() as i32;
            if end <= start {
                continue;
            }
            let mut tile = self.tile;
            let bounds = with_range(self.bounds, ramp.axis, boundary(start), boundary(end));
            match ramp.axis {
                Axis::Horizontal => {
                    tile.bounds.origin.x += DevicePixels(start);
                    tile.bounds.size.width = DevicePixels(end - start);
                }
                Axis::Vertical => {
                    tile.bounds.origin.y += DevicePixels(start);
                    tile.bounds.size.height = DevicePixels(end - start);
                }
            }
            let mut piece = primitive.clone();
            match &mut piece {
                Primitive::MonochromeSprite(sprite) => {
                    sprite.bounds = bounds;
                    sprite.tile = tile;
                }
                Primitive::SubpixelSprite(sprite) => {
                    sprite.bounds = bounds;
                    sprite.tile = tile;
                }
                Primitive::PolychromeSprite(sprite) => {
                    sprite.bounds = bounds;
                    sprite.tile = tile;
                }
                _ => {}
            }
            if let Some(piece) = piece.with_alpha(alpha) {
                insert(piece);
            }
        }
    }
}

impl Primitive {
    fn content_mask_mut(&mut self) -> &mut ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &mut shadow.content_mask,
            Primitive::Quad(quad) => &mut quad.content_mask,
            Primitive::Path(path) => &mut path.paint.content_mask,
            Primitive::Underline(underline) => &mut underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &mut sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &mut sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &mut sprite.content_mask,
            Primitive::Surface(surface) => &mut surface.content_mask,
            Primitive::NativeView(native_view) => &mut native_view.content_mask,
        }
    }

    /// The primitive with its alpha multiplied by `alpha`. Surfaces can't
    /// fade, so they are kept whole wherever any of them shows.
    fn with_alpha(mut self, alpha: f32) -> Option<Self> {
        if alpha >= 1. {
            return Some(self);
        }
        match &mut self {
            Primitive::Shadow(shadow) => shadow.color = shadow.color.opacity(alpha),
            Primitive::Quad(quad) => {
                quad.background = quad.background.opacity(alpha);
                quad.border_color = quad.border_color.opacity(alpha);
            }
            Primitive::Path(path) => path.paint.color = path.paint.color.opacity(alpha),
            Primitive::Underline(underline) => underline.color = underline.color.opacity(alpha),
            Primitive::MonochromeSprite(sprite) => sprite.color = sprite.color.opacity(alpha),
            Primitive::SubpixelSprite(sprite) => sprite.color = sprite.color.opacity(alpha),
            Primitive::PolychromeSprite(sprite) => sprite.opacity *= alpha,
            Primitive::Surface(_) | Primitive::NativeView(_) => {}
        }
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BorderStyle, Hsla, hsla};

    fn kept(edge: FadeEdge, left: f32) -> usize {
        let device = |value: f32| ScaledPixels(value);
        let bounds = |x: f32, width: f32| Bounds {
            origin: point(device(x), device(0.)),
            size: size(device(width), device(10.)),
        };
        let quad = Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds: bounds(left, 10.),
            content_mask: ContentMask {
                bounds: bounds(0., 100.),
            },
            background: hsla(0., 0., 0., 1.).into(),
            border_color: Hsla::default(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        };
        let mask = FadeMask {
            bounds: Bounds {
                origin: point(px(20.), px(0.)),
                size: size(px(40.), px(10.)),
            },
            edge,
            length: px(0.),
        };
        let mut kept = 0;
        FadeRamp::new(mask, 1., None)
            .unwrap()
            .apply(Primitive::Quad(quad), 1, &mut |_| kept += 1);
        kept
    }

    #[test]
    fn what_starts_at_the_end_of_a_fade_with_no_length_is_dropped() {
        // Touching the edge from the clear side, then from the opaque side.
        assert_eq!(kept(FadeEdge::Trailing, 60.), 0);
        assert_eq!(kept(FadeEdge::Trailing, 50.), 1);
        assert_eq!(kept(FadeEdge::Leading, 10.), 0);
        assert_eq!(kept(FadeEdge::Leading, 20.), 1);
    }
}

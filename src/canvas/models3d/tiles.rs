//! 3D model images on the canvas (#386). Iced has no radial gradient, so model
//! primitives are rasterized at device resolution by resvg from the same SVG
//! that figure export renders, then drawn as cached image tiles: smooth
//! shading at any zoom and the same pixels as PNG export.
mod raster;

use crate::canvas::{Camera, World, layered};
use iced::advanced::image::Handle;
use iced::widget::canvas;
use iced::{Point, Rectangle, Size, Vector};
use reshiki::scene::{self, Primitive};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Device pixels per logical pixel: Retina exactly, downsampled on 1× screens.
const OVERSAMPLE: f32 = 2.;
/// Device pixels per logical pixel while a model turns or morphs: a quarter
/// of the pixels to render, sharp again once it stops.
const TURNING: f32 = 1.;
/// Tile side in device pixels, on a grid fixed to the drawing so a pan
/// reuses its tiles. Iced uploads images of 2 MB or more on a worker and
/// skips them until then, so a new zoom would flash blank.
const TILE: i64 = 512;
/// Tile pixels kept for redraws, pans and zoom steps back: a little more than
/// a 5K screen.
const BUDGET: usize = 64 << 20;
/// Drawing units around each primitive's bounds: its outline and edge.
const MARGIN: f32 = 1.;

/// Rendered tiles by content key: the image, its bytes and when last drawn.
#[derive(Default)]
struct Cache {
    /// Each image's handle, bytes, when it last showed and its owner: the
    /// box that drew it, else 0.
    tiles: HashMap<u64, (Handle, usize, u64, u64)>,
    bytes: usize,
    clock: u64,
}

impl Cache {
    fn lookup(&mut self, key: u64, owner: u64) -> Option<Handle> {
        self.clock += 1;
        let tile = self.tiles.get_mut(&key)?;
        tile.2 = self.clock;
        tile.3 = owner;
        Some(tile.0.clone())
    }

    fn get(
        &mut self,
        key: u64,
        owner: u64,
        size: [u32; 2],
        render: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Handle> {
        self.clock += 1;
        if let Some(tile) = self.tiles.get_mut(&key) {
            // It now belongs to whoever drew it last.
            tile.2 = self.clock;
            tile.3 = owner;
            return Some(tile.0.clone());
        }
        let pixels = render()?;
        let bytes = pixels.len();
        let handle = Handle::from_rgba(size[0], size[1], pixels);
        self.tiles
            .insert(key, (handle.clone(), bytes, self.clock, owner));
        self.bytes += bytes;
        while self.bytes > BUDGET {
            let Some(oldest) = self.tiles.iter().min_by_key(|(_, t)| t.2).map(|(k, _)| *k) else {
                break;
            };
            if let Some((_, bytes, ..)) = self.tiles.remove(&oldest) {
                self.bytes -= bytes;
            }
        }
        Some(handle)
    }
}

thread_local! {
    static TILES: RefCell<Cache> = RefCell::default();
    static HAS_RASTER_RUN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // Result-panel thumbnails keep their small cache independently.
    static MODEL_IMAGES: RefCell<Cache> = RefCell::default();
    static SAMPLES: std::cell::Cell<f32> = const { std::cell::Cell::new(OVERSAMPLE) };
    static ROTATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static REUSE_STILL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    pub(in crate::canvas) static TILE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A small prepared model image outside the paper, rasterized and cached by
/// the same SVG path as its canvas tiles and figure exports.
#[derive(Clone, Debug)]
pub(crate) struct ModelImage {
    run: std::sync::Arc<[Primitive]>,
    studio: bool,
    lo: World,
    hi: World,
    key: u64,
    /// Device pixels per logical pixel.
    oversample: f32,
    /// The box that drew it, whose cached pixels go with it; 0 for none.
    owner: u64,
}

/// Drop the cached pixels of every image `owner` drew: a box whose tab is
/// left keeps nothing in the shared cache.
pub(crate) fn forget_model_images(owner: u64) {
    MODEL_IMAGES.with_borrow_mut(|cache| {
        let mut freed = 0;
        cache.tiles.retain(|_, (_, bytes, _, of)| {
            let keep = *of != owner;
            if !keep {
                freed += *bytes;
            }
            keep
        });
        cache.bytes -= freed;
    });
}

/// How many cached images `owner` drew.
#[cfg(all(test, feature = "xtb"))]
pub(crate) fn model_images_of(owner: u64) -> usize {
    MODEL_IMAGES.with_borrow(|cache| cache.tiles.values().filter(|t| t.3 == owner).count())
}

/// Raster interval, logical start and logical size for each visible tile.
/// Use the actual rounded end of each rectangle as the next start. Adding
/// the tile size to a fractional origin and locating its neighbor from
/// the raster grid independently can leave a one-pixel gap after sampling.
fn image_tile_spans(
    visible: std::ops::Range<u32>,
    full: u32,
    origin: f32,
    ratio: f32,
) -> impl Iterator<Item = (u32, u32, f32, f32)> + Clone {
    let side = TILE as u32;
    let first = visible.start / side * side;
    let mut edge = origin + first as f32 * ratio;
    (first..visible.end).step_by(side as usize).map(move |lo| {
        let hi = lo.saturating_add(side).min(full);
        let start = edge;
        let size = origin + hi as f32 * ratio - start;
        edge += size;
        (lo, hi, start, size)
    })
}

impl ModelImage {
    fn paint_region(
        &self,
        pixels: &mut resvg::tiny_skia::Pixmap,
        lo: World,
        hi: World,
        scale: f32,
        theme: reshiki::canvas_theme::CanvasTheme,
    ) -> Option<()> {
        use resvg::tiny_skia::{IntRect, Pixmap, Transform};
        let zoom = Transform::from_scale(scale, scale);
        let mut run = self.run.as_ref();
        if self.studio {
            let n = run
                .iter()
                .position(|p| matches!(p, Primitive::Halo { .. }))
                .unwrap_or(run.len());
            let (shapes, labels) = run.split_at(n);
            let matrix = zoom.post_translate(-lo.x * scale, -lo.y * scale);
            if raster::paint(pixels, shapes, matrix) {
                run = labels;
                // The axis halo must cut through the already painted model.
                // Rasterize just its glyphs, retaining transparent surroundings.
                if let Some((halo, letters)) = labels.split_first() {
                    let svg =
                        scene::svg_part_on(std::slice::from_ref(halo), lo, hi, theme, Some([0; 3]));
                    let tree = reshiki::export::parse_svg(svg).ok()?;
                    let bounds = tree
                        .root()
                        .abs_layer_bounding_box()
                        .to_rect()
                        .transform(zoom)?
                        .round_out()?;
                    if let Some(area) = bounds.intersect(&IntRect::from_xywh(
                        0,
                        0,
                        pixels.width(),
                        pixels.height(),
                    )?) {
                        let mut mask = Pixmap::new(area.width(), area.height())?;
                        let (x, y) = (area.x(), area.y());
                        resvg::render(
                            &tree,
                            zoom.post_translate(-x as f32, -y as f32),
                            &mut mask.as_mut(),
                        );
                        raster::composite(
                            &mut pixels.as_mut(),
                            x as usize,
                            y as usize,
                            mask.as_ref(),
                            raster::Blend::DestinationOut,
                        );
                    }
                    run = letters;
                }
            } else {
                pixels.fill(resvg::tiny_skia::Color::TRANSPARENT);
            }
        }
        if !run.is_empty() {
            let svg = scene::svg_part_on(run, lo, hi, theme, None);
            let tree = reshiki::export::parse_svg(svg).ok()?;
            resvg::render(&tree, zoom, &mut pixels.as_mut());
        }
        Some(())
    }

    /// A Studio pose already identifies both its document and exact geometry.
    /// Avoid formatting and hashing the full set of primitives on every turn.
    pub(crate) fn studio(run: Vec<Primitive>, lo: World, hi: World, key: u64, owner: u64) -> Self {
        Self {
            run: run.into(),
            studio: true,
            lo,
            hi,
            key,
            oversample: OVERSAMPLE,
            owner,
        }
    }

    pub(crate) fn new(run: Vec<Primitive>, lo: World, hi: World) -> Self {
        let mut hasher = DefaultHasher::new();
        // Keep thumbnails in a separate cache-key domain from paper tiles.
        "model thumbnail".hash(&mut hasher);
        for primitive in &run {
            key(primitive, &mut hasher);
        }
        for value in [lo.x, lo.y, hi.x, hi.y] {
            value.to_bits().hash(&mut hasher);
        }
        Self {
            run: run.into(),
            studio: false,
            lo,
            hi,
            key: hasher.finish(),
            oversample: OVERSAMPLE,
            owner: 0,
        }
    }

    /// Drawn by the box `owner`, which drops its cached pixels on leaving.
    pub(crate) fn owned(mut self, owner: u64) -> Self {
        self.owner = owner;
        self
    }

    #[cfg(all(test, feature = "xtb"))]
    pub(crate) fn owner(&self) -> u64 {
        self.owner
    }

    /// Rasterize into the shared cache at one point per drawing unit, as a
    /// draw does; whether it made pixels.
    #[cfg(all(test, feature = "xtb"))]
    pub(crate) fn rasterize(&self, theme: reshiki::canvas_theme::CanvasTheme) -> bool {
        self.cached(1., theme).is_some()
    }

    /// Whether `other` is this very image, not one drawn again.
    #[cfg(test)]
    pub(crate) fn same(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.run, &other.run)
    }

    /// About the bytes its primitives hold, their heap included: what a
    /// cache of images counts against its budget.
    pub(crate) fn bytes(&self) -> usize {
        self.run.iter().map(held).sum()
    }

    /// What the image shows.
    #[cfg(all(test, feature = "xtb"))]
    pub(crate) fn primitives(&self) -> &[Primitive] {
        &self.run
    }

    /// Raster pixels per point it draws at: 2, or 1 while dragged round.
    #[cfg(all(test, feature = "xtb"))]
    pub(crate) fn oversample(&self) -> f32 {
        self.oversample
    }

    /// Rasterized at the turning resolution while the image is dragged
    /// round: a quarter of the pixels, sharp again once it stops.
    pub(crate) fn turning(mut self) -> Self {
        self.oversample = TURNING;
        self
    }

    /// Draw at `origin`, with `scale` logical pixels per drawing unit.
    pub(crate) fn draw(
        &self,
        frame: &mut canvas::Frame,
        origin: Point,
        scale: f32,
        theme: reshiki::canvas_theme::CanvasTheme,
    ) {
        let Some((handle, width, height)) = self.cached(scale, theme) else {
            return;
        };
        frame.draw_image(
            Rectangle::new(
                origin,
                Size::new(width / self.oversample, height / self.oversample),
            ),
            canvas::Image::new(handle),
        );
    }

    /// Draw at `origin`, with `scale` logical pixels per drawing unit, split
    /// into `<= 512×512` (<= 1 MB) visible tiles clipped to `bounds` so Iced
    /// always uploads them synchronously without flashing blank on drags or zooms.
    /// Quantizes raster zoom into quarter-octave buckets so smooth wheel zooming
    /// stretches cached tiles instead of re-rasterizing every scroll tick.
    pub(crate) fn draw_tiled(
        &self,
        frame: &mut canvas::Frame,
        origin: Point,
        scale: f32,
        bounds: Rectangle,
        theme: reshiki::canvas_theme::CanvasTheme,
    ) {
        let target_raster = scale * self.oversample;
        if !target_raster.is_finite() || target_raster <= 0.0 {
            return;
        }
        // Quarter-octave zoom buckets keep cached tiles sharp (<= 1.19x stretch) without
        // re-rasterizing on every smooth scroll tick.
        let raster_scale = 2.0_f32
            .powf((target_raster.log2() * 4.0).round() / 4.0)
            .clamp(0.125, 256.0);
        let draw_ratio = scale / raster_scale;

        let full_w_f = ((self.hi.x - self.lo.x) * raster_scale).ceil();
        let full_h_f = ((self.hi.y - self.lo.y) * raster_scale).ceil();
        if !full_w_f.is_finite() || !full_h_f.is_finite() || full_w_f < 1.0 || full_h_f < 1.0 {
            return;
        }
        let full_w = full_w_f.min(u32::MAX as f32) as u32;
        let full_h = full_h_f.min(u32::MAX as f32) as u32;

        let anchor = Point::new(origin.x, origin.y);
        let vis_x0 = ((-anchor.x) / draw_ratio)
            .floor()
            .max(0.0)
            .min(full_w as f32) as u32;
        let vis_y0 = ((-anchor.y) / draw_ratio)
            .floor()
            .max(0.0)
            .min(full_h as f32) as u32;
        let vis_x1 = (((bounds.width - anchor.x) / draw_ratio)
            .ceil()
            .max(0.0)
            .min(full_w as f32)) as u32;
        let vis_y1 = (((bounds.height - anchor.y) / draw_ratio)
            .ceil()
            .max(0.0)
            .min(full_h as f32)) as u32;
        if vis_x0 >= vis_x1 || vis_y0 >= vis_y1 {
            return;
        }

        let columns = image_tile_spans(vis_x0..vis_x1, full_w, anchor.x, draw_ratio);
        let rows = image_tile_spans(vis_y0..vis_y1, full_h, anchor.y, draw_ratio);
        let mut specs = Vec::new();
        let mut miss_x0 = u32::MAX;
        let mut miss_y0 = u32::MAX;
        let mut miss_x1 = 0_u32;
        let mut miss_y1 = 0_u32;

        for (py0, py1, y, height) in rows {
            let th = py1 - py0;
            for (px0, px1, x, width) in columns.clone() {
                let tw = px1 - px0;
                let rect = Rectangle::new(Point::new(x, y), Size::new(width, height));
                let mut hasher = DefaultHasher::new();
                "tiled model transparent".hash(&mut hasher);
                self.key.hash(&mut hasher);
                raster_scale.to_bits().hash(&mut hasher);
                px0.hash(&mut hasher);
                py0.hash(&mut hasher);
                tw.hash(&mut hasher);
                th.hash(&mut hasher);
                theme.is_dark().hash(&mut hasher);
                let tile_key = hasher.finish();
                let cached =
                    MODEL_IMAGES.with_borrow_mut(|cache| cache.lookup(tile_key, self.owner));
                if cached.is_none() {
                    miss_x0 = miss_x0.min(px0);
                    miss_y0 = miss_y0.min(py0);
                    miss_x1 = miss_x1.max(px1);
                    miss_y1 = miss_y1.max(py1);
                }
                specs.push((tile_key, px0, py0, tw, th, rect, cached));
            }
        }

        // Paint the visible region once. In particular a sphere or cylinder
        // spanning a tile boundary must not be tessellated for every tile.
        let render_missing = || {
            use resvg::tiny_skia::Pixmap;
            let lo = self
                .lo
                .offset(miss_x0 as f32 / raster_scale, miss_y0 as f32 / raster_scale);
            let hi = self
                .lo
                .offset(miss_x1 as f32 / raster_scale, miss_y1 as f32 / raster_scale);
            let mut pixels = Pixmap::new(miss_x1 - miss_x0, miss_y1 - miss_y0)?;
            self.paint_region(&mut pixels, lo, hi, raster_scale, theme)?;
            Some(pixels)
        };
        let missing = (miss_x0 < miss_x1 && miss_y0 < miss_y1)
            .then(render_missing)
            .flatten();

        for (tile_key, px0, py0, tw, th, rect, cached) in specs {
            let handle = if let Some(h) = cached {
                h
            } else if let Some(pixels) = &missing {
                let render = || {
                    let x = (px0 - miss_x0) as usize * 4;
                    let y = (py0 - miss_y0) as usize;
                    let mut rgba = Vec::with_capacity((tw * th * 4) as usize);
                    for row in pixels
                        .data()
                        .chunks_exact(pixels.width() as usize * 4)
                        .skip(y)
                        .take(th as usize)
                    {
                        rgba.extend_from_slice(row.get(x..x + tw as usize * 4)?);
                    }
                    demultiply(&mut rgba)?;
                    Some(rgba)
                };
                let Some(h) = MODEL_IMAGES
                    .with_borrow_mut(|cache| cache.get(tile_key, self.owner, [tw, th], render))
                else {
                    continue;
                };
                h
            } else {
                continue;
            };

            frame.draw_image(rect, canvas::Image::new(handle));
        }
    }

    /// The image's pixels at `scale`, from the shared cache or rasterized
    /// into it, with their width and height.
    fn cached(
        &self,
        scale: f32,
        theme: reshiki::canvas_theme::CanvasTheme,
    ) -> Option<(Handle, f32, f32)> {
        let raster_scale = scale * self.oversample;
        let width = ((self.hi.x - self.lo.x) * raster_scale).ceil();
        let height = ((self.hi.y - self.lo.y) * raster_scale).ceil();
        if !raster_scale.is_finite()
            || raster_scale <= 0.
            || !(1. ..=4096.).contains(&width)
            || !(1. ..=4096.).contains(&height)
        {
            return None;
        }
        let size = [width as u32, height as u32];
        let mut hasher = DefaultHasher::new();
        self.key.hash(&mut hasher);
        raster_scale.to_bits().hash(&mut hasher);
        size.hash(&mut hasher);
        theme.is_dark().hash(&mut hasher);
        let render = || pixels_on(&self.run, self.lo, raster_scale, size[0], size[1], theme);
        MODEL_IMAGES
            .with_borrow_mut(|cache| cache.get(hasher.finish(), self.owner, size, render))
            .map(|handle| (handle, width, height))
    }
}

/// The bytes `primitive` holds, its heap included, every vector at its
/// capacity: what a cache of images counts against its budget.
fn held(primitive: &Primitive) -> usize {
    use reshiki::scene::{Contact, EllipsoidSection, SurfaceFill, SurfaceGroup, SurfaceStroke};
    use std::mem::size_of;
    fn vec<T>(v: &Vec<T>) -> usize {
        v.capacity() * size_of::<T>()
    }
    fn runs(v: &Vec<Vec<World>>) -> usize {
        vec(v) + v.iter().map(vec).sum::<usize>()
    }
    let all = |v: &Vec<Primitive>| {
        (v.capacity() - v.len()) * size_of::<Primitive>() + v.iter().map(held).sum::<usize>()
    };
    size_of::<Primitive>()
        + match primitive {
            Primitive::Clip { primitives, .. }
            | Primitive::Rotated { primitives, .. }
            | Primitive::Halo { primitives, .. } => all(primitives),
            Primitive::MoLevel { level, primitives } => {
                size_of_val(level.as_ref()) + level.label.capacity() + all(primitives)
            }
            Primitive::Opacity { primitive, .. } => held(primitive),
            // Only its handle: the boxes that count their images (IRC and
            // vibration) draw a model alone, which holds no pictures.
            Primitive::Picture(_) => size_of::<reshiki::graphics::Graphic>(),
            Primitive::Path { commands, .. } | Primitive::Glow { commands, .. } => vec(commands),
            Primitive::Gradient {
                commands, stops, ..
            } => vec(commands) + vec(stops),
            Primitive::Polyline { points, .. } | Primitive::Polygon(points) => vec(points),
            Primitive::ShadedPolygon { points, stops, .. } => vec(points) + vec(stops),
            Primitive::Text { text, .. } => text.capacity(),
            Primitive::Sphere { stops, contact, .. } => {
                vec(stops)
                    + contact.as_deref().map_or(0, |c: &Contact| {
                        size_of::<Contact>() + runs(&c.region) + runs(&c.rim) + runs(&c.seams)
                    })
            }
            Primitive::Ellipsoid { stops, section, .. } => {
                vec(stops)
                    + section
                        .as_ref()
                        .map_or(0, |s: &EllipsoidSection| vec(&s.octant) + runs(&s.arcs))
            }
            Primitive::ShadedQuad { cap, stops, .. } => vec(cap) + vec(stops),
            Primitive::Contour { polygons, .. } => runs(polygons),
            Primitive::Surface { groups } => {
                vec(groups)
                    + groups
                        .iter()
                        .map(|g: &SurfaceGroup| {
                            vec(&g.fills)
                                + vec(&g.strokes)
                                + g.fills
                                    .iter()
                                    .map(|f: &SurfaceFill| {
                                        vec(&f.region)
                                            + vec(&f.tones)
                                            + f.tones.iter().map(|(t, _)| vec(t)).sum::<usize>()
                                    })
                                    .sum::<usize>()
                                + g.strokes
                                    .iter()
                                    .map(|s: &SurfaceStroke| vec(&s.paths))
                                    .sum::<usize>()
                        })
                        .sum::<usize>()
            }
            Primitive::Line(..) | Primitive::Wire { .. } | Primitive::Card { .. } => 0,
        }
}

/// A lone model can go straight to the coarse grid. With other figures
/// present, look for resting tiles that can stay sharp during the gesture.
pub(in crate::canvas) fn begin(doc: &reshiki::document::Document) {
    HAS_RASTER_RUN.set(false);
    // Orbital pictures turn together on the diagram's preview copy. Their
    // source model stays still, even when it is also visible on the paper.
    let turning = doc.models.iter().any(|m| m.turning)
        || (!doc.models.is_empty()
            && doc
                .graphics
                .iter()
                .any(|g| g.mo.as_ref().is_some_and(|mo| mo.turning)));
    let moving = turning || doc.models.iter().any(|m| m.morph.is_some_and(|t| t < 1.));
    ROTATING.set(turning);
    REUSE_STILL.set(moving && (doc.models.len() > 1 || !doc.graphics.is_empty()));
    SAMPLES.set(if moving { TURNING } else { OVERSAMPLE });
}

/// Draw a moving path animation's ink at the turning resolution, so a
/// played loop stays in the tile cache; the rest of the paper stays sharp.
pub(in crate::canvas) fn coarse(turning: bool, draw: impl FnOnce()) {
    let samples = SAMPLES.replace(TURNING);
    let rotating = ROTATING.replace(turning);
    let reuse = REUSE_STILL.replace(false);
    draw();
    REUSE_STILL.set(reuse);
    ROTATING.set(rotating);
    SAMPLES.set(samples);
}

/// Release the paper cache after a vector-only frame. Figure thumbnails and
/// clipped content also draw raster runs, even with no visible model frame.
pub(in crate::canvas) fn end() {
    if !HAS_RASTER_RUN.get() {
        TILES.take();
    }
    SAMPLES.set(OVERSAMPLE);
    ROTATING.set(false);
    REUSE_STILL.set(false);
}

/// A model primitive, or one fading in during the 2D → 3D morph.
pub(in crate::canvas) fn is_model(primitive: &Primitive) -> bool {
    match primitive {
        Primitive::Opacity { primitive, .. } => is_model(primitive),
        p => matches!(
            p,
            Primitive::Sphere { .. }
                | Primitive::Clip { .. }
                | Primitive::Ellipsoid { .. }
                | Primitive::ShadedQuad { .. }
                | Primitive::ShadedPolygon { .. }
                | Primitive::Contour { .. }
                | Primitive::Wire { .. }
                | Primitive::Card { .. }
                | Primitive::Surface { .. }
                | Primitive::Gradient { .. }
                | Primitive::Glow { .. }
        ),
    }
}

/// A primitive of a run, or one polygon of a contour in it.
type Part = (usize, Option<usize>);

/// A visible tile: its key, its device-pixel rectangle (the grid cell cut to
/// what it shows) and the parts reaching it, in order. The key covers only
/// those parts, so editing one model leaves another's tiles cached.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tile {
    key: u64,
    rect: [i64; 4],
    parts: Vec<Part>,
}

/// Clip a small surface only once. Separate clips change antialiasing where
/// the contour crosses a tile boundary, which shifts during a rigid drag.
fn surface_tile(tiles: &[Tile]) -> Option<Tile> {
    let [first, rest @ ..] = tiles else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    let mut rect = first.rect;
    for tile in rest {
        let [x0, y0, x1, y1] = tile.rect;
        rect = [
            rect[0].min(x0),
            rect[1].min(y0),
            rect[2].max(x1),
            rect[3].max(y1),
        ];
    }
    let [x0, y0, x1, y1] = rect;
    let (width, height) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    // Stay within the same upload budget as one ordinary tile, including for
    // long, narrow models.
    if !(1..=2 * TILE).contains(&width)
        || !(1..=2 * TILE).contains(&height)
        || width * height > TILE * TILE
    {
        return None;
    }
    let mut parts: Vec<_> = tiles
        .iter()
        .flat_map(|tile| tile.parts.iter().copied())
        .collect();
    parts.sort_unstable();
    parts.dedup();
    let mut hasher = DefaultHasher::new();
    "joined surface".hash(&mut hasher);
    for tile in tiles {
        tile.key.hash(&mut hasher);
    }
    Some(Tile {
        key: hasher.finish(),
        rect,
        parts,
    })
}

fn has_orbital(primitive: &Primitive) -> bool {
    match primitive {
        Primitive::Opacity { primitive, .. } => has_orbital(primitive),
        Primitive::Surface { .. } => true,
        _ => false,
    }
}

/// A contour's polygons, also while it fades in.
fn contour(primitive: &Primitive) -> Option<&[Vec<World>]> {
    match primitive {
        Primitive::Opacity { primitive, .. } => contour(primitive),
        Primitive::Contour { polygons, .. } => Some(polygons),
        _ => None,
    }
}

/// `primitive` with only the contour polygons in `keep`.
fn keep_polygons(primitive: &Primitive, keep: &[usize]) -> Primitive {
    match primitive {
        Primitive::Opacity { alpha, primitive } => Primitive::Opacity {
            alpha: *alpha,
            primitive: Box::new(keep_polygons(primitive, keep)),
        },
        Primitive::Contour { polygons, outline } => Primitive::Contour {
            polygons: keep
                .iter()
                .filter_map(|&i| polygons.get(i).cloned())
                .collect(),
            outline: *outline,
        },
        p => p.clone(),
    }
}

/// The primitives of `parts`: a contour's polygons reaching a tile stay one
/// stroke, so where they overlap they still do not darken.
fn primitives(run: &[Primitive], parts: &[Part]) -> Vec<Primitive> {
    parts
        .chunk_by(|a, b| a.0 == b.0)
        .filter_map(|chunk| {
            let &(i, polygon) = chunk.first()?;
            let p = run.get(i)?;
            Some(match polygon {
                None => p.clone(),
                Some(_) => keep_polygons(p, &chunk.iter().filter_map(|c| c.1).collect::<Vec<_>>()),
            })
        })
        .collect()
}

/// A fitted path's structure and every coordinate bit, including controls.
fn path_key(commands: &[reshiki::graphics::PathCommand], hasher: &mut DefaultHasher) {
    use reshiki::graphics::PathCommand;
    let point = |p: World, hasher: &mut DefaultHasher| {
        p.x.to_bits().hash(hasher);
        p.y.to_bits().hash(hasher);
    };
    commands.len().hash(hasher);
    for command in commands {
        match command {
            PathCommand::Move(p) => {
                0_u8.hash(hasher);
                point(*p, hasher);
            }
            PathCommand::Line(p) => {
                1_u8.hash(hasher);
                point(*p, hasher);
            }
            PathCommand::Cubic(a, b, c) => {
                2_u8.hash(hasher);
                point(*a, hasher);
                point(*b, hasher);
                point(*c, hasher);
            }
            PathCommand::Close => 3_u8.hash(hasher),
        }
    }
}

/// Hash every coordinate and colour of `primitive` exactly: its `Debug`
/// output, but a ball's contact and a surface by their bits, as that output
/// would be long.
fn key(primitive: &Primitive, hasher: &mut DefaultHasher) {
    match primitive {
        Primitive::Opacity { alpha, primitive } => {
            alpha.to_bits().hash(hasher);
            key(primitive, hasher);
        }
        Primitive::Surface { groups } => {
            groups.len().hash(hasher);
            for group in groups {
                group.alpha.to_bits().hash(hasher);
                group.fills.len().hash(hasher);
                for fill in &group.fills {
                    fill.color.hash(hasher);
                    path_key(&fill.region, hasher);
                    fill.tones.len().hash(hasher);
                    for (commands, color) in &fill.tones {
                        color.hash(hasher);
                        path_key(commands, hasher);
                    }
                }
                group.strokes.len().hash(hasher);
                for stroke in &group.strokes {
                    stroke.outline.color.hash(hasher);
                    stroke.outline.alpha.to_bits().hash(hasher);
                    stroke.outline.width.to_bits().hash(hasher);
                    path_key(&stroke.paths, hasher);
                }
            }
        }
        Primitive::Sphere {
            center,
            radius,
            focal,
            stops,
            outline,
            contact,
        } => {
            format!("{center:?}{radius:?}{focal:?}{stops:?}{outline:?}").hash(hasher);
            contact.hash(hasher);
        }
        p => format!("{p:?}").hash(hasher),
    }
}

/// Bounds and hashes of an immutable scene run. The paper owns this alongside
/// the Rc scene, so neither pointer reuse nor an edited preview can stale it.
#[derive(Clone, Default)]
pub(in crate::canvas) struct PreparedRun {
    parts: Vec<PreparedPart>,
    plan: Option<(PlanKey, std::rc::Rc<[Tile]>)>,
    #[cfg(test)]
    plans: usize,
}

#[derive(Clone)]
struct PreparedPart {
    lo: World,
    hi: World,
    key: u64,
    part: Part,
    surface: bool,
}

struct TileBuilder {
    hasher: DefaultHasher,
    rect: [i64; 4],
    parts: Vec<Part>,
}

#[derive(Clone, PartialEq, Eq)]
struct PlanKey {
    scale: u32,
    dark: bool,
    cells: [[i64; 2]; 2],
    join_surfaces: bool,
}

impl PreparedRun {
    /// Whether both runs drew with the very same tile plan.
    #[cfg(test)]
    pub(in crate::canvas) fn shares_plan_with(&self, other: &Self) -> bool {
        matches!((&self.plan, &other.plan), (Some((_, a)), Some((_, b))) if std::rc::Rc::ptr_eq(a, b))
    }

    pub fn new(run: &[Primitive]) -> Self {
        // A contour strokes every bond's outline at once; only its polygons
        // reaching a tile are copied for rasterization, with their order kept.
        let parts = run
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                let count = contour(p).map_or(1, |polygons| polygons.len());
                (0..count).map(move |j| {
                    let (part, p) = if contour(p).is_some() {
                        ((i, Some(j)), Cow::Owned(keep_polygons(p, &[j])))
                    } else {
                        ((i, None), Cow::Borrowed(p))
                    };
                    let (lo, hi) = scene::bounds(std::slice::from_ref(&*p));
                    let mut hasher = DefaultHasher::new();
                    key(&p, &mut hasher);
                    PreparedPart {
                        lo: lo.offset(-MARGIN, -MARGIN),
                        hi: hi.offset(MARGIN, MARGIN),
                        key: hasher.finish(),
                        part,
                        surface: has_orbital(&p),
                    }
                })
            })
            .collect();
        Self {
            parts,
            ..Default::default()
        }
    }

    fn plan(
        &mut self,
        camera: Camera,
        bounds: Rectangle,
        theme: reshiki::canvas_theme::CanvasTheme,
        samples: f32,
    ) -> std::rc::Rc<[Tile]> {
        let scale = camera.zoom * samples;
        let cells = [Point::ORIGIN, Point::new(bounds.width, bounds.height)].map(|p| {
            let p = camera.world(p, bounds);
            [p.x, p.y].map(|v| ((v * scale).floor() as i64).div_euclid(TILE))
        });
        let key = PlanKey {
            scale: scale.to_bits(),
            dark: theme.is_dark(),
            cells,
            join_surfaces: samples == OVERSAMPLE || ROTATING.get(),
        };
        if let Some((cached, tiles)) = &self.plan
            && *cached == key
        {
            return tiles.clone();
        }
        #[cfg(test)]
        {
            self.plans += 1;
        }
        // Visit only cells each part reaches, instead of testing every part
        // against every visible cell. Sorted cells preserve the old tile order.
        let mut cells: BTreeMap<(i64, i64), TileBuilder> = BTreeMap::new();
        let mut split_surface = false;
        let [lo, hi] = key.cells;
        for part in &self.parts {
            let b = [
                (part.lo.x * scale).floor(),
                (part.lo.y * scale).floor(),
                (part.hi.x * scale).ceil() + 1.,
                (part.hi.y * scale).ceil() + 1.,
            ]
            .map(|v| v as i64);
            let first = [
                b[0].div_euclid(TILE).max(lo[0]),
                b[1].div_euclid(TILE).max(lo[1]),
            ];
            let last = [
                (b[2] - 1).div_euclid(TILE).min(hi[0]),
                (b[3] - 1).div_euclid(TILE).min(hi[1]),
            ];
            if part.surface && first[0] <= last[0] && first[1] <= last[1] && first != last {
                split_surface = true;
            }
            for ty in first[1]..=last[1] {
                for tx in first[0]..=last[0] {
                    let cell = cells.entry((ty, tx)).or_insert_with(|| {
                        let mut hasher = DefaultHasher::new();
                        key.scale.hash(&mut hasher);
                        key.dark.hash(&mut hasher);
                        TileBuilder {
                            hasher,
                            rect: [i64::MAX, i64::MAX, i64::MIN, i64::MIN],
                            parts: vec![],
                        }
                    });
                    part.key.hash(&mut cell.hasher);
                    cell.rect = [
                        cell.rect[0].min(b[0]),
                        cell.rect[1].min(b[1]),
                        cell.rect[2].max(b[2]),
                        cell.rect[3].max(b[3]),
                    ];
                    cell.parts.push(part.part);
                }
            }
        }
        let tiles: std::rc::Rc<[Tile]> = cells
            .into_iter()
            .map(|((ty, tx), cell)| {
                let TileBuilder {
                    mut hasher,
                    rect,
                    parts,
                } = cell;
                let rect = [
                    rect[0].max(tx * TILE),
                    rect[1].max(ty * TILE),
                    rect[2].min((tx + 1) * TILE),
                    rect[3].min((ty + 1) * TILE),
                ];
                rect.hash(&mut hasher);
                Tile {
                    key: hasher.finish(),
                    rect,
                    parts,
                }
            })
            .collect();
        let tiles = if key.join_surfaces
            && split_surface
            && let Some(tile) = surface_tile(&tiles)
        {
            std::rc::Rc::from([tile])
        } else {
            tiles
        };
        self.plan = Some((key, tiles.clone()));
        tiles
    }

    fn grids(
        &mut self,
        camera: Camera,
        bounds: Rectangle,
        theme: reshiki::canvas_theme::CanvasTheme,
        mut draw: impl FnMut(&[Tile], f32, Option<[i64; 2]>),
    ) {
        if REUSE_STILL.get() && TILES.with_borrow(|cache| !cache.tiles.is_empty()) {
            let fine = self.plan(camera, bounds, theme, OVERSAMPLE);
            let fine_origin = fine.first().map(|tile| [tile.rect[0], tile.rect[1]]);
            let (mut still, mut moving): (Vec<&Tile>, Vec<&Tile>) = TILES.with_borrow(|cache| {
                fine.iter()
                    .partition(|tile| cache.tiles.contains_key(&tile.key))
            });
            if moving.is_empty() {
                draw(&fine, OVERSAMPLE, fine_origin);
                return;
            }
            // Adjacent models can share one run. Keep touching tiles together:
            // a primitive crossing a grid boundary must be sampled and snapped
            // the same way on both sides. The bounds include the ink margin.
            while let Some(changed) = moving.pop() {
                if still.is_empty() {
                    break;
                }
                let [x0, y0, x1, y1] = changed.rect;
                still.retain(|tile| {
                    let [a, b, c, d] = tile.rect;
                    if a <= x1 && c >= x0 && b <= y1 && d >= y0 {
                        moving.push(*tile);
                        false
                    } else {
                        true
                    }
                });
            }
            if !still.is_empty() {
                let tiles: Vec<_> = still.into_iter().cloned().collect();
                draw(&tiles, OVERSAMPLE, fine_origin);
                // Remove only what we drew. The coarser grid can reach other
                // parts just outside the visible fine cells at a viewport edge.
                let retained: std::collections::HashSet<_> = tiles
                    .iter()
                    .flat_map(|tile| tile.parts.iter().copied())
                    .collect();
                let mut changed = Self {
                    parts: self
                        .parts
                        .iter()
                        .filter(|p| !retained.contains(&p.part))
                        .cloned()
                        .collect(),
                    ..Default::default()
                };
                draw(&changed.plan(camera, bounds, theme, TURNING), TURNING, None);
                return;
            }
        }
        let samples = SAMPLES.get();
        draw(&self.plan(camera, bounds, theme, samples), samples, None);
    }

    pub fn draw(
        &mut self,
        frame: &mut layered::Frame<'_>,
        run: &[Primitive],
        camera: Camera,
        bounds: Rectangle,
        opacity: f32,
        drag_origin: Option<Camera>,
    ) {
        HAS_RASTER_RUN.set(true);
        self.grids(
            camera,
            bounds,
            frame.canvas_theme(),
            |tiles, samples, anchor_origin| {
                draw_tiles(
                    frame,
                    run,
                    (tiles, samples, anchor_origin),
                    camera,
                    bounds,
                    opacity,
                    drag_origin,
                );
            },
        );
    }
}

#[cfg(test)]
fn plan(run: &[Primitive], camera: Camera, bounds: Rectangle) -> Vec<Tile> {
    plan_on(run, camera, bounds, Default::default())
}

#[cfg(test)]
fn plan_on(
    run: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Vec<Tile> {
    let mut prepared = PreparedRun::new(run);
    prepared.plan(camera, bounds, theme, SAMPLES.get()).to_vec()
}

/// Draw a run of consecutive model primitives as the tiles that show.
pub(in crate::canvas) fn draw(
    frame: &mut layered::Frame<'_>,
    run: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    opacity: f32,
) {
    PreparedRun::new(run).draw(frame, run, camera, bounds, opacity, None);
}

/// All tiles in a run use one sample grid. Software image positions are
/// integral in sample space, so round the drag delta once for the whole run.
/// On GPU, snap the tile grid origin to an integer logical pixel so 512-texel
/// tile seams land between 1× pixel centers and never clamp bilinear
/// downsampling against an adjacent atlas entry's edge padding.
fn tile_anchor(origin: Point, delta: Vector, samples: f32, software: bool) -> Point {
    // Round uniformly toward +infinity for the tile origin so splitting off a
    // negative-x tile never shifts stationary tiles by one grid step.
    let grid = if software { samples } else { 1. };
    let snap_origin = |v: f32| (v * grid + 0.5).floor() / grid;
    let snap_delta = |v: f32| (v * samples).round() / samples;
    let delta = if software {
        Vector::new(snap_delta(delta.x), snap_delta(delta.y))
    } else {
        delta
    };
    Point::new(snap_origin(origin.x), snap_origin(origin.y)) + delta
}

/// Anchor a run's raster coordinates `(ax, ay)` to logical screen space at
/// the world-origin tile grid, whichever tile comes first or however the run
/// was split across cells. GPU seams land on integer logical pixels, software
/// tiles on its sample grid.
fn run_anchor(
    origin: [i64; 2],
    start: Camera,
    delta: Vector,
    bounds: Rectangle,
    oversample: f32,
    software: bool,
) -> ([i64; 2], Point) {
    // Splitting off a leading tile must not move the others, so both
    // renderers anchor at raster 0. Software keeps its sample grid and delta.
    let [gx, gy] = origin.map(|v| v.div_euclid(TILE) * TILE);
    let logical = |v: i64| v as f32 / oversample;
    let base = tile_anchor(
        start.screen(World::default(), bounds),
        delta,
        oversample,
        software,
    );
    ([gx, gy], base + Vector::new(logical(gx), logical(gy)))
}

fn draw_tiles(
    frame: &mut layered::Frame<'_>,
    run: &[Primitive],
    (tiles, oversample, anchor_origin): (&[Tile], f32, Option<[i64; 2]>),
    camera: Camera,
    bounds: Rectangle,
    opacity: f32,
    drag_origin: Option<Camera>,
) {
    let scale = camera.zoom * oversample;
    let theme = frame.canvas_theme();
    let Some([first_x, first_y, ..]) = tiles.first().map(|tile| tile.rect) else {
        return;
    };
    let origin = anchor_origin.unwrap_or([first_x, first_y]);
    let start = drag_origin.unwrap_or(camera);
    let delta = Vector::new(
        (start.center.x - camera.center.x) * camera.zoom,
        (start.center.y - camera.center.y) * camera.zoom,
    );
    let ([ax, ay], anchor) = run_anchor(
        origin,
        start,
        delta,
        bounds,
        oversample,
        frame.uses_tiny_skia(),
    );
    let logical = |v: i64| v as f32 / oversample;
    #[cfg(not(target_arch = "wasm32"))]
    let mut fresh = render_cold(run, tiles, scale, theme);
    #[cfg(target_arch = "wasm32")]
    let mut fresh: Vec<Option<Vec<u8>>> = Vec::new();
    frame.split();
    for (i, tile) in tiles.iter().enumerate() {
        let [x0, y0, x1, y1] = tile.rect;
        let size = [(x1 - x0) as u32, (y1 - y0) as u32];
        let render = || {
            #[cfg(test)]
            TILE_RENDERS.with(|n| n.set(n.get() + 1));
            fresh
                .get_mut(i)
                .and_then(Option::take)
                .or_else(|| tile_pixels(run, tile, scale, theme))
        };
        let Some(handle) = TILES.with_borrow_mut(|cache| cache.get(tile.key, 0, size, render))
        else {
            continue;
        };
        let start_x = anchor.x + logical(x0 - ax);
        let start_y = anchor.y + logical(y0 - ay);
        let end_x = anchor.x + logical(x1 - ax);
        let end_y = anchor.y + logical(y1 - ay);
        frame.draw_tile(
            Rectangle::new(
                Point::new(start_x, start_y),
                Size::new(end_x - start_x, end_y - start_y),
            ),
            canvas::Image::new(handle).opacity(opacity),
            oversample,
        );
    }
    frame.split();
}

/// The pixels of `tile`, cut from `run` at `scale` raster pixels per unit.
fn tile_pixels(
    run: &[Primitive],
    tile: &Tile,
    scale: f32,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Option<Vec<u8>> {
    let [x0, y0, x1, y1] = tile.rect;
    pixels_on(
        &primitives(run, &tile.parts),
        World::new(x0 as f32 / scale, y0 as f32 / scale),
        scale,
        (x1 - x0) as u32,
        (y1 - y0) as u32,
        theme,
    )
}

/// A busy figure's first frame can miss several tiles, each its own SVG
/// parse and resvg pass. Render a few of them on scoped threads; the cache
/// still looks up, admits and evicts every tile in order on this thread.
/// Empty, and no threads, for warm frames and a single cold tile.
#[cfg(not(target_arch = "wasm32"))]
fn render_cold(
    run: &[Primitive],
    tiles: &[Tile],
    scale: f32,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Vec<Option<Vec<u8>>> {
    // At most 16 MB of tiles at once, on at most four threads.
    const MOST: usize = 16;
    const WORKERS: usize = 4;
    if tiles.len() < 2 {
        return Vec::new();
    }
    let cold: Vec<(usize, &Tile)> = TILES.with_borrow(|cache| {
        tiles
            .iter()
            .enumerate()
            .filter(|(_, tile)| !cache.tiles.contains_key(&tile.key))
            .take(MOST)
            .collect()
    });
    if cold.len() < 2 {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(WORKERS)
        .min(cold.len());
    if workers < 2 {
        return Vec::new();
    }
    let mut pixels = vec![None; tiles.len()];
    std::thread::scope(|scope| {
        let threads: Vec<_> = cold
            .chunks(cold.len().div_ceil(workers))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|&(i, tile)| (i, tile_pixels(run, tile, scale, theme)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for thread in threads {
            let rendered = thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            for (i, tile) in rendered {
                if let Some(slot) = pixels.get_mut(i) {
                    *slot = tile;
                }
            }
        }
    });
    pixels
}

/// Straight-alpha RGBA pixels of `run`, rendered as figure export does.
#[cfg(test)]
pub(in crate::canvas) fn pixels(
    run: &[Primitive],
    origin: World,
    scale: f32,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    pixels_on(run, origin, scale, width, height, Default::default())
}

fn pixels_on(
    run: &[Primitive],
    origin: World,
    scale: f32,
    width: u32,
    height: u32,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Option<Vec<u8>> {
    let hi = origin.offset(width as f32 / scale, height as f32 / scale);
    let svg = scene::svg_raster_part_on(run, origin, hi, theme, Some(theme.background()));
    let tree = reshiki::export::parse_svg(svg).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut rgba = pixmap.take();
    demultiply(&mut rgba)?;
    Some(rgba)
}

/// Straight alpha from premultiplied RGBA, in place. Only edge and
/// translucent pixels change: a clear pixel is all zero and an opaque one
/// already straight.
fn demultiply(rgba: &mut [u8]) -> Option<()> {
    for p in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = *p;
        if !matches!(a, 0 | 255) {
            let c = resvg::tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a)?.demultiply();
            *p = [c.red(), c.green(), c.blue(), a];
        }
    }
    Some(())
}

#[cfg(test)]
mod tests;

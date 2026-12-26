//! Retain the canvas program's geometry order across vector and raster layers.
//! Standard Canvas batches all pictures above all paths within one GPU layer.
use iced::advanced::Renderer as _;
use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, mouse, renderer,
    widget::{Operation, Tree, tree},
};
use iced::widget::canvas::{self, Program};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};
use std::rc::Rc;

pub(super) type RetainedGeometry =
    <canvas::Geometry as iced::advanced::graphics::cache::Cached>::Cache;

/// Layers drawn shifted by a pan since their geometry was retained.
pub type Shifts = Vec<(std::ops::Range<usize>, Vector)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FrameKey {
    clip: [u32; 4],
    offset: [u32; 2],
    dark: bool,
}

struct Shared<P>(Rc<P>);
impl<M, P: Program<M>> Program<M> for Shared<P> {
    type State = P::State;
    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        self.0.update(state, event, bounds, cursor)
    }
    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        self.0.draw(state, renderer, theme, bounds, cursor)
    }
    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        self.0.mouse_interaction(state, bounds, cursor)
    }
}
type Describe<P, S> = fn(&P, &S, Rectangle, &mut dyn Operation);

pub struct LayeredCanvas<P: Program<M>, M> {
    program: Rc<P>,
    inner: canvas::Canvas<Shared<P>, M>,
    shifts: Option<fn(&P::State) -> Shifts>,
    describe: Option<Describe<P, P::State>>,
    sync_state: Option<fn(&P, &mut P::State)>,
}
pub fn canvas<P: Program<M>, M>(program: P) -> LayeredCanvas<P, M> {
    let program = Rc::new(program);
    LayeredCanvas {
        inner: canvas::Canvas::new(Shared(program.clone())),
        program,
        shifts: None,
        describe: None,
        sync_state: None,
    }
}
impl<P: Program<M>, M> LayeredCanvas<P, M> {
    /// Read the [`Shifts`] of the layers the program just drew from its state.
    pub fn shifted(mut self, shifts: fn(&P::State) -> Shifts) -> Self {
        self.shifts = Some(shifts);
        self
    }
    /// Reconcile a retained canvas with its current program before drawing or input.
    pub fn sync_state(mut self, sync: fn(&P, &mut P::State)) -> Self {
        self.sync_state = Some(sync);
        self
    }
    pub fn describe(mut self, describe: Describe<P, P::State>) -> Self {
        self.describe = Some(describe);
        self
    }
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.inner = self.inner.width(width);
        self
    }
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.inner = self.inner.height(height);
        self
    }
}
impl<P: Program<M>, M> Widget<M, Theme, Renderer> for LayeredCanvas<P, M> {
    fn tag(&self) -> tree::Tag {
        self.inner.tag()
    }
    fn state(&self) -> tree::State {
        let mut state = self.inner.state();
        if let Some(sync) = self.sync_state {
            sync(&self.program, state.downcast_mut());
        }
        state
    }
    fn diff(&self, tree: &mut Tree) {
        if let Some(sync) = self.sync_state {
            sync(&self.program, tree.state.downcast_mut());
        }
    }
    fn size(&self) -> Size<Length> {
        self.inner.size()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.inner.layout(tree, renderer, limits)
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.inner.operate(tree, layout, renderer, operation);
        if let Some(describe) = self.describe {
            describe(
                &self.program,
                tree.state.downcast_ref(),
                layout.bounds(),
                operation,
            );
        }
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.inner.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width < 1. || bounds.height < 1. {
            return;
        }
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let clip = Rectangle {
            x: visible.x - bounds.x,
            y: visible.y - bounds.y,
            width: visible.width,
            height: visible.height,
        };
        let state = tree.state.downcast_ref::<P::State>();
        let layers = self.program.draw(state, renderer, theme, bounds, cursor);
        let shifts = self.shifts.map(|shifts| shifts(state)).unwrap_or_default();
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            for (i, geometry) in layers.into_iter().enumerate() {
                let shift = shifts
                    .iter()
                    .find(|(layers, _)| layers.contains(&i))
                    .map_or(Vector::ZERO, |(_, shift)| *shift);
                renderer.with_layer(clip, |renderer| {
                    renderer.with_translation(shift, |renderer| renderer.draw_geometry(geometry));
                });
            }
        });
    }
}
impl<'a, P: Program<M> + 'a, M: 'a> From<LayeredCanvas<P, M>> for Element<'a, M> {
    fn from(canvas: LayeredCanvas<P, M>) -> Self {
        Element::new(canvas)
    }
}

/// Split only around pictures, keeping the ordinary all-vector path inexpensive.
pub struct Frame<'a> {
    renderer: &'a Renderer,
    clip: Rectangle,
    offset: Vector,
    current: canvas::Frame,
    layers: Vec<canvas::Geometry>,
    shifts: Shifts,
    dark: bool,
    /// Screen-space labels and badges already drawn above the document.
    overlay_obstacles: Vec<Rectangle>,
    pub(super) text_cache: Option<&'a std::cell::RefCell<super::text_cache::TextCache>>,
}
impl<'a> Frame<'a> {
    pub fn new(renderer: &'a Renderer, size: Size) -> Self {
        Self::clipped(renderer, Rectangle::with_size(size), Vector::ZERO)
    }
    pub fn clipped(renderer: &'a Renderer, clip: Rectangle, offset: Vector) -> Self {
        let mut current = canvas::Frame::with_bounds(renderer, clip);
        current.translate(offset);
        Self {
            renderer,
            clip,
            offset,
            current,
            layers: vec![],
            shifts: vec![],
            dark: false,
            overlay_obstacles: vec![],
            text_cache: None,
        }
    }
    pub fn with_theme(mut self, theme: &Theme) -> Self {
        self.dark = crate::appearance::is_dark(theme);
        self
    }
    pub(super) fn canvas_theme(&self) -> reshiki::canvas_theme::CanvasTheme {
        if self.dark {
            reshiki::canvas_theme::CanvasTheme::Dark
        } else {
            reshiki::canvas_theme::CanvasTheme::Light
        }
    }
    /// Reserve visible overlay ink for later badges to avoid.
    pub(super) fn reserve_overlay(&mut self, bounds: Rectangle) {
        self.overlay_obstacles.push(bounds);
    }
    pub(super) fn overlay_obstacles(&self) -> &[Rectangle] {
        &self.overlay_obstacles
    }
    pub(super) fn with_text_cache(
        mut self,
        cache: &'a std::cell::RefCell<super::text_cache::TextCache>,
    ) -> Self {
        self.text_cache = Some(cache);
        self
    }
    pub fn with_canvas(mut self, theme: reshiki::canvas_theme::CanvasTheme) -> Self {
        self.dark = theme.is_dark();
        self
    }
    pub(super) fn key(&self) -> FrameKey {
        FrameKey {
            clip: [
                self.clip.x.to_bits(),
                self.clip.y.to_bits(),
                self.clip.width.to_bits(),
                self.clip.height.to_bits(),
            ],
            offset: [self.offset.x.to_bits(), self.offset.y.to_bits()],
            dark: self.dark,
        }
    }
    /// A separate layer with the same coordinates, colors and fonts, clipped
    /// `margin` beyond this frame's edges. Draw it as if the frame were that
    /// much larger on every side.
    pub(super) fn layer(&self, margin: Vector) -> Self {
        let clip = Rectangle {
            x: self.clip.x - margin.x,
            y: self.clip.y - margin.y,
            width: self.clip.width + 2. * margin.x,
            height: self.clip.height + 2. * margin.y,
        };
        Self {
            dark: self.dark,
            text_cache: self.text_cache,
            ..Self::clipped(self.renderer, clip, self.offset - margin)
        }
    }
    fn display_style(&self, style: canvas::Style) -> canvas::Style {
        match style {
            canvas::Style::Solid(color) => crate::appearance::color(self.dark, color).into(),
            gradient => gradient,
        }
    }
    pub fn fill(&mut self, path: &canvas::Path, fill: impl Into<canvas::Fill>) {
        let mut fill = fill.into();
        fill.style = self.display_style(fill.style);
        self.current.fill(path, fill);
    }
    pub fn fill_rectangle(&mut self, at: iced::Point, size: Size, fill: impl Into<canvas::Fill>) {
        let mut fill = fill.into();
        fill.style = self.display_style(fill.style);
        self.current.fill_rectangle(at, size, fill);
    }
    pub fn stroke<'s>(&mut self, path: &canvas::Path, stroke: impl Into<canvas::Stroke<'s>>) {
        let mut stroke = stroke.into();
        stroke.style = self.display_style(stroke.style);
        self.current.stroke(path, stroke);
    }
    pub fn fill_text(&mut self, text: impl Into<canvas::Text>) {
        let mut text = text.into();
        text.color = crate::appearance::color(self.dark, text.color);
        self.current.fill_text(text);
    }
    pub(super) fn uses_tiny_skia(&self) -> bool {
        // ReShiki Lite has no other renderer, so `Renderer` is not an enum there.
        #[cfg(software_renderer)]
        {
            true
        }
        #[cfg(all(
            not(software_renderer),
            not(target_arch = "wasm32"),
            any(windows, test)
        ))]
        {
            matches!(self.renderer, Renderer::Secondary(_))
        }
        #[cfg(not(any(
            software_renderer,
            all(not(target_arch = "wasm32"), any(windows, test))
        )))]
        {
            false
        }
    }
    /// Draw a paper tile whose origin is snapped to its raster sample grid.
    pub(super) fn draw_tile(&mut self, bounds: Rectangle, image: canvas::Image, samples: f32) {
        // iced_tiny_skia converts the transformed origin to image pixels with
        // an integer cast. Rectangle::with_vertices can put a grid-aligned
        // origin just below that integer, shifting the whole tile by one sample
        // when a translation changes its clipping or width. Round both static
        // and dragged tiles to the nearest sample.
        let bounds = if self.uses_tiny_skia() {
            Rectangle {
                x: bounds.x + (0.5 / samples).copysign(bounds.x + self.offset.x),
                y: bounds.y + (0.5 / samples).copysign(bounds.y + self.offset.y),
                ..bounds
            }
        } else {
            bounds
        };
        self.current.draw_image(bounds, image);
    }
    pub fn split(&mut self) {
        let mut next = canvas::Frame::with_bounds(self.renderer, self.clip);
        next.translate(self.offset);
        self.layers
            .push(std::mem::replace(&mut self.current, next).into_geometry());
    }
    /// Inserts reusable geometry at this point in the layer order.
    pub(super) fn cached(&mut self, cache: &canvas::Cache, draw: impl FnOnce(&mut canvas::Frame)) {
        self.split();
        self.layers
            .push(cache.draw_with_bounds(self.renderer, self.clip, |frame| {
                frame.translate(self.offset);
                draw(frame);
            }));
    }
    /// Append a complete retained layer sequence, preserving picture ordering,
    /// drawn `shift` from where it was retained.
    pub(super) fn retained(&mut self, geometry: &[RetainedGeometry], shift: Vector) {
        use iced::advanced::graphics::cache::Cached;
        self.split();
        let start = self.layers.len();
        self.layers.extend(geometry.iter().map(Cached::load));
        if shift != Vector::ZERO {
            self.shifts.push((start..self.layers.len(), shift));
        }
    }
    pub fn finish(self) -> Vec<canvas::Geometry> {
        self.finish_shifted().0
    }
    /// The layers and how far to shift each retained one; [`Self::finish`]
    /// suits frames without retained geometry.
    pub(super) fn finish_shifted(mut self) -> (Vec<canvas::Geometry>, Shifts) {
        self.split();
        (self.layers, self.shifts)
    }
}
impl std::ops::Deref for Frame<'_> {
    type Target = canvas::Frame;
    fn deref(&self) -> &Self::Target {
        &self.current
    }
}
impl std::ops::DerefMut for Frame<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.current
    }
}

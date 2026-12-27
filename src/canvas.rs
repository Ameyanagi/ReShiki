//! The molecule canvas: the iced program that draws the paper and turns pointer
//! events into drawing edits. This root holds the shared canvas types and the
//! `Program` entry points; the submodules do the work:
//!
//! - `cache`: document-derived scene, selection and guide data reused across frames.
//! - `dashes`: dashed strokes that keep curves inside each dash.
//! - `grid`: the paper's dot grid and its retained geometry.
//! - `guides`: rulers, crosshair and measuring units.
//! - `hit`: which objects a pointer or region selects, and where a drawn bond attaches.
//! - `input`: pointer and keyboard events, split into presses, motion and releases.
//! - `layered`: keeps geometry order across vector and raster layers.
//! - `markers`: selection decorations retained with the current scene.
//! - `ms_scissors`: temporary fragment measurements and their isotope envelopes.
//! - `movement`: the move constraint shared by the drag preview and the committed edit.
//! - `optimization`: pointer interaction for a detached optimization preview.
//! - `pages`: page sheets behind the drawing.
//! - `paper`: draws the paper layer by layer, previewing the active gesture.
//! - `previews`: thumbnail, inspector, palette and proposal canvas programs.
//! - `render`: tessellates scene primitives into a layered frame.
//! - `selection`: the selection box, its transform handles and drags.
//! - `smart_guides`: snaps dragged edges, centers and gaps to other objects.
//! - `snapping`: where a gesture lands, shared by event handling and the drag preview.
//! - `text_cache`: bounded, position-independent text outlines.
//! - `tilt`: screen-space tilt gestures.
//! - `tool`: drawing tools and their status-bar hints.
//! - `viewer`: the drawing in a read-only editor, panned and zoomed only.

mod cache;
mod dashes;
#[cfg(test)]
mod drawing_polish_qa;
mod grid;
pub mod guides;
mod hit;
mod input;
pub(crate) mod isotope_envelope;
pub mod layered;
mod markers;
mod models3d;
#[cfg(all(test, feature = "xtb"))]
pub(crate) use models3d::model_images_of;
pub(crate) use models3d::{ModelImage, forget_model_images};
mod movement;
pub(crate) mod ms_scissors;
pub(crate) mod nmr;
pub(crate) mod optimization;
pub(crate) mod overlay;
mod pages;
mod paper;
mod path_animation;
pub(crate) use path_animation::PathEdit;
pub(crate) mod pick;
mod previews;
mod purpose;
mod render;
mod selection;
mod smart_guides;
mod snapping;
mod text_cache;
pub(crate) mod tilt;
pub(crate) mod tlc;
mod tool;
pub(crate) mod viewer;

#[cfg(test)]
mod bond_text_render_tests;
#[cfg(test)]
mod bond_text_tests;
#[cfg(test)]
mod table_hit_tests;
#[cfg(test)]
pub(crate) use bond_text_tests::bond_text_drag_edits;
#[cfg(test)]
pub(crate) mod label_click_tests;
#[cfg(test)]
pub(crate) mod performance;
#[cfg(test)]
pub(crate) use performance::{
    linked_mo_release, mo_thumbnail_pixels, placed_figure_releases, placed_figures,
};
#[cfg(test)]
mod render_parity_tests;
#[cfg(test)]
pub(crate) mod rotation_gesture_tests;
#[cfg(test)]
mod shift_click_tests;
#[cfg(test)]
mod template_style_tests;

#[cfg(test)]
pub(crate) mod pen_tests;
#[cfg(test)]
mod transform_shortcut_tests;

use grid::GridCache;
pub(crate) use hit::{
    Probe, atom_label_at, nearest_atom, nearest_bond, probe_at, selected_bond_at, selected_model_at,
};
pub use hit::{bond_text_at, hit_object};
use iced::widget::canvas::{self, Action, Geometry, Path, Stroke};
use iced::{Color, Event, Point, Rectangle, Renderer, Theme, Vector, mouse};
pub(crate) use paper::HINT_STRIP_HEIGHT_PX;
pub(crate) use paper::{BondChangeKind, BondChangeMark, draw_bond_changes};
#[cfg(any(not(any(target_arch = "wasm32", feature = "desktop-lite")), test))]
pub use previews::DrawingPreview;
pub use previews::{
    ArrowPreview, DrawingThumbnail, EquipmentThumbnail, OwnedDrawingPreview, PalettePreview,
    ScientificPreview, TemplateAnchorPreview, TemplateThumbnail,
};
pub(crate) use previews::{HydrogenChip, HydrogenTone, MapChip, Picks, PinPicker};
pub(crate) use render::draw_document_with_minimum_stroke;
use reshiki::{
    arrow_anchors::Pick,
    arrows::{ArrowStyle, Preset},
    chains::{BondDrawing, ChainDrawing},
    document::{Document, Point as World},
    graphics::{ArcGeometry, BracketSides, GraphicStyle},
    scientific::Phase,
};
pub(crate) use selection::{FRAME_PADDING_PX, ROTATION_KNOB_RADIUS_PX, ROTATION_STEM_PX, rotate};
use selection::{Handle, SelectionBox, TransformDrag};
use std::sync::LazyLock;
pub(crate) use text_cache::prepare_fonts;
pub use tool::Tool;

// Names the use super::* test modules resolve through this root.
#[cfg(test)]
use grid::grid_dots;
#[cfg(test)]
use hit::{bond_target, bond_target_with, hit_selection, region_selection};
#[cfg(test)]
pub(crate) use previews::PREVIEWS_BUILT;
#[cfg(test)]
use previews::PreviewState;
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
pub use previews::{
    CompareFrame, CompareMark, ComparePaint, ComparePlace, ComparePreview, CompareSwatch,
    compare_zoom,
};
#[cfg(test)]
use render::draw_primitives;
#[cfg(test)]
use reshiki::chains::{self, ChainMode};
#[cfg(test)]
use reshiki::graphics::{Graphic, GraphicKind, PathCommand};
pub(crate) mod pen;
#[cfg(test)]
use reshiki::scene::{Primitive, primitives};
#[cfg(test)]
use smart_guides::{Axis, Guide};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformField {
    Rotation,
    Scale,
    Width,
    Height,
}

#[derive(Debug, Clone)]
pub enum Edit {
    /// Retain a completed measurement without editing the drawing. Empty clears it.
    MsFragments(Vec<ms_scissors::FragmentReadout>),
    /// A disposable tube-bend handle updates the app-owned preview only.
    TubeBendDrag {
        token: (u64, u64),
        at: World,
    },
    /// Release the rotating leg, committing the final preview only after a drag.
    TubeBendFinish {
        token: (u64, u64),
        at: Option<World>,
    },
    /// The pointer capture was lost; discard this uncommitted rotation.
    TubeBendAbort {
        token: (u64, u64),
    },
    /// Mouse edits emitted together when a pending touch becomes a tap or drag.
    Touch(Vec<Edit>),
    ContextMenu {
        position: Point,
        /// Where the press was, on the paper.
        at: World,
        selected: Vec<u64>,
        /// The exact secondary-click hit before logical groups or the current
        /// selection expand it. Object-specific commands must use this target.
        hit: Vec<u64>,
    },
    EraseStart(World),
    EraseTo(World, World),
    EraseEnd,
    /// Edit a caption, or the text a closed shape holds.
    BeginText(u64),
    /// A Text-tool Option/Alt-click: label the atom there
    /// with the last committed label, as ChemDraw repeats labels.
    RepeatLabel(World),
    /// Open an existing numeric control without transforming the drawing.
    BeginTransform(TransformField),
    Hover(Option<World>),
    /// Native pointer motion stays relative to the canvas center until consumed,
    /// so preceding wheel packets in the same Iced batch cannot stale its world point.
    PointerHover(Option<Vector>),
    /// Keep the profile readout at the state hidden by a move or resize preview.
    PauseProfileAnimation,
    /// A placed path animation's bar or turn drag.
    PathAnimation(PathEdit),
    Chain {
        points: Vec<World>,
        source: Option<u64>,
        source_text: Option<u64>,
        target: Option<u64>,
    },
    Graphic(World, World, bool),
    PenSegment(pen::Stroke),
    /// Capture orbital snap preference and temporary bypass at release, just
    /// as the live preview uses them; a chemical symbol's attachment is separate.
    Orbital(World, World, bool, bool),
    GraphicPoint(u64, usize, World),
    MoLevelClick(u64, u8, usize),
    /// Turn or reset the orbital pictures inside a placed MO diagram.
    MoDiagramView(u64, Option<[f32; 4]>),
    /// Move a connected path handle, optionally breaking its node's tangency.
    PathPoint {
        id: u64,
        index: usize,
        point: World,
        free: bool,
    },
    /// The app counts consecutive node clicks before cycling the node type.
    PathNodeClick(u64, usize),
    /// The pointer and whether Option/Alt or Shift freed the orbit.
    AtomMark(u64, usize, World, bool),
    AtomIndicator(reshiki::atom_labels::Owner, World),
    /// Move the repeat label beside a bracket by this much.
    RepeatLabelMove(u64, World),
    ArrowHandle(u64, usize, World),
    /// Set a parameter of an equipment piece: a part's handle was dragged or clicked.
    PieceParam {
        id: u64,
        param: String,
        value: reshiki::equipment::eval::Value,
    },
    /// Change a straight tube's Length while keeping its opposite end fixed.
    TubeEnd {
        id: u64,
        param: String,
        end: String,
        value: reshiki::equipment::eval::Value,
    },
    /// Drag a hose's end or middle to this point.
    HoseGrip {
        id: u64,
        grip: reshiki::equipment::solve::hose::Grip,
        to: World,
    },
    /// Lay the armed hose from one point to another; a click passes one point twice.
    Hose(World, World),
    /// Move an arrow node's direction control alone, making the node a Corner.
    ArrowControlFree(u64, usize, World),
    /// Split the arrow's shaft at this point with a new node.
    ArrowNodeInsert(u64, World),
    /// The app counts consecutive clicks on an arrow node like path nodes.
    ArrowNodeClick(u64, usize),
    ArrowClick(u64),
    ArrowTarget(World, bool),
    CancelArrowSource,
    Select(Vec<u64>),
    /// A plain click inside a 2+ selection makes the clicked piece of it the
    /// key object Align and Distribute reference; the selection is untouched.
    DesignateKeyObject(Vec<u64>),
    /// Preserve the exact mouse position for a keyboard hotspot handoff.
    SelectAt(Vec<u64>, World),
    /// A direct bond pick keeps its identity distinct from two selected atoms.
    SelectBond(u64, u64, World),
    /// Updates selection immediately while leaving the pointer's click sequence alone.
    SelectBeforeInspector {
        ids: Vec<u64>,
        bond: Option<(u64, u64)>,
        point: World,
    },
    /// The pending click remained a single click, so Properties can open.
    RevealSelection(World),
    /// An armed eyedropper sampled this point; the app resolves the color
    /// under it and applies it to the pane that armed the pick.
    SampleColor(World, f32),
    /// A right-click ended color picking without changing anything.
    StopColorPick,
    /// Select the shown model independently of its linked 2D drawing.
    SelectModelView(u64),
    /// Move the shown model in drawing units, leaving its atoms in place.
    MoveModelView(u64, World),
    /// Retarget the keyboard hotspot after committing a pointer drag.
    Release(Box<Edit>, World),
    RelaxDragStart {
        session: u64,
        atom: u64,
    },
    RelaxDragTarget {
        session: u64,
        atom: u64,
        target: World,
    },
    RelaxDragEnd {
        session: u64,
        atom: u64,
        target: Option<World>,
    },
    RelaxDragCancel {
        session: u64,
    },
    RelaxRotate {
        session: u64,
        x: f64,
        y: f64,
    },
    Move(Vec<u64>, f32, f32),
    /// Stretch a bridge without invoking automatic ring fusion or atom merging.
    StretchBond {
        fixed: u64,
        moving: u64,
        length: f32,
    },
    /// Copy the objects to the offset, leaving the originals in place.
    Duplicate(Vec<u64>, f32, f32),
    Tilt {
        ids: Vec<u64>,
        x: f32,
        y: f32,
    },
    Transform {
        ids: Vec<u64>,
        pivot: World,
        scale: f32,
        rotation: f32,
    },
    ScaleAxes {
        ids: Vec<u64>,
        pivot: World,
        x: f32,
        y: f32,
    },
    /// Turn the 3D model of these atoms to the unit quaternion `rotation`.
    ModelView {
        atoms: Vec<u64>,
        rotation: [f32; 4],
    },
    /// Scale the frames of the shown 3D models among `ids` about `pivot`.
    ResizeModels {
        ids: Vec<u64>,
        pivot: World,
        scale: f32,
    },
    Bond(World, World, Option<u64>, Option<u64>),
    TextBond {
        source: Option<u64>,
        source_text: Option<u64>,
        start: World,
        end: Option<World>,
        target: Option<u64>,
        target_text: Option<u64>,
    },
    TextBondRefused(String),
    PlaneBond(u64, reshiki::projection::growth::Endpoint),
    Ring(World, Option<World>),
    DelocalizedRing(World, Option<World>, u8),
    RingPreset(reshiki::rings::Preset, World, Option<World>, bool, bool),
    Template(World, Option<World>),
    /// Place the armed equipment piece centred here.
    Piece(World),
    /// Place the icon armed in the Icons browser centred here.
    Icon(World),
    Click(World),
    /// A raw measurement or rim click owned by the detached equipment draft.
    EquipmentAuthoringPoint(World),
    EquipmentAuthoringShape {
        at: World,
        reach: f32,
    },
    EquipmentAuthoringTestStart(u64),
    EquipmentAuthoringTestCancel(u64),
    EquipmentAuthoringTest {
        at: World,
        epoch: u64,
        reach: f32,
        finish: bool,
    },
    /// Legacy/programmatic camera edits use world coordinates.
    Pan(f32, f32),
    Zoom(f32, World),
    /// Wheel packets retain screen pixels across an Iced event batch. The
    /// pointer is an offset from the canvas center, independent of its camera.
    Navigate(Navigation, Vector),
    /// Double-tapping empty paper on a phone fits the drawing.
    Fit,
}

impl Edit {
    pub(crate) fn is_hover(&self) -> bool {
        matches!(self, Self::Hover(_) | Self::PointerHover(_))
    }

    pub(crate) fn is_camera(&self) -> bool {
        matches!(self, Self::Pan(..) | Self::Zoom(..) | Self::Navigate(..))
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Navigation {
    Pan(Vector),
    Zoom(f32),
    Pinch { factor: f32, pan: Vector },
}
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub center: World,
    pub zoom: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            center: World::default(),
            zoom: 1.0,
        }
    }
}
impl Camera {
    /// Resolve a wheel packet through the current camera, not the view that
    /// emitted it: Iced can collect mixed pan/zoom events before rebuilding.
    pub(crate) fn navigate(
        &mut self,
        navigation: Navigation,
        offset: Vector,
        min_zoom: f32,
    ) -> World {
        match navigation {
            Navigation::Pinch { factor, pan } => {
                self.navigate(Navigation::Zoom(factor), offset, min_zoom);
                self.navigate(Navigation::Pan(pan), offset + pan, min_zoom)
            }
            Navigation::Pan(delta) => {
                self.center = self
                    .center
                    .offset(-delta.x / self.zoom, -delta.y / self.zoom);
                self.center
                    .offset(offset.x / self.zoom, offset.y / self.zoom)
            }
            Navigation::Zoom(factor) => {
                let at = self
                    .center
                    .offset(offset.x / self.zoom, offset.y / self.zoom);
                let old = self.zoom;
                self.zoom = (old * factor).clamp(min_zoom, 5.);
                let ratio = old / self.zoom;
                self.center = World::new(
                    at.x + (self.center.x - at.x) * ratio,
                    at.y + (self.center.y - at.y) * ratio,
                );
                at
            }
        }
    }
    pub(crate) fn pointer(self, offset: Vector) -> World {
        self.center
            .offset(offset.x / self.zoom, offset.y / self.zoom)
    }

    /// Convert a screen-pixel length to world units at this zoom.
    pub(crate) fn world_len(self, px: f32) -> f32 {
        px / self.zoom
    }

    pub(crate) fn screen(self, p: World, bounds: Rectangle) -> Point {
        Point::new(
            (p.x - self.center.x) * self.zoom + bounds.width / 2.0,
            (p.y - self.center.y) * self.zoom + bounds.height / 2.0,
        )
    }
    fn world(self, p: Point, bounds: Rectangle) -> World {
        World::new(
            (p.x - bounds.width / 2.0) / self.zoom + self.center.x,
            (p.y - bounds.height / 2.0) / self.zoom + self.center.y,
        )
    }
}
#[derive(Default)]
pub struct State {
    scene: std::cell::RefCell<cache::SceneCache>,
    geometry: std::cell::RefCell<paper::SceneGeometryCache>,
    object_outlines: std::cell::RefCell<paper::SceneGeometryCache>,
    /// The scene split around a live path animation, and the part above it.
    path_slot: std::cell::RefCell<path_animation::LiveSlot>,
    /// The last frame's panned layers, for [`layered::LayeredCanvas::shifted`].
    shifts: std::cell::RefCell<layered::Shifts>,
    grid: std::cell::RefCell<GridCache>,
    text: std::cell::RefCell<text_cache::TextCache>,
    /// The runtime font count the caches were laid out with.
    fonts: std::cell::Cell<usize>,
    orbit_guide: std::cell::RefCell<paper::OrbitGuideCache>,
    pointer_scope: (u64, u64),
    gesture: Option<Gesture>,
    scissors: ms_scissors::Session,
    relaxation: Option<optimization::Drag>,
    cursor: Option<Point>,
    /// The application holds a hover point from this canvas. A context menu
    /// or a resize can leave `cursor` unknown or outside the new bounds, so
    /// this, not `cursor`, says whether a move off the canvas must clear it.
    hovering: bool,
    touch: input::touch::Touch,
    equipment_trial: Option<input::equipment_trial::Capture>,
    tube_bend_capture: Option<input::tube_bend::Capture>,
    /// Only caption transitions during a bond drag need an application hint.
    bond_text_hover: Option<u64>,
    last_click: Option<(iced::time::Instant, u64)>,
    blank_tap: Option<(Point, iced::time::Instant)>,
    selection_reveal: Option<SelectionReveal>,
    /// The raw hit and pointer position that started the current selection move.
    selection_press: Option<(hit::SelectionTarget, Point)>,
    shift_click: Option<ShiftClick>,
    last_transform_click: Option<HandleClick>,
    modifiers: iced::keyboard::Modifiers,
    /// The drag moves a piece picked out of its object, as Option/Alt does:
    /// a stand's rod or a joint no longer holds it in place.
    pull_out: bool,
}

impl State {
    #[cfg(test)]
    pub(crate) fn modifiers_for_test(&mut self) -> &mut iced::keyboard::Modifiers {
        &mut self.modifiers
    }

    /// A gesture the canvas started at a press and has not yet ended, or a
    /// finger still on the drawing.
    fn pressed(&self) -> bool {
        self.dragging() || self.touch.down()
    }

    fn dragging(&self) -> bool {
        self.gesture.is_some()
            || self.scissors.dragging()
            || self.relaxation.is_some()
            || self.tube_bend_capture.is_some()
            || self.equipment_trial.is_some()
    }

    /// Ends a gesture without its release: Escape or a lost focus. The press
    /// that started it goes too, so nothing of it is left held.
    fn cancel_gesture(&mut self) -> Option<Gesture> {
        self.scissors.cancel();
        self.selection_press = None;
        self.end_gesture()
    }

    fn reset_pointer(&mut self) {
        self.cancel_gesture();
        self.touch = Default::default();
        self.equipment_trial = None;
        self.tube_bend_capture = None;
        self.cursor = None;
        self.last_click = None;
        self.blank_tap = None;
        self.selection_reveal = None;
        self.shift_click = None;
        self.last_transform_click = None;
        self.relaxation = None;
    }
}

/// A context menu suspends pointer gestures, not the expensive drawing caches.
/// Clear coordinates on both boundaries so the next press can use the live
/// cursor even if menu motion never reached the canvas.
pub(crate) fn reset_menu_pointer(tree: &mut iced::advanced::widget::Tree) {
    if let iced::advanced::widget::tree::State::Some(state) = &mut tree.state
        && let Some(state) = state.downcast_mut::<State>()
    {
        state.reset_pointer();
    }
    for child in &mut tree.children {
        reset_menu_pointer(child);
    }
}

impl State {
    pub(crate) fn shifts(&self) -> layered::Shifts {
        self.shifts.borrow().clone()
    }
}

#[cfg(test)]
impl State {
    /// Observe the retained scene itself when testing widget-tree transitions.
    pub(crate) fn scene_cache_identity(
        &self,
        doc: &Document,
        selected: &[u64],
    ) -> std::rc::Rc<[Primitive]> {
        self.scene.borrow_mut().render(doc, selected, &[]).1
    }
}

const DOUBLE_CLICK_INTERVAL: iced::time::Duration = iced::time::Duration::from_millis(450);

struct SelectionReveal {
    at: iced::time::Instant,
    ids: Vec<u64>,
    point: World,
    scope: (u64, u64),
}

struct ShiftClick {
    at: iced::time::Instant,
    target: hit::SelectionTarget,
    position: Point,
    /// The baseline for a pending pair. Cleared once the pair has added its target.
    before: Option<Vec<u64>>,
    /// The selection published by the most recent edit, to detect intervening edits.
    after: Vec<u64>,
}

struct HandleClick {
    at: iced::time::Instant,
    handle: Handle,
    ids: Vec<u64>,
    position: Point,
}
impl State {
    /// Release the data retained for the active drag.
    fn end_gesture(&mut self) -> Option<Gesture> {
        let scene = self.scene.get_mut();
        scene.release_copy();
        let gesture = self.gesture.take();
        if matches!(
            gesture,
            Some(
                Gesture::Move { .. }
                    | Gesture::MoveModelView { .. }
                    | Gesture::ArrowHandle { .. }
                    | Gesture::GraphicPoint { .. }
                    | Gesture::PathPoint(_)
            )
        ) {
            scene.release_move();
        }
        self.bond_text_hover = None;
        gesture
    }
}
#[derive(Debug)]
enum Gesture {
    Erase {
        last: World,
    },
    Chain {
        start: World,
        pressed: World,
        source: Option<u64>,
        source_text: Option<u64>,
        points: Vec<World>,
        snaking: bool,
        dragged: bool,
    },
    Graphic {
        start: World,
        /// A charge or radical's label hydrogens, worked out once per drag
        /// and keyed on the document revision so Undo mid-drag recomputes them.
        hydrogens: std::cell::RefCell<(u64, std::cell::OnceCell<Option<u32>>)>,
    },
    AtomIndicator {
        owner: reshiki::atom_labels::Owner,
    },
    RepeatLabelMove {
        bracket: u64,
        start: World,
    },
    AtomMark {
        id: u64,
        index: usize,
        start: World,
    },
    GraphicPoint {
        id: u64,
        index: usize,
    },
    PathPoint(pen::PointDrag),
    ArrowHandle {
        id: u64,
        index: usize,
        /// Option/Alt on a node's direction control frees it from the node.
        free: bool,
        /// An interior node handle keeps its offset from the pointer, so a
        /// click inside it selects rather than moves it.
        grab: World,
    },
    /// A movable part's or a liquid's handle on a selected equipment piece.
    PieceHandle {
        id: u64,
        handle: reshiki::equipment::solve::adjust::Handle,
        start: World,
    },
    /// Laying the armed hose from where the press was.
    Hose {
        start: World,
    },
    Transform(Box<TransformDrag>),
    Tilt(tilt::TiltDrag),
    Turn(models3d::Turn),
    /// Turning a placed path animation's own view.
    TurnPath(path_animation::PathTurn),
    /// Turning the orbital pictures inside a placed MO diagram.
    TurnMo(path_animation::PathTurn),
    /// Dragging along a path animation's bar.
    ScrubPath {
        id: u64,
    },
    MoveModelView {
        id: u64,
        start: World,
    },
    Draw {
        start: World,
        pressed: World,
        id: Option<u64>,
        text: Option<u64>,
    },
    Ring {
        start: World,
        attached: bool,
    },
    Move {
        start: World,
        ids: Vec<u64>,
        clicked: Vec<u64>,
    },
    StretchBond {
        start: World,
        plan: reshiki::editing::reference::Stretch,
    },
    Select {
        start: World,
    },
    Lasso {
        points: Vec<World>,
    },
    Pan {
        last: Point,
    },
}
// Cmd on macOS, Ctrl elsewhere.
fn command_held(modifiers: iced::keyboard::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.logo()
    } else {
        modifiers.control()
    }
}
// Chairs and Haworth projections retain their geometry.
fn delocalized_ring_size(tool: Tool, size: u8, modifiers: iced::keyboard::Modifiers) -> Option<u8> {
    if !command_held(modifiers) {
        return None;
    }
    use reshiki::rings::Preset;
    match tool {
        Tool::Ring => Some(size),
        Tool::RingPreset(Preset::Regular | Preset::Benzene) => Some(6),
        Tool::RingPreset(Preset::Cyclopentadiene) => Some(5),
        _ => None,
    }
}

/// Arrow tool styling and attachment options.
#[derive(Debug, Clone, Copy)]
pub struct ArrowOptions<'a> {
    pub preset: Preset,
    pub style: &'a ArrowStyle,
    pub source: Option<&'a Pick>,
    pub attach_targets: bool,
    /// The sweep of new arc arrows.
    pub arc: Option<f32>,
}

impl Default for ArrowOptions<'_> {
    fn default() -> Self {
        Self {
            preset: Default::default(),
            style: &ArrowStyle::DEFAULT,
            source: None,
            attach_targets: false,
            arc: None,
        }
    }
}

static DEFAULT_GRAPHIC_STYLE: LazyLock<GraphicStyle> = LazyLock::new(GraphicStyle::default);

/// Graphic tool geometry, styling and scientific placement options.
#[derive(Debug, Clone, Copy)]
pub struct GraphicOptions<'a> {
    pub table_grid: [usize; 2],
    pub table_cell: Option<reshiki::graphics::table::CellRef>,
    pub constrain: bool,
    pub arc: ArcGeometry,
    pub style: &'a GraphicStyle,
    pub point: Option<(u64, usize)>,
    pub phase: Phase,
    pub flipped: bool,
    pub attach: bool,
    pub snap: bool,
    pub bracket_sides: BracketSides,
    pub superscript: Option<&'a str>,
    /// The document revision, which invalidates per-drag caches.
    pub revision: u64,
    pub(crate) profile_animation: Option<ProfileAnimation<'a>>,
    pub(crate) path_animation: Option<PathAnimationView<'a>>,
    /// The speed a path animation's bar shows.
    pub(crate) playback_speed: crate::app::animation::PlaybackSpeed,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ProfileAnimation<'a> {
    pub hidden_picture: Option<(u64, usize)>,
    pub ink: &'a [reshiki::scene::Primitive],
}

/// A placed path animation's session: the frame drawn in place of its still.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PathAnimationView<'a> {
    pub id: u64,
    pub ink: &'a [reshiki::scene::Primitive],
    /// The frame shown, so a turn drag draws it at the dragged view.
    pub geometry: &'a reshiki::graphics::EnergyProfileGeometry,
    pub surface: Option<&'a reshiki::models3d::surface::Figure>,
    /// Live surfaces for synced multi-orbital panels (aligned with `animation.panels`).
    pub panel_surfaces: &'a [Option<reshiki::models3d::surface::Figure>],
    pub frame: usize,
    pub playing: bool,
}

impl Default for GraphicOptions<'_> {
    fn default() -> Self {
        Self {
            table_grid: reshiki::graphics::table::editor::DEFAULT_GRID,
            table_cell: None,
            constrain: false,
            arc: Default::default(),
            style: &DEFAULT_GRAPHIC_STYLE,
            point: None,
            phase: Default::default(),
            flipped: false,
            attach: false,
            snap: false,
            bracket_sides: Default::default(),
            superscript: None,
            revision: 0,
            profile_animation: None,
            path_animation: None,
            playback_speed: Default::default(),
        }
    }
}

/// Document-tab styles retained by a read-only name preview.
#[derive(Debug, Clone, Copy)]
pub struct PreviewStyles<'a> {
    pub bond_drawing: BondDrawing,
    pub chain_drawing: ChainDrawing,
    pub arrow_preset: Preset,
    pub arrow_style: &'a ArrowStyle,
    pub orbital_phase: Phase,
    pub graphic_style: &'a GraphicStyle,
    pub bracket_sides: BracketSides,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct EquipmentAuthoring<'a> {
    pub points: &'a [World],
    pub measuring: bool,
    pub direction: Option<[World; 2]>,
    pub trial: Option<(u64, World, u64)>,
    pub snap: Option<&'a reshiki::equipment::solve::Snap>,
    pub shape: &'a [reshiki::equipment::geometry::Seg],
}

#[derive(Clone, Copy)]
pub(crate) struct TubeBend {
    pub token: (u64, u64),
    pub pivot: World,
    pub leg: Option<[World; 2]>,
    pub can_rotate: bool,
}

impl TubeBend {
    fn handle(self) -> Option<World> {
        self.leg.map(|[a, b]| a.lerp(b, 0.5))
    }

    fn hit(self, at: World, reach: f32) -> bool {
        let Some([a, b]) = self.leg.filter(|_| self.can_rotate) else {
            return false;
        };
        let direction = [b.x - a.x, b.y - a.y];
        let length = direction[0].hypot(direction[1]);
        let from_pivot = [at.x - self.pivot.x, at.y - self.pivot.y];
        length.is_finite() && length > 1e-6
            // The fixed pivot and the other side of the bend are never grips.
            && at.distance(self.pivot) > reach * 0.6
            && from_pivot[0] * direction[0] + from_pivot[1] * direction[1] > 0.
            && hit::distance_to_segment(at, a, b) <= reach
    }
}

/// Whether the drawing holds a pointer gesture: something the canvas itself
/// started at a press and ends at its release. The app reads it so an agent
/// edit waits for the gesture, and for the edit its release sends.
#[derive(Default)]
pub(crate) struct Pointer(std::cell::Cell<Held>);

#[derive(Clone, Copy, Default)]
enum Held {
    #[default]
    Up,
    Down,
    Released(iced::time::Instant),
}

/// After a release, how long its own edit may still be on the way to `update`.
const RELEASE_GRACE: std::time::Duration = std::time::Duration::from_millis(100);

impl Pointer {
    #[cfg(test)]
    pub(crate) fn press(&self) {
        self.0.set(Held::Down);
    }

    pub(crate) fn forget(&self) {
        self.0.set(Held::Up);
    }

    /// Down, or let go so recently that the release's edit may be queued.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no agent attach")
    )]
    pub(crate) fn held(&self) -> bool {
        match self.0.get() {
            Held::Up => false,
            Held::Down => true,
            Held::Released(at) => at.elapsed() < RELEASE_GRACE,
        }
    }

    /// Follows the canvas's own gesture state after each event, so it sees
    /// exactly the presses the canvas took, wherever the batch's cursor is.
    fn follow(&self, active: bool) {
        match (active, self.0.get()) {
            (true, _) => self.0.set(Held::Down),
            (false, Held::Down) => self.0.set(Held::Released(iced::time::Instant::now())),
            (false, _) => {}
        }
    }
}

pub struct MoleculeCanvas<'a> {
    /// Where the app learns that a pointer gesture is in progress.
    pub(crate) pointer: Option<&'a Pointer>,
    /// Canvas generation and file epoch for gestures and delayed selection reveals.
    pub(crate) selection_scope: (u64, u64),
    /// Width to keep clear when opening a compact inspector, including its reveal margin.
    pub(crate) selection_inspector_inset: f32,
    /// The phone editor: taps reach further and a finger drag never erases.
    pub(crate) phone: bool,
    /// Paper currently hidden under the compact inspector on the right.
    pub(crate) inspector_overlay_width: f32,
    pub(crate) nmr: Option<nmr::Context<'a>>,
    /// Session-only feedback from the hovered locant in a chemical name.
    pub(crate) locant_highlight: &'a [u64],
    pub(crate) ms_label_threshold: u8,
    pub(crate) ms_ion: reshiki_chemistry::isotopes::Ion,
    /// Drawing points ringed the same way: a hovered localized orbital's
    /// atoms on its 3D model.
    pub(crate) point_highlight: Vec<reshiki::document::Point>,
    /// The atom a failed 3D build names, ringed until the drawing changes.
    pub(crate) problem_atom: Option<u64>,
    /// Outlines what takes part in a reaction until the next edit.
    pub(crate) reaction_preview: Option<&'a reshiki::reactions::Reaction>,
    pub(crate) optimizer: Option<optimization::Context<'a>>,
    pub(crate) equipment_authoring: Option<EquipmentAuthoring<'a>>,
    pub(crate) tube_bend: Option<TubeBend>,
    /// Keyboard input routing; the marker waits for pointer or key interaction.
    pub(crate) keyboard_target: Option<World>,
    pub(crate) keyboard_marker: bool,
    /// The model (by an atom) that started its 2D → 3D morph, and when.
    pub(crate) morph: Option<(u64, iced::time::Instant)>,
    pub(crate) model_generation: Option<ModelGeneration<'a>>,
    /// On-screen xTB energy and partial charges.
    pub(crate) result_label: Option<ResultLabel>,
    pub(crate) bond_changes: Vec<BondChangeMark>,
    /// Linked atoms of outdated models, for editing aids absent from exports.
    pub(crate) outdated_models: Vec<&'a [u64]>,
    /// Frames of placed orbital diagrams whose path result no longer matches.
    pub(crate) outdated_figures: Vec<u64>,
    pub joining: Option<(&'a reshiki::joining::Prepared, reshiki::templates::Anchor)>,
    /// An armed style-panel eyedropper: presses sample colors instead of
    /// editing, so no tool gesture starts while it waits.
    pub color_pick: bool,
    pub hidden_annotation: Option<u64>,
    pub bond_drawing: BondDrawing,
    pub chain_drawing: ChainDrawing,
    pub doc: &'a Document,
    pub element: &'a str,
    /// The label the Atom tool gives each new atom: `R` on an R group's `*`.
    pub atom_label: Option<&'a str>,
    pub selected: &'a [u64],
    /// The designated key object's ids for Align, inside `selected`: their
    /// selection markers are drawn in the key color, not the teal accent.
    pub(crate) key_object: &'a [u64],
    pub(crate) selected_model_view: Option<u64>,
    pub(crate) reviewing_pair: bool,
    pub tool: Tool,
    pub camera: Camera,
    pub grid: bool,
    pub guides: guides::Guides,
    /// Snap dragged objects and arrow ends to other objects.
    pub smart_guides: bool,
    pub ring_size: u8,
    pub aromatic_ring: bool,
    pub template_connection: reshiki::templates::Connection,
    pub template: Option<(&'a reshiki::templates::Template, reshiki::templates::Anchor)>,
    /// The equipment piece a click places, shown under the pointer.
    pub piece: Option<&'a std::sync::Arc<reshiki::equipment::format::Definition>>,
    /// The icon a click places, centred on the origin, shown under the pointer.
    pub icon: Option<reshiki::graphics::Graphic>,
    /// Keyboard Connect: the selected pieces, the joint offered and theirs.
    pub connect: Option<(
        &'a [u64],
        &'a reshiki::equipment::solve::JointRef,
        &'a reshiki::equipment::solve::JointRef,
    )>,
    pub arrows: ArrowOptions<'a>,
    pub graphics: GraphicOptions<'a>,
}

impl<'a> MoleculeCanvas<'a> {
    pub(crate) fn sync_pointer(&self, state: &mut State) {
        if self.tool != Tool::MsScissors || state.pointer_scope != self.selection_scope {
            state.scissors = Default::default();
        }
        if self.tool != Tool::Select {
            state.blank_tap = None;
        }
        if state.pointer_scope != self.selection_scope {
            state.reset_pointer();
            state.hovering = false;
            state.pull_out = false;
            state.pointer_scope = self.selection_scope;
        }
    }

    fn arrow_attach_mode(&self) -> bool {
        self.tool == Tool::Arrow
            && self.arrows.attach_targets
            && self.arrows.preset.supports_attachments()
    }

    fn attaching_arrows(&self, modifiers: iced::keyboard::Modifiers) -> bool {
        self.arrow_attach_mode() && !modifiers.alt()
    }

    /// Build a name preview with the tab's styles and inactive tool options.
    pub fn preview(
        doc: &'a Document,
        selected: &'a [u64],
        camera: Camera,
        styles: PreviewStyles<'a>,
    ) -> Self {
        Self {
            pointer: None,
            selection_scope: (0, 0),
            selection_inspector_inset: 0.,
            phone: false,
            inspector_overlay_width: 0.,
            nmr: None,
            locant_highlight: &[],
            ms_label_threshold: 50,
            ms_ion: Default::default(),
            point_highlight: vec![],
            problem_atom: None,
            reaction_preview: None,
            optimizer: None,
            equipment_authoring: None,
            tube_bend: None,
            keyboard_target: None,
            keyboard_marker: false,
            morph: None,
            model_generation: None,
            result_label: None,
            bond_changes: vec![],
            outdated_models: vec![],
            outdated_figures: vec![],
            joining: None,
            color_pick: false,
            hidden_annotation: None,
            bond_drawing: styles.bond_drawing,
            chain_drawing: styles.chain_drawing,
            doc,
            element: "C",
            atom_label: None,
            selected,
            key_object: &[],
            selected_model_view: None,
            reviewing_pair: false,
            tool: Tool::Select,
            camera,
            grid: false,
            guides: Default::default(),
            smart_guides: false,
            ring_size: 6,
            aromatic_ring: false,
            template_connection: Default::default(),
            template: None,
            piece: None,
            icon: None,
            connect: None,
            arrows: ArrowOptions {
                preset: styles.arrow_preset,
                style: styles.arrow_style,
                ..Default::default()
            },
            graphics: GraphicOptions {
                phase: styles.orbital_phase,
                style: styles.graphic_style,
                bracket_sides: styles.bracket_sides,
                ..Default::default()
            },
        }
    }
}

/// A calculation's value drawn under its molecule; session-only, like NMR
/// labels, and absent from exported scenes.
pub(crate) struct ResultLabel {
    pub atoms: Vec<u64>,
    pub text: String,
    /// Per-atom values, such as partial charges, beside their atoms.
    pub atom_labels: Vec<(u64, String)>,
}

/// An editing aid for a current, abortable 3D-generation job. It never changes
/// the drawing and is absent from previews and exported scenes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ModelGeneration<'a> {
    pub atoms: &'a [u64],
    pub started: iced::time::Instant,
    /// What the badge says is running: "Generating 3D" or "Calculating xTB".
    pub label: &'static str,
}

impl ModelGeneration<'_> {
    pub(crate) fn elapsed(self, now: iced::time::Instant) -> Option<std::time::Duration> {
        now.checked_duration_since(self.started)
            .filter(|elapsed| *elapsed >= std::time::Duration::from_secs(1))
    }

    fn next_tick(self, now: iced::time::Instant) -> iced::time::Instant {
        let seconds = now
            .checked_duration_since(self.started)
            .unwrap_or_default()
            .as_secs();
        self.started + std::time::Duration::from_secs(seconds.saturating_add(1))
    }
}
fn rgb(c: [u8; 3]) -> Color {
    Color::from_rgb8(c[0], c[1], c[2])
}

impl MoleculeCanvas<'_> {
    pub(crate) fn describe_figures(
        &self,
        state: &State,
        bounds: Rectangle,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        use reshiki::accessibility::{Node, Role};
        let paper = self.guides.paper(bounds);
        let mut describe = |id, name, area: Rectangle| {
            let Some(bounds) = area.intersection(&paper) else {
                return;
            };
            operation.custom(
                None,
                bounds,
                &mut Node {
                    id,
                    name,
                    role: Role::Image,
                    enabled: true,
                    focused: false,
                    checked: None,
                    expanded: None,
                    value: None,
                    bounds,
                    visible_bounds: Some(bounds),
                },
            );
        };
        for (id, (lo, hi), name) in reshiki::scene::irc_profile_descriptions(self.doc) {
            let lo = self.camera.screen(lo, paper);
            let hi = self.camera.screen(hi, paper);
            let at = iced::Point::new(lo.x + paper.x, lo.y + paper.y);
            let area = Rectangle::new(at, iced::Size::new(hi.x - lo.x, hi.y - lo.y));
            describe(format!("energy-profile-{id}"), name, area);
        }
        if self.tool == Tool::MsScissors {
            state
                .scissors
                .describe(&state.scene.borrow(), paper, describe);
        }
    }

    fn draw_irc_tip(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        theme: &Theme,
        paper: Rectangle,
        cursor: mouse::Cursor,
    ) {
        if state.gesture.is_some() || !self.tool.selects() {
            return;
        }
        let Some(at) = cursor.position_in(paper) else {
            return;
        };
        let world = self.camera.world(at, paper);
        let Some(content) = state.scene.borrow().plots.irc_profile_hover(
            self.doc,
            world,
            self.camera.world_len(6.),
        ) else {
            return;
        };
        let width = crate::app::text_width(&content, 12.) + 12.;
        let height = 22.;
        let origin = Point::new(
            (at.x + 10.).min(paper.width - width - 4.).max(4.),
            (at.y - height - 6.).max(4.),
        );
        let colors = crate::appearance::panel_colors(theme);
        frame.fill_rectangle(origin, iced::Size::new(width, height), colors.tooltip);
        frame.fill_text(canvas::Text {
            content,
            position: origin + Vector::new(6., 3.),
            color: colors.tooltip_text,
            size: 12.into(),
            font: iced::Font::with_name(reshiki::style::ui_font_family()),
            ..Default::default()
        });
    }
}

impl canvas::Program<Edit> for MoleculeCanvas<'_> {
    type State = State;
    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Edit>> {
        let action = self.handle_event(state, event, bounds, cursor);
        if let Some(pointer) = self.pointer {
            pointer.follow(state.pressed());
        }
        action
    }
    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        // A font the page added may draw glyphs that were missing before.
        let fonts = reshiki::style::font_generation();
        if state.fonts.replace(fonts) != fonts {
            state.scene.take();
            state.geometry.take();
            state.object_outlines.take();
            state.text.take();
        }
        let _frame = cache::Frame::begin(&state.scene, self.doc);
        let paper = self.guides.paper(bounds);
        let offset = Vector::new(paper.x - bounds.x, paper.y - bounds.y);
        let mut frame = layered::Frame::clipped(
            renderer,
            Rectangle {
                x: offset.x,
                y: offset.y,
                ..paper
            },
            offset,
        )
        .with_canvas(self.doc.canvas_theme)
        .with_text_cache(&state.text);
        self.draw_paper(&mut frame, state, paper, cursor);
        let atoms = (self.locant_highlight.iter())
            .filter_map(|&id| self.doc.atom(id).filter(|_| self.doc.atom_visible(id)))
            .map(|atom| atom.position);
        for position in atoms.chain(self.point_highlight.iter().copied()) {
            let point = self.camera.screen(position, paper);
            frame.fill(
                &Path::circle(point, 11.),
                Color {
                    a: 0.18,
                    ..overlay::ACCENT
                },
            );
            frame.stroke(
                &Path::circle(point, 11.),
                Stroke::default()
                    .with_width(2.)
                    .with_color(overlay::ACCENT_STRONG),
            );
        }
        if let Some(atom) = self
            .problem_atom
            .and_then(|id| self.doc.atom(id).filter(|_| self.doc.atom_visible(id)))
        {
            let ring = Path::circle(self.camera.screen(atom.position, paper), 16.);
            frame.fill(
                &ring,
                Color {
                    a: 0.12,
                    ..overlay::PROBLEM
                },
            );
            frame.stroke(
                &ring,
                Stroke::default()
                    .with_width(2.5)
                    .with_color(overlay::PROBLEM),
            );
        }
        purpose::draw_cues(self.doc, &mut frame, self.camera, paper);
        if let Some(reaction) = self.reaction_preview {
            purpose::draw_preview(self.doc, reaction, &mut frame, self.camera, paper);
        }
        if let Some(context) = self.optimizer {
            optimization::draw_pins(self, context, &mut frame, paper);
        }
        if let Some(EquipmentAuthoring {
            points,
            direction,
            shape,
            ..
        }) = self.equipment_authoring
        {
            let highlight = Path::new(|builder| {
                use reshiki::equipment::geometry::Seg;
                let screen =
                    |[x, y]: [f64; 2]| self.camera.screen(World::new(x as f32, y as f32), paper);
                for segment in shape {
                    match *segment {
                        Seg::Move(p) => builder.move_to(screen(p)),
                        Seg::Line(p) => builder.line_to(screen(p)),
                        Seg::Cubic(a, b, p) => {
                            builder.bezier_curve_to(screen(a), screen(b), screen(p))
                        }
                        Seg::Close => builder.close(),
                    }
                }
            });
            frame.stroke(
                &highlight,
                Stroke::default()
                    .with_width(2.)
                    .with_color(overlay::ACCENT_STRONG.scale_alpha(0.7)),
            );
            if let [a, b] = points {
                frame.stroke(
                    &Path::line(self.camera.screen(*a, paper), self.camera.screen(*b, paper)),
                    Stroke::default()
                        .with_width(1.5)
                        .with_color(overlay::ACCENT_STRONG),
                );
            }
            for point in points {
                frame.stroke(
                    &Path::circle(self.camera.screen(*point, paper), 5.),
                    Stroke::default()
                        .with_width(2.)
                        .with_color(overlay::ACCENT_STRONG),
                );
            }
            if let Some([at, toward]) = direction {
                let at = self.camera.screen(at, paper);
                let toward = self.camera.screen(toward, paper);
                let vector = toward - at;
                let length = vector.x.hypot(vector.y);
                if length > 0. {
                    let u = vector * (1. / length);
                    let tip = at + u * 32.;
                    let v = Vector::new(-u.y, u.x);
                    let stroke = Stroke::default()
                        .with_width(2.)
                        .with_color(overlay::ACCENT_STRONG);
                    frame.stroke(&Path::line(at, tip), stroke);
                    frame.stroke(&Path::line(tip, tip - u * 8. + v * 4.), stroke);
                    frame.stroke(&Path::line(tip, tip - u * 8. - v * 4.), stroke);
                }
            }
        }
        if let Some(target) = self.keyboard_target.filter(|_| self.keyboard_marker) {
            let point = self.camera.screen(target, paper);
            let ink = rgb([192, 112, 32]);
            frame.stroke(
                &Path::circle(point, 9.),
                Stroke::default().with_width(2.).with_color(ink),
            );
            for (a, b) in [
                (point - Vector::new(12., 0.), point - Vector::new(6., 0.)),
                (point + Vector::new(6., 0.), point + Vector::new(12., 0.)),
                (point - Vector::new(0., 12.), point - Vector::new(0., 6.)),
                (point + Vector::new(0., 6.), point + Vector::new(0., 12.)),
            ] {
                frame.stroke(
                    &Path::line(a, b),
                    Stroke::default().with_width(1.5).with_color(ink),
                );
            }
        }
        self.draw_irc_tip(&mut frame, state, theme, paper, cursor);
        if self.tool == Tool::MsScissors {
            self.draw_scissors(state, &mut frame, paper, cursor);
        }
        let (mut layers, shifts) = frame.finish_shifted();
        *state.shifts.borrow_mut() = shifts;
        let mut frame = layered::Frame::new(renderer, bounds.size()).with_theme(theme);
        let pointer = state
            .cursor
            .filter(|p| paper.contains(*p))
            .map(|p| Point::new(p.x - paper.x, p.y - paper.y));
        self.guides.draw_rulers(&mut frame, self.camera, pointer);
        layers.extend(frame.finish());
        layers
    }
    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        self.pointer_interaction(state, bounds, cursor)
    }
}

/// Every edit a Select drag of `selected` from `from` to `to` publishes, with
/// smart guides on, at zoom 1.
#[cfg(test)]
pub(crate) fn select_drag(
    doc: &Document,
    selected: &[u64],
    from: World,
    to: World,
    modifiers: iced::keyboard::Modifiers,
) -> Vec<Edit> {
    let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = selected;
    tests::guided_drag(&canvas, from, to, modifiers).0
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{add_cp_ring, profile_animation_gesture};

#[cfg(test)]
pub(crate) fn measure_referenced_profile_drag(doc: &Document, id: u64) -> bool {
    let ids = [id];
    let target = reshiki::scene::FigureTarget::Artwork(std::borrow::Cow::Borrowed(&ids));
    std::hint::black_box(paper::FigurePlan::new(
        doc,
        &target,
        Camera::default(),
        Rectangle::with_size(iced::Size::new(1200., 800.)),
        &mut cache::SceneCache::default(),
    ))
    .is_some()
}

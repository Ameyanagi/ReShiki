use crate::{
    generic::Generic,
    typography::{TextFormat, TextStyle},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn distance(self, other: Self) -> f32 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }
    pub fn offset(self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy)
    }
    /// Linearly interpolates from this point to another.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
        )
    }
    /// Returns whether both coordinates are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    /// This point turned `degrees` clockwise about `pivot`.
    pub fn turned(self, pivot: Self, degrees: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        let (x, y) = (self.x - pivot.x, self.y - pivot.y);
        pivot.offset(x * c - y * s, x * s + y * c)
    }
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// Winding is relative to the explicit neighbor order, not a toolkit index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtomStereo {
    pub winding: String,
    pub neighbors: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Atom {
    #[serde(
        default,
        skip_serializing_if = "crate::atom_labels::AtomDisplay::is_default"
    )]
    pub display: crate::atom_labels::AtomDisplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cip_label: Option<String>,
    /// Derived steroid locant and face, independent of chemical CIP labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steroid_label: Option<String>,
    /// Computed editor aid; never an assigned stereochemical descriptor.
    #[serde(skip)]
    pub undefined_stereo: bool,
    /// Full-CIP classification of an optional undefined atom indicator.
    #[serde(skip)]
    pub undefined_pseudoasymmetric: bool,
    pub id: u64,
    pub element: String,
    pub position: Point,
    /// Projection depth in drawing units, retained when tilting back.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: f32,
    /// Target atom IDs. Without `attachment` this is a nonchemical centroid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub centroid: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<crate::attachments::Kind>,
    #[serde(default)]
    pub charge: i32,
    /// Radical (nonbonding, unpaired) electrons, 0–4 as in RDKit; 3 and 4
    /// need document version [`RADICAL_ELECTRONS`].
    #[serde(default)]
    pub radical_electrons: u8,
    /// Spin state of two nonbonding electrons; meaningful only when
    /// `radical_electrons == 2`. False (triplet) is the default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub singlet: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<crate::scientific::AtomMark>,
    /// High-water mark: deleting an annotation never reuses its attachment ID.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub mark_serial: u64,
    #[serde(default)]
    pub isotope: u32,
    #[serde(default)]
    pub explicit_h: u32,
    #[serde(default)]
    pub no_implicit: bool,
    #[serde(default)]
    pub aromatic: bool,
    #[serde(default)]
    pub stereo: Option<AtomStereo>,
    /// Enhanced stereo group; `None` is absolute (#766).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stereo_group: Option<crate::stereo_groups::StereoGroup>,
    #[serde(default)]
    pub map_num: u32,
    #[serde(default)]
    pub label_h: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<TextStyle>,
    /// What the atom's molecule is for; the same for all its atoms.
    #[serde(default, skip_serializing_if = "crate::purpose::Purpose::is_chemistry")]
    pub purpose: crate::purpose::Purpose,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bond {
    /// Part of an imported crystal distance graph whose chemical bond
    /// assignments remain unvalidated. Kept after cell removal and edge edits;
    /// compound edits within a live cell conservatively retain that context.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub distance_derived: bool,
    /// Persistent paint behind the bond, independent of its ordinary ink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<crate::palette::Color>,
    /// An imported highlight's style; absent uses the drawing's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_style: Option<crate::highlights::HighlightStyle>,
    /// Draw the inner component along its ring; chemical order stays unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ring_arc: bool,
    /// Bond appearance describes projection depth, not tetrahedral stereochemistry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub projection: bool,
    /// Captured chemical stereo is independent of this bond's projected XY.
    /// An authoritative `None` keeps unspecified double-bond stereo unspecified.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stereo_authoritative: bool,
    #[serde(default)]
    pub z_order: i16,
    #[serde(
        default,
        skip_serializing_if = "crate::atom_labels::StereoDisplay::is_default"
    )]
    pub indicator: crate::atom_labels::StereoDisplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cip_label: Option<String>,
    /// Computed editor aid; never an assigned stereochemical descriptor.
    #[serde(skip)]
    pub undefined_stereo: bool,
    pub a: u64,
    pub b: u64,
    /// 0 = hydrogen interaction; 1–3 = order; 4 = aromatic; 5 = dative;
    /// 6 = quadruple; 7 = nonaromatic partial order 1.5.
    pub order: u8,
    #[serde(default = "plain")]
    pub display: String,
    #[serde(default)]
    pub stereo: Option<String>,
    #[serde(default)]
    pub stereo_atoms: Vec<u64>,
    #[serde(default)]
    pub double_position: crate::bonds::DoublePosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_display: Option<String>,
    #[serde(default)]
    pub color: crate::palette::Color,
}
fn is_zero(value: &f32) -> bool {
    *value == 0.
}
fn plain() -> String {
    "plain".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    /// The top-left corner of the text box before it turns.
    pub position: Point,
    pub text: String,
    #[serde(default)]
    pub format: TextFormat,
    /// Clockwise turn in degrees about the box's centre.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f32,
}
/// The clockwise turn in degrees, from 0 to 360, of text whose rightward
/// and downward directions now point along `x` and `y`. Text is never
/// mirrored: after a reflection it reads along whichever of the two keeps it
/// nearer upright.
pub fn text_angle(x: Point, y: Point) -> f32 {
    let signed = |degrees: f32| (degrees + 180.).rem_euclid(360.) - 180.;
    let along = signed(x.y.atan2(x.x).to_degrees());
    let angle = if x.x * y.y - x.y * y.x >= 0. {
        along
    } else {
        let across = signed(y.y.atan2(y.x).to_degrees() - 90.);
        if across.abs() < along.abs() {
            across
        } else {
            along
        }
    };
    // A full turn, or rounding, leaves the text upright.
    if angle.abs() < 1e-3 {
        0.
    } else {
        angle.rem_euclid(360.)
    }
}
impl Annotation {
    /// Check the drawing's per-box text budget before formatting or layout.
    pub fn validate_text(text: &str) -> Result<(), String> {
        if text.len() > MAX_ANNOTATION_TEXT {
            return Err("A text box can hold at most 64 KB of text".into());
        }
        Ok(())
    }

    pub fn size(&self) -> (f32, f32) {
        let layout = crate::typography::layout(&self.text, &self.format);
        (layout.width, layout.height)
    }
    /// The box's centre, which it turns about.
    pub fn centre(&self) -> Point {
        let (w, h) = self.size();
        self.position.offset(w / 2., h / 2.)
    }
    /// The turned box's corners, clockwise from the top left.
    pub fn corners(&self) -> [Point; 4] {
        let (w, h) = self.size();
        let (p, centre) = (self.position, self.position.offset(w / 2., h / 2.));
        [p, p.offset(w, 0.), p.offset(w, h), p.offset(0., h)]
            .map(|corner| corner.turned(centre, self.angle))
    }
    /// The upright box around the turned one.
    pub fn bounds(&self) -> (Point, Point) {
        let corners = self.corners();
        corners[1..]
            .iter()
            .fold((corners[0], corners[0]), |(lo, hi), p| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            })
    }
    /// Whether `p` lies inside the turned box.
    pub fn contains(&self, p: Point) -> bool {
        let (w, h) = self.size();
        let at = self.position;
        let p = p.turned(at.offset(w / 2., h / 2.), -self.angle);
        (at.x..at.x + w).contains(&p.x) && (at.y..at.y + h).contains(&p.y)
    }
}
/// An interior node of a multi-segment arrow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArrowNode {
    pub point: Point,
    /// Arriving and leaving direction controls.
    pub controls: [Point; 2],
    pub kind: crate::graphics::PathNodeType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arrow {
    pub id: u64,
    pub start: Point,
    pub end: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_anchor: Option<crate::arrow_anchors::Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_anchor: Option<crate::arrow_anchors::Anchor>,
    #[serde(default = "forward")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<Point>,
    /// Independently editable departure and arrival controls. Absent in legacy
    /// quadratic arrows; these controls take precedence over the implicit bend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cubic: Option<[Point; 2]>,
    /// Interior nodes, start to end. Each splits the cubic shaft; `cubic` then
    /// holds the first segment's departure and the last segment's arrival.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<ArrowNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<crate::arrows::ArrowStyle>,
    #[serde(default, skip_serializing_if = "crate::purpose::Purpose::is_chemistry")]
    pub purpose: crate::purpose::Purpose,
    /// Signed sweep in degrees of a circular arc through `start` and `end`,
    /// clockwise positive; `cubic` and `nodes` hold its Bézier form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<f32>,
}
fn forward() -> String {
    "forward".into()
}

/// Collapsed abbreviations; older drawings carrying them are rejected.
pub const ABBREVIATIONS: u32 = 10;
/// Version that creating or appending abbreviations raises a drawing to: the
/// format version (per-bond crossing depth) when abbreviation editing landed.
pub const ABBREVIATION_EDITING: u32 = 11;
/// Reaction membership and roles.
pub const REACTIONS: u32 = 15;
/// Lowest version the editor's write paths give a drawing: new drawings, open,
/// recovery, page setup, printing, cleanup, styles, abbreviation detection and
/// chemistry output. Each stamped the then-current version when reactions
/// landed; saved files now use [`Document::file_version`], up to [`VERSION`].
pub const EDITOR_BASELINE: u32 = REACTIONS;
/// Embedded custom themes and palette hues.
pub const CUSTOM_THEMES: u32 = 16;
/// Custom colors stored exactly as shown on either canvas.
pub const EXACT_COLORS: u32 = 17;
/// Persisted rear-side opacity for editable 3D molecules.
pub const REAR_OPACITY: u32 = 22;
/// 3D models of structures; their validation requires this version.
pub const MODELS_3D: u32 = 28;
/// Crystal unit cells, bonds leaving the cell and atom sites on 3D models.
pub const CRYSTALS: u32 = 29;
/// Persistent provenance preventing distance bonds from becoming chemical input.
pub const DISTANCE_BONDS: u32 = 30;
/// Custom arrow-label clearances. Auto-only drawings still use version 30.
pub const ARROW_LABEL_GAPS: u32 = 31;
/// Thermal ellipsoid style and molecule-only crystal display settings.
pub const ORTEP: u32 = 32;
/// Linked conformer snapshots, generation seeds and 3D atom labels.
pub const MODEL_POLISH: u32 = 33;
/// Collapsed residue groups with two attachment atoms.
pub const RESIDUE_GROUPS: u32 = 34;
/// Arrows with interior nodes, or a custom bond-crossing clearance (which
/// shipped in the same release, so older readers ask for an update).
pub const MULTI_NODE_ARROWS: u32 = 35;
/// Enhanced stereo groups (ABS / AND / OR) on atoms.
pub const STEREO_GROUPS: u32 = 36;
/// Atoms with three or four radical (nonbonding) electrons.
pub const RADICAL_ELECTRONS: u32 = 37;
/// Property captions linked to their molecules.
pub const PROPERTY_CAPTIONS: u32 = 38;
/// A name line or a custom name in a property caption.
pub const CAPTION_NAMES: u32 = 39;
/// Decimal places chosen for a property caption's Mol. Wt. or Exact Mass.
pub const CAPTION_PLACES: u32 = 40;
/// Drawing-element styles: shading, drop shadows, wavy strokes, arrowheads
/// on lines, corner radii, gradient and see-through fills, glows; Reference and
/// Illustration molecules and arrows; color by origin settings on reactions;
/// figure panels and lasting row, column and grid layouts; catalytic cycles;
/// lab equipment pieces with their embedded definitions; editable chemistry tables.
pub const DRAWING_ELEMENTS: u32 = 40;
/// Editable circular bends on placed compression tubing.
pub const TUBE_BENDS: u32 = 41;
/// Calculation frames and results stored with molecules (xTB).
pub const CALCULATIONS: u32 = 42;
/// Editable reaction energy profiles with linked calculation provenance.
pub const ENERGY_PROFILES: u32 = 43;
/// Per-step arrow links on reaction scheme energy profiles.
pub const SCHEME_PROFILE_LINKS: u32 = 44;
/// Profiles that split a single drawn arrow into elementary steps or preserve an unresolved gap.
pub const ELEMENTARY_PROFILE_STEPS: u32 = 45;

/// The newest document format this build reads. Native output uses version 30
/// unless a custom reaction-label gap requires version 31, ORTEP settings
/// require version 32, model polish requires version 33 or two-sided groups
/// require version 34, arrows with interior nodes or a custom crossing
/// clearance require version 35, stereo groups require version 36, atoms
/// with three or four radical electrons require version 37, linked
/// property captions require version 38, a property caption with a name
/// requires version 39, or a property caption with chosen decimal places
/// or shading, drop shadows, wavy strokes, arrowheads
/// on lines, corner radii, gradient and see-through fills, glows, a
/// Reference or Illustration molecule or arrow, color by origin settings, figure panels,
/// lasting layouts, arrow bodies, arcs, callout leaders, condition icons, catalytic
/// cycles or equipment pieces require version 40. Custom compression-tube
/// routes require version 41. Calculation frames and results require version 42.
/// Reaction energy profiles require version 43 and per-step arrow links require version 44.
/// Profiles with unresolved gaps or several steps for one drawn arrow require version 45.
/// Optional atom-label settings, including steroid α/β display, retain this
/// version; older readers may ignore those presentation preferences.
/// Optional per-highlight style overrides belong to version 40's highlight
/// effects. Their absence inherits `Document::highlight_style`; older readers
/// retain the colors and draw them in the document's style.
///
/// | Version | Added |
/// | --- | --- |
/// | 1 | Original native drawings. |
/// | 2 | Arrow styles. |
/// | 10 | Collapsed abbreviations. |
/// | 11 | Per-bond crossing depth. |
/// | 12 | Physical publication page layouts. |
/// | 13 | Embedded pictures. |
/// | 14 | Document drawing styles. |
/// | 15 | Reaction membership and roles. |
/// | 16 | Embedded custom themes (later also palette hues). |
/// | 17 | Exact custom colors on either canvas; newer-version probing. |
/// | 18 | Persistent atom and bond highlights. |
/// | 19 | Editable 3D depth appearance and captured projection stereo (#146; 0.11.0). |
/// | 20 | Retained EMF picture sources (#296); cubic arrow controls on a parallel branch. |
/// | 21 | Arrow target links and attachment IDs (cubic-arrow branch). |
/// | 22 | Persisted rear-side opacity (parallel branch). |
/// | 23 | Not used. |
/// | 24 | EMF sources, cubic arrows, target links and rear opacity integrated (#297). |
/// | 25 | Linked molecule-name captions and reaction atom-map labels (#298). |
/// | 26 | Generic structures and coordination joining (#300; 0.12.0). |
/// | 27 | Condition text attached to reaction arrows. |
/// | 28 | 3D models of structures (#386). |
/// | 29 | Crystal unit cells and atom sites on 3D models (#417; 0.13.0). |
/// | 30 | Persistent distance-derived bond provenance (#517). |
/// | 31 | Custom clearances for attached reaction labels (#600). |
/// | 32 | Thermal ellipsoids and molecule-only crystal display (#417). |
/// | 33 | Linked conformer snapshots, generation seeds and 3D atom labels (#386 phase 4). |
/// | 34 | Collapsed groups with two attachment atoms (#870). |
/// | 35 | Arrows with interior nodes (#761); also used for a custom crossing clearance (#1111). |
/// | 36 | Enhanced stereo groups (#766). |
/// | 37 | Three or four radical electrons on an atom. |
/// | 38 | Property captions linked to their molecules (#1175). |
/// | 39 | Names in property captions: a name line and custom names. |
/// | 40 | Property-caption decimal places and compound-number metadata; drawing styles, object purpose, color by origin, panels and lasting layouts, arrow bodies, callout leaders, condition icons, cycles and equipment. |
/// | 41 | Custom compression-tube routes with editable circular bends. |
/// | 42 | Calculation frames and results linked to molecules; orbital surfaces placed on 3D models. |
/// | 43 | Editable reaction energy profiles. |
/// | 44 | Per-step arrow links on scheme energy profiles. |
/// | 45 | Elementary steps and unresolved gaps within one scheme arrow. |
pub const VERSION: u32 = ELEMENTARY_PROFILE_STEPS;

/// Bytes of text in one annotation. Layout time grows faster than the text.
pub const MAX_ANNOTATION_TEXT: usize = 64 * 1024;
/// Bytes of annotation text in one drawing.
pub const MAX_DRAWING_TEXT: usize = 1024 * 1024;

/// The canvas centre and zoom a native file was saved at. It sits beside the
/// drawing, not in it: panning never edits the drawing, it raises no document
/// version, and older ReShiki ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub center: Point,
    pub zoom: f32,
}
impl View {
    /// The view stored in native file contents; a missing or unusable one is
    /// none, never an error, since the drawing opens without it.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Probe {
            view: Option<View>,
        }
        serde_json::from_slice::<Probe>(bytes)
            .ok()?
            .view
            .filter(|view| view.center.is_finite() && view.zoom.is_finite() && view.zoom > 0.)
    }
}

fn newer_version(version: u64) -> String {
    format!(
        "This drawing was made with a newer version of ReShiki (document version {version}). Update ReShiki to open it."
    )
}

/// The derive supplies the wire form; the impls below link equipment pieces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Document")]
pub struct Document {
    #[serde(default, skip_serializing_if = "crate::generic::Generic::is_empty")]
    pub generic: crate::generic::Generic,
    #[serde(
        default,
        skip_serializing_if = "crate::canvas_theme::CanvasTheme::is_light"
    )]
    pub canvas_theme: crate::canvas_theme::CanvasTheme,
    #[serde(
        default,
        skip_serializing_if = "crate::canvas_theme::ColorTheme::is_publication"
    )]
    pub color_theme: crate::canvas_theme::ColorTheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_theme: Option<Box<crate::theme_files::ThemeFile>>,
    #[serde(
        default,
        skip_serializing_if = "crate::style::DrawingStyle::is_default"
    )]
    pub drawing_style: crate::style::DrawingStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_layout: Option<crate::pages::Layout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abbreviations: Vec<crate::abbreviations::Abbreviation>,
    #[serde(default)]
    pub atom_labels: crate::atom_labels::Settings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ring_fills: Vec<crate::ring_fills::RingFill>,
    /// Default style for atom, bond and contracted-label highlights. Imported
    /// paint can override it; an explicit drawing-wide style choice resets it.
    #[serde(
        default,
        skip_serializing_if = "crate::highlights::HighlightStyle::is_flat"
    )]
    pub highlight_style: crate::highlights::HighlightStyle,
    /// Editable projection paint; ordinary foreground and fill colors remain
    /// the base colors restored by clearing the depth appearance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depth_appearance: Vec<crate::depth_appearance::Scope>,
    pub version: u32,
    pub atoms: Vec<Atom>,
    pub bonds: Vec<Bond>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Optional native links; older readers retain visible annotation text but
    /// cannot preserve its molecule association.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub molecule_names: Vec<crate::molecule_names::MoleculeName>,
    /// Optional native links; older readers keep the caption as plain text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_captions: Vec<crate::linked_properties::PropertyCaption>,
    /// Optional atom-instance links; older readers retain the bold annotation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compound_numbers: Vec<crate::compound_numbers::CompoundNumber>,
    #[serde(default)]
    pub arrows: Vec<Arrow>,
    /// Text owned by an arrow; older readers keep the text but not the link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arrow_labels: Vec<crate::arrow_labels::ArrowLabel>,
    #[serde(default)]
    pub graphics: Vec<crate::graphics::Graphic>,
    #[serde(default)]
    pub groups: Vec<crate::grouping::Group>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<crate::reactions::Reaction>,
    /// 3D models linked to whole molecules by atom ID.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::models3d::deserialize_models"
    )]
    pub models: Vec<crate::models3d::Model3d>,
    /// Recent custom colors for the color picker, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_colors: Vec<crate::color_contrast::Rgb>,
    /// The definition of every equipment piece the drawing uses, so it opens
    /// the same way without the library the pieces came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub piece_definitions: Vec<std::sync::Arc<crate::equipment::format::Definition>>,
    /// Arrows and atoms on a card of the other canvas, set when the drawing
    /// is resolved for display, so gradients made while drawing start from
    /// that card's paper. Never stored.
    #[serde(skip)]
    pub on_other_canvas: std::collections::BTreeSet<u64>,
    /// Which joints of placed equipment pieces are seated in each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seats: Vec<crate::equipment::solve::Seat>,
    /// Calculation frames and results, linked to molecules by atom ID.
    #[serde(default, skip_serializing_if = "crate::science::Science::is_empty")]
    pub science: crate::science::Science,
}
/// Every drawing writes the definitions its pieces use, and every drawing read
/// links its pieces to them, wherever it is written or read: files, the
/// clipboard, recovery drafts, templates and engine round trips.
impl Serialize for Document {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let used = crate::equipment::placed::used(self);
        let current = used.len() == self.piece_definitions.len()
            && used
                .iter()
                .zip(&self.piece_definitions)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b));
        if current {
            Document::serialize(self, serializer)
        } else {
            Document::serialize(
                &Document {
                    piece_definitions: used,
                    ..self.clone()
                },
                serializer,
            )
        }
    }
}
impl<'de> Deserialize<'de> for Document {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut doc = Document::deserialize(deserializer)?;
        crate::equipment::placed::link(&mut doc).map_err(serde::de::Error::custom)?;
        // A seat that does not fit is released; both pieces keep their poses.
        crate::equipment::solve::check(&mut doc, None);
        Ok(doc)
    }
}
impl Default for Document {
    fn default() -> Self {
        Self {
            generic: Default::default(),
            ring_fills: vec![],
            highlight_style: Default::default(),
            depth_appearance: vec![],
            version: EDITOR_BASELINE,
            drawing_style: Default::default(),
            canvas_theme: Default::default(),
            color_theme: Default::default(),
            custom_theme: None,
            page_layout: None,
            abbreviations: vec![],
            atom_labels: Default::default(),
            atoms: vec![],
            bonds: vec![],
            annotations: vec![],
            molecule_names: vec![],
            property_captions: vec![],
            compound_numbers: vec![],
            arrows: vec![],
            arrow_labels: vec![],
            graphics: vec![],
            groups: vec![],
            reactions: vec![],
            models: vec![],
            recent_colors: vec![],
            piece_definitions: vec![],
            on_other_canvas: Default::default(),
            seats: vec![],
            science: Default::default(),
        }
    }
}
impl Document {
    /// Raise the in-memory document version to at least this feature's floor.
    pub fn require_version(&mut self, floor: u32) {
        self.version = self.version.max(floor);
    }
    /// Read a native drawing. The version is read first, so a drawing from a
    /// newer ReShiki is reported as such instead of as a parse error.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Probe {
            version: Option<u64>,
        }
        if let Ok(Probe {
            version: Some(version),
        }) = serde_json::from_slice(bytes)
            && version > u64::from(VERSION)
        {
            return Err(newer_version(version));
        }
        crate::pictures::check_stored(bytes)?;
        let mut doc: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        doc.validate()?;
        doc.migrate();
        crate::purpose::repair(&mut doc);
        crate::models3d::retain_whole(&mut doc);
        crate::science::prune(&mut doc);
        doc.validate()?;
        Ok(doc)
    }
    /// Bring a drawing read from an earlier document version to the current
    /// color form. Before version 17 custom colors were light-canvas bytes that
    /// the dark canvas showed lightness-flipped; they are now exact on both
    /// canvases, so a dark drawing stores what it showed. Ink and palette colors
    /// already follow the canvas.
    pub fn migrate(&mut self) {
        if self.version >= EXACT_COLORS || self.canvas_theme.is_light() {
            return;
        }
        let canvas = self.canvas_theme;
        crate::palette::for_each_color_mut(self, |color| {
            if let crate::palette::Color::Custom(rgb) = *color {
                *color = crate::palette::Color::Custom(canvas.color(rgb));
            }
        });
        self.version = EXACT_COLORS;
    }
    /// Open a native drawing file as the editor does: [`Self::from_json`],
    /// the version raised to at least 15, and computed labels cleared.
    pub fn from_native_file(bytes: &[u8]) -> Result<Self, String> {
        let mut doc = Self::from_json(bytes)?;
        doc.require_version(EDITOR_BASELINE);
        crate::atom_labels::clear_computed(&mut doc);
        Ok(doc)
    }
    /// Native file contents, marked with the version their fields require.
    pub fn file_json(&self) -> Result<Vec<u8>, String> {
        self.file_json_with_view(None)
    }
    /// [`Self::file_json`] with the view the drawing was saved in.
    pub fn file_json_with_view(&self, view: Option<View>) -> Result<Vec<u8>, String> {
        #[derive(Serialize)]
        struct File<'a> {
            #[serde(flatten)]
            doc: &'a Document,
            #[serde(skip_serializing_if = "Option::is_none")]
            view: Option<View>,
        }
        serde_json::to_vec_pretty(&File {
            doc: &self.current(),
            view,
        })
        .map_err(|e| e.to_string())
    }
    /// A copy marked with its required native version, for files, clipboard
    /// data and recovery drafts, so reading them back never migrates again.
    /// Calculation results take their saved form here, so every stored
    /// copy saves only what the file policy keeps.
    pub fn current(&self) -> Self {
        let mut saved = Self {
            version: self.file_version(),
            science: self.science.saved_with_pins(&self.orbital_pins()),
            ..self.clone()
        };
        for model in &mut saved.models {
            crate::models3d::refresh_surface_snapshot(self, model);
        }
        for mo in saved
            .graphics
            .iter_mut()
            .filter_map(|g| g.mo.as_deref_mut())
        {
            mo.refresh_snapshots(self);
        }
        saved
    }

    fn orbital_figures(
        &self,
    ) -> impl Iterator<
        Item = (
            Option<&crate::models3d::Model3d>,
            &crate::models3d::surface::Figure,
        ),
    > {
        self.models
            .iter()
            .flat_map(|model| model.figures().map(move |figure| (Some(model), figure)))
            .chain(
                self.graphics
                    .iter()
                    .filter_map(|g| g.mo.as_deref())
                    .flat_map(|mo| {
                        let model = mo.model(self);
                        mo.pictures.iter().map(move |p| (model, &p.figure))
                    }),
            )
    }

    /// Orbital rows needed by the drawing, grouped by result key.
    pub fn orbital_pins(&self) -> HashMap<String, Vec<(reshiki_qcdata::Spin, u32)>> {
        let mut pins: HashMap<_, Vec<_>> = HashMap::new();
        for (_, figure) in self.orbital_figures() {
            let orbital = &figure.orbital;
            pins.entry(orbital.result.clone())
                .or_default()
                .push((orbital.spin, orbital.index));
        }
        pins
    }

    /// Orbital pins paired with the stored result each ready figure uses.
    pub fn orbital_pins_by_result(
        &self,
    ) -> impl Iterator<Item = (usize, &crate::models3d::surface::OrbitalRef)> {
        use crate::models3d::surface::draw::ready_result;

        self.models
            .iter()
            .flat_map(move |model| {
                model.figures().filter_map(move |figure| {
                    let orbital = &figure.orbital;
                    let (index, _) = ready_result(self, model, orbital)?;
                    Some((index, orbital))
                })
            })
            .chain(
                self.graphics
                    .iter()
                    .filter_map(|g| g.mo.as_deref())
                    .flat_map(move |mo| {
                        mo.pictures.iter().filter_map(move |picture| {
                            let model = mo.orbital_model(self, &picture.figure)?;
                            let orbital = &picture.figure.orbital;
                            let (index, _) = ready_result(self, &model, orbital)?;
                            Some((index, orbital))
                        })
                    }),
            )
    }
    /// Use the newest feature floor needed by the drawing's saved fields.
    pub fn file_version(&self) -> u32 {
        use crate::graphics::{GraphicKind, LinePattern};
        if self
            .graphics
            .iter()
            .filter_map(|g| g.energy_profile.as_ref())
            .any(|p| {
                p.steps.iter().any(|s| s.unresolved)
                    || p.steps.iter().zip(p.steps.iter().skip(1)).any(|(a, b)| {
                        let previous = if a.from == 0 { p.source } else { a.source };
                        previous.is_some() && previous == b.source
                    })
            })
        {
            ELEMENTARY_PROFILE_STEPS
        } else if self
            .graphics
            .iter()
            .filter_map(|g| g.energy_profile.as_ref())
            .any(|p| p.steps.iter().any(|s| s.source.is_some()))
        {
            SCHEME_PROFILE_LINKS
        } else if self.graphics.iter().any(|g| g.energy_profile.is_some()) {
            ENERGY_PROFILES
        } else if !self.science.is_empty()
            || self.orbital_figures().next().is_some()
            || self.graphics.iter().any(|g| g.mo.is_some())
        {
            CALCULATIONS
        } else if self.graphics.iter().any(|g| {
            g.piece
                .as_ref()
                .is_some_and(|piece| piece.tube_route.is_some())
        }) {
            TUBE_BENDS
        } else if !self.compound_numbers.is_empty() {
            // Shared format 40: unknown optional metadata may flatten to text.
            CAPTION_PLACES
        } else if self
            .property_captions
            .iter()
            .any(|link| link.weight_places.is_some() || link.exact_mass_places.is_some())
        {
            CAPTION_PLACES
        } else if self.graphics.iter().any(|g| {
            !g.style.effects.is_plain()
                || g.style.corner_pt.is_some()
                || g.style.pattern == LinePattern::Wavy
                || g.kind == GraphicKind::Line && g.heads.is_some()
                || g.panel.is_some()
                || g.leader.is_some()
                || g.cycle.is_some()
                || g.table.is_some()
                || g.piece.is_some()
                || g.tlc.is_some()
                || g.is_icon()
                || g.phase == crate::scientific::Phase::Gradient
                || g.text.is_some()
        }) || self.arrows.iter().any(|a| {
            let style = a.appearance();
            style.pattern == LinePattern::Wavy
                || !style.body.is_line()
                || a.arc.is_some()
                || style.equilibrium_ratio > 1.
        }) || crate::purpose::used(self)
            || self.reactions.iter().any(|r| r.colors.is_some())
            || self.groups.iter().any(|g| g.layout.is_some())
            || self
                .ring_fills
                .iter()
                .any(|f| f.effect != crate::ring_fills::RingEffect::Flat)
            || !self.highlight_style.is_flat()
            || crate::highlights::has_overrides(self)
            || crate::palette::any_color(self, |c| c == crate::palette::Color::Paper)
            || self.annotations.iter().any(|a| a.angle != 0.)
        {
            DRAWING_ELEMENTS
        } else if self.property_captions.iter().any(|link| {
            link.properties
                .contains(&crate::linked_properties::Property::Name)
                || !link.custom_name.is_empty()
        }) {
            CAPTION_NAMES
        } else if !self.property_captions.is_empty() {
            PROPERTY_CAPTIONS
        } else if self.atoms.iter().any(|a| a.radical_electrons > 2) {
            RADICAL_ELECTRONS
        } else if self.atoms.iter().any(|a| a.stereo_group.is_some()) {
            STEREO_GROUPS
        } else if self.arrows.iter().any(|arrow| !arrow.nodes.is_empty())
            || !crate::style::is_default_crossing_clearance(
                &self.drawing_style.crossing_clearance_pt,
            )
        {
            MULTI_NODE_ARROWS
        } else if self.abbreviations.iter().any(|group| group.exit.is_some()) {
            RESIDUE_GROUPS
        } else if self.models.iter().any(|model| model.needs_polish_version()) {
            MODEL_POLISH
        } else if self
            .models
            .iter()
            .any(crate::models3d::Model3d::needs_ortep)
        {
            ORTEP
        } else if self.arrow_labels.iter().any(|label| label.gap.is_some()) {
            ARROW_LABEL_GAPS
        } else {
            DISTANCE_BONDS
        }
    }
    /// The next free ID: the largest object or group ID plus one, saturating.
    /// Objects and groups share this counter, and a deleted maximum is reused.
    pub fn next_id(&self) -> u64 {
        self.object_ids()
            .chain(self.groups.iter().map(|a| a.id))
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }
    pub fn add_atom(&mut self, element: &str, position: Point) -> u64 {
        let id = self.next_id();
        self.atoms.push(Atom {
            display: Default::default(),
            cip_label: None,
            steroid_label: None,
            undefined_stereo: false,
            undefined_pseudoasymmetric: false,
            purpose: Default::default(),
            stereo_group: None,
            id,
            element: element.into(),
            position,
            depth: 0.,
            centroid: vec![],
            attachment: None,
            charge: 0,
            radical_electrons: 0,
            singlet: false,
            marks: vec![],
            mark_serial: 0,
            isotope: 0,
            explicit_h: 0,
            no_implicit: element == "*",
            aromatic: false,
            stereo: None,
            map_num: 0,
            label_h: 0,
            text_style: None,
        });
        id
    }
    pub fn atom(&self, id: u64) -> Option<&Atom> {
        self.atoms.iter().find(|a| a.id == id)
    }
    pub fn atom_mut(&mut self, id: u64) -> Option<&mut Atom> {
        self.atoms.iter_mut().find(|a| a.id == id)
    }
    /// Return the first bond connecting either endpoint order, with its index.
    pub fn bond_between(&self, a: u64, b: u64) -> Option<(usize, &Bond)> {
        self.bonds
            .iter()
            .enumerate()
            .find(|(_, bond)| bond.connects(a, b))
    }
    /// Return the index of the first bond connecting either endpoint order.
    pub fn bond_position(&self, a: u64, b: u64) -> Option<usize> {
        self.bond_between(a, b).map(|(i, _)| i)
    }
    pub fn nearest(&self, point: Point, radius: f32) -> Option<u64> {
        let cells = crate::scene::table::Layout::new(self);
        self.atoms
            .iter()
            // Most pointer queries are nowhere near most atoms. Resolve the
            // collapsed-group/model visibility only for geometric candidates.
            .filter(|a| {
                a.position.distance(point) < radius
                    && self.atom_drawn(a.id)
                    && cells.contains(a.id, a.position)
                    && cells.contains(a.id, point)
            })
            .min_by(|a, b| {
                a.position
                    .distance(point)
                    .total_cmp(&b.position.distance(point))
            })
            .map(|a| a.id)
            .or_else(|| crate::abbreviations::label_hit(self, point, radius))
    }
    pub fn add_bond(&mut self, a: u64, b: u64, order: u8, display: &str) {
        if a == b || self.atom(a).is_none() || self.atom(b).is_none() {
            return;
        }
        self.invalidate_chemistry(&[a, b]);
        let previous = self
            .bonds
            .iter_mut()
            .find(|x| (x.a == a && x.b == b) || (x.a == b && x.b == a));
        let retained = previous.as_deref();
        let mut fresh = Bond::plain(a, b, order, display);
        if let Some(retained) = retained {
            fresh.distance_derived = retained.distance_derived;
            fresh.highlight = retained.highlight;
            fresh.highlight_style = retained.highlight_style;
            fresh.z_order = retained.z_order;
            fresh.indicator = retained.indicator.clone();
            fresh.double_position = retained.double_position;
            fresh.color = retained.color;
        }
        if let Some(bond) = previous {
            *bond = fresh;
        } else {
            self.bonds.push(fresh);
        }
    }
    pub fn invalidate_chemistry(&mut self, affected: &[u64]) {
        if !self.atoms.iter().any(|a| affected.contains(&a.id)) {
            return;
        }
        crate::atom_labels::clear_computed(self);
        // Even an unspecified captured alkene can become a new chemical case
        // when a substituent is edited. Coordinate-only edits do not enter here.
        let neighbors: HashSet<_> = self
            .bonds
            .iter()
            .filter_map(|bond| {
                if affected.contains(&bond.a) {
                    Some(bond.b)
                } else if affected.contains(&bond.b) {
                    Some(bond.a)
                } else {
                    None
                }
            })
            .collect();
        // Hydrogen labels stay until the edit's commit relabels its molecules.
        for atom in &mut self.atoms {
            if affected.contains(&atom.id)
                || atom
                    .stereo
                    .as_ref()
                    .is_some_and(|s| s.neighbors.iter().any(|n| affected.contains(n)))
            {
                atom.stereo = None;
            }
        }
        for bond in &mut self.bonds {
            if affected.contains(&bond.a)
                || affected.contains(&bond.b)
                || bond.stereo_atoms.iter().any(|a| affected.contains(a))
                || bond.stereo_authoritative
                    && (neighbors.contains(&bond.a) || neighbors.contains(&bond.b))
            {
                bond.stereo = None;
                bond.stereo_atoms.clear();
                bond.stereo_authoritative = false;
            }
        }
    }
    pub fn delete(&mut self, ids: &[u64]) {
        let ids = crate::graphics::table::with_contents(self, ids);
        self.delete_objects(&ids);
        crate::arrow_anchors::reconcile(self);
    }
    /// Prune an extracted drawing without repairing the surviving geometry.
    pub(crate) fn delete_preserving_layout(&mut self, ids: &[u64]) {
        self.delete_objects(ids);
        let retained = self.atoms.iter().map(|atom| (atom.id, atom.id)).collect();
        for arrow in &mut self.arrows {
            crate::arrow_anchors::remap(arrow, &retained);
        }
    }
    fn delete_objects(&mut self, ids: &[u64]) {
        crate::models3d::crystal::mark_distance_bonds(self);
        let ids = self.expand_abbreviation_selection(ids);
        let ids = ids.as_slice();
        self.expand_abbreviations(ids);
        self.invalidate_chemistry(ids);
        self.atoms.retain(|a| !ids.contains(&a.id));
        self.bonds
            .retain(|b| !ids.contains(&b.a) && !ids.contains(&b.b));
        self.annotations.retain(|a| !ids.contains(&a.id));
        crate::molecule_names::prune(self);
        crate::linked_properties::prune(self);
        crate::compound_numbers::prune(self);
        crate::models3d::prune(self);
        self.arrows.retain(|a| !ids.contains(&a.id));
        self.graphics.retain(|a| !ids.contains(&a.id));
        for mo in self.graphics.iter_mut().filter_map(|g| g.mo.as_deref_mut()) {
            if mo.molecule.is_some_and(|id| ids.contains(&id)) {
                mo.molecule = None;
                mo.linked = false;
            }
        }
        for profile in self
            .graphics
            .iter_mut()
            .filter_map(|g| g.energy_profile.as_deref_mut())
        {
            if profile.source.is_some_and(|id| ids.contains(&id)) {
                // A removed source leaves a stale linked snapshot. Explicit
                // Unlink is the action that makes it permanently static.
                profile.source = None;
            }
            for step in &mut profile.steps {
                if step.source.is_some_and(|id| ids.contains(&id)) {
                    step.source = None;
                    step.source_key = None;
                }
            }
        }
        crate::equipment::solve::prune(self);
        crate::arrow_labels::prune(self);
        crate::shape_text::prune(self);
        crate::projection::prune_centroids(self);
        crate::ring_fills::prune(self);
        crate::depth_appearance::prune(self);
        self.prune_groups();
        crate::reactions::prune(self);
        crate::generic::prune(self);
        crate::graphics::table::prune(self);
    }
    pub fn translate(&mut self, ids: &[u64], dx: f32, dy: f32) {
        let ids = crate::graphics::table::with_contents(self, ids);
        // Dragging the text in a shape drags the shape.
        let ids = crate::shape_text::with_holders(self, &ids);
        let ids = self.expand_abbreviation_selection(&ids);
        let ids = ids.as_slice();
        for graphic in &mut self.graphics {
            if ids.contains(&graphic.id) {
                graphic.origin = graphic.origin.offset(dx, dy);
            }
        }
        for a in &mut self.atoms {
            if ids.contains(&a.id) {
                a.position = a.position.offset(dx, dy);
            }
        }
        for a in &mut self.annotations {
            if ids.contains(&a.id) {
                a.position = a.position.offset(dx, dy);
            }
        }
        for a in &mut self.arrows {
            if ids.contains(&a.id) {
                a.map_points(|p| p.offset(dx, dy));
            }
        }
        crate::projection::sync_centroids(self);
        crate::arrow_anchors::transformed(self, ids, |v| v);
        crate::arrow_labels::translated(self, ids);
    }
    /// [`Self::translate`] for disjoint units that each move by their own
    /// offset, in one pass over the drawing instead of one pass per unit.
    pub(crate) fn translate_units(&mut self, units: &[(Vec<u64>, f32, f32)]) {
        let collapsed = crate::abbreviations::Membership::new(self);
        let mut unit = std::collections::HashMap::new();
        let mut expanded = std::collections::HashSet::new();
        for (index, (ids, ..)) in units.iter().enumerate() {
            for id in ids {
                unit.insert(*id, index);
                // Any selected member pulls in the whole abbreviation, once.
                for group in collapsed.of(*id) {
                    if expanded.insert((index, std::ptr::from_ref(*group))) {
                        unit.extend(group.members.iter().map(|member| (*member, index)));
                    }
                }
            }
        }
        // An explicitly moved table owns its contents' offset, even if a
        // selection also lists a child as a separate arrangement unit.
        for graphic in &self.graphics {
            if let Some(table) = &graphic.table
                && let Some(index) = unit.get(&graphic.id).copied()
            {
                unit.extend(
                    table
                        .cells
                        .iter()
                        .flat_map(|cell| cell.members.iter().map(|&id| (id, index))),
                );
            }
        }
        // Dragging the text in a shape drags the shape, unless it moves itself.
        for g in &self.graphics {
            if let Some(index) = g.text.and_then(|t| unit.get(&t).copied()) {
                unit.entry(g.id).or_insert(index);
            }
        }
        let offset = |id: u64, p: Point| match unit.get(&id).and_then(|i| units.get(*i)) {
            Some((_, dx, dy)) => p.offset(*dx, *dy),
            None => p,
        };
        for graphic in &mut self.graphics {
            graphic.origin = offset(graphic.id, graphic.origin);
        }
        for a in &mut self.atoms {
            a.position = offset(a.id, a.position);
        }
        for a in &mut self.annotations {
            a.position = offset(a.id, a.position);
        }
        for a in &mut self.arrows {
            // Mapping an arrow writes out its implied bend, so leave the
            // arrows outside every unit alone.
            if let Some((_, dx, dy)) = unit.get(&a.id).and_then(|i| units.get(*i)) {
                a.map_points(|p| p.offset(*dx, *dy));
            }
        }
        crate::projection::sync_centroids(self);
        crate::arrow_anchors::transformed_units(self, |id| unit.get(&id).copied(), |v| v);
        crate::arrow_labels::translated_units(self, |id| unit.get(&id).copied());
    }
    /// Every object ID, in [`Document::object_ids`] order.
    pub fn all_ids(&self) -> Vec<u64> {
        self.object_ids().collect()
    }
    /// Atom, annotation, arrow and graphic IDs, in that order. They share one ID
    /// space; groups use the same counter but are not objects, and bonds have
    /// no ID.
    pub fn object_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.atoms
            .iter()
            .map(|a| a.id)
            .chain(self.annotations.iter().map(|a| a.id))
            .chain(self.arrows.iter().map(|a| a.id))
            .chain(self.graphics.iter().map(|a| a.id))
    }
    /// Clear drawing content while retaining document settings and preferences.
    pub fn clear_content(&mut self) {
        let Self {
            generic,
            canvas_theme: _,
            color_theme: _,
            custom_theme: _,
            drawing_style: _,
            page_layout: _,
            abbreviations,
            atom_labels: _,
            ring_fills,
            highlight_style: _,
            depth_appearance,
            version: _,
            atoms,
            bonds,
            annotations,
            molecule_names,
            property_captions,
            compound_numbers,
            arrows,
            arrow_labels,
            graphics,
            groups,
            reactions,
            models,
            recent_colors: _,
            piece_definitions,
            on_other_canvas: _,
            seats,
            science,
        } = self;
        atoms.clear();
        models.clear();
        *science = Default::default();
        arrow_labels.clear();
        bonds.clear();
        annotations.clear();
        arrows.clear();
        graphics.clear();
        piece_definitions.clear();
        seats.clear();
        groups.clear();
        abbreviations.clear();
        reactions.clear();
        ring_fills.clear();
        depth_appearance.clear();
        molecule_names.clear();
        property_captions.clear();
        compound_numbers.clear();
        *generic = Generic::default();
    }
    /// Whether the document contains any drawing content.
    pub fn has_content(&self) -> bool {
        let Self {
            generic,
            canvas_theme: _,
            color_theme: _,
            custom_theme: _,
            drawing_style: _,
            page_layout: _,
            abbreviations,
            atom_labels: _,
            ring_fills,
            highlight_style: _,
            depth_appearance,
            version: _,
            atoms,
            bonds,
            annotations,
            molecule_names,
            property_captions,
            compound_numbers,
            arrows,
            arrow_labels,
            graphics,
            groups,
            reactions,
            models,
            recent_colors: _,
            piece_definitions: _,
            on_other_canvas: _,
            seats: _,
            science: _,
        } = self;
        !atoms.is_empty()
            || !models.is_empty()
            || !arrow_labels.is_empty()
            || !bonds.is_empty()
            || !annotations.is_empty()
            || !arrows.is_empty()
            || !graphics.is_empty()
            || !groups.is_empty()
            || !abbreviations.is_empty()
            || !reactions.is_empty()
            || !ring_fills.is_empty()
            || !depth_appearance.is_empty()
            || !molecule_names.is_empty()
            || !property_captions.is_empty()
            || !compound_numbers.is_empty()
            || !generic.is_empty()
    }
    pub fn validate(&self) -> Result<(), String> {
        self.science.check_budget()?;
        let pieces = crate::equipment::placed::used(self).len();
        if pieces > crate::equipment::placed::MAX_DEFINITIONS {
            return Err(format!(
                "A drawing can use at most {} different equipment pieces; this one uses {pieces}.",
                crate::equipment::placed::MAX_DEFINITIONS
            ));
        }
        if self.version < DISTANCE_BONDS && self.bonds.iter().any(|b| b.distance_derived) {
            return Err(format!(
                "Distance-derived bonds need document version {DISTANCE_BONDS} or later"
            ));
        }
        // First, so that nothing lays out text beyond these limits.
        let mut text = 0_usize;
        for annotation in &self.annotations {
            Annotation::validate_text(&annotation.text)?;
            text += annotation.text.len();
        }
        for label in self
            .graphics
            .iter()
            .filter_map(|g| g.tlc.as_deref())
            .flat_map(|t| &t.lanes)
            .flat_map(|l| &l.spots)
            .filter_map(|s| s.label.as_ref())
        {
            text = text.saturating_add(label.text.len());
        }
        if text > MAX_DRAWING_TEXT {
            return Err("A drawing can hold at most 1 MB of text".into());
        }
        crate::projection::validate(self)?;
        crate::depth_appearance::validate(self)?;
        crate::ring_fills::validate(self)?;
        crate::attachments::validate(self)?;
        crate::generic::validate(self)?;
        crate::graphics::table::validate(self)?;
        crate::models3d::validate(self)?;
        self.drawing_style.validate()?;
        if let Some(theme) = &self.custom_theme {
            theme.validate()?;
        }
        let mut picture_bytes = 0_usize;
        let mut picture_pixels = 0_u64;
        for picture in self.graphics.iter().filter_map(|g| g.picture.as_ref()) {
            picture_bytes = picture_bytes.saturating_add(picture.stored_bytes());
            picture_pixels = picture_pixels
                .saturating_add(u64::from(picture.width()) * u64::from(picture.height()));
            if picture_bytes > crate::pictures::DRAWING_BYTES
                || picture_pixels > crate::pictures::DRAWING_PIXELS
            {
                return Err(crate::pictures::OVER_DRAWING_BUDGET.into());
            }
        }
        if self.version > VERSION {
            return Err(newer_version(self.version.into()));
        }
        if self.version == 0 {
            return Err("Unsupported document version 0".into());
        }
        if let Some(layout) = &self.page_layout {
            layout.validate()?;
        }
        if self.recent_colors.len() > crate::palette::RECENT_LIMIT {
            return Err("Too many recent colors".into());
        }
        self.validate_groups()?;
        crate::reactions::validate(self)?;
        self.validate_abbreviations()?;
        let mut ids = HashSet::new();
        for id in self.object_ids() {
            if id == 0 || id == u64::MAX || !ids.insert(id) {
                return Err("Duplicate or zero object ID".into());
            }
        }
        let atom_ids: HashSet<_> = self.atoms.iter().map(|a| a.id).collect();
        let mut neighbors: std::collections::HashMap<_, HashSet<_>> =
            std::collections::HashMap::new();
        for bond in &self.bonds {
            neighbors.entry(bond.a).or_default().insert(bond.b);
            neighbors.entry(bond.b).or_default().insert(bond.a);
        }
        let empty_neighbors = HashSet::new();
        for a in &self.atoms {
            a.display.validate()?;
            crate::stereo_groups::validate(a)?;
            if a.element != "*" && !a.display.label_scripts.is_empty() {
                return Err("Atom label scripts require wildcard atoms".into());
            }
            if a.map_num > i32::MAX as u32 {
                return Err("Atom maps must be from 1 to 2147483647, or 0 to clear".into());
            }
            if a.display.variable.is_some()
                && a.element != "*"
                && !self.generic.links.iter().any(|link| link.atom == a.id)
            {
                return Err("Variable labels require wildcard atoms".into());
            }
            if a.cip_label
                .as_ref()
                .is_some_and(|s| !["R", "S", "r", "s", "M", "P", "m", "p"].contains(&s.as_str()))
            {
                return Err("Unsupported atom CIP label".into());
            }
            if a.radical_electrons > 4
                || (a.singlet && a.radical_electrons != 2)
                || a.marks.len() > 12
                || a.marks.iter().any(|m| {
                    !m.offset.x.is_finite()
                        || !m.offset.y.is_finite()
                        || !m.angle.is_finite()
                        || m.size_pt
                            .is_some_and(|n| !n.is_finite() || !(0.5..=96.).contains(&n))
                })
            {
                return Err("Invalid atom radical count or mark position".into());
            }
            if let Some(style) = &a.text_style {
                style.validate()?;
            }
            if !a.position.x.is_finite() || !a.position.y.is_finite() {
                return Err("Non-finite atom position".into());
            }
            if a.element.is_empty() || a.element.len() > 3 {
                return Err("Invalid element symbol".into());
            }
            if let Some(s) = &a.stereo {
                let actual = neighbors.get(&a.id).unwrap_or(&empty_neighbors);
                if !["cw", "ccw"].contains(&s.winding.as_str())
                    || actual != &s.neighbors.iter().copied().collect()
                    || actual.len() != s.neighbors.len()
                {
                    return Err("Invalid stereocenter neighbor mapping".into());
                }
            }
        }
        let mut pairs = HashSet::new();
        for b in &self.bonds {
            b.indicator.validate()?;
            if b.cip_label
                .as_ref()
                .is_some_and(|s| !["E", "Z", "e", "z", "M", "P", "m", "p"].contains(&s.as_str()))
            {
                return Err("Unsupported bond CIP label".into());
            }
            if b.a == b.b || !atom_ids.contains(&b.a) || !atom_ids.contains(&b.b) || b.order > 7 {
                return Err("Invalid bond endpoints or order".into());
            }
            if !pairs.insert((b.a.min(b.b), b.a.max(b.b))) {
                return Err("Duplicate bond".into());
            }
            b.validate_appearance()?;
            if b.stereo_authoritative && b.order != 2 {
                return Err("Captured double-bond stereo requires a double bond".into());
            }
            if b.stereo.is_some()
                && ((b.stereo_atoms.len() != 2
                    && !(b.stereo.as_deref() == Some("any") && b.stereo_atoms.is_empty()))
                    || b.stereo_atoms.iter().any(|id| !atom_ids.contains(id)))
            {
                return Err("Invalid bond stereo references".into());
            }
        }
        for p in self
            .annotations
            .iter()
            .map(|a| a.position)
            .chain(self.arrows.iter().flat_map(|a| [a.start, a.end]))
        {
            if !p.x.is_finite() || !p.y.is_finite() {
                return Err("Non-finite drawing position".into());
            }
        }
        for a in &self.annotations {
            if !a.angle.is_finite() {
                return Err("Non-finite text angle".into());
            }
            a.format.validate(&a.text)?;
        }
        crate::molecule_names::validate(self)?;
        crate::linked_properties::validate(self)?;
        crate::compound_numbers::validate(self)?;
        crate::arrow_labels::validate(self)?;
        crate::shape_text::validate(self)?;
        for graphic in &self.graphics {
            graphic.validate()?;
        }
        for arrow in &self.arrows {
            arrow.validate()?;
        }
        crate::arrow_anchors::validate(self)?;
        crate::leaders::validate(self)?;
        crate::cycles::validate_fits(self)?;
        Ok(())
    }
    pub fn bounds(&self) -> (Point, Point) {
        match crate::scene::selection_bounds(self, &self.all_ids()) {
            Some((lo, hi)) => (lo.offset(-30., -30.), hi.offset(80., 30.)),
            None => (Point::new(-100., -75.), Point::new(100., 75.)),
        }
    }
}

/// A stored snapshot never changes, so estimate its owned bytes once.
struct HistoryFrame {
    document: Document,
    bytes: usize,
    operation: Option<&'static str>,
}

#[derive(Default)]
struct HistoryFrames {
    frames: VecDeque<HistoryFrame>,
    bytes: usize,
}
/// Calculation payloads that history snapshots share by `Arc`: each distinct
/// payload counts once while any snapshot holds it.
#[derive(Default)]
struct SharedPayloads {
    /// Holders and heap bytes by payload address.
    held: std::collections::HashMap<usize, (usize, usize)>,
    bytes: usize,
    /// Calculation lists and attachments each snapshot owns itself.
    containers: usize,
}
impl SharedPayloads {
    fn hold(&mut self, doc: &Document) {
        if !doc.science.is_empty() {
            self.containers += doc.science.container_bytes();
        }
        for (address, bytes) in doc.science.payloads() {
            let entry = self.held.entry(address).or_insert((0, bytes));
            if entry.0 == 0 {
                self.bytes += bytes;
            }
            entry.0 += 1;
        }
    }
    fn release(&mut self, doc: &Document) {
        if !doc.science.is_empty() {
            self.containers -= doc.science.container_bytes();
        }
        for (address, _) in doc.science.payloads() {
            if let std::collections::hash_map::Entry::Occupied(mut entry) = self.held.entry(address)
            {
                entry.get_mut().0 -= 1;
                if entry.get().0 == 0 {
                    self.bytes -= entry.remove().1;
                }
            }
        }
    }
}
impl HistoryFrames {
    fn push_back(
        &mut self,
        document: Document,
        operation: Option<&'static str>,
        shared: &mut SharedPayloads,
    ) {
        let bytes = frame_bytes(&document);
        shared.hold(&document);
        self.bytes += bytes;
        self.frames.push_back(HistoryFrame {
            document,
            bytes,
            operation,
        });
    }
    fn pop_back(&mut self, shared: &mut SharedPayloads) -> Option<HistoryFrame> {
        let frame = self.frames.pop_back()?;
        shared.release(&frame.document);
        self.bytes -= frame.bytes;
        Some(frame)
    }
    fn pop_front(&mut self, shared: &mut SharedPayloads) -> Option<HistoryFrame> {
        let frame = self.frames.pop_front()?;
        shared.release(&frame.document);
        self.bytes -= frame.bytes;
        Some(frame)
    }
    fn clear(&mut self, shared: &mut SharedPayloads) {
        for frame in self.frames.drain(..) {
            shared.release(&frame.document);
        }
        self.bytes = 0;
    }
    fn len(&self) -> usize {
        self.frames.len()
    }
    fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
    fn back(&self) -> Option<&Document> {
        self.frames.back().map(|frame| &frame.document)
    }
    fn iter(&self) -> impl DoubleEndedIterator<Item = &Document> + ExactSizeIterator + Clone {
        self.frames.iter().map(|frame| &frame.document)
    }
}

pub struct History {
    undo: HistoryFrames,
    redo: HistoryFrames,
    shared: SharedPayloads,
    limit: usize,
    /// Estimated bytes of all frames ([`frame_bytes`]) above which the oldest
    /// undo frames, then the furthest redo frames, are dropped, down to
    /// [`History::MIN_STEPS`].
    max_bytes: usize,
}
/// The editor keeps 100 undo frames, fewer on large drawings: about 128 MB of
/// frames, but always at least [`History::MIN_STEPS`].
impl Default for History {
    fn default() -> Self {
        Self {
            max_bytes: 128 << 20,
            ..Self::with_limit(100)
        }
    }
}
#[cfg(test)]
thread_local! {
    static FRAME_ESTIMATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Rough heap bytes of one history frame, from object counts. Pictures are
/// shared between frames, so their data is not counted.
fn frame_bytes(doc: &Document) -> usize {
    #[cfg(test)]
    FRAME_ESTIMATES.with(|count| count.set(count.get() + 1));
    use std::mem::{size_of, size_of_val as bytes};
    // Small strings and lists each object owns, such as an element symbol.
    const OWNED: usize = 16;
    let objects = doc.atoms.len()
        + doc.bonds.len()
        + doc.annotations.len()
        + doc.arrows.len()
        + doc.arrow_labels.len()
        + doc.molecule_names.len()
        + doc.property_captions.len()
        + doc.compound_numbers.len()
        + doc.graphics.len()
        + doc.groups.len()
        + doc.reactions.len()
        + doc.abbreviations.len();
    let text: usize = doc.annotations.iter().map(|a| a.text.len()).sum();
    let tlc: usize = doc
        .graphics
        .iter()
        .filter_map(|g| g.tlc.as_deref())
        .map(|t| {
            size_of::<crate::graphics::TlcPlate>()
                + bytes(&t.lanes[..])
                + t.lanes
                    .iter()
                    .map(|l| {
                        bytes(&l.spots[..])
                            + l.spots
                                .iter()
                                .filter_map(|s| s.label.as_ref())
                                .map(|l| {
                                    l.text.len()
                                        + l.format.style.family.len()
                                        + bytes(&l.format.spans[..])
                                        + l.format
                                            .spans
                                            .iter()
                                            .map(|s| s.style.family.len())
                                            .sum::<usize>()
                                })
                                .sum::<usize>()
                    })
                    .sum::<usize>()
        })
        .sum();
    let paths: usize = doc.graphics.iter().map(|g| bytes(&g.path[..])).sum();
    let mos: usize = doc
        .graphics
        .iter()
        .filter_map(|g| g.mo.as_deref())
        .map(|mo| {
            size_of::<crate::graphics::MoDiagram>()
                + mo.result.len()
                + bytes(mo.columns.as_slice())
                + mo.columns
                    .iter()
                    .map(|c| {
                        c.label.len()
                            + bytes(c.energies_ev.as_slice())
                            + bytes(c.occupations.as_slice())
                    })
                    .sum::<usize>()
                + bytes(mo.pictures.as_slice())
                + mo.pictures
                    .iter()
                    .map(|p| figure_bytes(&p.figure))
                    .sum::<usize>()
        })
        .sum();
    let energy_profiles: usize = doc
        .graphics
        .iter()
        .filter_map(|g| g.energy_profile.as_deref())
        .map(|p| size_of::<crate::graphics::EnergyProfile>() + p.heap_bytes())
        .sum();
    let ir: usize = doc
        .graphics
        .iter()
        .filter_map(|g| g.ir.as_deref())
        .map(|figure| {
            size_of::<crate::graphics::IrFigure>()
                + figure.name.len()
                + figure.method.len()
                + bytes(&figure.bands[..])
                + bytes(&figure.hidden_labels[..])
        })
        .sum();
    let tables: usize = doc
        .graphics
        .iter()
        .filter_map(|g| g.table.as_ref())
        .map(|table| {
            bytes(&table.cells[..])
                + table
                    .cells
                    .iter()
                    .map(|cell| bytes(&cell.members[..]) + bytes(&cell.borders[..]))
                    .sum::<usize>()
        })
        .sum();
    let nodes: usize = doc.arrows.iter().map(|a| bytes(&a.nodes[..])).sum();
    let models: usize = doc
        .models
        .iter()
        .map(|m| {
            bytes(&m.atoms[..])
                + bytes(&m.hydrogens[..])
                + bytes(&m.frame_atom_order[..])
                + bytes(&m.sites[..])
                + bytes(&m.linked_atoms[..])
                + m.fingerprint.as_ref().map_or(0, String::len)
                + m.generated.as_ref().map_or(0, |g| {
                    bytes(&g.elements[..])
                        + g.elements.iter().map(String::len).sum::<usize>()
                        + bytes(&g.bonds[..])
                        + bytes(&g.sources[..])
                })
                + m.panels.iter().map(|p| p.caption.len()).sum::<usize>()
                + m.figures().map(figure_bytes).sum::<usize>()
        })
        .sum();
    size_of::<Document>()
        + bytes(&doc.atoms[..])
        + bytes(&doc.bonds[..])
        + bytes(&doc.annotations[..])
        + bytes(&doc.arrows[..])
        + bytes(&doc.arrow_labels[..])
        + bytes(&doc.molecule_names[..])
        + bytes(&doc.property_captions[..])
        + bytes(&doc.compound_numbers[..])
        + doc
            .compound_numbers
            .iter()
            .map(|n| bytes(&n.atoms[..]) + n.text.len())
            .sum::<usize>()
        + bytes(&doc.graphics[..])
        + bytes(&doc.groups[..])
        + bytes(&doc.reactions[..])
        + bytes(&doc.abbreviations[..])
        + bytes(&doc.models[..])
        + objects * OWNED
        + text
        + paths
        + ir
        + mos
        + energy_profiles
        + tables
        + tlc
        + nodes
        + models
        + doc.science.container_bytes()
}

fn figure_bytes(figure: &crate::models3d::surface::Figure) -> usize {
    figure.orbital.result.len()
        + figure
            .snapshot
            .as_ref()
            .map_or(0, |s| s.view.len() + s.shapes.len())
}
impl History {
    /// Undo steps kept however large the drawing.
    pub const MIN_STEPS: usize = 20;
    /// An empty history that keeps at most `limit` undo frames (at least one),
    /// whatever their size.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo: HistoryFrames::default(),
            redo: HistoryFrames::default(),
            shared: SharedPayloads::default(),
            limit: limit.max(1),
            max_bytes: usize::MAX,
        }
    }
    pub fn limit(&self) -> usize {
        self.limit
    }
    /// Undo plus redo frames.
    pub fn frames(&self) -> usize {
        self.undo.len() + self.redo.len()
    }
    /// The drawing the next undo (or, with `redo`, the next redo) restores.
    pub fn peek(&self, redo: bool) -> Option<&Document> {
        if redo {
            self.redo.back()
        } else {
            self.undo.back()
        }
    }
    /// The name of the next operation to undo or redo, when recorded.
    pub fn operation(&self, redo: bool) -> Option<&'static str> {
        let frames = if redo { &self.redo } else { &self.undo };
        frames.frames.back()?.operation
    }
    /// Name the most recently committed edit. Call only after recording a
    /// new frame, so an unchanged or rejected edit cannot rename an older one.
    pub fn set_last_operation(&mut self, operation: &'static str) {
        if let Some(frame) = self.undo.frames.back_mut() {
            frame.operation = Some(operation);
        }
    }
    /// Undo frames, oldest first; the last is the next undo.
    pub fn undo_frames(
        &self,
    ) -> impl DoubleEndedIterator<Item = &Document> + ExactSizeIterator + Clone {
        self.undo.iter()
    }
    /// Redo frames, oldest first; the last is the next redo.
    pub fn redo_frames(
        &self,
    ) -> impl DoubleEndedIterator<Item = &Document> + ExactSizeIterator + Clone {
        self.redo.iter()
    }
    pub fn commit(&mut self, before: Document, after: &Document) -> bool {
        self.commit_continuing(before, after, false)
    }
    /// A continuous gesture keeps its first undo snapshot while updating the drawing live.
    pub fn commit_continuing(
        &mut self,
        before: Document,
        after: &Document,
        continuing: bool,
    ) -> bool {
        if before == *after {
            return false;
        }
        if !continuing || self.undo.is_empty() {
            self.undo.push_back(before, None, &mut self.shared);
        }
        self.redo.clear(&mut self.shared);
        if self.undo.len() > self.limit {
            let _ = self.undo.pop_front(&mut self.shared);
        }
        self.cap();
        self.fit_science(after);
        true
    }
    /// Keeps this history within its own byte limit.
    fn cap(&mut self) {
        if self.max_bytes != usize::MAX {
            let over = self.bytes().saturating_sub(self.max_bytes);
            self.release(over, Self::MIN_STEPS);
        }
    }
    /// Estimated bytes of the undo and redo frames, as the byte limit counts
    /// them: each frame's own bytes, plus every calculation payload the
    /// frames share counted once.
    pub fn bytes(&self) -> usize {
        self.undo.bytes + self.redo.bytes + self.shared.bytes
    }
    /// Drops frames until at least `bytes` estimated bytes are released or
    /// `keep` frames remain: the oldest undo steps first, then the redo steps
    /// furthest ahead. Returns the bytes released.
    pub fn release(&mut self, bytes: usize, keep: usize) -> usize {
        let start = self.bytes();
        while start - self.bytes() < bytes && self.frames() > keep {
            let _ = self
                .undo
                .pop_front(&mut self.shared)
                .or_else(|| self.redo.pop_front(&mut self.shared));
        }
        start - self.bytes()
    }
    /// Calculation heap bytes of `live` and every snapshot together, each
    /// payload once.
    pub fn science_bytes(&self, live: &Document) -> usize {
        self.shared.bytes
            + self.shared.containers
            + if live.science.is_empty() {
                0
            } else {
                live.science.container_bytes()
            }
            + live
                .science
                .payloads()
                .filter(|(address, _)| !self.shared.held.contains_key(address))
                .map(|(_, bytes)| bytes)
                .sum::<usize>()
    }
    /// Keep calculation data of `live` and its history within
    /// [`crate::science::MAX_SCIENCE_BYTES`] after a result is attached:
    /// the oldest steps go first, below [`History::MIN_STEPS`] if needed.
    /// False when `live` alone exceeds it.
    pub fn fit_science(&mut self, live: &Document) -> bool {
        while self.science_bytes(live) > crate::science::MAX_SCIENCE_BYTES && self.frames() > 0 {
            let _ = self
                .undo
                .pop_front(&mut self.shared)
                .or_else(|| self.redo.pop_front(&mut self.shared));
        }
        self.science_bytes(live) <= crate::science::MAX_SCIENCE_BYTES
    }
    pub fn undo(&mut self, doc: &mut Document) -> bool {
        if let Some(prev) = self.undo.pop_back(&mut self.shared) {
            self.redo.push_back(
                std::mem::replace(doc, prev.document),
                prev.operation,
                &mut self.shared,
            );
            self.cap();
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, doc: &mut Document) -> bool {
        if let Some(next) = self.redo.pop_back(&mut self.shared) {
            self.undo.push_back(
                std::mem::replace(doc, next.document),
                next.operation,
                &mut self.shared,
            );
            self.cap();
            true
        } else {
            false
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod turned_text_tests;

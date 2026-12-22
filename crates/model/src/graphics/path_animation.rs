//! A placed reaction-path animation: one IRC frame as a 3D model in the
//! object's own frame, turned independently of the drawing. The app plays the
//! path through [`frame_primitives`]; the scene, print, PDF and copy draw the
//! still frame stored here.
use super::{EnergyProfileGeometry, Graphic, GraphicKind, OrbitalPathLink};
use crate::document::{Document, Point};
use crate::models3d::surface::Figure;
use crate::models3d::{self, Background, Display, ForceField, Model3d, Placed, Style};
use crate::scene::Primitive;
use reshiki_qcdata::{Frame, IrcEndpoint, walsh::WalshDiagram};
use serde::{Deserialize, Serialize};

/// The frame print, PDF and copy show, so a figure never catches a random one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StillFrame {
    #[default]
    Ts,
    Reactant,
    Product,
    /// A chosen frame index.
    Frame(usize),
}

/// The orbital shown on every frame: a canonical character track or a ranked
/// localized orbital of the path's orbital diagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathOrbital {
    Canonical(usize),
    Localized(usize),
}

/// One orbital cell inside a synced multi-orbital reaction-path animation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathOrbitalPanel {
    pub orbital: PathOrbital,
    /// Caption shown under this cell when [`PathAnimation::show_labels`] is true.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The still frame's orbital surface, drawn once its mesh is built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Figure>,
}

/// Every frame's atoms, kept with the object so it plays from any save,
/// light or full, without its calculation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathFrames {
    pub numbers: Vec<u8>,
    pub charge: i32,
    pub multiplicity: u32,
    /// Positions in Å, frame after frame and atom after atom, as
    /// little-endian `f32` in base64: about 9 kB for a 41-frame Claisen path.
    /// Shared, so undo snapshots of the drawing do not copy them.
    #[serde(with = "packed")]
    pub positions: std::sync::Arc<[f32]>,
    /// Arc length (amu½·bohr) and ΔE (kcal/mol) of each frame for the
    /// readout; empty when the path had no reactant reference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<[f32; 2]>,
}

mod packed {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(values: &Arc<[f32]>, serializer: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        reshiki_qcdata::compact::worker::Base64(&bytes).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<[f32]>, D::Error> {
        let text = String::deserialize(deserializer)?;
        // Damaged positions read as none: the drawing still opens and the
        // object keeps its still frame. Four base64 characters hold three
        // bytes, so a longer path is left before decoding.
        if text.len() / 4 * 3 > super::PathFrames::MAX_VALUES * 4 {
            return Ok(Arc::from([]));
        }
        let bytes = if let Some(raw) =
            reshiki_qcdata::compact::worker::opened_bytes(&text, super::PathFrames::MAX_VALUES * 4)
        {
            raw
        } else if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(text) {
            decoded
        } else {
            return Ok(Arc::from([]));
        };
        match bytes.as_chunks::<4>() {
            (values, []) => Ok(values.iter().map(|v| f32::from_le_bytes(*v)).collect()),
            _ => Ok(Arc::from([])),
        }
    }
}

/// Why a path is not kept as an animation.
pub const TOO_LARGE: &str = "The path is too long to keep as an animation";

impl PathFrames {
    /// Coordinates kept at most (12 MB): 1,000 frames of 1,000 atoms.
    pub const MAX_VALUES: usize = 3_000_000;

    /// A stable digest of the atoms and every frame's coordinates, so the
    /// object can tell whether its path result still has these frames.
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(&self.numbers);
        hash.update(self.charge.to_le_bytes());
        hash.update(self.multiplicity.to_le_bytes());
        for v in self.positions.iter() {
            hash.update(v.to_le_bytes());
        }
        hash.finalize()
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.positions.len() / (self.numbers.len() * 3).max(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Frame `index` with its atoms, charge and multiplicity.
    pub fn frame(&self, index: usize) -> Option<Frame> {
        let width = self.numbers.len() * 3;
        let positions = self.positions.get(index * width..(index + 1) * width)?;
        Some(Frame {
            numbers: self.numbers.clone(),
            positions_angstrom: positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p.map(f64::from))
                .collect(),
            isotopes: vec![],
            masses_amu: vec![],
            charge: self.charge,
            multiplicity: self.multiplicity,
            drawing_atoms: vec![],
        })
    }

    fn validate(&self) -> Result<(), String> {
        let atoms = self.numbers.len();
        let frames = self.len();
        if self.positions.len() > Self::MAX_VALUES {
            return Err(TOO_LARGE.into());
        }
        let valid = atoms > 0
            && atoms <= 4096
            && (1..=PathAnimation::MAX_FRAMES).contains(&frames)
            && self.positions.len() == frames * atoms * 3
            && self.numbers.iter().all(|z| (1..=118).contains(z))
            && self
                .positions
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
            && (self.samples.is_empty() || self.samples.len() == frames)
            && self.samples.iter().flatten().all(|v| v.is_finite());
        if valid {
            Ok(())
        } else {
            Err("Invalid path animation frames".into())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathAnimation {
    /// The reaction-path result and its attachment, as a placed orbital diagram links them.
    pub link: OrbitalPathLink,
    pub path: PathFrames,
    /// [`PathFrames::fingerprint`] of the frames as placed from the result.
    /// Drafts without it are trusted and fingerprinted when read.
    #[serde(default)]
    pub source: String,
    /// The transition state's frame.
    pub ts: usize,
    /// What the first and last frames reached; an `Other` end shows as "End".
    pub ends: [IrcEndpoint; 2],
    /// The widest frame's reach (Å): every frame is drawn at one scale.
    pub reach: f32,
    #[serde(default)]
    pub still: StillFrame,
    /// The still frame's geometry and bonds, so print and export need no calculation.
    pub still_geometry: EnergyProfileGeometry,
    /// The object's own view rotation as a unit quaternion `[w, x, y, z]`.
    pub rotation: [f32; 4],
    #[serde(default)]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orbital: Option<PathOrbital>,
    /// Caption shown for a single-orbital view when [`Self::show_labels`] is true.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub orbital_label: String,
    /// The still frame's orbital surface, drawn once its mesh is built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Figure>,
    /// Synced multi-orbital cells inside this object's frame. When non-empty,
    /// the object draws a grid of panels sharing `rotation`, `style` and
    /// playback frame (optionally prefixed with the bare structure when
    /// [`Self::include_structure`] is true).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<PathOrbitalPanel>,
    /// When [`Self::panels`] is non-empty, include a bare structure cell first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_structure: bool,
    /// Whether orbital / panel captions are shown on canvas, print and export.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub show_labels: bool,
    /// A soft card behind the model.
    #[serde(default = "card")]
    pub card: bool,
    /// Turn about the vertical axis while playing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turn: bool,
    /// Its kept frames were damaged and dropped when the drawing was read:
    /// only the still frame remains, as a picture that does not play.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still_only: bool,
    /// Made still-only by this read, for the one warning that reports it.
    #[serde(skip)]
    pub repaired: bool,
}

fn card() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

impl StillFrame {
    pub fn label(self) -> String {
        match self {
            Self::Ts => "TS‡".into(),
            Self::Reactant => "Reactant".into(),
            Self::Product => "Product".into(),
            Self::Frame(i) => format!("Frame {}", i + 1),
        }
    }
}

impl std::fmt::Display for StillFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

impl PathAnimation {
    /// Frames kept at most; an IRC is far shorter.
    pub const MAX_FRAMES: usize = 10_000;
    /// Maximum synced orbital panels in one object.
    pub const MAX_PANELS: usize = 16;

    /// A scene rendered directly from frames supplied by the caller. It
    /// needs neither a link to a saved calculation nor a second trajectory.
    pub fn for_rendering(
        still_geometry: EnergyProfileGeometry,
        ts: usize,
        ends: [IrcEndpoint; 2],
        reach: f32,
        surface: Option<Figure>,
    ) -> Self {
        Self {
            link: OrbitalPathLink {
                result: String::new(),
                attachment: 0,
            },
            path: PathFrames {
                numbers: vec![],
                charge: 0,
                multiplicity: 1,
                positions: std::sync::Arc::from([]),
                samples: vec![],
            },
            source: String::new(),
            ts,
            ends,
            reach,
            still: StillFrame::Ts,
            still_geometry,
            rotation: [1., 0., 0., 0.],
            style: Style::default(),
            orbital: None,
            orbital_label: String::new(),
            surface,
            panels: vec![],
            include_structure: false,
            show_labels: true,
            card: false,
            turn: false,
            still_only: false,
            repaired: false,
        }
    }

    pub fn frames(&self) -> usize {
        self.path.len()
    }

    /// Whether this object renders a synced multi-orbital panel grid.
    pub fn is_multi_orbital(&self) -> bool {
        !self.panels.is_empty()
    }

    /// Number of rendered 3D cells (1 for single structure/MO; panels + optional structure for multi-MO).
    pub fn cell_count(&self) -> usize {
        if self.panels.is_empty() {
            1
        } else {
            self.panels.len() + usize::from(self.include_structure)
        }
    }

    /// Every orbital this object currently displays (panel orbitals when multi-MO, else its single orbital).
    pub fn all_orbitals(&self) -> Vec<PathOrbital> {
        if !self.panels.is_empty() {
            self.panels.iter().map(|p| p.orbital).collect()
        } else {
            self.orbital.into_iter().collect()
        }
    }

    /// The first and last frames with what each reached, as the orbital
    /// diagram classifies them.
    pub fn end_frames(&self) -> [(usize, IrcEndpoint); 2] {
        [
            (0, self.ends[0]),
            (self.frames().saturating_sub(1), self.ends[1]),
        ]
    }

    /// The end that reached `kind`, if one did.
    fn end(&self, kind: IrcEndpoint) -> Option<usize> {
        self.end_frames()
            .into_iter()
            .find_map(|(frame, reached)| (reached == kind).then_some(frame))
    }

    /// The still frames this path offers: TS‡, and Reactant and Product when
    /// an end reached them.
    pub fn named_stills(&self) -> Vec<StillFrame> {
        let mut stills = vec![StillFrame::Ts];
        for (still, kind) in [
            (StillFrame::Reactant, IrcEndpoint::Reactant),
            (StillFrame::Product, IrcEndpoint::Product),
        ] {
            if self.end(kind).is_some() {
                stills.push(still);
            }
        }
        stills
    }

    /// The frame index of `still`, or `None` for an end the path lacks.
    pub fn index(&self, still: StillFrame) -> Option<usize> {
        match still {
            StillFrame::Ts => Some(self.ts),
            StillFrame::Reactant => self.end(IrcEndpoint::Reactant),
            StillFrame::Product => self.end(IrcEndpoint::Product),
            StillFrame::Frame(i) => (i < self.frames()).then_some(i),
        }
    }

    pub fn still_index(&self) -> usize {
        self.index(self.still).unwrap_or(self.ts)
    }

    /// "R", "P" or "End" for an end of the path.
    pub fn end_label(reached: IrcEndpoint) -> &'static str {
        match reached {
            IrcEndpoint::Reactant => "R",
            IrcEndpoint::Product => "P",
            IrcEndpoint::Other => "End",
        }
    }

    /// "TS‡", "R", "P", "End" or "Frame 12" for one of the path's frames.
    pub fn frame_name(&self, frame: usize) -> String {
        if frame == self.ts {
            return "TS‡".into();
        }
        self.end_frames()
            .into_iter()
            .find(|(end, _)| *end == frame)
            .map_or_else(
                || format!("Frame {}", frame + 1),
                |(_, reached)| Self::end_label(reached).into(),
            )
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let invalid = |what: &str| Err(format!("Invalid path animation: {what}"));
        if self.link.result.is_empty() || self.link.result.len() > 64 {
            return invalid("result key");
        }
        if !self.still_only {
            self.frames_valid()?;
        }
        if !self.reach.is_finite() || self.reach <= 0. || self.reach > 1e5 {
            return invalid("reach");
        }
        let norm = self.rotation.iter().map(|v| v * v).sum::<f32>();
        if !norm.is_finite() || (norm - 1.).abs() > 1e-3 {
            return invalid("rotation");
        }
        if self.panels.len() > Self::MAX_PANELS {
            return invalid("panels");
        }
        self.still_geometry.validate()
    }

    /// The kept frames are whole, hold the still frame, and are the ones placed.
    fn frames_valid(&self) -> Result<(), String> {
        let invalid = |what: &str| Err(format!("Invalid path animation: {what}"));
        self.path.validate()?;
        if self.ts >= self.frames() {
            return invalid("frames");
        }
        if self.index(self.still).is_none()
            || self.still_geometry.frame.numbers != self.path.numbers
        {
            return invalid("still frame");
        }
        // The still is one of the kept frames, and the kept frames are the
        // ones placed: a copy edited apart from either does not open.
        if self.path.frame(self.still_index()).is_none_or(|kept| {
            kept.positions_angstrom != self.still_geometry.frame.positions_angstrom
        }) {
            return Err("The path animation's still frame does not match its saved frames".into());
        }
        if self.source != self.path.fingerprint() {
            return Err("The path animation's frames do not match their record".into());
        }
        Ok(())
    }

    /// Keep only the still frame: the object stays a picture that does not
    /// play. Its still index stays; with no frames it offers no orbital.
    fn keep_still(&mut self) {
        let frame = &self.still_geometry.frame;
        self.path = PathFrames {
            numbers: frame.numbers.clone(),
            charge: frame.charge,
            multiplicity: frame.multiplicity,
            positions: std::sync::Arc::from([]),
            samples: vec![],
        };
        self.source = String::new();
        self.orbital = None;
        self.orbital_label.clear();
        self.surface = None;
        self.panels.clear();
        self.include_structure = false;
        self.still_only = true;
        self.repaired = true;
    }
}

/// Animations in a drawing being read whose kept frames are damaged, too
/// long or not the ones placed keep their still frame and stop playing, so
/// the drawing still opens. Returns how many were kept as still pictures.
pub fn repair(doc: &mut Document) -> usize {
    let mut kept = 0;
    for animation in doc
        .graphics
        .iter_mut()
        .filter_map(|g| g.path_animation.as_deref_mut())
    {
        // A still picture has no frames to show an orbital on, however it was saved.
        if animation.still_only {
            animation.orbital = None;
            animation.orbital_label.clear();
            animation.surface = None;
            animation.panels.clear();
            animation.include_structure = false;
            continue;
        }
        if animation.source.is_empty() && !animation.path.is_empty() {
            animation.source = animation.path.fingerprint();
        }
        if animation.frames_valid().is_err() {
            animation.keep_still();
            kept += 1;
        }
    }
    kept
}

/// The open warning for animations [`repair`] kept as still pictures.
pub fn repaired_warning(doc: &Document) -> Option<String> {
    let count = doc
        .graphics
        .iter()
        .filter_map(|g| g.path_animation.as_deref())
        .filter(|a| a.repaired)
        .count();
    match count {
        0 => None,
        1 => Some("1 reaction animation had damaged frames and was kept as a still picture".into()),
        n => Some(format!(
            "{n} reaction animations had damaged frames and were kept as still pictures"
        )),
    }
}

impl Graphic {
    /// A path animation of `width × height` drawing units centred on `center`.
    pub fn path_animation(
        id: u64,
        center: Point,
        width: f32,
        height: f32,
        animation: PathAnimation,
    ) -> Self {
        let origin = center.offset(-width / 2., -height / 2.);
        let mut g = Self::dragged(
            id,
            GraphicKind::PathAnimation,
            origin,
            origin.offset(width, height),
            Default::default(),
            Default::default(),
            false,
        );
        g.origin = origin;
        g.axis_x = Point::new(width, 0.);
        g.axis_y = Point::new(0., height);
        g.path_animation = Some(Box::new(animation));
        g
    }

    /// The path result a placed orbital diagram or path animation links to.
    pub fn path_link(&self) -> Option<&OrbitalPathLink> {
        self.orbital_path
            .as_deref()
            .or_else(|| self.path_animation.as_deref().map(|a| &a.link))
    }

    pub fn path_link_mut(&mut self) -> Option<&mut OrbitalPathLink> {
        match (&mut self.orbital_path, &mut self.path_animation) {
            (Some(link), _) => Some(link),
            (None, Some(animation)) => Some(&mut animation.link),
            (None, None) => None,
        }
    }

    /// The axis-aligned box the frame covers.
    pub fn frame_box(&self) -> (Point, Point) {
        let corners = self.frame_corners();
        corners
            .iter()
            .skip(1)
            .fold((corners[0], corners[0]), |(lo, hi), p| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            })
    }
}

/// The scene's still picture of a path animation. While the app draws a
/// playing frame in its place, an empty [`live_slot`] marks where it paints,
/// so the live frame keeps the object's place among the others.
pub(crate) fn still_primitives(g: &Graphic, source: &Document, hidden: bool) -> Vec<Primitive> {
    match g.path_animation.as_deref() {
        Some(_) if hidden => vec![live_slot(g)],
        Some(animation) if animation.is_multi_orbital() && !animation.still_only => {
            let surfaces: Vec<Option<Figure>> =
                animation.panels.iter().map(|p| p.surface.clone()).collect();
            frame_primitives_multi(
                g,
                animation,
                &animation.still_geometry,
                animation.rotation,
                &surfaces,
                false,
                source,
            )
        }
        Some(animation) => frame_primitives(
            g,
            animation,
            &animation.still_geometry,
            animation.rotation,
            // A still picture draws no orbital.
            animation.surface.as_ref().filter(|_| !animation.still_only),
            false,
            source,
        ),
        None => vec![],
    }
}

/// Whether `primitive` is `g`'s [`live_slot`].
pub fn is_live_slot(primitive: &Primitive, g: &Graphic) -> bool {
    matches!(primitive, Primitive::Clip { corners, primitives }
        if primitives.is_empty() && *corners == g.frame_corners())
}

/// The empty clip that stands for a hidden path animation in the scene.
pub fn live_slot(g: &Graphic) -> Primitive {
    Primitive::Clip {
        corners: g.frame_corners(),
        primitives: vec![],
    }
}

/// The orbital sample of `diagram` nearest `coordinate` along its path,
/// among the samples `usable` admits: the sample a frame at that coordinate
/// shows. The first of equally near samples wins.
pub fn nearest_sample(
    diagram: &WalshDiagram,
    coordinate: f64,
    usable: impl Fn(usize) -> bool,
) -> Option<usize> {
    diagram
        .frames
        .iter()
        .enumerate()
        .filter(|(k, _)| usable(*k))
        .min_by(|(_, a), (_, b)| {
            (a.coordinate - coordinate)
                .abs()
                .total_cmp(&(b.coordinate - coordinate).abs())
        })
        .map(|(k, _)| k)
}

/// The order a path's `samples` are meshed in: the shown one, the first,
/// the saddle's (`ts`) and the last, then outward from the shown one.
pub fn build_order(samples: usize, ts: usize, current: usize) -> Vec<usize> {
    let mut order = vec![current, 0, ts, samples.saturating_sub(1)];
    let mut rest: Vec<_> = (0..samples).collect();
    rest.sort_by_key(|&k| k.abs_diff(current));
    order.extend(rest);
    let mut seen = std::collections::HashSet::new();
    order.retain(|&k| k < samples && seen.insert(k));
    order
}

/// A scratch drawing holding one frame's atoms and bonds, and its model.
pub fn scratch(geometry: &EnergyProfileGeometry, source: &Document) -> Option<(Document, Model3d)> {
    let mut doc = Document {
        canvas_theme: source.canvas_theme,
        color_theme: source.color_theme,
        custom_theme: source.custom_theme.clone(),
        drawing_style: source.drawing_style.clone(),
        ..Document::default()
    };
    let atoms = geometry
        .frame
        .numbers
        .iter()
        .zip(&geometry.frame.positions_angstrom)
        .map(|(&z, p)| {
            let xyz = p.map(|v| v as f32);
            let symbol = crate::editing::ELEMENTS.get(usize::from(z).checked_sub(1)?)?;
            Some(Placed {
                id: doc.add_atom(symbol, Point::new(xyz[0] * 30., -xyz[1] * 30.)),
                xyz,
            })
        })
        .collect::<Option<Vec<_>>>()
        .filter(|atoms| !atoms.is_empty())?;
    for &[a, b] in &geometry.bonds {
        if let (Some(a), Some(b)) = (atoms.get(a), atoms.get(b)) {
            doc.add_bond(a.id, b.id, 1, "plain");
        }
    }
    let mut model = Model3d::new(&doc, atoms, vec![], ForceField::Mmff94s);
    model.display = Display::ThreeD;
    model.perspective = 0.;
    Some((doc, model))
}

/// What [`frame_view`] keeps between draws of one path or vibration: the
/// scratch drawing and model of the last frame drawn, whose atoms a frame
/// with the same atoms, bonds and look only moves, and the still frame's
/// [`style_growth`] in one style.
#[derive(Default)]
pub struct Scratch {
    made: Option<Made>,
    growth: Option<(Style, f32)>,
}

/// A scratch drawing, the atoms and bonds it was made for, and its model's
/// size and offset as made, which each draw measures from.
struct Made {
    numbers: Vec<u8>,
    bonds: Vec<[usize; 2]>,
    doc: Document,
    size: f32,
    offset: Point,
}

impl Scratch {
    /// The scratch drawing for `geometry`, its model last: made again only
    /// for other atoms, bonds or look.
    fn frame(
        &mut self,
        geometry: &EnergyProfileGeometry,
        source: &Document,
    ) -> Option<&mut Document> {
        let same = self.made.as_ref().is_some_and(
            |Made {
                 numbers,
                 bonds,
                 doc,
                 ..
             }| {
                *numbers == geometry.frame.numbers
                    && *bonds == geometry.bonds
                    && doc.canvas_theme == source.canvas_theme
                    && doc.color_theme == source.color_theme
                    && doc.custom_theme == source.custom_theme
                    && doc.drawing_style == source.drawing_style
            },
        );
        if !same {
            let (mut doc, model) = scratch(geometry, source)?;
            let (size, offset) = (model.size, model.offset);
            doc.models.push(model);
            self.made = Some(Made {
                numbers: geometry.frame.numbers.clone(),
                bonds: geometry.bonds.clone(),
                doc,
                size,
                offset,
            });
        }
        let Made {
            doc, size, offset, ..
        } = self.made.as_mut()?;
        let model = doc.models.last_mut()?;
        (model.size, model.offset) = (*size, *offset);
        model
            .set_frame_positions(&geometry.frame.positions_angstrom)
            .then_some(doc)
    }

    /// [`style_growth`], measured once per style while no orbital sets it.
    fn growth(&mut self, animation: &PathAnimation) -> f32 {
        if animation.surface.is_some() {
            return style_growth(animation);
        }
        match self.growth {
            Some((style, growth)) if style == animation.style => growth,
            _ => {
                let growth = style_growth(animation);
                self.growth = Some((animation.style, growth));
                growth
            }
        }
    }
}

/// The same frame's atoms and bonds as solids for an animated 3D file.
pub fn frame_solids(
    geometry: &EnergyProfileGeometry,
    source: &Document,
    style: Style,
    rotation: [f32; 4],
) -> Result<models3d::export_geometry::Geometry, String> {
    let (doc, mut model) = scratch(geometry, source).ok_or("Invalid reaction-path frame")?;
    model.style = style;
    model.rotation = rotation;
    models3d::export_geometry::geometry(&doc, &model)
}

/// The reach (Å) one frame is drawn at in `style`, without an orbital.
/// The widest frame's sets [`PathAnimation::reach`].
pub fn frame_reach(geometry: &EnergyProfileGeometry, style: Style) -> Option<f32> {
    let (doc, mut model) = scratch(geometry, &Document::default())?;
    model.style = style;
    models3d::view_reach(&doc, &model)
}

/// How much wider the still frame draws in the object's style and with its
/// stored orbital than as ball-and-stick, which [`PathAnimation::reach`]
/// measures. Every frame has the same atoms, so this grows the shared reach
/// for all. An orbital handed in for one frame never changes the scale.
pub fn style_growth(animation: &PathAnimation) -> f32 {
    let still = &animation.still_geometry;
    let Some(plain) = frame_reach(still, Style::default()) else {
        return 1.;
    };
    let Some((doc, mut model)) = scratch(still, &Document::default()) else {
        return 1.;
    };
    model.style = animation.style;
    let mut growth = models3d::view_reach(&doc, &model).map_or(1., |full| (full / plain).max(1.));
    let surfaces = animation
        .surface
        .iter()
        .chain(animation.panels.iter().filter_map(|p| p.surface.as_ref()));
    for surface in surfaces {
        model.surface = Some(surface.clone());
        if let Some(full) = models3d::view_reach(&doc, &model) {
            growth = growth.max(full / plain);
        }
    }
    growth
}

/// Grid layout for `count` synced cells inside `(lo, hi)`. Short selections
/// stay side by side; 4+ use a balanced square grid with a centered final row.
pub fn panel_grid(count: usize) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    let columns = if count <= 3 {
        count
    } else {
        (count as f32).sqrt().ceil() as usize
    };
    let rows = count.div_ceil(columns);
    (columns, rows)
}

fn label_rgb(g: &Graphic, source: &Document) -> [u8; 3] {
    let color = source
        .graphics
        .iter()
        .find(|raw| raw.id == g.id)
        .map_or(g.style.stroke, |raw| raw.style.stroke);
    if color == crate::palette::Color::Ink {
        // Canonical light-canvas ink; every renderer converts Primitive::Text
        // once for dark canvases ([24; 3] -> [231; 3]).
        [24, 24, 24]
    } else {
        crate::palette::Palette::of(source).canonical(color)
    }
}

fn caption_primitive(
    label: &str,
    center_x: f32,
    baseline_top: f32,
    max_width: f32,
    base_size: f32,
    color: [u8; 3],
) -> Option<Primitive> {
    let label = label.trim();
    if label.is_empty() || max_width <= 4. {
        return None;
    }
    let style = crate::typography::TextStyle::default();
    let natural = crate::style::styled_text_width(label, base_size, &style);
    let size = if natural > max_width && natural > 0. {
        (base_size * (max_width / natural)).clamp(6.5, base_size)
    } else {
        base_size
    };
    let width = crate::style::styled_text_width(label, size, &style);
    Some(Primitive::Text {
        position: Point::new(center_x - width / 2., baseline_top),
        text: label.to_owned(),
        size,
        color,
        style,
    })
}

/// One path frame drawn with synced multi-orbital panels when
/// [`PathAnimation::is_multi_orbital`] is true, or as a single view otherwise.
/// `panel_surfaces` aligns 1:1 with `animation.panels` (or holds a single
/// optional surface when `panels` is empty).
#[allow(clippy::too_many_arguments)]
pub fn frame_primitives_multi(
    g: &Graphic,
    animation: &PathAnimation,
    geometry: &EnergyProfileGeometry,
    rotation: [f32; 4],
    panel_surfaces: &[Option<Figure>],
    moving: bool,
    source: &Document,
) -> Vec<Primitive> {
    if !animation.is_multi_orbital() {
        let surface = panel_surfaces.first().and_then(|s| s.as_ref()).or_else(|| {
            animation
                .surface
                .as_ref()
                .filter(|_| panel_surfaces.is_empty())
        });
        return frame_primitives(g, animation, geometry, rotation, surface, moving, source);
    }
    let (lo, hi) = g.frame_box();
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    if width <= 1. || height <= 1. {
        return vec![];
    }
    let mut cells: Vec<(Option<&Figure>, &str)> =
        Vec::with_capacity(animation.panels.len() + usize::from(animation.include_structure));
    if animation.include_structure {
        cells.push((None, "Structure"));
    }
    for (i, panel) in animation.panels.iter().enumerate() {
        let surface = panel_surfaces
            .get(i)
            .and_then(|s| s.as_ref())
            .or_else(|| panel.surface.as_ref().filter(|_| panel_surfaces.is_empty()));
        cells.push((surface, panel.label.as_str()));
    }
    let count = cells.len();
    if count == 0 {
        return vec![];
    }
    let (columns, rows) = panel_grid(count);
    let pad = (width.min(height) * 0.04).clamp(4., 12.);
    let gap = (width.min(height) * 0.03).clamp(3., 10.);
    let inner_w = (width - 2. * pad - gap * (columns - 1) as f32).max(1.);
    let inner_h = (height - 2. * pad - gap * (rows - 1) as f32).max(1.);
    let cell_w = inner_w / columns as f32;
    let cell_h = inner_h / rows as f32;
    let label_h = if animation.show_labels {
        (cell_h * 0.16).clamp(11., 20.)
    } else {
        0.
    };
    let model_h = (cell_h - label_h).max(1.);
    let fit = 0.92 * cell_w.min(model_h) / 0.88;
    let mut growth = style_growth(animation);
    // Account for live surfaces passed in when still surfaces weren't cached yet.
    if let Some(plain) = frame_reach(&animation.still_geometry, Style::default())
        && let Some((doc, mut probe)) = scratch(&animation.still_geometry, &Document::default())
    {
        probe.style = animation.style;
        for (surface, _) in &cells {
            if let Some(surface) = surface {
                probe.surface = Some((*surface).clone());
                if let Some(full) = models3d::view_reach(&doc, &probe) {
                    growth = growth.max(full / plain);
                }
            }
        }
    }
    let mut kept = Scratch::default();
    let corner = (width.min(height) * 0.04).min(10.);
    let mut out = vec![];
    let mut card_emitted = false;
    for (index, (surface, label)) in cells.into_iter().enumerate() {
        let row = index / columns;
        let col = index % columns;
        let in_row = columns.min(count - row * columns);
        let row_w = in_row as f32 * cell_w + (in_row - 1) as f32 * gap;
        let cell_left = lo.x + (width - row_w) / 2. + col as f32 * (cell_w + gap);
        let cell_top = lo.y + pad + row as f32 * (cell_h + gap);
        let center = Point::new(cell_left + cell_w / 2., cell_top + model_h / 2.);
        let Some(doc) = kept.frame(geometry, source) else {
            continue;
        };
        let Some(mut model) = doc.models.pop() else {
            continue;
        };
        model.rotation = rotation;
        model.style = animation.style;
        model.surface = surface.cloned();
        model.turning = moving;
        model.background = if animation.card {
            Background::Card
        } else {
            Background::None
        };
        let placed = models3d::view_reach(doc, &model).and_then(|reach| {
            model.size = fit * reach / (animation.reach * growth);
            models3d::frame_origin(doc, &model)
        });
        if let Some(origin) = placed {
            model.offset = Point::new(center.x - origin.x, center.y - origin.y);
        }
        doc.models.push(model);
        if placed.is_none() {
            continue;
        }
        for mut primitive in models3d::primitives(doc) {
            if let Primitive::Card {
                lo: card_lo,
                hi: card_hi,
                radius,
                outline,
                ..
            } = &mut primitive
            {
                if card_emitted {
                    continue;
                }
                let inset = outline.width / 2.;
                *card_lo = lo.offset(inset, inset);
                *card_hi = hi.offset(-inset, -inset);
                *radius = corner;
                card_emitted = true;
            }
            out.push(primitive);
        }
        if animation.show_labels {
            let font_size = (label_h * 0.62).clamp(7.5, 13.);
            let baseline_top = cell_top + model_h + (label_h - font_size) * 0.35;
            if let Some(caption) = caption_primitive(
                label,
                center.x,
                baseline_top,
                (cell_w - 6.).max(4.),
                font_size,
                label_rgb(g, source),
            ) {
                out.push(caption);
            }
        }
    }
    out
}

/// One path frame drawn in the object's frame: centred, at the scale every
/// frame shares, on the soft card when the object has one. `moving` draws a
/// coarse orbital surface, as a turning model does.
pub fn frame_primitives(
    g: &Graphic,
    animation: &PathAnimation,
    geometry: &EnergyProfileGeometry,
    rotation: [f32; 4],
    surface: Option<&Figure>,
    moving: bool,
    source: &Document,
) -> Vec<Primitive> {
    let Some((mut ink, _)) = frame_view(
        &mut Scratch::default(),
        g,
        animation,
        geometry,
        rotation,
        surface,
        moving,
        source,
    ) else {
        return Vec::new();
    };
    if animation.show_labels && animation.orbital.is_some() && !animation.orbital_label.is_empty() {
        let (lo, hi) = g.frame_box();
        let (width, height) = (hi.x - lo.x, hi.y - lo.y);
        let label_h = (height * 0.12).clamp(11., 20.);
        let font_size = (label_h * 0.62).clamp(7.5, 13.);
        let baseline_top = hi.y - label_h + (label_h - font_size) * 0.25;
        if let Some(caption) = caption_primitive(
            &animation.orbital_label,
            (lo.x + hi.x) / 2.,
            baseline_top,
            (width - 12.).max(4.),
            font_size,
            label_rgb(g, source),
        ) {
            ink.push(caption);
        }
    }
    ink
}

/// [`frame_primitives`] drawn in `kept`, with the scratch drawing whose only
/// model (at index 0) is the frame as drawn, to place more ink on it, such as
/// the arrows of a vibration.
#[allow(clippy::too_many_arguments)]
pub fn frame_view<'a>(
    kept: &'a mut Scratch,
    g: &Graphic,
    animation: &PathAnimation,
    geometry: &EnergyProfileGeometry,
    rotation: [f32; 4],
    surface: Option<&Figure>,
    moving: bool,
    source: &Document,
) -> Option<(Vec<Primitive>, &'a Document)> {
    let (lo, hi) = g.frame_box();
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    let label_h = if animation.show_labels
        && animation.orbital.is_some()
        && !animation.orbital_label.is_empty()
    {
        (height * 0.12).clamp(11., 20.)
    } else {
        0.
    };
    let model_h = (height - label_h).max(1.);
    let center = Point::new((lo.x + hi.x) / 2., lo.y + model_h / 2.);
    let growth = kept.growth(animation);
    let doc = kept.frame(geometry, source)?;
    // Measured and placed on its own, as a model not yet in the drawing.
    let mut model = doc.models.pop()?;
    model.rotation = rotation;
    model.style = animation.style;
    model.surface = surface.cloned();
    model.turning = moving;
    model.background = if animation.card {
        Background::Card
    } else {
        Background::None
    };
    // One scale for every frame: the widest frame fills 92% of the short
    // side. The view's square side is 0.88 × size at its reach.
    let fit = 0.92 * width.min(model_h) / 0.88;
    let placed = models3d::view_reach(doc, &model).and_then(|reach| {
        model.size = fit * reach / (animation.reach * growth);
        models3d::frame_origin(doc, &model)
    });
    if let Some(origin) = placed {
        model.offset = Point::new(center.x - origin.x, center.y - origin.y);
    }
    doc.models.push(model);
    placed?;
    let corner = (width.min(height) * 0.04).min(10.);
    let ink = models3d::primitives(doc)
        .into_iter()
        .map(|mut primitive| {
            // The card fills the object's frame, not the model's square.
            if let Primitive::Card {
                lo: card_lo,
                hi: card_hi,
                radius,
                outline,
                ..
            } = &mut primitive
            {
                let inset = outline.width / 2.;
                *card_lo = lo.offset(inset, inset);
                *card_hi = hi.offset(-inset, -inset);
                *radius = corner;
            }
            primitive
        })
        .collect();
    Some((ink, doc))
}

#[cfg(test)]
mod tests;

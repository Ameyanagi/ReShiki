//! 3D models of structures (#386): a stored conformer of one molecule, drawn as
//! vector ball & stick, stick, wireframe, space-filling or thermal ellipsoids
//! in place of its 2D drawing or beside it.
//!
//! A model links to its molecule by atom IDs and never changes chemistry,
//! identities or the 2D layout, which stays for switching back. Its frame is
//! placed relative to the molecule's 2D centre, so moving, aligning and copying
//! the atoms carries it along. Chemical edits leave generated geometry intact
//! and mark it stale until the user updates the conformer.
//! Crystal models retain their cell for element- or charge-only substitutions.
//! Chemical formats (MOL, CDX/CDXML, SMILES) keep the 2D atoms and omit models.
//!
//! A model read from a crystal file (#417) may hold several molecules, or an
//! extended network, with its unit cell: see [`crystal`].
mod alignment;
mod bridges;
mod cell_occlusion;
mod contact;
mod coordination;
pub mod crystal;
mod ellipsoids;
pub mod export_geometry;
mod polish;
pub mod polyhedra;
mod polyhedron_view;
pub use alignment::align_conformer;
pub use bridges::lay_out_bridges;
pub use coordination::{
    CoordinationLigand, CoordinationTopology, can_draw_coordination_diagram, coordination_faces,
    coordination_topology, lay_out_coordination_diagram,
};
pub mod surface;
use crate::scene::Contact;
use crate::{
    depth_appearance::Scope,
    document::{Atom, AtomStereo, Bond, Document, Point},
    scene::{Outline, Primitive},
};
pub use crystal::{Adp, Cell, Crossing, Site};
use ellipsoids::Ellipsoid;
pub use ellipsoids::Probability;
pub use polish::{Generated, Labels, check_staleness, generated_fingerprint};
pub(crate) use polish::{deserialize_models, fingerprint};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How a molecule with a model is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Display {
    /// The 2D drawing; the model is kept so switching back is instant.
    #[default]
    TwoD,
    /// The model in place of the 2D drawing.
    ThreeD,
    /// The 2D drawing with the model beside it.
    Both,
}

/// How the 3D crystal view depicts selected coordination shells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polyhedra {
    #[default]
    Off,
    WithAtoms,
    Only,
}

impl Polyhedra {
    fn off(&self) -> bool {
        *self == Self::Off
    }
}

/// The 2D layout a molecule's 2D buttons show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// The layout as drawn.
    #[default]
    Original,
    /// The model flattened as it is turned now, far bonds lighter.
    View,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    BallStick,
    /// Bonds as thick cylinders joined at the atoms.
    Stick,
    /// Bonds as thin lines in the atom colours; no balls.
    Wireframe,
    /// Balls at van der Waals radii; no bonds.
    SpaceFilling,
    /// Thermal displacement ellipsoids, with plain bonds.
    Ellipsoids,
}
impl Style {
    pub const ALL: [Self; 5] = [
        Self::BallStick,
        Self::Stick,
        Self::Wireframe,
        Self::SpaceFilling,
        Self::Ellipsoids,
    ];
    /// Ball radius (Å) of an atom drawn in this style.
    fn atom_radius(self, symbol: &str) -> f32 {
        match self {
            Self::BallStick => element(symbol).1,
            Self::Stick => STICK_RADIUS,
            Self::Wireframe => WIRE_RADIUS,
            Self::SpaceFilling => van_der_waals(symbol),
            Self::Ellipsoids => 0.18,
        }
    }

    /// Cylinder radius (Å) of a shaded half-bond.
    fn bond_radius(self) -> f32 {
        match self {
            Self::BallStick | Self::Ellipsoids => BOND_RADIUS,
            Self::Stick => STICK_RADIUS,
            Self::Wireframe | Self::SpaceFilling => 0.,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// CYLview-like shading with thin dark outlines, for journals.
    #[default]
    Flat,
    /// Brighter highlights and deeper shade without outlines, for slides.
    Glossy,
}

/// Which hydrogens the model shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hydrogens {
    #[default]
    All,
    /// Only hydrogens on N, O or S.
    Polar,
    None,
}

/// What the model is drawn on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    /// The paper.
    #[default]
    None,
    /// A soft grey rounded card filling the frame.
    Card,
}

/// Force field for generating or regenerating a conformer. Imported and
/// edited coordinates can also carry this setting without minimization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForceField {
    Mmff94,
    #[default]
    Mmff94s,
    Uff,
}

/// A conformer position in ångström. Input uses drawing IDs; stored generated
/// geometry uses local indices, with live identity in `Generated::sources`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub id: u64,
    pub xyz: [f32; 3],
}

/// A 3D hydrogen that is not a drawing atom, bonded to `parent`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hydrogen {
    pub parent: u64,
    pub xyz: [f32; 3],
}

/// The route and level a 2→2 search's encounter complex was placed for. A
/// search reuses the complex only when both match; an empty route, once its
/// geometry has no known level, matches none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncounterComplex {
    /// Bonds formed and broken, as sorted pairs of frame atom indices.
    pub form: Vec<[usize; 2]>,
    pub break_: Vec<[usize; 2]>,
    /// Moved hydrogens as (donor, hydrogen, acceptor) frame atom indices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hydrogen_moves: Vec<[usize; 3]>,
    pub method: reshiki_qcdata::XtbMethod,
    /// The ALPB solvent of the reactant geometries; none in the gas phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solvent: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free_energy: bool,
}

impl EncounterComplex {
    /// Keep the reactant membership but prevent a new search from reusing
    /// coordinates edited outside the original calculation.
    pub fn forget_route(&mut self) {
        self.form.clear();
        self.break_.clear();
        self.hydrogen_moves.clear();
    }

    /// Whether every index is one of `count` frame atoms, each pair is sorted
    /// and listed once, and each move names three atoms and its own hydrogen.
    fn indices_valid(&self, count: usize) -> bool {
        let pairs = |pairs: &[[usize; 2]]| {
            pairs.iter().all(|&[a, b]| a < b && b < count)
                && pairs.windows(2).all(|w| w.first() < w.get(1))
        };
        let hydrogens: HashSet<_> = self.hydrogen_moves.iter().map(|&[_, h, _]| h).collect();
        pairs(&self.form)
            && pairs(&self.break_)
            && hydrogens.len() == self.hydrogen_moves.len()
            && self
                .hydrogen_moves
                .iter()
                .all(|&[d, h, a]| d < count && h < count && a < count && d != h && h != a && d != a)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model3d {
    pub display: Display,
    /// Frozen conformer positions in geometry order. Generated atom IDs and
    /// hydrogen parents are local geometry indices; imported models use live
    /// drawing IDs. `geometry_sources` supplies the corresponding live atoms.
    pub atoms: Vec<Placed>,
    /// Studio sites lifted from a flat drawing, in geometry order. Their
    /// small seed depths must never determine a copied stereocenter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawing_seeds: Vec<bool>,
    /// Input geometry in atom slot order, only while a calculated frame
    /// is applied to a lifted drawing. Excludes generated hydrogens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawing_seed_positions: Vec<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hydrogens: Vec<Hydrogen>,
    /// File atom order, as indices into atoms followed by hydrogens.
    /// Empty when calculation frames already use that order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_atom_order: Vec<usize>,
    /// Chemistry when this conformer was generated, as a stable 64-bit digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// The elements and bonds drawn by the stored geometry, including atoms
    /// subsequently removed from the linked drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<Generated>,
    /// Explicit live source membership, independent of the frozen geometry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_atoms: Vec<u64>,
    /// Explicit import provenance for files without a cell or site metadata.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file_geometry: bool,
    /// Starting geometry fitted to the drawn metal and ligand coordination.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coordination_guess: bool,
    /// Studio supplied the current geometry. This is independent of whether
    /// the atom IDs and site metadata came from an imported file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub studio_geometry: bool,
    /// Index in the original Studio molecule for each calculation frame atom.
    /// Empty for identity order. This editor mapping never reorders xTB data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub studio_atom_order: Vec<usize>,
    #[serde(default, skip_serializing_if = "polish::is_zero")]
    pub seed: i32,
    /// The unit cell of a crystal or periodic structure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<Cell>,
    /// Labels and displacement parameters of atoms read from a file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<Site>,
    /// Import decisions that affect the atoms shown, retained as provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Set on a 2→2 search's encounter complex: what it was placed for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounter: Option<EncounterComplex>,
    /// View rotation as a unit quaternion `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Frame centre minus the molecule's 2D centre, in drawing units.
    pub offset: Point,
    /// The frame was moved or resized independently while showing both views.
    /// Keep its placement when appearance changes would otherwise place it
    /// beside the drawing again. Its offset still follows the linked atoms.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_frame: bool,
    /// Reference side in drawing units: the model's farthest ball edge from
    /// its centre reaches 44% of it, which sets the drawing scale.
    pub size: f32,
    #[serde(default)]
    pub style: Style,
    /// Probability enclosed by the thermal ellipsoids.
    #[serde(default, skip_serializing_if = "is_fifty")]
    pub probability: Probability,
    /// Show only whole molecules containing asymmetric-unit atoms.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub molecule_only: bool,
    /// Include the small discrete components classified as solvent.
    #[serde(default = "include_solvent", skip_serializing_if = "is_included")]
    pub include_solvent: bool,
    #[serde(default)]
    pub look: Look,
    #[serde(default, skip_serializing_if = "Labels::is_none")]
    pub labels: Labels,
    #[serde(default = "depth_fade")]
    pub depth_fade: f32,
    #[serde(default = "perspective")]
    pub perspective: f32,
    #[serde(default)]
    pub show_hydrogens: Hydrogens,
    /// Whether a crystal's 2D drawing shows its ion charges; hidden by
    /// default, as the formula carries them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub charges: bool,
    /// How many cells along a, b and c a crystal shows (1 to
    /// [`MAX_REPEAT`] each): the model's own cell and lighter copies of it.
    #[serde(default = "one_cell", skip_serializing_if = "is_one_cell")]
    pub repeat: [u8; 3],
    /// The opacity of a crystal's boundary and repeat copies, from 0 to 1.
    #[serde(default = "copy_opacity", skip_serializing_if = "is_copy_opacity")]
    pub copy_opacity: f32,
    #[serde(default, skip_serializing_if = "Polyhedra::off")]
    pub polyhedra: Polyhedra,
    /// None chooses metals. An explicit empty selection turns every centre off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polyhedra_centers: Option<Vec<String>>,
    /// The lattice direction chosen for the crystal's 2D drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<Along>,
    /// Keep an explicitly chosen lattice direction when the repeat changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_along: bool,
    #[serde(default)]
    pub background: Background,
    /// An orbital placed on this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<surface::Figure>,
    /// Sampled cube fields and their placement, in the model's coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<surface::volume::Volume>,
    /// Small copies of the model under it, each with one captioned orbital.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<surface::Panel>,
    /// Whether orbital/cube panel captions under the model are shown.
    #[serde(
        default = "default_panel_labels",
        skip_serializing_if = "is_panel_labels"
    )]
    pub show_panel_labels: bool,
    /// Text color for orbital/cube panel captions and ESP legend labels.
    /// `Color::Ink` adapts automatically to light and dark canvases.
    #[serde(default, skip_serializing_if = "is_ink")]
    pub panel_label_color: crate::palette::Color,
    pub force_field: ForceField,
    #[serde(default, skip_serializing_if = "is_original")]
    pub layout: Layout,
    /// The layout as drawn, kept while the drawing is flattened from the model
    /// so that choosing the original drawing brings it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
    /// Progress of the 2D → 3D morph in 0..1, set only on the canvas's
    /// drawing copy while it plays; never saved.
    #[serde(skip)]
    pub morph: Option<f32>,
    /// Set on the canvas's drawing copy while the model is turned or tilted:
    /// its balls keep their cuts and seams with fewer chords, refined once
    /// it is let go. A morph keeps full detail. Never saved.
    #[serde(skip)]
    pub turning: bool,
    /// Hide only the 3D cell outline and axis labels, keeping periodic bonds and copies.
    #[serde(skip)]
    pub hide_cell_outline: bool,
    /// Render double, triple and aromatic bonds as GaussView-style parallel 3D cylinders.
    /// Set by 3D Studio; never saved.
    #[serde(skip)]
    pub show_bond_orders: bool,
    /// Other geometries of the same atoms drawn faint behind the model, such as
    /// the kept conformers of a conformer search: each holds one position per
    /// atom, in calculation frame order. Set only on the
    /// canvas's preview copy; never saved.
    #[serde(skip)]
    pub overlay: Vec<Vec<[f32; 3]>>,
}
fn one_cell() -> [u8; 3] {
    [1; 3]
}
fn default_panel_labels() -> bool {
    true
}
fn is_panel_labels(v: &bool) -> bool {
    *v
}
fn is_ink(color: &crate::palette::Color) -> bool {
    *color == crate::palette::Color::Ink
}
fn is_fifty(probability: &Probability) -> bool {
    *probability == Probability::default()
}
fn include_solvent() -> bool {
    true
}
fn is_included(included: &bool) -> bool {
    *included
}
fn is_one_cell(repeat: &[u8; 3]) -> bool {
    *repeat == one_cell()
}
fn copy_opacity() -> f32 {
    0.55
}
fn is_copy_opacity(opacity: &f32) -> bool {
    *opacity == copy_opacity()
}
const OVERLAY_OPACITY: f32 = 0.18;
/// The most cells a crystal repeats along each axis.
pub const MAX_REPEAT: u8 = 4;

fn is_original(layout: &Layout) -> bool {
    *layout == Layout::Original
}
fn depth_fade() -> f32 {
    0.35
}

/// A bond's atoms, stereo, stereo atoms and stereo authority.
pub type DrawnBond = (u64, u64, Option<String>, Vec<u64>, bool);

/// What flattening a molecule changes: each atom's place, depth and stored
/// stereo, each bond's stored stereo, and the molecule's depth appearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drawn {
    pub atoms: Vec<(u64, Point, f32, Option<AtomStereo>)>,
    pub bonds: Vec<DrawnBond>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depth_appearance: Vec<Scope>,
    /// The centre of the molecule's 2D atoms when this layout was kept, so
    /// that the layout comes back wherever the molecule has been moved,
    /// transformed or pasted since, centred on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
}

impl Drawn {
    /// The layout of `model`'s molecule as it is now.
    pub fn of(doc: &Document, model: &Model3d) -> Self {
        let ids = model.ids();
        let own: HashMap<_, _> = ids.iter().map(|id| (*id, *id)).collect();
        Self {
            atoms: doc
                .atoms
                .iter()
                .filter(|a| ids.contains(&a.id))
                .map(|a| (a.id, a.position, a.depth, a.stereo.clone()))
                .collect(),
            bonds: doc
                .bonds
                .iter()
                .filter(|b| ids.contains(&b.a) && ids.contains(&b.b))
                .map(|b| {
                    let stereo = b.stereo.clone();
                    (
                        b.a,
                        b.b,
                        stereo,
                        b.stereo_atoms.clone(),
                        b.stereo_authoritative,
                    )
                })
                .collect(),
            depth_appearance: crate::depth_appearance::remap(&doc.depth_appearance, &own),
            at: layout_center(doc, model),
        }
    }

    /// This layout, kept while `model`'s molecule is drawn as it is now.
    pub fn kept(mut self, doc: &Document, model: &Model3d) -> Self {
        let linked = model.ids();
        self.atoms.retain(|a| linked.contains(&a.0));
        self.bonds
            .retain(|b| linked.contains(&b.0) && linked.contains(&b.1));
        let mapping: HashMap<_, _> = linked.iter().map(|id| (*id, *id)).collect();
        self.depth_appearance = crate::depth_appearance::remap(&self.depth_appearance, &mapping);
        self.at = layout_center(doc, model);
        self
    }

    /// Combine replaced models' saved layouts in the current drawing frame.
    pub fn combined<'a>(
        doc: &Document,
        model: &Model3d,
        sources: impl IntoIterator<Item = &'a Model3d>,
    ) -> Option<Self> {
        let mut combined = Self {
            atoms: vec![],
            bonds: vec![],
            depth_appearance: vec![],
            at: layout_center(doc, model),
        };
        let mut atoms = HashSet::new();
        let mut bonds = HashSet::new();
        for source in sources {
            let Some(drawn) = &source.drawn else {
                continue;
            };
            let (dx, dy) = drawn
                .at
                .zip(layout_center(doc, source))
                .map_or((0., 0.), |(at, now)| (now.x - at.x, now.y - at.y));
            combined
                .atoms
                .extend(drawn.atoms.iter().filter(|a| atoms.insert(a.0)).map(
                    |(id, position, depth, stereo)| {
                        (*id, position.offset(dx, dy), *depth, stereo.clone())
                    },
                ));
            combined.bonds.extend(
                drawn
                    .bonds
                    .iter()
                    .filter(|b| bonds.insert((b.0.min(b.1), b.0.max(b.1))))
                    .cloned(),
            );
            combined
                .depth_appearance
                .extend(drawn.depth_appearance.iter().cloned());
        }
        if combined.atoms.is_empty() {
            return None;
        }
        // Unflattened models and newly linked atoms have no saved layout.
        // Keep their current drawing too, before a later flatten reuses it.
        let current = Self::of(doc, model);
        let missing: HashMap<_, _> = current
            .atoms
            .iter()
            .filter(|a| !atoms.contains(&a.0))
            .map(|a| (a.0, a.0))
            .collect();
        combined.atoms.extend(
            current
                .atoms
                .into_iter()
                .filter(|a| missing.contains_key(&a.0)),
        );
        combined.bonds.extend(
            current
                .bonds
                .into_iter()
                .filter(|b| bonds.insert((b.0.min(b.1), b.0.max(b.1)))),
        );
        combined
            .depth_appearance
            .extend(crate::depth_appearance::remap(
                &current.depth_appearance,
                &missing,
            ));
        Some(combined)
    }

    /// Put this layout back on the drawing, moved as far as the molecule
    /// moved since it was kept.
    fn restore(mut self, doc: &mut Document, model: &Model3d) {
        let linked = model.ids();
        // Restore coordinates without reverting chemistry edited before an
        // Update, which can make the model current while keeping this layout.
        let current = polish::current_stereo(doc, model);
        let atoms: HashMap<_, _> = current
            .atoms
            .into_iter()
            .map(|(id, _, _, stereo)| (id, stereo))
            .collect();
        let bonds: HashMap<_, _> = current
            .bonds
            .into_iter()
            .map(|bond| ((bond.0, bond.1), bond))
            .collect();
        for (id, _, _, stereo) in &mut self.atoms {
            if let Some(current) = atoms.get(id) {
                *stereo = current.clone();
            }
        }
        for bond in &mut self.bonds {
            if let Some(current) = bonds.get(&(bond.0, bond.1)) {
                (bond.2, bond.3, bond.4) = (current.2.clone(), current.3.clone(), current.4);
            }
        }
        let (dx, dy) = match (self.at, layout_center(doc, model)) {
            (Some(at), Some(now)) => (now.x - at.x, now.y - at.y),
            _ => (0., 0.),
        };
        let ids: Vec<_> = self
            .atoms
            .iter()
            .map(|a| a.0)
            .filter(|id| linked.contains(id))
            .collect();
        for (id, position, depth, stereo) in
            self.atoms.into_iter().filter(|a| linked.contains(&a.0))
        {
            if let Some(atom) = doc.atom_mut(id) {
                let position = position.offset(dx, dy);
                (atom.position, atom.depth, atom.stereo) = (position, depth, stereo);
            }
        }
        for (a, b, stereo, atoms, authoritative) in self
            .bonds
            .into_iter()
            .filter(|b| linked.contains(&b.0) && linked.contains(&b.1))
        {
            if let Some(bond) = doc.bonds.iter_mut().find(|x| x.a == a && x.b == b) {
                (bond.stereo, bond.stereo_atoms) = (stereo, atoms);
                bond.stereo_authoritative = authoritative;
            }
        }
        crate::depth_appearance::clear(doc, &ids);
        let own: HashMap<_, _> = linked.into_iter().map(|id| (id, id)).collect();
        doc.depth_appearance
            .extend(crate::depth_appearance::remap(&self.depth_appearance, &own));
    }

    fn remap(&mut self, mapping: &HashMap<u64, u64>) -> Option<()> {
        let map = |id: &mut u64| {
            *id = *mapping.get(id)?;
            Some(())
        };
        for (id, _, _, stereo) in &mut self.atoms {
            map(id)?;
            for n in stereo.iter_mut().flat_map(|s| &mut s.neighbors) {
                map(n)?;
            }
        }
        for (a, b, _, atoms, _) in &mut self.bonds {
            map(a)?;
            map(b)?;
            atoms.iter_mut().try_for_each(map)?;
        }
        self.depth_appearance = crate::depth_appearance::remap(&self.depth_appearance, mapping);
        Some(())
    }
}
fn perspective() -> f32 {
    0.2
}

const MAX_ATOMS: usize = 100_000;
/// How far past a lattice vector's end its label sits, as a fraction of it.
const LABEL_AHEAD: f32 = 0.1;
/// Room for the labels' text around the cell's bounding sphere.
const LABEL_ROOM: f32 = 0.2;
pub(crate) const MAX_COORDINATE: f32 = 10_000.;
const GREY: [u8; 3] = [0x99; 3];
const BOND_RADIUS: f32 = 0.085;
const STICK_RADIUS: f32 = 0.16;
const WIRE_RADIUS: f32 = 0.02;
const CARD: [u8; 3] = [0xf4, 0xf6, 0xf8];
const CARD_EDGE: [u8; 3] = [0xe3, 0xe7, 0xea];
/// The flat look's outline on a light canvas, and the soft light rim that
/// replaces it on a dark one: colour and opacity.
const OUTLINE: ([u8; 3], f32) = ([30, 34, 38], 0.85);
const RIM: ([u8; 3], f32) = ([225, 232, 238], 0.55);
/// The radial gradient's inner circle, as a fraction of the ball radius.
pub const FOCAL_RADIUS: f32 = 0.05;
/// Hydrogen where the theme greys it like carbon, kept lighter than carbon,
/// on a light canvas and on a dark one.
const HYDROGEN: [u8; 3] = [0xee, 0xf0, 0xf2];
const HYDROGEN_DARK: [u8; 3] = [0xd9, 0xde, 0xe3];

/// An element's model colour: the drawing's element swatch for its theme and
/// canvas, user themes included, or Presentation's where the theme has none
/// (Publication), else the prototype's table. Where the theme greys hydrogen
/// like carbon (Presentation, Pastel), hydrogen is a light grey instead.
fn element_color(doc: &Document, symbol: &str) -> [u8; 3] {
    let canvas = doc.canvas_theme;
    let swatch = |element: &str| {
        crate::canvas_theme::element_swatch(doc, element, canvas).or_else(|| {
            crate::canvas_theme::ColorTheme::Presentation.element_swatch(element, canvas)
        })
    };
    match swatch(symbol) {
        Some(rgb) if symbol == "H" && swatch("C") == Some(rgb) => {
            if canvas.is_dark() {
                HYDROGEN_DARK
            } else {
                HYDROGEN
            }
        }
        Some(rgb) => rgb,
        None => element(symbol).0,
    }
}

/// Prototype colour and ball & stick radius (Å). Organic/main-group entries stay
/// exact to the prototype; metals & materials elements use distinct CPK hues and
/// ~0.43 × covalent radius (capped at 0.65 Å) so alkali/heavy metals read naturally.
fn element(symbol: &str) -> ([u8; 3], f32) {
    match symbol {
        "H" => ([0xee, 0xf0, 0xf2], 0.23),
        "C" => ([0x8d, 0x94, 0x9b], 0.33),
        "N" => ([0x3f, 0x6f, 0xd6], 0.32),
        "O" => ([0xe0, 0x48, 0x3d], 0.31),
        "S" => ([0xe3, 0xb5, 0x2e], 0.40),
        "F" => ([0x5f, 0xbf, 0x4f], 0.30),
        "Cl" => ([0x3f, 0xae, 0x4a], 0.40),
        "Br" => ([0x9b, 0x4a, 0x2c], 0.44),
        "P" => ([0xef, 0x8a, 0x2f], 0.40),
        "B" => (GREY, 0.30),
        "Si" => ([0xc9, 0xa8, 0x7a], 0.44),
        "As" | "Se" => (GREY, 0.42),
        "I" => ([0x82, 0x38, 0x9e], 0.48),
        // Alkali & alkaline earth metals
        "Li" => ([0xb8, 0x74, 0xe8], 0.48),
        "Na" => ([0x8f, 0x63, 0xd6], 0.56),
        "K" => ([0x7c, 0x4b, 0xc7], 0.62),
        "Rb" => ([0x6a, 0x3b, 0xb5], 0.64),
        "Cs" => ([0x5a, 0x2e, 0xa6], 0.65),
        "Mg" => ([0x68, 0xb8, 0x4a], 0.52),
        "Ca" => ([0x4c, 0xb5, 0x5c], 0.58),
        "Ba" => ([0x2e, 0xa0, 0x43], 0.64),
        // Post-transition & transition metals
        "Al" => ([0xa8, 0xb2, 0xbe], 0.50),
        "Ti" => ([0x8b, 0x98, 0xa8], 0.54),
        "Cr" => ([0x72, 0x8a, 0xb2], 0.52),
        "Mn" => ([0x8c, 0x6b, 0xa8], 0.52),
        "Fe" => ([0xc8, 0x64, 0x36], 0.52),
        "Co" => ([0xd0, 0x72, 0x88], 0.50),
        "Ni" => ([0x52, 0xa8, 0x68], 0.50),
        "Cu" => ([0xc4, 0x76, 0x42], 0.52),
        "Zn" => ([0x6f, 0x7d, 0xa2], 0.50),
        "Ru" | "Rh" | "Ir" => ([0x4c, 0x7c, 0x94], 0.55),
        "Pd" => ([0x32, 0x6c, 0x88], 0.56),
        "Ag" => ([0xb8, 0xc2, 0xcc], 0.58),
        "Sn" => ([0x66, 0x80, 0x8a], 0.56),
        "Pt" => ([0x9c, 0xa4, 0xb4], 0.56),
        "Au" => ([0xd9, 0xa7, 0x36], 0.58),
        "Pb" => ([0x52, 0x58, 0x66], 0.60),
        _ => (GREY, 0.45),
    }
}

/// Van der Waals radius (Å) for space-filling: prototype values, Bondi (1964), and Alvarez (2013) for metals.
fn van_der_waals(symbol: &str) -> f32 {
    match symbol {
        "H" => 1.10,
        "C" => 1.70,
        "N" => 1.55,
        "O" => 1.52,
        "S" | "P" => 1.80,
        "F" => 1.47,
        "Cl" => 1.75,
        "Br" | "As" => 1.85,
        "B" => 1.92,
        "Si" => 2.10,
        "Se" => 1.90,
        "I" => 1.98,
        "Li" => 2.12,
        "Na" => 2.50,
        "K" => 2.73,
        "Rb" => 3.21,
        "Cs" => 3.48,
        "Mg" => 2.51,
        "Ca" => 2.62,
        "Ba" => 3.03,
        "Al" => 2.25,
        "Ti" => 2.46,
        "Cr" => 2.45,
        "Mn" => 2.45,
        "Fe" => 2.44,
        "Co" => 2.40,
        "Ni" => 2.40,
        "Cu" => 2.38,
        "Zn" => 2.39,
        "Ru" => 2.46,
        "Rh" => 2.44,
        "Pd" => 2.15,
        "Ag" => 2.53,
        "Sn" => 2.42,
        "Ir" => 2.41,
        "Pt" => 2.29,
        "Au" => 2.32,
        "Pb" => 2.60,
        _ => 1.95,
    }
}

impl Model3d {
    /// Every orbital this model shows: its own, then its panels'.
    pub fn figures(&self) -> impl Iterator<Item = &surface::Figure> {
        self.surface
            .iter()
            .chain(self.panels.iter().map(|panel| &panel.figure))
    }

    pub(crate) fn needs_ortep(&self) -> bool {
        self.style == Style::Ellipsoids
            || self.molecule_only
            || self.probability != Probability::default()
            || !self.include_solvent
    }

    /// A model of `atoms` (one whole molecule of `doc`) shown in 2D, facing
    /// its broadest side and drawn at the drawing's bond-length scale.
    pub fn new(
        doc: &Document,
        atoms: Vec<Placed>,
        hydrogens: Vec<Hydrogen>,
        force_field: ForceField,
    ) -> Self {
        let mut model = Self::unfitted(atoms, hydrogens, force_field);
        model.freeze_generated(doc);
        model.fit(doc);
        model
    }

    /// Live geometry in document atom order for an editor supplying its own
    /// camera and size. Skip drawing layout and the initial orientation search.
    pub fn unfitted(atoms: Vec<Placed>, hydrogens: Vec<Hydrogen>, force_field: ForceField) -> Self {
        let linked_atoms = atoms.iter().map(|a| a.id).collect();
        Self {
            display: Display::TwoD,
            atoms,
            hydrogens,
            frame_atom_order: vec![],
            fingerprint: None,
            generated: None,
            linked_atoms,
            file_geometry: false,
            coordination_guess: false,
            studio_geometry: false,
            studio_atom_order: vec![],
            drawing_seeds: Vec::new(),
            drawing_seed_positions: Vec::new(),
            encounter: None,
            seed: 0,
            cell: None,
            sites: vec![],
            notes: vec![],
            rotation: [1., 0., 0., 0.],
            offset: Point::default(),
            manual_frame: false,
            size: 1.,
            style: Style::default(),
            probability: Probability::default(),
            molecule_only: false,
            include_solvent: true,
            look: Look::default(),
            labels: Labels::default(),
            depth_fade: depth_fade(),
            perspective: perspective(),
            show_hydrogens: Hydrogens::default(),
            charges: false,
            repeat: one_cell(),
            copy_opacity: copy_opacity(),
            polyhedra: Polyhedra::Off,
            polyhedra_centers: None,
            along: None,
            manual_along: false,
            background: Background::default(),
            surface: None,
            volume: None,
            panels: vec![],
            show_panel_labels: true,
            panel_label_color: crate::palette::Color::Ink,
            force_field,
            layout: Layout::Original,
            drawn: None,
            morph: None,
            turning: false,
            hide_cell_outline: false,
            show_bond_orders: false,
            overlay: vec![],
        }
    }

    /// Whether this model currently displays panel captions or an ESP legend
    /// below its frame.
    pub fn has_panel_labels(&self) -> bool {
        self.display != Display::TwoD
            && (!self.panels.is_empty()
                || self.volume.as_ref().is_some_and(|volume| {
                    !volume.panels.is_empty()
                        || volume.placed.is_some_and(|placed| placed.esp.is_some())
                }))
    }

    /// This model of the atoms read from a crystal or XYZ file, in `cell`
    /// when it is periodic, with what the file gave for each atom's site.
    pub fn with_cell(mut self, doc: &Document, cell: Option<Cell>, sites: Vec<Site>) -> Self {
        self.cell = cell;
        self.sites = sites;
        self.file_geometry = self.cell.is_none() && self.sites.is_empty();
        self.fingerprint = None;
        if let Some(generated) = self.generated.take() {
            for hydrogen in &mut self.hydrogens {
                if let Some(source) = generated
                    .sources
                    .get(hydrogen.parent as usize)
                    .copied()
                    .flatten()
                {
                    hydrogen.parent = source;
                }
            }
            for (atom, source) in self.atoms.iter_mut().zip(self.linked_atoms.iter()) {
                atom.id = *source;
            }
        }
        self.fit(doc);
        self
    }

    /// Move explicit XYZ hydrogens to the model's hydrogen slots after their
    /// drawing atoms have been folded. Preserve the original file atom order.
    pub fn fold_file_hydrogens(&mut self, doc: &Document, parents: &HashMap<u64, u64>) {
        let kept = self
            .atoms
            .iter()
            .filter(|atom| !parents.contains_key(&atom.id))
            .count();
        let mut order = Vec::with_capacity(self.atoms.len());
        let mut next_atom = 0;
        self.atoms.retain(|atom| {
            if let Some(&parent) = parents.get(&atom.id) {
                order.push(kept + self.hydrogens.len());
                self.hydrogens.push(Hydrogen {
                    parent,
                    xyz: atom.xyz,
                });
                false
            } else {
                order.push(next_atom);
                next_atom += 1;
                true
            }
        });
        self.linked_atoms.retain(|id| !parents.contains_key(id));
        if order.iter().copied().eq(0..order.len()) {
            order.clear();
        }
        self.frame_atom_order = order;
        self.fit(doc);
    }

    /// Face the opening view and size the frame at the drawing's scale.
    fn fit(&mut self, doc: &Document) {
        self.rotation = self.initial_view(doc);
        self.size = self.fitted_size(doc);
    }

    /// The opening frame size, independent of later resizing on the page.
    fn fitted_size(&self, doc: &Document) -> f32 {
        let units = flat_scale(doc, self);
        (self.reach(doc) * units / FRAME_RADIUS_FACTOR).max(1.)
    }

    /// The ball-and-stick and cell reach used to size the model's frame.
    pub fn reach(&self, doc: &Document) -> f32 {
        let points = self.points(doc).unwrap_or_default();
        let center = self.center(&points);
        reach(&points, center, Style::BallStick).max(self.cell_reach(doc, center))
    }

    /// The centre the model turns about: its cell's, or its heavy atoms'.
    fn center(&self, points: &[(&str, [f32; 3])]) -> [f32; 3] {
        self.whole_cell()
            .map_or_else(|| heavy_center(points), |cell| cell.center())
    }

    /// The box enclosing every cell of the repeat.
    #[allow(clippy::indexing_slicing)] // Both arrays have exactly three axes.
    fn whole_cell(&self) -> Option<Cell> {
        let cell = self.cell.as_ref()?;
        Some(Cell {
            vectors: std::array::from_fn(|k| {
                cell.vectors[k].map(|v| v * f32::from(self.repeat[k].clamp(1, MAX_REPEAT)))
            }),
            crossing: vec![],
        })
    }

    /// The farthest the cell box and its axis labels reach from `center`,
    /// in ångström; 0 without a cell.
    fn cell_reach(&self, doc: &Document, center: [f32; 3]) -> f32 {
        self.cell
            .as_ref()
            .zip(self.whole_cell())
            .map_or(0., |(cell, whole)| {
                let labels = whole.vectors.map(|v| v.map(|x| x * (1. + LABEL_AHEAD)));
                let box_reach = whole
                    .corners()
                    .iter()
                    .chain(&labels)
                    .map(|p| length(sub(*p, center)))
                    .fold(0., f32::max)
                    * (1. + LABEL_ROOM);
                // The half-bonds leaving the cell end halfway to the next cell.
                let atoms: HashMap<_, _> = self.atoms.iter().map(|a| (a.id, a.xyz)).collect();
                let at = |id| atoms.get(&id).copied();
                let mut offsets: HashMap<u64, Vec<[f32; 3]>> = HashMap::new();
                for (id, image) in shown_sites(doc, self) {
                    offsets
                        .entry(id)
                        .or_default()
                        .push(cell.at(image.map(|v| v as f32)));
                }
                let halves = cell
                    .crossing
                    .iter()
                    .filter_map(|c| {
                        let (a, b) = (at(c.a)?, at(c.b)?);
                        let far = zip3(b, cell.translation(c.image), |p, t| p + t);
                        let middle = zip3(a, far, |p, q| (p + q) / 2.);
                        // b's half runs from b by the same vector the other way.
                        let other = zip3(b, sub(middle, a), |p, h| p - h);
                        Some(
                            [(c.a, middle), (c.b, other)]
                                .into_iter()
                                .flat_map(|(id, p)| {
                                    offsets.get(&id).into_iter().flatten().map(move |t| {
                                        length(sub(zip3(p, *t, |p, t| p + t), center))
                                    })
                                })
                                .fold(0., f32::max),
                        )
                    })
                    .fold(0., f32::max);
                box_reach.max(halves)
            })
    }

    /// The opening view, facing the broadest side in the drawing's direction,
    /// or for a crystal the cell with b to the right, c up and a toward the
    /// viewer. Double-click restores it.
    pub fn initial_view(&self, doc: &Document) -> [f32; 4] {
        if let Some(cell) = &self.cell {
            // Measured in label heights, as the 2D drawing will show it.
            let k = flat_scale(doc, self) / doc.drawing_style.font_size().max(1e-3);
            let scaled = |p: [f32; 3]| p.map(|v| v * k);
            let labelled = self.labelled(doc);
            let index: HashMap<u64, usize> =
                labelled.iter().enumerate().map(|(i, l)| (l.0, i)).collect();
            // Bonds to hydrogens are short; their labels need only not
            // overlap.
            let bonds = doc
                .bonds
                .iter()
                .filter(|b| !hydrogen(doc, b.a) && !hydrogen(doc, b.b))
                .filter_map(|b| {
                    let (i, j) = (*index.get(&b.a)?, *index.get(&b.b)?);
                    Some((i.min(j), i.max(j)))
                })
                .collect();
            let atoms: Vec<_> = labelled.iter().map(|(_, p, n)| (scaled(*p), *n)).collect();
            // The 2D stubs of the bonds that leave the cell.
            let at = |id: u64| self.atoms.iter().find(|a| a.id == id).map(|a| a.xyz);
            let stubs: Vec<_> = cell
                .crossing
                .iter()
                .filter_map(|c| {
                    let (pa, pb) = (at(c.a)?, at(c.b)?);
                    let far = zip3(pb, cell.translation(c.image), |p, t| p + t);
                    let stub = sub(far, pa).map(|v| v * STUB);
                    Some([
                        (scaled(pa), scaled(zip3(pa, stub, |p, s| p + s))),
                        (scaled(pb), scaled(zip3(pb, stub, |p, s| p - s))),
                    ])
                })
                .flatten()
                .collect();
            // Every bond drawn inside the cell, bare carbons' included.
            let lines: Vec<_> = doc
                .bonds
                .iter()
                .filter_map(|b| Some((scaled(at(b.a)?), scaled(at(b.b)?))))
                .collect();
            let labels = CrystalLabels {
                atoms: &atoms,
                bonds,
                stubs: &stubs,
                lines: &lines,
            };
            return crystal_rotation(cell.vectors.map(scaled), &labels);
        }
        let points = self.points(doc).unwrap_or_default();
        let center = heavy_center(&points);
        let heavy: Vec<_> = points
            .iter()
            .filter(|(symbol, _)| *symbol != "H")
            .map(|(_, p)| sub(*p, center))
            .collect();
        let drawn: Vec<_> = self
            .geometry_sources()
            .into_iter()
            .flatten()
            .filter_map(|id| doc.atom(id))
            .filter(|atom| atom.element != "H")
            .map(|atom| atom.position)
            .collect();
        let opening = drawing_rotation(&heavy, &drawn);
        // Plain XYZ drawings keep explicit hydrogens. A broadside view of
        // the heavy atoms can project a methyl hydrogen onto its carbon.
        // Try nearby angles only for small, nonmetallic molecules, keeping
        // the search below 204,000 pairs even in a crowded projection.
        if !self.file_geometry
            || !self.hydrogens.is_empty()
            || points.len() > 128
            || heavy.len() < 2
            || heavy.len() == points.len()
            || points
                .iter()
                .any(|(symbol, _)| crate::joining::coordination_metal_element(symbol))
        {
            return opening;
        }
        let scale = flat_scale(doc, self) / doc.drawing_style.font_size();
        let mut projected: Vec<(Point, f32)> = Vec::with_capacity(points.len());
        let mut crowding = |rotation| {
            projected.clear();
            let mut cost = 0.;
            for &(element, position) in &points {
                let [x, y, _] = rotate(rotation, sub(position, center));
                let site = Point::new(x * scale, y * scale);
                // A skeletal carbon needs room for its bond ends, other
                // atoms need the height of the letter as well.
                let radius = if element == "C" {
                    BOND_ROOM / 2.
                } else {
                    LABEL_HEIGHT / 2.
                };
                for &(other, r) in &projected {
                    let gap = r + radius;
                    if (site.x - other.x).abs() < gap && (site.y - other.y).abs() < gap {
                        cost += (gap - site.distance(other)).max(0.).powi(2);
                    }
                }
                projected.push((site, radius));
            }
            cost
        };
        let mut best = (crowding(opening), opening);
        // A quarter-radian step costs less than a tenth of a label
        // height of overlap. Prefer the original face for small gains.
        for x in -2..=2 {
            for y in -2..=2 {
                let (dx, dy) = (x as f32 * 0.25, y as f32 * 0.25);
                let penalty = 0.1 * (dx * dx + dy * dy);
                if penalty == 0. || penalty >= best.0 {
                    continue;
                }
                let rotation = turn(opening, dx * 100., dy * 100., false);
                let score = crowding(rotation) + penalty;
                if score < best.0 {
                    best = (score, rotation);
                }
            }
        }
        best.1
    }

    /// The atoms a crystal's 2D drawing labels, with their positions and
    /// letter counts: all but bonded carbons, which are bare vertices unless
    /// linear.
    fn labelled(&self, doc: &Document) -> Vec<(u64, [f32; 3], usize)> {
        let crossing = self.cell.iter().flat_map(|c| &c.crossing);
        let bonded = |id: u64| {
            doc.bonds.iter().any(|b| b.a == id || b.b == id)
                || crossing.clone().any(|c| c.a == id || c.b == id)
        };
        self.atoms
            .iter()
            .filter_map(|a| {
                let element = &doc.atom(a.id)?.element;
                let shown = element != "C" || !bonded(a.id) || linear_carbon(doc, self, a.id);
                shown.then(|| (a.id, a.xyz, element.chars().count()))
            })
            .collect()
    }

    pub fn contains(&self, id: u64) -> bool {
        self.linked_atoms.contains(&id)
    }

    fn ids(&self) -> HashSet<u64> {
        self.linked_atoms.iter().copied().collect()
    }

    /// Element and position (Å) of each atom, then each force-field hydrogen.
    pub fn points<'a>(&'a self, doc: &'a Document) -> Option<Vec<(&'a str, [f32; 3])>> {
        let mut points = self
            .atoms
            .iter()
            .enumerate()
            .map(|(i, p)| Some((self.symbol(doc, i)?, p.xyz)))
            .collect::<Option<Vec<_>>>()?;
        points.extend(self.hydrogens.iter().map(|h| ("H", h.xyz)));
        Some(points)
    }

    /// ORTEP solids before view rotation. Hydrogens and unusable or absent
    /// displacement parameters retain the style's small fixed atom balls.
    fn thermal_ellipsoids(&self, points: &[(&str, [f32; 3])]) -> Vec<Option<Ellipsoid>> {
        let sites: HashMap<_, _> = self.sites.iter().map(|s| (s.id, s.adp)).collect();
        points
            .iter()
            .enumerate()
            .map(|(i, (symbol, _))| {
                if self.style != Style::Ellipsoids || *symbol == "H" {
                    return None;
                }
                let id = self.atoms.get(i)?.id;
                Ellipsoid::of((*sites.get(&id)?)?, self.cell.as_ref(), self.probability)
            })
            .collect()
    }

    /// Read values indexed by model atoms and hydrogens in calculation frame order.
    pub fn in_frame_order<T: Copy>(&self, values: Vec<T>) -> Vec<T> {
        if self.frame_atom_order.is_empty() {
            values
        } else {
            self.frame_atom_order
                .iter()
                .filter_map(|&i| values.get(i).copied())
                .collect()
        }
    }

    pub fn frame_positions(&self) -> Vec<[f32; 3]> {
        self.in_frame_order(
            self.atoms
                .iter()
                .map(|a| a.xyz)
                .chain(self.hydrogens.iter().map(|h| h.xyz))
                .collect(),
        )
    }

    /// Drawing IDs in frame order, with no drawing ID for a model hydrogen.
    pub fn frame_sources(&self) -> Vec<Option<u64>> {
        let mut sources = self.geometry_sources();
        sources.resize(self.atoms.len() + self.hydrogens.len(), None);
        self.in_frame_order(sources)
    }

    /// Set coordinates in calculation frame order, keeping each hydrogen's parent.
    pub fn set_frame_positions(&mut self, positions: &[[f64; 3]]) -> bool {
        let count = self.atoms.len() + self.hydrogens.len();
        if positions.len() != count {
            return false;
        }
        let mut slots = self
            .atoms
            .iter_mut()
            .map(|a| &mut a.xyz)
            .chain(self.hydrogens.iter_mut().map(|h| &mut h.xyz))
            .collect::<Vec<_>>();
        for (i, xyz) in positions.iter().enumerate() {
            let index = self.frame_atom_order.get(i).copied().unwrap_or(i);
            let Some(slot) = slots.get_mut(index) else {
                return false;
            };
            **slot = xyz.map(|x| x as f32);
        }
        true
    }

    /// Whether each of [`Self::points`] is drawn with these hydrogens shown.
    fn shown(&self, doc: &Document) -> Vec<bool> {
        let polar = |id: u64| {
            self.atoms
                .iter()
                .position(|a| a.id == id)
                .and_then(|i| self.symbol(doc, i))
                .is_some_and(|s| matches!(s, "N" | "O" | "S"))
        };
        let keep = |hydrogen: bool, on_polar: &dyn Fn() -> bool| {
            !hydrogen
                || match self.show_hydrogens {
                    Hydrogens::All => true,
                    Hydrogens::Polar => on_polar(),
                    Hydrogens::None => false,
                }
        };
        let crossing = self.cell.iter().flat_map(|c| &c.crossing);
        let bonds = self.geometry_bonds(doc);
        let atoms = self.atoms.iter().enumerate().map(|(i, p)| {
            let hydrogen = self.symbol(doc, i) == Some("H");
            keep(hydrogen, &|| {
                let bonded = |a: u64, b: u64| (a == p.id && polar(b)) || (b == p.id && polar(a));
                bonds.iter().any(|[a, b]| {
                    self.atoms
                        .get(*a)
                        .zip(self.atoms.get(*b))
                        .is_some_and(|(a, b)| bonded(a.id, b.id))
                }) || crossing.clone().any(|c| bonded(c.a, c.b))
            })
        });
        let hydrogens = self
            .hydrogens
            .iter()
            .map(|h| keep(true, &|| polar(h.parent)));
        let shown: Vec<bool> = atoms.chain(hydrogens).collect();
        // A molecule of hydrogens alone stays visible and selectable.
        if shown.contains(&true) {
            shown
        } else {
            vec![true; shown.len()]
        }
    }

    /// Map every ID; `None` when one is missing.
    pub fn remap(&mut self, mapping: &HashMap<u64, u64>) -> Option<()> {
        for id in &mut self.linked_atoms {
            *id = *mapping.get(id)?;
        }
        if let Some(generated) = &mut self.generated {
            for id in generated.sources.iter_mut().flatten() {
                *id = *mapping.get(id)?;
            }
        } else {
            for atom in &mut self.atoms {
                atom.id = *mapping.get(&atom.id)?;
            }
            for hydrogen in &mut self.hydrogens {
                hydrogen.parent = *mapping.get(&hydrogen.parent)?;
            }
        }
        for c in self.cell.iter_mut().flat_map(|c| &mut c.crossing) {
            c.a = *mapping.get(&c.a)?;
            c.b = *mapping.get(&c.b)?;
        }
        for site in &mut self.sites {
            site.id = *mapping.get(&site.id)?;
        }
        if let Some(drawn) = &mut self.drawn {
            drawn.remap(mapping)?;
        }
        Some(())
    }
}

/// The model showing this atom's molecule, in any display.
pub fn model_of(doc: &Document, id: u64) -> Option<&Model3d> {
    doc.models.iter().find(|model| model.contains(id))
}

/// Whether this atom is drawn as part of a 3D model instead of in 2D.
pub fn hides(doc: &Document, id: u64) -> bool {
    doc.models
        .iter()
        .any(|m| m.display == Display::ThreeD && m.contains(id))
}

// A short pick usually finishes in a few contiguous comparisons. Index
// larger batches so a whole-model selection need not scan each link for
// every atom.
const INDEX_ATOMS: usize = 64;

/// Index atoms hidden by 3D-only models for a batch of drawing queries.
pub fn hidden_atom_ids(doc: &Document) -> HashSet<u64> {
    doc.models
        .iter()
        .filter(|m| m.display == Display::ThreeD)
        .flat_map(|m| m.linked_atoms.iter().copied())
        .collect()
}

/// `ids` without the atoms shown only as 3D models. Edits that reshape the
/// drawing (rotate, flip, resize, clean up) keep those molecules' hidden 2D
/// drawing; moving them is fine, since their models move with them.
pub fn without_hidden(doc: &Document, ids: &[u64]) -> Vec<u64> {
    if ids.len() < INDEX_ATOMS {
        return ids.iter().copied().filter(|id| !hides(doc, *id)).collect();
    }
    let hidden = hidden_atom_ids(doc);
    ids.iter()
        .copied()
        .filter(|id| !hidden.contains(id))
        .collect()
}

/// The status for an edit that would only reach molecules shown as 3D models,
/// such as "Switch to 2D to rotate the drawing" for `verb` "rotate".
pub fn refusal(doc: &Document, ids: &[u64], verb: &str) -> Option<String> {
    (ids.iter().any(|id| hides(doc, *id)) && without_hidden(doc, ids).is_empty())
        .then(|| format!("Switch to 2D to {verb} the drawing"))
}

impl Document {
    /// [`Self::atom_visible`] and not shown as a 3D model: the atoms that
    /// picking, selection regions, markers and erasing can reach.
    pub fn atom_drawn(&self, id: u64) -> bool {
        self.atom_visible(id) && !hides(self, id)
    }
    pub fn bond_drawn(&self, a: u64, b: u64) -> bool {
        self.bond_visible(a, b) && !hides(self, a) && !hides(self, b)
    }
}

/// The 2D drawing without the atoms shown as 3D models, and without the ion
/// charges of crystals that hide them, for painting and for the rear-opacity
/// paint the scene is built with.
pub fn drawn(doc: &Document) -> std::borrow::Cow<'_, Document> {
    let hidden = hidden_atom_ids(doc);
    let uncharged: HashSet<_> = doc
        .models
        .iter()
        .filter(|m| m.cell.is_some() && !m.charges)
        .flat_map(Model3d::ids)
        .filter(|id| doc.atom(*id).is_some_and(|a| a.charge != 0))
        .collect();
    if hidden.is_empty() && uncharged.is_empty() {
        return std::borrow::Cow::Borrowed(doc);
    }
    let mut flat = doc.clone();
    for atom in flat.atoms.iter_mut().filter(|a| uncharged.contains(&a.id)) {
        atom.charge = 0;
    }
    if hidden.is_empty() {
        return std::borrow::Cow::Owned(flat);
    }
    flat.atoms.retain(|a| !hidden.contains(&a.id));
    flat.bonds
        .retain(|b| !hidden.contains(&b.a) && !hidden.contains(&b.b));
    flat.abbreviations.retain(|g| !hidden.contains(&g.anchor));
    flat.models.clear();
    // Captions stay; only their links to the hidden atoms go.
    flat.molecule_names.clear();
    flat.property_captions.clear();
    flat.compound_numbers.clear();
    crate::projection::prune_centroids(&mut flat);
    crate::ring_fills::prune(&mut flat);
    crate::depth_appearance::prune(&mut flat);
    crate::generic::prune(&mut flat);
    crate::reactions::prune(&mut flat);
    crate::arrow_anchors::reconcile(&mut flat);
    std::borrow::Cow::Owned(flat)
}

/// The model's projection: rotated ångström points about the heavy-atom
/// centre, drawn around `origin` at `scale` drawing units per ångström.
struct View<'a> {
    /// The model point the view turns about.
    center: [f32; 3],
    symbols: Vec<&'a str>,
    rotated: Vec<[f32; 3]>,
    /// Whether each point is drawn, see [`Model3d::shown`].
    shown: Vec<bool>,
    /// Display-only copies follow the original geometry points.
    originals: usize,
    /// The points that cut the balls they meet: all of them when the copies
    /// are opaque, else only the originals, so see-through copies leave the
    /// balls behind them whole. Copies fading in never cut.
    solid: usize,
    copies: HashMap<(u64, [i32; 3]), usize>,
    shells: Option<Arc<polyhedron_view::Shells>>,
    bonds: Vec<(usize, usize)>,
    style: Style,
    /// Thermal semiaxes in the rotated frame; absent for fixed small balls.
    ellipsoids: Vec<Option<Ellipsoid>>,
    reach: f32,
    origin: Point,
    scale: f32,
    camera: f32,
    perspective: f32,
    /// Wireframe line width in drawing units.
    wire: f32,
    orbital_meshes: Option<Arc<[surface::mesh::Mesh; 2]>>,
    orbital_snapshot: Option<(
        &'a surface::Snapshot,
        crate::canvas_theme::CanvasTheme,
        [[u8; 3]; 2],
    )>,
}

// The renderer fits every model's bounding sphere to this fraction of its size.
const FRAME_RADIUS_FACTOR: f32 = 0.44;

fn camera_distance(reach: f32, perspective: f32) -> f32 {
    reach * (1.2 + 9. * (1. - perspective))
}

fn wire_width(size: f32) -> f32 {
    (size / 190.).max(1.6)
}

impl View<'_> {
    fn new<'a>(doc: &'a Document, model: &'a Model3d) -> Option<View<'a>> {
        Self::with_meshes(doc, model, surface::draw::meshes(doc, model))
    }

    fn with_meshes<'a>(
        doc: &'a Document,
        model: &'a Model3d,
        orbital_meshes: Option<Arc<[surface::mesh::Mesh; 2]>>,
    ) -> Option<View<'a>> {
        let center = layout_center(doc, model)?;
        let origin = center.offset(model.offset.x, model.offset.y);
        let mut points = model.points(doc)?;
        let originals = points.len();
        let mut shown = model.shown(doc);
        let molecule_only = model.molecule_only && model.cell.is_some();
        if molecule_only {
            let selected = crystal::molecule_atoms(doc, model, model.include_solvent);
            for (show, id) in shown.iter_mut().zip(
                model
                    .atoms
                    .iter()
                    .map(|a| a.id)
                    .chain(model.hydrogens.iter().map(|h| h.parent)),
            ) {
                *show &= selected.contains(&id);
            }
        }
        let mut ellipsoids = model.thermal_ellipsoids(&points);
        let mut bonds = sticks(doc, model, &shown)?;
        let mut copies = HashMap::new();
        if let Some(cell) = model.cell.as_ref().filter(|_| !molecule_only) {
            let index: HashMap<_, _> = model
                .atoms
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id, i))
                .collect();
            let sites = shown_sites(doc, model);
            let mut indices = vec![];
            for &(id, image) in &sites {
                let &source = index.get(&id)?;
                let i = if image == [0; 3] {
                    source
                } else {
                    let i = points.len();
                    let (symbol, p) = *points.get(source)?;
                    points.push((
                        symbol,
                        zip3(p, cell.at(image.map(|v| v as f32)), |p, t| p + t),
                    ));
                    // Invisible copies neither show nor hide the cell's edges.
                    shown.push(*shown.get(source)? && model.copy_opacity > 0.);
                    ellipsoids.push(*ellipsoids.get(source)?);
                    i
                };
                indices.push(i);
                copies.insert((id, image), i);
            }
            if model.style != Style::SpaceFilling {
                let copied = site_bonds(doc, model, &sites)
                    .into_iter()
                    .filter_map(|(a, b, _)| Some((*indices.get(a)?, *indices.get(b)?)))
                    .collect::<Vec<_>>();
                bonds.retain(|&(a, b)| a >= model.atoms.len() || b >= model.atoms.len());
                bonds.extend(copied);
                bonds.retain(|&(a, b)| shown.get(a) == Some(&true) && shown.get(b) == Some(&true));
            }
        }
        let drawn: Vec<_> = points
            .iter()
            .zip(&shown)
            .filter(|(_, shown)| **shown)
            .map(|(p, _)| *p)
            .collect();
        let c = if molecule_only {
            heavy_center(&drawn)
        } else {
            model.center(&points)
        };
        let orbital_snapshot = orbital_meshes
            .is_none()
            .then(|| surface::draw::matching_snapshot(doc, model))
            .flatten();
        let surface_reach = orbital_meshes.as_ref().map_or_else(
            || orbital_snapshot.map_or(0., |(saved, _, _)| saved.reach),
            |meshes| surface::draw::reach(meshes, c),
        );
        // The bounding sphere holds the cell and its labels too.
        let reach = if model.style == Style::Ellipsoids {
            points
                .iter()
                .zip(&shown)
                .zip(&ellipsoids)
                .filter(|((_, shown), _)| **shown)
                .map(|(((symbol, p), _), e)| {
                    length(sub(*p, c))
                        + e.as_ref()
                            .map_or_else(|| model.style.atom_radius(symbol), Ellipsoid::radius)
                })
                .fold(0.01, f32::max)
        } else {
            reach(&drawn, c, model.style)
        }
        .max(if molecule_only {
            0.
        } else {
            model.cell_reach(doc, c)
        })
        // A surface lies wholly inside the reach, so the camera stays out of it.
        .max(surface_reach);
        let shells = polyhedron_view::Shells::new(doc, model, c, &copies, &mut shown, &mut bonds);
        let reach = reach.max(shells.as_ref().map_or(0., |s| s.reach));
        Some(View {
            center: c,
            rotated: points
                .iter()
                .map(|(_, p)| rotate(model.rotation, sub(*p, c)))
                .collect(),
            symbols: points.into_iter().map(|(s, _)| s).collect(),
            shown,
            originals,
            solid: if model.copy_opacity < 1. {
                originals
            } else {
                usize::MAX
            },
            copies,
            shells,
            bonds,
            style: model.style,
            ellipsoids: ellipsoids
                .into_iter()
                .map(|e| e.map(|e| e.rotated(model.rotation)))
                .collect(),
            reach,
            origin,
            scale: FRAME_RADIUS_FACTOR * model.size / reach,
            camera: camera_distance(reach, model.perspective),
            perspective: model.perspective,
            wire: wire_width(model.size),
            orbital_meshes,
            orbital_snapshot,
        })
    }
    /// Drawing point and perspective factor of a rotated point.
    fn project(&self, p: [f32; 3]) -> (Point, f32) {
        let (offset, f) = self.project_offset(p);
        (self.origin.offset(offset.x, offset.y), f)
    }

    fn project_offset(&self, p: [f32; 3]) -> (Point, f32) {
        let f = if self.perspective > 0. {
            self.camera / (self.camera - p[2])
        } else {
            1.
        };
        (Point::new(p[0] * self.scale * f, -p[1] * self.scale * f), f)
    }
    /// Add the conformers for painting after the model's own view is set up.
    fn append_overlays(
        &mut self,
        doc: &Document,
        model: &Model3d,
        bonds: &mut Vec<(usize, usize)>,
    ) -> Option<()> {
        let originals = self.originals;
        let mut geometries = model
            .overlay
            .iter()
            .filter(|p| p.len() == originals)
            .peekable();
        if geometries.peek().is_none() {
            return Some(());
        }
        let sticks = sticks(doc, model, &self.shown)?;
        for geometry in geometries {
            let start = self.rotated.len();
            self.symbols.extend_from_within(..originals);
            self.shown.extend_from_within(..originals);
            self.ellipsoids.resize(start + originals, None);
            self.rotated.resize(start + originals, [0.; 3]);
            for (i, &p) in geometry.iter().enumerate() {
                let index = model.frame_atom_order.get(i).copied().unwrap_or(i);
                *self.rotated.get_mut(start + index)? = rotate(model.rotation, sub(p, self.center));
            }
            bonds.extend(sticks.iter().map(|&(a, b)| (start + a, start + b)));
        }
        Some(())
    }
    /// Unit direction from a point toward the viewer in the rotated frame.
    fn eye(&self, point: [f32; 3]) -> [f32; 3] {
        if self.perspective > 0. {
            let eye = sub([0., 0., self.camera], point);
            let distance = length(eye);
            eye.map(|v| v / distance)
        } else {
            [0., 0., 1.]
        }
    }
    /// Index, projected centre and radius of each drawn ball.
    fn balls(&self) -> impl Iterator<Item = (usize, Point, f32)> + '_ {
        self.symbols
            .iter()
            .zip(&self.rotated)
            .enumerate()
            .filter(|(i, _)| self.shown.get(*i) == Some(&true))
            .map(|(i, (s, p))| {
                let (q, f) = self.project(*p);
                let radius = self
                    .ellipsoids
                    .get(i)
                    .and_then(Option::as_ref)
                    .map_or_else(|| self.style.atom_radius(s), Ellipsoid::radius);
                (i, q, radius * self.scale * f)
            })
    }
    /// Move each point a fraction `e` of the way from its flat start: a drawing
    /// atom's place in the 2D drawing, wherever the frame is, or for a
    /// force-field hydrogen its parent's.
    fn morph(&mut self, doc: &Document, model: &Model3d, e: f32) {
        let origin = self.origin;
        let flat = |id| {
            doc.atom(id).map_or([0.; 3], |a| {
                [
                    (a.position.x - origin.x) / self.scale,
                    -(a.position.y - origin.y) / self.scale,
                    0.,
                ]
            })
        };
        let sources = model.geometry_sources();
        let parents = model.hydrogens.iter().map(|h| {
            if model.generated.is_some() {
                sources.get(h.parent as usize).copied().flatten()
            } else {
                Some(h.parent)
            }
        });
        let starts = sources
            .iter()
            .copied()
            .chain(parents)
            .map(|source| source.map_or([0.; 3], flat));
        for (p, start) in self.rotated.iter_mut().zip(starts) {
            *p = mix(start, *p, e);
        }
    }
    fn bounds(&self) -> (Point, Point) {
        frame_square(self.origin, self.half_side())
    }

    fn half_side(&self) -> f32 {
        projected_half_side(
            self.reach * self.scale,
            self.reach / self.camera,
            self.perspective,
            self.style,
            self.wire,
        )
    }
}

fn frame_square(origin: Point, half: f32) -> (Point, Point) {
    (origin.offset(-half, -half), origin.offset(half, half))
}

fn projected_half_side(radius: f32, ratio: f32, perspective: f32, style: Style, wire: f32) -> f32 {
    // Seen from the camera, a sphere spans r / √(1 − (r/c)²) on the plane
    // through its centre. An isolated wireframe dot extends one line farther.
    let spread = if perspective > 0. {
        1. / (1. - ratio * ratio).sqrt()
    } else {
        1.
    };
    let dot = if style == Style::Wireframe { wire } else { 0. };
    radius * spread + dot
}

/// Rotation-independent layout for interactive editors. The original atoms
/// come first, followed by any display-only periodic copies. Distances are Å.
pub struct InteractionGeometry {
    pub bounds: (Point, Point),
    pub center: [f32; 3],
    pub reach: f32,
    pub scale: f32,
    pub sites: Vec<InteractionSite>,
    bonds: Vec<(usize, usize)>,
    copies: HashMap<(u64, [i32; 3]), usize>,
    shells: Option<Arc<polyhedron_view::Shells>>,
    origin: Point,
    orbital_meshes: Option<Arc<[surface::mesh::Mesh; 2]>>,
}

/// View framing retained across coordinate edits. Site visibility, periodic
/// copies and bond topology always come from the current geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionFrame {
    bounds: (Point, Point),
    center: [f32; 3],
    reach: f32,
    scale: f32,
    origin: Point,
}

pub struct InteractionSite {
    symbol: String,
    pub source: usize,
    pub offset: [f32; 3],
    pub radius: f32,
    pub visible: bool,
}

/// Reuse the renderer's visibility, bond topology and framing during a drag.
/// An editor only needs to supply the current coordinates and camera.
pub fn interaction_geometry(doc: &Document, model: &Model3d) -> Option<InteractionGeometry> {
    interaction_geometry_from_view(model, View::new(doc, model)?)
}

/// Frame one orbital together with the editor's explicit atoms. The caller
/// supplies the resting and turning meshes for the displayed coordinates in
/// ångströms. The transient model's `surface` sets the look and phase colours.
pub fn interaction_geometry_with_surface(
    doc: &Document,
    model: &Model3d,
    meshes: Arc<[surface::mesh::Mesh; 2]>,
) -> Option<InteractionGeometry> {
    let show = model.surface.is_some()
        && model.cell.is_none()
        && surface::draw::supports_style(model.style);
    interaction_geometry_from_view(
        model,
        View::with_meshes(doc, model, show.then_some(meshes))?,
    )
}

fn interaction_geometry_from_view(model: &Model3d, view: View<'_>) -> Option<InteractionGeometry> {
    let mut sites: Vec<_> = view
        .symbols
        .iter()
        .zip(&view.shown)
        .enumerate()
        .map(|(source, (symbol, &visible))| InteractionSite {
            source,
            offset: [0.; 3],
            radius: view.style.atom_radius(symbol),
            symbol: (*symbol).to_owned(),
            visible,
        })
        .collect();
    if let Some(cell) = &model.cell {
        let index: HashMap<_, _> = model
            .atoms
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i))
            .collect();
        for ((id, image), i) in &view.copies {
            let site = sites.get_mut(*i)?;
            site.source = *index.get(id)?;
            site.offset = cell.at(image.map(|v| v as f32));
        }
    }
    Some(InteractionGeometry {
        bounds: view.bounds(),
        center: view.center,
        reach: view.reach,
        scale: view.scale,
        sites,
        bonds: view.bonds,
        copies: view.copies,
        shells: view.shells,
        origin: view.origin,
        orbital_meshes: view.orbital_meshes,
    })
}

impl InteractionGeometry {
    pub fn frame(&self) -> InteractionFrame {
        InteractionFrame {
            bounds: self.bounds,
            center: self.center,
            reach: self.reach,
            scale: self.scale,
            origin: self.origin,
        }
    }

    pub fn set_frame(&mut self, frame: InteractionFrame) {
        self.bounds = frame.bounds;
        self.center = frame.center;
        self.reach = frame.reach;
        self.scale = frame.scale;
        self.origin = frame.origin;
    }

    /// Repaint a Studio model after a rigid turn or coordinate edit. Keep the
    /// interaction frame fixed so moving one atom cannot move all the others.
    /// Rebuild the geometry when a coordinate edit invalidates its orbital.
    pub fn primitives(&self, doc: &Document, model: &Model3d) -> Option<Vec<Primitive>> {
        self.primitives_with_occluders(doc, model, None)
    }

    /// Collect the opaque atom discs and bond rails of this pose for depth-tested
    /// overlays. Coordinates are projected Å about the model center, with screen
    /// Y down and Z toward the viewer. All three axes use the perspective factor.
    pub fn primitives_with_occluders(
        &self,
        doc: &Document,
        model: &Model3d,
        occluders: Option<&mut Vec<surface::visible::Occluder>>,
    ) -> Option<Vec<Primitive>> {
        let mut rotated = Vec::with_capacity(self.sites.len());
        let mut symbols = Vec::with_capacity(self.sites.len());
        for site in &self.sites {
            let atom = model.atoms.get(site.source)?;
            let xyz = zip3(atom.xyz, site.offset, |p, t| p + t);
            rotated.push(rotate(model.rotation, sub(xyz, self.center)));
            symbols.push(site.symbol.as_str());
        }
        let originals = model.atoms.len();
        let view = View {
            center: self.center,
            symbols,
            rotated,
            shown: self.sites.iter().map(|s| s.visible).collect(),
            originals,
            solid: if model.copy_opacity < 1. {
                originals
            } else {
                usize::MAX
            },
            copies: self.copies.clone(),
            shells: self.shells.clone(),
            bonds: self.bonds.clone(),
            style: model.style,
            ellipsoids: vec![None; self.sites.len()],
            reach: self.reach,
            origin: self.origin,
            scale: self.scale,
            camera: camera_distance(self.reach, model.perspective),
            perspective: model.perspective,
            wire: wire_width(model.size),
            orbital_meshes: self.orbital_meshes.clone(),
            orbital_snapshot: None,
        };
        let mut out = vec![];
        paint_model(doc, model, view, 1., &mut out, occluders)?;
        Some(out)
    }
}

/// Each atom's place in the model's view as it is turned now, in ångström
/// about the model's centre: x to the right, y up and z toward the viewer.
pub fn viewed(doc: &Document, model: &Model3d) -> Vec<(u64, [f32; 3])> {
    let points = model.points(doc).unwrap_or_default();
    let center = model.center(&points);
    model
        .atoms
        .iter()
        .zip(model.geometry_sources())
        .filter_map(|(a, source)| Some((source?, rotate(model.rotation, sub(a.xyz, center)))))
        .collect()
}

/// Where points in the model's own coordinates (ångström, as its atoms'
/// `xyz`) are drawn now, in drawing units, or `None` without a linked source.
pub fn project(doc: &Document, model: &Model3d, points: &[[f32; 3]]) -> Option<Vec<Point>> {
    let view = View::new(doc, model)?;
    Some(
        points
            .iter()
            .map(|p| view.project(rotate(model.rotation, sub(*p, view.center))).0)
            .collect(),
    )
}

/// The frame's top-left and bottom-right corners in drawing units: a square
/// that holds the model in every rotation, or `None` without a linked source.
pub fn frame(doc: &Document, model: &Model3d) -> Option<(Point, Point)> {
    Some(frame_at(frame_origin(doc, model)?, model))
}

fn frame_at(origin: Point, model: &Model3d) -> (Point, Point) {
    // Scale is inversely proportional to reach, and camera distance is
    // proportional to reach. Use a unit sphere to measure the frame without
    // constructing meshes or generating periodic copies.
    let half = projected_half_side(
        FRAME_RADIUS_FACTOR * model.size,
        1. / camera_distance(1., model.perspective),
        model.perspective,
        model.style,
        wire_width(model.size),
    );
    frame_square(origin, half)
}

/// The reach (Å) the model's view is drawn at: its style's balls and its
/// orbital surface, unlike [`Model3d::reach`].
pub fn view_reach(doc: &Document, model: &Model3d) -> Option<f32> {
    Some(View::new(doc, model)?.reach)
}

/// [`frame`] grown by the model's orbital panels and their captions.
pub fn frame_with_panels(doc: &Document, model: &Model3d) -> Option<(Point, Point)> {
    Some(include_panels(doc, model, frame(doc, model)?))
}

fn include_panels(doc: &Document, model: &Model3d, (mut lo, mut hi): InkBox) -> InkBox {
    let legend = cube_legend(doc, model, (lo, hi));
    if !legend.is_empty() {
        let (a, b) = crate::scene::bounds(&legend);
        lo = Point::new(lo.x.min(a.x), lo.y.min(a.y));
        hi = Point::new(hi.x.max(b.x), hi.y.max(b.y));
    }
    for (small, caption) in panels(doc, model) {
        let boxes = [
            frame(doc, &small),
            model
                .show_panel_labels
                .then(|| crate::scene::bounds(std::slice::from_ref(&caption))),
        ];
        for (a, b) in boxes.into_iter().flatten() {
            lo = Point::new(lo.x.min(a.x), lo.y.min(a.y));
            hi = Point::new(hi.x.max(b.x), hi.y.max(b.y));
        }
    }
    (lo, hi)
}

/// The frame's corners, clockwise from the top left.
pub fn frame_corners(doc: &Document, model: &Model3d) -> Option<[Point; 4]> {
    let (lo, hi) = frame(doc, model)?;
    Some([lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)])
}

/// The centre of the molecule's 2D atoms, which the frame's offset is from.
fn layout_center(doc: &Document, model: &Model3d) -> Option<Point> {
    layout_bounds(doc, model).map(bounds_center)
}

fn bounds_center((lo, hi): InkBox) -> Point {
    Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.)
}

fn point_bounds(mut points: impl Iterator<Item = Point>) -> Option<InkBox> {
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| {
        (
            Point::new(lo.x.min(p.x), lo.y.min(p.y)),
            Point::new(hi.x.max(p.x), hi.y.max(p.y)),
        )
    }))
}

fn layout_bounds(doc: &Document, model: &Model3d) -> Option<InkBox> {
    if model.linked_atoms.len() < INDEX_ATOMS {
        return point_bounds(
            model
                .linked_atoms
                .iter()
                .filter_map(|&id| doc.atom(id).map(|a| a.position)),
        );
    }
    let linked = model.ids();
    point_bounds(
        doc.atoms
            .iter()
            .filter(|a| linked.contains(&a.id))
            .map(|a| a.position),
    )
}

type InkBox = (Point, Point);

/// Measure a batch of [frames](frame) in the same drawing. Index source
/// positions only after enough lookups to make a scan worthwhile.
pub fn frame_lookup(doc: &Document) -> impl FnMut(&Model3d) -> Option<(Point, Point)> + '_ {
    let mut visited = 0;
    let positions = std::cell::LazyCell::new(|| {
        doc.atoms
            .iter()
            .map(|a| (a.id, a.position))
            .collect::<HashMap<_, _>>()
    });
    move |model| {
        visited += model.linked_atoms.len();
        if visited < INDEX_ATOMS || doc.models.len() == 1 {
            return frame(doc, model);
        }
        let bounds = point_bounds(
            model
                .linked_atoms
                .iter()
                .filter_map(|id| positions.get(id).copied()),
        )?;
        let origin = bounds_center(bounds).offset(model.offset.x, model.offset.y);
        Some(frame_at(origin, model))
    }
}

mod reaction_row;
pub use reaction_row::{place_reaction_row, zero_order_obstacles};

/// Show the molecule of model `index` as `display`; returns whether it changed.
/// Show both to the right when there is room, otherwise below the scheme,
/// leaving a bond length between the model and nearby drawing ink. A manually
/// placed frame keeps its offset while both views remain shown.
pub fn set_display(doc: &mut Document, index: usize, display: Display) -> bool {
    let Some(model) = doc.models.get(index) else {
        return false;
    };
    let Some((_, hi)) = layout_bounds(doc, model) else {
        return false;
    };
    let previous = model.display;
    // Leaving the place beside the drawing centres the frame on it again;
    // otherwise the frame stays where it is.
    let offset = match display {
        Display::Both if model.display == Display::Both && model.manual_frame => model.offset,
        Display::Both => {
            let centered = Model3d {
                offset: Point::default(),
                ..model.clone()
            };
            let Some((start, end)) = frame_with_panels(doc, &centered) else {
                return false;
            };
            // Once the frame is valid, reveal its 2D ink for measurement.
            // The selected frame itself is excluded from the obstacles.
            if let Some(current) = doc.models.get_mut(index) {
                current.display = Display::Both;
            }
            let (molecule, obstacles) = placement_bounds(doc, index, &centered);
            let right = molecule.map_or(hi.x, |(_, hi)| hi.x);
            let bond = doc.drawing_style.bond_length_world;
            let mut offset = Point::new(right + bond - start.x, 0.);
            let overlaps = |offset: Point, (lo, hi): InkBox| {
                let margin = bond / 4.;
                start.x + offset.x - margin < hi.x
                    && end.x + offset.x + margin > lo.x
                    && start.y + offset.y - margin < hi.y
                    && end.y + offset.y + margin > lo.y
            };
            if obstacles.iter().any(|&bounds| overlaps(offset, bounds)) {
                let ink_bottom = molecule.map_or(hi.y, |(_, hi)| hi.y);
                offset = Point::new(0., ink_bottom + bond - start.y);
                // Each move clears at least one obstacle permanently.
                for _ in 0..=obstacles.len() {
                    let Some(lowest) = obstacles
                        .iter()
                        .copied()
                        .filter(|&bounds| overlaps(offset, bounds))
                        .map(|(_, hi)| hi.y)
                        .reduce(f32::max)
                    else {
                        break;
                    };
                    offset.y = lowest + bond - start.y;
                }
            }
            offset
        }
        _ if model.display == Display::Both => Point::default(),
        Display::TwoD | Display::ThreeD => model.offset,
    };
    let Some(model) = doc.models.get_mut(index) else {
        return false;
    };
    let changed = previous != display || model.offset != offset;
    if previous == Display::Both && display != Display::Both {
        model.manual_frame = false;
    }
    model.display = display;
    model.offset = offset;
    if changed {
        require_version(doc);
    }
    changed
}

/// Measure molecules and drawing objects together, with this model's own
/// molecule and linked captions kept apart from the obstacles.
fn placement_bounds(
    doc: &Document,
    index: usize,
    model: &Model3d,
) -> (Option<InkBox>, Vec<InkBox>) {
    let sources = model.ids();
    let mut remaining: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    let mut adjacent: HashMap<u64, Vec<u64>> = HashMap::new();
    for bond in &doc.bonds {
        adjacent.entry(bond.a).or_default().push(bond.b);
        adjacent.entry(bond.b).or_default().push(bond.a);
    }
    let mut own = Vec::new();
    let mut selections = Vec::new();
    for atom in &doc.atoms {
        if !remaining.remove(&atom.id) {
            continue;
        }
        let mut component = vec![atom.id];
        let mut pending = vec![atom.id];
        while let Some(id) = pending.pop() {
            for &other in adjacent.get(&id).into_iter().flatten() {
                if remaining.remove(&other) {
                    component.push(other);
                    pending.push(other);
                }
            }
        }
        if component.iter().any(|id| sources.contains(id)) {
            own.extend(component);
        } else {
            selections.push(component);
        }
    }
    let own = crate::molecule_names::include_annotations(doc, &own);
    let own_ids: HashSet<_> = own.iter().copied().collect();
    selections.insert(0, own);
    selections.extend(
        doc.arrows
            .iter()
            .map(|a| a.id)
            .chain(doc.graphics.iter().map(|g| g.id))
            .chain(doc.annotations.iter().map(|a| a.id))
            .filter(|id| !own_ids.contains(id))
            .map(|id| vec![id]),
    );
    let measured = crate::scene::selections_ink_bounds(doc, &selections);
    let molecule = measured.first().copied().flatten();
    let mut obstacles: Vec<_> = measured.into_iter().skip(1).flatten().collect();
    let mut bounds = frame_lookup(doc);
    obstacles.extend(
        doc.models
            .iter()
            .enumerate()
            .filter(|(i, model)| *i != index && model.display != Display::TwoD)
            .filter_map(|(_, model)| Some(include_panels(doc, model, bounds(model)?))),
    );
    // A disconnected crystal's atoms belong to separate selections, so their
    // individual bounds omit the whole cell and its repeat copies.
    for (_, model) in doc.models.iter().enumerate().filter(|(i, model)| {
        *i != index && model.display != Display::ThreeD && model.cell.is_some()
    }) {
        let cells = flat_cells(std::slice::from_ref(model), doc);
        let ink = [cells.behind, cells.front, cells.above].concat();
        if !ink.is_empty() {
            obstacles.push(crate::scene::bounds(&ink));
        }
    }
    (molecule, obstacles)
}

pub(crate) fn needs_polyhedra(models: &[Model3d]) -> bool {
    models
        .iter()
        .any(|model| !model.polyhedra.off() || model.polyhedra_centers.is_some())
}

/// The document version a drawing's models need: none without models,
/// [`crate::document::CRYSTAL_POLYHEDRA`] with coordination shell settings,
/// [`crate::document::CROSSING_BOND_ORDERS`] for double or triple bonds between cells,
/// [`crate::document::ENCOUNTER_COMPLEXES`] for a 2→2 search's encounter
/// complex, [`crate::document::COMPUTED_ESP`] for computed ESP surfaces,
/// [`crate::document::CUBE_SURFACES`] for sampled cube fields,
/// [`crate::document::MODEL_POLISH`] for generated chemistry or label settings,
/// [`crate::document::ORTEP`] for thermal ellipsoid settings,
/// [`crate::document::CRYSTALS`] for imported cells or sites, else
/// [`crate::document::MODELS_3D`].
pub fn required_version(models: &[Model3d]) -> Option<u32> {
    if needs_polyhedra(models) {
        return Some(crate::document::CRYSTAL_POLYHEDRA);
    }
    if crystal::needs_crossing_orders(models) {
        return Some(crate::document::CROSSING_BOND_ORDERS);
    }
    if models.iter().any(|model| model.encounter.is_some()) {
        return Some(crate::document::ENCOUNTER_COMPLEXES);
    }
    if models
        .iter()
        .filter_map(|model| model.volume.as_ref())
        .any(|volume| volume.computed.is_some())
    {
        return Some(crate::document::COMPUTED_ESP);
    }
    if models.iter().any(|model| model.volume.is_some()) {
        return Some(crate::document::CUBE_SURFACES);
    }
    if models.iter().any(Model3d::needs_polish_version) {
        return Some(crate::document::MODEL_POLISH);
    }
    if models.iter().any(Model3d::needs_ortep) {
        return Some(crate::document::ORTEP);
    }
    let crystal = models
        .iter()
        .any(|m| m.cell.is_some() || !m.sites.is_empty());
    match (models.is_empty(), crystal) {
        (true, _) => None,
        (false, true) => Some(crate::document::CRYSTALS),
        (false, false) => Some(crate::document::MODELS_3D),
    }
}

/// Raise `doc` to the version its models need.
pub fn require_version(doc: &mut Document) {
    if let Some(version) = required_version(&doc.models) {
        doc.require_version(version);
    }
}

/// Show model `index`'s molecule in its drawn layout again, if it was
/// flattened; returns whether the drawing changed. The frame stays put.
pub fn restore_drawing(doc: &mut Document, index: usize) -> bool {
    let origin = doc.models.get(index).and_then(|m| frame_origin(doc, m));
    let Some(model) = doc.models.get_mut(index) else {
        return false;
    };
    let Some(drawn) = model.drawn.take() else {
        return false;
    };
    let model = model.clone();
    drawn.restore(doc, &model);
    if let Some(origin) = origin {
        keep_place(doc, index, origin);
    }
    true
}

/// The centre of the model's frame, in drawing units.
pub fn frame_origin(doc: &Document, model: &Model3d) -> Option<Point> {
    let center = layout_center(doc, model)?;
    Some(center.offset(model.offset.x, model.offset.y))
}

/// Keep model `index`'s frame centred on `origin` after its 2D atoms moved,
/// as when flattening or restoring the drawing. Automatic frames beside the
/// drawing are placed beside the moved drawing again; manual frames stay put.
pub fn keep_place(doc: &mut Document, index: usize, origin: Point) {
    let Some(model) = doc.models.get(index) else {
        return;
    };
    if model.display == Display::Both && !model.manual_frame {
        set_display(doc, index, Display::Both);
        return;
    }
    let Some(center) = layout_center(doc, model) else {
        return;
    };
    if let Some(model) = doc.models.get_mut(index) {
        model.offset = Point::new(origin.x - center.x, origin.y - center.y);
    }
}

/// The selected molecule: the whole connected component of the selected atoms
/// when they all belong to one, in document order.
pub fn selected_molecule(doc: &Document, selected: &[u64]) -> Option<Vec<u64>> {
    if selected.is_empty() {
        return None;
    }
    let ids: HashSet<_> = doc.atoms.iter().map(|atom| atom.id).collect();
    let atoms: Vec<_> = doc
        .expand_abbreviation_selection(selected)
        .into_iter()
        .filter(|id| ids.contains(id))
        .collect();
    let first = *atoms.first()?;
    // A model retains its own source links until Update, including after a
    // split or join, so its frame still selects that model's atoms.
    let component = doc
        .models
        .iter()
        .find(|model| {
            // Reject unrelated models without allocating their ID sets.
            if !model.contains(first) {
                return false;
            }
            if atoms.len() == 1 || atoms == model.linked_atoms {
                return true;
            }
            let linked = model.ids();
            atoms.iter().all(|id| linked.contains(id))
        })
        .map_or_else(
            || crate::molecule_names::component(doc, first),
            |model| model.linked_ids(doc),
        );
    let members: HashSet<_> = component.iter().copied().collect();
    atoms
        .iter()
        .all(|id| members.contains(id))
        .then_some(component)
}

/// [`selected_molecule`] when the selection is all of it and nothing else
/// but its name.
pub fn whole_molecule(doc: &Document, selected: &[u64]) -> Option<Vec<u64>> {
    let atoms = selected_molecule(doc, selected)?;
    let expanded = doc.expand_abbreviation_selection(selected);
    if expanded == atoms {
        return Some(atoms);
    }
    let expanded: HashSet<_> = expanded.into_iter().collect();
    if !atoms.iter().all(|id| expanded.contains(id)) {
        return None;
    }
    let named: HashSet<_> = crate::molecule_names::include_annotations(doc, &atoms)
        .into_iter()
        .collect();
    expanded.is_subset(&named).then_some(atoms)
}

/// The atoms of the models whose frame, or one of whose orbital panels,
/// contains `p`, topmost first.
pub fn frame_hit(doc: &Document, p: Point) -> Option<Vec<u64>> {
    let mut bounds = frame_lookup(doc);
    let mut inside = |m: &Model3d| {
        bounds(m)
            .is_some_and(|(lo, hi)| (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y))
    };
    // Topmost first, each model with its panels, as they are painted.
    doc.models
        .iter()
        .rev()
        .filter(|m| m.display != Display::TwoD)
        .find(|m| inside(m) || panels(doc, m).iter().any(|(small, _)| inside(small)))
        .map(|m| m.linked_ids(doc))
}

/// The topmost shown model whose frame, shrunk by `inset` on every side,
/// contains `p`.
pub fn model_at(doc: &Document, p: Point, inset: f32) -> Option<&Model3d> {
    let mut bounds = frame_lookup(doc);
    doc.models
        .iter()
        .rev()
        .filter(|m| m.display != Display::TwoD)
        .find(|m| {
            bounds(m).is_some_and(|(lo, hi)| {
                (lo.x + inset..=hi.x - inset).contains(&p.x)
                    && (lo.y + inset..=hi.y - inset).contains(&p.y)
            })
        })
}

// A frame pick normally hits its first link. Only index a large
// selection after a miss, then reuse the set across the remaining models.
fn intersects_selection(ids: &[u64]) -> impl FnMut(&Model3d) -> bool + '_ {
    let mut selected: Option<HashSet<u64>> = None;
    move |model| {
        if ids.len() < INDEX_ATOMS {
            return ids.iter().any(|&id| model.contains(id));
        }
        if selected.is_none() && ids.first().is_some_and(|&id| model.contains(id)) {
            return true;
        }
        let selected = selected.get_or_insert_with(|| ids.iter().copied().collect());
        model.linked_atoms.iter().any(|id| selected.contains(id))
    }
}

/// Whether the selection includes a molecule whose model is shown (3D or
/// both), which the selection box must not scale as a drawing.
pub fn shows_3d(doc: &Document, ids: &[u64]) -> bool {
    doc.models
        .iter()
        .filter(|m| m.display != Display::TwoD)
        .any(intersects_selection(ids))
}

/// Whether every selected object is an atom of a shown model, so that corner
/// handles resize the models' frames with [`resize`].
pub fn only_shown(doc: &Document, ids: &[u64]) -> bool {
    if ids.is_empty() {
        return false;
    }
    let shown = doc.models.iter().filter(|m| m.display != Display::TwoD);
    if ids.len() < INDEX_ATOMS {
        return ids.iter().all(|id| shown.clone().any(|m| m.contains(*id)));
    }
    let linked: HashSet<_> = shown.flat_map(|m| m.linked_atoms.iter().copied()).collect();
    ids.iter().all(|id| linked.contains(id))
}

/// Move the frames shown beside the 2D drawings among `ids` by `delta`, in
/// drawing units. The linked atoms, stored geometry, view and calculation
/// results stay unchanged. Panels follow their model's frame. Later moves of
/// the linked 2D atoms still carry the model, as its offset remains relative.
pub fn translate(doc: &mut Document, ids: &[u64], delta: Point) {
    if !delta.is_finite() || delta == Point::default() {
        return;
    }
    let mut intersects = intersects_selection(ids);
    for model in &mut doc.models {
        if model.display == Display::Both && intersects(model) {
            model.offset = model.offset.offset(delta.x, delta.y);
            model.manual_frame = true;
        }
    }
}

/// Scale the frames of the shown models among `ids` by `scale` about `pivot`,
/// as a corner handle does. The 2D drawings and the views stay.
pub fn resize(doc: &mut Document, ids: &[u64], pivot: Point, scale: f32) {
    if !scale.is_finite() || scale <= 0. {
        return;
    }
    let mut intersects = intersects_selection(ids);
    for index in 0..doc.models.len() {
        let Some(model) = doc.models.get(index) else {
            continue;
        };
        if model.display == Display::TwoD || !intersects(model) {
            continue;
        }
        let Some(center) = layout_center(doc, model) else {
            continue;
        };
        // Every frame point is the origin plus a multiple of the size.
        let size = (model.size * scale).clamp(1., 1e5);
        if size == model.size {
            continue;
        }
        let s = size / model.size;
        let origin = center.offset(model.offset.x, model.offset.y);
        let moved = Point::new(
            pivot.x + (origin.x - pivot.x) * s,
            pivot.y + (origin.y - pivot.y) * s,
        );
        if let Some(model) = doc.models.get_mut(index) {
            model.size = size;
            model.offset = Point::new(moved.x - center.x, moved.y - center.y);
            if model.display == Display::Both {
                model.manual_frame = true;
            }
        }
    }
}

/// Turn the model of atom `id` to the unit quaternion `rotation`; returns
/// whether it changed.
pub fn set_rotation(doc: &mut Document, id: u64, rotation: [f32; 4]) -> bool {
    let norm = rotation.iter().map(|v| v * v).sum::<f32>();
    let Some(model) = doc.models.iter_mut().find(|m| m.contains(id)) else {
        return false;
    };
    if !rotation.iter().all(|v| v.is_finite()) || (norm - 1.).abs() > 1e-3 {
        return false;
    }
    let changed = model.rotation != rotation;
    if changed {
        model.rotation = rotation;
        model.along = None;
    }
    changed
}

/// `rotation` turned by a drag of `dx`, `dy` screen pixels, 0.01 radian per
/// pixel as in the prototype: about the screen's vertical and horizontal axes,
/// or with `roll` about the view axis.
pub fn turn(rotation: [f32; 4], dx: f32, dy: f32, roll: bool) -> [f32; 4] {
    let axis = |angle: f32, i: usize| {
        let (s, c) = (angle / 2.).sin_cos();
        let mut q = [c, 0., 0., 0.];
        if let Some(v) = q.get_mut(i + 1) {
            *v = s;
        }
        q
    };
    let step = if roll {
        axis(-dx * 0.01, 2)
    } else {
        compose(axis(dx * 0.01, 1), axis(dy * 0.01, 0))
    };
    let q = compose(step, rotation);
    let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !n.is_finite() || n < 1e-6 {
        return rotation;
    }
    q.map(|v| v / n)
}

/// Turn each shown model (3D or both) that holds one of `ids` by a tilt of
/// `degrees` about the screen's horizontal (`around_x`) or vertical axis, in
/// the same sense as [`crate::projection::tilt`] turns a 2D drawing and as a
/// drag of [`turn`] does: a positive X tilt sends the top away, a positive Y
/// tilt the right side.
pub fn tilt(doc: &mut Document, ids: &[u64], degrees: f32, around_x: bool) {
    // `turn` takes screen pixels of 0.01 radian; screen y points down.
    let pixels = degrees.to_radians() * 100.;
    let (dx, dy) = if around_x {
        (0., -pixels)
    } else {
        (pixels, 0.)
    };
    for model in doc
        .models
        .iter_mut()
        .filter(|m| m.display != Display::TwoD && ids.iter().any(|id| m.contains(*id)))
    {
        model.rotation = turn(model.rotation, dx, dy, false);
    }
}

/// Roll each model shown only in 3D that holds one of `ids` by `degrees`
/// about the view axis, clockwise on screen as the rotation handle, Rotate and
/// the Rotate field turn a 2D drawing. The frame stays where it is.
pub fn roll(doc: &mut Document, ids: &[u64], degrees: f32) {
    if !degrees.is_finite() || degrees % 360. == 0. {
        return;
    }
    // `turn` takes screen pixels of 0.01 radian; a positive roll is clockwise.
    let pixels = (degrees % 360.).to_radians() * 100.;
    for model in doc
        .models
        .iter_mut()
        .filter(|m| m.display == Display::ThreeD && ids.iter().any(|id| m.contains(*id)))
    {
        model.rotation = turn(model.rotation, pixels, 0., true);
    }
}

/// The rotation `b`, then `a`.
fn compose(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [aw, ax, ay, az] = a;
    let [bw, bx, by, bz] = b;
    [
        aw * bw - ax * bx - ay * by - az * bz,
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
    ]
}

pub fn validate(doc: &Document) -> Result<(), String> {
    let mut cube_samples = 0;
    for volume in doc.models.iter().filter_map(|m| m.volume.as_ref()) {
        volume.validate()?;
        if volume.computed.is_some() && doc.version < crate::document::COMPUTED_ESP {
            return Err(format!(
                "Computed ESP surfaces need document version {} or later",
                crate::document::COMPUTED_ESP
            ));
        }
        cube_samples += volume.sample_count();
        if cube_samples > surface::volume::MAX_DRAWING_VALUES {
            return Err("The drawing has reached its cube sample limit".into());
        }
    }
    if cube_samples > 0 && doc.version < crate::document::CUBE_SURFACES {
        return Err(format!(
            "Cube surfaces need document version {} or later",
            crate::document::CUBE_SURFACES
        ));
    }
    if doc.models.is_empty() {
        return Ok(());
    }
    // Raw serde paths skip the version probe; refuse models in older files.
    if doc.version < crate::document::MODELS_3D {
        return Err(format!(
            "3D models need document version {} or later",
            crate::document::MODELS_3D
        ));
    }
    if doc.version < crate::document::CRYSTALS
        && doc
            .models
            .iter()
            .any(|m| m.cell.is_some() || !m.sites.is_empty())
    {
        return Err(format!(
            "Crystal structures need document version {} or later",
            crate::document::CRYSTALS
        ));
    }
    if doc.version < crate::document::CRYSTAL_POLYHEDRA && needs_polyhedra(&doc.models) {
        return Err(format!(
            "Coordination polyhedra need document version {} or later",
            crate::document::CRYSTAL_POLYHEDRA
        ));
    }
    if doc.version < crate::document::CROSSING_BOND_ORDERS
        && crystal::needs_crossing_orders(&doc.models)
    {
        return Err(format!(
            "Double and triple bonds between cells need document version {} or later",
            crate::document::CROSSING_BOND_ORDERS
        ));
    }
    if doc.version < crate::document::ORTEP && doc.models.iter().any(Model3d::needs_ortep) {
        return Err(format!(
            "Thermal ellipsoid settings need document version {} or later",
            crate::document::ORTEP
        ));
    }
    if doc.version < crate::document::MODEL_POLISH
        && doc.models.iter().any(Model3d::needs_polish_version)
    {
        return Err(format!(
            "3D model polish needs document version {} or later",
            crate::document::MODEL_POLISH
        ));
    }
    let finite = |p: &[f32; 3]| p.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE);
    for m in &doc.models {
        let ids: HashSet<_> = m.atoms.iter().map(|a| a.id).collect();
        if m.linked_atoms.is_empty() || m.linked_atoms.len() > MAX_ATOMS {
            return Err("Invalid 3D model".into());
        }
        // Reuse the uniqueness check for each geometry and drawing reference.
        let linked: HashSet<_> = m.linked_atoms.iter().copied().collect();
        let norm = m.rotation.iter().map(|v| v * v).sum::<f32>();
        let count = m.atoms.len() + m.hydrogens.len();
        let permutation = |order: &[usize]| {
            order.len() == count
                && order.iter().all(|&i| i < count)
                && order.iter().collect::<HashSet<_>>().len() == count
        };
        if m.atoms.is_empty()
            || m.atoms.len() > MAX_ATOMS
            || m.hydrogens.len() > m.atoms.len().saturating_mul(4)
            || !m.drawing_seeds.is_empty() && m.drawing_seeds.len() != m.atoms.len()
            || !m.drawing_seed_positions.is_empty()
                && (m.drawing_seed_positions.len() != m.drawing_seeds.len()
                    || !m.drawing_seed_positions.iter().all(finite))
            || !m.frame_atom_order.is_empty()
                && (!m.is_file_derived() || !permutation(&m.frame_atom_order))
            || !m.studio_atom_order.is_empty() && !permutation(&m.studio_atom_order)
            || ids.len() != m.atoms.len()
            || m.atoms.iter().any(|a| !finite(&a.xyz))
            || linked.len() != m.linked_atoms.len()
            || m.seed < 0
            || m.fingerprint
                .as_ref()
                .is_some_and(|s| s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            || m.generated.as_ref().is_some_and(|g| {
                g.sources.len() != m.atoms.len()
                    || g.sources.iter().flatten().any(|id| !linked.contains(id))
                    || m.atoms
                        .iter()
                        .enumerate()
                        .any(|(index, a)| a.id != index as u64)
                    || g.elements.len() != m.atoms.len()
                    || g.elements
                        .iter()
                        .any(|s| s.is_empty() || s.len() > 64 || s.chars().any(char::is_control))
                    || g.bonds.len() > MAX_ATOMS * 8
                    || g.bonds
                        .iter()
                        .any(|[a, b]| a == b || *a >= m.atoms.len() || *b >= m.atoms.len())
            })
            || m.hydrogens
                .iter()
                .any(|h| !ids.contains(&h.parent) || !finite(&h.xyz))
            || m.encounter
                .as_ref()
                .is_some_and(|complex| !complex.indices_valid(count))
            || !m.rotation.iter().all(|v| v.is_finite())
            || (norm - 1.).abs() > 1e-3
            || !m.offset.is_finite()
            || m.offset.x.abs() > 1e6
            || m.offset.y.abs() > 1e6
            || !(1. ..=1e5).contains(&m.size)
            || !(0. ..=1.).contains(&m.depth_fade)
            || !(0. ..=1.).contains(&m.perspective)
            || !crystal::valid(m.cell.as_ref(), &m.sites, &ids)
            || m.notes.len() > 16
            || m.notes.iter().any(|note| {
                note.trim().is_empty() || note.len() > 512 || note.chars().any(char::is_control)
            })
            || !m.repeat.iter().all(|n| (1..=MAX_REPEAT).contains(n))
            || (m.cell.is_none()
                && (!is_one_cell(&m.repeat) || !m.polyhedra.off() || m.polyhedra_centers.is_some()))
            || m.polyhedra_centers.as_ref().is_some_and(|centers| {
                centers.len() > crate::editing::ELEMENTS.len()
                    || centers
                        .iter()
                        .any(|s| !crate::editing::ELEMENTS.contains(&s.as_str()))
                    || centers.iter().collect::<HashSet<_>>().len() != centers.len()
            })
            || !(0. ..=1.).contains(&m.copy_opacity)
            || m.drawn.as_ref().is_some_and(|d| {
                d.atoms.len() > linked.len()
                    || d.atoms.iter().map(|a| a.0).collect::<HashSet<_>>().len() != d.atoms.len()
                    || d.at.is_some_and(|p| !p.is_finite())
                    || d.atoms.iter().any(|(id, p, z, _)| {
                        !linked.contains(id) || !p.is_finite() || !z.is_finite()
                    })
            })
        {
            return Err("Invalid 3D model".into());
        }
    }
    Ok(())
}

/// Prune deleted source atoms from generated links, preserving their stored
/// geometry while any source remains. Imported geometry retains its existing
/// whole-structure deletion behavior.
pub fn prune(doc: &mut Document) {
    crystal::mark_distance_bonds(doc);
    let present: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    doc.models.retain_mut(|model| {
        if model.is_file_derived() {
            return model.atoms.iter().all(|a| present.contains(&a.id));
        }
        prune_sources(model, &present);
        !model.linked_atoms.is_empty()
    });
}

/// Whether the model's atoms are whole molecules: one connected molecule, or
/// several read from a crystal or XYZ file, with no bond leaving them.
fn whole(doc: &Document, model: &Model3d) -> bool {
    let ids = model.ids();
    if ids.is_empty() || ids.iter().any(|id| doc.atom(*id).is_none()) {
        return false;
    }
    doc.bonds
        .iter()
        .all(|b| ids.contains(&b.a) == ids.contains(&b.b))
}

/// Keep surviving generated sources across splits and joins. Imported models
/// retain their whole-structure topology rule.
pub fn retain_whole(doc: &mut Document) {
    crystal::mark_distance_bonds(doc);
    let models = std::mem::take(&mut doc.models);
    doc.models = models
        .into_iter()
        .filter(|model| {
            if model.is_file_derived() {
                whole(doc, model)
            } else {
                model.linked_atoms.iter().any(|id| doc.atom(*id).is_some())
            }
        })
        .collect();
    prune(doc);
}

/// Preserve the conformer while retaining all surviving source links. Legacy
/// geometry acquires its baseline from the chemistry before its first edit.
pub fn reconcile(doc: &mut Document, before: &Document) {
    crystal::inherit_distance_bonds(doc, before);
    let present: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    let models = std::mem::take(&mut doc.models);
    let mut diagram_signatures = Vec::new();
    // Legacy models freeze their original chemistry on the first edit.
    // Partition the *previous* drawing once, before any links are pruned.
    let originals = std::cell::OnceCell::new();
    doc.models = models
        .into_iter()
        .filter_map(|mut model| {
            let previous = before
                .models
                .iter()
                .enumerate()
                .find(|(_, old)| same_geometry(old, &model));
            let old = previous.map(|(_, old)| old);
            if model.is_file_derived() {
                if !whole(doc, &model) {
                    return None;
                }
                if let Some(old) = old {
                    if !crystal_substitution(before, doc, old, &model) {
                        return None;
                    }
                    if model.file_geometry {
                        match e_z_check(before, doc, &model) {
                            EzCheck::Unedited => {}
                            EzCheck::Same => model.notes.retain(|note| note != EZ_UNREAD_NOTE),
                            EzCheck::Changed => return None,
                            // Kept with a warning rather than dropped.
                            EzCheck::Unread => {
                                if model.notes.len() < 16
                                    && !model.notes.iter().any(|note| note == EZ_UNREAD_NOTE)
                                {
                                    model.notes.push(EZ_UNREAD_NOTE.into());
                                }
                            }
                        }
                    }
                }
                return Some(model);
            }
            if model.fingerprint.is_none() || model.generated.is_none() {
                let baseline = previous.map(|(index, old)| {
                    let parts = originals.get_or_init(|| {
                        crate::molecule_names::closed_parts(
                            before,
                            before.models.iter().map(|m| m.linked_atoms.as_slice()),
                        )
                    });
                    let source = parts
                        .as_ref()
                        .and_then(|parts| parts.get(index))
                        .filter(|_| {
                            old.generated.is_some()
                                || old
                                    .atoms
                                    .iter()
                                    .map(|a| a.id)
                                    .eq(old.linked_atoms.iter().copied())
                        })
                        .unwrap_or(before);
                    (source, old)
                });
                model.capture_generated(doc, baseline, &mut diagram_signatures);
            }
            prune_sources(&mut model, &present);
            if model.linked_atoms.is_empty() {
                return None;
            }
            if let Some(old) = old
                && old.linked_atoms != model.linked_atoms
                && let Some(origin) = frame_origin(before, old)
                && let Some(center) = layout_center(doc, &model)
            {
                model.offset = Point::new(origin.x - center.x, origin.y - center.y);
                if let Some(previous) = layout_center(before, old)
                    && let Some(at) = model.drawn.as_mut().and_then(|drawn| drawn.at.as_mut())
                {
                    *at = at.offset(center.x - previous.x, center.y - previous.y);
                }
            }
            Some(model)
        })
        .collect();
    for (graphic, picture, view) in diagram_signatures {
        if let Some(snapshot) = doc
            .graphics
            .get_mut(graphic)
            .and_then(|graphic| graphic.mo.as_mut())
            .and_then(|mo| mo.pictures.get_mut(picture))
            .and_then(|picture| picture.figure.snapshot.as_mut())
        {
            snapshot.view = view;
        }
    }
    require_version(doc);
}

fn same_geometry(a: &Model3d, b: &Model3d) -> bool {
    // A new lattice can turn a drawing bond into a periodic crossing even
    // when every Cartesian coordinate stays fixed.
    if a.cell.as_ref().map(|c| c.vectors) != b.cell.as_ref().map(|c| c.vectors) {
        return false;
    }
    a.atoms
        .iter()
        .map(|a| a.xyz)
        .eq(b.atoms.iter().map(|a| a.xyz))
        && a.geometry_sources()
            .into_iter()
            .zip(b.geometry_sources())
            .all(|(old, new)| old == new || new.is_none())
}

fn prune_sources(model: &mut Model3d, present: &HashSet<u64>) {
    model.linked_atoms.retain(|id| present.contains(id));
    if let Some(generated) = &mut model.generated {
        for source in &mut generated.sources {
            if source.is_some_and(|id| !model.linked_atoms.contains(&id)) {
                *source = None;
            }
        }
    }
    if let Some(drawn) = &mut model.drawn {
        drawn.atoms.retain(|(id, _, _, _)| present.contains(id));
        for (_, _, _, stereo) in &mut drawn.atoms {
            if stereo
                .as_ref()
                .is_some_and(|stereo| stereo.neighbors.iter().any(|id| !present.contains(id)))
            {
                *stereo = None;
            }
        }
        drawn
            .bonds
            .retain(|bond| present.contains(&bond.0) && present.contains(&bond.1));
        for (_, _, stereo, atoms, _) in &mut drawn.bonds {
            if atoms.iter().any(|id| !present.contains(id)) {
                *stereo = None;
                atoms.clear();
            }
        }
        let mapping = present.iter().map(|id| (*id, *id)).collect();
        drawn.depth_appearance = crate::depth_appearance::remap(&drawn.depth_appearance, &mapping);
    }
}

/// Crystal bonds describe imported geometry, so changing the elements must
/// not depend on molecular valence or newly perceived R/S and E/Z. Compare the
/// editable stereo sources directly instead, allowing only element and charge
/// differences in the chemical fields. A wildcard or free text is not an
/// element substitution, and changing a bond's stereo source is not exempt.
/// A `molecular` file without a cell (XYZ) also keeps its geometry through
/// bonds drawn, removed or re-ordered between its atoms, since none moves;
/// only bonds carrying a stereo source are compared.
fn crystal_substitution(before: &Document, doc: &Document, old: &Model3d, model: &Model3d) -> bool {
    let ids = &model.ids();
    let molecular = model.file_geometry;
    if doc.atoms.iter().filter(|a| ids.contains(&a.id)).any(|a| {
        !crate::editing::ELEMENTS.contains(&a.element.as_str())
            && a.attachment != Some(crate::attachments::Kind::MultiCenter)
    }) {
        return false;
    }
    // Use exactly the directional markers chemistry::document reads.
    // For double bonds, only a nonprojected wavy line is a marker.
    let marker = |b: &Bond| {
        !b.projection
            && (b.order == 1 || b.order == 2 && b.display == "wavy")
            && crate::bonds::is_stereo_marker(&b.display)
    };
    let normalized = |doc: &Document| {
        let (mut atoms, mut bonds) = chemistry(doc, ids);
        for (atom, source) in atoms
            .iter_mut()
            .zip(doc.atoms.iter().filter(|a| ids.contains(&a.id)))
        {
            atom.element.clear();
            atom.charge = 0;
            atom.stereo = source.stereo.clone();
        }
        for (bond, source) in bonds.iter_mut().zip(
            doc.bonds
                .iter()
                .filter(|b| ids.contains(&b.a) || ids.contains(&b.b)),
        ) {
            if marker(source) {
                bond.display.clone_from(&source.display);
            }
            bond.stereo = source.stereo.clone();
            bond.stereo_atoms = source.stereo_atoms.clone();
            bond.stereo_authoritative = source.stereo_authoritative;
        }
        if molecular {
            bonds.retain(|b| {
                !b.display.is_empty()
                    || b.stereo.is_some()
                    || !b.stereo_atoms.is_empty()
                    || b.stereo_authoritative
            });
        }
        (atoms, bonds)
    };
    if normalized(before) == normalized(doc) {
        return true;
    }

    // Flatten and Original drawing capture perceived stereo before moving
    // the atoms. Even a carbonyl acquires an authoritative “unspecified”.
    // Accept just that capture on an otherwise unchanged molecular layout.
    let flatten =
        model.layout == Layout::View && model.display == Display::TwoD && model.drawn.is_some();
    let restore = old.layout == Layout::View
        && old.drawn.is_some()
        && model.layout == Layout::Original
        && model.drawn.is_none();
    if model.cell.is_some() || !(flatten || restore) {
        return false;
    }
    let markers = |doc: &Document| {
        doc.bonds
            .iter()
            .filter(|b| ids.contains(&b.a) && marker(b))
            .map(|b| (b.a, b.b, b.display.clone()))
            .collect::<Vec<_>>()
    };
    if chemistry(before, ids) != chemistry(doc, ids) || markers(before) != markers(doc) {
        return false;
    }
    let expected = polish::current_stereo(before, old);
    let actual = Drawn::of(doc, model);
    let atom_stereo = |(id, _, _, stereo)| (id, stereo);
    expected.bonds == actual.bonds
        && expected
            .atoms
            .into_iter()
            .map(atom_stereo)
            .eq(actual.atoms.into_iter().map(atom_stereo))
}

/// What a file model's geometry says of the drawing's E/Z after an edit.
#[derive(Debug, PartialEq)]
enum EzCheck {
    /// No edit touches the E/Z of the model's molecules.
    Unedited,
    Same,
    Changed,
    /// No change found, but an edited molecule with a double bond could not
    /// be read.
    Unread,
}

/// Shown on a file model kept although an edited molecule's E/Z could not be
/// compared with its geometry.
pub const EZ_UNREAD_NOTE: &str =
    "E/Z not checked against the file geometry: an edited molecule can't be read";

/// Compare the drawing's E/Z with a file model's geometry at every double
/// bond of each molecule an edit touched: one holding an atom whose element,
/// charge or bonds changed. The stereo perception decides which double
/// bonds have E/Z, so a terminal =CH₂, a small ring and an allene never
/// count. Each molecule is read alone, so one it cannot read hides no other.
fn e_z_check(before: &Document, doc: &Document, model: &Model3d) -> EzCheck {
    let key = |bond: &Bond| (bond.a.min(bond.b), bond.a.max(bond.b), bond.order);
    let old: HashSet<_> = before.bonds.iter().map(key).collect();
    let new: HashSet<_> = doc.bonds.iter().map(key).collect();
    let atoms: HashMap<u64, (&str, i32)> = before
        .atoms
        .iter()
        .map(|atom| (atom.id, (atom.element.as_str(), atom.charge)))
        .collect();
    let mut edited: Vec<u64> = old
        .symmetric_difference(&new)
        .flat_map(|&(a, b, _)| [a, b])
        .collect();
    edited.extend(
        doc.atoms
            .iter()
            .filter(|atom| atoms.get(&atom.id) != Some(&(atom.element.as_str(), atom.charge)))
            .map(|atom| atom.id),
    );
    // Moving an atom on or next to a double bond can redraw its E/Z.
    let was: HashMap<u64, Point> = before
        .atoms
        .iter()
        .map(|atom| (atom.id, atom.position))
        .collect();
    let moved: HashSet<u64> = doc
        .atoms
        .iter()
        .filter(|atom| was.get(&atom.id).is_some_and(|&at| at != atom.position))
        .map(|atom| atom.id)
        .collect();
    let double: HashSet<u64> = doc
        .bonds
        .iter()
        .filter(|bond| bond.order == 2)
        .flat_map(|bond| [bond.a, bond.b])
        .collect();
    edited.extend(
        doc.bonds
            .iter()
            .filter(|bond| double.contains(&bond.a) || double.contains(&bond.b))
            .flat_map(|bond| [bond.a, bond.b])
            .filter(|id| moved.contains(id)),
    );
    edited.retain(|&id| model.contains(id));
    if edited.is_empty() {
        return EzCheck::Unedited;
    }
    let placed: HashMap<u64, [f64; 3]> = model
        .atoms
        .iter()
        .map(|atom| (atom.id, atom.xyz.map(f64::from)))
        .collect();
    let mut check = EzCheck::Same;
    for molecule in crate::molecule_names::components(doc, edited) {
        let members: HashSet<u64> = molecule.iter().copied().collect();
        if !doc
            .bonds
            .iter()
            .any(|bond| bond.order == 2 && members.contains(&bond.a))
        {
            continue;
        }
        let (atoms, positions): (Vec<_>, Vec<_>) = molecule
            .iter()
            .filter_map(|id| Some((Some(*id), *placed.get(id)?)))
            .unzip();
        // Only the positions count; the drawing gives the elements.
        let frame = reshiki_qcdata::Frame {
            numbers: vec![0; atoms.len()],
            positions_angstrom: positions,
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        };
        // A known mismatch invalidates the file model even if another
        // double bond cannot be read.
        match crate::science::compare_stereo(doc, &atoms, &frame, true) {
            Ok(result)
                if result.changes.iter().any(|change| {
                    matches!(change, crate::science::StereoChange::DoubleBond { .. })
                }) =>
            {
                return EzCheck::Changed;
            }
            Ok(result) if !result.unreadable_ez => {}
            _ => check = EzCheck::Unread,
        }
    }
    check
}

/// The chemistry of these atoms and their bonds, without presentation. Bond
/// appearance and stored stereo are compared separately for imported models.
fn chemistry(doc: &Document, ids: &HashSet<u64>) -> (Vec<Atom>, Vec<Bond>) {
    let atoms = doc
        .atoms
        .iter()
        .filter(|a| ids.contains(&a.id))
        .map(|a| Atom {
            display: Default::default(),
            cip_label: None,
            steroid_label: None,
            smarts: None,
            undefined_stereo: false,
            undefined_pseudoasymmetric: false,
            purpose: Default::default(),
            stereo_group: None,
            position: Point::default(),
            depth: 0.,
            marks: vec![],
            mark_serial: 0,
            map_num: 0,
            map_origin: Default::default(),
            label_h: 0,
            text_style: None,
            stereo: None,
            ..a.clone()
        })
        .collect();
    let bonds = doc
        .bonds
        .iter()
        .filter(|b| ids.contains(&b.a) || ids.contains(&b.b))
        .map(|b| Bond {
            distance_derived: false,
            highlight: None,
            highlight_style: None,
            ring_arc: false,
            projection: false,
            z_order: 0,
            indicator: Default::default(),
            cip_label: None,
            smarts: None,
            undefined_stereo: false,
            double_position: Default::default(),
            secondary_display: None,
            color: Default::default(),
            display: String::new(),
            stereo: None,
            stereo_atoms: vec![],
            stereo_authoritative: false,
            ..b.clone()
        })
        .collect();
    (atoms, bonds)
}

fn zip3<T: Copy>(a: [T; 3], b: [T; 3], f: impl Fn(T, T) -> T) -> [T; 3] {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    zip3(a, b, |a, b| a - b)
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(p: [f32; 3]) -> f32 {
    dot(p, p).sqrt()
}

/// Centroid of the heavy atoms, or of all atoms without one.
fn heavy_center(points: &[(&str, [f32; 3])]) -> [f32; 3] {
    let heavy: Vec<_> = points.iter().filter(|(s, _)| *s != "H").collect();
    let chosen: Vec<_> = if heavy.is_empty() {
        points.iter().collect()
    } else {
        heavy
    };
    let n = chosen.len().max(1) as f32;
    chosen
        .iter()
        .fold([0.; 3], |c, (_, p)| zip3(c, *p, |c, p| c + p / n))
}

/// Farthest ball edge from `center` in `style`, in ångström.
fn reach(points: &[(&str, [f32; 3])], center: [f32; 3], style: Style) -> f32 {
    points
        .iter()
        .map(|(s, p)| length(sub(*p, center)) + style.atom_radius(s))
        .fold(0., f32::max)
        .max(0.1)
}

/// Rotate `v` by the unit quaternion `[w, x, y, z]`.
fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [w, x, y, z] = q;
    let dot = x * v[0] + y * v[1] + z * v[2];
    let cross = [
        y * v[2] - z * v[1],
        z * v[0] - x * v[2],
        x * v[1] - y * v[0],
    ];
    let uu = x * x + y * y + z * z;
    let along = zip3([x, y, z], v, |u, v| 2. * dot * u + (w * w - uu) * v);
    zip3(along, cross, |a, c| a + 2. * w * c)
}

/// The prototype's opening view of `points`, the centred heavy atoms: their two
/// principal axes become screen x and −y, tilted slightly so it reads as 3D.
/// The prototype's rows a0, −a1, a0 × a1 made a reflection; the third row is
/// now x × y, a proper rotation showing the same face. A linear or one-atom
/// molecule falls back to fixed axes.
pub fn initial_rotation(points: &[[f32; 3]]) -> [f32; 4] {
    tilted(initial_basis(points), -0.35, 0.3)
}

/// Keep the largest two components of the supplied displacement vectors in
/// the screen plane. A movie uses one rotation fitted over the whole path.
pub fn plane_rotation(vectors: &[[f32; 3]]) -> [f32; 4] {
    quaternion(initial_basis(vectors))
}

/// The four sign choices of the principal axes are proper rotations when
/// the third axis stays their cross product. Choose the face whose projection
/// best follows the existing drawing, without changing the conformer or its
/// stereochemistry. Crystals keep their separate cell orientation.
fn drawing_rotation(points: &[[f32; 3]], drawn: &[Point]) -> [f32; 4] {
    let basis = initial_basis(points);
    let original = tilted(basis, -0.35, 0.3);
    if points.len() != drawn.len() || drawn.is_empty() {
        return original;
    }
    let count = drawn.len() as f64;
    let center = drawn.iter().fold([0.; 2], |[x, y], point| {
        [
            x + f64::from(point.x) / count,
            y + f64::from(point.y) / count,
        ]
    });
    let score = |rotation| {
        points
            .iter()
            .zip(drawn)
            .map(|(point, drawing)| {
                let projected = rotate(rotation, *point);
                (f64::from(drawing.x) - center[0]) * f64::from(projected[0])
                    - (f64::from(drawing.y) - center[1]) * f64::from(projected[1])
            })
            .sum::<f64>()
    };
    let mut best = (original, score(original));
    for [x, y] in [[-1., 1.], [1., -1.], [-1., -1.]] {
        let candidate = tilted(
            [
                basis[0].map(|v| v * x),
                basis[1].map(|v| v * y),
                basis[2].map(|v| v * x * y),
            ],
            -0.35,
            0.3,
        );
        let value = score(candidate);
        // Keep the prototype's choice on ties, including floating point noise
        // in symmetric or degenerate layouts.
        if value > best.1 + 1e-6 * best.1.abs().max(value.abs()).max(1e-12) {
            best = (candidate, value);
        }
    }
    best.0
}

fn initial_basis(points: &[[f32; 3]]) -> [[f64; 3]; 3] {
    type V = [f64; 3];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: V, b: V| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let mut c = [[0.; 3]; 3];
    for p in points {
        let p = p.map(f64::from);
        for (row, pi) in c.iter_mut().zip(p) {
            for (value, pj) in row.iter_mut().zip(p) {
                *value += pi * pj;
            }
        }
    }
    let trace = c[0][0] + c[1][1] + c[2][2];
    // Power iteration, kept orthogonal to `previous`.
    let principal = |start: V, previous: Option<V>| -> V {
        let deflate = |v: V| match previous {
            Some(a) => {
                let d = dot(v, a);
                zip3(v, a, |v, a| v - d * a)
            }
            None => v,
        };
        let normal = |v: V| {
            let n = dot(v, v).sqrt();
            (n > 1e-9 * trace.max(1e-300)).then(|| v.map(|x| x / n))
        };
        let mut v = start;
        for _ in 0..60 {
            match normal(deflate(c.map(|row| dot(row, v)))) {
                Some(next) if trace > 1e-9 => v = next,
                // Degenerate: the coordinate axis least along `previous`.
                _ => {
                    let unit =
                        |i: usize| -> V { std::array::from_fn(|j| f64::from(u8::from(i == j))) };
                    let v = (0..3)
                        .map(|i| deflate(unit(i)))
                        .max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b)))
                        .unwrap_or([1., 0., 0.]);
                    let n = dot(v, v).sqrt().max(1e-300);
                    return v.map(|x| x / n);
                }
            }
        }
        v
    };
    let x = principal([1., 0.3, 0.2], None);
    let y = principal([0.2, 1., 0.3], Some(x)).map(|v| -v);
    [x, y, cross(x, y)]
}

/// Drawing units per ångström for a molecular or periodic 2D projection.
/// All physical projections start with the drawing’s fixed bond length per
/// 1.54 Å. Periodic diagrams can enlarge a small cell or close labelled atoms
/// so the shortest cell edge is [`CELL_EDGE`] label heights
/// and a bond between two labels other than H, as CO₂'s C=O,
/// [`LABELLED_BOND`].
pub fn flat_scale(doc: &Document, model: &Model3d) -> f32 {
    let style = &doc.drawing_style;
    let units = style.molecular_units_per_angstrom();
    let Some(cell) = &model.cell else {
        return units;
    };
    let font = style.font_size();
    let edge = cell
        .vectors
        .iter()
        .map(|v| length(*v))
        .fold(f32::INFINITY, f32::min);
    let labelled: HashMap<u64, [f32; 3]> = model
        .labelled(doc)
        .into_iter()
        .map(|(id, p, _)| (id, p))
        .collect();
    let bond = doc
        .bonds
        .iter()
        .filter(|b| !hydrogen(doc, b.a) && !hydrogen(doc, b.b))
        .filter_map(|b| Some(length(sub(*labelled.get(&b.a)?, *labelled.get(&b.b)?))))
        .fold(f32::INFINITY, f32::min);
    units
        .max(CELL_EDGE * font / edge.max(1e-3))
        .max(LABELLED_BOND * font / bond.max(1e-3))
}

/// The shortest cell edge, and the shortest bond between two labels, in a
/// crystal's 2D drawing, in label heights.
const CELL_EDGE: f32 = 8.;
const LABELLED_BOND: f32 = 2.4;

fn hydrogen(doc: &Document, id: u64) -> bool {
    doc.atom(id).is_some_and(|a| a.element == "H")
}

/// Whether atom `id` of `model` is a carbon between exactly two bonded
/// neighbours in a straight line (165° or more), as CO₂'s, which a 2D
/// drawing labels so that O=C=O does not read as O=O.
pub fn linear_carbon(doc: &Document, model: &Model3d, id: u64) -> bool {
    if doc.atom(id).is_none_or(|a| a.element != "C") {
        return false;
    }
    let sources = model.geometry_sources();
    let at = |id: u64| {
        sources
            .iter()
            .position(|source| *source == Some(id))
            .and_then(|index| model.atoms.get(index))
            .map(|a| a.xyz)
    };
    let neighbours: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| match (b.a == id, b.b == id) {
            (true, _) => at(b.b),
            (_, true) => at(b.a),
            _ => None,
        })
        .collect();
    let (Some(centre), [p, q]) = (at(id), neighbours.as_slice()) else {
        return false;
    };
    let (u, v) = (sub(*p, centre), sub(*q, centre));
    let cos = (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (length(u) * length(v)).max(1e-6);
    cos <= 165_f32.to_radians().cos()
}

/// A crystal's opening view. Every tilt of three families is tried: the
/// cell as crystallographers draw it (b to the right, c up, a toward the
/// viewer), looking down c (a to the right, b up) and down the body
/// diagonal. Each must show every axis and point c (or b) up, and where any
/// view allows it, hide the origin behind the box, so that a, b and c end on
/// its outline. Keep atom labels nearly as far apart as the best view,
/// then compare their clearance from bonds, edges and axis labels. The one
/// nearest a family's standard slight tilt wins wherever it reads well.
fn crystal_rotation(vectors: [[f32; 3]; 3], labels: &CrystalLabels) -> [f32; 4] {
    type V = [f64; 3];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: V| {
        let n = dot(v, v).sqrt().max(1e-300);
        v.map(|x| x / n)
    };
    let [a, b, c] = vectors.map(|v| v.map(f64::from));
    let basis = |x: V, toward: V| {
        let x = unit(x);
        let d = dot(toward, x);
        let y = unit(zip3(toward, x, |t, x| t - d * x));
        let z = [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ];
        [x, y, z]
    };
    // Down the body diagonal a + b + c, with c up: every axis comes toward
    // the viewer, even in a skewed cell.
    let diagonal = {
        let z = unit(zip3(zip3(a, b, |a, b| a + b), c, |s, c| s + c));
        let d = dot(c, z);
        let y = unit(zip3(c, z, |c, z| c - d * z));
        let x = [
            y[1] * z[2] - y[2] * z[1],
            y[2] * z[0] - y[0] * z[2],
            y[0] * z[1] - y[1] * z[0],
        ];
        [x, y, z]
    };
    // b right and c up, a toward the viewer, turned up to 70° either way;
    // a right and b up, c toward the viewer, turned a little; and down the
    // diagonal, turned a little. Each with the lattice vector that must
    // point up and a small preference for the first.
    let families = [
        (basis(b, c), 2, 0., 12),
        (basis(a, b), 1, 0.05, 6),
        (diagonal, 2, 0.1, 6),
    ];
    // Each lattice vector's on-screen length as a fraction of its length;
    // the cell reads as a box only if none is seen end-on.
    let shown = |q: [f32; 4]| {
        vectors
            .iter()
            .map(|v| {
                let p = rotate(q, *v);
                p[0].hypot(p[1]) / length(*v).max(1e-6)
            })
            .fold(f32::INFINITY, f32::min)
    };
    let mut views = vec![];
    for (basis, up, bias, turns) in families {
        for i in 0..=12 {
            for j in -turns..=turns {
                let (x, y) = (0.05 * f64::from(i), 0.1 * f64::from(j));
                let q = tilted(basis, x, y);
                let turned = vectors.map(|v| rotate(q, v));
                if shown(q) >= 0.3 && turned.get(up).is_some_and(|v| v[1] > 0.) {
                    let near = (x - 0.3).hypot(y + 0.45) + bias;
                    // The three faces at the origin face away, so it is the
                    // hidden corner: each face's normal v₁ × v₂ (outward at
                    // the far side for a right-handed cell) points at us.
                    let back = (0..3).all(|k| {
                        let at = |i: usize| turned.get((k + i) % 3).copied().unwrap_or_default();
                        let ([x1, y1, _], [x2, y2, _]) = (at(1), at(2));
                        x1 * y2 - y1 * x2 > 0.
                    });
                    let (pairs, score) = separation(q, labels, vectors);
                    views.push((score, near, q, back, pairs));
                }
            }
        }
    }
    // The origin at the back where any view allows it.
    if views.iter().any(|v| v.3) {
        views.retain(|v| v.3);
    }
    let pairs = views.iter().map(|v| v.4).fold(f32::NEG_INFINITY, f32::max);
    // Fully separated atom labels need no further preference. Otherwise
    // favour their best views before bonds or box edges can cap the score.
    views.retain(|v| v.4 >= if pairs >= 1. { 1. } else { 0.9 * pairs });
    let best = views.iter().map(|v| v.0).fold(f32::NEG_INFINITY, f32::max);
    let good = 0.9 * best.min(GOOD_SEPARATION);
    if let Some((_, _, q, _, _)) = views
        .iter()
        .filter(|v| v.0 >= good)
        .min_by(|u, v| u.1.total_cmp(&v.1))
    {
        return *q;
    }
    // A skewed cell, such as a rhombohedral primitive cell, may allow no
    // such view: take the tilt that shows all three axes best, c up.
    let standard = basis(b, c);
    let mut most = (f32::NEG_INFINITY, tilted(standard, 0.3, -0.45));
    for i in 0..=12 {
        for j in -12..=12 {
            let q = tilted(standard, 0.05 * f64::from(i), 0.1 * f64::from(j));
            let score = shown(q);
            if score > most.0 && rotate(q, c.map(|v| v as f32))[1] > 0. {
                most = (score, q);
            }
        }
    }
    most.1
}

/// The height and the width per letter of an atom label's ink in 2D, with a
/// little room, in label heights (the font size), the unit the opening view
/// measures in.
const LABEL_HEIGHT: f32 = 0.95;
const LETTER_WIDTH: f32 = 0.8;
/// A word space between labels on the same line, in label heights.
const WORD_SPACE: f32 = 0.3;
/// How far past its axis's end, away from the cell's centre, an axis label
/// sits, and how far from every cell edge it should stay, in label heights.
const AXIS_AHEAD: f32 = 0.8;
const AXIS_CLEAR: f32 = 0.7;
/// The room a bond between two labels needs to show, in label heights.
const BOND_ROOM: f32 = 0.3;
/// How far an atom label should stay from a box edge it is not on, in label
/// heights: clear of its ink.
const EDGE_CLEAR: f32 = 0.45;
/// A separation this good is as good as any: views that come near it are
/// told apart by how close they are to the standard view.
const GOOD_SEPARATION: f32 = 1.6;
/// Above this many labelled atoms (more than a 4 × 4 × 4 repeat of a large
/// cell) the opening view compares only the axis labels.
const APART_ATOMS: usize = 20_000;
/// The separation score beyond which views count as equally clear.
const SEPARATION_CAP: f32 = 4.;

/// How well the labels keep apart seen through `q`: each of `atoms` (a
/// position and its label's letter count) and each axis label past the end
/// of one of the lattice `vectors`, from each other, and the axis labels from
/// the cell's edges and the `stubs` of bonds leaving it. The least, over each
/// pair, of how far apart they are, across or along, as a fraction of what
/// keeps them apart: 1 or more when nothing overlaps and labels sharing a
/// line have a word space between them. Return the atom-label pair clearance
/// separately from the overall clearance.
fn separation(q: [f32; 4], labels: &CrystalLabels, vectors: [[f32; 3]; 3]) -> (f32, f32) {
    let width = |letters: usize| LETTER_WIDTH * letters.max(1) as f32;
    let apart = |s: [f32; 3], t: [f32; 3], wide: f32, room: f32| {
        ((s[0] - t[0]).abs() / (wide + room + WORD_SPACE))
            .max((s[1] - t[1]).abs() / (LABEL_HEIGHT + room))
    };
    let atoms = if labels.atoms.len() > APART_ATOMS {
        &[][..]
    } else {
        labels.atoms
    };
    let seen: Vec<_> = atoms
        .iter()
        .map(|(p, n)| (rotate(q, *p), width(*n)))
        .collect();
    // Pairs far apart across the screen cannot be the closest: sweep the
    // labels left to right and compare each only with those within reach,
    // so large repeats stay cheap. Scores beyond [`SEPARATION_CAP`] all
    // count as that much.
    let widest = seen.iter().map(|(_, w)| *w).fold(0., f32::max);
    let reach = SEPARATION_CAP * (widest + BOND_ROOM + WORD_SPACE);
    let mut order: Vec<usize> = (0..seen.len()).collect();
    order.sort_by(|a, b| {
        let x = |i: &usize| seen.get(*i).map_or(0., |(s, _)| s[0]);
        x(a).total_cmp(&x(b))
    });
    let mut least = SEPARATION_CAP;
    let mut pairs = SEPARATION_CAP;
    for (n, &i) in order.iter().enumerate() {
        let Some((s, ws)) = seen.get(i) else { continue };
        for &j in order.iter().skip(n + 1) {
            let Some((t, wt)) = seen.get(j) else { continue };
            if t[0] - s[0] > reach {
                break;
            }
            // A bond between two labels needs room to show.
            let room = if labels.bonds.contains(&(i.min(j), i.max(j))) {
                BOND_ROOM
            } else {
                0.
            };
            least = least.min(apart(*s, *t, (ws + wt) / 2., room));
            pairs = pairs.min(apart(*s, *t, (ws + wt) / 2., 0.));
        }
    }
    let cell = Cell {
        vectors,
        crossing: vec![],
    };
    let corners = cell.corners();
    // The twelve edges join corners that differ in one bit.
    let edges: Vec<_> = (0..8_usize)
        .flat_map(|j| ((j + 1)..8).map(move |k| (j, k)))
        .filter(|(j, k)| (j ^ k).count_ones() == 1)
        .filter_map(|(j, k)| Some(((j, k), *corners.get(j)?, *corners.get(k)?)))
        .collect();
    let turned: Vec<_> = edges
        .iter()
        .map(|(_, a, b)| (rotate(q, *a), rotate(q, *b)))
        .collect();
    // An atom's label keeps clear of the box's edges but those it lies on,
    // and of the bonds and stubs of other atoms, which would seem to end at
    // it.
    let lines: Vec<_> = labels
        .lines
        .iter()
        .chain(labels.stubs)
        .map(|(a, b)| (*a, *b, rotate(q, *a), rotate(q, *b)))
        .collect();
    for ((p, _), (s, _)) in atoms.iter().zip(&seen) {
        for ((_, a, b), (ta, tb)) in edges.iter().zip(&turned) {
            if to_segment3(*p, *a, *b) > 1e-2 {
                least = least.min(to_segment(*s, *ta, *tb) / EDGE_CLEAR);
            }
        }
        for (a, b, ta, tb) in &lines {
            if length(sub(*p, *a)) > 1e-2 && length(sub(*p, *b)) > 1e-2 {
                least = least.min(to_segment(*s, *ta, *tb) / EDGE_CLEAR);
            }
        }
    }
    let flat = corners.map(|c| {
        let p = rotate(q, c);
        [p[0], p[1]]
    });
    let axes = [0, 1, 2].map(|k| axis_spot(&flat, k, 1.).map(|[x, y]| [x, y, 0.]));
    for (i, label) in axes.iter().enumerate() {
        let Some(label) = label else { continue };
        for (s, ws) in &seen {
            least = least.min(apart(*s, *label, (ws + width(1)) / 2., 0.));
        }
        for other in axes.iter().skip(i + 1).flatten() {
            least = least.min(apart(*label, *other, width(1), 0.));
        }
        let stubs = labels
            .stubs
            .iter()
            .map(|(a, b)| (rotate(q, *a), rotate(q, *b)));
        // The edges at its own corner are kept clear by `axis_spot`.
        let corner = 1 << i;
        let others = edges
            .iter()
            .zip(&turned)
            .filter(|(((j, k), ..), _)| *j != corner && *k != corner)
            .map(|(_, t)| *t);
        for (from, to) in others.chain(stubs) {
            least = least.min(to_segment(*label, from, to) / AXIS_CLEAR);
        }
    }
    (pairs, least)
}

/// What a crystal's opening view keeps apart, in label heights: each
/// labelled atom's position and letter count, the bonds between them (as
/// index pairs, the lower first) and the 2D stubs of the bonds that leave
/// the cell.
struct CrystalLabels<'a> {
    atoms: &'a [([f32; 3], usize)],
    bonds: HashSet<(usize, usize)>,
    stubs: &'a [([f32; 3], [f32; 3])],
    /// The bonds inside the cell, as the segments between their atoms.
    lines: &'a [([f32; 3], [f32; 3])],
}

/// The distance from `p` to the segment from `a` to `b`.
fn to_segment3(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let (d, w) = (sub(b, a), sub(p, a));
    let n = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let t = if n > 1e-12 {
        ((w[0] * d[0] + w[1] * d[1] + w[2] * d[2]) / n).clamp(0., 1.)
    } else {
        0.
    };
    length(sub(w, d.map(|v| v * t)))
}

/// Where the label of lattice vector `k` goes, its height `size`, given the
/// cell's eight `corners` on screen (corner `i` at bits `i` of a, b, c): past
/// the vector's end, in the widest gap between the three box edges that meet
/// there, [`AXIS_CLEAR`] label heights from them and at least
/// [`AXIS_AHEAD`] from the corner. `None` for an axis seen end-on, which has
/// no edge to label.
fn axis_spot(corners: &[[f32; 2]; 8], k: usize, size: f32) -> Option<[f32; 2]> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let bit = 1 << k;
    let at = |i: usize| corners.get(i).copied().unwrap_or_default();
    let end = at(bit);
    let origin = at(0);
    if (end[0] - origin[0]).hypot(end[1] - origin[1]) < size {
        return None;
    }
    let edges = [0, bit | ((bit << 1) % 7), bit | ((bit << 2) % 7)].map(|i| {
        let n = at(i);
        (n[1] - end[1]).atan2(n[0] - end[0])
    });
    let gap = |t: f32| {
        edges
            .iter()
            .map(|e| {
                let d = (t - e).rem_euclid(TAU);
                d.min(TAU - d)
            })
            .fold(PI, f32::min)
    };
    let (best, wide) = (0..72)
        .map(|i| {
            let t = i as f32 * TAU / 72.;
            (t, gap(t))
        })
        .fold(
            (0., f32::NEG_INFINITY),
            |b, c| if c.1 > b.1 { c } else { b },
        );
    let reach = if wide >= FRAC_PI_2 {
        AXIS_AHEAD
    } else {
        (1.1 * AXIS_CLEAR / wide.sin().max(0.2)).clamp(AXIS_AHEAD, 2.)
    } * size;
    Some([end[0] + best.cos() * reach, end[1] + best.sin() * reach])
}

/// The on-screen distance from `p` to the segment from `a` to `b`.
fn to_segment(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let n = dx * dx + dy * dy;
    let t = if n > 1e-12 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / n).clamp(0., 1.)
    } else {
        0.
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// The rotation taking the orthonormal rows of `basis` to screen x, y and z,
/// then tilted by `about_x` and `about_y` radians so the view reads as 3D.
fn tilted(basis: [[f64; 3]; 3], about_x: f64, about_y: f64) -> [f32; 4] {
    type V = [f64; 3];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (sx, cx) = about_x.sin_cos();
    let (sy, cy) = about_y.sin_cos();
    let rx = [[1., 0., 0.], [0., cx, -sx], [0., sx, cx]];
    let ry = [[cy, 0., sy], [0., 1., 0.], [-sy, 0., cy]];
    let mul = |a: [V; 3], b: [V; 3]| {
        let columns = [
            [b[0][0], b[1][0], b[2][0]],
            [b[0][1], b[1][1], b[2][1]],
            [b[0][2], b[1][2], b[2][2]],
        ];
        a.map(|row| columns.map(|column| dot(row, column)))
    };
    quaternion(mul(mul(rx, ry), basis))
}

/// The unit quaternion of a proper rotation matrix (rows), `[w, x, y, z]`.
fn quaternion(m: [[f64; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0. {
        let s = (trace + 1.).sqrt() * 2.;
        [
            s / 4.,
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1. + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.;
        [
            (m[2][1] - m[1][2]) / s,
            s / 4.,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1. + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.;
        [
            (m[0][2] - m[2][0]) / s,
            (m[0][1] + m[1][0]) / s,
            s / 4.,
            (m[1][2] + m[2][1]) / s,
        ]
    } else {
        let s = (1. + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.;
        [
            (m[1][0] - m[0][1]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            s / 4.,
        ]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    q.map(|v| (v / n) as f32)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    zip3(a, b, |a, b| a + (b - a) * t)
}
fn rgb(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| v.clamp(0., 255.).round() as u8)
}
fn float(c: [u8; 3]) -> [f32; 3] {
    c.map(f32::from)
}
const WHITE: [f32; 3] = [255.; 3];
const BLACK: [f32; 3] = [0.; 3];

/// Primitives of every model not shown as 2D, each back to front, in exact
/// colours faded toward the paper or card. A port of the approved prototype.
pub fn primitives(doc: &Document) -> Vec<Primitive> {
    let mut out = vec![];
    push_models(doc, &mut out, |_, _, _| {});
    out
}

/// Report each model's complete paint range, including its legend, panels
/// and captions, in the scene's original order.
pub fn push_models(
    doc: &Document,
    out: &mut Vec<Primitive>,
    mut painted: impl FnMut(&Model3d, usize, usize),
) {
    for model in doc.models.iter().filter(|m| m.display != Display::TwoD) {
        let start = out.len();
        push_model(doc, model, out);
        for (panel, caption) in panels(doc, model) {
            push_model(doc, &panel, out);
            if model.show_panel_labels {
                out.push(caption);
            }
        }
        painted(model, start, out.len());
    }
}

/// Share of the model's frame side each panel takes.
const PANEL_SCALE: f32 = 0.55;
/// Panels side by side before the next row starts.
const PANELS_PER_ROW: usize = 4;

/// The small copy of `model` that draws one panel's `figure`, at the model's
/// own offset; its view signature is the one the panel's snapshot keeps.
pub(crate) fn panel_model(model: &Model3d, figure: &surface::Figure) -> Model3d {
    let mut small = model.clone();
    small.panels = vec![];
    small.surface = Some(figure.clone());
    small.volume = None;
    small.size = model.size * PANEL_SCALE;
    small
}

fn cube_panel_model(model: &Model3d, panel: &surface::volume::Panel) -> Model3d {
    let mut small = model.clone();
    small.panels = vec![];
    small.surface = None;
    small.size *= PANEL_SCALE;
    if let Some(volume) = &mut small.volume {
        volume.panels.clear();
        volume.placed = Some(panel.placement);
        volume.snapshot = panel.snapshot.clone();
    }
    small
}

/// Canonical light-canvas RGB for orbital/cube panel captions and ESP legend
/// text. Every renderer applies `canvas_theme.color` once to `Primitive::Text`,
/// so `Color::Ink` becomes `[24; 3]` on light canvases and `[231; 3]` on dark
/// ones, while palette and custom colors arrive as exact screen colors.
fn panel_label_rgb(doc: &Document, color: crate::palette::Color) -> [u8; 3] {
    if color == crate::palette::Color::Ink {
        [24, 24, 24]
    } else {
        crate::palette::Palette::of(doc).canonical(color)
    }
}

/// The model's panels as small models side by side under its frame, with captions.
pub fn panels(doc: &Document, model: &Model3d) -> Vec<(Model3d, Primitive)> {
    let cubes = model.volume.iter().flat_map(|volume| {
        volume.panels.iter().filter_map(|panel| {
            let label = volume.field_label(panel.placement.field)?;
            // An ESP-mapped density is named for what its colours show.
            let label = if panel.placement.esp.is_some() {
                "ESP"
            } else {
                label
            };
            Some((cube_panel_model(model, panel), label))
        })
    });
    let mut items = model
        .panels
        .iter()
        .map(|panel| (panel_model(model, &panel.figure), panel.caption.as_str()))
        .chain(cubes)
        .peekable();
    if items.peek().is_none() {
        return vec![];
    }
    let Some((lo, hi)) = frame(doc, model) else {
        return vec![];
    };
    let legend = cube_legend(doc, model, (lo, hi));
    let bottom = if legend.is_empty() {
        hi.y
    } else {
        crate::scene::bounds(&legend).1.y
    };
    let side = (hi.x - lo.x) * PANEL_SCALE;
    let gap = side * 0.15;
    let size = (model.size / 22.).clamp(7., 14.);
    let between = if model.show_panel_labels {
        gap.max(size * 1.5)
    } else {
        gap
    };
    let style = crate::typography::TextStyle::default();
    let mut items = items
        .map(|(small, caption)| {
            let width = if model.show_panel_labels {
                crate::style::styled_text_width(caption, size, &style)
            } else {
                0.
            };
            (small, caption, width)
        })
        .peekable();
    let centre = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    let mut top = bottom + gap;
    let mut out = vec![];
    // Rows of up to `PANELS_PER_ROW`, each centred under the frame.
    while items.peek().is_some() {
        let row: Vec<_> = items.by_ref().take(PANELS_PER_ROW).collect();
        let total = row.iter().map(|(_, _, width)| width.max(side)).sum::<f32>()
            + between * (row.len() - 1) as f32;
        let mut left = (lo.x + hi.x) / 2. - total / 2.;
        let y = top + side / 2.;
        let mut row_bottom = y + side / 2.;
        for (mut small, caption, width) in row {
            let slot = width.max(side);
            let x = left + slot / 2.;
            left += slot + between;
            small.offset = Point::new(model.offset.x + x - centre.x, model.offset.y + y - centre.y);
            // A stale result or another geometry hides the panel and its caption.
            if !surface::draw::figure_ready(doc, &small)
                && surface::draw::volume_build(doc, &small).is_none()
                && surface::draw::matching_snapshot(doc, &small).is_none()
            {
                continue;
            }
            let panel_bottom = if small.volume.is_some() {
                let legend = cube_legend(
                    doc,
                    &small,
                    (
                        Point::new(x - side / 2., y - side / 2.),
                        Point::new(x + side / 2., y + side / 2.),
                    ),
                );
                if legend.is_empty() {
                    y + side / 2.
                } else {
                    crate::scene::bounds(&legend).1.y
                }
            } else {
                y + side / 2.
            };
            row_bottom = row_bottom.max(panel_bottom);
            let caption = Primitive::Text {
                position: Point::new(x - width / 2., panel_bottom + size * 0.4),
                text: caption.to_owned(),
                size,
                color: panel_label_rgb(doc, model.panel_label_color),
                style: style.clone(),
            };
            out.push((small, caption));
        }
        // Clear of this row's captions.
        top = if model.show_panel_labels {
            row_bottom + size * 1.6 + gap
        } else {
            row_bottom + gap
        };
    }
    out
}

/// Each bond between two drawn points as a pair of indices into the model's
/// points, but the ones drawn dashed; none in space-filling.
fn sticks(doc: &Document, model: &Model3d, shown: &[bool]) -> Option<Vec<(usize, usize)>> {
    if model.style == Style::SpaceFilling {
        return Some(vec![]);
    }
    let index: HashMap<_, _> = model
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let loose = model.loose_bonds(doc);
    let mut bonds: Vec<(usize, usize)> = model
        .geometry_bonds(doc)
        .into_iter()
        .filter(|bond| !loose.contains(bond))
        .map(|[a, b]| (a, b))
        .collect();
    for (i, h) in model.hydrogens.iter().enumerate() {
        bonds.push((*index.get(&h.parent)?, model.atoms.len() + i));
    }
    bonds.retain(|(a, b)| shown.get(*a) == Some(&true) && shown.get(*b) == Some(&true));
    Some(bonds)
}

impl View<'_> {
    /// The half-bond from point `s` toward point `o`: its projected start,
    /// the projected bond middle and the half width at each. It tapers from
    /// its start's perspective to one middle width shared by both halves, so
    /// they meet at the colour seam and a stick never outgrows its joint.
    fn half_bond(&self, s: usize, o: usize) -> Option<(Point, Point, f32, f32)> {
        let (centre, po) = (*self.rotated.get(s)?, *self.rotated.get(o)?);
        let ps = centre;
        // The colour seam sits midway between the ellipsoid surfaces. The
        // untrimmed start stays at the atom centre.
        let (ps, po) = if self.style == Style::Ellipsoids {
            let d = sub(po, ps);
            let distance = length(d);
            if distance == 0. {
                return None;
            }
            let direction = d.map(|v| v / distance);
            let radius = |i: usize| {
                self.ellipsoids
                    .get(i)
                    .and_then(Option::as_ref)
                    .map_or(0.18, |e| e.radius_along(direction))
            };
            let (rs, ro) = (radius(s), radius(o));
            if rs + ro >= distance {
                return None;
            }
            (
                zip3(ps, direction, |p, d| p + d * rs),
                zip3(po, direction, |p, d| p - d * ro),
            )
        } else {
            (ps, po)
        };
        let (start, fs) = self.project(centre);
        let (mut middle, fm) = self.project(zip3(ps, po, |a, b| (a + b) / 2.));
        if self.style == Style::Ellipsoids {
            // The colour changes midway between where the stick leaves each
            // outline on screen, so a bond tilted in depth still shows equal
            // halves.
            let (end, _) = self.project(*self.rotated.get(o)?);
            let length = start.distance(end);
            let d = Point::new((end.x - start.x) / length, (end.y - start.y) / length);
            let exit = |i: usize, from: Point, direction: Point| {
                let ellipsoid = self.ellipsoids.get(i).and_then(Option::as_ref);
                match ellipsoid {
                    Some(e) => e
                        .project(self, *self.rotated.get(i)?)?
                        .exit(from, direction),
                    None => Some(self.balls().find(|b| b.0 == i)?.2),
                }
            };
            if let (Some(a), Some(b)) = (exit(s, start, d), exit(o, end, Point::new(-d.x, -d.y)))
                && length > 0.
            {
                let t = (a + length - b) / 2.;
                middle = start.offset(d.x * t, d.y * t);
            }
        }
        if self.style == Style::Wireframe {
            return Some((start, middle, self.wire / 2., self.wire / 2.));
        }
        let radius = self.style.bond_radius() * self.scale;
        Some((start, middle, radius * fs, radius * fm))
    }

    /// Half-bond shifted by a 3D world-space rail offset (Å) in rotated coordinates
    /// for GaussView-style parallel multiple-bond cylinders.
    fn half_bond_rail(
        &self,
        s: usize,
        o: usize,
        offset: [f32; 3],
        radius_scale: f32,
    ) -> Option<(Point, Point, f32, f32)> {
        if offset == [0., 0., 0.] && (radius_scale - 1.).abs() < 1e-6 {
            return self.half_bond(s, o);
        }
        let ps = zip3(*self.rotated.get(s)?, offset, |a, b| a + b);
        let po = zip3(*self.rotated.get(o)?, offset, |a, b| a + b);
        let (start, fs) = self.project(ps);
        let (middle, fm) = self.project(zip3(ps, po, |a, b| (a + b) / 2.));
        if self.style == Style::Wireframe {
            let half = self.wire * radius_scale / 2.;
            return Some((start, middle, half, half));
        }
        let radius = self.style.bond_radius() * radius_scale * self.scale;
        Some((start, middle, radius * fs, radius * fm))
    }

    /// Stick joints for halves that share their atom's joint. Each outline
    /// runs from the left edge round the atom to the right edge.
    /// Neighbours meet on their bisector, and a free side gets a round cap.
    /// Halves seen nearly end-on are left out.
    fn joints(
        &self,
        halves: impl IntoIterator<Item = (usize, usize)>,
    ) -> HashMap<(usize, usize), Vec<Point>> {
        struct Half {
            key: (usize, usize),
            angle: f32,
            start: Point,
            radius: f32,
            length: f32,
        }
        let mut at: HashMap<usize, Vec<Half>> = HashMap::new();
        for (s, o) in halves {
            let Some((start, end, radius, _)) = self.half_bond(s, o) else {
                continue;
            };
            let (dx, dy) = (end.x - start.x, end.y - start.y);
            let length = dx.hypot(dy);
            if length < radius * END_ON {
                continue;
            }
            at.entry(s).or_default().push(Half {
                key: (s, o),
                angle: dy.atan2(dx),
                start,
                radius,
                length,
            });
        }
        let tau = std::f32::consts::TAU;
        let half_pi = std::f32::consts::FRAC_PI_2;
        let mut joints = HashMap::new();
        for mut list in at.into_values() {
            list.sort_by(|a, b| a.angle.total_cmp(&b.angle));
            let n = list.len();
            for (i, h) in list.iter().enumerate() {
                let neighbour = |step: usize| list.get((i + step) % n).filter(|_| n > 1);
                // The gap to a neighbour, counterclockwise (`next`) or
                // clockwise (`previous`); 360° without one.
                let gap = |other: Option<&Half>, sign: f32| {
                    other.map_or(tau, |o| {
                        let g = sign * (o.angle - h.angle);
                        if g <= 0. { g + tau } else { g }
                    })
                };
                let point = |angle: f32, d: f32| h.start.offset(angle.cos() * d, angle.sin() * d);
                // From the stick's edge to the shared border, on one side,
                // and the shift that moves the border a little under the
                // neighbour: whichever of the two is drawn later covers it,
                // so no pale seam shows between them.
                let side = |other: Option<&Half>, sign: f32| -> (Vec<Point>, Point) {
                    let g = gap(other, sign);
                    let r = h.radius;
                    let border = h.angle + sign * g / 2.;
                    let mut points = if g < std::f32::consts::PI - 0.02 {
                        let reach = other.map_or(h.length, |o| h.length.min(o.length));
                        let miter = r / (g / 2.).sin();
                        let d = miter.min(MITER * r).min(reach.max(r));
                        if d < miter {
                            // A narrow gap or a short neighbour: the edge runs
                            // on straight toward where the edges would meet,
                            // then turns in to the shared border, so the stick
                            // keeps its width up to its middle.
                            let along = (r / (g / 2.).tan()).min(MITER * r).min(2. * h.length);
                            let (dx, dy) = (h.angle.cos(), h.angle.sin());
                            let side = h.angle + sign * half_pi;
                            let edge = h
                                .start
                                .offset(dx * along + side.cos() * r, dy * along + side.sin() * r);
                            vec![edge, point(border, d)]
                        } else {
                            vec![point(border, d)]
                        }
                    } else {
                        let from = h.angle + sign * half_pi;
                        let steps = ((border - from).abs() / ARC_STEP).ceil().max(1.) as usize;
                        (0..=steps)
                            .map(|k| point(from + (border - from) * k as f32 / steps as f32, r))
                            .collect()
                    };
                    let toward = border + sign * half_pi;
                    let shift = if other.is_some() {
                        Point::new(toward.cos() * r * OVERLAP, toward.sin() * r * OVERLAP)
                    } else {
                        Point::default()
                    };
                    if let Some(last) = points.last_mut() {
                        *last = last.offset(shift.x, shift.y);
                    }
                    (points, shift)
                };
                let (mut chain, left) = side(neighbour(1), 1.);
                let (mut right, shift) = side(neighbour(n - 1), -1.);
                chain.push(h.start.offset(left.x, left.y));
                chain.push(h.start.offset(shift.x, shift.y));
                right.reverse();
                chain.extend(right);
                joints.insert(h.key, chain);
            }
        }
        joints
    }
}

impl View<'_> {
    /// Where the balls `atoms`, in drawing order, overlap: for each ball cut
    /// by others its visible part, `None` when nothing of it shows. Each seam
    /// goes with the later ball of its pair. Lighter copies and hydrogens
    /// fading in after `grown` do not cut the opaque atoms behind them;
    /// opaque copies cut like the atoms they copy.
    /// The last few views are kept, so an edit
    /// elsewhere in the drawing does not work them out again.
    fn contacts(&self, atoms: &[usize], grown: f32, turning: bool) -> Contacts {
        let steps = if turning && grown >= 1. {
            contact::TURNING_STEPS
        } else {
            contact::STEPS
        };
        // Everything the result depends on, exactly.
        let mut key: Vec<u32> = [self.origin.x, self.origin.y, self.scale, self.camera]
            .map(f32::to_bits)
            .to_vec();
        key.push(u32::from(self.perspective > 0.));
        key.push(steps.to_bits());
        for &i in atoms {
            let symbol = self.symbols.get(i).copied().unwrap_or_default();
            key.push(i as u32);
            key.extend(
                self.rotated
                    .get(i)
                    .copied()
                    .unwrap_or_default()
                    .map(f32::to_bits),
            );
            key.push(self.style.atom_radius(symbol).to_bits());
            key.push(u32::from(
                i >= self.solid || (i >= self.originals || symbol == "H") && grown < 1.,
            ));
        }
        let kept = CONTACTS.with_borrow(|kept| {
            kept.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, found)| found.clone())
        });
        kept.unwrap_or_else(|| {
            let found = self.find_contacts(atoms, grown, steps);
            CONTACTS.with_borrow_mut(|kept| {
                if kept.len() >= KEPT {
                    kept.remove(0);
                }
                kept.push((key, found.clone()));
            });
            found
        })
    }

    fn find_contacts(&self, atoms: &[usize], grown: f32, steps: f32) -> Contacts {
        let balls: Vec<contact::Ball> = atoms
            .iter()
            .filter_map(|&i| {
                let symbol = *self.symbols.get(i)?;
                Some(contact::Ball {
                    p: *self.rotated.get(i)?,
                    r: self.style.atom_radius(symbol),
                    fading: i >= self.solid || (i >= self.originals || symbol == "H") && grown < 1.,
                })
            })
            .collect();
        if balls.len() != atoms.len() {
            return HashMap::new();
        }
        let eye = (self.perspective > 0.).then_some(self.camera);
        let found = contact::contacts(&balls, eye, steps, |q| self.project(q).0);
        let mut out: HashMap<usize, Option<Contact>> = HashMap::new();
        for (&atom, seen) in atoms.iter().zip(found.seen) {
            let value = match seen {
                None => continue,
                Some(contact::Seen::Hidden) => None,
                Some(contact::Seen::Shown { region, rim }) => Some(Contact {
                    region,
                    rim,
                    seams: vec![],
                }),
            };
            out.insert(atom, value);
        }
        // Balls are in drawing order, so the later of a pair is the larger.
        for ((_, b), runs) in found.seams {
            if let Some(Some(later)) = atoms.get(b).and_then(|b| out.get_mut(b)) {
                later.seams.extend(runs);
            }
        }
        out
    }
}

/// How many models' contacts, and crystal repeats' copies, are kept.
const KEPT: usize = 4;

type Contacts = HashMap<usize, Option<Contact>>;

thread_local! {
    static CONTACTS: std::cell::RefCell<Vec<(Vec<u32>, Contacts)>> = Default::default();
    static COPIES: std::cell::RefCell<Vec<std::rc::Rc<Copied>>> = Default::default();
}

/// A joint half shorter on screen than this fraction of its half width is
/// seen end-on.
const END_ON: f32 = 0.25;
/// How far each half reaches past a shared border, in stick half widths.
const OVERLAP: f32 = 0.12;
/// The farthest a joint's shared border reaches, in stick half widths.
const MITER: f32 = 6.;
/// The angle per segment of a round cap.
const ARC_STEP: f32 = std::f32::consts::PI / 16.;

/// The model as drawn: each ball's centre and radius, and each half-bond as
/// its end points and half width, in drawing units. `None` without a source or
/// without sufficient legacy geometry metadata.
#[allow(clippy::type_complexity)]
pub fn balls_and_sticks(
    doc: &Document,
    model: &Model3d,
) -> Option<(Vec<(Point, f32)>, Vec<(Point, Point, f32)>)> {
    let view = View::new(doc, model)?;
    let mut bonds = sticks(doc, model, &view.shown)?;
    if model.style == Style::Ellipsoids {
        bonds.retain(|&(a, b)| view.half_bond(a, b).is_some());
    }
    // Wireframe draws only the atoms without shown bonds, as dots.
    let bonded: HashSet<usize> = bonds.iter().flat_map(|&(a, b)| [a, b]).collect();
    let balls = view
        .balls()
        .filter(|(i, ..)| *i < view.originals)
        .filter_map(|(i, q, r)| match view.style {
            Style::Wireframe => (!bonded.contains(&i)).then_some((q, view.wire)),
            _ => Some((q, r)),
        })
        .collect();
    let sticks = bonds
        .into_iter()
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .map(|(s, o)| {
            let (a, e, start, middle) = view.half_bond(s, o)?;
            Some((a, e, start.max(middle)))
        })
        .collect::<Option<_>>()?;
    Some((balls, sticks))
}

struct ModelPaint {
    dark: bool,
    card: [u8; 3],
    card_edge: [u8; 3],
    backdrop: [u8; 3],
    line: f32,
    glossy: bool,
    depth_fade: f32,
}

impl ModelPaint {
    fn new(doc: &Document, model: &Model3d) -> Self {
        Self::on(doc.canvas_theme, model)
    }

    fn on(canvas: crate::canvas_theme::CanvasTheme, model: &Model3d) -> Self {
        let paper = canvas.background();
        let dark = canvas.is_dark();
        // On a dark canvas the card is the paper lightened a little.
        let (card, card_edge) = if dark {
            let lighter = |t| rgb(mix(float(paper), WHITE, t));
            (lighter(0.08), lighter(0.16))
        } else {
            (CARD, CARD_EDGE)
        };
        Self {
            dark,
            card,
            card_edge,
            backdrop: match model.background {
                Background::None => paper,
                Background::Card => card,
            },
            line: (model.size / 400.).clamp(0.6, 1.1),
            glossy: model.look == Look::Glossy,
            depth_fade: model.depth_fade,
        }
    }

    fn fade(&self, reach: f32, z: f32) -> f32 {
        self.depth_fade * ((reach - z) / (2. * reach)).clamp(0., 1.)
    }

    fn outline(&self, width: f32) -> Option<Outline> {
        (!self.glossy)
            .then_some(if self.dark { RIM } else { OUTLINE })
            .map(|(color, alpha)| Outline {
                color,
                alpha,
                width,
            })
    }
}

impl View<'_> {
    fn live_surface(
        &self,
        doc: &Document,
        model: &Model3d,
        paint: &ModelPaint,
    ) -> Option<(std::rc::Rc<surface::draw::Prepared>, Option<Primitive>)> {
        self.orbital_meshes.as_ref()?;
        // Stick draws a contour twice as wide.
        let painted = match (paint.glossy, model.style) {
            (true, _) => 0.,
            (false, Style::Stick) => paint.line * 2.,
            (false, _) => paint.line,
        };
        surface::draw::live(
            doc,
            model,
            self,
            surface::draw::SurfacePaint {
                colors: surface::draw::orbital_colors(doc, model, doc.canvas_theme),
                backdrop: float(paint.backdrop),
                page: float(surface::draw::page(paint.backdrop)),
                fade: paint.fade(self.reach, 0.),
                painted,
                outline: paint.outline(paint.line),
                line_width: paint.line,
            },
        )
    }
}

pub(crate) fn refresh_surface_snapshot(doc: &Document, model: &mut Model3d) {
    // Each panel in its own slot; a hidden (stale) panel keeps its picture.
    let refreshed: Vec<_> = model
        .panels
        .iter()
        .map(|panel| {
            let mut small = panel_model(model, &panel.figure);
            surface::draw::figure_ready(doc, &small)
                .then(|| {
                    refresh_surface_snapshot(doc, &mut small);
                    small.surface
                })
                .flatten()
        })
        .collect();
    for (panel, figure) in model.panels.iter_mut().zip(refreshed) {
        if let Some(figure) = figure {
            panel.figure = figure;
        }
    }
    if let Some(volume) = &model.volume {
        let refreshed: Vec<_> = volume
            .panels
            .iter()
            .map(|panel| {
                let mut small = cube_panel_model(model, panel);
                refresh_surface_snapshot(doc, &mut small);
                small.volume.and_then(|v| v.snapshot)
            })
            .collect();
        if let Some(volume) = &mut model.volume {
            for (panel, snapshot) in volume.panels.iter_mut().zip(refreshed) {
                panel.snapshot = snapshot;
            }
        }
    }
    let cube = surface::draw::volume_build(doc, model).is_some();
    if model.surface.is_none() && !cube {
        return;
    }
    let computed = cube && model.volume.as_ref().is_some_and(|v| v.computed.is_some());
    if computed && surface::draw::matching_snapshot(doc, model).is_some() {
        return;
    }
    let meshes = surface::draw::meshes(doc, model).or_else(|| {
        computed.then_some(())?;
        // A save can race the background mesher just after placement or an iso edit.
        let build = surface::draw::volume_build(doc, model)?;
        build.meshes(model.atoms.len() + model.hydrogens.len()).ok()
    });
    let Some(meshes) = meshes else {
        return;
    };
    let resting = model.turning.then(|| Model3d {
        turning: false,
        ..model.clone()
    });
    let render_model = resting.as_ref().unwrap_or(model);
    let esp_limit = surface::draw::esp_limit(doc, render_model)
        .or_else(|| meshes.first()?.esp.as_ref().map(|samples| samples.limit));
    let snapshot = View::with_meshes(doc, render_model, Some(meshes)).and_then(|view| {
        let (_, primitive) =
            view.live_surface(doc, render_model, &ModelPaint::new(doc, render_model))?;
        // Even when occluded, the mesh still sets the projection scale.
        let primitive = primitive.unwrap_or_else(|| Primitive::Surface { groups: vec![] });
        let is_esp = cube
            && render_model
                .volume
                .as_ref()
                .and_then(|v| v.placed)
                .and_then(|p| p.esp)
                .is_some();
        let phase_colors = (!is_esp)
            .then(|| surface::draw::phase_colors_u8(doc, render_model, doc.canvas_theme))
            .filter(|&colors| colors != surface::draw::figure_colors(doc.canvas_theme.is_dark()));
        let shapes = if phase_colors.is_some() {
            surface::snapshot::encode_phased(&primitive, view.origin)?
        } else {
            surface::snapshot::encode(&primitive, view.origin)?
        };
        Some(surface::Snapshot {
            esp_limit,
            phase_colors,
            shapes,
            view: surface::draw::view_signature(doc, render_model),
            reach: view.reach,
        })
    });
    if cube {
        if let Some(volume) = &mut model.volume {
            volume.snapshot = snapshot;
        }
    } else if let Some(figure) = &mut model.surface {
        figure.snapshot = snapshot;
    }
}

fn push_model(doc: &Document, model: &Model3d, out: &mut Vec<Primitive>) -> Option<()> {
    let view = View::new(doc, model)?;
    let bounds = view.bounds();
    paint_model(doc, model, view, 1., out, None)?;
    out.extend(cube_legend(doc, model, bounds));
    Some(())
}

/// The potential scale shares the model's bounds, so it travels with figures
/// in the drawing and in vector or raster exports.
type LegendStyle = (u32, u32, surface::volume::EspUnits, [u8; 3]);

thread_local! {
    static CUBE_LEGENDS: std::cell::RefCell<Vec<(LegendStyle, Vec<Primitive>)>> = const { std::cell::RefCell::new(Vec::new()) };
    #[cfg(any(test, feature = "canvas-metrics"))]
    pub static CUBE_LEGEND_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cube_legend(doc: &Document, model: &Model3d, (lo, hi): (Point, Point)) -> Vec<Primitive> {
    let Some(units) = model
        .volume
        .as_ref()
        .and_then(|volume| Some(volume.esp_units(volume.placed?.esp?)))
    else {
        return vec![];
    };
    let Some(limit) = surface::draw::esp_limit(doc, model) else {
        return vec![];
    };
    let width = hi.x - lo.x;
    let color = panel_label_rgb(doc, model.panel_label_color);
    let key = (width.to_bits(), limit.to_bits(), units, color);
    let mut ink = CUBE_LEGENDS.with_borrow_mut(|cache| {
        if let Some(i) = cache.iter().position(|(style, _)| *style == key) {
            let item = cache.remove(i);
            let ink = item.1.clone();
            cache.push(item);
            return ink;
        }
        let ink = cube_legend_ink(width, limit, units, color);
        if cache.len() == 16 {
            cache.remove(0);
        }
        cache.push((key, ink.clone()));
        ink
    });
    let center = (lo.x + hi.x) * 0.5;
    let place = |point: &mut Point| *point = point.offset(center, hi.y);
    for shape in &mut ink {
        match shape {
            Primitive::ShadedQuad {
                corners, from, to, ..
            } => {
                corners.iter_mut().for_each(place);
                place(from);
                place(to);
            }
            Primitive::Text { position, .. } => place(position),
            _ => {}
        }
    }
    ink
}

fn cube_legend_ink(
    width: f32,
    limit: f32,
    units: surface::volume::EspUnits,
    color: [u8; 3],
) -> Vec<Primitive> {
    #[cfg(any(test, feature = "canvas-metrics"))]
    CUBE_LEGEND_BUILDS.set(CUBE_LEGEND_BUILDS.get() + 1);
    let middle = 0.;
    let style = crate::typography::TextStyle::default();
    let labels = surface::volume::esp_labels(limit, units);
    let unit_widths = labels
        .each_ref()
        .map(|label| crate::style::styled_text_width(label, 1., &style));
    let size = (width * 0.048)
        .clamp(7., 14.)
        .min(width / unit_widths.into_iter().fold(0., f32::max));
    let widths = unit_widths.map(|w| w * size);
    let y = size * 0.35;
    let left = -width * 0.3;
    let right = width * 0.3;
    let stops = [0., 0.5, 1.].map(surface::volume::esp_color);
    let height = size * 0.45;
    let bar = |x1, x2, from, to| Primitive::ShadedQuad {
        corners: [
            Point::new(x1, y),
            Point::new(x1, y + height),
            Point::new(x2, y + height),
            Point::new(x2, y),
        ],
        cap: vec![],
        from: Point::new(x1, y),
        to: Point::new(x2, y),
        stops: vec![(0., from), (1., to)],
        outline: None,
    };
    let mut result = vec![
        bar(left, middle, stops[0], stops[1]),
        bar(middle, right, stops[1], stops[2]),
    ];
    let half = width * 0.5;
    let [negative, zero, positive] = widths;
    let inline = [
        (left - negative * 0.5).max(-half),
        -zero * 0.5,
        (right - positive * 0.5).min(half - positive),
    ];
    let gap = size * 0.25;
    let drawn: Vec<(f32, f32, String)> =
        if inline[0] + negative + gap <= inline[1] && inline[1] + zero + gap <= inline[2] {
            inline
                .into_iter()
                .zip(labels)
                .map(|(x, text)| (x, 0., text))
                .collect()
        } else {
            // Keep −limit, 0, +limit on one row when they fit, with the unit centered below.
            let amount = units.amount(limit);
            let bare_pos = format!("+{amount}");
            let bare_pos_w = crate::style::styled_text_width(&bare_pos, size, &style);
            let bare_pos_x = (right - bare_pos_w * 0.5).min(half - bare_pos_w);
            if inline[0] + negative + gap <= inline[1] && inline[1] + zero + gap <= bare_pos_x {
                let unit = units.label().to_owned();
                let unit_w = crate::style::styled_text_width(&unit, size, &style);
                vec![
                    (inline[0], 0., labels[0].clone()),
                    (inline[1], 0., labels[1].clone()),
                    (bare_pos_x, 0., bare_pos),
                    (-unit_w * 0.5, 1., unit),
                ]
            } else {
                // Very narrow panels: give the zero its own line and wrap ends if needed.
                let last = if negative + positive + gap <= width {
                    0.
                } else {
                    2.
                };
                [-half, inline[1], half - positive]
                    .into_iter()
                    .zip([0., 1., last])
                    .zip(labels)
                    .map(|((x, row), text)| (x, row, text))
                    .collect()
            }
        };
    for (x, row, text) in drawn {
        result.push(Primitive::Text {
            position: Point::new(x, y + height + size * (0.42 + row * 1.25)),
            text,
            size,
            color,
            style: style.clone(),
        });
    }
    result
}

/// Place a small orbital model while retaining its saved view at its reference scale.
pub(crate) fn push_orbital_picture(
    doc: &Document,
    model: &Model3d,
    centre: Point,
    side: f32,
    out: &mut Vec<Primitive>,
) -> Option<()> {
    let mut view = View::new(doc, model)?;
    if view.orbital_meshes.is_none() && view.orbital_snapshot.is_none() {
        return None;
    }
    let scale = side / (2. * view.half_side());
    if !scale.is_finite() || scale <= 0. {
        return None;
    }
    view.origin = centre;
    view.scale *= scale;
    paint_model(doc, model, view, scale, out, None)
}

fn paint_model(
    doc: &Document,
    model: &Model3d,
    mut view: View<'_>,
    snapshot_scale: f32,
    out: &mut Vec<Primitive>,
    mut occluders: Option<&mut Vec<surface::visible::Occluder>>,
) -> Option<()> {
    // The 2D → 3D morph, eased as in the prototype; hydrogens fade in.
    let grown = model.morph.filter(|m| *m < 1.).map_or(1., |m| {
        let m = m.max(0.);
        let e = if m < 0.5 {
            4. * m * m * m
        } else {
            1. - (2. - 2. * m).powi(3) / 2.
        };
        view.morph(doc, model, e);
        e
    });
    let (reach, style) = (view.reach, model.style);
    let size = model.size * snapshot_scale;
    let mut paint = ModelPaint::new(doc, model);
    paint.line *= snapshot_scale;
    let ModelPaint {
        card,
        card_edge,
        backdrop,
        line,
        glossy,
        ..
    } = paint;
    let fade = |z| paint.fade(reach, z);
    let outline = |width| paint.outline(width);
    // Labels of atoms in front of the surface, drawn after it.
    let mut late = vec![];
    let orbital = view
        .live_surface(doc, model, &paint)
        .and_then(|(prepared, primitive)| Some((prepared, primitive?)));
    let side_outline = || {
        outline(line * 2.).map(|o| Outline {
            color: rgb(mix(float(o.color), float(backdrop), 1. - o.alpha)),
            alpha: 1.,
            width: o.width,
        })
    };
    if model.background == Background::Card {
        let (lo, hi) = view.bounds();
        let width = size / 340.;
        let inset = width / 2.;
        out.push(Primitive::Card {
            lo: lo.offset(inset, inset),
            hi: hi.offset(-inset, -inset),
            radius: (size * 10. / 340.).min((hi.x - lo.x).min(hi.y - lo.y) / 2.),
            fill: card,
            outline: Outline {
                color: card_edge,
                alpha: 1.,
                width,
            },
        });
    }
    // For both the surface above and the cell below, only the model and its
    // crystal copies can occlude ink.
    let (behind, front) = model_cell_ink(doc, model, &view, float(backdrop));
    let overlay_start = view.rotated.len();
    let overlay = |i| i >= overlay_start;
    let mut bonds = view.bonds.clone();
    view.append_overlays(doc, model, &mut bonds)?;
    if style == Style::Ellipsoids {
        bonds.retain(|&(a, b)| view.half_bond(a, b).is_some());
    }
    let rotated = &view.rotated;
    #[derive(Clone, Copy)]
    struct BondRail {
        offset: [f32; 3],
        radius_scale: f32,
        dashed: bool,
        rail: u8,
        multi: bool,
    }
    const SINGLE_RAIL: BondRail = BondRail {
        offset: [0.; 3],
        radius_scale: 1.,
        dashed: false,
        rail: 0,
        multi: false,
    };
    let pair_orders: HashMap<(usize, usize), u8> =
        if model.show_bond_orders && !matches!(style, Style::SpaceFilling | Style::Ellipsoids) {
            let index: HashMap<u64, usize> = model
                .atoms
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id, i))
                .collect();
            doc.bonds
                .iter()
                .filter_map(|b| {
                    let i = *index.get(&b.a)?;
                    let j = *index.get(&b.b)?;
                    Some(((i.min(j), i.max(j)), b.order))
                })
                .collect()
        } else {
            HashMap::new()
        };
    let adj: Vec<Vec<usize>> = if pair_orders
        .values()
        .any(|&ord| matches!(ord, 2 | 3 | 4 | 7))
    {
        let mut g = vec![Vec::new(); rotated.len()];
        for &(a, b) in &bonds {
            if let Some(list) = g.get_mut(a) {
                list.push(b);
            }
            if let Some(list) = g.get_mut(b) {
                list.push(a);
            }
        }
        g
    } else {
        Vec::new()
    };
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let inv_rot = [
        model.rotation[0],
        -model.rotation[1],
        -model.rotation[2],
        -model.rotation[3],
    ];
    let rails_for = |a: usize, b: usize| -> Vec<BondRail> {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        let ord = pair_orders.get(&(lo, hi)).copied().unwrap_or(1);
        if !matches!(ord, 2 | 3 | 4 | 7)
            || lo >= view.originals
            || hi >= view.originals
            || overlay(lo)
            || overlay(hi)
        {
            return vec![SINGLE_RAIL];
        }
        let (Some(&pa), Some(&pb)) = (rotated.get(lo), rotated.get(hi)) else {
            return vec![SINGLE_RAIL];
        };
        let d = sub(pb, pa);
        let dist = length(d);
        if dist < 1e-4 {
            return vec![SINGLE_RAIL];
        }
        let u = d.map(|v| v / dist);
        // Orient parallel cylinders in the local molecular plane (GaussView style).
        // For aromatic bonds, sum neighbor perpendiculars so `+perp` points inward toward
        // the ring centroid and places the dashed cylinder inside the ring.
        let aromatic = matches!(ord, 4 | 7);
        let mut perp = None;
        if aromatic {
            let mut sum = [0.; 3];
            for (anchor, p_anchor, other) in [(lo, pa, hi), (hi, pb, lo)] {
                if let Some(nbs) = adj.get(anchor) {
                    for &nb in nbs {
                        if nb == other {
                            continue;
                        }
                        if let Some(&p_nb) = rotated.get(nb) {
                            let v = sub(p_nb, p_anchor);
                            let along = dot(v, u);
                            let vp = zip3(v, u, |c, uc| c - uc * along);
                            let vl = length(vp);
                            if vl > 0.15 {
                                sum = zip3(sum, vp, |s, c| s + c / vl);
                            }
                        }
                    }
                }
            }
            let sl = length(sum);
            if sl > 0.15 {
                perp = Some(sum.map(|c| c / sl));
            }
        }
        if perp.is_none() {
            let mut best = ([0.; 3], 0.15_f32);
            for (anchor, p_anchor, other) in [(lo, pa, hi), (hi, pb, lo)] {
                if let Some(nbs) = adj.get(anchor) {
                    for &nb in nbs {
                        if nb == other {
                            continue;
                        }
                        if let Some(&p_nb) = rotated.get(nb) {
                            let v = sub(p_nb, p_anchor);
                            let along = dot(v, u);
                            let vp = zip3(v, u, |c, uc| c - uc * along);
                            let vl = length(vp);
                            if vl > best.1 {
                                best = (vp.map(|c| c / vl), vl);
                            }
                        }
                    }
                }
            }
            if best.1 > 0.15 {
                perp = Some(best.0);
            }
        }
        let perp = perp.unwrap_or_else(|| {
            // Linear bond (e.g. C≡C, C≡N, C≡O, CO₂): pick a deterministic 3D perpendicular
            // in unrotated model coordinates so the cylinders rotate rigidly with the molecule.
            let unrot_u = rotate(inv_rot, u);
            let ref_axis = if unrot_u[2].abs() < 0.85 {
                [0., 0., 1.]
            } else {
                [0., 1., 0.]
            };
            let p = cross(unrot_u, ref_axis);
            let pl = length(p).max(1e-6);
            rotate(model.rotation, p.map(|c| c / pl))
        });
        let binormal_raw = cross(u, perp);
        let bl = length(binormal_raw).max(1e-6);
        let binormal = binormal_raw.map(|c| c / bl);
        let sym_a = view.symbols.get(lo).copied().unwrap_or("C");
        let sym_b = view.symbols.get(hi).copied().unwrap_or("C");
        let r_min = style.atom_radius(sym_a).min(style.atom_radius(sym_b));
        if ord == 3 {
            let (radius_scale, sep) = match style {
                Style::BallStick => (0.50, 0.095_f32.min(r_min * 0.60)),
                Style::Stick => (0.32, 0.105_f32.min(r_min * 0.68)),
                Style::Wireframe => (0.80, 0.068),
                _ => (0.50, 0.095),
            };
            let s3 = 0.866_025_4_f32 * sep;
            let h = 0.5 * sep;
            let o0 = zip3(perp, binormal, |p, b| p * s3 + b * h);
            let o1 = zip3(perp, binormal, |p, b| -p * s3 + b * h);
            let o2 = binormal.map(|b| -b * sep);
            vec![
                BondRail {
                    offset: o0,
                    radius_scale,
                    dashed: false,
                    rail: 0,
                    multi: true,
                },
                BondRail {
                    offset: o1,
                    radius_scale,
                    dashed: false,
                    rail: 1,
                    multi: true,
                },
                BondRail {
                    offset: o2,
                    radius_scale,
                    dashed: false,
                    rail: 2,
                    multi: true,
                },
            ]
        } else {
            let (radius_scale, sep) = match style {
                Style::BallStick => (0.60, 0.080_f32.min(r_min * 0.55)),
                Style::Stick => (0.40, 0.095_f32.min(r_min * 0.62)),
                Style::Wireframe => (0.85, 0.055),
                _ => (0.60, 0.080),
            };
            let pos = perp.map(|c| c * sep);
            let neg = perp.map(|c| -c * sep);
            if aromatic {
                vec![
                    BondRail {
                        offset: neg,
                        radius_scale,
                        dashed: false,
                        rail: 0,
                        multi: true,
                    },
                    BondRail {
                        offset: pos,
                        radius_scale,
                        dashed: true,
                        rail: 1,
                        multi: true,
                    },
                ]
            } else {
                vec![
                    BondRail {
                        offset: neg,
                        radius_scale,
                        dashed: false,
                        rail: 0,
                        multi: true,
                    },
                    BondRail {
                        offset: pos,
                        radius_scale,
                        dashed: false,
                        rail: 1,
                        multi: true,
                    },
                ]
            }
        }
    };
    enum Item {
        /// The half-bond from a point toward another, along one rail.
        Bond(usize, usize, BondRail),
        Face(usize, polyhedron_view::Face),
        Atom(usize),
        Label(usize),
        /// A dashed half-bond leaving the cell from a point, with its end.
        Crossing(usize, [f32; 3]),
    }
    // Each half-bond sorts at its biased middle depth. A half drawn over
    // its atom starts at the ball's exit or, in Stick, at the atom centre.
    // Ties draw the half first.
    let copy = |i| i >= view.originals;
    let fades = |i| view.symbols.get(i) == Some(&"H") && grown < 1.;
    let mut items = vec![];
    if let Some(shells) = &view.shells {
        shells.faces(&view, model, |i, z, face| {
            items.push((z, 0, z, Item::Face(i, face)));
        });
    }
    let mut multi_atoms: HashSet<usize> = HashSet::new();
    for &(a, b) in &bonds {
        let (pa, pb) = (*rotated.get(a)?, *rotated.get(b)?);
        for rail in rails_for(a, b) {
            if rail.multi {
                multi_atoms.insert(a);
                multi_atoms.insert(b);
            }
            let ra = zip3(pa, rail.offset, |p, o| p + o);
            let rb = zip3(pb, rail.offset, |p, o| p + o);
            let middle = zip3(ra, rb, |p, q| (p + q) / 2.);
            for (s, o, ps) in [(a, b, ra), (b, a, rb)] {
                let z = (ps[2] + middle[2]) / 2. - 0.05;
                items.push((z, 0, z, Item::Bond(s, o, rail)));
            }
        }
    }
    let joints = if style == Style::Stick {
        let front = |s: usize, o, z| {
            !overlay(s)
                && rotated.get(s).is_some_and(|ps| z > ps[2])
                && !((copy(s) || copy(o)) && (model.copy_opacity < 1. || grown < 1.))
                && !fades(s)
                && !fades(o)
        };
        let joints = view.joints(items.iter().filter_map(|(z, _, _, item)| match *item {
            Item::Bond(s, o, rail)
                if !rail.multi && !multi_atoms.contains(&s) && !front(s, o, *z) =>
            {
                Some((s, o))
            }
            _ => None,
        }));
        items.retain(|(z, _, _, item)| match *item {
            Item::Bond(s, o, rail) if !rail.multi && !multi_atoms.contains(&s) => {
                front(s, o, *z) || joints.contains_key(&(s, o))
            }
            _ => true,
        });
        joints
    } else {
        HashMap::new()
    };
    // Stick draws a disc where there is no joint. Wireframe draws dots
    // where there are no shown bonds.
    let bonded: HashSet<usize> = if style == Style::Stick {
        joints.keys().map(|&(s, _)| s).collect()
    } else {
        bonds.iter().flat_map(|&(a, b)| [a, b]).collect()
    };
    let mut crossing = crossing_halves(&view, model);
    // A bond the geometry does not hold draws dashed, each half from its
    // atom to the middle.
    if style != Style::SpaceFilling {
        for [a, b] in model.loose_bonds(doc) {
            if view.shown.get(a) == Some(&true) && view.shown.get(b) == Some(&true) {
                let (pa, pb) = (*rotated.get(a)?, *rotated.get(b)?);
                let middle = zip3(pa, pb, |a, b| (a + b) / 2.);
                crossing.extend([(a, middle), (b, middle)]);
            }
        }
    }
    for &(i, end) in &crossing {
        let ps = *rotated.get(i)?;
        let z = (ps[2] + end[2]) / 2. - 0.05;
        items.push((z.min(ps[2]), 0, z, Item::Crossing(i, end)));
    }
    items.extend(
        view.balls()
            .filter(|(i, ..)| {
                !matches!(style, Style::Wireframe | Style::Stick) || !bonded.contains(i)
            })
            .filter_map(|(i, ..)| {
                let z = rotated.get(i)?[2];
                Some((z, 1, z, Item::Atom(i)))
            }),
    );
    if !model.labels.is_none() {
        let mut label_depths: Vec<_> = rotated.iter().map(|p| p[2]).collect();
        for (key, _, _, item) in &items {
            if let Item::Bond(i, _, _) = *item {
                let depth = label_depths.get_mut(i)?;
                *depth = depth.max(*key);
            }
        }
        items.extend(view.symbols.iter().enumerate().filter_map(|(i, symbol)| {
            if overlay(i) || view.shown.get(i) != Some(&true) || !model.labels.shows(symbol) {
                return None;
            }
            let z = rotated.get(i)?[2];
            Some((*label_depths.get(i)?, 2, z, Item::Label(i)))
        }));
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // Where each half-bond is drawn, so the first of a pair can reach under
    // the second.
    let order: HashMap<(usize, usize, u8), usize> = items
        .iter()
        .enumerate()
        .filter_map(|(n, (.., item))| match item {
            Item::Bond(s, o, rail) => Some(((*s, *o, rail.rail), n)),
            Item::Atom(_) | Item::Label(_) | Item::Crossing(..) | Item::Face(..) => None,
        })
        .collect();
    // Overlapping model balls show only what lies in front, with seams between.
    // Overlay balls are painted behind them without cutting their silhouettes.
    // Turning uses fewer chords; a morph keeps full detail to hide the
    // hydrogens growing out of their atoms.
    let mut contacts = if matches!(style, Style::SpaceFilling | Style::BallStick) {
        let atoms: Vec<usize> = items
            .iter()
            .filter_map(|(.., item)| match item {
                Item::Atom(i) if !overlay(*i) => Some(*i),
                _ => None,
            })
            .collect();
        view.contacts(&atoms, grown, model.turning)
    } else {
        HashMap::new()
    };
    let shade = |base: [f32; 3], stops: &[(f32, [f32; 3], f32)]| {
        stops
            .iter()
            .map(|&(offset, toward, t)| (offset, rgb(mix(base, toward, t))))
            .collect::<Vec<_>>()
    };
    let colors: HashMap<&str, [u8; 3]> = view
        .symbols
        .iter()
        .map(|s| (*s, element_color(doc, s)))
        .collect();
    // The contour behind the Stick fills traces their outer edge.
    let mut rims: [Vec<Vec<Point>>; 4] = Default::default();
    let mut overlay_rim = vec![];
    let mut overlay_drawn = vec![];
    let mut drawn = vec![];
    for (n, (_, _, z, item)) in items.into_iter().enumerate() {
        let (Item::Bond(i, _, _)
        | Item::Atom(i)
        | Item::Label(i)
        | Item::Crossing(i, _)
        | Item::Face(i, _)) = item;
        let (alpha, rim, drawn) = if overlay(i) {
            (OVERLAY_OPACITY, &mut overlay_rim, &mut overlay_drawn)
        } else {
            let fading = fades(i);
            let copied = match item {
                Item::Bond(a, b, _) => copy(a) || copy(b),
                _ => copy(i),
            };
            let alpha = if copied { model.copy_opacity } else { 1. }
                * if fading || copied { grown } else { 1. };
            let rim = rims.get_mut(usize::from(copied) * 2 + usize::from(fading))?;
            (alpha, rim, &mut drawn)
        };
        let symbol = *view.symbols.get(i)?;
        let base = mix(
            float(*colors.get(symbol).unwrap_or(&GREY)),
            float(backdrop),
            fade(z),
        );
        let wire = rgb(mix(base, BLACK, if symbol == "C" { 0.35 } else { 0.1 }));
        // Capture the same visible sites and individual rails, including their
        // offsets, as the paint pass. A centerline would fill double-bond gaps.
        if let Some(solids) = occluders.as_deref_mut()
            && alpha >= 1.
        {
            use surface::visible::Occluder;
            let project = |p: [f32; 3], r: f32| {
                let [x, y, z] = p;
                let f = view.project(p).1;
                let top = z + r;
                let rise = top * view.project([x, y, top]).1 - z * f;
                ([x * f, -y * f, z * f], f * r, rise)
            };
            match item {
                Item::Atom(i) => {
                    let (center, radius, depth) =
                        project(*rotated.get(i)?, style.atom_radius(symbol));
                    let radius = if style == Style::Wireframe {
                        view.wire / view.scale
                    } else {
                        radius
                    };
                    solids.push(Occluder::Ball {
                        center,
                        radius,
                        depth,
                    });
                }
                Item::Bond(s, o, rail) => {
                    let start = zip3(*rotated.get(s)?, rail.offset, |p, t| p + t);
                    let end = zip3(*rotated.get(o)?, rail.offset, |p, t| p + t);
                    let middle = zip3(start, end, |p, q| (p + q) * 0.5);
                    let r = style.bond_radius() * rail.radius_scale;
                    let (a, wa, da) = project(start, r);
                    let (b, wb, db) = project(middle, r);
                    let half = if style == Style::Wireframe {
                        [view.wire * rail.radius_scale * 0.5 / view.scale; 2]
                    } else {
                        [wa, wb]
                    };
                    solids.push(Occluder::Stick {
                        a,
                        b,
                        half,
                        depth: [da, db],
                    });
                }
                _ => {}
            }
        }
        let primitive = match item {
            Item::Face(_, face) => face.paint(base, line, model.polyhedra),
            Item::Label(i) => {
                let (center, factor) = view.project(*rotated.get(i)?);
                let size = (view.scale * factor * 0.34).clamp(size / 55., size / 16.);
                let style = crate::typography::TextStyle {
                    bold: true,
                    ..Default::default()
                };
                let width = crate::style::styled_text_width(symbol, size, &style);
                // Light labels on dark spheres and dark labels on light
                // spheres; the same depth fade as the atom keeps them seated.
                let surface = if matches!(model.style, Style::Wireframe | Style::Stick) {
                    float(backdrop)
                } else {
                    base
                };
                let lightness = surface[0] * 0.2126 + surface[1] * 0.7152 + surface[2] * 0.0722;
                let ink = if lightness < 135. { WHITE } else { [24.; 3] };
                let color = rgb(mix(ink, float(backdrop), fade(z)));
                let text = Primitive::Text {
                    position: center.offset(-width / 2., -size * 0.6),
                    text: symbol.into(),
                    size,
                    // Text primitives undergo theme conversion in all
                    // backends; its reversible transform preserves this
                    // already resolved model color exactly.
                    color: doc.canvas_theme.color(color),
                    style,
                };
                // Over the surface only when nothing nearer covers the label's
                // anchor: neither the surface nor another ball.
                let p = *rotated.get(i)?;
                let radius = model.style.atom_radius(symbol);
                let under_ball = || {
                    view.balls()
                        .take_while(|(j, ..)| !overlay(*j))
                        .any(|(j, q, r)| {
                            j != i
                                && q.distance(center) < r
                                && rotated.get(j).is_some_and(|o| o[2] > p[2])
                        })
                };
                if orbital
                    .as_ref()
                    .is_some_and(|(s, _)| s.clear(&view, p, radius) && !under_ball())
                {
                    late.push((alpha, text));
                    continue;
                }
                text
            }
            Item::Crossing(i, end) => {
                let (start, f) = view.project(*rotated.get(i)?);
                let (end, _) = view.project(end);
                let width = match style {
                    Style::Wireframe => view.wire,
                    _ => 1.2 * BOND_RADIUS * view.scale * f,
                };
                Primitive::Wire {
                    from: start,
                    to: end,
                    width,
                    color: if style == Style::Wireframe {
                        wire
                    } else {
                        rgb(base)
                    },
                    dash: width.max(line * 2.) * 1.5,
                }
            }
            Item::Atom(i) if style == Style::Wireframe => {
                let center = view.project(*rotated.get(i)?).0;
                Primitive::Sphere {
                    center,
                    radius: view.wire,
                    focal: center,
                    stops: vec![(0., wire), (1., wire)],
                    outline: None,
                    contact: None,
                }
            }
            Item::Atom(i) => {
                if let Some(ellipsoid) = view.ellipsoids.get(i).and_then(Option::as_ref) {
                    drawn.push((
                        alpha,
                        ellipsoid.draw(&view, *rotated.get(i)?, base, glossy, outline(line))?,
                    ));
                    continue;
                }
                let contact = match contacts.remove(&i) {
                    Some(None) => continue,
                    Some(Some(contact)) => Some(Box::new(contact)),
                    None => None,
                };
                let (q, f) = view.project(*rotated.get(i)?);
                let r = style.atom_radius(symbol) * view.scale * f;
                if style == Style::Stick && !glossy {
                    let steps = 48;
                    rim.push(
                        (0..steps)
                            .map(|k| {
                                let t = std::f32::consts::TAU * k as f32 / steps as f32;
                                q.offset(r * t.cos(), r * t.sin())
                            })
                            .collect(),
                    );
                }
                Primitive::Sphere {
                    center: q,
                    radius: r,
                    focal: q.offset(-r * 0.38, -r * 0.42),
                    stops: if glossy {
                        shade(
                            base,
                            &[
                                (0., WHITE, 0.85),
                                (0.18, WHITE, 0.35),
                                (0.75, base, 0.),
                                (1., BLACK, 0.45),
                            ],
                        )
                    } else {
                        shade(
                            base,
                            &[(0., WHITE, 0.45), (0.6, base, 0.), (1., BLACK, 0.18)],
                        )
                    },
                    outline: if style == Style::Stick {
                        None
                    } else {
                        outline(line)
                    },
                    contact,
                }
            }
            Item::Bond(s, o, rail) => {
                let (mut a, e, mut start, half) =
                    view.half_bond_rail(s, o, rail.offset, rail.radius_scale)?;
                if style == Style::Wireframe {
                    Primitive::Wire {
                        from: a,
                        to: e,
                        width: half * 2.,
                        color: wire,
                        dash: if rail.dashed {
                            (half * 3.0).max(line * 2.5)
                        } else {
                            0.
                        },
                    }
                } else {
                    let ps_atom = *rotated.get(s)?;
                    let ps = zip3(ps_atom, rail.offset, |p, off| p + off);
                    let joint = (!rail.multi).then(|| joints.get(&(s, o))).flatten();
                    let mut cap_depth = 0.;
                    if z > ps_atom[2] && joint.is_none() {
                        let direction = sub(*rotated.get(o)?, ps_atom);
                        let distance = length(direction);
                        let u = direction.map(|v| v / distance);
                        let stick = style.bond_radius() * rail.radius_scale;
                        let t = if rail.multi {
                            let r_atom = style.atom_radius(symbol);
                            let off_sq = dot(rail.offset, rail.offset);
                            ((r_atom * r_atom - off_sq).max(0.).sqrt() - stick * 0.25).max(0.)
                        } else {
                            let ellipsoid = view
                                .ellipsoids
                                .get(s)?
                                .unwrap_or_else(|| Ellipsoid::sphere(style.atom_radius(symbol)));
                            ellipsoid.stick_exit(u, view.eye(ps), stick)
                        };
                        let exit = zip3(ps, u, |p, d| p + d * t);
                        let (screen_exit, factor) = view.project(exit);
                        if (e.x - screen_exit.x) * (e.x - a.x) + (e.y - screen_exit.y) * (e.y - a.y)
                            <= 0.
                        {
                            continue;
                        }
                        a = screen_exit;
                        start = stick * view.scale * factor;
                        cap_depth = start * dot(u, view.eye(exit)).abs();
                    }
                    if rail.dashed {
                        let (dx, dy) = (e.x - a.x, e.y - a.y);
                        if dx.hypot(dy) < line * 0.5
                            && (style != Style::Stick || rail.multi || joint.is_none())
                        {
                            continue;
                        }
                        let width = (half * 1.75).max(line * 1.2);
                        drawn.push((
                            alpha,
                            Primitive::Wire {
                                from: a,
                                to: e,
                                width,
                                color: rgb(base),
                                dash: (width * 1.5).max(line * 2.4),
                            },
                        ));
                        continue;
                    }
                    let (dx, dy) = (e.x - a.x, e.y - a.y);
                    let len = dx.hypot(dy);
                    // Joints already omit their halves seen nearly end-on.
                    if len < line * 0.5 && (style != Style::Stick || rail.multi || joint.is_none())
                    {
                        continue;
                    }
                    // The lit side faces up and left like the balls' highlight,
                    // the same for both halves, so the shading runs on across
                    // the colour seam.
                    let side = if 0.38 * dy - 0.42 * dx < 0. { -1. } else { 1. };
                    let (nx, ny) = (-dy / len * side, dx / len * side);
                    // The half drawn first runs on under the other, so their
                    // anti-aliased edges never meet in a pale seam; the
                    // colour change stays at the middle.
                    let (end, width) = view
                        .half_bond_rail(o, s, rail.offset, rail.radius_scale)
                        .filter(|_| order.get(&(o, s, rail.rail)).is_some_and(|&m| m > n))
                        .filter(|_| *view.symbols.get(o).unwrap_or(&"") != "H" || grown >= 1.)
                        .map(|(b, _, far, _)| (b.distance(e), far))
                        .filter(|(other, _)| *other >= line * 0.5)
                        .map_or((e, half), |(other, far)| {
                            let reach = half.min(other / 2.);
                            let t = reach / other;
                            (
                                e.offset(dx / len * reach, dy / len * reach),
                                half + (far - half) * t,
                            )
                        });
                    let stops = if glossy {
                        shade(
                            base,
                            &[(0., BLACK, 0.4), (0.3, WHITE, 0.55), (1., BLACK, 0.45)],
                        )
                    } else {
                        shade(
                            base,
                            &[(0., BLACK, 0.2), (0.4, WHITE, 0.3), (1., BLACK, 0.22)],
                        )
                    };
                    let from = e.offset(nx * half, ny * half);
                    let to = e.offset(-nx * half, -ny * half);
                    if let Some(joint) = joint {
                        // From the middle round the joint and back, the
                        // left edge first.
                        let (lx, ly) = (-dy / len, dx / len);
                        let mut points = vec![end.offset(lx * width, ly * width)];
                        points.extend(joint);
                        points.push(end.offset(-lx * width, -ly * width));
                        if !glossy {
                            rim.push(points.clone());
                        }
                        drawn.push((
                            alpha,
                            Primitive::ShadedPolygon {
                                points,
                                from,
                                to,
                                stops,
                                outline: side_outline(),
                            },
                        ));
                        continue;
                    }
                    let cap = if cap_depth > 0. {
                        use std::f32::consts::{FRAC_PI_2, PI};
                        let steps = (PI / ARC_STEP).ceil() as usize;
                        (1..steps)
                            .map(|k| {
                                let (sin, cos) = (k as f32 * ARC_STEP - FRAC_PI_2).sin_cos();
                                let (across, back) = (start * sin, cap_depth * cos);
                                a.offset(
                                    nx * across - dx / len * back,
                                    ny * across - dy / len * back,
                                )
                            })
                            .collect()
                    } else {
                        vec![]
                    };
                    let corners = [
                        a.offset(nx * start, ny * start),
                        end.offset(nx * width, ny * width),
                        end.offset(-nx * width, -ny * width),
                        a.offset(-nx * start, -ny * start),
                    ];
                    if style == Style::Stick {
                        if !glossy {
                            rim.push(corners.iter().chain(&cap).copied().collect());
                        }
                        let [a, b, c, d] = corners;
                        let mut points = Vec::with_capacity(cap.len() + 4);
                        points.extend([b, a]);
                        points.extend(cap.into_iter().rev());
                        points.extend([d, c]);
                        Primitive::ShadedPolygon {
                            points,
                            from,
                            to,
                            stops,
                            outline: side_outline(),
                        }
                    } else {
                        Primitive::ShadedQuad {
                            corners,
                            cap,
                            from,
                            to,
                            stops,
                            outline: if style == Style::BallStick {
                                outline(line * 0.8)
                            } else {
                                None
                            },
                        }
                    }
                }
            }
        };
        drawn.push((alpha, primitive));
    }
    // Hydrogens, copies and the cell fade in during the morph.
    let fade_in = |fading: bool, primitive| {
        if fading {
            Primitive::Opacity {
                alpha: grown,
                primitive: Box::new(primitive),
            }
        } else {
            primitive
        }
    };
    let cell_fading = grown < 1.;
    out.extend(behind.into_iter().map(|p| fade_in(cell_fading, p)));
    let with_opacity = |(alpha, primitive)| {
        if alpha < 1. {
            Primitive::Opacity {
                alpha,
                primitive: Box::new(primitive),
            }
        } else {
            primitive
        }
    };
    let rim_outline = outline(line * 2.);
    if let Some(outline) = rim_outline
        && !overlay_rim.is_empty()
    {
        out.push(with_opacity((
            OVERLAY_OPACITY,
            Primitive::Contour {
                polygons: overlay_rim,
                outline,
            },
        )));
    }
    out.extend(overlay_drawn.into_iter().map(with_opacity));
    if let Some(outline) = rim_outline {
        for (polygons, alpha) in rims.into_iter().zip([
            1.,
            grown,
            model.copy_opacity * grown,
            model.copy_opacity * grown,
        ]) {
            if !polygons.is_empty() {
                out.push(with_opacity((
                    alpha,
                    Primitive::Contour { polygons, outline },
                )));
            }
        }
    }
    if let Some(orbital) = orbital.map(|(_, primitive)| primitive).or_else(|| {
        let (saved, source, source_phases) = view.orbital_snapshot?;
        if model.morph.is_some_and(|m| m < 1.) {
            return None;
        }
        let mut primitive =
            surface::snapshot::decode_scaled(&saved.shapes, view.origin, snapshot_scale).ok()?;
        let Primitive::Surface { groups } = &mut primitive else {
            return None;
        };
        if groups.is_empty() {
            return None;
        }
        let repaint_look = if let Some(volume) = surface::draw::cube_volume(doc, model) {
            volume.placed.filter(|p| p.esp.is_none()).map(|p| p.look)
        } else {
            model.surface.as_ref().map(|f| f.look)
        };
        if let Some(look) = repaint_look {
            let target_phases = surface::draw::resolved_figure_colors(doc, look, doc.canvas_theme);
            if source != doc.canvas_theme || source_phases != target_phases {
                surface::draw::repaint_snapshot(
                    groups,
                    model,
                    look,
                    source,
                    doc.canvas_theme,
                    source_phases,
                    target_phases,
                );
            }
        }
        Some(primitive)
    }) {
        drawn.push((1., orbital));
        drawn.extend(late);
    }
    out.extend(drawn.into_iter().map(with_opacity));
    out.extend(front.into_iter().map(|p| fade_in(cell_fading, p)));
    Some(())
}

/// The cell's hidden ink behind the model and its edges, origin and labels in front.
fn model_cell_ink(
    doc: &Document,
    model: &Model3d,
    view: &View,
    backdrop: [f32; 3],
) -> (Vec<Primitive>, Vec<Primitive>) {
    let Some((cell, whole)) = model
        .cell
        .as_ref()
        .filter(|_| !model.molecule_only && !model.hide_cell_outline)
        .zip(model.whole_cell())
    else {
        return (vec![], vec![]);
    };
    let ink = float(doc.canvas_theme.color([0; 3]));
    let place = |p| rotate(model.rotation, sub(p, view.center));
    let project = |q| view.project(q).0;
    let frame = CellView {
        place: &place,
        project: &project,
        camera: (view.perspective > 0.).then_some(view.camera),
        width: (model.size / 220.).clamp(1., 3.),
        size: (model.size * 0.06).clamp(8., 60.),
        crowded: [false; 3],
        occluders: (model.style == Style::SpaceFilling).then_some(view),
    };
    let (mut hidden, edges, marks) = cell_ink(&frame, &whole, ink, backdrop);
    hidden.extend(seams(
        &frame,
        cell,
        model.repeat.map(|n| i32::from(n.clamp(1, MAX_REPEAT))),
        ink,
        backdrop,
    ));
    (hidden, [edges, marks].concat())
}

/// Each bond leaving the cell as the point it starts from and the rotated
/// middle of the bond to the partner's copy in the next cell, both ends shown;
/// none in space-filling.
fn crossing_halves(view: &View, model: &Model3d) -> Vec<(usize, [f32; 3])> {
    let Some(cell) = model
        .cell
        .as_ref()
        .filter(|_| model.style != Style::SpaceFilling && !model.molecule_only)
    else {
        return vec![];
    };
    let index: HashMap<_, _> = model
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let mut copies: HashMap<u64, Vec<([i32; 3], usize)>> = HashMap::new();
    for (&(id, image), &i) in &view.copies {
        copies.entry(id).or_default().push((image, i));
    }
    for sites in copies.values_mut() {
        sites.sort_unstable_by_key(|(_, i)| *i);
    }
    let mut halves = vec![];
    for c in &cell.crossing {
        if view
            .shells
            .as_ref()
            .is_some_and(|s| s.centered_on(c.a) || s.centered_on(c.b))
        {
            continue;
        }
        let (Some(&ia), Some(&ib)) = (index.get(&c.a), index.get(&c.b)) else {
            continue;
        };
        let (Some(pa), Some(pb), Some(&ra), Some(&rb)) = (
            model.atoms.get(ia),
            model.atoms.get(ib),
            view.rotated.get(ia),
            view.rotated.get(ib),
        ) else {
            continue;
        };
        if view.shown.get(ia) != Some(&true) || view.shown.get(ib) != Some(&true) {
            continue;
        }
        let shift = cell.translation(c.image);
        // From a toward b's copy, and from b toward a's copy the other way.
        let ab = sub(zip3(pb.xyz, shift, |p, t| p + t), pa.xyz);
        let half = rotate(model.rotation, ab.map(|v| v / 2.));
        for (id, partner, sign, base) in [(c.a, c.b, 1, ra), (c.b, c.a, -1, rb)] {
            for &(image, i) in copies.get(&id).into_iter().flatten() {
                let to = zip3(image, c.image.map(i32::from), |at, step| at + sign * step);
                let inside = to
                    .into_iter()
                    .zip(model.repeat)
                    .all(|(at, n)| (0..i32::from(n.clamp(1, MAX_REPEAT))).contains(&at));
                if inside
                    || view.copies.contains_key(&(partner, to))
                    || view.shown.get(i) != Some(&true)
                {
                    continue;
                }
                let Some(&start) = view.rotated.get(i) else {
                    continue;
                };
                let end = zip3(base, half, |p, h| p + sign as f32 * h);
                halves.push((i, zip3(end, sub(start, base), |p, t| p + t)));
            }
        }
    }
    halves
}

/// How a cell box is drawn: each model point placed in view space (x right,
/// y up, z toward the viewer), each view point projected to the drawing, the
/// camera's distance with perspective, the line width and the label size.
struct CellView<'a> {
    place: &'a dyn Fn([f32; 3]) -> [f32; 3],
    project: &'a dyn Fn([f32; 3]) -> Point,
    camera: Option<f32>,
    width: f32,
    size: f32,
    /// Whether an atom sits on the end of each lattice vector, so its label
    /// keeps further off.
    crowded: [bool; 3],
    /// Space-filling balls that hide front edges and the origin marker.
    occluders: Option<&'a View<'a>>,
}

/// The cell box: its hidden edges dashed, its front edges with the origin
/// marker, and the a, b and c labels, in the theme's ink softened toward the
/// backdrop.
fn cell_ink(
    view: &CellView,
    cell: &Cell,
    ink: [f32; 3],
    backdrop: [f32; 3],
) -> (Vec<Primitive>, Vec<Primitive>, Vec<Primitive>) {
    let place = view.place;
    let corners = cell.corners().map(place);
    let corner = |bits: [usize; 3]| corners.get(bits[0] | bits[1] << 1 | bits[2] << 2).copied();
    let start = place([0.; 3]);
    let vectors = cell.vectors.map(|v| sub(place(v), start));
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Whether the face at side `s` of axis `k` faces the viewer.
    let front = |k: usize, s: usize| -> bool {
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        let (Some(&v), Some(&v1), Some(&v2)) = (vectors.get(k), vectors.get(k1), vectors.get(k2))
        else {
            return true;
        };
        let mut normal = cross(v1, v2);
        // Outward: along +v on the far side, against it at the origin's.
        if (dot(normal, v) < 0.) == (s == 1) {
            normal = normal.map(|x| -x);
        }
        let mut bits = [0; 3];
        if let Some(b) = bits.get_mut(k) {
            *b = s;
        }
        let on = corner(bits).unwrap_or_default();
        let toward = view
            .camera
            .map_or([0., 0., 1.], |camera| sub([0., 0., camera], on));
        dot(normal, toward) > 0.
    };
    let (width, size) = (view.width, view.size);
    let edge = rgb(mix(ink, backdrop, 0.45));
    let hidden = rgb(mix(ink, backdrop, 0.6));
    let (mut behind, mut edges, mut ahead) = (vec![], vec![], vec![]);
    for k in 0..3 {
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let mut bits = [0; 3];
            for (axis, value) in [(k1, i), (k2, j)] {
                if let Some(b) = bits.get_mut(axis) {
                    *b = value;
                }
            }
            let Some(from) = corner(bits) else { continue };
            if let Some(b) = bits.get_mut(k) {
                *b = 1;
            }
            let Some(to) = corner(bits) else { continue };
            if front(k1, i) || front(k2, j) {
                let pieces = view.occluders.map_or_else(
                    || vec![(from, to)],
                    |balls| cell_occlusion::edge(balls, from, to),
                );
                edges.extend(pieces.into_iter().map(|(from, to)| Primitive::Wire {
                    from: (view.project)(from),
                    to: (view.project)(to),
                    width,
                    color: edge,
                    dash: 0.,
                }));
            } else {
                behind.push(Primitive::Wire {
                    from: (view.project)(from),
                    to: (view.project)(to),
                    width,
                    color: hidden,
                    dash: width * 3.,
                });
            }
        }
    }
    let label = rgb(mix(ink, backdrop, 0.15));
    // Text colours are given for a light canvas; the canvas and exports
    // turn them for a dark one, as they do atom labels.
    let text = rgb(mix(BLACK, WHITE, 0.15));
    if let Some(origin) = corner([0; 3])
        && !view
            .occluders
            .is_some_and(|balls| cell_occlusion::hidden(balls, origin, true))
    {
        let center = (view.project)(origin);
        edges.push(Primitive::Sphere {
            center,
            radius: width * 1.8,
            focal: center,
            stops: vec![(0., label), (1., label)],
            outline: None,
            contact: None,
        });
    }
    let style = crate::typography::TextStyle {
        italic: true,
        ..Default::default()
    };
    // Each label sits just past its axis's end, in the widest gap between
    // the box edges that meet there.
    let flat = corners.map(|c| {
        let p = (view.project)(c);
        [p.x, p.y]
    });
    let mut labels = vec![];
    for (k, name) in ["a", "b", "c"].into_iter().enumerate() {
        let w = crate::style::styled_text_width(name, size, &style);
        let Some([mut x, mut y]) = axis_spot(&flat, k, size) else {
            continue;
        };
        // Past an atom on the corner, one and a half label heights further out.
        if view.crowded.get(k) == Some(&true)
            && let Some(end) = flat.get(1 << k)
        {
            let (dx, dy) = (x - end[0], y - end[1]);
            let n = dx.hypot(dy).max(1e-6);
            (x, y) = (x + dx / n * 1.5 * size, y + dy / n * 1.5 * size);
        }
        let at = Point::new(x, y);
        labels.push(Primitive::Text {
            position: at.offset(-w / 2., -size * 0.6),
            text: name.into(),
            size,
            color: text,
            style: style.clone(),
        });
    }
    // A label over the model stays legible on a halo of paper, as atom
    // labels over bonds do.
    ahead.push(Primitive::Halo {
        radius: size * 0.15,
        primitives: labels.clone(),
    });
    ahead.extend(labels);
    (behind, edges, ahead)
}

/// What the scene adds for crystals shown in 2D: the cell's hidden edges and
/// the dashed half-bonds leaving it, drawn under the bonds; its front edges
/// and origin marker, drawn over them; its axis labels, drawn last; and the
/// atoms whose labels sit on a halo of paper so no cell edge runs through
/// them.
#[derive(Default)]
pub(crate) struct FlatCells {
    pub behind: Vec<Primitive>,
    pub front: Vec<Primitive>,
    pub above: Vec<Primitive>,
    pub haloed: Vec<u64>,
}

/// [`FlatCells`] for each model of `models` with a cell drawn in 2D (alone or
/// beside its 3D model), drawn
/// where `doc`'s 2D atoms are: a parallel projection of the model fitted to
/// them, so the box follows the drawing however it was laid out or moved.
pub(crate) fn flat_cells(models: &[Model3d], doc: &Document) -> FlatCells {
    let mut out = FlatCells::default();
    let style = &doc.drawing_style;
    let line = style.world(style.line_width_pt);
    let ink = float(doc.canvas_theme.color([0; 3]));
    let backdrop = float(doc.canvas_theme.background());
    // Beside a 3D model (Both) the 2D drawing keeps its own cell too.
    for model in models.iter().filter(|m| m.display != Display::ThreeD) {
        let (Some(cell), Some(fit)) = (&model.cell, Flat::fit(doc, model)) else {
            continue;
        };
        let place = |p| fit.place(p);
        let project = |q: [f32; 3]| Point::new(q[0], -q[1]);
        // The box and its labels hold every cell shown.
        let repeat = model.repeat.map(|n| i32::from(n.clamp(1, MAX_REPEAT)));
        let sites = shown_sites(doc, model);
        let at_origin: HashSet<u64> = model
            .atoms
            .iter()
            .filter(|a| cell.fractional(a.xyz).iter().all(|f| f.abs() < ON_FACE))
            .map(|a| a.id)
            .collect();
        let crowded = [0, 1, 2].map(|k| {
            let mut end = [0; 3];
            if let (Some(slot), Some(n)) = (end.get_mut(k), repeat.get(k)) {
                *slot = *n;
            }
            sites
                .iter()
                .any(|(id, c)| *c == end && at_origin.contains(id))
        });
        let view = CellView {
            place: &place,
            project: &project,
            camera: None,
            width: line,
            size: style.font_size(),
            crowded,
            occluders: None,
        };
        let Some(whole) = model.whole_cell() else {
            continue;
        };
        let (hidden, edges, marks) = cell_ink(&view, &whole, ink, backdrop);
        out.behind.extend(hidden);
        out.behind.extend(seams(&view, cell, repeat, ink, backdrop));
        out.front.extend(edges);
        out.above.extend(marks);
        let cells = grid(repeat);
        let inside = |c: [i32; 3]| cells.contains(&c);
        let mut shown_cells: Vec<[i32; 3]> = sites.iter().map(|(_, c)| *c).collect();
        shown_cells.sort_unstable();
        shown_cells.dedup();
        // The copies of the cell and of the atoms on its far faces, lighter,
        // with the bonds between them.
        let mut copies = None;
        let mut ghost_labels = vec![];
        if sites.len() > model.atoms.len()
            && let Some((ghost, index)) = ghosts(doc, model, cell, &fit, &sites)
        {
            let copied = drawn_copies(ghost, model.copy_opacity);
            out.behind.extend(copied.behind.iter().cloned());
            ghost_labels.extend(copied.labels.iter().cloned());
            copies = Some((copied, index));
        }
        // Each bond leaving the cells shown is a short, light dashed stub
        // from its atom's label, a little over a third of the way to the
        // partner's copy, so it hints at the next cell without reaching far
        // past the box.
        let at = |id: u64| model.atoms.iter().find(|a| a.id == id).map(|a| a.xyz);
        let origin = fit.place([0.; 3]);
        for c in &cell.crossing {
            let (Some(pa), Some(pb)) = (at(c.a), at(c.b)) else {
                continue;
            };
            let far = zip3(pb, cell.translation(c.image), |p, t| p + t);
            let stub = sub(fit.place(sub(far, pa).map(|v| v * STUB)), origin);
            let image = c.image.map(i32::from);
            for (id, partner, sign) in [(c.a, c.b, 1), (c.b, c.a, -1)] {
                // From every shown copy, the far-face ones included.
                for &from in &shown_cells {
                    let to = zip3(from, image, |f, i| f + sign * i);
                    let drawn = copies
                        .as_ref()
                        .is_some_and(|(_, index)| index.contains_key(&(partner, to)));
                    if inside(to) || drawn {
                        continue;
                    }
                    let (label_doc, atom, alpha) = if from == [0; 3] {
                        (doc, doc.atom(id), 1.)
                    } else {
                        let Some((copied, index)) = &copies else {
                            continue;
                        };
                        let ghost = &copied.ghost;
                        let copy = index.get(&(id, from)).and_then(|i| ghost.atom(*i));
                        (ghost, copy, model.copy_opacity)
                    };
                    let Some(atom) = atom.filter(|a| label_doc.atom_visible(a.id)) else {
                        continue;
                    };
                    let s = sign as f32;
                    if let Some(wire) =
                        stub_wire(label_doc, atom, (s * stub[0], -s * stub[1]), ink, backdrop)
                    {
                        out.behind.push(if alpha < 1. {
                            Primitive::Opacity {
                                alpha,
                                primitive: Box::new(wire),
                            }
                        } else {
                            wire
                        });
                    }
                }
            }
        }
        out.front.extend(ghost_labels);
        out.haloed.extend(model.atoms.iter().map(|a| a.id));
    }
    out
}

/// A crystal repeat's copies as drawn: their drawing, its bonds lighter
/// and its labels lighter on their halo.
struct Copied {
    ghost: Document,
    opacity: f32,
    /// The fonts it was laid out with, see [`crate::style::font_generation`].
    fonts: usize,
    behind: Vec<Primitive>,
    labels: Vec<Primitive>,
}

/// `ghost` drawn, or as it was the last few times it was the same, so an
/// edit elsewhere does not draw every copy again.
fn drawn_copies(ghost: Document, opacity: f32) -> std::rc::Rc<Copied> {
    let fonts = crate::style::font_generation();
    let kept = COPIES.with_borrow(|kept| {
        kept.iter()
            .find(|c| c.fonts == fonts && c.opacity == opacity && c.ghost == ghost)
            .cloned()
    });
    if let Some(copied) = kept {
        return copied;
    }
    // The copies' bonds lie under the drawing's; their labels go over
    // the cell's edges on a halo of paper, as the drawing's own labels
    // do, so no edge runs through a copy on a corner.
    let (labels, rest): (Vec<_>, Vec<_>) = crate::scene::primitives(&ghost)
        .into_iter()
        .filter(|p| !matches!(p, Primitive::Halo { .. }))
        .partition(is_text);
    let lighter = |p| Primitive::Opacity {
        alpha: opacity,
        primitive: Box::new(p),
    };
    let behind = rest.into_iter().map(lighter).collect();
    let mut ghost_labels = vec![];
    if !labels.is_empty() && opacity > 0. {
        // As for the drawing's labels, the middle of each glyph's
        // box is covered too, so no edge shows through a counter.
        let plain: Vec<_> = labels.iter().map(without_opacity).collect();
        let middles = crate::scene::label_ink_boxes(&plain)
            .into_iter()
            .map(|(lo, hi)| {
                let inset = (hi.x - lo.x).min(hi.y - lo.y) * 0.25;
                let (lo, hi) = (lo.offset(inset, inset), hi.offset(-inset, -inset));
                Primitive::Polygon(vec![lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)])
            });
        ghost_labels.push(Primitive::Halo {
            radius: crate::scientific::label_halo_radius(),
            primitives: labels.iter().cloned().chain(middles).collect(),
        });
        ghost_labels.extend(labels.into_iter().map(lighter));
    }
    let copied = std::rc::Rc::new(Copied {
        ghost,
        opacity,
        fonts,
        behind,
        labels: ghost_labels,
    });
    COPIES.with_borrow_mut(|kept| {
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push(copied.clone());
    });
    copied
}

/// `p` without its fading.
fn without_opacity(p: &Primitive) -> Primitive {
    match p {
        Primitive::Opacity { primitive, .. } => without_opacity(primitive),
        other => other.clone(),
    }
}

/// Whether `p` is text, as atom labels are, perhaps faded.
fn is_text(p: &Primitive) -> bool {
    match p {
        Primitive::Text { .. } => true,
        Primitive::Opacity { primitive, .. } => is_text(primitive),
        _ => false,
    }
}

/// A dashed stub from `atom`'s label along `(dx, dy)` in drawing units, or
/// `None` where one seen nearly end-on would be a speck beside its label.
fn stub_wire(
    doc: &Document,
    atom: &Atom,
    (dx, dy): (f32, f32),
    ink: [f32; 3],
    backdrop: [f32; 3],
) -> Option<Primitive> {
    let style = &doc.drawing_style;
    let line = style.world(style.line_width_pt);
    let length = dx.hypot(dy);
    if length < 0.1 {
        return None;
    }
    let (ux, uy) = (dx / length, dy / length);
    let boxes = crate::scene::atom_label_ink_boxes(atom, doc);
    let margin = style.world(style.margin_width_pt);
    let from = crate::scene::label_end(atom.position, ux, uy, &boxes, length, margin);
    let to = atom.position.offset(dx, dy);
    (from.distance(to) >= style.font_size() / 4.).then_some(Primitive::Wire {
        from,
        to,
        width: line,
        color: rgb(mix(ink, backdrop, 0.45)),
        dash: line * 2.5,
    })
}

/// Every cell of a `repeat` of cells, the model's own first.
fn grid(repeat: [i32; 3]) -> Vec<[i32; 3]> {
    let [na, nb, nc] = repeat;
    (0..na)
        .flat_map(|i| (0..nb).flat_map(move |j| (0..nc).map(move |k| [i, j, k])))
        .collect()
}

/// Thin, light lines where neighbouring cells of a repeat meet, round the
/// outside of the box: each inner lattice plane's outline.
fn seams(
    view: &CellView,
    cell: &Cell,
    repeat: [i32; 3],
    ink: [f32; 3],
    backdrop: [f32; 3],
) -> Vec<Primitive> {
    let mut out = vec![];
    let color = rgb(mix(ink, backdrop, 0.7));
    let n = repeat.map(|v| v as f32);
    for k in 0..3 {
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        for t in 1..repeat.get(k).copied().unwrap_or(1) {
            let ring = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(u, v)| {
                let mut f = [0.; 3];
                let at = |axis: usize| n.get(axis).copied().unwrap_or(1.);
                for (axis, value) in [(k, t as f32), (k1, u * at(k1)), (k2, v * at(k2))] {
                    if let Some(slot) = f.get_mut(axis) {
                        *slot = value;
                    }
                }
                (view.project)((view.place)(cell.at(f)))
            });
            for (i, from) in ring.iter().enumerate() {
                let to = ring.get((i + 1) % 4).copied().unwrap_or(*from);
                out.push(Primitive::Wire {
                    from: *from,
                    to,
                    width: view.width * 0.6,
                    color,
                    dash: 0.,
                });
            }
        }
    }
    out
}

/// Where each atom's copy in each cell of a repeat went, by atom and cell.
type Copies = HashMap<(u64, [i32; 3]), u64>;

/// Every copy of `model`'s atoms its drawing and 3D model show, by atom and cell:
/// each atom in every cell of the repeat, and again, as crystallographers
/// draw a cell, one cell on along each axis where it lies on the near face of
/// that axis, so the far faces, edges and corners of the whole repeat are
/// filled too. A molecule goes by its centre, so it is copied whole.
pub fn shown_sites(doc: &Document, model: &Model3d) -> Vec<(u64, [i32; 3])> {
    let Some(cell) = &model.cell else {
        return model.atoms.iter().map(|a| (a.id, [0; 3])).collect();
    };
    let repeat = model.repeat.map(|n| i32::from(n.clamp(1, MAX_REPEAT)));
    // Molecules: groups joined by bonds inside the cell and none leaving it.
    let index: HashMap<u64, usize> = model
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let mut group: Vec<usize> = (0..model.atoms.len()).collect();
    fn root(group: &[usize], mut i: usize) -> usize {
        while let Some(&up) = group.get(i).filter(|up| **up != i) {
            i = up;
        }
        i
    }
    for bond in &doc.bonds {
        if let (Some(&a), Some(&b)) = (index.get(&bond.a), index.get(&bond.b)) {
            let (ra, rb) = (root(&group, a), root(&group, b));
            if let Some(slot) = group.get_mut(ra) {
                *slot = rb;
            }
        }
    }
    let network: HashSet<usize> = cell
        .crossing
        .iter()
        .flat_map(|c| [c.a, c.b])
        .filter_map(|id| index.get(&id).map(|i| root(&group, *i)))
        .collect();
    let mut centres: HashMap<usize, ([f32; 3], f32)> = HashMap::new();
    for (i, atom) in model.atoms.iter().enumerate() {
        let entry = centres.entry(root(&group, i)).or_insert(([0.; 3], 0.));
        entry.0 = zip3(entry.0, atom.xyz, |s, p| s + p);
        entry.1 += 1.;
    }
    let mut sites = vec![];
    let [na, nb, nc] = repeat;
    for i in 0..=na {
        for j in 0..=nb {
            for k in 0..=nc {
                let c = [i, j, k];
                for (n, atom) in model.atoms.iter().enumerate() {
                    let r = root(&group, n);
                    let point = match centres.get(&r) {
                        Some((sum, count)) if !network.contains(&r) => sum.map(|v| v / count),
                        _ => atom.xyz,
                    };
                    let f = cell.fractional(point);
                    let shown = (0..3).all(|axis| {
                        let (at, n) = (c.get(axis), repeat.get(axis));
                        at < n || f.get(axis).is_some_and(|v| v.abs() < ON_FACE)
                    });
                    if shown {
                        sites.push((atom.id, c));
                    }
                }
            }
        }
    }
    sites
}

/// How near a fractional coordinate must be to 0 for an atom to lie on a
/// face of its cell.
const ON_FACE: f32 = 1e-3;

/// The copies of `model`'s atoms at `sites` (by atom and cell, the model's
/// own included) at their places in the drawing, with each cell's bonds and
/// the bonds between cells where both ends are shown, as a drawing of their
/// own, and where each atom's copy in each cell went.
fn ghosts(
    doc: &Document,
    model: &Model3d,
    cell: &Cell,
    fit: &Flat,
    sites: &[(u64, [i32; 3])],
) -> Option<(Document, Copies)> {
    let mut ghost = Document {
        canvas_theme: doc.canvas_theme,
        color_theme: doc.color_theme,
        custom_theme: doc.custom_theme.clone(),
        drawing_style: doc.drawing_style.clone(),
        atom_labels: doc.atom_labels.clone(),
        highlight_style: doc.highlight_style,
        ..Default::default()
    };
    let origin = fit.place([0.; 3]);
    let mut index = HashMap::new();
    for (next, &(id, c)) in (1..).zip(sites) {
        let atom = doc.atom(id)?;
        let shift = sub(fit.place(cell.at(c.map(|v| v as f32))), origin);
        let mut copy = atom.clone();
        copy.id = next;
        copy.position = atom.position.offset(shift[0], -shift[1]);
        copy.depth = atom.depth + shift[2];
        index.insert((id, c), next);
        ghost.atoms.push(copy);
    }
    for (a, b, source) in site_bonds(doc, model, sites) {
        let (a, b) = (a as u64 + 1, b as u64 + 1);
        let mut bond = match source {
            SiteBond::Drawing(bond) => bond.clone(),
            SiteBond::Crossing(order) => Bond::plain(a, b, order, "plain"),
        };
        (bond.a, bond.b) = (a, b);
        ghost.bonds.push(bond);
    }
    (!ghost.atoms.is_empty()).then_some((ghost, index))
}

enum SiteBond<'a> {
    Drawing(&'a Bond),
    Crossing(u8),
}

/// Bonds within and between the shown cells. Both renderers use the same copy topology.
fn site_bonds<'a>(
    doc: &'a Document,
    model: &Model3d,
    sites: &[(u64, [i32; 3])],
) -> Vec<(usize, usize, SiteBond<'a>)> {
    let index: HashMap<_, _> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| (*site, i))
        .collect();
    let mut cells: Vec<_> = sites.iter().map(|(_, c)| *c).collect();
    cells.sort_unstable();
    cells.dedup();
    let ids = model.ids();
    let mut out = vec![];
    for c in cells {
        for bond in doc.bonds.iter().filter(|b| ids.contains(&b.a)) {
            if let (Some(&a), Some(&b)) = (index.get(&(bond.a, c)), index.get(&(bond.b, c))) {
                out.push((a, b, SiteBond::Drawing(bond)));
            }
        }
        for x in model.cell.iter().flat_map(|cell| &cell.crossing) {
            let to = zip3(c, x.image.map(i32::from), |c, i| c + i);
            if let (Some(&a), Some(&b)) = (index.get(&(x.a, c)), index.get(&(x.b, to))) {
                out.push((a, b, SiteBond::Crossing(x.order)));
            }
        }
    }
    out
}

/// A direction a crystal's drawing or 3D model can look along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    A,
    B,
    C,
    /// The body diagonal a + b + c.
    Diagonal,
}

impl Along {
    pub const ALL: [Self; 4] = [Self::A, Self::B, Self::C, Self::Diagonal];

    pub fn name(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
            Self::C => "c",
            Self::Diagonal => "[111]",
        }
    }

    /// The rotation looking straight down this direction of `cell`, with c
    /// up, or b up looking down c.
    pub fn rotation(self, cell: &Cell) -> [f32; 4] {
        quaternion(self.basis(cell))
    }

    /// The rows of the rotation looking straight down this direction of
    /// `cell`, with c up, or b up looking down c.
    fn basis(self, cell: &Cell) -> [[f64; 3]; 3] {
        type V = [f64; 3];
        let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |v: V| {
            let n = dot(v, v).sqrt().max(1e-300);
            v.map(|x| x / n)
        };
        let [a, b, c] = cell.vectors.map(|v| v.map(f64::from));
        let (toward, up) = match self {
            Self::A => (a, c),
            Self::B => (b, c),
            Self::C => (c, b),
            Self::Diagonal => (zip3(zip3(a, b, |a, b| a + b), c, |s, c| s + c), c),
        };
        let z = unit(toward);
        let d = dot(up, z);
        let y = unit(zip3(up, z, |u, z| u - d * z));
        let x = [
            y[1] * z[2] - y[2] * z[1],
            y[2] * z[0] - y[0] * z[2],
            y[0] * z[1] - y[1] * z[0],
        ];
        [x, y, z]
    }
}

/// Place each of `model`'s 2D atoms where its view shows them, at its 2D
/// scale ([`flat_scale`]), keeping their depth, as MOL import keeps 3D
/// coordinates; a linear carbon, as CO₂'s, shows its C.
pub fn lay_out_flat(doc: &mut Document, model: &Model3d) {
    let units = flat_scale(doc, model);
    let positions: HashMap<u64, [f32; 3]> = viewed(doc, model).into_iter().collect();
    let linear: HashSet<u64> = model
        .geometry_sources()
        .into_iter()
        .flatten()
        .filter(|id| linear_carbon(doc, model, *id))
        .collect();
    for atom in &mut doc.atoms {
        if let Some([x, y, z]) = positions.get(&atom.id) {
            atom.position = Point::new(x * units, -y * units);
            atom.depth = z * units;
        }
        if linear.contains(&atom.id) {
            atom.display.carbons = Some(crate::atom_labels::Carbons::All);
        }
    }
    lay_out_attachments(doc, model);
}

/// Project fixed haptic anchors from their real member atoms without adding
/// dummy atoms to the retained model or its calculation frame.
pub fn lay_out_attachments(doc: &mut Document, model: &Model3d) {
    let anchors: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| {
            model.contains(a.id) && a.attachment == Some(crate::attachments::Kind::MultiCenter)
        })
        .filter_map(|a| {
            let members = a
                .centroid
                .iter()
                .map(|&id| doc.atom(id))
                .collect::<Option<Vec<_>>>()?;
            let n = members.len() as f32;
            Some((
                a.id,
                Point::new(
                    members.iter().map(|a| a.position.x).sum::<f32>() / n,
                    members.iter().map(|a| a.position.y).sum::<f32>() / n,
                ),
                members.iter().map(|a| a.depth).sum::<f32>() / n,
            ))
        })
        .collect();
    for (id, position, depth) in anchors {
        if let Some(a) = doc.atom_mut(id) {
            a.position = position;
            a.depth = depth;
        }
    }
}

/// Turn model `index`'s crystal to look along `along` and lay its 2D drawing
/// out again, centred where it was; returns whether the drawing changed.
pub fn look_along(doc: &mut Document, index: usize, along: Along) -> bool {
    let Some(model) = doc.models.get(index) else {
        return false;
    };
    let Some(cell) = &model.cell else {
        return false;
    };
    let mut turned = model.clone();
    turned.along = Some(along);
    turned.rotation = along_view(doc, model, cell, along).1;
    let before = layout_center(doc, model);
    let atoms = doc.atoms.clone();
    lay_out_flat(doc, &turned);
    if let (Some(before), Some(after)) = (before, layout_center(doc, &turned)) {
        let (dx, dy) = (before.x - after.x, before.y - after.y);
        for atom in doc.atoms.iter_mut().filter(|a| turned.contains(a.id)) {
            atom.position = atom.position.offset(dx, dy);
        }
    }
    let changed = doc.atoms != atoms || doc.models.get(index) != Some(&turned);
    if let Some(slot) = doc.models.get_mut(index) {
        *slot = turned;
    }
    changed
}

/// The direction along which the atom labels of every cell `model` shows
/// keep nearly as far apart as the best view, preferring a lattice axis.
pub fn best_along(doc: &Document, model: &Model3d) -> Along {
    let Some(cell) = &model.cell else {
        return Along::C;
    };
    let views = Along::ALL.map(|along| (along_view(doc, model, cell, along).0, along));
    let best = views.iter().map(|v| v.0).fold(f32::NEG_INFINITY, f32::max);
    // Prefer a lattice axis when its labels keep nearly as far apart.
    views
        .into_iter()
        .find(|v| v.0 >= if best >= 1. { 1. } else { 0.9 * best })
        .map_or(Along::C, |(_, along)| along)
}

/// The view looking along `along`, tilted a little, at most about 15°, where
/// that keeps labels of atoms stacked one behind another apart, as rock
/// salt's along c; with the atom-label pair clearance over every cell shown.
fn along_view(doc: &Document, model: &Model3d, cell: &Cell, along: Along) -> (f32, [f32; 4]) {
    let k = flat_scale(doc, model) / doc.drawing_style.font_size().max(1e-3);
    let repeat = model.repeat.map(|n| i32::from(n.clamp(1, MAX_REPEAT)));
    let labelled: HashMap<_, _> = model
        .labelled(doc)
        .into_iter()
        .map(|(id, p, n)| (id, (p, n)))
        .collect();
    let atoms: Vec<_> = shown_sites(doc, model)
        .into_iter()
        .filter_map(|(id, c)| {
            let (p, n) = labelled.get(&id)?;
            let shift = cell.at(c.map(|v| v as f32));
            Some((zip3(*p, shift, |p, s| (p + s) * k), *n))
        })
        .collect();
    let vectors = [0, 1, 2].map(|i| {
        let n = repeat.get(i).copied().unwrap_or(1) as f32 * k;
        cell.vectors
            .get(i)
            .copied()
            .unwrap_or_default()
            .map(|v| v * n)
    });
    let labels = CrystalLabels {
        atoms: &atoms,
        bonds: HashSet::new(),
        stubs: &[],
        lines: &[],
    };
    let basis = along.basis(cell);
    let mut views = vec![];
    for i in 0..=5 {
        for j in -5..=5 {
            let (x, y) = (0.05 * f64::from(i), 0.05 * f64::from(j));
            let q = tilted(basis, x, y);
            let (pairs, score) = separation(q, &labels, vectors);
            views.push((score, x.hypot(y), q, pairs));
        }
    }
    let pairs = views.iter().map(|v| v.3).fold(f32::NEG_INFINITY, f32::max);
    views.retain(|v| v.3 >= if pairs >= 1. { 1. } else { 0.9 * pairs });
    let best = views.iter().map(|v| v.0).fold(f32::NEG_INFINITY, f32::max);
    let good = 0.9 * best.min(GOOD_SEPARATION);
    views
        .into_iter()
        .filter(|v| v.0 >= good)
        .min_by(|u, v| u.1.total_cmp(&v.1))
        .map_or((pairs, quaternion(basis)), |(_, _, q, pairs)| (pairs, q))
}

/// How much of a bond leaving the cell its 2D stub draws.
const STUB: f32 = 0.4;

/// A parallel projection of a model onto its 2D drawing: each point in
/// ångström to drawing x, y up and depth. Where the atoms span space it is
/// the least-squares fit to the 2D atoms, exact for any linear layout, so the
/// box follows the drawing however it was laid out, moved or transformed.
/// Where they lie in one plane or line (as silicon's two atoms), it is the
/// model's view at the scale the atoms show, turned or mirrored in the
/// drawing's plane as far as the atoms were since, placed on the atoms.
struct Flat {
    rows: [[f64; 3]; 3],
    offset: [f64; 3],
}

impl Flat {
    fn fit(doc: &Document, model: &Model3d) -> Option<Self> {
        type V = [f64; 3];
        let pairs: Vec<(V, V)> = model
            .atoms
            .iter()
            .zip(model.geometry_sources())
            .filter_map(|(p, source)| {
                let a = doc.atom(source?)?;
                let to = [a.position.x, -a.position.y, a.depth];
                Some((p.xyz.map(f64::from), to.map(f64::from)))
            })
            .collect();
        let n = pairs.len() as f64;
        if pairs.is_empty() {
            return None;
        }
        let add = |u: V, v: V| zip3(u, v, |x, y| x + y);
        let dot = |u: V, v: V| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
        let (sx, sy) = pairs.iter().fold(([0.; 3], [0.; 3]), |(sx, sy), (x, y)| {
            (add(sx, *x), add(sy, *y))
        });
        let (mx, my) = (sx.map(|v| v / n), sy.map(|v| v / n));
        // Sums of the centred outer products x xᵀ and y xᵀ.
        let outer = |u: V, v: V| u.map(|a| v.map(|b| a * b));
        let (xx, yx) = pairs
            .iter()
            .fold(([[0.; 3]; 3], [[0.; 3]; 3]), |(xx, yx), (x, y)| {
                let (x, y) = (zip3(*x, mx, |a, b| a - b), zip3(*y, my, |a, b| a - b));
                (zip3(xx, outer(x, x), add), zip3(yx, outer(y, x), add))
            });
        let [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]] = xx;
        let det = a00 * (a11 * a22 - a12 * a21) - a01 * (a10 * a22 - a12 * a20)
            + a02 * (a10 * a21 - a11 * a20);
        let spread = (a00 + a11 + a22) / 3.;
        let solved = (spread > 1e-9 && det > 1e-6 * spread.powi(3))
            .then(|| {
                let rows: Option<Vec<V>> = yx.iter().map(|b| solve3(xx, *b)).collect();
                <[V; 3]>::try_from(rows?).ok()
            })
            .flatten();
        let rows = match solved {
            Some(rows) => rows,
            None => {
                // The scale the atoms show, else the crystal's 2D scale.
                let moved: f64 = pairs
                    .iter()
                    .map(|(_, y)| {
                        let d = zip3(*y, my, |a, b| a - b);
                        dot(d, d)
                    })
                    .sum();
                let scale = if spread > 1e-9 {
                    (moved / (3. * spread)).sqrt()
                } else {
                    f64::from(flat_scale(doc, model))
                };
                let [e0, e1, e2] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
                    .map(|e| rotate(model.rotation, e).map(|v| f64::from(v) * scale));
                let [r0, r1, r2] = [
                    [e0[0], e1[0], e2[0]],
                    [e0[1], e1[1], e2[1]],
                    [e0[2], e1[2], e2[2]],
                ];
                // The drawing may have been turned or flipped since: the
                // turn (or mirror and turn) in its plane that best takes the
                // view's places of the atoms to where they are drawn.
                let turn = |mirror: f64| {
                    let (mut along, mut across) = (0., 0.);
                    for (x, y) in &pairs {
                        let d = zip3(*x, mx, |a, b| a - b);
                        let (ux, uy) = (mirror * dot(r0, d), dot(r1, d));
                        let (vx, vy) = (y[0] - my[0], y[1] - my[1]);
                        along += ux * vx + uy * vy;
                        across += ux * vy - uy * vx;
                    }
                    (along.hypot(across), across.atan2(along))
                };
                let ((fit, angle), mirror) = [1., -1.].map(|m| (turn(m), m)).into_iter().fold(
                    ((f64::NEG_INFINITY, 0.), 1.),
                    |best, next| {
                        if next.0.0 > best.0.0 + 1e-9 {
                            next
                        } else {
                            best
                        }
                    },
                );
                let (sin, cos) = if fit > 1e-9 {
                    angle.sin_cos()
                } else {
                    (0., 1.)
                };
                let mirrored = r0.map(|v| v * mirror);
                [
                    zip3(mirrored, r1, |a, b| cos * a - sin * b),
                    zip3(mirrored, r1, |a, b| sin * a + cos * b),
                    r2,
                ]
            }
        };
        let offset = zip3(my, rows.map(|r| dot(r, mx)), |y, v| y - v);
        Some(Self { rows, offset })
    }

    fn place(&self, p: [f32; 3]) -> [f32; 3] {
        let p = p.map(f64::from);
        let moved = self.rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2]);
        zip3(moved, self.offset, |v, o| v + o).map(|v| v as f32)
    }
}

/// The solution of the symmetric system `a x = b`, by its adjugate.
fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]] = a;
    let c00 = a11 * a22 - a12 * a21;
    let c01 = a12 * a20 - a10 * a22;
    let c02 = a10 * a21 - a11 * a20;
    let c11 = a00 * a22 - a02 * a20;
    let c12 = a01 * a20 - a00 * a21;
    let c22 = a00 * a11 - a01 * a10;
    let det = a00 * c00 + a01 * c01 + a02 * c02;
    if !det.is_normal() {
        return None;
    }
    let [b0, b1, b2] = b;
    let x = [
        c00 * b0 + c01 * b1 + c02 * b2,
        c01 * b0 + c11 * b1 + c12 * b2,
        c02 * b0 + c12 * b1 + c22 * b2,
    ]
    .map(|v| v / det);
    x.iter().all(|v| v.is_finite()).then_some(x)
}

#[cfg(test)]
mod crystal_3d_tests;
#[cfg(test)]
mod opening_tests;
#[cfg(test)]
mod ortep_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;

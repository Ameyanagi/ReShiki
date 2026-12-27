//! Orbital meshes and their projection into a model's picture.
// Fixed three-axis arrays, and mesh and atom indices made by the mesher and
// the model's own geometry.
#![allow(clippy::indexing_slicing)]
use super::mesh::{self, Grid, Mesh};
use super::visible::{self, Input, Line, Occluder, Visible};
use super::{Figure, Fill, Look, OrbitalRef, fit, volume};
use crate::canvas_theme::CanvasTheme;
use crate::document::{Document, Point};
use crate::graphics::PathCommand;
use crate::models3d::{
    BLACK, Model3d, ModelPaint, Style, View, WHITE, dot, float, mix, rgb, rotate, sub,
};
use crate::scene::{Outline, Primitive, SurfaceFill, SurfaceGroup, SurfaceStroke};
use crate::science::{self, Freshness};
use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Triangle budgets for the drawing and export, and for a typical turn.
pub const DETAIL: [usize; 2] = [20_000, 4_000];
/// Fit error of outlines, outline runs and mesh lines, and of shading-tone
/// contours (clipped to their region, so they may stray further), in
/// drawing units.
pub(super) const FIT_ERROR: f32 = 0.04;
const TONE_FIT_ERROR: f32 = 0.75;
// ESP outlines trace the fitted fill. Allow a sub-pixel fit at ordinary
// drawing scale so the stroke does not pick out the mesh's small corners.
const ESP_FIT_ERROR: f32 = 0.25;
const ESP_CONTOUR_RADIUS_ANGSTROM: f32 = 0.15;
// Include the neutral midpoint and both ends of the fixed colour ramp.
const ESP_TONES: usize = 97;
pub(super) const MIN_AREA: f32 = 0.05;
pub(super) const MIN_WIDTH: f32 = 0.12;
const MIN_RUN: f32 = 1.;
const MIN_MESH_RUN: f32 = 0.25;
const TOLERANCE: f32 = 0.03;
const MAX_TONES: usize = 128;
const MAX_GROUPS: usize = 6;
// Full shading returns when the model stops turning.
const TURNING_TONES: usize = 6;
const TONE_STEP: f32 = 1.;
/// The distance between mesh planes, in ångströms.
const MESH_SPACING: f64 = 0.3;
/// The demo's p-function decay, per ångström.
const DECAY: f32 = 1.6;
/// Box margin around the atoms before the mesher grows it, in ångström.
const MARGIN: f32 = 3.;
/// Phase colours on a light and on a dark canvas: positive, negative.
const POSITIVE: [f32; 3] = [61., 111., 214.];
const NEGATIVE: [[f32; 3]; 2] = [[236., 238., 242.], [205., 210., 218.]];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Demo {
    /// One sign on every heavy atom: a bonding π orbital.
    Pi,
    /// Signs alternating across bonds: an antibonding π* orbital.
    PiStar,
}

thread_local! {
    static THREAD: std::cell::Cell<Option<(Demo, f32, Look)>> = const { std::cell::Cell::new(None) };
}

/// Turns the analytic demo on or off for this thread, in tests.
pub fn demo_on_this_thread(spec: Option<&str>) -> Result<(), String> {
    THREAD.set(spec.map(parse).transpose()?);
    Ok(())
}

fn switch() -> Option<(Demo, f32, Look)> {
    THREAD.get()
}

fn parse(spec: &str) -> Result<(Demo, f32, Look), String> {
    let mut fields = spec.split(',');
    let field = fields.next().unwrap_or_default();
    let (name, iso) = field.split_once(':').unwrap_or((field, "0.06"));
    let demo = match name {
        "pi" => Demo::Pi,
        "pistar" => Demo::PiStar,
        _ => return Err(format!("Unknown demo surface {name:?}; use pi or pistar")),
    };
    let iso: f32 = iso
        .parse()
        .ok()
        .filter(|v: &f32| v.is_finite() && *v > 0.)
        .ok_or_else(|| format!("Isovalue {iso:?} is not a positive number"))?;
    let mut look = None;
    let mut opacity = None;
    for field in fields {
        let (key, value) = field
            .split_once('=')
            .ok_or_else(|| format!("Surface option {field:?} must use key=value"))?;
        match key {
            "look" if look.is_none() => look = Some(value.parse::<Look>()?),
            "opacity" if opacity.is_none() => {
                opacity = Some(value.parse::<u8>().map_err(|_| {
                    format!("Surface opacity {value:?} must be an integer between 20 and 100")
                })?);
            }
            "look" | "opacity" => return Err(format!("Duplicate surface option {key:?}")),
            _ => return Err(format!("Unknown surface option {key:?}")),
        }
    }
    let look = look.unwrap_or_default();
    Ok((
        demo,
        iso,
        Look::new(look.fill, look.mesh, opacity.unwrap_or(look.opacity))?,
    ))
}

type Meshes = Arc<[Mesh; 2]>;
static REGISTERED: Mutex<Vec<(u64, Meshes)>> = Mutex::new(Vec::new());
const REGISTERED_LIMIT: usize = 24;

type SameGeometry = (Arc<reshiki_qcdata::Frame>, u64, bool);

thread_local! {
    static CUBE_GEOMETRIES: RefCell<Vec<SameGeometry>> = const { RefCell::new(Vec::new()) };
}

fn cube_geometry_matches(doc: &Document, model: &Model3d, volume: &volume::Volume) -> Option<bool> {
    // Rotation, translation and panel placement leave physical coordinates
    // unchanged. Hash the source symbols as well to catch atom label edits.
    let mut stamp = DefaultHasher::new();
    for (i, atom) in model.atoms.iter().enumerate() {
        (model.symbol(doc, i)?, atom.xyz.map(f32::to_bits)).hash(&mut stamp);
    }
    for hydrogen in &model.hydrogens {
        hydrogen.xyz.map(f32::to_bits).hash(&mut stamp);
    }
    (
        model.atoms.len(),
        model.hydrogens.len(),
        &model.frame_atom_order,
    )
        .hash(&mut stamp);
    let stamp = stamp.finish();
    CUBE_GEOMETRIES.with_borrow_mut(|entries| {
        if let Some(index) = entries
            .iter()
            .position(|(geometry, key, _)| *key == stamp && Arc::ptr_eq(geometry, &volume.geometry))
        {
            let entry = entries.remove(index);
            let matches = entry.2;
            entries.push(entry);
            return Some(matches);
        }
        let matches = volume.matches(&model.in_frame_order(model.points(doc)?));
        if entries.len() == REGISTERED_LIMIT {
            entries.remove(0);
        }
        entries.push((Arc::clone(&volume.geometry), stamp, matches));
        Some(matches)
    })
}

/// A cube surface that still matches the atoms of the displayed model.
pub fn volume_build(doc: &Document, model: &Model3d) -> Option<volume::Build> {
    cube_volume(doc, model)?.build()
}

pub(in crate::models3d) fn cube_volume<'a>(
    doc: &Document,
    model: &'a Model3d,
) -> Option<&'a volume::Volume> {
    if !supported(model) || model.display == crate::models3d::Display::TwoD {
        return None;
    }
    let volume = model.volume.as_ref()?;
    volume.placed?;
    cube_geometry_matches(doc, model, volume)?.then_some(volume)
}

/// The mesh identity of the model's placed surface and geometry.
pub fn key(doc: &Document, model: &Model3d) -> Option<u64> {
    if let Some(build) = volume_build(doc, model) {
        return Some(volume_key(&build));
    }
    let figure = model.surface.as_ref()?;
    let points = model.points(doc)?;
    if points.is_empty() {
        return None;
    }
    let mut hash = DefaultHasher::new();
    (
        &figure.orbital.result,
        figure.orbital.spin,
        figure.orbital.index,
        figure.orbital.localized,
        figure.iso.to_bits(),
    )
        .hash(&mut hash);
    for (element, xyz) in points {
        (element, xyz.map(f32::to_bits)).hash(&mut hash);
    }
    Some(hash.finish())
}

pub fn volume_key(build: &volume::Build) -> u64 {
    let mut hash = DefaultHasher::new();
    ("cube", build.identity()).hash(&mut hash);
    hash.finish()
}

/// Counts registrations, so a cached picture of an unchanged drawing knows a
/// new mesh may change it.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many meshes have been registered in this process.
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Registers drawing and turning meshes, in that order.
pub fn register(key: u64, meshes: Arc<[Mesh; 2]>) {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Ok(mut entries) = REGISTERED.lock() else {
        return;
    };
    entries.retain(|(k, _)| *k != key);
    if entries.len() == REGISTERED_LIMIT {
        entries.remove(0);
    }
    entries.push((key, meshes));
}

/// Prefix of [`super::OrbitalRef::result`] for an orbital along a reaction path.
/// Such a figure lives only in a playback or thumbnail document: its meshes come
/// from [`register_path`], keyed by the whole reference, not from a stored result.
pub const PATH_ORBITAL: &str = "path:";
static PATH_REGISTERED: Mutex<Vec<(String, Meshes)>> = Mutex::new(Vec::new());
/// Every sample of one path (at most `walsh::MAX_SAMPLES`), twice over, so
/// scrubbing and a second selected orbital never evict each other.
pub const PATH_LIMIT: usize = 64;

/// Registers drawing and turning meshes of a path orbital, in that order.
pub fn register_path(key: String, meshes: Meshes) {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Ok(mut entries) = PATH_REGISTERED.lock() else {
        return;
    };
    entries.retain(|(k, _)| *k != key);
    if entries.len() == PATH_LIMIT {
        entries.remove(0);
    }
    entries.push((key, meshes));
}

thread_local! {
    static EXPORT_MESHES: std::cell::RefCell<Option<Meshes>> = const { std::cell::RefCell::new(None) };
    /// Lobe colours of each orbital in the export meshes, when a scene gives them.
    static EXPORT_COLORS: std::cell::RefCell<Vec<[[u8; 3]; 2]>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The page colour a scene paints behind the model, when it gives one.
    static EXPORT_PAPER: std::cell::Cell<Option<[u8; 3]>> = const { std::cell::Cell::new(None) };
}

/// Resolve the export worker's figure without changing the canvas mesh generation.
pub const EXPORT_ORBITAL: &str = "path:export";

pub fn with_export_meshes<T>(meshes: Meshes, draw: impl FnOnce() -> T) -> T {
    with_scene_meshes(meshes, Vec::new(), None, draw)
}

/// [`with_export_meshes`] for meshes merging several orbitals
/// ([`Mesh::orbital`]), with one positive and negative colour per orbital.
pub fn with_scene_meshes<T>(
    meshes: Meshes,
    colors: Vec<[[u8; 3]; 2]>,
    paper: Option<[u8; 3]>,
    draw: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Meshes>, Vec<[[u8; 3]; 2]>, Option<[u8; 3]>);
    impl Drop for Restore {
        fn drop(&mut self) {
            EXPORT_MESHES.with_borrow_mut(|active| *active = self.0.take());
            EXPORT_COLORS.with_borrow_mut(|active| *active = std::mem::take(&mut self.1));
            EXPORT_PAPER.set(self.2);
        }
    }
    let _restore = Restore(
        EXPORT_MESHES.replace(Some(meshes)),
        EXPORT_COLORS.replace(colors),
        EXPORT_PAPER.replace(paper),
    );
    draw()
}

/// The page colour an outline or empty fill paints: the scene's, when it
/// gives one, or the model's backdrop.
pub(in crate::models3d) fn page(backdrop: [u8; 3]) -> [u8; 3] {
    EXPORT_PAPER.get().unwrap_or(backdrop)
}

/// A registered path orbital, promoted as recently used.
pub fn path_registered(key: &str) -> Option<Meshes> {
    if key == EXPORT_ORBITAL {
        return EXPORT_MESHES.with_borrow(Clone::clone);
    }
    let mut entries = PATH_REGISTERED.lock().ok()?;
    let at = entries.iter().position(|(k, _)| k == key)?;
    let entry = entries.remove(at);
    let meshes = Arc::clone(&entry.1);
    entries.push(entry);
    Some(meshes)
}

/// Finds and promotes a recently registered pair of meshes.
pub fn registered(key: u64) -> Option<Arc<[Mesh; 2]>> {
    let mut entries = REGISTERED.lock().ok()?;
    let at = entries.iter().position(|(k, _)| *k == key)?;
    let entry = entries.remove(at);
    let meshes = Arc::clone(&entry.1);
    entries.push(entry);
    Some(meshes)
}

/// Identity of the rendered view, independent of the frame's position.
pub fn view_signature(doc: &Document, model: &Model3d) -> String {
    view_signature_on(doc, model, doc.canvas_theme)
}

pub(in crate::models3d) fn view_signature_on(
    doc: &Document,
    model: &Model3d,
    canvas: CanvasTheme,
) -> String {
    let uses_orbital_phases = match cube_volume(doc, model) {
        Some(volume) => volume.placed.is_none_or(|p| p.esp.is_none()),
        None => model.surface.is_some(),
    };
    let phases = uses_orbital_phases.then(|| phase_colors_u8(doc, model, canvas));
    view_signature_with_phases(&view_digest(doc, model, canvas), canvas, phases)
}

// Phase colors are a suffix of the saved view's wire format. When looking
// for an older palette, serialize the model and its sites once per canvas.
fn view_digest(doc: &Document, model: &Model3d, canvas: CanvasTheme) -> Sha256 {
    use crate::models3d as m;

    // Keep the original wire representation so existing snapshots still match.
    #[derive(Serialize)]
    #[serde(remote = "Model3d")]
    struct SignatureModel {
        display: m::Display,
        atoms: Vec<m::Placed>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        hydrogens: Vec<m::Hydrogen>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fingerprint: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        generated: Option<m::Generated>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        linked_atoms: Vec<u64>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        file_geometry: bool,
        #[serde(skip_serializing_if = "m::polish::is_zero")]
        seed: i32,
        #[serde(skip_serializing_if = "Option::is_none")]
        cell: Option<m::Cell>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        sites: Vec<m::Site>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        notes: Vec<String>,
        rotation: [f32; 4],
        #[serde(getter = "default_offset")]
        offset: Point,
        size: f32,
        style: Style,
        #[serde(skip_serializing_if = "m::is_fifty")]
        probability: m::Probability,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        molecule_only: bool,
        #[serde(skip_serializing_if = "m::is_included")]
        include_solvent: bool,
        look: m::Look,
        #[serde(skip_serializing_if = "m::Labels::is_none")]
        labels: m::Labels,
        depth_fade: f32,
        perspective: f32,
        show_hydrogens: m::Hydrogens,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        charges: bool,
        #[serde(skip_serializing_if = "m::is_one_cell")]
        repeat: [u8; 3],
        #[serde(skip_serializing_if = "m::is_copy_opacity")]
        copy_opacity: f32,
        #[serde(skip_serializing_if = "Option::is_none")]
        along: Option<m::Along>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        manual_along: bool,
        background: m::Background,
        #[serde(
            skip_serializing_if = "Option::is_none",
            serialize_with = "serialize_figure"
        )]
        surface: Option<Figure>,
        force_field: m::ForceField,
        #[serde(skip_serializing_if = "m::is_original")]
        layout: m::Layout,
        #[serde(skip_serializing_if = "Option::is_none")]
        drawn: Option<m::Drawn>,
    }
    fn default_offset(_: &Model3d) -> Point {
        Point::default()
    }
    fn serialize_figure<S: Serializer>(
        figure: &Option<Figure>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct SignatureFigure<'a> {
            orbital: &'a OrbitalRef,
            iso: f32,
            #[serde(flatten)]
            look: Look,
        }
        figure
            .as_ref()
            .map(|figure| SignatureFigure {
                orbital: &figure.orbital,
                iso: figure.iso,
                // Keep Look's wire format free of phase_colors; resolved phase
                // RGBs are mixed into the hash only when they differ from the
                // legacy default, so existing snapshots still match.
                look: Look {
                    phase_colors: None,
                    ..figure.look
                },
            })
            .serialize(serializer)
    }
    #[derive(Serialize)]
    struct WithoutSnapshot<'a>(#[serde(with = "SignatureModel")] &'a Model3d);

    let points = model.points(doc).map(|points| {
        points
            .into_iter()
            .map(|(element, xyz)| (element, xyz.map(f32::to_bits)))
            .collect::<Vec<_>>()
    });
    let mut bytes =
        serde_json::to_vec(&(WithoutSnapshot(model), canvas, points)).unwrap_or_default();
    if let Some(volume) = cube_volume(doc, model)
        && let Some(placement) = volume.placed
    {
        if volume.computed_only() {
            bytes.extend(serde_json::to_vec(&(placement, &volume.computed)).unwrap_or_default());
        } else if let Some(build) = volume.build() {
            bytes.extend(serde_json::to_vec(&(placement, build.identity())).unwrap_or_default());
        }
    }
    Sha256::new_with_prefix(bytes)
}

fn view_signature_with_phases(
    base: &Sha256,
    canvas: CanvasTheme,
    phases: Option<[[u8; 3]; 2]>,
) -> String {
    let mut digest = base.clone();
    if let Some(phases) = phases.filter(|&colors| colors != figure_colors(canvas.is_dark())) {
        digest.update(serde_json::to_vec(&phases).unwrap_or_default());
    }
    format!("{:x}", digest.finalize())
}

pub(crate) fn supports_style(style: Style) -> bool {
    !matches!(style, Style::Wireframe | Style::Ellipsoids)
}

fn supported(model: &Model3d) -> bool {
    model.cell.is_none() && supports_style(model.style)
}

/// Whether this figure's molecule and displayed geometry still match its result.
pub fn figure_ready(doc: &Document, model: &Model3d) -> bool {
    model
        .surface
        .as_ref()
        .is_some_and(|figure| ready_result(doc, model, &figure.orbital).is_some())
}

pub(crate) fn ready_result<'a>(
    doc: &'a Document,
    model: &Model3d,
    orbital: &OrbitalRef,
) -> Option<(usize, &'a science::Stored)> {
    let result = matching_frame_result(doc, model, orbital)?;
    (doc.science.attachment(result.1.attachment)?.freshness(doc) == Freshness::Current)
        .then_some(result)
}

/// The calculation attachment controlling this picture's availability when
/// only drawing positions can change. Its model XYZ and result already match.
pub fn figure_attachment<'a>(
    doc: &'a Document,
    model: &Model3d,
) -> Option<&'a science::Attachment> {
    let orbital = &model.surface.as_ref()?.orbital;
    let (_, stored) = matching_frame_result(doc, model, orbital)?;
    doc.science.attachment(stored.attachment)
}

fn matching_frame_result<'a>(
    doc: &'a Document,
    model: &Model3d,
    orbital: &OrbitalRef,
) -> Option<(usize, &'a science::Stored)> {
    if !supported(model) {
        return None;
    }
    let (index, stored) = science::figure_result_for(doc, model, orbital)?;
    let frame = doc.science.frame(&stored.result.frame)?;
    let points = model.in_frame_order(model.points(doc)?);
    (points.len() == frame.numbers.len()
        && points.len() == frame.positions_angstrom.len()
        && points
            .iter()
            .zip(&frame.numbers)
            .zip(&frame.positions_angstrom)
            .all(|(((element, p), &number), q)| {
                number
                    .checked_sub(1)
                    .and_then(|i| crate::editing::ELEMENTS.get(usize::from(i)))
                    == Some(element)
                    && p.iter()
                        .zip(q)
                        .map(|(&a, &b)| (f64::from(a) - b).powi(2))
                        .sum::<f64>()
                        <= 1e-6
            }))
    .then_some((index, stored))
}

pub(in crate::models3d) fn meshes(doc: &Document, model: &Model3d) -> Option<Meshes> {
    if let Some(volume) = cube_volume(doc, model) {
        return registered(volume_key(&volume.build()?));
    }
    if let Some(figure) = &model.surface {
        if figure.orbital.result.starts_with(PATH_ORBITAL) {
            return path_registered(&figure.orbital.result).filter(|_| supported(model));
        }
        registered(key(doc, model)?).filter(|_| figure_ready(doc, model))
    } else if supported(model) {
        demo_meshes(doc, model)
    } else {
        None
    }
}

pub(in crate::models3d) fn matching_snapshot<'a>(
    doc: &Document,
    model: &'a Model3d,
) -> Option<(&'a super::Snapshot, CanvasTheme, [[u8; 3]; 2])> {
    let cube = cube_volume(doc, model);
    let saved = if let Some(volume) = cube {
        volume.snapshot.as_ref()
    } else {
        model.surface.as_ref()?.snapshot.as_ref()
    }?;
    if !saved.reach.is_finite()
        || saved.reach <= 0.
        || (cube.is_none() && !figure_ready(doc, model))
    {
        return None;
    }
    let canvas = doc.canvas_theme;
    let current = phase_colors_u8(doc, model, canvas);
    let esp = cube.is_some_and(|v| v.placed.is_some_and(|p| p.esp.is_some()));
    let base = view_digest(doc, model, canvas);
    if saved.view == view_signature_with_phases(&base, canvas, (!esp).then_some(current)) {
        return Some((saved, canvas, current));
    }
    if esp {
        return None;
    }
    // A saved orbital's signature identifies its original paint as well as
    // its geometry. Reuse that geometry when only its canvas or phase palette changed.
    let other = canvas.toggled();
    let other_base = view_digest(doc, model, other);
    let canvases = [(canvas, &base), (other, &other_base)];
    if let Some(saved_phases) = saved.phase_colors {
        for (source, digest) in canvases {
            if saved.view == view_signature_with_phases(digest, source, Some(saved_phases)) {
                return Some((saved, source, saved_phases));
            }
        }
    }
    let other_phases = phase_colors_u8(doc, model, other);
    if saved.view == view_signature_with_phases(&other_base, other, Some(other_phases)) {
        return Some((saved, other, other_phases));
    }
    for (source, digest) in canvases {
        for builtin in crate::canvas_theme::ColorTheme::ALL {
            let source_phases = builtin.orbital_phases(source);
            if saved.view == view_signature_with_phases(digest, source, Some(source_phases)) {
                return Some((saved, source, source_phases));
            }
        }
    }
    None
}

/// The manual range, or the range measured on the cached isosurface.
pub fn esp_limit(doc: &Document, model: &Model3d) -> Option<f32> {
    let volume = cube_volume(doc, model)?;
    let esp = volume.placed?.esp?;
    esp.limit
        .or_else(|| {
            registered(volume_key(&volume.build()?))?
                .first()?
                .esp
                .as_ref()
                .map(|samples| samples.limit)
        })
        .or_else(|| matching_snapshot(doc, model)?.0.esp_limit)
        .filter(|limit| limit.is_finite() && *limit > 0.)
}

fn demo_meshes(doc: &Document, model: &Model3d) -> Option<Meshes> {
    let (demo, iso, _) = switch()?;
    let points = model.points(doc)?;
    let bonds = model.geometry_bonds(doc);
    let mut key: Vec<u32> = vec![demo as u32, iso.to_bits(), points.len() as u32];
    key.extend(points.iter().flat_map(|(s, p)| {
        let [x, y, z] = p.map(f32::to_bits);
        [u32::from(*s == "H"), x, y, z]
    }));
    key.extend(bonds.iter().flatten().map(|&i| i as u32));
    if let Some(found) =
        MESHES.with_borrow(|kept| kept.iter().find(|(k, _)| *k == key).map(|(_, m)| m.clone()))
    {
        return found;
    }
    // No heavy atom, no field: cheap to find again, so not kept.
    let field = field(&points, &bonds, demo)?;
    let (lo, hi) = points.iter().filter(|(s, _)| *s != "H").fold(
        ([f32::MAX; 3], [f32::MIN; 3]),
        |(lo, hi), (_, p)| {
            (
                std::array::from_fn(|k| lo[k].min(p[k] - MARGIN)),
                std::array::from_fn(|k| hi[k].max(p[k] + MARGIN)),
            )
        },
    );
    let (raw, step) = mesh::isosurface_with_step(&field, Grid::around(lo, hi), iso);
    // A lobe the grown box still cuts would show a flat cap: draw nothing,
    // and remember that.
    let found = (!raw.truncated).then(|| {
        let fine = mesh::simplify(&raw, DETAIL[0]);
        let coarse = mesh::simplify(&fine, turning_detail(points.len()));
        Arc::new([fine, coarse].map(|m| mesh::refine(&m, &field, iso, step)))
    });
    MESHES.with_borrow_mut(|kept| {
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push((key, found.clone()));
    });
    found
}

/// Larger models need a smaller mesh to regenerate visibility at each angle.
pub(super) fn turning_detail(atoms: usize) -> usize {
    if atoms >= 32 { 1_600 } else { DETAIL[1] }
}

const KEPT: usize = 4;
/// Recent models' meshes by their geometry, switch and isovalue.
type Kept = Vec<(Vec<u32>, Option<Meshes>)>;
thread_local! {
    static MESHES: RefCell<Kept> = Default::default();
}

/// A p function on every heavy atom along the normal of the molecule's
/// best-fit plane, signed as `demo` says.
fn field(
    points: &[(&str, [f32; 3])],
    bonds: &[[usize; 2]],
    demo: Demo,
) -> Option<impl Fn([f32; 3]) -> f32> {
    let normal = plane_normal(&points.iter().map(|(_, p)| *p).collect::<Vec<_>>());
    let heavy: Vec<usize> = (0..points.len())
        .filter(|&i| points.get(i).is_some_and(|(s, _)| *s != "H"))
        .collect();
    // Two-colour the heavy atoms across bonds, breadth first from each part.
    let mut sign = vec![0f32; points.len()];
    for &start in &heavy {
        if sign[start] != 0. {
            continue;
        }
        sign[start] = 1.;
        let mut queue = vec![start];
        while let Some(i) = queue.pop() {
            for &[a, b] in bonds {
                let other = if a == i {
                    b
                } else if b == i {
                    a
                } else {
                    continue;
                };
                if sign.get(other) == Some(&0.) && heavy.contains(&other) {
                    sign[other] = if demo == Demo::PiStar {
                        -sign[i]
                    } else {
                        sign[i]
                    };
                    queue.push(other);
                }
            }
        }
    }
    let centres: Vec<([f32; 3], f32)> = heavy.iter().map(|&i| (points[i].1, sign[i])).collect();
    (!centres.is_empty()).then_some(move |r: [f32; 3]| {
        centres
            .iter()
            .map(|&(c, s)| {
                let d = sub(r, c);
                let along = d[0] * normal[0] + d[1] * normal[1] + d[2] * normal[2];
                s * along * (-DECAY * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).exp()
            })
            .sum()
    })
}

/// The unit normal of the plane that fits `points` best.
fn plane_normal(points: &[[f32; 3]]) -> [f32; 3] {
    let (_, values, vectors) = principal_axes(points);
    // A line or a lone atom gets a normal across it.
    let least = (0..3)
        .min_by(|&i, &j| values[i].total_cmp(&values[j]))
        .unwrap_or(2);
    vectors[least].map(|x| x as f32)
}

fn principal_axes(points: &[[f32; 3]]) -> ([f64; 3], [f64; 3], [[f64; 3]; 3]) {
    let n = points.len().max(1) as f64;
    let mean: [f64; 3] =
        std::array::from_fn(|k| points.iter().map(|p| p[k] as f64).sum::<f64>() / n);
    let mut c = [[0f64; 3]; 3];
    for p in points {
        let d: [f64; 3] = std::array::from_fn(|k| p[k] as f64 - mean[k]);
        for (i, row) in c.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += d[i] * d[j];
            }
        }
    }
    let (values, vectors) = crate::models3d::ellipsoids::eigen(c);
    (mean, values, vectors)
}

/// Intersect each triangle with the three model-space families before projection.
fn mesh_lines(
    mesh: &Mesh,
    front: &[bool],
    backs: bool,
    atoms: &[[f32; 3]],
    project: impl Fn([f32; 3]) -> [f32; 3],
) -> Vec<Line> {
    let (mean, _, axes) = principal_axes(atoms);
    let coordinates: Vec<_> = mesh
        .positions
        .iter()
        .map(|p| {
            axes.map(|axis| {
                let distance = (0..3)
                    .map(|i| (f64::from(p[i]) - mean[i]) * axis[i])
                    .sum::<f64>();
                distance / MESH_SPACING - 0.5
            })
        })
        .collect();
    let mut lines = Vec::new();
    for (triangle, (&vertices, &is_front)) in mesh.triangles.iter().zip(front).enumerate() {
        if !is_front && !backs {
            continue;
        }
        let vertices = vertices.map(|i| i as usize);
        let [a, b, c] = vertices.map(|i| coordinates[i]);
        for ((a, b), c) in a.into_iter().zip(b).zip(c) {
            let heights = [a, b, c];
            let low = heights.into_iter().fold(f64::INFINITY, f64::min);
            let high = heights.into_iter().fold(f64::NEG_INFINITY, f64::max);
            // A vertex exactly on the plane counts as above it.
            for plane in (low.floor() as i64).saturating_add(1)..=high.floor() as i64 {
                let mut cuts = [None; 3];
                for (cut, (a, b)) in cuts.iter_mut().zip([(0, 1), (1, 2), (2, 0)]) {
                    let (a, b) = if vertices[a] < vertices[b] {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let [da, db] = [heights[a], heights[b]].map(|h| h - plane as f64);
                    if (da < 0.) == (db < 0.) {
                        continue;
                    }
                    // A shared edge must produce the same point in both triangles.
                    let [p, q] =
                        [vertices[a], vertices[b]].map(|i| mesh.positions[i].map(f64::from));
                    let t = da / (da - db);
                    *cut = Some(std::array::from_fn(|i| (p[i] + t * (q[i] - p[i])) as f32));
                }
                let mut cuts = cuts.into_iter().flatten();
                if let (Some(a), Some(b)) = (cuts.next(), cuts.next())
                    && a != b
                {
                    lines.push(Line {
                        triangle: triangle as u32,
                        ends: [a, b].map(&project),
                    });
                }
            }
        }
    }
    lines
}

/// The phase colours of each orbital the model's meshes hold.
pub(in crate::models3d) fn orbital_colors(
    doc: &Document,
    model: &Model3d,
    canvas: CanvasTheme,
) -> Vec<[[f32; 3]; 2]> {
    let scene = model
        .surface
        .as_ref()
        .is_some_and(|figure| figure.orbital.result == EXPORT_ORBITAL);
    let colors = EXPORT_COLORS.with_borrow(|colors| {
        colors
            .iter()
            .map(|pair| pair.map(|c| c.map(f32::from)))
            .collect::<Vec<_>>()
    });
    if scene && !colors.is_empty() {
        colors
    } else {
        vec![phase_colors(doc, model, canvas)]
    }
}

/// Positive and negative lobe colours for a placed orbital on `canvas`,
/// using `look.phase_colors` if overridden or the document's active theme.
pub fn resolved_figure_colors(doc: &Document, look: Look, canvas: CanvasTheme) -> [[u8; 3]; 2] {
    if let Some([pos, neg]) = look.phase_colors {
        let palette = crate::palette::Palette::in_mode(doc, canvas);
        [palette.rgb(pos), palette.rgb(neg)]
    } else {
        crate::canvas_theme::orbital_phases_on(doc, canvas)
    }
}

pub(in crate::models3d) fn phase_colors_u8(
    doc: &Document,
    model: &Model3d,
    canvas: CanvasTheme,
) -> [[u8; 3]; 2] {
    if let Some(figure) = &model.surface {
        resolved_figure_colors(doc, figure.look, canvas)
    } else if model.volume.as_ref().and_then(|v| v.placed).is_some() {
        crate::canvas_theme::orbital_phases_on(doc, canvas)
    } else {
        demo_colors(canvas.is_dark()).map(rgb)
    }
}

pub(in crate::models3d) fn phase_colors(
    doc: &Document,
    model: &Model3d,
    canvas: CanvasTheme,
) -> [[f32; 3]; 2] {
    if model.surface.is_none() && model.volume.as_ref().and_then(|v| v.placed).is_none() {
        demo_colors(canvas.is_dark())
    } else {
        phase_colors_u8(doc, model, canvas).map(|c| c.map(f32::from))
    }
}

/// A placed orbital's default (`Publication`) positive and negative lobe
/// colours on a light or dark canvas.
pub fn figure_colors(dark: bool) -> [[u8; 3]; 2] {
    crate::canvas_theme::ColorTheme::Publication.orbital_phases(if dark {
        CanvasTheme::Dark
    } else {
        CanvasTheme::Light
    })
}

fn demo_colors(dark: bool) -> [[f32; 3]; 2] {
    [POSITIVE, NEGATIVE[usize::from(dark)]]
}

fn shaded(base: [f32; 3], light: f32, backdrop: [f32; 3], fade: f32) -> [u8; 3] {
    rgb(shade(base, light, backdrop, fade))
}

fn shade(base: [f32; 3], light: f32, backdrop: [f32; 3], fade: f32) -> [f32; 3] {
    let color = if light < 0.6 {
        mix(base, BLACK, (0.6 - light) / 0.6 * 0.45)
    } else {
        mix(base, WHITE, (light - 0.6) / 0.4 * 0.5)
    };
    mix(color, backdrop, fade)
}

fn mesh_color(base: [f32; 3], backdrop: [f32; 3], fade: f32) -> [u8; 3] {
    rgb(mix(mix(base, BLACK, 0.45), backdrop, fade))
}

/// Translate the saved phase and tone colors without changing the saved paths.
#[allow(clippy::too_many_arguments)]
pub(in crate::models3d) fn repaint_snapshot(
    groups: &mut [SurfaceGroup],
    model: &Model3d,
    look: Look,
    source: CanvasTheme,
    target: CanvasTheme,
    source_phases: [[u8; 3]; 2],
    target_phases: [[u8; 3]; 2],
) {
    let [source, target] = [source, target].map(|canvas| ModelPaint::on(canvas, model));
    let [old, new] = [&source, &target].map(|paint| float(paint.backdrop));
    let old_colors = source_phases.map(float);
    let new_colors = target_phases.map(float);
    let fade = model.depth_fade * 0.5; // Surface paint uses the fade at the model centre.
    let counts = phase_tone_counts(look, &old_colors, old, fade);
    // Build separate per-phase color tables so shapes tagged with their phase
    // (RSF3) stay distinct even when both saved phases share the same RGB, plus
    // a combined fallback for legacy RSF2 snapshots.
    let mut phase_fills = [
        HashMap::from([(source.backdrop, target.backdrop)]),
        HashMap::from([(source.backdrop, target.backdrop)]),
    ];
    let mut combined_fills = HashMap::from([(source.backdrop, target.backdrop)]);
    for (index, (from, to)) in old_colors.into_iter().zip(new_colors).enumerate() {
        let map = &mut phase_fills[index];
        match look.fill {
            Fill::Shaded => {
                let ramp = Ramp::new(from, old, fade);
                for &count in &counts {
                    for tone in 0..count {
                        let light = ramp.lightness((tone as f32 + 0.5) / count as f32);
                        let (src, dst) =
                            (shaded(from, light, old, fade), shaded(to, light, new, fade));
                        map.insert(src, dst);
                        combined_fills.insert(src, dst);
                    }
                }
            }
            Fill::Solid => {
                let (src, dst) = (rgb(mix(from, old, fade)), rgb(mix(to, new, fade)));
                map.insert(src, dst);
                combined_fills.insert(src, dst);
            }
            Fill::Outline | Fill::None => {}
        }
    }
    let mesh = [0, 1].map(|i| {
        (
            mesh_color(old_colors[i], old, fade),
            mesh_color(new_colors[i], new, fade),
        )
    });
    let rims = source.outline(1.).zip(target.outline(1.));
    for group in groups {
        for fill in &mut group.fills {
            let map = match fill.phase {
                Some(true) => &phase_fills[0],
                Some(false) => &phase_fills[1],
                None => &combined_fills,
            };
            if let Some(&paint) = map.get(&fill.color) {
                fill.color = paint;
            }
            for (_, color) in &mut fill.tones {
                if let Some(&paint) = map.get(color) {
                    *color = paint;
                }
            }
        }
        for stroke in &mut group.strokes {
            match stroke.phase {
                Some(true) => stroke.outline.color = mesh[0].1,
                Some(false) => stroke.outline.color = mesh[1].1,
                None => {
                    if let Some((from, to)) = rims
                        && stroke.outline.color == from.color
                    {
                        stroke.outline.color = to.color;
                        stroke.outline.alpha = to.alpha;
                    } else if let Some((_, to)) =
                        mesh.iter().find(|(from, _)| stroke.outline.color == *from)
                    {
                        stroke.outline.color = *to;
                    }
                }
            }
        }
    }
}

/// The bend of every shading ramp (lightness 0.6) on the Lambert axis
/// (lightness 0.35 + 0.65·u).
const BEND: f32 = 0.25 / 0.65;

/// One phase's shading ramp measured along its steepest colour channel, so
/// that equal tone steps are equal colour steps. The ramp is two straight
/// pieces in lightness: darkening below the bend, lightening above it.
#[derive(Clone, Copy)]
struct Ramp {
    /// Levels from the darkest lightness (0.35) to the bend, and from the
    /// bend to the lightest (1).
    below: f32,
    above: f32,
}

impl Ramp {
    fn new(base: [f32; 3], backdrop: [f32; 3], fade: f32) -> Self {
        let [dark, bend, light] = [0.35, 0.6, 1.].map(|l| shade(base, l, backdrop, fade));
        let levels =
            |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0., f32::max);
        Ramp {
            below: levels(dark, bend),
            above: levels(bend, light),
        }
    }

    fn levels(self) -> f32 {
        self.below + self.above
    }

    /// The tone coordinate (0 to 1, even in colour) of Lambert term `u`.
    fn tone(self, u: f32) -> f32 {
        let total = self.levels().max(f32::MIN_POSITIVE);
        if u < BEND {
            self.below * u / BEND / total
        } else {
            (self.below + self.above * (u - BEND) / (1. - BEND)) / total
        }
    }

    /// The lightness (0.35 to 1) at tone coordinate `t`.
    fn lightness(self, t: f32) -> f32 {
        let at = t * self.levels();
        let u = if at < self.below {
            at / self.below * BEND
        } else if self.above > 0. {
            BEND + (at - self.below) / self.above * (1. - BEND)
        } else {
            BEND
        };
        0.35 + 0.65 * u.clamp(0., 1.)
    }
}

fn group_weight(alpha: f32, depth: usize) -> f32 {
    alpha * (1. - alpha).powi(depth as i32)
}

fn phase_tone_counts(look: Look, colors: &[[f32; 3]], backdrop: [f32; 3], fade: f32) -> Vec<usize> {
    let alpha = look.alpha();
    let groups = (1..MAX_GROUPS)
        .find(|&depth| group_weight(alpha, depth) < 1. / 50.)
        .unwrap_or(MAX_GROUPS);
    match look.fill {
        Fill::None => vec![0; groups],
        Fill::Solid | Fill::Outline => vec![1; groups],
        Fill::Shaded => {
            let levels = colors
                .iter()
                .map(|&base| Ramp::new(base, backdrop, fade).levels())
                .fold(0., f32::max);
            (0..groups)
                .map(|depth| {
                    let tones = levels * group_weight(alpha, depth) / TONE_STEP;
                    (tones.ceil() as usize).clamp(2, MAX_TONES)
                })
                .collect()
        }
    }
}

#[derive(PartialEq)]
pub(in crate::models3d) struct SurfacePaint {
    /// Positive and negative colour of each orbital in the meshes.
    pub colors: Vec<[[f32; 3]; 2]>,
    pub backdrop: [f32; 3],
    /// What an outline or empty fill paints the lobes with.
    pub page: [f32; 3],
    pub fade: f32,
    pub painted: f32,
    pub outline: Option<Outline>,
    pub line_width: f32,
}

#[derive(PartialEq)]
struct LiveKey {
    // The signature covers model rotation, size, perspective and the 3D points.
    signature: String,
    turning: bool,
    look: Look,
    paint: SurfacePaint,
    // Document bonds can affect the occluders and which hydrogens are shown.
    shown: Vec<bool>,
    bonds: Vec<(usize, usize)>,
}

struct LiveEntry {
    meshes: Meshes,
    key: LiveKey,
    prepared: Rc<Prepared>,
    primitive: Option<Primitive>,
}

type LastTurn = (std::sync::Weak<[Mesh; 2]>, [f32; 4]);

thread_local! {
    static LIVE: RefCell<Vec<LiveEntry>> = const { RefCell::new(Vec::new()) };
    static LAST_TURN: RefCell<Vec<LastTurn>> = const { RefCell::new(Vec::new()) };
}
// One complete multi-orbital picture must fit or each redraw evicts the next panel.
const LIVE_LIMIT: usize = 16;

pub(in crate::models3d) fn live(
    doc: &Document,
    model: &Model3d,
    view: &View,
    paint: SurfacePaint,
) -> Option<(Rc<Prepared>, Option<Primitive>)> {
    let meshes = view.orbital_meshes.as_ref()?;
    if model.morph.is_some_and(|m| m < 1.) {
        return None;
    }
    let look = if volume_build(doc, model).is_some() {
        model.volume.as_ref()?.placed?.look
    } else {
        model
            .surface
            .as_ref()
            .map(|figure| figure.look)
            .or_else(|| switch().map(|(_, _, look)| look))?
    };
    // Panels turn together. Only a repeat of the same mesh at the same
    // angle is a held pose worth caching. Don't pin meshes after a turn.
    if model.turning
        && LAST_TURN.with_borrow_mut(|turns| {
            let mesh = Arc::downgrade(meshes);
            let previous = turns
                .iter()
                .position(|(m, _)| m.ptr_eq(&mesh))
                .map(|i| turns.remove(i).1);
            if turns.len() == LIVE_LIMIT {
                turns.remove(0);
            }
            turns.push((mesh, model.rotation));
            previous != Some(model.rotation)
        })
    {
        let (prepared, primitive) = prepare(meshes, model, view, look, &paint);
        return Some((Rc::new(prepared), placed(primitive, view.origin)));
    }
    // Only an outline or empty fill paints the page colour: other looks
    // share their picture across page colours.
    let paint = match look.fill {
        Fill::Outline | Fill::None => paint,
        Fill::Solid | Fill::Shaded => SurfacePaint {
            page: paint.backdrop,
            ..paint
        },
    };
    let key = LiveKey {
        signature: view_signature(doc, model),
        turning: model.turning,
        look,
        paint,
        shown: view.shown.clone(),
        bonds: view.bonds.clone(),
    };
    let (prepared, primitive) = LIVE.with_borrow_mut(|entries| {
        if let Some(index) = entries
            .iter()
            .position(|entry| Arc::ptr_eq(&entry.meshes, meshes) && entry.key == key)
        {
            let entry = entries.remove(index);
            let result = (entry.prepared.clone(), entry.primitive.clone());
            entries.push(entry);
            return result;
        }
        let (prepared, primitive) = prepare(meshes, model, view, look, &key.paint);
        let prepared = Rc::new(prepared);
        if entries.len() == LIVE_LIMIT {
            entries.remove(0);
        }
        entries.push(LiveEntry {
            meshes: meshes.clone(),
            key,
            prepared: prepared.clone(),
            primitive: primitive.clone(),
        });
        (prepared, primitive)
    });
    Some((prepared, placed(primitive, view.origin)))
}

fn prepare(
    meshes: &[Mesh; 2],
    model: &Model3d,
    view: &View,
    look: Look,
    paint: &SurfacePaint,
) -> (Prepared, Option<Primitive>) {
    let prepared = Prepared::new(meshes, model, view, look, paint);
    let mut primitive = prepared.paint(paint, view.scale);
    if !model.turning
        && let Some(Primitive::Surface { groups }) = &mut primitive
    {
        // Quantize fitted paths before caching. Mesh coordinates stay exact.
        for group in groups {
            group.align_to_grid(Point::default());
        }
    }
    (prepared, primitive)
}

// Fit and cache contours around the model centre. Moving the frame or
// rebuilding a mesh must not change visibility or curve fitting.
fn placed(mut primitive: Option<Primitive>, origin: Point) -> Option<Primitive> {
    if let Some(Primitive::Surface { groups }) = &mut primitive {
        // Frame and panel centres sum several offsets. Round the anchor
        // once to two contour-grid steps, before adding any path points.
        let snap = |v: f32| (v * 4096.).round_ties_even() / 4096.;
        let origin = Point::new(snap(origin.x), snap(origin.y));
        for group in groups {
            group.map_points(|p| origin.offset(p.x, p.y));
        }
    }
    primitive
}

/// Model-relative surface geometry shared by all placements of this view.
pub(in crate::models3d) struct Prepared {
    positions: Vec<[f32; 3]>,
    triangles: Rc<[[u32; 3]]>,
    front: Rc<[bool]>,
    visible: Rc<Visible>,
    look: Look,
    tones: Vec<usize>,
    turning: bool,
    mapped: bool,
}

impl Prepared {
    /// Cuts the model's surface for the view.
    fn new(
        meshes: &[Mesh; 2],
        model: &Model3d,
        view: &View,
        look: Look,
        paint: &SurfacePaint,
    ) -> Self {
        let SurfacePaint {
            ref colors,
            backdrop,
            fade,
            painted,
            ..
        } = *paint;
        let colors: Vec<[f32; 3]> = colors.iter().flatten().copied().collect();
        let mesh = &meshes[usize::from(model.turning)];
        let rotated: Vec<[f32; 3]> = mesh
            .positions
            .iter()
            .map(|p| rotate(model.rotation, sub(*p, view.center)))
            .collect();
        let positions: Vec<[f32; 3]> = rotated.iter().map(|&q| screen(view, q)).collect();
        let front = mesh
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| rotated[i as usize]);
                let n = cross(sub(b, a), sub(c, a));
                let eye = view.eye(a);
                dot(n, eye) > 0.
            })
            .collect::<Vec<_>>();
        // The balls' light, from the upper left in front.
        let l = [-0.38f32, 0.42, 0.82];
        let length = dot(l, l).sqrt();
        let light = l.map(|v| v / length);
        // Tone coordinates even in colour, by each vertex's orbital and phase.
        let ramps: Vec<_> = colors
            .iter()
            .map(|&base| Ramp::new(base, backdrop, fade))
            .collect();
        let mut phase = vec![0; mesh.positions.len()];
        for (i, (t, &positive)) in mesh.triangles.iter().zip(&mesh.positive).enumerate() {
            let orbital = usize::from(mesh.orbital.get(i).copied().unwrap_or(0));
            for &v in t {
                phase[v as usize] = 2 * orbital + usize::from(!positive);
            }
        }
        let esp = model
            .volume
            .as_ref()
            .and_then(|v| v.placed)
            .and_then(|p| p.esp);
        let mapped = esp.zip(mesh.esp.as_ref());
        let lightness: Vec<f32> = if let Some((esp, samples)) = mapped {
            let limit = esp.limit.unwrap_or(samples.limit);
            samples
                .values
                .iter()
                .map(|&v| (0.5 + 0.5 * (v / limit)).clamp(0., 1.))
                .collect()
        } else {
            mesh.normals
                .iter()
                .zip(&phase)
                .map(|(n, &phase)| {
                    ramps[phase].tone(dot(rotate(model.rotation, *n), light).clamp(0., 1.))
                })
                .collect()
        };
        let mut tones = phase_tone_counts(look, &colors, backdrop, fade);
        if mapped.is_some() {
            tones = vec![if model.turning { 12 } else { ESP_TONES }];
        } else if model.turning {
            tones.truncate(1);
            for count in &mut tones {
                *count = (*count).min(TURNING_TONES);
            }
        }
        let lines = if look.mesh {
            let atoms: Vec<_> = model
                .atoms
                .iter()
                .map(|a| a.xyz)
                .chain(model.hydrogens.iter().map(|h| h.xyz))
                .collect();
            mesh_lines(mesh, &front, tones.len() > 1, &atoms, |p| {
                screen(view, rotate(model.rotation, sub(p, view.center)))
            })
        } else {
            Vec::new()
        };
        let occluders = occluders(view, model, painted / 2.);
        let input = Input {
            positions: &positions,
            triangles: &mesh.triangles,
            positive: &mesh.positive,
            orbital: &mesh.orbital,
            front: &front,
            lightness: &lightness,
            occluders: &occluders,
            tones: &tones,
            lines: &lines,
            tolerance: TOLERANCE,
        };
        let visible = if model.turning {
            visible::visible_while_turning(&input)
        } else if mapped.is_some() {
            visible::visible_esp(&input)
        } else {
            visible::visible(&input)
        };
        Prepared {
            positions,
            triangles: Rc::from(mesh.triangles.as_slice()),
            front: front.into(),
            visible: Rc::new(visible),
            look,
            tones,
            turning: model.turning,
            mapped: mapped.is_some(),
        }
    }

    /// Whether nothing of the surface lies in front of the ball of `radius`
    /// about the rotated point `q`, on the sight line through its centre,
    /// so the label there is drawn over the surface.
    pub(in crate::models3d) fn clear(&self, view: &View, q: [f32; 3], radius: f32) -> bool {
        let [x, y, _] = screen(view, q);
        let z = screen(view, [q[0], q[1], q[2] + radius])[2];
        let input = Input {
            positions: &self.positions,
            triangles: &self.triangles,
            positive: &[],
            orbital: &[],
            front: &self.front,
            lightness: &[],
            occluders: &[],
            tones: &[1],
            lines: &[],
            tolerance: TOLERANCE,
        };
        visible::front_depth(&input, [x, y]).is_none_or(|depth| depth <= z)
    }

    /// Fit the visible shapes and paint each depth as a group.
    fn paint(&self, paint: &SurfacePaint, scale: f32) -> Option<Primitive> {
        let SurfacePaint {
            ref colors,
            backdrop,
            page,
            fade,
            outline,
            line_width,
            ..
        } = *paint;
        let alpha = self.look.alpha();
        // Layers fit independently: in parallel. A sign and depth's first
        // layer is its outline; later ones are tone contours under a clip.
        let layers = &self.visible.layers;
        let outline_error = if self.mapped {
            ESP_FIT_ERROR
        } else {
            FIT_ERROR
        };
        let contour_radius = self.mapped.then_some(ESP_CONTOUR_RADIUS_ANGSTROM * scale);
        let fitted = if self.turning {
            layers
                .iter()
                .map(|layer| polygon_path(&layer.region))
                .collect()
        } else {
            visible::ordered_jobs(
                layers.len(),
                4,
                || (),
                |_, i| {
                    let first = i == 0 || {
                        let (a, b) = (&layers[i - 1], &layers[i]);
                        (a.depth, a.orbital, a.positive) != (b.depth, b.orbital, b.positive)
                    };
                    let error = if first { outline_error } else { TONE_FIT_ERROR };
                    let region = &layers[i].region;
                    if let Some(radius) = contour_radius {
                        fit::region_with_smoothing(region, error, MIN_AREA, MIN_WIDTH, radius)
                    } else {
                        fit::region(region, error, MIN_AREA, MIN_WIDTH)
                    }
                },
            )
        };
        let mut groups = Vec::new();
        for (depth, &count) in self.tones.iter().enumerate().rev() {
            let mut fills = Vec::new();
            let mut strokes = Vec::new();
            for (class, base) in colors.iter().flatten().copied().enumerate() {
                let (orbital, positive) = ((class / 2) as u8, class % 2 == 0);
                let ramp = Ramp::new(base, backdrop, fade);
                let color = |tone: usize| {
                    if self.mapped {
                        return volume::esp_color(
                            tone as f32 / count.saturating_sub(1).max(1) as f32,
                        );
                    }
                    match self.look.fill {
                        Fill::Shaded => {
                            let light = ramp.lightness((tone as f32 + 0.5) / count as f32);
                            shaded(base, light, backdrop, fade)
                        }
                        Fill::Solid => rgb(mix(base, backdrop, fade)),
                        Fill::Outline | Fill::None => rgb(page),
                    }
                };
                let mut layers = layers.iter().zip(&fitted).filter(|(layer, _)| {
                    (layer.depth, layer.orbital, layer.positive) == (depth, orbital, positive)
                });
                if let Some((first, region)) = layers.next()
                    && !region.is_empty()
                {
                    let tones = layers
                        .filter(|(_, path)| !path.is_empty())
                        .map(|(layer, path)| (path.clone(), color(layer.tone)))
                        .collect();
                    fills.push(SurfaceFill {
                        region: region.clone(),
                        color: color(first.tone),
                        tones,
                        phase: (!self.mapped).then_some(positive),
                    });
                }
                if self.look.mesh {
                    let paths =
                        fit::runs(&self.visible.lines[depth][class], FIT_ERROR, MIN_MESH_RUN);
                    if !paths.is_empty() {
                        strokes.push(SurfaceStroke {
                            paths,
                            outline: Outline {
                                color: mesh_color(base, backdrop, fade),
                                alpha: 0.9,
                                width: outline
                                    .map_or(0.45 * line_width, |o| (0.45 * o.width).max(0.35)),
                            },
                            phase: (!self.mapped).then_some(positive),
                        });
                    }
                }
            }
            if let Some(outline) = outline {
                let paths = if self.mapped && !self.turning {
                    // Trace the same closed contour that clips the colours.
                    // Separate mesh rims can leave isolated fragments inside it.
                    fills
                        .iter()
                        .flat_map(|fill| fill.region.iter().cloned())
                        .collect()
                } else {
                    fit::runs(&self.visible.rims[depth], FIT_ERROR, MIN_RUN)
                };
                if !paths.is_empty() {
                    strokes.push(SurfaceStroke {
                        paths,
                        outline,
                        phase: None,
                    });
                }
            }
            if !fills.is_empty() || !strokes.is_empty() {
                let alpha = if self.look.fill == Fill::None {
                    group_weight(alpha, depth)
                } else {
                    alpha
                };
                groups.push(SurfaceGroup {
                    alpha,
                    fills,
                    strokes,
                });
            }
        }
        (!groups.is_empty()).then_some(Primitive::Surface { groups })
    }
}

/// Paint the merged preview contours directly, retaining the winding of holes.
fn polygon_path(contours: &[Vec<[f32; 2]>]) -> Vec<PathCommand> {
    let mut path = Vec::new();
    for contour in contours {
        if let Some((&[x, y], rest)) = contour.split_first() {
            path.push(PathCommand::Move(Point::new(x, y)));
            path.extend(
                rest.iter()
                    .map(|&[x, y]| PathCommand::Line(Point::new(x, y))),
            );
            path.push(PathCommand::Close);
        }
    }
    path
}

/// A rotated point in screen-depth space: drawing units across, and a depth
/// that keeps planes flat under perspective (design §0).
fn screen(view: &View, q: [f32; 3]) -> [f32; 3] {
    let (p, f) = view.project_offset(q);
    [p.x, p.y, view.scale * f * q[2]]
}

/// The balls and half-bonds as painted, as convex solids in screen-depth
/// space (design §2); balls reach `rim` further, for their outline.
fn occluders(view: &View, model: &Model3d, rim: f32) -> Vec<Occluder> {
    let depth = |q: [f32; 3], r: f32| screen(view, [q[0], q[1], q[2] + r])[2] - screen(view, q)[2];
    let mut out: Vec<Occluder> = view
        .balls()
        .filter_map(|(i, _, radius)| {
            let p = *view.rotated.get(i)?;
            let r = model.style.atom_radius(view.symbols.get(i)?);
            Some(Occluder::Ball {
                center: screen(view, p),
                radius: radius + rim,
                depth: depth(p, r),
            })
        })
        .collect();
    let r = model.style.bond_radius();
    for &(a, b) in &view.bonds {
        let (Some(&pa), Some(&pb)) = (view.rotated.get(a), view.rotated.get(b)) else {
            continue;
        };
        let middle = [0, 1, 2].map(|k| (pa[k] + pb[k]) / 2.);
        for start in [pa, pb] {
            let [s, m] = [start, middle].map(|q| screen(view, q));
            let width = |q: [f32; 3]| r * view.scale * view.project_offset(q).1;
            // A half seen nearly end-on is not painted (`View::joints`, the
            // BallStick length check); its atom's ball covers it.
            if (m[0] - s[0]).hypot(m[1] - s[1]) < crate::models3d::END_ON * width(start) {
                continue;
            }
            out.push(Occluder::Stick {
                a: s,
                b: m,
                half: [width(start), width(middle)],
                depth: [depth(start, r), depth(middle, r)],
            });
        }
    }
    out
}

#[cfg(test)]
mod figures;
#[cfg(test)]
mod tests;

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The farthest mesh point from the view's centre, so the view's reach can
/// hold the surface (design §0).
pub(in crate::models3d) fn reach(meshes: &[Mesh; 2], center: [f32; 3]) -> f32 {
    meshes[0]
        .positions
        .iter()
        .map(|p| super::super::length(sub(*p, center)))
        .fold(0., f32::max)
}

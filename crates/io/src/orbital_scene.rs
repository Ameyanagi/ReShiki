//! A calculation's molecule and orbitals, drawn at any rotation: the headless
//! package's `openScene`. Each orbital is meshed once per isovalue with the
//! desktop's mesher, and every render draws the model as the desktop does. A
//! reaction path draws any of its frames as a placed path animation does,
//! each with the nearest orbital sample built so far.
// The scene's one model, its path frames and samples, and mesh pairs.
#![allow(clippy::indexing_slicing)]
use crate::qcread;
use reshiki_model::canvas_theme::CanvasTheme;
use reshiki_model::document::{Document, Point};
use reshiki_model::graphics::{
    EnergyProfileGeometry, Graphic,
    path_animation::{self, PathAnimation, Scratch},
};
use reshiki_model::models3d::{
    self,
    surface::{Figure, Fill, Look, OrbitalRef, draw, mesh::Mesh, orbital},
};
use reshiki_model::orbital_levels::{self, Column};
use reshiki_model::scene;
use reshiki_qcdata::{
    ANGSTROM_PER_BOHR, BasisSet, Beta, CalcResult, Frame, IrcEndpoint, OrbitalSet, Orbitals, Shell,
    Spin, walsh::WalshDiagram,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod raw;

/// The model's size in drawing units; its frame is 0.88 of this.
const SIZE: f32 = 240.;
/// Side of a path frame's square, the single model's frame.
const SIDE: f32 = 0.88 * SIZE;
/// The desktop's default isovalue.
pub const DEFAULT_ISO: f32 = 0.05;
/// The isovalues a scene draws, in bohr⁻³⁄².
pub const ISO_RANGE: std::ops::RangeInclusive<f32> = 0.005..=0.2;
/// Orbitals one render may show.
const MAX_SHOWN: usize = 8;
/// Meshes kept for orbitals no longer shown, so showing them again is instant.
const KEPT: usize = 8;
/// A raw path can also be rendered without a background builder. Bound
/// scrubbing there while preserving the viewer's 30-sample playback window.
const PLAYBACK_WINDOW: usize = 30;
/// Bonding is quadratic and meshing a full scientific frame can take minutes
/// in a single-threaded browser, so scenes have a separate rendering limit.
const MAX_ATOMS: usize = 1000;
/// Bonded neighbours one atom may have: a close-packed metal's 12. More means
/// atoms piled on one another; bonding stops there.
const MAX_NEIGHBOURS: usize = 12;

/// Why a scene call failed: a request it does not take, or work that failed.
#[derive(Debug)]
pub enum Problem {
    Invalid(String),
    Failed(String),
}

fn invalid(message: impl Into<String>) -> Problem {
    Problem::Invalid(message.into())
}

fn failed(message: impl Into<String>) -> Problem {
    Problem::Failed(message.into())
}

type Built = (Key, usize, Arc<[Mesh; 2]>);
type Selected = (Key, Option<[[u8; 3]; 2]>);

/// One result's molecule, its orbitals and the meshes built so far.
pub struct Scene {
    doc: Document,
    result: usize,
    source: Source,
    /// What the reader left out or assumed, in words for the user.
    warnings: Vec<String>,
    /// Why an orbital has no coefficients in this file.
    missing: String,
    /// Meshes by orbital and path sample; a single geometry's sample is 0.
    built: Vec<Built>,
    /// Samples whose build failed, so background builds pass them by.
    failed: Vec<(Key, usize)>,
    shown: Vec<Selected>,
    /// The shown orbitals' meshes at one sample, merged.
    merged: Option<(usize, Arc<[Mesh; 2]>)>,
}

/// Where the coefficient rows come from.
enum Source {
    /// A single-geometry result's stored rows.
    Result(Box<Orbitals>),
    /// A reaction path's frames and orbital samples: phase-aligned canonical
    /// tracks and localized (IBO-style) orbitals.
    Path(Box<Path>),
}

/// A reaction path as a placed path animation plays it.
struct Path {
    diagram: Arc<WalshDiagram>,
    /// A raw calculation per frame can always supply its own surface.
    exact: bool,
    /// The IRC index of each frame the file keeps a geometry for: every
    /// frame of a full save, only the sampled ones of a light save.
    indices: Vec<usize>,
    /// Those frames, with the reaction viewer's bonds.
    frames: Vec<EnergyProfileGeometry>,
    /// Each frame's coordinate along the path, as the samples measure theirs.
    coordinates: Vec<f64>,
    /// Positions in `frames` of the saddle, and of the ends that reached a
    /// reactant or a product.
    ts: usize,
    reactant: Option<usize>,
    product: Option<usize>,
    ends: [IrcEndpoint; 2],
    /// The sample nearest the saddle, where canonical levels are named.
    sample: usize,
    /// The frame drawn last; samples near it build first.
    current: usize,
    /// The widest frame's reach (Å): every frame is drawn at one scale.
    reach: f32,
    /// How far the shown orbitals at the saddle widen that reach, as a
    /// placed animation's still orbital does; known once they are built.
    growth: Option<f32>,
    kept: Scratch,
}

impl Path {
    /// The frame `at` names.
    fn frame(&self, at: &FrameRef) -> Result<usize, Problem> {
        match at {
            FrameRef::Index(i) if *i < self.frames.len() => Ok(*i),
            FrameRef::Index(i) => Err(invalid(format!(
                "This path has {} frames; frame {i} is not one",
                self.frames.len()
            ))),
            FrameRef::Name(name) => match name.to_ascii_uppercase().as_str() {
                "TS" => Ok(self.ts),
                "R" => self
                    .reactant
                    .ok_or_else(|| invalid("This path does not reach a reactant")),
                "P" => self
                    .product
                    .ok_or_else(|| invalid("This path does not reach a product")),
                _ => Err(invalid(
                    "frame must be a frame index, \"R\", \"TS\" or \"P\"",
                )),
            },
        }
    }

    /// The sample nearest frame `frame`, built or not.
    fn nearest(&self, frame: usize) -> usize {
        path_animation::nearest_sample(&self.diagram, self.coordinates[frame], |_| true)
            .unwrap_or(self.sample)
    }

    /// The placed animation that draws these frames: no card, the saddle as
    /// its still frame, `reach` already grown by the still orbital.
    fn animation(&self, reach: f32, surface: Option<Figure>) -> PathAnimation {
        PathAnimation::for_rendering(
            self.frames[self.ts].clone(),
            self.ts,
            self.ends,
            reach,
            surface,
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    level: Level,
    iso: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    /// The spin whose rows hold a column of [`orbital_levels::columns`],
    /// and an index in that column.
    Canonical(Spin, usize),
    /// A ranked localized orbital.
    Localized(usize),
}

/// An orbital by its index, its name around the frontier ("HOMO",
/// "LUMO+1", "HOMO-2"), or its rank among localized orbitals.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pick {
    Index(usize),
    Name(String),
    Localized { ibo: usize },
}

/// One orbital to show.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    pub orbital: Pick,
    /// The spin column of an open shell; alpha when not given, unless the
    /// file keeps only beta levels.
    #[serde(default)]
    pub spin: Option<Spin>,
    /// Isovalue in bohr⁻³⁄², 0.005 to 0.2.
    #[serde(default = "default_iso")]
    pub iso: f32,
    /// Positive and negative lobe colours, `#rrggbb`; the theme's otherwise.
    #[serde(default)]
    pub colors: Option<[String; 2]>,
}

fn default_iso() -> f32 {
    DEFAULT_ISO
}

/// How to draw the scene.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// Unit quaternion `[w, x, y, z]`; normalized, identity when not given.
    #[serde(default)]
    pub rotation: Option<[f32; 4]>,
    #[serde(default)]
    pub theme: Theme,
    /// `transparent` (the default) or a `#rrggbb` page colour behind the model.
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub quality: Quality,
    /// Prefix of the SVG's IDs (see [`scene::inline_ids`]); a hash of the
    /// picture when not given.
    #[serde(default, rename = "idPrefix")]
    pub id_prefix: Option<String>,
    /// A reaction path's frame: an index into [`PathInfo::frames`], or "R",
    /// "TS" or "P"; the transition state when not given.
    #[serde(default)]
    pub frame: Option<FrameRef>,
    /// How every shown orbital's surface is drawn, as a placed figure's
    /// look: shaded and opaque when not given.
    #[serde(default, deserialize_with = "surface")]
    pub surface: Option<Look>,
}

/// A view's `surface`: an object with only [`Look`]'s keys, so a misspelt key
/// or a list is an error instead of the default look. Saved figures keep
/// [`Look`]'s own, more lenient reading.
fn surface<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Look>, D::Error> {
    use serde::de::Error;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Keys {
        fill: Option<Fill>,
        mesh: Option<bool>,
        opacity: Option<u8>,
    }
    let Some(value) = Option::<serde_json::Value>::deserialize(input)? else {
        return Ok(None);
    };
    let Some(object) = value.as_object() else {
        return Err(D::Error::custom(format!(
            "surface must be an object with fill, mesh and opacity, not {value}"
        )));
    };
    // JSON writes NaN and infinities as null: a key given must have a value.
    if let Some((key, _)) = object.iter().find(|(_, value)| value.is_null()) {
        return Err(D::Error::custom(format!(
            "surface {key} must be a value, not null (as NaN and Infinity are sent)"
        )));
    }
    let keys: Keys =
        serde_json::from_value(value).map_err(|e| D::Error::custom(format!("surface: {e}")))?;
    let default = Look::default();
    Look::new(
        keys.fill.unwrap_or(default.fill),
        keys.mesh.unwrap_or(default.mesh),
        keys.opacity.unwrap_or(default.opacity),
    )
    .map(Some)
    .map_err(D::Error::custom)
}

/// A path frame by its index, or by name: "R", "TS" or "P".
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FrameRef {
    Index(usize),
    Name(String),
}

/// What [`Scene::build_next`] did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Progress {
    /// Samples still to build for the shown orbitals.
    pub remaining: usize,
    /// Whether the frame drawn last now has a nearer sample to show.
    pub nearer: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

/// `full` detail, or the coarse mesh and flat shading the desktop draws
/// while a model turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    #[default]
    Full,
    Turning,
}

/// An orbital the scene can show.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    /// What [`Shown::orbital`] takes for it.
    pub orbital: Pick,
    /// The spin column of an open shell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spin: Option<Spin>,
    /// "HOMO−1", "α LUMO" or a localized orbital's character, as the desktop labels it.
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub energy_ev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occupation: Option<f64>,
    /// Whether the file keeps its coefficients: light saves keep only the
    /// rows of placed orbitals.
    pub available: bool,
}

/// What [`Scene::open`] found.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    /// The index of the result drawn, in the file's calculation results.
    pub result: usize,
    /// `single` for one geometry, `path` for a reaction path.
    pub kind: &'static str,
    pub atoms: usize,
    /// A path's levels as at its transition state.
    pub orbitals: Vec<Listed>,
    /// What the reader left out or assumed, such as orbital shapes it
    /// cannot read; empty for ReShiki's own files.
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathInfo>,
}

/// A reaction path's frames.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PathInfo {
    /// Frames [`View::frame`] takes: every IRC frame of a full save, the
    /// sampled ones of a light save.
    pub frames: usize,
    /// The transition state's frame, and the ends that reached a reactant
    /// or a product.
    pub ts: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactant: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<usize>,
    /// Orbital samples: each frame shows the nearest one built.
    pub samples: usize,
}

impl Scene {
    /// The molecule of `result` (an index into the file's calculation
    /// results), or of the first result with orbital coefficients: a
    /// single-geometry result, else a reaction path at its transition state.
    /// A light save with no coefficients at all opens its first result with
    /// orbitals in file order, as `Some(i)` would, to show its molecule and
    /// levels.
    pub fn open(doc: &Document, result: Option<usize>) -> Result<Self, Problem> {
        let results = &doc.science.results;
        let (result, (source, frame)) = match result {
            Some(i) => {
                let stored = results
                    .get(i)
                    .ok_or_else(|| invalid(format!("This file has no calculation result {i}")))?;
                let found = single(doc, &stored.result, false)
                    .or_else(|| path(&stored.result, false))
                    .ok_or_else(|| failed(format!("Calculation result {i} has no orbitals")))?;
                (i, found)
            }
            None => {
                let mut stored = results.iter().enumerate();
                stored
                    .clone()
                    .find_map(|(i, s)| Some((i, single(doc, &s.result, true)?)))
                    .or_else(|| {
                        stored
                            .clone()
                            .find_map(|(i, s)| Some((i, path(&s.result, true)?)))
                    })
                    .or_else(|| {
                        stored.find_map(|(i, s)| {
                            let found =
                                single(doc, &s.result, false).or_else(|| path(&s.result, false))?;
                            Some((i, found))
                        })
                    })
                    .ok_or_else(|| failed("This file has no orbitals"))?
            }
        };
        let missing = "This file does not keep this orbital's coefficients. Save it from \
                       ReShiki with Keep full results";
        Self::from_parts(result, source, frame, vec![], missing.into())
    }

    /// A Molden file's molecule and orbitals, read as the desktop reads the
    /// file, so its lobes keep the desktop's signs. `result` is as in
    /// [`Scene::open`]; a Molden file has one.
    pub fn open_molden(bytes: &[u8], result: Option<usize>) -> Result<Self, Problem> {
        let file = qcread::read_molden("scene.molden", bytes).map_err(|e| failed(e.to_string()))?;
        let mut results: Vec<(CalcResult, Frame)> = file
            .jobs
            .into_iter()
            .filter_map(|job| {
                let frame = job.result_step()?.frame.clone();
                Some((job.result?, frame))
            })
            .collect();
        let has_rows = |r: &CalcResult| single_rows(r, true).is_some();
        let i = match result {
            Some(i) if i >= results.len() => {
                return Err(invalid(format!("This file has no calculation result {i}")));
            }
            Some(i) => i,
            None => (0..results.len())
                .find(|&i| has_rows(&results[i].0))
                .or_else(|| (0..results.len()).find(|&i| results[i].0.orbitals.is_some()))
                .ok_or_else(|| failed("This Molden file has no orbitals"))?,
        };
        let (stored, frame) = results.swap_remove(i);
        let source = single_rows(&stored, false)
            .ok_or_else(|| failed(format!("Calculation result {i} has no orbitals")))?;
        // The reader says why shapes were left out; that is the reason a row is missing.
        let missing = file
            .warnings
            .iter()
            .find(|w| {
                w.starts_with("Orbital shapes left out") || w.starts_with("Orbitals left out")
            })
            .cloned()
            .unwrap_or_else(|| "This Molden file has no coefficients for this orbital".into());
        Self::from_parts(i, source, frame, file.warnings, missing)
    }

    fn from_parts(
        result: usize,
        mut source: Source,
        frame: Frame,
        warnings: Vec<String>,
        missing: String,
    ) -> Result<Self, Problem> {
        if let Source::Path(path) = &mut source {
            for geometry in &mut path.frames {
                geometry.bonds = bonds(&geometry.frame, true)?;
            }
            path.reach = path
                .frames
                .iter()
                .filter_map(|g| path_animation::frame_reach(g, Default::default()))
                .fold(0., f32::max);
        }
        let geometry = EnergyProfileGeometry {
            bonds: bonds(&frame, matches!(source, Source::Path(_)))?,
            frame,
            forming: vec![],
            breaking: vec![],
        };
        let (mut doc, mut model) = path_animation::scratch(&geometry, &Document::default())
            .ok_or_else(|| failed("The result's geometry cannot be drawn"))?;
        model.size = SIZE;
        doc.models.push(model);
        Ok(Self {
            doc,
            result,
            source,
            warnings,
            missing,
            built: vec![],
            failed: vec![],
            shown: vec![],
            merged: None,
        })
    }

    pub fn info(&self) -> Info {
        let mut orbitals = vec![];
        for column in &self.columns() {
            let spin = label_spin(&column.label);
            for index in 0..column.energies_ev.len() {
                orbitals.push(Listed {
                    orbital: match column.occupied {
                        Some(_) => Pick::Name(ascii(&column.name(index), &column.label)),
                        None => Pick::Index(index),
                    },
                    spin,
                    label: column.name(index),
                    energy_ev: column.energies_ev.get(index).copied(),
                    occupation: column.occupations.get(index).copied(),
                    available: self
                        .row(Level::Canonical(column.spin, index), self.saddle())
                        .is_some(),
                });
            }
        }
        if let Source::Path(path) = &self.source {
            let diagram = &path.diagram;
            for rank in 0..diagram.ibos.len() {
                let Some(point) = diagram.ibo_point(rank, path.sample) else {
                    continue;
                };
                orbitals.push(Listed {
                    orbital: Pick::Localized { ibo: rank },
                    spin: diagram.ibos[rank].spin,
                    label: point.character.name.clone(),
                    energy_ev: None,
                    occupation: None,
                    available: point.coefficients.is_some() && point.basis.is_some(),
                });
            }
        }
        Info {
            result: self.result,
            kind: match self.source {
                Source::Result(_) => "single",
                Source::Path(_) => "path",
            },
            atoms: self.doc.models[0].atoms.len(),
            orbitals,
            warnings: self.warnings.clone(),
            path: match &self.source {
                Source::Result(_) => None,
                Source::Path(path) => Some(PathInfo {
                    frames: path.frames.len(),
                    ts: path.ts,
                    reactant: path.reactant,
                    product: path.product,
                    samples: path.diagram.frames.len(),
                }),
            },
        }
    }

    /// Show these orbitals together, depth-sorted in one picture; none
    /// shows the molecule alone. Builds the meshes not built before.
    pub fn show(&mut self, shown: &[Shown]) -> Result<(), Problem> {
        if shown.len() > MAX_SHOWN {
            return Err(invalid(format!(
                "A scene shows at most {MAX_SHOWN} orbitals"
            )));
        }
        let mut next = Vec::with_capacity(shown.len());
        for spec in shown {
            if !ISO_RANGE.contains(&spec.iso) {
                return Err(invalid("Orbital isovalue must be between 0.005 and 0.2"));
            }
            let key = Key {
                level: self.level(&spec.orbital, spec.spin)?,
                iso: spec.iso.to_bits(),
            };
            let colors = match &spec.colors {
                Some([positive, negative]) => Some([color(positive)?, color(negative)?]),
                None => None,
            };
            next.push((key, colors));
        }
        // A path's saddle sample sets its scale, and the frame drawn last
        // shows its nearest sample; the background builds the rest.
        let mut samples = vec![self.saddle()];
        if let Source::Path(path) = &self.source {
            samples.push(path.nearest(path.current));
            samples.dedup();
        }
        let fresh = self.new_meshes(&next, &samples)?;
        self.built.extend(fresh);
        // Forget the oldest meshes of orbitals shown neither now nor recently.
        let shown_now = |key: &Key| next.iter().any(|(n, _)| n == key);
        let mut extra = (self.built.iter())
            .filter(|(k, ..)| !shown_now(k))
            .count()
            .saturating_sub(KEPT);
        self.built.retain(|(k, ..)| {
            let old = extra > 0 && !shown_now(k);
            extra -= usize::from(old);
            !old
        });
        self.failed.retain(|(k, _)| shown_now(k));
        self.shown = next;
        self.merged = None;
        if let Source::Path(path) = &mut self.source {
            path.growth = None;
        }
        Ok(())
    }

    /// An explicit selection or frame change only takes effect once every
    /// missing surface has been built. Return the original error to the host.
    fn new_meshes(&self, shown: &[Selected], samples: &[usize]) -> Result<Vec<Built>, Problem> {
        let mut fresh: Vec<Built> = vec![];
        for &sample in samples {
            for (key, _) in shown {
                if !self
                    .built
                    .iter()
                    .chain(&fresh)
                    .any(|(k, s, _)| k == key && *s == sample)
                {
                    let meshes = self.build(key.level, f32::from_bits(key.iso), sample)?;
                    fresh.push((*key, sample, Arc::new(meshes)));
                }
            }
        }
        Ok(fresh)
    }

    /// Build the shown orbitals at a path's next sample, all of them at one
    /// sample so they reach each frame together: outward from the frame drawn
    /// last, up to `ahead` samples past its own and the saddle's. Shown
    /// orbitals' meshes beyond `keep` samples (at least `ahead`) are dropped,
    /// but for the saddle's, so memory stays near that window's. A build that fails is
    /// passed by. A single geometry has nothing left to build.
    pub fn build_next(&mut self, ahead: usize, keep: usize) -> Progress {
        let Source::Path(path) = &self.source else {
            return Progress::default();
        };
        let saddle = path.sample;
        let current = path.nearest(path.current);
        // The saddle's sample, built when shown and always kept, takes no
        // place in the window unless it is the frame's own.
        let mut order = path_animation::build_order(path.diagram.frames.len(), saddle, current);
        order.retain(|&sample| sample != saddle || sample == current);
        let kept = &order[..order.len().min(1 + ahead.max(keep))];
        let window = &order[..order.len().min(1 + ahead)];
        // One build per orbital and isovalue, whatever colours show it.
        let mut keys: Vec<Key> = vec![];
        for (key, _) in &self.shown {
            if !keys.contains(key) {
                keys.push(*key);
            }
        }
        self.built
            .retain(|(k, s, _)| !keys.contains(k) || *s == saddle || kept.contains(s));
        let missing = |scene: &Self, sample: usize| -> Vec<Key> {
            (keys.iter().copied())
                .filter(|&key| {
                    scene.mesh(key, sample).is_none() && !scene.failed.contains(&(key, sample))
                })
                .collect()
        };
        let Some((sample, todo)) = window
            .iter()
            .map(|&sample| (sample, missing(self, sample)))
            .find(|(_, keys)| !keys.is_empty())
        else {
            return Progress::default();
        };
        let before = self.drawn();
        for key in todo {
            match self.build(key.level, f32::from_bits(key.iso), sample) {
                Ok(meshes) => self.built.push((key, sample, Arc::new(meshes))),
                Err(_) => self.failed.push((key, sample)),
            }
        }
        Progress {
            remaining: (window.iter())
                .filter(|&&sample| !missing(self, sample).is_empty())
                .count(),
            nearer: self.drawn() != before,
        }
    }

    /// The sample canonical levels are named at: a path's saddle sample.
    fn saddle(&self) -> usize {
        match &self.source {
            Source::Result(_) => 0,
            Source::Path(path) => path.sample,
        }
    }

    fn mesh(&self, key: Key, sample: usize) -> Option<&Arc<[Mesh; 2]>> {
        (self.built.iter())
            .find(|(k, s, _)| *k == key && *s == sample)
            .map(|(.., meshes)| meshes)
    }

    /// The sample the frame drawn last shows: the nearest one with every
    /// shown orbital built.
    fn drawn(&self) -> Option<usize> {
        if self.shown.is_empty() {
            return None;
        }
        let ready = |sample| (self.shown.iter()).all(|(key, _)| self.mesh(*key, sample).is_some());
        match &self.source {
            Source::Result(_) => ready(0).then_some(0),
            Source::Path(path) => {
                path_animation::nearest_sample(&path.diagram, path.coordinates[path.current], ready)
            }
        }
    }

    /// The shown orbitals' meshes at `sample`, merged into one pair.
    fn merged(&self, sample: usize) -> Option<Arc<[Mesh; 2]>> {
        let meshes = (self.shown.iter())
            .map(|(key, _)| self.mesh(*key, sample).cloned())
            .collect::<Option<Vec<_>>>()?;
        match meshes.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            many => Some(Arc::new(merge(many))),
        }
    }

    /// The model and the shown orbitals at `view`, as SVG over the model's
    /// frame: a square that holds every rotation, so turning never moves it.
    pub fn render(&mut self, view: &View) -> Result<String, Problem> {
        let theme = match view.theme {
            Theme::Light => CanvasTheme::Light,
            Theme::Dark => CanvasTheme::Dark,
        };
        let rotation = match view.rotation {
            None => [1., 0., 0., 0.],
            Some(q) => {
                let norm = q.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !norm.is_finite() || norm < 1e-6 {
                    return Err(invalid(
                        "rotation must be a nonzero quaternion [w, x, y, z]",
                    ));
                }
                q.map(|v| v / norm)
            }
        };
        if let Some(prefix) = &view.id_prefix
            && !scene::valid_id_prefix(prefix)
        {
            return Err(invalid(
                "idPrefix must be a letter followed by letters, digits, - or _",
            ));
        }
        let background = match view.background.as_deref() {
            None | Some("transparent") => None,
            Some(value) => Some(color(value)?),
        };
        match (&self.source, &view.frame) {
            (Source::Result(_), Some(_)) => {
                return Err(invalid("Only a reaction path has frames"));
            }
            (Source::Path(path), at) => {
                let target = match at {
                    Some(at) => path.frame(at)?,
                    None => path.ts,
                };
                let exact = path.exact;
                if exact {
                    let fresh = self.new_meshes(&self.shown, &[target])?;
                    self.built.extend(fresh);
                }
                if let Source::Path(path) = &mut self.source {
                    path.current = target;
                }
                if exact && self.built.len() > (PLAYBACK_WINDOW + 2) * self.shown.len() {
                    self.build_next(0, PLAYBACK_WINDOW);
                }
            }
            (Source::Result(_), None) => {}
        }
        self.doc.canvas_theme = theme;
        let surface = (self.shown.first()).map(|(key, _)| {
            scene_figure(f32::from_bits(key.iso), view.surface.unwrap_or_default())
        });
        let colors: Vec<_> = (self.shown.iter())
            .map(|(_, colors)| {
                colors.unwrap_or_else(|| crate::canvas_theme::orbital_phases_on(&self.doc, theme))
            })
            .collect();
        let meshes = self.drawn().and_then(|sample| {
            if self.merged.as_ref().is_none_or(|(s, _)| *s != sample) {
                self.merged = self.merged(sample).map(|meshes| (sample, meshes));
            }
            self.merged.as_ref().map(|(_, meshes)| meshes.clone())
        });
        // The saddle's orbitals widen every frame's scale, as a placed
        // animation's still orbital does.
        let growth = match &self.source {
            Source::Path(path) if path.growth.is_none() => {
                let grown = |meshes| {
                    let animation = path.animation(1., surface.clone());
                    draw::with_scene_meshes(meshes, colors.clone(), background, || {
                        path_animation::style_growth(&animation)
                    })
                };
                self.merged(path.sample).map(grown)
            }
            _ => None,
        };
        let moving = view.quality == Quality::Turning;
        let Self { doc, source, .. } = self;
        let draw = || match source {
            Source::Result(_) => {
                let model = &mut doc.models[0];
                model.rotation = rotation;
                model.turning = moving;
                model.surface = surface;
                let (lo, hi) = models3d::frame(doc, &doc.models[0])?;
                Some((models3d::primitives(doc), lo, hi))
            }
            Source::Path(path) => {
                if growth.is_some() {
                    path.growth = growth;
                }
                let animation = path.animation(path.reach * path.growth.unwrap_or(1.), None);
                let g = Graphic::path_animation(0, Point::default(), SIDE, SIDE, animation.clone());
                let (lo, hi) = g.frame_box();
                let (ink, _) = path_animation::frame_view(
                    &mut path.kept,
                    &g,
                    &animation,
                    &path.frames[path.current],
                    rotation,
                    surface.as_ref(),
                    moving,
                    doc,
                )?;
                Some((ink, lo, hi))
            }
        };
        let (ink, lo, hi) = match meshes {
            Some(meshes) => draw::with_scene_meshes(meshes, colors, background, draw),
            None => draw(),
        }
        .ok_or_else(|| failed("The molecule cannot be drawn"))?;
        let paper = background.unwrap_or(theme.background());
        let svg = scene::svg_part_on(&ink, lo, hi, theme, Some(paper));
        let svg = match background {
            // The same rectangle a figure export paints its paper with.
            Some([r, g, b]) => svg.replacen(
                '>',
                &format!(
                    "><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"rgb({r},{g},{b})\"/>",
                    lo.x,
                    lo.y,
                    hi.x - lo.x,
                    hi.y - lo.y
                ),
                1,
            ),
            None => svg,
        };
        Ok(scene::inline_ids(&svg, view.id_prefix.as_deref()))
    }

    fn columns(&self) -> Vec<Column> {
        match &self.source {
            Source::Result(orbitals) => orbital_levels::columns(orbitals),
            Source::Path(path) => {
                let channels = &path.diagram.frames[path.sample].channels;
                let set = |s: &reshiki_qcdata::walsh::Spectrum| OrbitalSet {
                    energies_hartree: s.energies_hartree.clone(),
                    occupations: s.occupations.clone(),
                    symmetries: vec![],
                    rows: vec![],
                    coefficients: vec![],
                };
                let Some(alpha) = channels.first() else {
                    return vec![];
                };
                let beta = match channels.get(1) {
                    Some(beta) => Beta::Unrestricted(set(beta)),
                    None if alpha.shared_beta.is_empty() => Beta::Restricted,
                    None => Beta::SameOrbitals {
                        occupations: alpha.shared_beta.clone(),
                    },
                };
                orbital_levels::columns(&Orbitals {
                    basis: None,
                    core_electrons: vec![],
                    alpha: set(alpha),
                    beta,
                })
            }
        }
    }

    fn level(&self, pick: &Pick, spin: Option<Spin>) -> Result<Level, Problem> {
        let columns = self.columns();
        if columns.is_empty() {
            return Err(failed("This result has no orbitals"));
        }
        // A column is picked by its electrons' spin; a file may keep only beta's.
        let spectrum = match spin {
            None => columns
                .iter()
                .find(|c| label_spin(&c.label) != Some(Spin::Beta))
                .unwrap_or(&columns[0]),
            Some(spin) => columns
                .iter()
                .find(|c| label_spin(&c.label).unwrap_or(Spin::Alpha) == spin)
                .ok_or_else(|| {
                    invalid(match spin {
                        Spin::Alpha => "This result has no alpha orbitals",
                        Spin::Beta => "This result has no separate beta orbitals",
                    })
                })?,
        };
        let levels = spectrum.energies_ev.len();
        let index = match pick {
            Pick::Index(index) => Some(*index),
            Pick::Name(name) => named(spectrum, name),
            Pick::Localized { ibo } => {
                let Source::Path(path) = &self.source else {
                    return Err(invalid("Localized orbitals come from reaction paths only"));
                };
                let ibos = path.diagram.ibos.len();
                return if *ibo < ibos {
                    Ok(Level::Localized(*ibo))
                } else {
                    Err(invalid(format!(
                        "There are {ibos} localized orbitals; ibo {ibo} is not one"
                    )))
                };
            }
        }
        .filter(|&index| index < levels)
        .ok_or_else(|| {
            let pick = match pick {
                Pick::Name(name) => format!("\"{name}\""),
                Pick::Index(index) => index.to_string(),
                Pick::Localized { ibo } => format!("ibo {ibo}"),
            };
            invalid(format!(
                "No orbital {pick} among this result's {levels} levels (try HOMO, LUMO, HOMO-1 or an index)"
            ))
        })?;
        Ok(Level::Canonical(spectrum.spin, index))
    }

    /// The level's basis and coefficient row at a path's `sample`, when the
    /// file keeps them. A path's canonical level follows its character
    /// track, phase-aligned along the path as the desktop draws it.
    fn row(&self, level: Level, sample: usize) -> Option<(&BasisSet, Vec<f64>)> {
        match (&self.source, level) {
            (Source::Result(orbitals), Level::Canonical(spin, index)) => {
                let basis = orbitals.basis.as_ref()?;
                let set = match (&orbitals.beta, spin) {
                    (Beta::Unrestricted(beta), Spin::Beta) => beta,
                    _ => &orbitals.alpha,
                };
                let at = set.rows.binary_search(&u32::try_from(index).ok()?).ok()?;
                let n = basis.shells.iter().map(Shell::n_functions).sum::<usize>();
                Some((basis, set.coefficients.get(at * n..(at + 1) * n)?.to_vec()))
            }
            (Source::Path(path), Level::Canonical(spin, index)) => {
                let diagram = &path.diagram;
                // Beta has its own channel only when unrestricted.
                let unrestricted = diagram.frames[path.sample].channels.len() > 1;
                let channel = usize::from(spin == Spin::Beta && unrestricted);
                let level = u32::try_from(index).ok()?;
                let track = (diagram.tracks.iter())
                    .find(|t| t.channel == channel && t.levels.get(path.sample) == Some(&level))?;
                let point = diagram.point(track, sample)?;
                let row = point.coefficients?.iter().map(|&c| f64::from(c)).collect();
                Some((point.basis?, row))
            }
            (Source::Path(path), Level::Localized(rank)) => {
                let point = path.diagram.ibo_point(rank, sample)?;
                let row = point.coefficients?.iter().map(|&c| f64::from(c)).collect();
                Some((point.basis?, row))
            }
            (Source::Result(_), Level::Localized(_)) => None,
        }
    }

    /// Drawing and turning meshes, as the desktop builds a placed orbital's,
    /// at a path's `sample` on that sample's own geometry.
    fn build(&self, level: Level, iso: f32, sample: usize) -> Result<[Mesh; 2], Problem> {
        let (basis, row) = self
            .row(level, sample)
            .ok_or_else(|| failed(&self.missing))?;
        let points: Vec<[f32; 3]> = match &self.source {
            Source::Result(_) => self.doc.models[0].frame_positions(),
            Source::Path(path) => {
                let index = path.diagram.frames[sample].path_index;
                let at = (path.indices.binary_search(&index))
                    .map_err(|_| failed("This path does not keep the sample's geometry"))?;
                (path.frames[at].frame.positions_angstrom.iter())
                    .map(|p| p.map(|v| v as f32))
                    .collect()
            }
        };
        let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
        let field = orbital::OrbitalField::new(basis, &row, &centres).map_err(failed)?;
        orbital::orbital_meshes(&field, &points, iso)
            .ok_or_else(|| failed("The surface reaches past the grid at this isovalue; raise it"))
    }
}

/// Whether `result` keeps the coefficient rows [`Scene::open`] looks for
/// when no result is named.
pub fn keeps_rows(doc: &Document, result: &CalcResult) -> bool {
    single(doc, result, true).is_some() || path(result, true).is_some()
}

/// A result with stored rows and their basis, at its own geometry.
fn single(doc: &Document, result: &CalcResult, need_rows: bool) -> Option<(Source, Frame)> {
    let source = single_rows(result, need_rows)?;
    Some((source, Frame::clone(doc.science.frame(&result.frame)?)))
}

/// A result's orbitals; with `need_rows`, only when some coefficients are stored.
fn single_rows(result: &CalcResult, need_rows: bool) -> Option<Source> {
    let orbitals = result.orbitals.as_ref()?;
    let beta_rows = matches!(&orbitals.beta, Beta::Unrestricted(beta) if !beta.rows.is_empty());
    if need_rows && (orbitals.basis.is_none() || orbitals.alpha.rows.is_empty() && !beta_rows) {
        return None;
    }
    Some(Source::Result(Box::new(orbitals.clone())))
}

/// A reaction path's frames and orbital samples, and its transition state's
/// frame; bonds and reach are left for [`Scene::from_parts`].
fn path(result: &CalcResult, need_rows: bool) -> Option<(Source, Frame)> {
    let irc = result
        .run
        .as_ref()?
        .transition_state
        .as_ref()?
        .irc
        .as_ref()?;
    let diagram = irc.orbitals.get()?;
    if need_rows && !diagram.has_coefficients() {
        return None;
    }
    let sample = (0..diagram.frames.len())
        .min_by_key(|&i| diagram.frames[i].path_index.abs_diff(irc.ts_index))?;
    let (indices, frames): (Vec<_>, Vec<_>) = (0..irc.steps())
        .filter_map(|i| {
            let frame = irc.orbital_frame(i)?;
            Some((
                i,
                EnergyProfileGeometry {
                    frame,
                    bonds: vec![],
                    forming: vec![],
                    breaking: vec![],
                },
            ))
        })
        .unzip();
    let coordinates = (indices.iter())
        .map(|&i| irc.orbital_coordinates().get(i).copied())
        .collect::<Option<Vec<_>>>()?;
    let ts = (0..indices.len()).min_by_key(|&k| indices[k].abs_diff(irc.ts_index))?;
    let end = |kind| {
        let side = irc.reached.iter().position(|&reached| reached == kind)?;
        Some(if side == 0 { 0 } else { indices.len() - 1 })
    };
    let frame = frames[ts].frame.clone();
    let path = Path {
        diagram,
        exact: false,
        reactant: end(IrcEndpoint::Reactant),
        product: end(IrcEndpoint::Product),
        ends: irc.reached,
        indices,
        frames,
        coordinates,
        ts,
        sample,
        current: ts,
        reach: 0.,
        growth: None,
        kept: Scratch::default(),
    };
    Some((Source::Path(Box::new(path)), frame))
}

/// The surface figure a scene draws with its own meshes.
fn scene_figure(iso: f32, look: Look) -> Figure {
    Figure {
        orbital: OrbitalRef {
            result: draw::EXPORT_ORBITAL.into(),
            spin: Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso,
        look,
        snapshot: None,
    }
}

/// The frame's bonds as the desktop draws them: the reaction viewer's rule
/// on a path, the import rule on an opened geometry. The frame must be of
/// molecule size, with no atom of more than [`MAX_NEIGHBOURS`] neighbours.
fn bonds(frame: &Frame, path: bool) -> Result<Vec<[usize; 2]>, Problem> {
    let atoms = frame.numbers.len();
    if atoms > MAX_ATOMS {
        return Err(failed(format!(
            "This geometry has {atoms} atoms; a scene draws up to {MAX_ATOMS}"
        )));
    }
    let cannot = |reason: String| failed(format!("This geometry cannot be drawn: {reason}"));
    if path {
        let positions: Vec<f64> = frame
            .positions_angstrom
            .iter()
            .flatten()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect();
        let bonds = reshiki_optimize::ts::bonds_at_most(&frame.numbers, &positions, MAX_NEIGHBOURS)
            .map_err(|error| {
                cannot(match error {
                    reshiki_optimize::ts::TsError::Invalid(reason) => reason,
                    other => other.to_string(),
                })
            })?;
        return Ok(bonds.into_iter().map(|(a, b)| [a, b]).collect());
    }
    let bonds = crate::crystal::molecule_bonds(&frame.numbers, &frame.positions_angstrom);
    let mut neighbours = vec![0usize; atoms];
    for &(a, b) in &bonds {
        for atom in [a, b] {
            neighbours[atom] += 1;
            if neighbours[atom] > MAX_NEIGHBOURS {
                return Err(cannot(format!(
                    "atom {atom} has more than {MAX_NEIGHBOURS} bonded neighbours"
                )));
            }
        }
    }
    Ok(bonds.into_iter().map(|(a, b)| [a, b]).collect())
}

/// The electrons' spin a column's label names: none for a closed shell.
fn label_spin(label: &str) -> Option<Spin> {
    match label {
        "" => None,
        "β" => Some(Spin::Beta),
        _ => Some(Spin::Alpha),
    }
}

/// A level's name in ASCII, without its spin label: "HOMO-1".
fn ascii(name: &str, label: &str) -> String {
    name.trim_start_matches(label).trim().replace('−', "-")
}

/// The index `name` ("HOMO", "LUMO+2", "HOMO-1"; any case) picks in `column`.
fn named(column: &Column, name: &str) -> Option<usize> {
    let name = name.trim().to_ascii_uppercase().replace('−', "-");
    let offset = |rest: &str| -> Option<i64> {
        if rest.is_empty() {
            Some(0)
        } else {
            rest.parse().ok()
        }
    };
    let index = match name.strip_prefix("HOMO") {
        Some(rest) => column.homo()? as i64 + offset(rest).filter(|o| *o <= 0)?,
        None => {
            let rest = name.strip_prefix("LUMO")?;
            column.lumo()? as i64 + offset(rest).filter(|o| *o >= 0)?
        }
    };
    usize::try_from(index).ok()
}

/// `#rrggbb` or `#rgb`.
fn color(value: &str) -> Result<[u8; 3], Problem> {
    let bad = || invalid(format!("{value:?} is not a #rrggbb colour"));
    let hex = value.strip_prefix('#').ok_or_else(bad)?;
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    match digits[..] {
        [r, g, b] => Ok([r * 17, g * 17, b * 17]),
        [r1, r0, g1, g0, b1, b0] => Ok([r1 * 16 + r0, g1 * 16 + g0, b1 * 16 + b0]),
        _ => Err(bad()),
    }
}

/// One mesh pair holding several orbitals, each face tagged with its orbital.
fn merge(parts: &[Arc<[Mesh; 2]>]) -> [Mesh; 2] {
    std::array::from_fn(|detail| {
        let mut merged = Mesh::default();
        for (orbital, part) in parts.iter().enumerate() {
            let mesh = &part[detail];
            let base = merged.positions.len() as u32;
            merged.positions.extend(&mesh.positions);
            merged.normals.extend(&mesh.normals);
            merged
                .triangles
                .extend(mesh.triangles.iter().map(|t| t.map(|v| v + base)));
            merged.positive.extend(&mesh.positive);
            merged
                .orbital
                .extend(std::iter::repeat_n(orbital as u8, mesh.triangles.len()));
        }
        merged
    })
}

#[cfg(test)]
mod tests;

//! A calculation's molecule and orbitals, drawn at any rotation: the headless
//! package's `openScene`. Each orbital is meshed once per isovalue with the
//! desktop's mesher, and every render draws the model as the desktop does.
// The scene's one model, path samples found in its diagram, and mesh pairs.
#![allow(clippy::indexing_slicing)]
use crate::qcread;
use reshiki_model::canvas_theme::CanvasTheme;
use reshiki_model::document::Document;
use reshiki_model::graphics::{EnergyProfileGeometry, path_animation};
use reshiki_model::models3d::{
    self,
    surface::{Figure, Look, OrbitalRef, draw, mesh::Mesh, orbital},
};
use reshiki_model::orbital_levels::{self, Column};
use reshiki_model::scene;
use reshiki_qcdata::{
    ANGSTROM_PER_BOHR, BasisSet, Beta, CalcResult, Frame, OrbitalSet, Orbitals, Shell, Spin,
    walsh::WalshDiagram,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The model's size in drawing units; its frame is 0.88 of this.
const SIZE: f32 = 240.;
/// The desktop's default isovalue.
pub const DEFAULT_ISO: f32 = 0.05;
/// The isovalues a scene draws, in bohr⁻³⁄².
pub const ISO_RANGE: std::ops::RangeInclusive<f32> = 0.005..=0.2;
/// Orbitals one render may show.
const MAX_SHOWN: usize = 8;
/// Meshes kept for orbitals no longer shown, so showing them again is instant.
const KEPT: usize = 8;
/// Atoms a scene draws: twice the desktop's xTB limit (500), so every xTB
/// result fits. Imported geometries go to 10,000 atoms, but bonding is
/// quadratic and a single-threaded browser build meshing that many would take
/// minutes, so larger frames are refused.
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

/// One result's molecule, its orbitals and the meshes built so far.
pub struct Scene {
    doc: Document,
    result: usize,
    source: Source,
    /// What the reader left out or assumed, in words for the user.
    warnings: Vec<String>,
    /// Why an orbital has no coefficients in this file.
    missing: String,
    built: Vec<(Key, Arc<[Mesh; 2]>)>,
    shown: Vec<(Key, Option<[[u8; 3]; 2]>)>,
    merged: Option<Arc<[Mesh; 2]>>,
}

/// Where the coefficient rows come from.
enum Source {
    /// A single-geometry result's stored rows.
    Result(Box<Orbitals>),
    /// The orbital sample at a reaction path's transition state: its
    /// canonical rows and its localized (IBO-style) orbitals.
    Path {
        diagram: Arc<WalshDiagram>,
        sample: usize,
    },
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
    /// `single` for one geometry, `path` for a reaction path's transition state.
    pub kind: &'static str,
    pub atoms: usize,
    pub orbitals: Vec<Listed>,
    /// What the reader left out or assumed, such as orbital shapes it
    /// cannot read; empty for ReShiki's own files.
    pub warnings: Vec<String>,
}

impl Scene {
    /// The molecule of `result` (an index into the file's calculation
    /// results), or of the first result with orbital coefficients: a
    /// single-geometry result, else a reaction path at its transition state.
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
            None => results
                .iter()
                .enumerate()
                .find_map(|(i, s)| Some((i, single(doc, &s.result, true)?)))
                .or_else(|| {
                    results
                        .iter()
                        .enumerate()
                        .find_map(|(i, s)| Some((i, path(&s.result, true)?)))
                })
                .ok_or_else(|| {
                    failed(
                        "This file has no orbital coefficients. Save it from ReShiki with \
                         the orbital placed, or with Keep full results",
                    )
                })?,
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
        source: Source,
        frame: Frame,
        warnings: Vec<String>,
        missing: String,
    ) -> Result<Self, Problem> {
        let geometry = EnergyProfileGeometry {
            bonds: bonds(&frame, matches!(source, Source::Path { .. }))?,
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
                    available: self.row(Level::Canonical(column.spin, index)).is_some(),
                });
            }
        }
        if let Source::Path { diagram, sample } = &self.source {
            for rank in 0..diagram.ibos.len() {
                let Some(point) = diagram.ibo_point(rank, *sample) else {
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
                Source::Path { .. } => "path",
            },
            atoms: self.doc.models[0].atoms.len(),
            orbitals,
            warnings: self.warnings.clone(),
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
        // Every build must succeed before the cache keeps any of them.
        let mut fresh: Vec<(Key, Arc<[Mesh; 2]>)> = vec![];
        for (key, _) in &next {
            if !self.built.iter().chain(&fresh).any(|(k, _)| k == key) {
                let meshes = self.build(key.level, f32::from_bits(key.iso))?;
                fresh.push((*key, Arc::new(meshes)));
            }
        }
        self.built.extend(fresh);
        // Forget the oldest meshes shown neither now nor recently.
        while self.built.len() > KEPT + next.len() {
            let Some(old) = self
                .built
                .iter()
                .position(|(k, _)| !next.iter().any(|(n, _)| n == k))
            else {
                break;
            };
            self.built.remove(old);
        }
        let meshes: Vec<_> = next
            .iter()
            .filter_map(|(key, _)| self.built.iter().find(|(k, _)| k == key))
            .map(|(_, meshes)| meshes.clone())
            .collect();
        self.merged = match meshes.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            many => Some(Arc::new(merge(many))),
        };
        self.shown = next;
        Ok(())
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
        self.doc.canvas_theme = theme;
        let first = self.shown.first().map(|(key, _)| f32::from_bits(key.iso));
        let model = &mut self.doc.models[0];
        model.rotation = rotation;
        model.turning = view.quality == Quality::Turning;
        model.surface = first.map(|iso| Figure {
            orbital: OrbitalRef {
                result: draw::EXPORT_ORBITAL.into(),
                spin: Spin::Alpha,
                index: 0,
            },
            iso,
            look: Look::default(),
            snapshot: None,
        });
        let colors = self
            .shown
            .iter()
            .map(|(_, colors)| colors.unwrap_or(draw::figure_colors(theme.is_dark())))
            .collect();
        let doc = &self.doc;
        let draw = || {
            let (lo, hi) = models3d::frame(doc, &doc.models[0])?;
            let paper = background.unwrap_or(theme.background());
            let svg = scene::svg_part_on(&models3d::primitives(doc), lo, hi, theme, Some(paper));
            Some(match background {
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
            })
        };
        match &self.merged {
            Some(meshes) => draw::with_scene_meshes(meshes.clone(), colors, draw),
            None => draw(),
        }
        .map(|svg| scene::inline_ids(&svg, view.id_prefix.as_deref()))
        .ok_or_else(|| failed("The molecule cannot be drawn"))
    }

    fn columns(&self) -> Vec<Column> {
        match &self.source {
            Source::Result(orbitals) => orbital_levels::columns(orbitals),
            Source::Path { diagram, sample } => {
                let channels = &diagram.frames[*sample].channels;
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
                let Source::Path { diagram, .. } = &self.source else {
                    return Err(invalid("Localized orbitals come from reaction paths only"));
                };
                return if *ibo < diagram.ibos.len() {
                    Ok(Level::Localized(*ibo))
                } else {
                    Err(invalid(format!(
                        "There are {} localized orbitals; ibo {ibo} is not one",
                        diagram.ibos.len()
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

    /// The level's basis and coefficient row, when the file keeps them.
    fn row(&self, level: Level) -> Option<(&BasisSet, Vec<f64>)> {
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
            (Source::Path { diagram, sample }, Level::Canonical(spin, index)) => {
                let frame = diagram.frames.get(*sample)?;
                // Beta has its own channel only when unrestricted.
                let spectrum = frame
                    .channels
                    .get(usize::from(spin == Spin::Beta))
                    .or_else(|| frame.channels.first())?;
                let n = spectrum.energies_hartree.len();
                let row = spectrum.coefficients.get(index * n..(index + 1) * n)?;
                Some((
                    frame.basis.as_ref()?,
                    row.iter().map(|&c| f64::from(c)).collect(),
                ))
            }
            (Source::Path { diagram, sample }, Level::Localized(rank)) => {
                let point = diagram.ibo_point(rank, *sample)?;
                let row = point.coefficients?.iter().map(|&c| f64::from(c)).collect();
                Some((point.basis?, row))
            }
            (Source::Result(_), Level::Localized(_)) => None,
        }
    }

    /// Drawing and turning meshes, as the desktop builds a placed orbital's.
    fn build(&self, level: Level, iso: f32) -> Result<[Mesh; 2], Problem> {
        let (basis, row) = self.row(level).ok_or_else(|| failed(&self.missing))?;
        let points = self.doc.models[0].frame_positions();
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

/// A reaction path's orbital sample at its transition state, or the nearest one.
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
    let frame = irc.orbital_frame(diagram.frames[sample].path_index)?;
    Some((Source::Path { diagram, sample }, frame))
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

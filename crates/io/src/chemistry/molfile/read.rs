//! MOL parsing adapted from RDKit MolFileParser.cpp (2026.03.6).
//! Copyright (C) 2002-2021 Greg Landrum and other RDKit contributors.
//! BSD-3-Clause; see licenses/rdkit/LICENSE and NOTICE.
use crate::chemistry::{
    ELEMENTS, RDKIT_VERSION,
    document::Molecule,
    graph::{Atom, Bond, Graph},
    kekulize::Direction,
    ranking::{AtomMetadata, BondMetadata, Metadata},
    sanitize,
    stereo::{self, Point3, perception},
};
use serde::Serialize;
use std::str::Lines;
mod groups;
mod reaction;
mod v2000;
mod v3000;
pub(crate) use reaction::read as read_reaction;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("Invalid MOL input at line {line}: {message}")]
    Invalid { line: usize, message: String },
    #[error("MOL input contains unsupported chemistry: {0}")]
    Unsupported(&'static str),
    #[error("MOL input exceeds the size or work limit")]
    Limit,
    #[error(transparent)]
    Sanitization(#[from] sanitize::Error),
    #[error(transparent)]
    Spatial(#[from] stereo::SpatialError),
    #[error(transparent)]
    Atropisomer(#[from] stereo::AtropError),
    #[error("MOL chemistry: {0}")]
    Chemistry(String),
}
type Result<T> = std::result::Result<T, ReadError>;

/// Chemical state plus file annotations needed by the drawing and native bridge.
#[derive(Clone, Debug, Serialize)]
pub struct Imported {
    pub molecule: Molecule,
    pub annotations: FileAnnotations,
}

/// A file superatom, with references resolved to the imported molecule's IDs.
#[derive(Clone, Debug)]
pub struct Superatom {
    pub label: String,
    pub members: Vec<u64>,
    pub attachments: Vec<(u64, String)>,
    pub expanded: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileAnnotations {
    #[serde(skip_serializing_if = "crate::generic::Generic::is_empty")]
    pub generic: crate::generic::Generic,
    /// Named ends of a repeat axis must survive display hydrogen folding.
    #[serde(skip)]
    pub(crate) link_ends: Vec<u64>,
    /// Original ChemDraw directions for the application's Haworth recognition.
    /// Excluded from the RDKit-compatible serialized parser snapshot.
    #[serde(skip)]
    pub chemdraw_directions: Vec<Direction>,
    /// Spin state is drawing metadata; the chemical graph stores only the
    /// radical electron count. Excluded from RDKit-compatible snapshots.
    #[serde(skip)]
    pub singlets: Vec<bool>,
    /// Presentation metadata excluded from RDKit-compatible parser snapshots.
    #[serde(skip)]
    pub superatoms: Vec<Superatom>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachments::Attachment>,
    pub is_3d: bool,
    pub attachment_points: Vec<Option<i32>>,
    pub dummy_labels: Vec<Option<String>>,
    /// What the reader left out, for the import to report. Excluded from
    /// RDKit-compatible parser snapshots.
    #[serde(skip)]
    pub notices: Vec<String>,
}

impl Imported {
    pub(crate) fn restore_haworth(&self, document: &mut crate::document::Document) -> bool {
        if self.annotations.is_3d || self.annotations.chemdraw_directions.is_empty() {
            return false;
        }
        let mut source = document.clone();
        let mut originals = std::collections::HashMap::new();
        for (bond, direction) in self
            .molecule
            .state
            .graph
            .bonds
            .iter()
            .zip(&self.annotations.chemdraw_directions)
        {
            let (Some(&a), Some(&b)) =
                (self.molecule.ids.get(bond.a), self.molecule.ids.get(bond.b))
            else {
                return false;
            };
            originals.insert((a.min(b), a.max(b)), (a, b, direction));
        }
        for bond in &mut source.bonds {
            let Some(&(a, b, direction)) = originals.get(&(bond.a.min(bond.b), bond.a.max(bond.b)))
            else {
                return false;
            };
            if bond.a != a {
                bond.stereo_atoms.reverse();
            }
            bond.a = a;
            bond.b = b;
            if bond.order == 1 {
                bond.display = match direction {
                    Direction::Wedge => "wedge",
                    Direction::Hash => "hash",
                    Direction::Unknown => "wavy",
                    _ => "plain",
                }
                .into();
            }
        }
        if crate::haworth::interchange::restore_mol(&mut source) {
            *document = source;
            true
        } else {
            false
        }
    }

    pub fn drawing(
        &self,
    ) -> std::result::Result<crate::chemistry::document::Drawing, crate::chemistry::document::Error>
    {
        crate::chemistry::document::for_import(
            &self.molecule,
            self.annotations.is_3d,
            &self.annotations.dummy_labels,
        )?
        .with_singlets(&self.annotations.singlets)?
        .with_attachments(&self.annotations.attachments)?
        .with_generic(&self.annotations.generic)
    }
}

struct Reader<'a> {
    lines: Lines<'a>,
    line: usize,
}
impl<'a> Reader<'a> {
    fn invalid(&self, message: impl Into<String>) -> ReadError {
        ReadError::Invalid {
            line: self.line,
            message: message.into(),
        }
    }
    fn next(&mut self) -> Result<&'a str> {
        self.line += 1;
        self.lines
            .next()
            .ok_or_else(|| self.invalid("Unexpected end of file"))
    }
    fn field<'s>(&self, text: &'s str, start: usize, end: usize) -> Result<&'s str> {
        text.get(start..end)
            .ok_or_else(|| self.invalid("Truncated or non-ASCII field"))
    }
    fn integer(&self, text: &str) -> Result<i32> {
        let value = text.trim_matches(' ');
        if value.is_empty() {
            return Ok(0);
        }
        value
            .parse()
            .map_err(|_| self.invalid(format!("Invalid integer {text:?}")))
    }
    fn field_integer(&self, text: &str, start: usize, end: usize) -> Result<i32> {
        self.integer(self.field(text, start, end)?)
    }
    fn optional_integer(&self, text: &str, start: usize, end: usize) -> Result<i32> {
        if text.len() < end {
            Ok(0)
        } else {
            self.field_integer(text, start, end)
        }
    }
    fn count(&self, value: i32, limit: usize) -> Result<usize> {
        let n = usize::try_from(value).map_err(|_| self.invalid("Negative count"))?;
        if n > limit {
            Err(ReadError::Limit)
        } else {
            Ok(n)
        }
    }
    fn coordinate(&self, text: &str, fixed: bool) -> Result<f64> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(0.);
        }
        if fixed
            && text
                .bytes()
                .any(|b| !b.is_ascii_digit() && !b" +-,.".contains(&b))
        {
            return Err(self.invalid("Invalid fixed-width coordinate"));
        }
        let n: f64 = text
            .parse()
            .map_err(|_| self.invalid("Invalid coordinate"))?;
        if !n.is_finite() || n.abs() > 1e100 {
            return Err(self.invalid("Nonfinite or excessive coordinate"));
        }
        Ok(n)
    }
    fn index(&self, value: i32, count: usize) -> Result<usize> {
        let i = usize::try_from(value).ok().and_then(|n| n.checked_sub(1));
        i.filter(|&i| i < count)
            .ok_or_else(|| self.invalid("Missing atom or bond reference"))
    }
    fn symbol(&self, symbol: &str, v3000: bool) -> Result<Atom> {
        let mut atom = Atom::default();
        match symbol {
            "D" | "T" => {
                atom.atomic_number = 1;
                atom.isotope = if symbol == "D" { 2 } else { 3 };
            }
            "L" | "LP" if !v3000 => (),
            "Pol" | "Mod" | "R#" => (),
            "R" if v3000 => (),
            _ if symbol.starts_with('R') && ("R0"..="R99").contains(&symbol) => {
                // The reference compares labels lexically, so R123 is also
                // a dummy label; malformed numeric suffixes keep isotope zero.
                atom.isotope = symbol
                    .get(1..)
                    .and_then(|n| n.parse::<i32>().ok())
                    .filter(|&n| n >= 0)
                    .map(|n| n as u16)
                    .unwrap_or(0);
            }
            _ => {
                let normalized = if symbol.len() == 2 && symbol.is_ascii() {
                    let mut chars = symbol.chars();
                    match (chars.next(), chars.next()) {
                        (Some(a), Some(b)) => format!("{a}{}", b.to_ascii_lowercase()),
                        _ => return Err(self.invalid("Empty element")),
                    }
                } else {
                    symbol.to_owned()
                };
                atom.atomic_number = ELEMENTS
                    .iter()
                    .position(|e| e.symbol == normalized && e.symbol != "*")
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or(ReadError::Unsupported("query or unknown atom symbol"))?;
            }
        }
        Ok(atom)
    }
}

#[derive(Default)]
enum FileQuery {
    #[default]
    None,
    Number(u32),
    Other,
}
#[derive(Default)]
struct FileAtom {
    valence: i32,
    singlet: bool,
    hyd_override: bool,
    attachment: Option<i32>,
    dummy_label: Option<String>,
    query: FileQuery,
}

fn dummy_label(symbol: &str) -> Option<String> {
    (matches!(symbol, "R" | "R#" | "Pol" | "Mod") || ("R0"..="R99").contains(&symbol))
        .then(|| symbol.to_owned())
}
#[derive(Default)]
struct FileBond {
    attachment: Option<crate::attachments::Attachment>,
    unspecified: bool,
    query: i32,
}
struct Parsed {
    generic: crate::generic::Generic,
    link_ends: Vec<u64>,
    chemdraw: bool,
    graph: Graph,
    metadata: Metadata,
    directions: Vec<Direction>,
    positions: Vec<Point3>,
    atoms: Vec<FileAtom>,
    bonds: Vec<FileBond>,
    groups: groups::Groups,
    chirality: bool,
    marked_3d: bool,
    notices: Vec<String>,
}
#[derive(Clone, Copy)]
enum Context {
    Molecule,
    Drawing,
    Reaction { agent: bool, v3000: bool },
}
impl Parsed {
    fn new(marked_3d: bool) -> Self {
        Self {
            generic: Default::default(),
            link_ends: Vec::new(),
            chemdraw: false,
            graph: Graph {
                atoms: Vec::new(),
                bonds: Vec::new(),
            },
            metadata: Metadata::default(),
            directions: Vec::new(),
            positions: Vec::new(),
            atoms: Vec::new(),
            bonds: Vec::new(),
            groups: groups::Groups::default(),
            chirality: false,
            marked_3d,
            notices: Vec::new(),
        }
    }
    fn atom(&mut self, atom: Atom, position: Point3, meta: AtomMetadata, props: FileAtom) {
        self.graph.atoms.push(atom);
        self.positions.push(position);
        self.metadata.atoms.push(meta);
        self.atoms.push(props);
    }
    fn bond(&mut self, a: usize, b: usize, order: u8, dir: Direction, props: FileBond) {
        // Graph validation also rejects self-bonds and duplicate endpoints.
        // Unlike the drawing bridge, file parsing marks only aromatic bonds.
        // Sanitization later determines atom aromaticity, including the native
        // behavior for aromatic-order bonds outside rings.
        self.graph.bonds.push(Bond {
            a,
            b,
            order,
            aromatic: order == 4,
        });
        self.metadata.bonds.push(BondMetadata {
            stereo: u8::from(dir == Direction::EitherDouble),
            ..BondMetadata::default()
        });
        self.directions.push(dir);
        self.bonds.push(props);
    }

    // The native link stores just the repeated atom. Keep the two connections
    // intact through display conversion, which can fold other hydrogens.
    fn link_node(
        &mut self,
        r: &Reader<'_>,
        [(center, left), (other_center, right)]: [(usize, usize); 2],
        min: u32,
        max: u32,
    ) -> Result<()> {
        let connected = |other| {
            self.graph.bonds.iter().any(|bond| {
                (bond.a == center && bond.b == other) || (bond.b == center && bond.a == other)
            })
        };
        if self.generic.links.len() >= crate::generic::limits::MAX_DEFINITIONS {
            return Err(ReadError::Limit);
        }
        if center != other_center || left == right || !connected(left) || !connected(right) {
            return Err(r.invalid("LINKNODE connection pairs must share their repeated atom and identify two existing bonds"));
        }
        self.link_ends.extend([left as u64 + 1, right as u64 + 1]);
        self.generic.links.push(crate::generic::LinkNode {
            atom: center as u64 + 1,
            min,
            max,
        });
        Ok(())
    }

    // Resolve drawing assumptions before computing hydrogen counts. Marvin
    // coordinate bonds belong to their data SGroup, even if coded as "any".
    fn drawing_bond_orders(&mut self) {
        for ((bond, props), direction) in self
            .graph
            .bonds
            .iter_mut()
            .zip(&mut self.bonds)
            .zip(&self.directions)
        {
            if !props.unspecified || props.attachment.is_some() || *direction != Direction::None {
                continue;
            }
            let (choices, order) = match props.query {
                5 => ("single or double", 1),
                6 => ("single or aromatic", 1),
                7 => ("double or aromatic", 2),
                8 => ("any order", 1),
                _ => continue,
            };
            bond.order = order;
            *props = FileBond::default();
            let assumed = if order == 1 { "single" } else { "double" };
            self.notices.push(format!(
                "MOL query bond between atoms {} and {} allows {choices}. ReShiki assumed a {assumed} bond.",
                bond.a + 1, bond.b + 1
            ));
        }
    }

    fn finish_in(mut self, context: Context) -> Result<Imported> {
        let reaction = matches!(context, Context::Reaction { .. });
        let chemdraw_directions = if self.chemdraw && !reaction {
            self.directions.clone()
        } else {
            Vec::new()
        };
        if reaction
            && (!self.generic.is_empty() || self.bonds.iter().any(|b| b.attachment.is_some()))
        {
            return Err(ReadError::Unsupported(
                "RXN attachment targets; use CDXML or native ReShiki",
            ));
        }
        let sanitize_file = !matches!(
            context,
            Context::Reaction {
                agent: true,
                v3000: false
            }
        );
        self.groups.reserve_coordinates(&mut self.bonds)?;
        if matches!(context, Context::Drawing) {
            self.drawing_bond_orders();
        }
        self.graph.validate().map_err(ReadError::Chemistry)?;
        let cache = self
            .graph
            .provisional_valences()
            .map_err(ReadError::Chemistry)?;
        for ((atom, props), valence) in self.graph.atoms.iter_mut().zip(&self.atoms).zip(cache) {
            if props.valence != 0 && !props.hyd_override {
                atom.no_implicit = true;
                let hs = if matches!(props.valence, -1 | 15) {
                    0
                } else {
                    props
                        .valence
                        .saturating_sub(valence.explicit_valence as i32)
                        .max(0)
                };
                atom.explicit_hydrogens = u8::try_from(hs)
                    .map_err(|_| ReadError::Unsupported("excessive explicit hydrogens"))?;
            }
        }
        let groups = std::mem::take(&mut self.groups);
        groups.apply(&mut self)?;
        if reaction && !self.generic.is_empty() {
            return Err(ReadError::Unsupported(
                "generic RXN substance groups; use CDXML or native ReShiki",
            ));
        }
        for (atom, props) in self.graph.atoms.iter().zip(&self.atoms) {
            match props.query {
                FileQuery::None => (),
                FileQuery::Number(n) if reaction && n == u32::from(atom.atomic_number) => {}
                _ => return Err(ReadError::Unsupported("substance-group query")),
            }
        }
        if self.bonds.iter().any(|b| b.unspecified || b.query != 0) {
            return Err(ReadError::Unsupported("query or unspecified bond order"));
        }
        let is_3d =
            self.positions.iter().any(|p| p.z.abs() > 1e-3) || self.marked_3d && !self.chirality;
        let conformer = stereo::wedging::Conformer {
            positions: self.positions,
            is_3d,
        };
        if is_3d {
            self.metadata = stereo::from_3d(
                &self.graph,
                &self.metadata,
                &self.directions,
                Some(&conformer),
                &stereo::SpatialAnnotations {
                    non_explicit: vec![None; self.graph.atoms.len()],
                    done: None,
                },
                stereo::SpatialOptions::default(),
            )?
            .metadata;
        } else if self.chirality {
            let drawn = stereo::from_directions(
                &self.graph,
                &self.metadata,
                &self.directions,
                Some(&conformer.positions),
                true,
            )
            .map_err(ReadError::Chemistry)?;
            self.graph = drawn.graph;
            self.metadata = drawn.metadata;
        }
        // Keep terminal stereobonds even when ambiguous allene drawings have
        // no assigned configuration, so the drawing's stereo lint can see them.
        let allene_terminals = (0..self.graph.atoms.len())
            .filter_map(|center| stereo::allene::terminals(&self.graph, center))
            .flatten()
            .collect::<std::collections::HashSet<_>>();
        for ((bond, metadata), direction) in self
            .graph
            .bonds
            .iter()
            .zip(&mut self.metadata.bonds)
            .zip(&mut self.directions)
        {
            if bond.order == 1 {
                metadata.unknown_stereo = *direction == Direction::Unknown;
                if !allene_terminals.contains(&bond.a)
                    || !matches!(*direction, Direction::Wedge | Direction::Hash)
                {
                    *direction = Direction::None;
                }
            }
        }
        // V2000 reaction agents perceive bond directions before the application's
        // sanitization pass, without the file reader's legacy stereo assignment.
        if !sanitize_file {
            let rings = crate::chemistry::rings::perceive(&self.graph, Default::default())
                .map_err(|error| sanitize::Error {
                    stage: sanitize::Stage::Rings,
                    cause: sanitize::Cause::Rings(error),
                })?;
            let geometry = stereo::detect_bond_stereo(
                &self.graph,
                &self.metadata,
                &self.directions,
                Some(&conformer.positions),
                &rings.atoms,
            )
            .map_err(ReadError::Chemistry)?;
            self.metadata = geometry.metadata;
            self.directions = geometry.directions;
        }
        let cleaned = sanitize::sanitize(&self.graph, &self.metadata, &self.directions)?;
        let geometry = if sanitize_file {
            stereo::detect_bond_stereo(
                &cleaned.graph,
                &cleaned.metadata,
                &cleaned.directions,
                Some(&conformer.positions),
                &cleaned.rings,
            )
            .map_err(ReadError::Chemistry)?
        } else {
            stereo::BondGeometry {
                metadata: cleaned.metadata.clone(),
                directions: cleaned.directions.clone(),
            }
        };
        let mut properties = perception::Properties::unspecified(&cleaned.graph);
        if !sanitize_file
            && geometry
                .metadata
                .bonds
                .iter()
                .any(|b| !b.stereo_atoms.is_empty())
        {
            properties.needs_detection = Some(true);
        }
        let mut state = perception::State {
            graph: cleaned.graph,
            metadata: geometry.metadata,
            directions: geometry.directions,
            conformer: Some(conformer.clone()),
            valences: cleaned.valences,
            conjugated: cleaned.conjugated,
            hybridizations: cleaned.hybridizations,
            rings: perception::RingCache {
                kind: perception::RingKind::Symmetric,
                atoms: cleaned.rings,
            },
            properties,
        };
        if sanitize_file {
            let queries: Vec<_> = self
                .atoms
                .iter()
                .map(|a| !matches!(a.query, FileQuery::None))
                .collect();
            state = perception::perceive_file_queries(
                &state,
                perception::Options {
                    clean: true,
                    force: true,
                    flag_possible: true,
                },
                &queries,
            )
            .map_err(ReadError::Chemistry)?;
        }
        if state.graph.atoms.iter().any(|a| a.radical_electrons > 4)
            || state
                .metadata
                .atoms
                .iter()
                .enumerate()
                .any(|(center, atom)| {
                    !stereo::allene::supported(
                        &state.graph,
                        center,
                        atom.chiral_tag,
                        atom.chiral_permutation,
                    )
                })
            || state.metadata.bonds.iter().any(|b| b.stereo > 7)
        {
            return Err(ReadError::Unsupported(
                "radical count or stereochemistry class",
            ));
        }
        let molecule = Molecule {
            rdkit_version: RDKIT_VERSION,
            ids: (1..=state.graph.atoms.len() as u64).collect(),
            positions: conformer.positions,
            state,
        };
        let superatoms = groups.superatoms(&molecule.ids)?;
        Ok(Imported {
            molecule,
            annotations: FileAnnotations {
                generic: self.generic,
                link_ends: self.link_ends,
                chemdraw_directions,
                superatoms,
                attachments: self
                    .bonds
                    .iter()
                    .filter_map(|b| b.attachment.clone())
                    .collect(),
                is_3d,
                attachment_points: self.atoms.iter().map(|a| a.attachment).collect(),
                singlets: self.atoms.iter().map(|a| a.singlet).collect(),
                dummy_labels: self.atoms.into_iter().map(|a| a.dummy_label).collect(),
                notices: self.notices,
            },
        })
    }
}

fn order(code: i32, v3000: bool) -> (u8, FileBond) {
    let kind = match code {
        1..=4 => code as u8,
        9 => 5,
        10 if v3000 => 0,
        _ => {
            return (
                0,
                FileBond {
                    unspecified: true,
                    query: code,
                    ..Default::default()
                },
            );
        }
    };
    (kind, FileBond::default())
}

fn radical(code: i32) -> Result<u8> {
    match code {
        0 => Ok(0),
        1 | 3 => Ok(2),
        2 => Ok(1),
        _ => Err(ReadError::Unsupported("radical code")),
    }
}

/// Read one strict MOL block, retaining explicit H atoms and native atom order.
/// File annotations remain separate from the chemical graph and are retained
/// for drawing reconstruction and the remaining native identifier operations.
pub fn read(text: &str) -> Result<Imported> {
    parse(text)?.finish_in(Context::Molecule)
}

pub(crate) fn read_for_drawing(text: &str) -> Result<Imported> {
    parse(text)?.finish_in(Context::Drawing)
}

fn parse(text: &str) -> Result<Parsed> {
    if text.len() > 16 * 1024 * 1024 {
        return Err(ReadError::Limit);
    }
    if text.contains('\0') {
        return Err(ReadError::Invalid {
            line: 0,
            message: "NUL in file".into(),
        });
    }
    let mut reader = Reader {
        lines: text.lines(),
        line: 0,
    };
    read_molecule(&mut reader)
}

fn read_molecule(reader: &mut Reader<'_>) -> Result<Parsed> {
    reader.next()?;
    let info = reader.next()?;
    let marked = header_dimension(info).is_some_and(|s| s.eq_ignore_ascii_case("3D"));
    let chemdraw = info.get(2..10) == Some("ChemDraw") || info.trim_start().starts_with("ChemDraw");
    reader.next()?;
    let counts = reader.next()?;
    let (n, e, version) = header_counts(reader, counts)?;
    let mut parsed = Parsed::new(marked);
    parsed.chemdraw = chemdraw;
    match version {
        "V2000" => v2000::read(reader, &mut parsed, n, e)?,
        "V3000" if n == 0 && e == 0 => v3000::read(reader, &mut parsed, true)?,
        _ => return Err(reader.invalid("Invalid version or V3000 header counts")),
    }
    Ok(parsed)
}

/// The 2D/3D code at columns 20-22 or, when leading spaces were lost, the
/// token holding it alone or after the ten-digit date and time.
fn header_dimension(info: &str) -> Option<&str> {
    let dimension = |text: &str| text.eq_ignore_ascii_case("2D") || text.eq_ignore_ascii_case("3D");
    info.get(20..22).filter(|s| dimension(s)).or_else(|| {
        info.split_ascii_whitespace().find_map(|token| {
            if dimension(token) {
                return Some(token);
            }
            let start = token.len().checked_sub(2)?;
            let code = token.get(start..).filter(|s| dimension(s))?;
            let digits = token
                .get(..start)?
                .bytes()
                .rev()
                .take_while(u8::is_ascii_digit)
                .count();
            (digits >= 10).then_some(code)
        })
    })
}

fn header_counts<'a>(r: &Reader<'_>, line: &'a str) -> Result<(usize, usize, &'a str)> {
    let fixed = (|| -> Result<_> {
        let n = r.count(r.field_integer(line, 0, 3)?, 100_000)?;
        let e = r.count(r.field_integer(line, 3, 6)?, 300_000)?;
        let version = if line.len() > 35 {
            r.field(line, 34, 39)?
        } else {
            "V2000"
        };
        Ok((n, e, version))
    })();
    if fixed
        .as_ref()
        .is_ok_and(|(_, _, version)| line.len() <= 35 || matches!(*version, "V2000" | "V3000"))
    {
        return fixed;
    }
    // Pasted text may have lost leading spaces. Restore them from the version
    // tag's column so run-together counts such as ` 99100` keep their columns,
    // then try tokens; a failed reading keeps the fixed-column result and its
    // error.
    let restored = || {
        let tag = line.find("V2000").or_else(|| line.find("V3000"))?;
        let padded = pad(line, 34_usize.checked_sub(tag)?)?;
        let n = r
            .count(r.field_integer(&padded, 0, 3).ok()?, 100_000)
            .ok()?;
        let e = r
            .count(r.field_integer(&padded, 3, 6).ok()?, 300_000)
            .ok()?;
        Some((n, e, line.get(tag..tag + 5)?))
    };
    let tokens = || {
        let mut tokens = line.split_ascii_whitespace();
        let n = r.count(r.integer(tokens.next()?).ok()?, 100_000).ok()?;
        let e = r.count(r.integer(tokens.next()?).ok()?, 300_000).ok()?;
        let version = tokens.find(|s| matches!(*s, "V2000" | "V3000"))?;
        Some((n, e, version))
    };
    restored().or_else(tokens).map_or(fixed, Ok)
}

/// `line` with `spaces` leading spaces put back, when any were lost.
fn pad(line: &str, spaces: usize) -> Option<String> {
    (spaces > 0).then(|| format!("{:spaces$}{line}", ""))
}

/// `line` with the leading spaces a paste dropped put back, found from where
/// whitespace token `token` starts against `column`, the column it belongs at.
fn restore_padding(line: &str, token: usize, column: usize) -> Option<String> {
    let space = |c: char| c.is_ascii_whitespace();
    let mut rest = line.trim_start_matches(space);
    for _ in 0..token {
        rest = rest
            .trim_start_matches(|c| !space(c))
            .trim_start_matches(space);
    }
    if rest.is_empty() {
        return None;
    }
    pad(line, column.checked_sub(line.len() - rest.len())?)
}

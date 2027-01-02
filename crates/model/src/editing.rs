use crate::document::{Document, Point};
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod arrange_tests;
#[cfg(test)]
mod coordination_tests;
#[cfg(test)]
mod nearest_tests;
#[cfg(test)]
mod preserved_selection_tests;
mod rotation;
mod table_captions;
pub use rotation::center as rotation_center;
pub mod reference;

pub const CLIPBOARD_PREFIX: &str = "RESHIKI_DRAWING_V1\n";

/// Add the chosen element from an existing atom, or join an existing endpoint.
/// Click-to-replace is separate; dragging never relabels either existing atom.
pub fn add_bonded_atom(
    source: &Document,
    start: u64,
    end: Point,
    target: Option<u64>,
    element: &str,
) -> Result<(Document, u64), String> {
    source.validate()?;
    let origin = source
        .atom(start)
        .ok_or("The starting atom is no longer available")?;
    if !end.x.is_finite() || !end.y.is_finite() || origin.position.distance(end) < 0.001 {
        return Err("Drag away from the starting atom to add a bond".into());
    }
    if let Some(id) = target {
        if id == start || source.atom(id).is_none() {
            return Err("Choose a different existing endpoint".into());
        }
    } else if element != "*" && !ELEMENTS.contains(&element) {
        return Err("Choose an element from Atoms first".into());
    }
    let mut doc = source.clone();
    let id = target.unwrap_or_else(|| doc.add_atom(element, end));
    if !doc
        .bonds
        .iter()
        .any(|b| (b.a == start && b.b == id) || (b.a == id && b.b == start))
    {
        doc.invalidate_chemistry(&[start, id]);
        doc.add_bond(start, id, 1, "plain");
    }
    let targets: Vec<_> = std::iter::once(start).chain(target).collect();
    crate::graphics::table::inherit_attachment(source, &mut doc, &[id], &targets)?;
    crate::reactions::reconcile(&mut doc)?;
    doc.validate()?;
    Ok((doc, id))
}
pub fn clipboard_json(contents: &str) -> Option<&str> {
    contents
        .strip_prefix(CLIPBOARD_PREFIX)
        .or_else(|| contents.strip_prefix("MORUNO_DRAWING_V1\n"))
}
/// Two atoms are bonded when closer than their covalent radii plus this, in
/// ångström.
pub const BOND_TOLERANCE: f64 = 0.45;

/// Covalent radii in ångström by atomic number from 1 (Cordero et al., Dalton
/// Trans. 2008, 2832; Mn, Fe and Co between their low- and high-spin values).
const COVALENT: [f64; 96] = [
    0.31, 0.28, 1.28, 0.96, 0.84, 0.76, 0.71, 0.66, 0.57, 0.58, // H–Ne
    1.66, 1.41, 1.21, 1.11, 1.07, 1.05, 1.02, 1.06, // Na–Ar
    2.03, 1.76, 1.70, 1.60, 1.53, 1.39, 1.50, 1.42, 1.38, 1.24, 1.32, 1.22, // K–Zn
    1.22, 1.20, 1.19, 1.20, 1.20, 1.16, // Ga–Kr
    2.20, 1.95, 1.90, 1.75, 1.64, 1.54, 1.47, 1.46, 1.42, 1.39, 1.45, 1.44, // Rb–Cd
    1.42, 1.39, 1.39, 1.38, 1.39, 1.40, // In–Xe
    2.44, 2.15, 2.07, 2.04, 2.03, 2.01, 1.99, 1.98, 1.98, 1.96, 1.94, 1.92, 1.92, 1.89, 1.90, 1.87,
    1.87, // Cs–Lu
    1.75, 1.70, 1.62, 1.51, 1.44, 1.41, 1.36, 1.36, 1.32, // Hf–Hg
    1.45, 1.46, 1.48, 1.40, 1.50, 1.50, // Tl–Rn
    2.60, 2.21, 2.15, 2.06, 2.00, 1.96, 1.90, 1.87, 1.80, 1.69, // Fr–Cm
];
/// The radius of heavier elements.
const DEFAULT_RADIUS: f64 = 1.5;

/// The covalent radius of a valid element symbol, in ångström.
pub fn covalent_radius(symbol: &str) -> f64 {
    ELEMENTS
        .iter()
        .position(|e| *e == symbol)
        .and_then(|i| COVALENT.get(i))
        .copied()
        .unwrap_or(DEFAULT_RADIUS)
}

pub const ELEMENTS: &[&str] = &[
    "H", "He", "Li", "Be", "B", "C", "N", "O", "F", "Ne", "Na", "Mg", "Al", "Si", "P", "S", "Cl",
    "Ar", "K", "Ca", "Sc", "Ti", "V", "Cr", "Mn", "Fe", "Co", "Ni", "Cu", "Zn", "Ga", "Ge", "As",
    "Se", "Br", "Kr", "Rb", "Sr", "Y", "Zr", "Nb", "Mo", "Tc", "Ru", "Rh", "Pd", "Ag", "Cd", "In",
    "Sn", "Sb", "Te", "I", "Xe", "Cs", "Ba", "La", "Ce", "Pr", "Nd", "Pm", "Sm", "Eu", "Gd", "Tb",
    "Dy", "Ho", "Er", "Tm", "Yb", "Lu", "Hf", "Ta", "W", "Re", "Os", "Ir", "Pt", "Au", "Hg", "Tl",
    "Pb", "Bi", "Po", "At", "Rn", "Fr", "Ra", "Ac", "Th", "Pa", "U", "Np", "Pu", "Am", "Cm", "Bk",
    "Cf", "Es", "Fm", "Md", "No", "Lr", "Rf", "Db", "Sg", "Bh", "Hs", "Mt", "Ds", "Rg", "Cn", "Nh",
    "Fl", "Mc", "Lv", "Ts", "Og",
];

#[derive(Debug, Clone, Copy)]
pub enum Transform {
    Rotate(f32),
    TiltX(f32),
    TiltY(f32),
    FlipHorizontal,
    FlipVertical,
}
#[derive(Debug, Clone, Copy)]
pub enum Arrange {
    AlignLeft,
    AlignRight,
    AlignTop,
    AlignBottom,
    AlignHorizontal,
    AlignVertical,
    DistributeHorizontal,
    DistributeVertical,
}

/// The selected part as its own document: [`crate::attachments::selection`],
/// then [`Document::expand_abbreviation_selection`].
pub fn selection(doc: &Document, ids: &[u64]) -> Document {
    selection_with_diagrams(doc, ids, &[])
}

pub(crate) fn selection_with_diagrams(
    doc: &Document,
    ids: &[u64],
    stationary: &[&crate::graphics::MoDiagram],
) -> Document {
    let mut part = selection_part(doc, ids);
    part.science = crate::science::for_figures_from(&part, &doc.science, stationary);
    part
}

/// A table carries its contents and a painted ring line carries its entire ligand.
fn transform_ids(doc: &Document, ids: &[u64]) -> Vec<u64> {
    crate::scene::ring_line_atoms(doc, ids)
        .unwrap_or_else(|| crate::graphics::table::with_contents(doc, ids))
}

/// The IDs covered by `ids` after table, generic, attachment and abbreviation
/// expansion, matching [`selection`] without cloning the drawing.
pub fn selection_ids(doc: &Document, ids: &[u64]) -> Vec<u64> {
    let ids = transform_ids(doc, ids);
    let ids = crate::generic::selection(doc, &ids);
    let ids = crate::attachments::selection(doc, &ids);
    doc.expand_abbreviation_selection(&ids)
}

fn selection_part(doc: &Document, ids: &[u64]) -> Document {
    let mut ids: HashSet<_> = selection_ids(doc, ids).into_iter().collect();
    crate::molecule_names::include_linked_annotations(doc, &mut ids);
    crate::arrow_labels::include_labels(doc, &mut ids);
    crate::shape_text::include_texts(doc, &mut ids);
    let mut part = doc.clone();
    // Calculation data is restored below only for retained orbital figures.
    part.science = Default::default();
    part.molecule_names.retain(|name| {
        ids.contains(&name.annotation) && name.atoms.iter().all(|id| ids.contains(id))
    });
    part.property_captions.retain(|link| {
        link.annotation.is_none_or(|id| ids.contains(&id))
            && link.atoms.iter().all(|id| ids.contains(id))
    });
    part.compound_numbers
        .retain(|n| ids.contains(&n.annotation) && n.atoms.iter().all(|id| ids.contains(id)));
    part.reactions
        .retain(|r| r.ids().iter().all(|id| ids.contains(id)));
    part.groups
        .retain(|g| g.members.iter().all(|id| ids.contains(id)));
    // A clip copied without both pieces of its seat comes as a loose clip.
    for seat in &mut part.seats {
        if !ids.contains(&seat.a.piece) || !ids.contains(&seat.b.piece) {
            seat.clip = None;
        }
    }
    let removed: Vec<_> = doc.object_ids().filter(|id| !ids.contains(id)).collect();
    if !removed.is_empty() {
        // Deletion records crystal bond provenance and can shorten live links.
        // Test the original links against the same set used for removal.
        let rings = crate::scene::painted_rings(doc);
        let removed = part.delete_preserving_layout(&removed);
        crate::scene::keep_released_rings(&mut part, &rings);
        part.models = doc
            .models
            .iter()
            .filter(|model| !model.linked_atoms.iter().any(|id| removed.contains(id)))
            .cloned()
            .collect();
    }
    part.depth_appearance =
        crate::depth_appearance::selection(doc, &ids.iter().copied().collect::<Vec<_>>());
    // A cycle copied without some parts draws only the ones it holds.
    crate::cycles::reconcile(&mut part);
    part
}

/// The part of `doc` that generic expansion copies: the selected components
/// with every caption, arrow link, group, scope and reaction they reference; a
/// selection that would cut one of these is an error rather than a repair, and
/// the caller has already charged the work and validated `doc`. Canvas
/// previews use it to redraw only the components they change.
pub fn preserved_expansion_selection(doc: &Document, selected: &[u64]) -> Result<Document, String> {
    expansion_selection(doc, selected, false)
}

/// A retained paint band still resolves thumbnails and linked plots against
/// the source drawing. Keep their references even if they cross the split.
pub fn drag_selection(doc: &Document, selected: &[u64]) -> Option<Document> {
    let part = expansion_selection(doc, selected, true).ok()?;
    let ids: HashSet<_> = selected.iter().copied().collect();
    (part.object_ids().count() == ids.len() && part.object_ids().all(|id| ids.contains(&id)))
        .then_some(part)
}

fn expansion_selection(
    doc: &Document,
    selected: &[u64],
    keep_plot_sources: bool,
) -> Result<Document, String> {
    let chosen = crate::generic::selection(doc, selected);
    let chosen = crate::attachments::selection(doc, &chosen);
    let mut ids: HashSet<_> = doc
        .expand_abbreviation_selection(&chosen)
        .into_iter()
        .collect();
    let unsupported = || {
        "Generic expansion requires complete selected components and native dependencies; the source drawing is retained".to_owned()
    };
    let links = doc
        .molecule_names
        .iter()
        .map(|n| (Some(n.annotation), &n.atoms))
        .chain(
            doc.property_captions
                .iter()
                .map(|l| (l.annotation, &l.atoms)),
        );
    let links = links.chain(
        doc.compound_numbers
            .iter()
            .map(|n| (Some(n.annotation), &n.atoms)),
    );
    for (annotation, atoms) in links {
        if annotation.is_some_and(|id| ids.contains(&id)) {
            ids.extend(atoms.iter().copied());
        }
        if atoms.iter().all(|id| ids.contains(id)) {
            ids.extend(annotation);
        } else if atoms.iter().any(|id| ids.contains(id)) {
            return Err(unsupported());
        }
    }
    let anchor_ids = |a: &crate::arrow_anchors::Anchor| -> Vec<u64> { a.target.atoms().collect() };
    for arrow in &doc.arrows {
        let refs: Vec<_> = arrow
            .start_anchor
            .iter()
            .chain(arrow.end_anchor.iter())
            .flat_map(anchor_ids)
            .collect();
        if ids.contains(&arrow.id) || refs.iter().any(|id| ids.contains(id)) {
            if !refs.iter().all(|id| ids.contains(id)) {
                return Err(unsupported());
            }
            ids.insert(arrow.id);
        }
    }
    // A selected label brings its arrow, then the arrow brings all its labels.
    for label in &doc.arrow_labels {
        if ids.contains(&label.annotation) {
            ids.insert(label.arrow);
        }
    }
    crate::arrow_labels::include_labels(doc, &mut ids);
    crate::shape_text::include_texts(doc, &mut ids);
    if doc
        .bonds
        .iter()
        .any(|b| ids.contains(&b.a) != ids.contains(&b.b))
        || doc
            .atoms
            .iter()
            .any(|a| ids.contains(&a.id) && a.centroid.iter().any(|id| !ids.contains(id)))
        || doc.groups.iter().any(|g| {
            g.members.iter().any(|id| ids.contains(id))
                && !g.members.iter().all(|id| ids.contains(id))
        })
        || doc.depth_appearance.iter().any(|g| {
            g.atoms.iter().any(|id| ids.contains(id)) && !g.atoms.iter().all(|id| ids.contains(id))
        })
        || doc.ring_fills.iter().any(|g| {
            g.atoms.iter().any(|id| ids.contains(id)) && !g.atoms.iter().all(|id| ids.contains(id))
        })
        || doc.reactions.iter().any(|r| {
            let refs = r.ids();
            refs.iter().any(|id| ids.contains(id)) && !refs.iter().all(|id| ids.contains(id))
        })
    {
        return Err(unsupported());
    }
    // Reserve source-sized buffers for a dense selection; sparse previews keep
    // storage proportional to the objects they retain. Unknown selection IDs
    // affect this allocation hint only, never the inclusion predicates.
    let object_count =
        doc.atoms.len() + doc.annotations.len() + doc.arrows.len() + doc.graphics.len();
    let dense = ids.len() >= object_count.div_ceil(2);
    fn filtered_clone<T: Clone>(
        items: &[T],
        dense: bool,
        mut keep: impl FnMut(&T) -> bool,
    ) -> Vec<T> {
        let chosen = items.iter().filter(|item| keep(item)).cloned();
        if dense {
            let mut result = Vec::with_capacity(items.len());
            result.extend(chosen);
            result
        } else {
            chosen.collect()
        }
    }

    // A preview usually extracts one small component from a large drawing.
    // Clone only retained objects, rather than cloning and dropping the rest.
    let mut part = Document {
        atoms: filtered_clone(&doc.atoms, dense, |a| ids.contains(&a.id)),
        bonds: filtered_clone(&doc.bonds, dense, |b| {
            ids.contains(&b.a) && ids.contains(&b.b)
        }),
        annotations: filtered_clone(&doc.annotations, dense, |a| ids.contains(&a.id)),
        arrows: filtered_clone(&doc.arrows, dense, |a| ids.contains(&a.id)),
        graphics: filtered_clone(&doc.graphics, dense, |g| ids.contains(&g.id)),
        generic: doc.generic.clone(),
        canvas_theme: doc.canvas_theme,
        color_theme: doc.color_theme,
        custom_theme: doc.custom_theme.clone(),
        drawing_style: doc.drawing_style.clone(),
        page_layout: doc.page_layout.clone(),
        abbreviations: filtered_clone(&doc.abbreviations, dense, |g| {
            g.members.iter().all(|id| ids.contains(id))
        }),
        atom_labels: doc.atom_labels.clone(),
        ring_fills: filtered_clone(&doc.ring_fills, dense, |g| {
            g.atoms.iter().all(|id| ids.contains(id))
        }),
        highlight_style: doc.highlight_style,
        depth_appearance: filtered_clone(&doc.depth_appearance, dense, |g| {
            g.atoms.iter().all(|id| ids.contains(id))
        }),
        version: doc.version,
        molecule_names: filtered_clone(&doc.molecule_names, dense, |n| {
            ids.contains(&n.annotation) && n.atoms.iter().all(|id| ids.contains(id))
        }),
        property_captions: filtered_clone(&doc.property_captions, dense, |n| {
            n.annotation.is_none_or(|id| ids.contains(&id))
                && n.atoms.iter().all(|id| ids.contains(id))
        }),
        compound_numbers: filtered_clone(&doc.compound_numbers, dense, |n| {
            ids.contains(&n.annotation) && n.atoms.iter().all(|id| ids.contains(id))
        }),
        arrow_labels: filtered_clone(&doc.arrow_labels, dense, |l| {
            ids.contains(&l.arrow) && ids.contains(&l.annotation)
        }),
        groups: filtered_clone(&doc.groups, dense, |g| {
            g.members.iter().all(|id| ids.contains(id))
        }),
        reactions: filtered_clone(&doc.reactions, dense, |r| {
            r.ids().iter().all(|id| ids.contains(id))
        }),
        models: filtered_clone(&doc.models, dense, |m| {
            m.linked_ids(doc).iter().all(|id| ids.contains(id))
        }),
        recent_colors: doc.recent_colors.clone(),
        piece_definitions: doc.piece_definitions.clone(),
        on_other_canvas: doc.on_other_canvas.clone(),
        seats: doc.seats.clone(),
        science: doc.science.clone(),
        calc_level: doc.calc_level.clone(),
    };
    if !keep_plot_sources {
        for mo in part.graphics.iter_mut().filter_map(|g| g.mo.as_deref_mut()) {
            if mo.molecule.is_some_and(|id| !ids.contains(&id)) {
                mo.molecule = None;
                mo.linked = false;
            }
        }
        for profile in part
            .graphics
            .iter_mut()
            .filter_map(|g| g.energy_profile.as_deref_mut())
        {
            if profile.source_ids().any(|id| !ids.contains(&id)) {
                profile.unlink();
            }
        }
    }
    crate::science::prune(&mut part);
    part.generic.alternatives.retain(|a| ids.contains(&a.atom));
    part.generic.links.retain(|a| ids.contains(&a.atom));
    part.generic.repeats.retain(|r| {
        r.members.iter().all(|id| ids.contains(id))
            && r.crossings
                .iter()
                .all(|c| ids.contains(&c.inside) && ids.contains(&c.outside))
            && r.bracket.is_none_or(|id| ids.contains(&id))
            && r.bracket_objects.iter().all(|id| ids.contains(id))
    });
    Ok(part)
}

/// The atoms a chemistry analysis of `selected` covers: any selected
/// abbreviation member pulls in its whole abbreviation, in document order.
pub fn analysis_atoms(doc: &Document, selected: &[u64]) -> Vec<u64> {
    let ids: HashSet<_> = doc
        .expand_abbreviation_selection(selected)
        .into_iter()
        .collect();
    doc.atoms
        .iter()
        .filter(|a| ids.contains(&a.id))
        .map(|a| a.id)
        .collect()
}

/// The fragment analyzed for `atoms`, without cached computed labels. Cut
/// covalent bonds are capped with hydrogens. Atoms with a fixed hydrogen
/// count, such as an imported ChemDraw label, get explicit ones, so the open
/// valences do not read as radicals while intended radicals stay.
pub fn analysis_document(doc: &Document, atoms: &[u64]) -> Document {
    analysis_fragment(doc, atoms).document
}

/// Keep the original hydrogen counts at cut bonds. A complete analysis uses the
/// capped fragment, but its artificial hydrogens are never part of a drawn mass.
pub struct AnalysisFragment {
    pub document: Document,
    /// Fragment atom index and original explicit H count, for changed atoms only.
    pub uncapped_h: Vec<(usize, u32)>,
}

impl From<Document> for AnalysisFragment {
    fn from(document: Document) -> Self {
        Self {
            document,
            uncapped_h: Vec::new(),
        }
    }
}

pub fn analysis_fragment(doc: &Document, atoms: &[u64]) -> AnalysisFragment {
    let mut part = selection_part(doc, atoms);
    crate::atom_labels::clear_computed(&mut part);
    let kept: HashSet<_> = part.atoms.iter().map(|a| a.id).collect();
    // Twice the valence `b` gives `atom`, as in the chemistry graph: a
    // dative bond gives none to its donor `a`, a hydrogen bond none at all.
    let twice = |b: &crate::document::Bond, atom: u64| match b.order {
        1..=3 => u32::from(b.order) * 2,
        4 | 7 => 3,
        5 if atom == b.b => 2,
        6 => 8,
        _ => 0,
    };
    let number = |symbol: &str| {
        crate::chemistry::ELEMENTS
            .iter()
            .position(|e| e.symbol == symbol)
    };
    let metals: HashSet<u64> = doc
        .atoms
        .iter()
        .filter(|a| {
            number(&a.element).is_some_and(
                |n| !matches!(n, 0..=2 | 5..=10 | 14..=18 | 33..=36 | 52..=54 | 85..=86),
            )
        })
        .map(|a| a.id)
        .collect();
    // Per kept atom: twice the valence kept and cut (`None` when a cut bond
    // is aromatic, which has no whole valence), and whether a single bond to
    // a metal is cut or kept.
    #[derive(Default)]
    struct Valence {
        kept: u32,
        cut: Option<u32>,
        metal_cut: bool,
        metal_kept: bool,
    }
    let mut valence: HashMap<u64, Valence> = HashMap::new();
    let distance_atoms = crate::models3d::crystal::analysis_atoms(doc);
    for b in &doc.bonds {
        if distance_atoms.contains(&b.a) || distance_atoms.contains(&b.b) {
            continue;
        }
        for (atom, other) in [(b.a, b.b), (b.b, b.a)] {
            if !kept.contains(&atom) {
                continue;
            }
            let entry = valence.entry(atom).or_insert_with(|| Valence {
                cut: Some(0),
                ..Default::default()
            });
            let to_metal = b.order == 1 && metals.contains(&other);
            if kept.contains(&other) {
                entry.kept += twice(b, atom);
                entry.metal_kept |= to_metal;
            } else {
                let cut = (!matches!(b.order, 4 | 7)).then(|| twice(b, atom));
                entry.cut = entry.cut.zip(cut).map(|(sum, cut)| sum + cut);
                entry.metal_cut |= to_metal;
            }
        }
    }
    let mut uncapped_h = Vec::new();
    for (index, atom) in part
        .atoms
        .iter_mut()
        .enumerate()
        .filter(|(_, a)| a.no_implicit)
    {
        let Some(v) = valence.get(&atom.id).filter(|v| v.cut != Some(0)) else {
            continue;
        };
        // RDKit's largest valence for the charge-adjusted element; -1 (any)
        // for metals.
        let largest = number(&atom.element)
            .and_then(|n| usize::try_from(n as i32 - atom.charge).ok())
            .and_then(|n| crate::chemistry::ELEMENTS.get(n))
            .and_then(|e| e.valences.last())
            .map_or(-1, |v| *v);
        let fits = |kept: u32, cut: u32| {
            largest < 0 || (kept + cut) / 2 + atom.explicit_h <= largest as u32
        };
        let (mut kept, Some(mut cut)) = (v.kept, v.cut) else {
            atom.no_implicit = false;
            continue;
        };
        // Preparation turns one single bond from a non-metal that exceeds its
        // valence to a metal dative, taking no valence from the non-metal.
        if !fits(kept, cut) && !metals.contains(&atom.id) {
            if v.metal_cut {
                cut -= 2;
            } else if v.metal_kept {
                kept -= 2;
            }
        }
        if fits(kept, cut) {
            if cut >= 2 {
                uncapped_h.push((index, atom.explicit_h));
                atom.explicit_h += cut / 2;
            }
        } else {
            // Preparation reinterprets other atoms that would exceed their
            // valence, such as a neutral nitro N, so they recalculate.
            atom.no_implicit = false;
        }
    }
    AnalysisFragment {
        document: part,
        uncapped_h,
    }
}

/// Insert `source` at `offset` under new IDs and return the inserted IDs.
///
/// IDs are assigned sequentially from `doc.next_id()`: first to
/// `source.all_ids()`, then to the source group IDs. The returned IDs are the
/// inserted part's [`Document::all_ids`], the source `all_ids()` order
/// remapped, so the remap is `zip(source.all_ids(), returned)`. On failure
/// nothing is inserted and the result is empty.
/// Copy `ids` within the same drawing (Duplicate, or a Command-drag): unlike
/// a paste, copied spectra keep their molecule links.
pub fn duplicate(doc: &mut Document, ids: &[u64], offset: Point) -> Vec<u64> {
    let part = selection(doc, ids);
    let copy = append(doc, &part, offset);
    let links = part
        .graphics
        .iter()
        .filter_map(|g| Some(g.uv.as_deref()?.attachment));
    let copies = doc
        .graphics
        .iter_mut()
        .filter(|g| copy.contains(&g.id))
        .filter_map(|g| g.uv.as_deref_mut());
    for (copied, link) in copies.zip(links) {
        copied.attachment = link;
    }
    copy
}

pub fn append(doc: &mut Document, source: &Document, offset: Point) -> Vec<u64> {
    append_in_mode(doc, source, offset, AppendMode::Ordinary)
}
/// Paste an existing drawing with ordinary ID, appearance and stereo-group
/// remapping, preserving its geometry apart from the common translation.
/// Linked constraints run only when the host subsequently makes a real edit.
pub fn append_preserving_layout(doc: &mut Document, source: &Document, offset: Point) -> Vec<u64> {
    append_in_mode(doc, source, offset, AppendMode::PreserveLayout)
}
fn append_in_mode(
    doc: &mut Document,
    source: &Document,
    offset: Point,
    mode: AppendMode,
) -> Vec<u64> {
    if doc.validate().is_err() {
        return vec![];
    }
    append_to_valid_host(doc, source, offset, mode)
}

/// A borrowed host drawing checked at the start of ring or template placement.
/// A posed fragment still needs its own validation after scaling or rotation.
#[derive(Clone, Copy)]
pub(crate) struct PlacementHost<'a>(&'a Document);

impl<'a> PlacementHost<'a> {
    pub(crate) fn new(doc: &'a Document) -> Result<Self, String> {
        doc.validate()?;
        Ok(Self(doc))
    }

    pub(crate) fn document(self) -> &'a Document {
        self.0
    }

    pub(crate) fn append(self, source: &Document, offset: Point) -> (Document, Vec<u64>) {
        let mut result = self.0.clone();
        let ids = append_to_valid_host(&mut result, source, offset, AppendMode::Ordinary);
        (result, ids)
    }
}

fn append_to_valid_host(
    doc: &mut Document,
    source: &Document,
    offset: Point,
    mode: AppendMode,
) -> Vec<u64> {
    if source.validate().is_err() || !offset.x.is_finite() || !offset.y.is_finite() {
        return vec![];
    }
    let Some((part, _mapping, ids)) = mapped_append_part(doc, source, offset, mode) else {
        return vec![];
    };
    extend_append_part(doc, part);
    if matches!(mode, AppendMode::Ordinary) {
        crate::arrow_anchors::reconcile(doc);
    }
    ids
}
/// A remapped fragment, its source-to-inserted ID map, and inserted object IDs.
type MappedAppendPart = (Document, HashMap<u64, u64>, Vec<u64>);

#[derive(Clone, Copy)]
enum AppendMode {
    Ordinary,
    PreserveLayout,
    Preserved,
}
/// Remaps a generic expansion product into `doc`'s IDs, translated by `offset`
/// and otherwise exactly as stored (no display defaults copied, no arrow
/// reconciliation), and rejects a product whose label or drawing defaults
/// differ from `doc`; the caller charges the work and certifies the result
/// before appending it.
pub(crate) fn preserved_append_part(
    doc: &Document,
    source: &Document,
    offset: Point,
) -> Result<MappedAppendPart, String> {
    if source.atom_labels != doc.atom_labels
        || source.drawing_style != doc.drawing_style
        || source.highlight_style != doc.highlight_style
        || !offset.x.is_finite()
        || !offset.y.is_finite()
    {
        return Err("Prepared insertion would change source drawing defaults".into());
    }
    mapped_append_part(doc, source, offset, AppendMode::Preserved)
        .ok_or_else(|| "Could not remap a prepared expansion tile".into())
}
fn mapped_append_part(
    doc: &Document,
    source: &Document,
    offset: Point,
    mode: AppendMode,
) -> Option<MappedAppendPart> {
    let first = doc.next_id();
    let mapping: Option<HashMap<_, _>> = source
        .all_ids()
        .into_iter()
        .chain(source.groups.iter().map(|g| g.id))
        .enumerate()
        .map(|(i, id)| {
            first
                .checked_add(i as u64)
                .filter(|next| *next < u64::MAX)
                .map(|next| (id, next))
        })
        .collect();
    let mapping = mapping?;
    let mut part = source.clone();
    if matches!(mode, AppendMode::Ordinary | AppendMode::PreserveLayout) {
        crate::highlights::preserve_style(&mut part, doc.highlight_style);
        crate::stereo_groups::renumber_incoming(doc, &mut part.atoms);
        for profile in part
            .graphics
            .iter_mut()
            .filter_map(|g| g.energy_profile.as_deref_mut())
        {
            if !profile.source_available(source) {
                profile.unlink();
            }
        }
    }
    remap_ids(&mut part, &mapping)?;
    for a in &mut part.atoms {
        // A pasted fragment keeps its source appearance when document defaults differ.
        if matches!(mode, AppendMode::Ordinary | AppendMode::PreserveLayout)
            && source.atom_labels != doc.atom_labels
        {
            a.display.carbons.get_or_insert(source.atom_labels.carbons);
            a.display
                .hydrogens
                .get_or_insert(source.atom_labels.hydrogens);
            a.display
                .mapping
                .show
                .get_or_insert(source.atom_labels.maps);
            a.display
                .stereo
                .show
                .get_or_insert(source.atom_labels.stereo);
            a.display
                .stereo_group
                .show
                .get_or_insert(source.atom_labels.stereo_groups);
        }
        a.position = a.position.offset(offset.x, offset.y);
    }
    if matches!(mode, AppendMode::Ordinary | AppendMode::PreserveLayout)
        && source.atom_labels.stereo != doc.atom_labels.stereo
    {
        for b in &mut part.bonds {
            b.indicator.show.get_or_insert(source.atom_labels.stereo);
        }
    }
    for a in &mut part.annotations {
        a.position = a.position.offset(offset.x, offset.y);
    }
    for a in &mut part.arrows {
        if matches!(mode, AppendMode::Ordinary) {
            a.map_points(|p| p.offset(offset.x, offset.y));
        } else {
            // A common translation preserves an absent legacy control; the
            // ordinary transform method deliberately materializes that bend.
            a.start = a.start.offset(offset.x, offset.y);
            a.end = a.end.offset(offset.x, offset.y);
            a.control = a.control.map(|p| p.offset(offset.x, offset.y));
            a.cubic = a.cubic.map(|v| v.map(|p| p.offset(offset.x, offset.y)));
            for node in &mut a.nodes {
                node.point = node.point.offset(offset.x, offset.y);
                node.controls = node.controls.map(|p| p.offset(offset.x, offset.y));
            }
        }
    }
    for g in &mut part.graphics {
        g.origin = g.origin.offset(offset.x, offset.y);
    }
    let ids = part.all_ids();
    Some((part, mapping, ids))
}
/// Renames every object and group ID that `doc` stores or refers to; `None`
/// when one has no entry in `mapping`. The destructure names every field, so
/// a new collection does not compile until its IDs are handled here.
pub(crate) fn remap_ids(doc: &mut Document, mapping: &HashMap<u64, u64>) -> Option<()> {
    crate::models3d::surface::keep_signed(doc, |doc| rename_ids(doc, mapping))
}

fn rename_ids(doc: &mut Document, mapping: &HashMap<u64, u64>) -> Option<()> {
    let Document {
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
        seats,
        science,
        calc_level: _,
    } = doc;
    let map = |id: &mut u64| {
        *id = *mapping.get(id)?;
        Some(())
    };
    generic.remap(mapping)?;
    for a in atoms {
        map(&mut a.id)?;
        a.centroid.iter_mut().try_for_each(map)?;
        if let Some(s) = &mut a.stereo {
            s.neighbors.iter_mut().try_for_each(map)?;
        }
    }
    for b in bonds {
        map(&mut b.a)?;
        map(&mut b.b)?;
        b.stereo_atoms.iter_mut().try_for_each(map)?;
    }
    for a in annotations {
        map(&mut a.id)?;
    }
    for name in molecule_names {
        map(&mut name.annotation)?;
        name.atoms.iter_mut().try_for_each(map)?;
    }
    for link in property_captions {
        link.annotation.iter_mut().try_for_each(map)?;
        link.atoms.iter_mut().try_for_each(map)?;
    }
    for link in compound_numbers {
        map(&mut link.annotation)?;
        link.atoms.iter_mut().try_for_each(map)?;
    }
    for a in arrows {
        map(&mut a.id)?;
        crate::arrow_anchors::remap(a, mapping);
    }
    for label in arrow_labels {
        map(&mut label.arrow)?;
        map(&mut label.annotation)?;
    }
    for g in graphics {
        map(&mut g.id)?;
        crate::leaders::remap(g, mapping);
        crate::cycles::remap(g, mapping);
        crate::graphics::table::remap(g, mapping)?;
        if let Some(mo) = &mut g.mo {
            mo.molecule = mo.molecule.and_then(|id| mapping.get(&id).copied());
            if mo.molecule.is_none() {
                mo.linked = false;
            }
        }
        if let Some(profile) = &mut g.energy_profile {
            if profile.source_ids().any(|id| !mapping.contains_key(&id)) {
                profile.unlink();
            } else {
                for id in profile.source_ids_mut() {
                    map(id)?;
                }
            }
        }
        if let Some(text) = &mut g.text {
            map(text)?;
        }
        // A partial copy loses members, so the copy is no longer rebuilt.
        if let Some(uv) = &mut g.uv {
            uv.members = uv
                .members
                .iter()
                .filter_map(|id| mapping.get(id).copied())
                .collect();
        }
    }
    for seat in seats {
        map(&mut seat.a.piece)?;
        map(&mut seat.b.piece)?;
        if let Some(clip) = &mut seat.clip {
            map(clip)?;
        }
    }
    for g in groups {
        map(&mut g.id)?;
        g.members.iter_mut().try_for_each(map)?;
        // A layout's order names its units; ones not copied drop out.
        if let Some(layout) = &mut g.layout {
            layout.order = layout
                .order
                .iter()
                .filter_map(|id| mapping.get(id).copied())
                .collect();
        }
    }
    for group in abbreviations {
        map(&mut group.anchor)?;
        group.exit.iter_mut().try_for_each(map)?;
        group.members.iter_mut().try_for_each(map)?;
    }
    for fill in ring_fills {
        fill.atoms.iter_mut().try_for_each(map)?;
    }
    for reaction in reactions {
        reaction.remap(mapping)?;
    }
    for model in models {
        model.remap(mapping)?;
    }
    // An atom outside the mapping is gone, as after a delete.
    for attachment in &mut science.attachments {
        for atom in &mut attachment.atoms {
            *atom = atom.and_then(|id| mapping.get(&id).copied());
        }
    }
    for stored in &mut science.results {
        let arrow = stored
            .result
            .run
            .as_ref()
            .and_then(|run| run.transition_state.as_ref())
            .and_then(|search| search.arrow);
        if let Some(arrow) = arrow
            && mapping.get(&arrow).copied() != Some(arrow)
            && let Some(search) = std::sync::Arc::make_mut(&mut stored.result)
                .run
                .as_mut()
                .and_then(|run| run.transition_state.as_mut())
        {
            search.arrow = mapping.get(&arrow).copied();
        }
    }
    *depth_appearance = crate::depth_appearance::remap(depth_appearance, mapping);
    Some(())
}
pub(crate) fn extend_append_part(doc: &mut Document, mut part: Document) {
    // A pasted spectrum is detached: in another drawing its attachment ID
    // means another molecule. Duplicate restores the link it copied.
    for uv in part.graphics.iter_mut().filter_map(|g| g.uv.as_deref_mut()) {
        uv.attachment = None;
    }
    if part.has_smarts() {
        doc.require_version(crate::document::SMARTS_QUERIES);
    }
    doc.atoms.extend(part.atoms);
    doc.bonds.extend(part.bonds);
    doc.annotations.extend(part.annotations);
    doc.molecule_names.extend(part.molecule_names);
    doc.property_captions.extend(part.property_captions);
    doc.compound_numbers.extend(part.compound_numbers);
    doc.arrows.extend(part.arrows);
    doc.arrow_labels.extend(part.arrow_labels);
    if doc.arrow_labels.iter().any(|label| label.gap.is_some()) {
        doc.require_version(crate::document::ARROW_LABEL_GAPS);
    }
    let inserted_graphics = doc.graphics.len();
    doc.graphics.extend(part.graphics);
    doc.seats.extend(part.seats);
    doc.groups.extend(part.groups);
    doc.abbreviations.extend(part.abbreviations);
    doc.reactions.extend(part.reactions);
    doc.ring_fills.extend(part.ring_fills);
    doc.depth_appearance.extend(part.depth_appearance);
    doc.generic.extend(part.generic);
    // An insertion that would pass the calculation budget comes without
    // its calculation data.
    let mut science = doc.science.clone();
    let attachments = science.extend(part.science);
    let kept = science.check_budget().is_ok();
    if kept {
        doc.science = science;
    }
    // A placed orbital diagram or path animation names its result's attachment. Without the
    // calculation data it names none (0), so it reads as Outdated.
    for graphic in doc.graphics.iter_mut().skip(inserted_graphics) {
        if let Some(link) = graphic.path_link_mut() {
            link.attachment = attachments
                .get(&link.attachment)
                .copied()
                .filter(|_| kept)
                .unwrap_or(0);
        }
    }
    if !part.models.is_empty() {
        doc.models.extend(part.models);
        crate::models3d::require_version(doc);
    }
    crate::models3d::crystal::require_distance_version(doc);
    if crate::rear_opacity::present(doc) {
        doc.require_version(crate::document::REAR_OPACITY);
    }
    if !doc.reactions.is_empty() {
        doc.require_version(crate::document::REACTIONS);
    }
    if doc.abbreviations.iter().any(|group| group.exit.is_some()) {
        doc.require_version(crate::document::RESIDUE_GROUPS);
    } else if !doc.abbreviations.is_empty() {
        doc.require_version(crate::document::ABBREVIATION_EDITING);
    }
}

fn point_bounds(doc: &Document, ids: &[u64]) -> Option<(Point, Point)> {
    let points = doc
        .atoms
        .iter()
        .filter(|a| ids.contains(&a.id) && doc.atom_visible(a.id))
        .map(|a| a.position)
        .chain(
            doc.annotations
                .iter()
                .filter(|a| ids.contains(&a.id))
                .flat_map(|a| a.corners()),
        )
        .chain(
            doc.arrows
                .iter()
                .filter(|a| ids.contains(&a.id))
                .flat_map(|a| [a.start, a.end]),
        )
        .chain(
            doc.graphics
                .iter()
                .filter(|g| ids.contains(&g.id))
                .flat_map(|g| {
                    let (lo, hi) = g.bounds_with_text_style(&doc.drawing_style.text_style());
                    [lo, hi]
                }),
        );
    points.fold(None, |bounds, p| {
        Some(match bounds {
            None => (p, p),
            Some((lo, hi)) => (
                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
            ),
        })
    })
}
pub fn center(doc: &Document, ids: &[u64]) -> Point {
    point_bounds(doc, ids)
        .map(|(lo, hi)| Point::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0))
        .unwrap_or_default()
}

pub fn transform(doc: &mut Document, ids: &[u64], transform: Transform) {
    let ids = transform_ids(doc, ids);
    let ids = ids.as_slice();
    if let Transform::TiltX(degrees) | Transform::TiltY(degrees) = transform {
        crate::projection::tilt(doc, ids, degrees, matches!(transform, Transform::TiltX(_)));
        return;
    }
    let fitted = crate::cycles::has_fits(doc).then(|| doc.clone());
    let center = if matches!(transform, Transform::Rotate(_)) {
        let Some(center) = rotation_center(doc, ids) else {
            return;
        };
        center
    } else {
        let references = crate::graphics::table::reference_ids(doc, ids);
        center(doc, &references)
    };
    let vector = |p: Point| {
        let (x, y) = (p.x, p.y);
        let (x, y) = match transform {
            Transform::Rotate(degrees) => {
                let (s, c) = degrees.to_radians().sin_cos();
                (x * c - y * s, x * s + y * c)
            }
            Transform::FlipHorizontal => (-x, y),
            Transform::FlipVertical => (x, -y),
            Transform::TiltX(_) | Transform::TiltY(_) => (x, y),
        };
        Point::new(x, y)
    };
    let convert = |p: Point| {
        let p = vector(Point::new(p.x - center.x, p.y - center.y));
        center.offset(p.x, p.y)
    };
    transform_display(doc, ids, vector);
    map_positions(doc, ids, convert, vector);
    if let Some(before) = fitted {
        crate::cycles::fit_transformed(&before, doc, ids);
    }
}

/// Uniform, orientation-preserving transform used by the selection handles.
pub fn transform_about(doc: &mut Document, ids: &[u64], pivot: Point, scale: f32, degrees: f32) {
    let ids = transform_ids(doc, ids);
    let ids = ids.as_slice();
    if !scale.is_finite()
        || scale <= 0.0
        || !degrees.is_finite()
        || (scale == 1.0 && degrees == 0.0)
    {
        return;
    }
    let fitted = crate::cycles::has_fits(doc).then(|| doc.clone());
    if scale != 1. {
        // A bond's opposite corner can be its fixed endpoint. Scale about
        // that site in XYZ so resizing a substituent keeps its ring planar.
        let pivot_z = match ids {
            [a, b] if doc.bond_between(*a, *b).is_some() => ids
                .iter()
                .filter_map(|id| doc.atom(*id))
                .find(|atom| atom.position == pivot)
                .map_or(0., |atom| atom.depth),
            _ => 0.,
        };
        for atom in &mut doc.atoms {
            if ids.contains(&atom.id) {
                atom.depth = pivot_z + (atom.depth - pivot_z) * scale;
            }
        }
        for graphic in &mut doc.graphics {
            if ids.contains(&graphic.id) {
                graphic.depth = graphic.depth.map(|z| z * scale);
            }
        }
    }
    let (s, c) = degrees.to_radians().sin_cos();
    let vector = |p: Point| {
        let (x, y) = (p.x * scale, p.y * scale);
        Point::new(x * c - y * s, x * s + y * c)
    };
    transform_display(doc, ids, vector);
    map_positions(
        doc,
        ids,
        |p| {
            let p = vector(Point::new(p.x - pivot.x, p.y - pivot.y));
            pivot.offset(p.x, p.y)
        },
        vector,
    );
    if let Some(before) = fitted {
        crate::cycles::fit_transformed(&before, doc, ids);
    }
}

/// What a planar transform does to the drawing beyond moving atoms, given
/// its linear part `vector`: fixed hydrogens, the offsets of atom numbers,
/// stereo and map labels, marks and bond indicators turn with it, and a
/// reflection swaps wedges and hashes and puts each double bond's second
/// line on the other side, so the configuration stays as drawn. The Flip
/// tool and Compare's lined-up view both use it.
pub fn transform_display(doc: &mut Document, ids: &[u64], vector: impl Fn(Point) -> Point) {
    let ids = crate::graphics::table::with_contents(doc, ids);
    let ids = ids.as_slice();
    transform_hydrogen_positions(doc, ids, &vector);
    let (x, y) = (vector(Point::new(1., 0.)), vector(Point::new(0., 1.)));
    let mirrored = x.x * y.y - x.y * y.x < 0.;
    let ids: HashSet<_> = doc.expand_abbreviation_selection(ids).into_iter().collect();
    let mut reflected_centers = HashSet::new();
    for a in &mut doc.atoms {
        if !ids.contains(&a.id) {
            continue;
        }
        if mirrored
            && let Some(stereo) = &a.stereo
            && stereo.coordination().is_some()
            && stereo.neighbors.iter().all(|id| ids.contains(id))
        {
            reflected_centers.insert(a.id);
        }
        for offset in [
            a.display.number.as_mut().and_then(|n| n.offset.as_mut()),
            a.display.stereo.offset.as_mut(),
            a.display.stereo_group.offset.as_mut(),
            a.display.mapping.offset.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            *offset = vector(*offset);
        }
        for mark in &mut a.marks {
            let before = mark.offset;
            mark.offset = vector(mark.offset);
            // Lone pairs turn with the molecule; charges stay upright.
            if matches!(
                mark.kind,
                crate::scientific::MarkKind::LonePair | crate::scientific::MarkKind::LonePairBar
            ) {
                let direction = |p: Point| p.y.atan2(p.x).to_degrees();
                mark.angle = if before.x.hypot(before.y) > 1e-6
                    && mark.offset.x.hypot(mark.offset.y) > 1e-6
                {
                    // Keep the pair's turn from its atom-to-mark direction,
                    // so unequal stretching leaves it across that direction.
                    let turn = mark.angle - direction(before);
                    direction(mark.offset) + if mirrored { -turn } else { turn }
                } else {
                    let (s, c) = mark.angle.to_radians().sin_cos();
                    direction(vector(Point::new(c, s)))
                }
                .rem_euclid(360.);
            }
        }
    }
    for b in &mut doc.bonds {
        if !(ids.contains(&b.a) && ids.contains(&b.b)) {
            continue;
        }
        if let Some(offset) = &mut b.indicator.offset {
            *offset = vector(*offset);
        }
        if mirrored {
            b.double_position = b.double_position.reversed();
            if b.projection {
                // A reflected coordination sphere also turns through the
                // page. Keep the dative donor and narrow end unchanged.
                let tip = if b.narrowed_at_acceptor() { b.b } else { b.a };
                if reflected_centers.contains(&tip) {
                    b.display = match b.display.as_str() {
                        "wedge" => "hash",
                        "hash" => "wedge",
                        "wedge_end" => "hash_end",
                        "hash_end" => "wedge_end",
                        _ => continue,
                    }
                    .into();
                }
            } else {
                b.display = match (b.order, b.display.as_str()) {
                    (1, "wedge") => "hash",
                    (1, "hash") => "wedge",
                    (1, "hollow_wedge" | "bold") => "hashed",
                    (1, "hashed") => "hollow_wedge",
                    (_, other) => other,
                }
                .into();
            }
        }
    }
}

/// Fixed appendages follow planar rotation/reflection while text stays upright.
/// Choose the nearest supported cardinal direction; exact diagonals use X.
/// Run before mapping positions so attached-arrow clearance sees the final ink.
fn transform_hydrogen_positions(doc: &mut Document, ids: &[u64], vector: impl Fn(Point) -> Point) {
    use crate::atom_labels::HydrogenPosition as H;
    let ids: HashSet<_> = doc.expand_abbreviation_selection(ids).into_iter().collect();
    for atom in &mut doc.atoms {
        if !ids.contains(&atom.id) {
            continue;
        }
        let direction = match atom.display.hydrogen_position {
            H::Auto => continue,
            H::Left => Point::new(-1., 0.),
            H::Right => Point::new(1., 0.),
            H::Above => Point::new(0., -1.),
            H::Below => Point::new(0., 1.),
        };
        let p = vector(direction);
        if !p.x.is_finite() || !p.y.is_finite() || (p.x == 0. && p.y == 0.) {
            continue;
        }
        atom.display.hydrogen_position = if p.x.abs() >= p.y.abs() {
            if p.x < 0. { H::Left } else { H::Right }
        } else if p.y < 0. {
            H::Above
        } else {
            H::Below
        };
    }
}

/// Stretch the drawing in its plane without reflecting atoms or resizing text.
/// Projection depth stays unchanged: this changes X/Y, not the Z axis.
pub fn scale_axes_about(doc: &mut Document, ids: &[u64], pivot: Point, x: f32, y: f32) {
    let ids = transform_ids(doc, ids);
    let ids = ids.as_slice();
    if !x.is_finite()
        || !y.is_finite()
        || x <= 0.
        || y <= 0.
        || !pivot.x.is_finite()
        || !pivot.y.is_finite()
        || (x == 1. && y == 1.)
    {
        return;
    }
    let fitted = crate::cycles::has_fits(doc).then(|| doc.clone());
    let vector = |p: Point| Point::new(p.x * x, p.y * y);
    transform_display(doc, ids, vector);
    map_positions(
        doc,
        ids,
        |p| {
            let p = vector(Point::new(p.x - pivot.x, p.y - pivot.y));
            pivot.offset(p.x, p.y)
        },
        vector,
    );
    // Even a whole sphere can lose its readable angles under a stretch.
    // Keep the assignment and repaint depth only where it can still be shown.
    if x != y {
        let moved = doc.abbreviation_selection_set(ids);
        crate::chemistry::document::project_coordination_matching(doc, |id| moved.contains(&id));
    }
    if let Some(before) = fitted {
        crate::cycles::fit_transformed(&before, doc, ids);
    }
}

/// Whether `ids` holds nothing but text. Such text turns with a transform;
/// mixed with other objects, upright text stays upright and turned text
/// turns about its centre.
pub(crate) fn only_text(doc: &Document, ids: &HashSet<u64>) -> bool {
    ids.iter()
        .all(|id| doc.annotations.iter().any(|a| a.id == *id))
}

fn map_positions(
    doc: &mut Document,
    ids: &[u64],
    convert: impl Fn(Point) -> Point,
    vector: impl Fn(Point) -> Point,
) {
    let ids: HashSet<_> = doc.expand_abbreviation_selection(ids).into_iter().collect();
    // Capture the cell's derived wrapping before its frame moves. A table's
    // upright captions move by their ink centres, rather than sending their
    // insertion points to the opposite clip edge during a flip or half-turn.
    let captions = table_captions::Positions::new(doc, &ids);
    for graphic in &mut doc.graphics {
        if ids.contains(&graphic.id) {
            let before = graphic.clone();
            // Axes are displacements, not translated points. Subtracting two
            // transformed world endpoints loses precision when imported paths
            // have small axes and large local control coordinates.
            graphic.origin = convert(graphic.origin);
            graphic.axis_x = vector(graphic.axis_x);
            graphic.axis_y = vector(graphic.axis_y);
            graphic.normalize_panel();
            if graphic.kind == crate::graphics::GraphicKind::Piece
                && crate::equipment::placed::validate(graphic).is_err()
            {
                crate::equipment::placed::settle(graphic, before, &convert);
            }
        }
    }
    let boundary: HashSet<_> = doc
        .bonds
        .iter()
        .filter(|b| ids.contains(&b.a) != ids.contains(&b.b))
        .flat_map(|b| [b.a, b.b])
        .collect();
    if !boundary.is_empty() {
        doc.invalidate_chemistry_matching(
            |id| boundary.contains(id),
            crate::document::ChemistryEdit::Move,
        );
    }
    // Offsets and the like follow `transform_display`.
    for a in &mut doc.atoms {
        if ids.contains(&a.id) {
            a.position = convert(a.position);
        }
    }
    // Text selected on its own turns when the transform turns.
    let turns = only_text(doc, &ids)
        && crate::document::text_angle(vector(Point::new(1., 0.)), vector(Point::new(0., 1.)))
            != 0.;
    let cells = (!captions.is_empty()).then(|| crate::scene::table::Layout::new(doc));
    for a in &mut doc.annotations {
        if !ids.contains(&a.id) {
            continue;
        }
        if let (Some(position), Some(cells)) = (captions.get(a.id), cells.as_ref()) {
            if a.angle != 0. || turns {
                let (s, c) = a.angle.to_radians().sin_cos();
                a.angle = crate::document::text_angle(
                    vector(Point::new(c, s)),
                    vector(Point::new(-s, c)),
                );
            }
            position.place(a, cells, &convert, &vector);
        } else if a.angle == 0. && !turns {
            a.position = convert(a.position);
        } else {
            let (w, h) = a.size();
            let centre = convert(a.position.offset(w / 2., h / 2.));
            let (s, c) = a.angle.to_radians().sin_cos();
            a.angle =
                crate::document::text_angle(vector(Point::new(c, s)), vector(Point::new(-s, c)));
            a.position = centre.offset(-w / 2., -h / 2.);
        }
    }
    for a in &mut doc.arrows {
        if ids.contains(&a.id) {
            a.map_points(&convert);
        }
    }
    // Derived markers must reach their final sites before attachment offsets
    // are rebased, in both the preview and the committed document.
    crate::projection::sync_centroids(doc);
    if !boundary.is_empty() {
        doc.check_moved_coordination(|id| ids.contains(&id).then_some(0));
    }
    crate::arrow_anchors::transformed(doc, &ids.into_iter().collect::<Vec<_>>(), vector);
}

/// Connected selected atoms move as one object during alignment/distribution.
pub fn groups(doc: &Document, ids: &[u64]) -> Vec<Vec<u64>> {
    let mut remaining: HashSet<_> = ids.iter().copied().collect();
    if remaining.is_empty() {
        return vec![];
    }
    let attachments: Vec<Vec<_>> = doc
        .atoms
        .iter()
        .filter(|a| a.attachment.is_some())
        .map(|a| {
            std::iter::once(a.id)
                .chain(a.centroid.iter().copied())
                .collect()
        })
        .collect();
    let captions: Vec<Vec<_>> = doc
        .molecule_names
        .iter()
        .map(|name| {
            name.atoms
                .iter()
                .copied()
                .chain([name.annotation])
                .collect()
        })
        .chain(
            doc.compound_numbers
                .iter()
                .map(|n| n.atoms.iter().copied().chain([n.annotation]).collect()),
        )
        .collect();
    let labels: Vec<Vec<_>> = doc
        .arrow_labels
        .iter()
        .map(|l| vec![l.arrow, l.annotation])
        .chain(
            doc.graphics
                .iter()
                .filter_map(|g| Some(vec![g.id, g.text?])),
        )
        .collect();
    let memberships: Vec<&[u64]> = attachments
        .iter()
        .chain(&captions)
        .chain(&labels)
        .map(Vec::as_slice)
        .chain(doc.groups.iter().map(|g| g.members.as_slice()))
        .collect();
    let mut groups_by_id = std::collections::HashMap::<u64, Vec<usize>>::new();
    for (index, members) in memberships.iter().enumerate() {
        for id in *members {
            groups_by_id.entry(*id).or_default().push(index);
        }
    }
    let mut visited_groups = HashSet::new();
    let mut adjacent = std::collections::HashMap::<u64, Vec<u64>>::new();
    for bond in &doc.bonds {
        adjacent.entry(bond.a).or_default().push(bond.b);
        adjacent.entry(bond.b).or_default().push(bond.a);
    }
    let mut result = vec![];
    for id in ids {
        if !remaining.remove(id) {
            continue;
        }
        let mut group = vec![*id];
        let mut i = 0;
        while let Some(current) = group.get(i).copied() {
            for index in groups_by_id.get(&current).into_iter().flatten() {
                if visited_groups.insert(*index) {
                    for id in memberships
                        .get(*index)
                        .into_iter()
                        .flat_map(|ids| ids.iter())
                    {
                        if remaining.remove(id) {
                            group.push(*id);
                        }
                    }
                }
            }
            for neighbor in adjacent.get(&current).into_iter().flatten() {
                if remaining.remove(neighbor) {
                    group.push(*neighbor);
                }
            }
            i += 1;
        }
        result.push(group);
    }
    result
}
pub fn arrange(doc: &mut Document, ids: &[u64], action: Arrange) {
    arrange_with_key(doc, ids, action, None);
}

/// Aligns or distributes `ids` relative to the group holding `key`, which
/// never moves. `key` must be a non-empty subset of `ids`; otherwise this is
/// a safe no-op.
pub fn arrange_to_key(doc: &mut Document, ids: &[u64], action: Arrange, key: &[u64]) {
    let selected: HashSet<_> = ids.iter().copied().collect();
    if key.is_empty() || !key.iter().all(|id| selected.contains(id)) {
        return;
    }
    arrange_with_key(doc, ids, action, Some(key));
}

fn arrange_with_key(doc: &mut Document, ids: &[u64], action: Arrange, key: Option<&[u64]>) {
    let horizontal = matches!(
        action,
        Arrange::AlignHorizontal
            | Arrange::DistributeHorizontal
            | Arrange::AlignLeft
            | Arrange::AlignRight
    );
    let distribute = matches!(
        action,
        Arrange::DistributeHorizontal | Arrange::DistributeVertical
    );
    // Distributing a whole reaction spaces its molecules, not its `+` signs.
    // Each sign follows the gap between the two molecules it separates
    // instead, and the gap widens to make room for it. A reaction with a
    // grouped molecule or sign is spaced as plain objects, which keeps the
    // group as it is. `authored` is the drawing before spacing, holding only
    // the reactions spaced this way.
    let mut authored = None;
    let mut spaced = crate::graphics::table::reference_ids(doc, ids);
    if distribute {
        let selected: HashSet<_> = spaced.iter().collect();
        let grouped: HashSet<_> = doc.groups.iter().flat_map(|g| &g.members).collect();
        let sign = |id: &u64| {
            doc.annotations
                .iter()
                .any(|a| a.id == *id && a.text.trim() == "+")
        };
        let reactions: Vec<_> = doc
            .reactions
            .iter()
            .filter(|reaction| {
                crate::reactions::Role::ALL
                    .iter()
                    .flat_map(|role| reaction.participants(*role))
                    .flat_map(|participant| &participant.atoms)
                    .all(|id| selected.contains(id) && !grouped.contains(id))
                    && !reaction
                        .annotations
                        .iter()
                        .any(|id| grouped.contains(id) && sign(id))
            })
            .cloned()
            .collect();
        let signs: HashSet<_> = reactions
            .iter()
            .flat_map(|reaction| &reaction.annotations)
            .filter(|id| sign(id))
            .collect();
        if !signs.is_empty() {
            spaced.retain(|id| !signs.contains(id));
            let mut before = doc.clone();
            before.reactions = reactions;
            authored = Some(before);
        }
    }
    let groups = groups(doc, &spaced);
    if groups.is_empty() {
        return;
    }
    let bounds = crate::scene::selections_bounds(doc, &groups);
    let mut groups: Vec<_> = groups
        .into_iter()
        .zip(bounds)
        .filter_map(|(g, bounds)| bounds.map(|b| (g, b)))
        .collect();
    if groups.len() < 2 {
        return;
    }
    // Every group touching a key id joins the fixed anchor; the anchor's
    // bounds are the union of those groups' bounds. A key id the spacing
    // step dropped (a `+` sign of a fully selected reaction) leaves no
    // anchor, which is a no-op.
    let mut anchor: Option<(Point, Point)> = None;
    // Ids of the anchored groups: the fixed key's atoms, which the separator
    // reflow below must never move. A graphic key holds no atoms, so its
    // protection is naturally empty.
    let mut anchor_ids: Vec<u64> = Vec::new();
    if let Some(key_ids) = key {
        let key_set: HashSet<_> = key_ids.iter().copied().collect();
        let mut moving = Vec::with_capacity(groups.len());
        for (group, bounds) in groups {
            if group.iter().any(|id| key_set.contains(id)) {
                anchor_ids.extend(group);
                anchor = Some(match anchor {
                    Some((alo, ahi)) => (
                        Point::new(alo.x.min(bounds.0.x), alo.y.min(bounds.0.y)),
                        Point::new(ahi.x.max(bounds.1.x), ahi.y.max(bounds.1.y)),
                    ),
                    None => (bounds.0, bounds.1),
                });
            } else {
                moving.push((group, bounds));
            }
        }
        if anchor.is_none() {
            return;
        }
        groups = moving;
    }
    if groups.is_empty() {
        return;
    }
    let mut moves = Vec::with_capacity(groups.len() + usize::from(anchor.is_some()));
    match anchor {
        Some(key) => key_relative_moves(groups, action, horizontal, distribute, key, &mut moves),
        None => {
            let coordinate = |p: Point| if horizontal { p.x } else { p.y };
            groups.sort_by(|a, b| coordinate(a.1.0).total_cmp(&coordinate(b.1.0)));
            let lo = groups
                .iter()
                .map(|g| coordinate(g.1.0))
                .fold(f32::INFINITY, f32::min);
            let hi = groups
                .iter()
                .map(|g| coordinate(g.1.1))
                .fold(f32::NEG_INFINITY, f32::max);
            let size: f32 = groups
                .iter()
                .map(|g| coordinate(g.1.1) - coordinate(g.1.0))
                .sum();
            let gap = (hi - lo - size) / (groups.len() - 1) as f32;
            let mut target = lo;
            for (group, (min, max)) in groups {
                let delta = if distribute {
                    target - coordinate(min)
                } else if matches!(action, Arrange::AlignLeft | Arrange::AlignTop) {
                    lo - coordinate(min)
                } else if matches!(action, Arrange::AlignRight | Arrange::AlignBottom) {
                    hi - coordinate(max)
                } else {
                    (lo + hi - coordinate(min) - coordinate(max)) / 2.0
                };
                moves.push(if horizontal {
                    (group, delta, 0.0)
                } else {
                    (group, 0.0, delta)
                });
                target += coordinate(max) - coordinate(min) + gap;
            }
        }
    }
    doc.translate_units(&moves);
    if let Some(authored) = authored {
        crate::reaction_mapping::reflow_separators(&authored, doc, &anchor_ids);
    }
}

/// Placement steps for [`arrange_to_key`]: the key group never moves.
fn key_relative_moves(
    groups: Vec<(Vec<u64>, (Point, Point))>,
    action: Arrange,
    horizontal: bool,
    distribute: bool,
    key: (Point, Point),
    moves: &mut Vec<(Vec<u64>, f32, f32)>,
) {
    let coordinate = |p: Point| if horizontal { p.x } else { p.y };
    let mut groups = groups;
    groups.sort_by(|a, b| coordinate(a.1.0).total_cmp(&coordinate(b.1.0)));
    if !distribute {
        for (group, (min, max)) in groups {
            let delta = if matches!(action, Arrange::AlignLeft | Arrange::AlignTop) {
                coordinate(key.0) - coordinate(min)
            } else if matches!(action, Arrange::AlignRight | Arrange::AlignBottom) {
                coordinate(key.1) - coordinate(max)
            } else {
                (coordinate(key.0) + coordinate(key.1) - coordinate(min) - coordinate(max)) / 2.0
            };
            moves.push(if horizontal {
                (group, delta, 0.0)
            } else {
                (group, 0.0, delta)
            });
        }
        return;
    }
    // Distribute relative to the key: the gap is the uniform one `arrange`
    // would give every adjacent pair over the original selection span
    // (all groups, key included), but the key stays pinned and each side of
    // it is packed contiguously outward with that gap. Outer groups may
    // therefore leave the original span; that is the approved key-object
    // behaviour, distinct from `arrange`'s span-preserving walk.
    let mut extents: Vec<(f32, f32)> = groups
        .iter()
        .map(|(_, b)| (coordinate(b.0), coordinate(b.1)))
        .collect();
    extents.push((coordinate(key.0), coordinate(key.1)));
    let lo = extents.iter().map(|e| e.0).fold(f32::INFINITY, f32::min);
    let hi = extents
        .iter()
        .map(|e| e.1)
        .fold(f32::NEG_INFINITY, f32::max);
    let size: f32 = extents.iter().map(|e| e.1 - e.0).sum();
    let gap = (hi - lo - size) / (extents.len() - 1) as f32;
    let centre = (coordinate(key.0) + coordinate(key.1)) / 2.0;
    let (left, right): (Vec<_>, Vec<_>) = groups
        .into_iter()
        .partition(|(_, b)| coordinate(b.0) <= centre);
    {
        let mut edge = coordinate(key.0);
        for (group, (min, max)) in left.into_iter().rev() {
            let delta = edge - gap - coordinate(max);
            moves.push(if horizontal {
                (group, delta, 0.0)
            } else {
                (group, 0.0, delta)
            });
            edge = coordinate(min) + delta;
        }
    }
    {
        let mut edge = coordinate(key.1);
        for (group, (min, max)) in right {
            let delta = edge + gap - coordinate(min);
            moves.push(if horizontal {
                (group, delta, 0.0)
            } else {
                (group, 0.0, delta)
            });
            edge = coordinate(max) + delta;
        }
    }
}

pub fn nearest_bond(doc: &Document, p: Point, r: f32) -> Option<usize> {
    nearest_bond_where(doc, p, r, |_, _, _, _| true)
}

/// Resolve visibility before distance ranking, so a rejected nearer bond does
/// not hide another candidate. Both endpoint IDs identify a bond's scope.
pub fn nearest_bond_where(
    doc: &Document,
    p: Point,
    r: f32,
    allowed: impl Fn(u64, u64, Point, Point) -> bool,
) -> Option<usize> {
    if doc.bonds.is_empty() {
        return None;
    }
    let drawn = doc.abbreviation_render_copy();
    let doc = drawn.as_ref();
    let cells = crate::scene::table::Layout::new(doc);
    // One index per query replaces two linear atom searches for every bond.
    // Reversed insertion retains Document::atom's first-ID behavior even for
    // an unvalidated document containing duplicate IDs.
    let positions: HashMap<_, _> = doc
        .atoms
        .iter()
        .rev()
        .map(|atom| (atom.id, atom.position))
        .collect();
    let two_sided = doc.abbreviations.iter().any(|group| group.exit.is_some());
    let grouped = crate::scene::contact_starts(doc);
    doc.bonds
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let (a_id, z_id) = (b.a, b.b);
            let (a, z) = (*positions.get(&a_id)?, *positions.get(&z_id)?);
            let a = grouped.get(&i).copied().unwrap_or(a);
            if !cells.contains(a_id, p) {
                return None;
            }
            let (a, z) = cells.segment(a_id, a, z)?;
            let distance = crate::graphics::segment_distance(p, a, z);
            if !(distance < r && doc.bond_drawn(b.a, b.b) && allowed(b.a, b.b, a, z)) {
                return None;
            }
            let distance = if two_sided
                && [a_id, z_id].into_iter().any(|id| {
                    doc.abbreviation(id)
                        .is_some_and(|group| group.exit.is_some())
                }) {
                let (a, z) = crate::scene::bond_segment(doc, b, None)?;
                let (a, z) = cells.segment(a_id, a, z)?;
                crate::graphics::segment_distance(p, a, z)
            } else {
                distance
            };
            (distance < r).then_some((i, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|x| x.0)
}

/// Place a clicked bond using the local graph, keeping terminal chains zigzagged.
/// Explicit drags still choose their own direction.
pub fn bond_extension(doc: &Document, start: Point, atom: Option<u64>, order: u8) -> Point {
    bond_extension_at_length(
        doc,
        start,
        atom,
        order,
        crate::style::DEFAULT.bond_length_world,
    )
}

/// Score collisions at the actual drawing length. Rescaling the chosen
/// direction afterwards can steer a short chain away from a clear endpoint.
pub fn bond_extension_at_length(
    doc: &Document,
    start: Point,
    atom: Option<u64>,
    order: u8,
    length: f32,
) -> Point {
    use std::f32::consts::{FRAC_PI_3, PI, TAU};
    let neighbors: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let id = if Some(b.a) == atom {
                b.b
            } else if Some(b.b) == atom {
                b.a
            } else {
                return None;
            };
            let p = doc.atom(id)?.position;
            (start.distance(p) > 0.001).then_some((id, p, b.order))
        })
        .collect();
    let direction = |a: Point, b: Point| (b.y - a.y).atan2(b.x - a.x);
    let mut preferred = -PI / 6.0;
    let candidates = match neighbors.as_slice() {
        [] => vec![(preferred, TAU)],
        &[(id, neighbor, previous_order)] => {
            let incoming = direction(neighbor, start);
            // Triple bonds and two consecutive double bonds have a linear junction.
            if [3, 6].contains(&order)
                || [3, 6].contains(&previous_order)
                || (order == 2 && previous_order == 2)
            {
                vec![(incoming, PI)]
            } else {
                let previous: Vec<_> = doc
                    .bonds
                    .iter()
                    .filter_map(|b| {
                        let other = if b.a == id {
                            b.b
                        } else if b.b == id {
                            b.a
                        } else {
                            return None;
                        };
                        (Some(other) != atom).then(|| doc.atom(other)).flatten()
                    })
                    .collect();
                // Reuse the direction of the preceding segment so repeated clicks
                // alternate turns instead of curling into a ring.
                preferred = if let [previous] = previous.as_slice() {
                    direction(previous.position, neighbor)
                } else {
                    (incoming / PI).round() * PI
                };
                vec![
                    (incoming + FRAC_PI_3, 2.0 * FRAC_PI_3),
                    (incoming - FRAC_PI_3, 2.0 * FRAC_PI_3),
                ]
            }
        }
        _ => {
            let mut angles: Vec<_> = neighbors
                .iter()
                .map(|(_, p, _)| direction(start, *p).rem_euclid(TAU))
                .collect();
            angles.sort_by(f32::total_cmp);
            angles
                .iter()
                .zip(angles.iter().cycle().skip(1))
                .take(angles.len())
                .enumerate()
                .map(|(i, (&start, &next))| {
                    let gap = next + if i + 1 == angles.len() { TAU } else { 0. } - start;
                    (start + gap / 2.0, gap)
                })
                .collect()
        }
    };
    let point = |angle: f32| start.offset(length * angle.cos(), length * angle.sin());
    let covalent: Vec<_> = neighbors
        .iter()
        .copied()
        .filter(|n| !matches!(n.2, 0 | 5))
        .collect();
    let rings = match (atom, covalent.as_slice()) {
        (Some(id), [_, _, ..]) => ring_outlines(doc, id, &covalent),
        _ => vec![],
    };
    let score = |angle: f32, gap: f32| {
        let end = point(angle);
        // A bond from a ring atom is exocyclic: never into a ring it closes.
        // A tiny step decides which side of the vertex the direction takes.
        let probe = start.offset(0.001 * length * angle.cos(), 0.001 * length * angle.sin());
        let interior = if rings.iter().any(|ring| encloses(ring, probe)) {
            100.0
        } else {
            0.0
        };
        let mut collisions = 0.0;
        // Avoid placing a new atom on an existing atom or routing through a bond.
        for a in &doc.atoms {
            if Some(a.id) != atom {
                let distance = segment_distance(a.position, start, end) / length;
                collisions += (0.45 - distance).max(0.0).powi(2);
            }
        }
        for b in &doc.bonds {
            if Some(b.a) == atom || Some(b.b) == atom {
                continue;
            }
            if let Some((a, z)) = doc.atom(b.a).zip(doc.atom(b.b)) {
                for fraction in [0.25, 0.5, 0.75, 1.0] {
                    let p =
                        start.offset((end.x - start.x) * fraction, (end.y - start.y) * fraction);
                    let distance = segment_distance(p, a.position, z.position) / length;
                    collisions += (0.2 - distance).max(0.0).powi(2);
                }
            }
        }
        interior + collisions * 1000.0 + (TAU - gap) + (1.0 - (angle - preferred).cos()) * 0.01
    };
    let Some(mut best) = candidates.first().copied() else {
        return point(preferred);
    };
    let mut best_score = score(best.0, best.1);
    for candidate in candidates.into_iter().skip(1) {
        let value = score(candidate.0, candidate.1);
        if value < best_score - 0.00001 {
            best = candidate;
            best_score = value;
        }
    }
    point(best.0)
}

/// The outline of the smallest ring through `atom` for each pair of its
/// covalently bonded `neighbors` joined by a covalent path avoiding `atom`.
/// Hydrogen bonds and dative links close no ring at `atom` or along the path.
fn ring_outlines(doc: &Document, atom: u64, neighbors: &[(u64, Point, u8)]) -> Vec<Vec<Point>> {
    let positions: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let mut adjacent = HashMap::<u64, Vec<u64>>::new();
    for b in &doc.bonds {
        if b.a != atom && b.b != atom && !matches!(b.order, 0 | 5) {
            adjacent.entry(b.a).or_default().push(b.b);
            adjacent.entry(b.b).or_default().push(b.a);
        }
    }
    let mut outlines = vec![];
    for (i, &(from, _, _)) in neighbors.iter().enumerate().take(neighbors.len() - 1) {
        let mut previous = HashMap::from([(from, from)]);
        let mut queue = std::collections::VecDeque::from([from]);
        while let Some(id) = queue.pop_front() {
            for &next in adjacent.get(&id).into_iter().flatten() {
                if let std::collections::hash_map::Entry::Vacant(entry) = previous.entry(next) {
                    entry.insert(id);
                    queue.push_back(next);
                }
            }
        }
        for &(to, _, _) in neighbors.iter().skip(i + 1) {
            let mut outline = vec![positions.get(&atom).copied()];
            let mut id = to;
            // Neighbors that no path reaches leave `previous` without them.
            while id != from {
                outline.push(positions.get(&id).copied());
                let Some(&parent) = previous.get(&id) else {
                    outline.push(None);
                    break;
                };
                id = parent;
            }
            outline.push(positions.get(&from).copied());
            outlines.extend(outline.into_iter().collect::<Option<Vec<_>>>());
        }
    }
    outlines
}

/// Even-odd point-in-polygon test.
fn encloses(outline: &[Point], p: Point) -> bool {
    let mut inside = false;
    for (a, b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

fn segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_sq = dx * dx + dy * dy;
    if length_sq < 0.00001 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / length_sq).clamp(0.0, 1.0);
    p.distance(a.offset(dx * t, dy * t))
}

pub fn ring(doc: &mut Document, p: Point, size: u8, aromatic: bool, radius: f32) -> Vec<u64> {
    ring_oriented(doc, p, size, aromatic, radius, None).unwrap_or_default()
}

fn regular_ring_valence_fits(doc: &Document, target: &crate::document::Atom) -> bool {
    if target.element == "P" && target.charge == 0 {
        use crate::chemistry::graph::{Atom, Bond, Graph};
        // This is a valence-only local star, never a molecular representation.
        // Native per-atom valence depends on the target and incident bonds;
        // wildcard neighbors avoid interpreting attachment nodes or validating
        // unrelated chemistry. The protected-state guard runs before this.
        let mut graph = Graph {
            atoms: vec![Atom {
                atomic_number: 15,
                aromatic: target.aromatic,
                ..Atom::default()
            }],
            bonds: vec![],
        };
        let mut indices = HashMap::from([(target.id, 0)]);
        for bond in doc
            .bonds
            .iter()
            .filter(|b| b.a == target.id || b.b == target.id)
        {
            let other = if bond.a == target.id { bond.b } else { bond.a };
            if doc.atom(other).is_none() || bond.validate_appearance().is_err() {
                return false;
            }
            let index = *indices.entry(other).or_insert_with(|| {
                let index = graph.atoms.len();
                graph.atoms.push(Atom::default());
                index
            });
            let (a, b) = if bond.a == target.id {
                (0, index)
            } else {
                (index, 0)
            };
            graph.bonds.push(Bond {
                a,
                b,
                order: bond.order,
                aromatic: bond.order == 4,
            });
        }
        return graph.valences().is_ok();
    }
    crate::templates::valence(doc, target.id) <= crate::templates::capacity(target)
}

/// Why a regular ring atom cannot be shared, as a short label.
fn shared_atom_label(
    doc: &Document,
    result: &Document,
    target: &crate::document::Atom,
) -> Option<String> {
    let id = target.id;
    let stereo = target.stereo.is_some()
        || doc.atoms.iter().any(|a| {
            a.stereo
                .as_ref()
                .is_some_and(|stereo| stereo.neighbors.contains(&id))
        })
        || doc.bonds.iter().any(|b| {
            // Unlike Bond::specifies_stereo: markers count only on order 1 (or a
            // wavy double), and stereo_authoritative is not checked.
            b.stereo_atoms.contains(&id)
                || (b.a == id || b.b == id)
                    && (b.stereo.is_some()
                        || !b.stereo_atoms.is_empty()
                        || (!b.projection
                            && ((b.order == 1 && crate::bonds::is_stereo_marker(&b.display))
                                || (b.order == 2 && b.display == "wavy"))))
        });
    let reason = if stereo {
        "has stereochemistry"
    } else if target.radical_electrons != 0 {
        "has a radical"
    } else if !target.marks.is_empty() {
        "has charge or electron marks"
    } else if target.explicit_h != 0 || target.no_implicit {
        "has fixed hydrogens"
    } else if target.isotope != 0 {
        "has an isotope label"
    } else if target.map_num != 0 {
        "has a map number"
    } else if target.attachment.is_some() || !target.centroid.is_empty() {
        "is an attachment point"
    } else if doc.abbreviation(id).is_some() {
        return Some("Expand the abbreviation first".into());
    } else if !regular_ring_valence_fits(result, target) {
        // Neutral phosphorus follows its allowed valences, not a capacity.
        let capacity = if target.element == "P" && target.charge == 0 {
            u32::MAX
        } else {
            crate::templates::capacity(target)
        };
        return Some(crate::templates::valence_label(
            &target.element,
            capacity,
            crate::templates::valence(result, id),
        ));
    } else {
        return None;
    };
    Some(format!("{} {reason}", target.element))
}

/// A short label, shown beside the pointer, for why a ring or template
/// cannot attach at `p`. The full reason is the placement's error message.
pub fn attachment_label(doc: &Document, p: Point, radius: f32) -> String {
    if radius > 0. {
        if let Some(atom) = doc.nearest(p, radius).and_then(|id| doc.atom(id)) {
            return crate::templates::blocked(doc, atom)
                .unwrap_or_else(|| format!("Can't attach to this {}", atom.element));
        }
        if nearest_bond(doc, p, radius).is_some() {
            return "Can't fuse to this bond".into();
        }
    }
    "Can't place the ring here".into()
}

/// Why a ring cannot be placed: the full message for the status bar, a
/// short label for beside the pointer, and the rejected ring's vertices and
/// blocking atom when they are known.
#[derive(Debug, Clone, PartialEq)]
pub struct RingRejection {
    pub message: &'static str,
    pub label: String,
    pub outline: Vec<Point>,
    pub atom: Option<u64>,
}
impl RingRejection {
    fn new(message: &'static str, label: impl Into<String>) -> Self {
        Self {
            message,
            label: label.into(),
            outline: vec![],
            atom: None,
        }
    }
}

/// Attach at an atom/bond, optionally using a drag to choose the ring's side.
pub fn ring_oriented(
    doc: &mut Document,
    p: Point,
    size: u8,
    aromatic: bool,
    radius: f32,
    direction: Option<Point>,
) -> Result<Vec<u64>, &'static str> {
    let (result, ids) =
        ring_placement(doc, p, size, aromatic, radius, direction).map_err(|r| r.message)?;
    *doc = result;
    Ok(ids)
}

const INVALID_RING_GEOMETRY: &str = "Invalid ring attachment geometry.";

/// The clicked point, clamped ring size, bond style, hit radius and optional
/// drag that every ring_placement stage reads.
#[derive(Clone, Copy)]
struct RingRequest {
    p: Point,
    n: usize,
    aromatic: bool,
    radius: f32,
    direction: Option<Point>,
}

/// The drawing `ring_oriented` would produce. The live preview and commit
/// both build it, so a rejected preview matches the rejected click.
pub fn ring_placement(
    doc: &Document,
    p: Point,
    size: u8,
    aromatic: bool,
    radius: f32,
    direction: Option<Point>,
) -> Result<(Document, Vec<u64>), RingRejection> {
    check_ring_request(p, radius, direction)?;
    let n = size.clamp(3, 8) as usize;
    let request = RingRequest {
        p,
        n,
        aromatic,
        radius,
        direction,
    };
    if aromatic && n == 6 {
        return aromatic_hexagon(doc, p, radius, direction);
    }
    let atom = doc.nearest(p, radius);
    let bond = if atom.is_none() {
        nearest_bond(doc, p, radius)
    } else {
        None
    };
    // Both the live preview and commit build the same candidate. Nothing is
    // written back until its attachment chemistry and vertices are checked.
    let mut result = doc.clone();
    let mut ids = vec![];
    let length = if let Some(index) = bond {
        fused_ring_vertices(doc, request, index, &mut result, &mut ids)?
    } else {
        attached_ring_vertices(doc, request, atom, &mut result, &mut ids)
    };
    for (&a, &b) in ids.iter().zip(ids.iter().cycle().skip(1)).take(n) {
        // A plain ring keeps every bond that already joins two of its atoms:
        // the fused bond and any edge between atoms it merged onto.
        if !aromatic
            && result
                .bonds
                .iter()
                .any(|x| (x.a, x.b) == (a, b) || (x.a, x.b) == (b, a))
        {
            continue;
        }
        result.add_bond(a, b, if aromatic { 4 } else { 1 }, "plain");
    }
    if aromatic {
        for id in &ids {
            if let Some(atom) = result.atom_mut(*id) {
                atom.aromatic = true;
            }
        }
    }
    check_ring_candidate(doc, result, ids, ring_tolerance(length))
}

/// Reject non-finite or negative input before any geometry is built.
fn check_ring_request(
    p: Point,
    radius: f32,
    direction: Option<Point>,
) -> Result<(), RingRejection> {
    if !p.x.is_finite()
        || !p.y.is_finite()
        || !radius.is_finite()
        || radius < 0.
        || direction.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return Err(RingRejection::new(
            INVALID_RING_GEOMETRY,
            "Invalid ring geometry",
        ));
    }
    Ok(())
}

/// The aromatic six-ring, built as a benzene template with its circle.
fn aromatic_hexagon(
    doc: &Document,
    p: Point,
    radius: f32,
    direction: Option<Point>,
) -> Result<(Document, Vec<u64>), RingRejection> {
    let drawing = crate::rings::Drawing {
        preset: crate::rings::Preset::Benzene,
        length: doc.drawing_style.bond_length_world,
        alternate: false,
        connect: false,
    };
    // Ring construction historically accepts zero to disable snapping.
    // Keep that convention here without relaxing the template API's
    // positive-radius contract or accidentally hitting an existing label.
    let empty = Document::default();
    let base = if radius == 0. { &empty } else { doc };
    let (mut result, ids) = drawing
        .place(base, p, direction, if radius == 0. { 1. } else { radius })
        .map_err(|message| {
            let mut rejection = RingRejection::new(message, attachment_label(doc, p, radius));
            rejection.atom = doc.nearest(p, radius).filter(|_| radius > 0.);
            rejection
        })?;
    let mut circles: Vec<_> = crate::aromatic::circles(base)
        .into_iter()
        .map(|c| c.atoms)
        .collect();
    circles.push(ids.clone());
    crate::templates::show_circles(&mut result, &circles);
    Ok(if radius == 0. {
        let mut doc = doc.clone();
        let ids = append(&mut doc, &result, Point::default());
        (doc, ids)
    } else {
        (result, ids)
    })
}

/// The ring atom at `p`: the one drawn atom already there, which a plain
/// ring then shares, or a new carbon. Like the aromatic fusion planner,
/// "there" is within 5/75 of the ring's edge `length`. A vertex near several
/// atoms, a hidden atom or an atom the ring already uses stays new, and
/// `check_ring_candidate` rejects it as an overlap. So does every vertex of
/// a delocalized ring, which would rewrite the bonds between shared atoms.
fn ring_vertex(
    doc: &Document,
    result: &mut Document,
    ids: &[u64],
    p: Point,
    tolerance: f32,
) -> u64 {
    let mut nearby = doc
        .atoms
        .iter()
        .filter(|a| a.position.distance(p) <= tolerance);
    match (nearby.next(), nearby.next()) {
        (Some(old), None) if doc.atom_drawn(old.id) && !ids.contains(&old.id) => old.id,
        _ => result.add_atom("C", p),
    }
}

/// How close a ring vertex must be to an existing atom to count as on it:
/// the aromatic fusion planner's threshold, relative to the ring's edge
/// length and independent of zoom and hit radius.
fn ring_tolerance(length: f32) -> f32 {
    (length * (5. / 75.)).max(0.01)
}

/// Add the new vertices of a ring fused to the bond at `index`, on the
/// dragged side or the less crowded one. Returns the ring's edge length.
fn fused_ring_vertices(
    doc: &Document,
    request: RingRequest,
    index: usize,
    result: &mut Document,
    ids: &mut Vec<u64>,
) -> Result<f32, RingRejection> {
    let RingRequest {
        n,
        aromatic,
        radius,
        direction,
        ..
    } = request;
    let Some(b) = doc.bonds.get(index).cloned() else {
        return Err(RingRejection::new(
            "The attachment bond is no longer available.",
            "The bond is unavailable",
        ));
    };
    let (Some(a), Some(z)) = (doc.atom(b.a), doc.atom(b.b)) else {
        return Err(RingRejection::new(
            "The attachment bond has missing atoms.",
            "The bond is unavailable",
        ));
    };
    let (a, z) = (a.position, z.position);
    let positions = |sign: f32| {
        let mut points = vec![a, z];
        let mut vector = Point::new(z.x - a.x, z.y - a.y);
        let (s, c) = (sign * std::f32::consts::TAU / n as f32).sin_cos();
        for _ in 2..n {
            vector = Point::new(vector.x * c - vector.y * s, vector.x * s + vector.y * c);
            if let Some(last) = points.last().copied() {
                points.push(last.offset(vector.x, vector.y));
            }
        }
        points
    };
    let score = |points: &[Point]| {
        points
            .iter()
            .skip(2)
            .map(|p| {
                doc.atoms
                    .iter()
                    .map(|a| 1.0 / (p.distance(a.position) + 1.0).powi(2))
                    .sum::<f32>()
            })
            .sum::<f32>()
    };
    let first = positions(1.0);
    let second = positions(-1.0);
    let side = direction.map(|p| (z.x - a.x) * (p.y - a.y) - (z.y - a.y) * (p.x - a.x));
    let first_side = side
        .filter(|side| side.abs() > radius * a.distance(z))
        .map(|side| side > 0.0)
        .unwrap_or_else(|| score(&first) <= score(&second));
    let points = if first_side { first } else { second };
    let appearance = b.validate_appearance().is_ok();
    if !appearance || b.stereo.is_some() || !b.stereo_atoms.is_empty() {
        return Err(RingRejection {
            outline: points,
            ..RingRejection::new(
                "Choose a supported bond appearance without assigned stereochemistry.",
                if appearance {
                    "The bond has stereochemistry"
                } else {
                    "Unsupported bond style"
                },
            )
        });
    }
    ids.extend([b.a, b.b]);
    let length = a.distance(z);
    for p in points.iter().skip(2) {
        ids.push(if aromatic {
            result.add_atom("C", *p)
        } else {
            ring_vertex(doc, result, ids, *p, ring_tolerance(length))
        });
    }
    Ok(length)
}

/// Add the vertices of a ring attached at `atom`, or free-standing at `p`.
/// Returns the ring's edge length.
fn attached_ring_vertices(
    doc: &Document,
    request: RingRequest,
    atom: Option<u64>,
    result: &mut Document,
    ids: &mut Vec<u64>,
) -> f32 {
    let RingRequest {
        p,
        n,
        aromatic,
        radius,
        direction,
    } = request;
    let neighbors: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let other = if Some(b.a) == atom {
                b.b
            } else if Some(b.b) == atom {
                b.a
            } else {
                return None;
            };
            doc.atom(other).map(|a| a.position)
        })
        .collect();
    let anchor = atom
        .and_then(|id| doc.atom(id))
        .map(|a| a.position)
        .unwrap_or(p);
    let length = if neighbors.is_empty() {
        doc.drawing_style.bond_length_world
    } else {
        neighbors.iter().map(|p| p.distance(anchor)).sum::<f32>() / neighbors.len() as f32
    };
    // A drag on empty canvas: the first bond runs from the press toward the
    // pointer and the ring lies counter-clockwise of it on screen.
    if atom.is_none()
        && let Some(toward) = direction.filter(|d| d.distance(p) > radius)
    {
        let mut angle = (toward.y - p.y).atan2(toward.x - p.x);
        let mut vertex = p;
        for _ in 0..n {
            ids.push(result.add_atom("C", vertex));
            vertex = vertex.offset(length * angle.cos(), length * angle.sin());
            angle -= std::f32::consts::TAU / n as f32;
        }
        return length;
    }
    let r = length / (2.0 * (std::f32::consts::PI / n as f32).sin());
    // The center belongs in the open angular gap, opposite the substituent
    // at a terminal atom. Never assume that the ring lies to its left.
    let angle = direction
        .filter(|p| p.distance(anchor) > radius)
        .map(|p| (p.y - anchor.y).atan2(p.x - anchor.x))
        .unwrap_or_else(|| match atom {
            Some(id) => exocyclic_angle(doc, id, anchor, &neighbors),
            None => open_angle(anchor, &neighbors),
        });
    let center = if atom.is_some() {
        anchor.offset(r * angle.cos(), r * angle.sin())
    } else {
        p
    };
    // Like ChemDraw's ring tools, a free ring keeps one side vertical: even
    // rings stand upright (a hexagon has a vertex at the top), odd rings
    // point right.
    let phase = if atom.is_some() {
        angle + std::f32::consts::PI
    } else if n % 2 == 0 {
        std::f32::consts::PI / n as f32
    } else {
        0.0
    };
    for i in 0..n {
        let angle = phase + i as f32 * std::f32::consts::TAU / n as f32;
        let vertex = center.offset(angle.cos() * r, angle.sin() * r);
        ids.push(match atom {
            Some(id) if i == 0 => id,
            Some(_) if !aromatic => ring_vertex(doc, result, ids, vertex, ring_tolerance(length)),
            // A free-standing ring never joins the atoms it lands on.
            _ => result.add_atom("C", vertex),
        });
    }
    length
}

/// Check the candidate's shared atoms, edge length, overlaps, reactions
/// and validity, rejecting with the ring's outline. `tolerance` is the one
/// `ring_vertex` shared atoms with.
fn check_ring_candidate(
    doc: &Document,
    mut result: Document,
    ids: Vec<u64>,
    tolerance: f32,
) -> Result<(Document, Vec<u64>), RingRejection> {
    let outline: Vec<_> = ids
        .iter()
        .filter_map(|id| result.atom(*id).map(|a| a.position))
        .collect();
    let reject = |message, label: &str, atom| RingRejection {
        message,
        label: label.into(),
        outline: outline.clone(),
        atom,
    };
    if result.atoms.len() == doc.atoms.len() && result.bonds.len() == doc.bonds.len() {
        return Err(reject(
            "This ring is already drawn here. Choose another position or side.",
            "The ring already exists",
            None,
        ));
    }
    for id in &ids {
        if let Some(target) = doc.atom(*id)
            && let Some(label) = shared_atom_label(doc, &result, target)
        {
            return Err(reject(
                "This atom has no available valence, or has protected hydrogens, labels or stereochemistry.",
                &label,
                Some(*id),
            ));
        }
    }
    let missing = || {
        reject(
            "The ring has a missing atom.",
            "Invalid ring geometry",
            None,
        )
    };
    let [first, second, ..] = ids.as_slice() else {
        return Err(reject(
            "The ring has a missing edge.",
            "Invalid ring geometry",
            None,
        ));
    };
    let a = result.atom(*first).ok_or_else(missing)?;
    let b = result.atom(*second).ok_or_else(missing)?;
    let length = a.position.distance(b.position);
    if !length.is_finite() || length < 0.001 {
        return Err(reject(
            "Choose an attachment with nonzero bond lengths.",
            "The bond has no length",
            None,
        ));
    }
    // `ring_vertex` already shared every vertex it could.
    for added in result.atoms.iter().skip(doc.atoms.len()) {
        if let Some(old) = doc
            .atoms
            .iter()
            .find(|old| added.position.distance(old.position) <= tolerance)
        {
            return Err(reject(
                "The ring would overlap an existing atom. Choose another position or side.",
                "Overlaps an existing atom",
                Some(old.id),
            ));
        }
    }
    let targets: Vec<_> = ids
        .iter()
        .copied()
        .filter(|id| doc.atom(*id).is_some())
        .collect();
    crate::graphics::table::inherit_attachment(doc, &mut result, &ids, &targets).map_err(|_| {
        reject(
            "A ring cannot join different table cells.",
            "Different table cells",
            None,
        )
    })?;
    result.reconcile_molecule_groups();
    crate::reactions::reconcile(&mut result).map_err(|_| {
        reject(
            "The ring would create incompatible reaction participants.",
            "Would mix reaction participants",
            None,
        )
    })?;
    result
        .validate()
        .map_err(|_| reject(INVALID_RING_GEOMETRY, "Invalid ring geometry", None))?;
    Ok((result, ids))
}

pub fn open_angle(anchor: Point, neighbors: &[Point]) -> f32 {
    open_gaps(anchor, neighbors)
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(std::f32::consts::PI, |(angle, _)| angle)
}

/// Each angular gap between `neighbors` as (bisector, width), in angle order.
fn open_gaps(anchor: Point, neighbors: &[Point]) -> Vec<(f32, f32)> {
    use std::f32::consts::TAU;
    let mut angles: Vec<_> = neighbors
        .iter()
        .map(|p| (p.y - anchor.y).atan2(p.x - anchor.x).rem_euclid(TAU))
        .collect();
    angles.sort_by(f32::total_cmp);
    angles
        .iter()
        .zip(angles.iter().cycle().skip(1))
        .take(angles.len())
        .enumerate()
        .map(|(i, (&start, &end))| {
            let gap = if i + 1 == angles.len() {
                end + TAU - start
            } else {
                end - start
            };
            (start + gap / 2.0, gap)
        })
        .collect()
}

/// Choose the widest angular gap whose bisector leaves the atom's rings.
pub fn exocyclic_angle(doc: &Document, id: u64, anchor: Point, neighbors: &[Point]) -> f32 {
    let covalent: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| !matches!(b.order, 0 | 5))
        .filter_map(|b| {
            let other = if b.a == id {
                b.b
            } else if b.b == id {
                b.a
            } else {
                return None;
            };
            let p = doc.atom(other)?.position;
            (anchor.distance(p) > 0.001).then_some((other, p, b.order))
        })
        .collect();
    if covalent.len() < 2 {
        return open_angle(anchor, neighbors);
    }
    let rings = ring_outlines(doc, id, &covalent);
    if rings.is_empty() {
        return open_angle(anchor, neighbors);
    }
    let step = 0.001 * crate::style::DEFAULT.bond_length_world;
    open_gaps(anchor, neighbors)
        .into_iter()
        .filter(|&(angle, _)| {
            let probe = anchor.offset(step * angle.cos(), step * angle.sin());
            !rings.iter().any(|ring| encloses(ring, probe))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(|| open_angle(anchor, neighbors), |(angle, _)| angle)
}

/// A pointer translation may fuse this selection when it reaches another ring.
pub fn can_snap_ring(doc: &Document, ids: &[u64]) -> bool {
    snap_ring_atoms(doc, ids).is_some()
}

fn snap_ring_atoms(doc: &Document, ids: &[u64]) -> Option<Vec<u64>> {
    if doc
        .groups
        .iter()
        .any(|g| g.members.iter().any(|id| ids.contains(id)))
    {
        return None;
    }
    let ring = isolated_ring(doc, ids)?;
    (!ring.iter().any(|id| crate::models3d::hides(doc, *id))).then_some(ring)
}

/// A standalone, unlabelled saturated ring can be grabbed by its interior.
fn isolated_ring(doc: &Document, ids: &[u64]) -> Option<Vec<u64>> {
    if !(3..=8).contains(&ids.len()) {
        return None;
    }
    for id in ids {
        let atom = doc.atom(*id)?;
        if atom.element != "C"
            || atom.charge != 0
            || atom.isotope != 0
            || atom.aromatic
            // Nor any state that sharing the atom would lose.
            || !crate::templates::compatible(atom, atom)
        {
            return None;
        }
        let bonds: Vec<_> = doc
            .bonds
            .iter()
            .filter(|b| b.a == *id || b.b == *id)
            .collect();
        if bonds.len() != 2
            || bonds.iter().any(|b| {
                !ids.contains(&b.a)
                    || !ids.contains(&b.b)
                    || b.order != 1
                    || b.display != "plain"
                    || b.stereo.is_some()
            })
        {
            return None;
        }
    }
    let first = *ids.first()?;
    let mut ordered = vec![first];
    let mut previous = 0;
    loop {
        let current = *ordered.last()?;
        let next = doc
            .bonds
            .iter()
            .filter_map(|b| {
                if b.a == current {
                    Some(b.b)
                } else if b.b == current {
                    Some(b.a)
                } else {
                    None
                }
            })
            .find(|id| *id != previous)?;
        if next == first {
            return (ordered.len() == ids.len()).then_some(ordered);
        }
        if ordered.contains(&next) {
            return None;
        }
        ordered.push(next);
        previous = current;
    }
}

/// Prepared hit geometry for drawn ring interiors. Rebuild after any document
/// change; construction retains the ordinary ring search's order and budget.
pub struct RingInteriors(Vec<(Vec<u64>, Vec<Point>)>);

impl RingInteriors {
    /// Prepare the same visible rings, in the same stable radius order, as `ring_at`.
    pub fn new(doc: &Document) -> Self {
        let mut rings = crate::aromatic::ring_circles(doc, false);
        rings.retain(|ring| ring.atoms.iter().all(|id| doc.atom_drawn(*id)));
        rings.sort_by(|a, b| a.radius.total_cmp(&b.radius));
        Self(
            rings
                .into_iter()
                .filter_map(|ring| {
                    let points: Option<Vec<_>> = ring
                        .atoms
                        .iter()
                        .map(|id| doc.atom(*id).map(|a| a.position))
                        .collect();
                    Some((ring.atoms, points?))
                })
                .collect(),
        )
    }

    /// Hit the original drawing polygons, choosing the first enclosing ring.
    pub fn at(&self, p: Point) -> Option<Vec<u64>> {
        self.0.iter().find_map(|(ids, points)| {
            let mut inside = false;
            for (a, b) in points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .take(points.len())
            {
                if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x
                {
                    inside = !inside;
                }
            }
            inside.then(|| ids.clone())
        })
    }
}

/// Hit the interior of a visible ring, including aromatic and substituted rings.
/// The separate fusion operation still requires an isolated saturated ring.
pub fn ring_at(doc: &Document, p: Point) -> Option<Vec<u64>> {
    ring_at_where(doc, p, |_| true)
}

/// Ring interiors compete only after the caller's visible-scope check.
pub fn ring_at_where(doc: &Document, p: Point, allowed: impl Fn(u64) -> bool) -> Option<Vec<u64>> {
    let mut rings = crate::aromatic::ring_circles(doc, false);
    // A ring shown as a 3D model has no 2D interior to hit.
    rings.retain(|ring| ring.atoms.iter().all(|id| doc.atom_drawn(*id)));
    rings.sort_by(|a, b| a.radius.total_cmp(&b.radius));
    rings.into_iter().find_map(|ring| {
        let ring = ring.atoms;
        let mut inside = false;
        for (a, b) in ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
        {
            let a = doc.atom(*a)?.position;
            let b = doc.atom(*b)?.position;
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        (inside && ring.iter().all(|id| allowed(*id))).then_some(ring)
    })
}

/// Fuse a dragged standalone saturated carbon ring onto a nearby single bond.
/// The two shared atoms are reused; the remaining ring atoms rotate and scale
/// together to match that edge. Failed snaps leave the document untouched.
pub fn snap_ring(doc: &mut Document, ids: &[u64], delta: Point, radius: f32) -> Option<Vec<u64>> {
    struct Candidate {
        score: f32,
        source: [u64; 2],
        target: [u64; 2],
        points: Vec<Point>,
    }
    let ring = snap_ring_atoms(doc, ids)?;
    // Every ring atom is the same plain carbon, so one stands for both shared atoms.
    let shared = doc.atom(*ring.first()?)?;
    let mut targets = None;
    let mut best: Option<Candidate> = None;
    for (a, b) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let source = [*a, *b];
        let a = doc.atom(source[0])?.position;
        let b = doc.atom(source[1])?.position;
        let sx = b.x - a.x;
        let sy = b.y - a.y;
        let source_length_sq = sx * sx + sy * sy;
        if source_length_sq < 0.001 {
            continue;
        }
        let midpoint = Point::new((a.x + b.x) / 2.0 + delta.x, (a.y + b.y) / 2.0 + delta.y);
        let targets = targets.get_or_insert_with(|| {
            doc.bonds
                .iter()
                .filter_map(|bond| {
                    if ids.contains(&bond.a)
                        || ids.contains(&bond.b)
                        || bond.order != 1
                        || bond.display != "plain"
                        // Nor fuses onto a bond hidden in a 3D model.
                        || crate::models3d::hides(doc, bond.a)
                        || crate::models3d::hides(doc, bond.b)
                    {
                        return None;
                    }
                    let (ta, tb) = doc.atom(bond.a).zip(doc.atom(bond.b))?;
                    if [ta, tb].iter().any(|a| {
                        !crate::templates::compatible(shared, a)
                            || a.aromatic
                            || doc
                                .bonds
                                .iter()
                                .filter(|b| b.a == a.id || b.b == a.id)
                                .map(|b| b.order as u32)
                                .sum::<u32>()
                                > 3
                    }) {
                        return None;
                    }
                    Some((ta, tb))
                })
                .collect::<Vec<_>>()
        });
        for &(ta, tb) in targets.iter() {
            let target_midpoint = Point::new(
                (ta.position.x + tb.position.x) / 2.0,
                (ta.position.y + tb.position.y) / 2.0,
            );
            if midpoint.distance(target_midpoint) > radius {
                continue;
            }
            let length = ta.position.distance(tb.position);
            if length < 0.001 {
                continue;
            }
            for target in [[ta, tb], [tb, ta]] {
                let tx = target[1].position.x - target[0].position.x;
                let ty = target[1].position.y - target[0].position.y;
                let cosine_scale = (tx * sx + ty * sy) / source_length_sq;
                let sine_scale = (ty * sx - tx * sy) / source_length_sq;
                let points: Vec<_> = ring
                    .iter()
                    .map(|id| {
                        let p = doc.atom(*id)?.position;
                        let x = p.x - a.x;
                        let y = p.y - a.y;
                        Some(target[0].position.offset(
                            cosine_scale * x - sine_scale * y,
                            sine_scale * x + cosine_scale * y,
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let mut score = 0.0;
                for (id, p) in ring.iter().zip(&points) {
                    let moved = doc.atom(*id)?.position.offset(delta.x, delta.y);
                    score += (p.distance(moved) / length).powi(2) * 0.1;
                    if !source.contains(id) {
                        for other in &doc.atoms {
                            if !ids.contains(&other.id) && !crate::models3d::hides(doc, other.id) {
                                score +=
                                    (0.6 - p.distance(other.position) / length).max(0.0).powi(2)
                                        * 1000.0;
                            }
                        }
                    }
                }
                if best.as_ref().is_none_or(|best| score < best.score) {
                    best = Some(Candidate {
                        score,
                        source,
                        target: [target[0].id, target[1].id],
                        points,
                    });
                }
            }
        }
    }
    let Candidate {
        source,
        target,
        points,
        ..
    } = best?;
    let mapped = |id| {
        if id == source[0] {
            target[0]
        } else if id == source[1] {
            target[1]
        } else {
            id
        }
    };
    doc.invalidate_chemistry(&[source[0], source[1], target[0], target[1]]);
    for (id, point) in ring.iter().zip(points) {
        if !source.contains(id) {
            doc.atom_mut(*id)?.position = point;
        }
    }
    doc.atoms.retain(|a| !source.contains(&a.id));
    doc.bonds
        .retain(|b| !(source.contains(&b.a) && source.contains(&b.b)));
    for bond in &mut doc.bonds {
        bond.a = mapped(bond.a);
        bond.b = mapped(bond.b);
    }
    Some(ring.into_iter().map(mapped).collect())
}

#[cfg(test)]
#[path = "editing/core_tests.rs"]
mod core_tests;

#[cfg(test)]
mod ring_placement_parity_tests;

#[cfg(test)]
mod tests;

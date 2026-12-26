//! Persistent generated chemistry, separate from the live source drawing.
use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Labels {
    #[default]
    None,
    Heteroatoms,
    All,
}
impl Labels {
    pub const ALL: [Self; 3] = [Self::None, Self::Heteroatoms, Self::All];
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
    pub(super) fn shows(self, symbol: &str) -> bool {
        match self {
            Self::None => false,
            Self::Heteroatoms => !matches!(symbol, "C" | "H"),
            Self::All => true,
        }
    }
}

/// Frozen rendering chemistry in geometry order; bond endpoints are indices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Generated {
    /// Live source atom for each geometry index; deleted atoms have no source.
    pub sources: Vec<Option<u64>>,
    pub elements: Vec<String>,
    pub bonds: Vec<[usize; 2]>,
}

pub(super) fn is_zero(value: &i32) -> bool {
    *value == 0
}

fn multi_center_ids(doc: &Document) -> HashSet<u64> {
    doc.atoms
        .iter()
        .filter(|a| a.attachment == Some(crate::attachments::Kind::MultiCenter))
        .map(|a| a.id)
        .collect()
}

/// Check each requested model once. Independent molecules share a single
/// extraction pass, while joined or overlapping sources use the full drawing.
pub fn check_staleness(
    doc: &Document,
    indices: impl IntoIterator<Item = usize>,
) -> Vec<(usize, bool)> {
    let models: Vec<_> = indices
        .into_iter()
        .filter_map(|i| Some((i, doc.models.get(i)?)))
        .collect();
    let parts = if models.iter().any(|(_, m)| m.generated_baseline().is_some()) {
        crate::molecule_names::closed_parts(
            doc,
            models.iter().map(|(_, m)| m.linked_atoms.as_slice()),
        )
    } else {
        None
    };
    models
        .into_iter()
        .enumerate()
        .map(|(part, (i, model))| {
            let source = parts
                .as_ref()
                .and_then(|parts| parts.get(part))
                .unwrap_or(doc);
            (i, model.is_stale(source))
        })
        .collect()
}

impl Model3d {
    /// Imported crystal and XYZ geometry has no generated-conformer lifecycle.
    pub fn is_file_derived(&self) -> bool {
        self.file_geometry || self.cell.is_some() || !self.sites.is_empty()
    }

    pub fn needs_polish_version(&self) -> bool {
        self.fingerprint.is_some()
            || self.generated.is_some()
            || self.linked_atoms != self.atoms.iter().map(|a| a.id).collect::<Vec<_>>()
            || self.seed != 0
            || self.labels != Labels::None
            || self.file_geometry
    }

    /// The model's live selection links, in drawing order.
    pub fn linked_ids(&self, doc: &Document) -> Vec<u64> {
        let linked = self.ids();
        doc.atoms
            .iter()
            .filter(|a| linked.contains(&a.id))
            .map(|a| a.id)
            .collect()
    }

    /// Fingerprint the current drawing chemistry of a linked model, including
    /// imported models that have no saved conformer fingerprint.
    pub fn source_chemistry(&self, doc: &Document) -> String {
        generated_fingerprint(doc, &self.chemistry_ids(doc))
    }

    fn generated_baseline(&self) -> Option<&str> {
        self.fingerprint
            .as_deref()
            .filter(|_| !self.is_file_derived())
    }

    fn sources_changed(&self, doc: &Document, ids: &[u64]) -> bool {
        let sources = self.geometry_sources();
        let anchors = multi_center_ids(doc);
        sources.iter().any(Option::is_none)
            || sources.into_iter().flatten().collect::<HashSet<_>>()
                != ids
                    .iter()
                    .copied()
                    .filter(|id| !anchors.contains(id))
                    .collect()
    }

    /// Whether source chemistry differs from the chemistry that produced this
    /// geometry. Legacy models acquire a baseline at their first transaction.
    pub fn is_stale(&self, doc: &Document) -> bool {
        let Some(baseline) = self.generated_baseline() else {
            return false;
        };
        let ids = self.chemistry_ids(doc);
        self.sources_changed(doc, &ids) || baseline != generated_fingerprint(doc, &ids)
    }

    /// Read the live chemistry once for a Studio link. When the conformer
    /// needs rebuilding, include the exact drawing atoms to rebuild from.
    pub fn studio_source(&self, doc: &Document) -> (String, Option<Vec<u64>>) {
        let ids = self.chemistry_ids(doc);
        let chemistry = generated_fingerprint(doc, &ids);
        let rebuild = self
            .generated_baseline()
            .is_some_and(|baseline| baseline != chemistry || self.sources_changed(doc, &ids));
        (chemistry, rebuild.then_some(ids))
    }

    /// Every current component touched by a surviving source link, including
    /// additions and all fragments after a split. This is the Update target.
    pub fn chemistry_ids(&self, doc: &Document) -> Vec<u64> {
        let mut component: HashSet<_> =
            crate::molecule_names::components(doc, self.linked_atoms.iter().copied())
                .into_iter()
                .flatten()
                .collect();
        let mut ids: Vec<_> = self
            .linked_atoms
            .iter()
            .copied()
            .filter(|id| component.remove(id))
            .collect();
        let mut added: Vec<_> = component.into_iter().collect();
        added.sort_unstable();
        ids.extend(added);
        ids
    }

    /// Live source identities in geometry order. Geometry-only atoms have no
    /// drawing identity and cannot alias an atom created after deletion.
    pub fn geometry_sources(&self) -> Vec<Option<u64>> {
        self.generated.as_ref().map_or_else(
            || self.atoms.iter().map(|a| Some(a.id)).collect(),
            |generated| generated.sources.clone(),
        )
    }

    pub(super) fn symbol<'a>(&'a self, doc: &'a Document, index: usize) -> Option<&'a str> {
        if let Some(generated) = &self.generated {
            generated.elements.get(index).map(String::as_str)
        } else {
            doc.atom(self.atoms.get(index)?.id)
                .map(|a| a.element.as_str())
        }
    }

    pub(super) fn geometry_bonds(&self, doc: &Document) -> Vec<[usize; 2]> {
        if let Some(generated) = &self.generated {
            return generated.bonds.clone();
        }
        Self::drawing_bonds(doc, self.atoms.iter().map(|a| Some(a.id)))
    }

    fn drawing_bonds(
        doc: &Document,
        sources: impl Iterator<Item = Option<u64>>,
    ) -> Vec<[usize; 2]> {
        let index: HashMap<_, _> = sources
            .enumerate()
            .filter_map(|(i, source)| Some((source?, i)))
            .collect();
        // Only fixed attachment endpoints need a drawing atom lookup.
        let anchors = multi_center_ids(doc);
        let pair = |(a, b)| Some([*index.get(&a)?, *index.get(&b)?]);
        let mut bonds = Vec::new();
        for b in &doc.bonds {
            if anchors.contains(&b.a) || anchors.contains(&b.b) {
                bonds.extend(crate::attachments::bond_pairs(doc, b).filter_map(pair));
            } else if let Some(edge) = pair((b.a, b.b)) {
                bonds.push(edge);
            }
        }
        bonds
    }

    /// Commit a linked Studio edit to the generated conformer after updating
    /// the drawing. The caller must first match the original sources and nuclei.
    /// Ordinary drawing edits leave the conformer's frozen chemistry intact.
    pub fn sync_generated_chemistry(&mut self, doc: &Document) {
        let Some(generated) = &mut self.generated else {
            return;
        };
        generated.bonds = Self::drawing_bonds(doc, generated.sources.iter().copied());
        self.fingerprint = Some(self.source_chemistry(doc));
    }

    /// The file geometry's bonds it draws as dashed, not as sticks: a 2D
    /// bond with a dashed or dotted stroke (a partial bond), or one longer
    /// than its two atoms' covalent radii allow. Any other model's bonds,
    /// a saved conformer's included, are all sticks.
    pub(super) fn loose_bonds(&self, doc: &Document) -> HashSet<[usize; 2]> {
        if !self.file_geometry || self.cell.is_some() {
            return HashSet::new();
        }
        let index: HashMap<_, _> = self
            .atoms
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i))
            .collect();
        let reach = |id: u64| {
            doc.atom(id)
                .map_or(0., |a| crate::editing::covalent_radius(&a.element))
        };
        doc.bonds
            .iter()
            .flat_map(|bond| {
                // Order 7 is a partial double: one stroke solid, one dashed.
                let dashed = bond.order == 7
                    || [Some(bond.base_display()), bond.secondary_display.as_deref()]
                        .iter()
                        .any(|stroke| matches!(stroke, Some("dashed" | "dotted")));
                crate::attachments::bond_pairs(doc, bond).map(move |pair| (dashed, pair))
            })
            .filter_map(|(dashed, (a, b))| {
                let (i, j) = (*index.get(&a)?, *index.get(&b)?);
                let (pa, pb) = (self.atoms.get(i)?.xyz, self.atoms.get(j)?.xyz);
                let distance = f64::from(super::length(super::sub(pb, pa)));
                let long = distance > reach(a) + reach(b) + crate::editing::BOND_TOLERANCE;
                (dashed || long).then_some([i, j])
            })
            .collect()
    }

    pub(super) fn freeze_generated(&mut self, doc: &Document) {
        if self.is_file_derived() {
            return;
        }
        if self.generated.is_some() {
            self.fingerprint = Some(self.source_chemistry(doc));
            return;
        }
        let symbols: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, &a.element)).collect();
        let elements = self
            .atoms
            .iter()
            .map(|a| symbols.get(&a.id).copied().cloned())
            .collect::<Option<Vec<_>>>();
        if let Some(elements) = elements {
            let bonds = self.geometry_bonds(doc);
            let sources = self.atoms.iter().map(|a| Some(a.id)).collect();
            self.generated = Some(Generated {
                sources,
                elements,
                bonds,
            });
            self.fingerprint = Some(self.source_chemistry(doc));
            self.index_geometry();
        }
    }

    /// Apply the frozen baseline to the edited model and carry over snapshots
    /// signed against its view immediately before the representation changes.
    pub(super) fn capture_generated(
        &mut self,
        doc: &Document,
        before: Option<(&Document, &Self)>,
        diagram_signatures: &mut Vec<(usize, usize, String)>,
    ) {
        let (source, original) = before.unwrap_or((doc, self));
        let mut baseline = original.clone();
        baseline.freeze_generated(source);
        let capture_geometry = self.generated.is_none() && baseline.generated.is_some();
        let capture_fingerprint = self.fingerprint.is_none() && baseline.fingerprint.is_some();
        if !capture_geometry && !capture_fingerprint {
            return;
        }
        let legacy = self.clone();
        if capture_geometry {
            self.atoms = baseline.atoms;
            self.hydrogens = baseline.hydrogens;
            self.generated = baseline.generated;
        }
        if capture_fingerprint {
            self.fingerprint = baseline.fingerprint;
        }
        // The frozen baseline can come from before a chemical edit. Re-sign
        // only when the visible geometry survives the conversion.
        let Some(points) = legacy.points(doc) else {
            return;
        };
        let shown = legacy.shown(doc);
        if Some(points) != self.points(doc)
            || shown != self.shown(doc)
            || sticks(doc, &legacy, &shown) != sticks(doc, self, &shown)
        {
            return;
        }
        self.resign_generated_snapshots(doc, &legacy, diagram_signatures);
    }

    fn resign_generated_snapshots(
        &mut self,
        doc: &Document,
        legacy: &Self,
        diagrams: &mut Vec<(usize, usize, String)>,
    ) {
        use crate::graphics::MoDiagram;
        use surface::draw::view_signature_on;

        let resign = |saved: &surface::Snapshot, from: &Self, to: &Self| {
            [doc.canvas_theme, doc.canvas_theme.toggled()]
                .into_iter()
                .find(|&theme| saved.view == view_signature_on(doc, from, theme))
                .map(|theme| view_signature_on(doc, to, theme))
        };
        let set_view = |saved: &mut Option<surface::Snapshot>, view| {
            if let (Some(saved), Some(view)) = (saved, view) {
                saved.view = view;
            }
        };

        if let Some(figure) = &self.surface {
            let view = figure
                .snapshot
                .as_ref()
                .and_then(|saved| resign(saved, legacy, self));
            if let Some(figure) = &mut self.surface {
                set_view(&mut figure.snapshot, view);
            }
        }
        let orbital_views: Vec<_> = self
            .panels
            .iter()
            .map(|panel| {
                let saved = panel.figure.snapshot.as_ref()?;
                resign(
                    saved,
                    &panel_model(legacy, &panel.figure),
                    &panel_model(self, &panel.figure),
                )
            })
            .collect();
        for (panel, view) in self.panels.iter_mut().zip(orbital_views) {
            set_view(&mut panel.figure.snapshot, view);
        }
        if let Some(volume) = &self.volume {
            let view = volume
                .snapshot
                .as_ref()
                .and_then(|saved| resign(saved, legacy, self));
            let cube_views: Vec<_> = volume
                .panels
                .iter()
                .map(|panel| {
                    let saved = panel.snapshot.as_ref()?;
                    resign(
                        saved,
                        &cube_panel_model(legacy, panel),
                        &cube_panel_model(self, panel),
                    )
                })
                .collect();
            if let Some(volume) = &mut self.volume {
                set_view(&mut volume.snapshot, view);
                for (panel, view) in volume.panels.iter_mut().zip(cube_views) {
                    set_view(&mut panel.snapshot, view);
                }
            }
        }
        for (graphic, mo) in doc
            .graphics
            .iter()
            .enumerate()
            .filter_map(|(i, g)| Some((i, g.mo.as_ref()?)))
        {
            if !mo.molecule.is_some_and(|id| self.contains(id)) {
                continue;
            }
            for (picture, p) in mo.pictures.iter().enumerate() {
                if let Some(saved) = &p.figure.snapshot
                    && let Some(view) = resign(
                        saved,
                        &MoDiagram::orbital_view(legacy, &p.figure),
                        &MoDiagram::orbital_view(self, &p.figure),
                    )
                {
                    diagrams.push((graphic, picture, view));
                }
            }
        }
    }

    /// Generated geometry uses only local indices, including hydrogen parents.
    fn index_geometry(&mut self) {
        let indices: HashMap<_, _> = self
            .atoms
            .iter()
            .enumerate()
            .map(|(index, atom)| (atom.id, index as u64))
            .collect();
        for hydrogen in &mut self.hydrogens {
            if let Some(index) = indices.get(&hydrogen.parent) {
                hydrogen.parent = *index;
            }
        }
        for (index, atom) in self.atoms.iter_mut().enumerate() {
            atom.id = index as u64;
        }
    }
}

/// Upgrade absent legacy source lists at the persistence boundary, rather
/// than giving an empty list a second meaning throughout the model lifecycle.
pub(crate) fn deserialize_models<'de, D>(deserializer: D) -> Result<Vec<Model3d>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut models = Vec::<Model3d>::deserialize(deserializer)?;
    for model in &mut models {
        if model.linked_atoms.is_empty() && model.generated.is_none() {
            model.linked_atoms = model.atoms.iter().map(|a| a.id).collect();
        }
    }
    Ok(models)
}

#[derive(Serialize)]
struct ChemicalAtom<'a> {
    element: &'a str,
    charge: i32,
    isotope: u32,
    radicals: u8,
    explicit_hydrogens: u32,
    no_implicit: bool,
    aromatic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fixed_targets: Option<Vec<usize>>,
}

#[derive(Serialize)]
struct ChemicalBond {
    a: usize,
    b: usize,
    order: u8,
}

#[derive(Serialize)]
struct PerceivedChemistry {
    valences: Vec<(u32, u32)>,
    atoms: Vec<(u8, Option<u32>)>,
    bonds: Vec<(u8, Vec<usize>, bool)>,
}

/// Legacy chemistry digest used by calculation baselines, which serialize
/// fixed attachment topology separately. Keep its bytes stable for saved results.
pub(crate) fn fingerprint(doc: &Document, ids: &[u64]) -> String {
    chemical_fingerprint(doc, ids, false)
}

/// Chemistry of a drawing selection before or after attaching a conformer.
pub fn generated_fingerprint(doc: &Document, ids: &[u64]) -> String {
    chemical_fingerprint(doc, ids, true)
}

/// FNV-1a over dedicated chemistry records in persistent geometry/source order.
/// Presentation fields and nondirectional endpoint order never enter the digest.
fn chemical_fingerprint(doc: &Document, ids: &[u64], fixed_targets: bool) -> String {
    let mapping: HashMap<_, _> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let index = |id| mapping.get(&id).copied().unwrap_or_default();
    let mut ordered = crate::editing::analysis_document(doc, ids);
    ordered.models.clear();
    ordered.atoms.sort_by_key(|a| index(a.id));
    // Legacy stereo priorities include atom maps before comparing substituent
    // graphs. They are annotations, so omit them from this detached perception
    // input just as analysis_document omits cached CIP labels.
    for atom in &mut ordered.atoms {
        atom.map_num = 0;
    }
    // Sort by chemical endpoints while retaining the direction of stereo
    // markers for perception. Ordinary and aromatic bonds may be reversed by
    // a presentation tool without changing either their graph or stereo.
    for bond in &mut ordered.bonds {
        let directed = matches!(bond.order, 0 | 5)
            || !bond.projection && bond.order == 1 && crate::bonds::is_stereo_marker(&bond.display);
        if !directed && index(bond.a) > index(bond.b) {
            bond.reverse();
        }
    }
    ordered.bonds.sort_by_key(|b| {
        let (a, b) = (index(b.a), index(b.b));
        (a.min(b), a.max(b))
    });
    let atoms: Vec<_> = ordered
        .atoms
        .iter()
        .map(|a| ChemicalAtom {
            element: &a.element,
            charge: a.charge,
            isotope: a.isotope,
            radicals: a.radical_electrons,
            explicit_hydrogens: a.explicit_h,
            no_implicit: a.no_implicit,
            aromatic: a.aromatic,
            fixed_targets: (fixed_targets
                && a.attachment == Some(crate::attachments::Kind::MultiCenter))
            .then(|| {
                let mut targets: Vec<_> = a.centroid.iter().map(|&id| index(id)).collect();
                targets.sort_unstable();
                targets
            }),
        })
        .collect();
    let bonds: Vec<_> = ordered
        .bonds
        .iter()
        .map(|bond| {
            let (mut a, mut b) = (index(bond.a), index(bond.b));
            if !matches!(bond.order, 0 | 5) && a > b {
                std::mem::swap(&mut a, &mut b);
            }
            ChemicalBond {
                a,
                b,
                order: bond.order,
            }
        })
        .collect();
    let perceived = crate::chemistry::document::prepare(&ordered)
        .ok()
        .map(|molecule| {
            let state = molecule.state;
            PerceivedChemistry {
                valences: state
                    .valences
                    .iter()
                    .map(|v| (v.explicit_valence, v.implicit_hydrogens))
                    .collect(),
                atoms: state
                    .metadata
                    .atoms
                    .iter()
                    .map(|a| (a.chiral_tag, a.chiral_permutation))
                    .collect(),
                bonds: state
                    .metadata
                    .bonds
                    .into_iter()
                    .map(|b| (b.stereo, b.stereo_atoms, b.unknown_stereo))
                    .collect(),
            }
        });
    let bytes = serde_json::to_vec(&(2u8, atoms, bonds, perceived)).unwrap_or_default();
    let hash = bytes.into_iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

/// Capture current chemical stereo before an old layout moves its atoms.
pub(super) fn current_stereo(doc: &Document, model: &Model3d) -> Drawn {
    let mut captured = Drawn::of(doc, model);
    let mut part = crate::editing::analysis_document(doc, &model.chemistry_ids(doc));
    part.models.clear();
    let Ok(molecule) = crate::chemistry::document::prepare(&part) else {
        return captured;
    };
    let index: HashMap<_, _> = molecule
        .ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let mut neighbors: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut bonds = HashMap::new();
    for (index, bond) in molecule.state.graph.bonds.iter().enumerate() {
        let Some((&a, &b)) = molecule.ids.get(bond.a).zip(molecule.ids.get(bond.b)) else {
            continue;
        };
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
        bonds.insert((a.min(b), a.max(b)), (index, a, bond.order));
    }
    for (id, _, _, stereo) in &mut captured.atoms {
        let Some(metadata) = index
            .get(id)
            .and_then(|index| molecule.state.metadata.atoms.get(*index))
        else {
            continue;
        };
        *stereo = match metadata.chiral_tag {
            0 => None,
            tag => Some(AtomStereo {
                winding: if tag == 1 { "cw" } else { "ccw" }.into(),
                neighbors: neighbors.get(id).cloned().unwrap_or_default(),
            }),
        };
    }
    for (a, b, stereo, atoms, authoritative) in &mut captured.bonds {
        let Some((index, start, order)) = bonds.get(&((*a).min(*b), (*a).max(*b))) else {
            continue;
        };
        let Some(metadata) = molecule.state.metadata.bonds.get(*index) else {
            continue;
        };
        let Some(mut refs) = metadata
            .stereo_atoms
            .iter()
            .map(|index| molecule.ids.get(*index).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if a != start {
            refs.reverse();
        }
        *stereo = match metadata.stereo {
            1 => Some("any"),
            2 => Some("z"),
            3 => Some("e"),
            4 => Some("cis"),
            5 => Some("trans"),
            _ => None,
        }
        .map(String::from);
        *atoms = refs;
        *authoritative |= *order == 2;
    }
    captured
}

#[cfg(test)]
mod tests;

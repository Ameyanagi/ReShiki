//! Bounded adapter to the Rust COSMolKit molecular mechanics implementation.
use super::{
    Ensemble, EnsembleMember, ForceField, MAX_COORDINATES, Operation, Request, Response,
    cage::Cage, uff_shape_refusal, valid_coordinate,
};
use cosmolkit::{
    AddHsParams, AtomId, AtomSpec, BondOrder, BondSpec, BondStereo, ChiralTag, Element,
    EmbedFailureCause, EmbedMultipleConfsResult, EmbedParams, EmbedTermination,
    ForceFieldMinimizeParams, MmffForceFieldParams, MmffPropertiesParams, MmffVariant,
    MolecularForceField, Molecule, MoleculeBuilder, PropertyValue, StructureTagParams,
    UffForceFieldParams,
};

mod relaxed;

type Result<T> = std::result::Result<T, String>;
const ORIGINAL_INDEX: &str = "_reshikiGeometryOriginalIndex";

fn require(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn molecule(request: &Request) -> Result<Molecule> {
    let mut builder = MoleculeBuilder::new();
    let mut ids = Vec::with_capacity(request.atoms.len());
    for (index, atom) in request.atoms.iter().enumerate() {
        require(
            request.relaxed
                || matches!(
                    atom.atomic_number,
                    1 | 5 | 6 | 7 | 8 | 9 | 14 | 15 | 16 | 17 | 33 | 34 | 35 | 53
                ),
            format!("atom {index}: query, metal, or unsupported element"),
        )?;
        require(
            request.relaxed || atom.radical == 0,
            format!("atom {index}: radicals are unsupported"),
        )?;
        require(
            (-8..=8).contains(&atom.charge),
            format!("atom {index}: formal charge is outside supported range"),
        )?;
        let element =
            Element::from_atomic_number(atom.atomic_number as u8).ok_or("Invalid element")?;
        let tag = match atom.chiral_tag {
            0 => ChiralTag::Unspecified,
            1 => ChiralTag::TetrahedralCw,
            2 => ChiralTag::TetrahedralCcw,
            _ => return Err("Unsupported atom stereo".into()),
        };
        let mut spec = AtomSpec::new(element)
            .with_formal_charge(atom.charge as i8)
            .with_explicit_hydrogens(atom.explicit_h as u8)
            .with_radical_electrons(atom.radical as u8)
            .with_no_implicit(atom.no_implicit)
            .with_aromatic(atom.aromatic)
            .with_chiral_tag(tag)
            .with_prop(ORIGINAL_INDEX, index as u32)
            .map_err(|error| error.to_string())?;
        if atom.isotope != 0 {
            spec = spec.with_isotope(atom.isotope as u16);
        }
        ids.push(builder.add_atom(spec));
    }
    let mut neighbors = vec![Vec::new(); ids.len()];
    for (index, bond) in request.bonds.iter().enumerate() {
        let order = match bond.order {
            1 => BondOrder::Single,
            2 => BondOrder::Double,
            3 => BondOrder::Triple,
            4 if request.relaxed => BondOrder::Quadruple,
            7 if request.relaxed => BondOrder::OneAndHalf,
            12 => BondOrder::Aromatic,
            17 if request.relaxed => BondOrder::Dative,
            _ => {
                return Err(format!(
                    "bond {index}: query or coordination bond is unsupported"
                ));
            }
        };
        let stereo = match bond.stereo {
            0 => BondStereo::None,
            1 => BondStereo::Any,
            2 => BondStereo::Z,
            3 => BondStereo::E,
            4 => BondStereo::Cis,
            5 => BondStereo::Trans,
            _ => return Err("Unsupported bond stereo".into()),
        };
        let mut spec = BondSpec::new(ids[bond.a], ids[bond.b], order)
            .with_aromatic(bond.aromatic || bond.order == 12)
            .with_stereo(stereo);
        if let Some([a, b]) = bond.stereo_atoms {
            spec = spec.with_stereo_atoms(ids[a], ids[b]);
        }
        builder.add_bond(spec).map_err(|error| error.to_string())?;
        neighbors[bond.a].push(bond.b);
        neighbors[bond.b].push(bond.a);
    }
    let mut reached = vec![false; ids.len()];
    let mut pending = vec![0];
    reached[0] = true;
    while let Some(index) = pending.pop() {
        for &neighbor in &neighbors[index] {
            if !reached[neighbor] {
                reached[neighbor] = true;
                pending.push(neighbor);
            }
        }
    }
    require(
        reached.iter().all(|value| *value),
        "geometry requests must contain one connected covalent component",
    )?;
    let built = builder.build().map_err(|error| error.to_string())?;
    let mol = if request.relaxed {
        relaxed::prepare(&built, &request.atoms)?
    } else {
        built.sanitize().map_err(|error| error.to_string())?
    };
    require(
        request.relaxed
            || mol
                .topology()
                .atoms
                .iter()
                .all(|atom| atom.radical_electrons() == 0),
        "sanitization produced an unsupported radical",
    )?;
    Ok(mol)
}

fn with_hydrogens(mol: &Molecule, original_count: usize, add_coords: bool) -> Result<Molecule> {
    let mol = mol
        .with_hydrogens_with_params(&AddHsParams {
            add_coords,
            ..Default::default()
        })
        .map_err(|error| error.to_string())?;
    require(
        mol.num_atoms() <= MAX_COORDINATES,
        "hydrogen-expanded atom count exceeds 4096",
    )?;
    validate_original_order(&mol, original_count)?;
    Ok(mol)
}

fn validate_original_order(mol: &Molecule, original_count: usize) -> Result<()> {
    require(
        mol.num_atoms() >= original_count,
        "calculation lost original atoms",
    )?;
    for (index, atom) in mol.topology().atoms.iter().take(original_count).enumerate() {
        require(
            matches!(atom.prop(ORIGINAL_INDEX), Some(PropertyValue::UInt(value)) if *value as usize == index),
            "hydrogen expansion changed original atom ordering",
        )?;
    }
    Ok(())
}

fn hydrogen_parents(mol: &Molecule, original_count: usize) -> Result<Vec<usize>> {
    let mut result = Vec::with_capacity(mol.num_atoms() - original_count);
    for index in original_count..mol.num_atoms() {
        require(
            mol.topology().atoms[index].atomic_number() == 1,
            "hydrogen expansion appended a non-hydrogen atom",
        )?;
        let mut parents = mol.bonds().iter().filter_map(|bond| {
            if bond.begin().index() == index {
                Some(bond.end().index())
            } else if bond.end().index() == index {
                Some(bond.begin().index())
            } else {
                None
            }
        });
        let parent = parents.next().ok_or("calculation hydrogen has no parent")?;
        require(
            parent < original_count && parents.next().is_none(),
            "calculation hydrogen must have exactly one original parent",
        )?;
        result.push(parent);
    }
    Ok(result)
}

fn check_field_parameters(mol: &Molecule, field: ForceField) -> Result<()> {
    if field == ForceField::UFF {
        require(
            mol.uff_has_all_molecule_params()
                .map_err(|error| error.to_string())?,
            "UFF parameters are unavailable for this molecule",
        )
    } else {
        // COSMolKit keeps MMFF's kekulized, MMFF-aromatic graph private:
        // each field build prepares it on a detached copy. ETKDG and cage
        // admission therefore see the sanitized graph, as with UFF and as in
        // RDKit's usual embed-then-MMFF workflow.
        let properties = mol
            .mmff_properties_with_params(&MmffPropertiesParams {
                mmff_variant: variant(field),
            })
            .map_err(|error| {
                format!("MMFF parameters are unavailable for this molecule: {error}")
            })?;
        require(
            properties.is_valid(),
            "MMFF parameters are unavailable for this molecule",
        )
    }
}

fn variant(field: ForceField) -> MmffVariant {
    if field == ForceField::MMFF94s {
        MmffVariant::Mmff94s
    } else {
        MmffVariant::Mmff94
    }
}

// Thresholds are explicit: COSMolKit's defaults cut off nonbonded terms
// (MMFF 100, UFF 10), while this solver keeps every interaction.
fn force_field(mol: &Molecule, field: ForceField) -> Result<MolecularForceField> {
    if field == ForceField::UFF {
        // Requests already contain one connected component. Keeping all pairs
        // therefore changes no physical interactions, and avoids UFF's optional
        // getMolFrags path which would strictly sanitize a detached copy again
        // and discard relaxed or fallback UFF hybridizations.
        mol.uff_force_field_with_params(&UffForceFieldParams::new(None, f64::INFINITY, false))
            .map_err(|error| format!("UFF force field is unavailable for this molecule: {error}"))
    } else {
        mol.mmff_force_field_with_params(&MmffForceFieldParams::new(
            None,
            variant(field),
            f64::INFINITY,
            true,
        ))
        .map_err(|error| format!("MMFF force field is unavailable for this molecule: {error}"))
    }
}

fn energy(field: &MolecularForceField) -> Result<f64> {
    let value = field.energy().map_err(|error| error.to_string())?;
    require(value.is_finite(), "force field produced a nonfinite energy")?;
    Ok(value)
}

struct StereoExpectation {
    atoms: Vec<(usize, ChiralTag)>,
    bonds: Vec<(usize, usize, usize, usize, bool)>,
}

impl StereoExpectation {
    fn new(mol: &Molecule) -> Result<Self> {
        let mut atoms = Vec::new();
        for atom in &mol.topology().atoms {
            if atom.chiral_tag() == ChiralTag::Unspecified {
                continue;
            }
            let index = atom.id().index();
            let degree = mol
                .bonds()
                .iter()
                .filter(|bond| bond.begin().index() == index || bond.end().index() == index)
                .count();
            require(
                (3..=4).contains(&degree),
                format!("atom {index}: invalid tetrahedral stereo degree"),
            )?;
            atoms.push((index, atom.chiral_tag()));
        }
        let mut bonds = Vec::new();
        for bond in mol.bonds() {
            if !matches!(
                bond.stereo(),
                BondStereo::Z | BondStereo::E | BondStereo::Cis | BondStereo::Trans
            ) {
                continue;
            }
            let refs = bond
                .stereo_atoms()
                .ok_or("specified double bond has no stereo references")?;
            bonds.push((
                bond.begin().index(),
                bond.end().index(),
                refs[0].index(),
                refs[1].index(),
                matches!(bond.stereo(), BondStereo::Z | BondStereo::Cis),
            ));
        }
        Ok(Self { atoms, bonds })
    }

    fn validate(&self, mol: &Molecule, coordinates: &[[f64; 3]]) -> Result<()> {
        validate_coordinates(mol, coordinates)?;
        if !self.atoms.is_empty() {
            let derived = mol
                .with_only_3d_conformer(coordinates.to_vec())
                .map_err(|error| error.to_string())?
                .with_chiral_tags_from_structure_with_params(&StructureTagParams {
                    conformer_id: 0,
                    replace_existing_tags: true,
                })
                .map_err(|error| error.to_string())?;
            for &(index, expected) in &self.atoms {
                let mut tag = derived.topology().atoms[index].chiral_tag();
                let atom = &mol.topology().atoms[index];
                let neighbors = mol.topology().adjacency.neighbors_of(index);
                // COSMolKit embeds tagged pyramidal amines, but its 3D tag
                // reader skips N with only three neighbours.
                if tag == ChiralTag::Unspecified
                    && atom.atomic_number() == 7
                    && atom.formal_charge() == 0
                    && atom.hybridization() == cosmolkit::Hybridization::Sp3
                    && let [a, b, c] = neighbors
                    && neighbors
                        .iter()
                        .all(|n| mol.bonds()[n.bond.index()].order() == BondOrder::Single)
                {
                    tag = match reshiki_qcdata::pyramidal_ccw(
                        [index, a.atom_index, b.atom_index, c.atom_index].map(|i| coordinates[i]),
                    ) {
                        Some(true) => ChiralTag::TetrahedralCcw,
                        Some(false) => ChiralTag::TetrahedralCw,
                        None => ChiralTag::Unspecified,
                    };
                }
                require(
                    tag == expected,
                    format!("atom {index}: specified tetrahedral stereo inverted or degenerated"),
                )?;
            }
        }
        for &(a, b, ref_a, ref_b, same_side) in &self.bonds {
            let axis = sub(coordinates[b], coordinates[a]);
            let axis2 = dot(axis, axis);
            require(axis2 > 1e-8, "specified double-bond endpoints coincide")?;
            let u = sub(coordinates[ref_a], coordinates[a]);
            let v = sub(coordinates[ref_b], coordinates[b]);
            let u = sub(u, scale(axis, dot(u, axis) / axis2));
            let v = sub(v, scale(axis, dot(v, axis) / axis2));
            let norm2 = dot(u, u) * dot(v, v);
            require(
                norm2 > 1e-12,
                "specified double-bond stereo references are collinear",
            )?;
            let cosine = dot(u, v) / norm2.sqrt();
            require(
                cosine.abs() >= 0.8 && (cosine > 0.) == same_side,
                "specified double-bond stereo inverted or degenerated",
            )?;
        }
        Ok(())
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: [f64; 3], value: f64) -> [f64; 3] {
    a.map(|x| x * value)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn validate_coordinates(mol: &Molecule, coordinates: &[[f64; 3]]) -> Result<()> {
    require(
        coordinates.len() == mol.num_atoms() && coordinates.iter().all(valid_coordinate),
        "invalid all-atom calculation coordinates",
    )
}

fn validate_geometry(mol: &Molecule, coordinates: &[[f64; 3]]) -> Result<()> {
    validate_coordinates(mol, coordinates)?;
    for bond in mol.bonds() {
        let delta = sub(
            coordinates[bond.begin().index()],
            coordinates[bond.end().index()],
        );
        require(
            (0.04..=16.).contains(&dot(delta, delta)),
            "optimized covalent bond is collapsed or exceeds 4 Angstrom",
        )?;
    }
    for (index, &point) in coordinates.iter().enumerate() {
        for &other in &coordinates[index + 1..] {
            let delta = sub(point, other);
            require(
                dot(delta, delta) >= 0.04,
                "optimized atoms overlap within 0.2 Angstrom",
            )?;
        }
    }
    Ok(())
}

/// UFF has only octahedral (90°) angle types for the f block and a square
/// planar one for xenon, so it builds CeF3 or GdCl3 with 90° angles, ThCl4
/// square planar and XeF2 bent. Generation refuses those drawings, counting
/// each atom's drawn bonds: f-block centres with three or four, and any
/// bonded noble gas. Two- and six-coordinate f-block centres (uranyl, UF6,
/// hexanitratocerate) come out right and are built.
fn refuse_shapes_uff_gets_wrong(request: &Request) -> Result<()> {
    if let Some((index, count)) = uff_shape_refusal(&request.atoms, &request.bonds) {
        let number = request.atoms[index].atomic_number;
        let symbol = cosmolkit_core::rdkit_element_symbol(number as u8).unwrap_or("?");
        return Err(format!(
            "ReShiki can't build a reliable 3D shape for this yet: UFF has no correct geometry for 3- and 4-coordinate lanthanides/actinides or noble-gas compounds such as XeF2 ({symbol} has {count} bond{})",
            if count == 1 { "" } else { "s" }
        ));
    }
    Ok(())
}

// UFF has no 1-3 repulsion, and some of its angle terms also have a minimum
// at 0°: at an octahedral (sp3d2) centre, (1 - cos 4θ) / 16 has minima at 0°,
// 90° and 180° with a barrier at 45°. Ligands that cross such a barrier slide
// onto RDKit's 30° penalty wall (UF6 from a flat drawing: F···F 1.19 Å; PF5
// from ETKDG). Real angles between two ligands of one atom stay above 45°
// unless the two are bonded to each other, as in an η2 alkene, which is not
// checked.
fn reject_collapsed_ligands(mol: &Molecule, coordinates: &[[f64; 3]]) -> Result<()> {
    let adjacency = &mol.topology().adjacency;
    for atom in &mol.topology().atoms {
        let centre = atom.id().index();
        let ligands = adjacency.neighbors_of(centre);
        for (index, a) in ligands.iter().enumerate() {
            for b in &ligands[index + 1..] {
                let (a, b) = (a.atom_index, b.atom_index);
                if adjacency
                    .neighbors_of(a)
                    .iter()
                    .any(|neighbor| neighbor.atom_index == b)
                {
                    continue;
                }
                let u = sub(coordinates[a], coordinates[centre]);
                let v = sub(coordinates[b], coordinates[centre]);
                let cosine = dot(u, v) / (dot(u, u) * dot(v, v)).sqrt();
                require(
                    cosine < std::f64::consts::FRAC_1_SQRT_2,
                    format!(
                        "atoms {a} and {b} collapsed to {:.0} degrees at atom {centre}",
                        cosine.clamp(-1., 1.).acos().to_degrees()
                    ),
                )?;
            }
        }
    }
    Ok(())
}

// Test the principal extents, not the drawing's z coordinates: a flat drawing
// remains flat after rotation. A conservative thickness threshold also avoids
// treating roundoff or tiny display offsets as a physical starting geometry.
fn has_three_dimensional_extent(coordinates: &[[f64; 3]]) -> bool {
    if coordinates.len() < 4 || !coordinates.iter().all(valid_coordinate) {
        return false;
    }
    let count = coordinates.len() as f64;
    let center: [f64; 3] =
        std::array::from_fn(|axis| coordinates.iter().map(|p| p[axis]).sum::<f64>() / count);
    let mut covariance = [[0.; 3]; 3];
    for &point in coordinates {
        let delta = sub(point, center);
        for row in 0..3 {
            for column in 0..3 {
                covariance[row][column] += delta[row] * delta[column] / count;
            }
        }
    }
    let (mut extents, _) = principal_axes(covariance);
    extents.sort_by(f64::total_cmp);
    extents[0] > 1e-4 && extents[0] > extents[2] * 1e-4
}

// Jacobi diagonalization of a 3×3 symmetric matrix. Each axis is paired
// with the diagonal entry for its eigenvalue.
fn principal_axes(mut covariance: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    for _ in 0..24 {
        let (p, q) = [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .max_by(|&(a, b), &(c, d)| covariance[a][b].abs().total_cmp(&covariance[c][d].abs()))
            .unwrap();
        let off_diagonal = covariance[p][q];
        let trace = covariance[0][0] + covariance[1][1] + covariance[2][2];
        if off_diagonal.abs() <= trace.abs() * 1e-14 {
            break;
        }
        let angle = 0.5 * (2. * off_diagonal).atan2(covariance[q][q] - covariance[p][p]);
        let (sin, cos) = angle.sin_cos();
        let pp = covariance[p][p];
        let qq = covariance[q][q];
        covariance[p][p] = cos * cos * pp - 2. * sin * cos * off_diagonal + sin * sin * qq;
        covariance[q][q] = sin * sin * pp + 2. * sin * cos * off_diagonal + cos * cos * qq;
        covariance[p][q] = 0.;
        covariance[q][p] = 0.;
        // A 3×3 covariance matrix has one axis outside the pivot pair.
        let other = 3 - p - q;
        let op = covariance[other][p];
        let oq = covariance[other][q];
        covariance[other][p] = cos * op - sin * oq;
        covariance[p][other] = covariance[other][p];
        covariance[other][q] = sin * op + cos * oq;
        covariance[q][other] = covariance[other][q];
        let (u, v) = (axes[p], axes[q]);
        axes[p] = std::array::from_fn(|i| cos * u[i] - sin * v[i]);
        axes[q] = std::array::from_fn(|i| sin * u[i] + cos * v[i]);
    }
    ([covariance[0][0], covariance[1][1], covariance[2][2]], axes)
}

fn existing_coordinates(
    original: &Molecule,
    mol: &Molecule,
    expected: &StereoExpectation,
    cage: Option<&Cage>,
    request: &Request,
) -> Result<Vec<[f64; 3]>> {
    validate_geometry(original, &request.coordinates)?;
    require(
        has_three_dimensional_extent(&request.coordinates),
        "starting geometry is flat, dimensionless, or has insufficient 3D extent",
    )?;
    let positioned = original
        .with_only_3d_conformer(request.coordinates.clone())
        .map_err(|error| error.to_string())?;
    let expanded = with_hydrogens(&positioned, request.atoms.len(), true)?;
    require(
        expanded.num_atoms() == mol.num_atoms()
            && hydrogen_parents(&expanded, request.atoms.len())?
                == hydrogen_parents(mol, request.atoms.len())?,
        "coordinate-aware hydrogen expansion changed the calculation atom mapping",
    )?;
    let coordinates = expanded
        .conformers_3d()
        .first()
        .ok_or("coordinate-aware hydrogen expansion lost the starting geometry")?
        .coordinates()
        .to_vec();
    validate_geometry(mol, &coordinates)?;
    expected.validate(mol, &coordinates)?;
    if let Some(cage) = cage {
        cage.validate(mol, &coordinates)?;
    }
    Ok(coordinates)
}

fn embedding_parameters(request: &Request, threads: usize) -> EmbedParams {
    let mut parameters = EmbedParams::etkdg_v3();
    parameters.random_seed = request.seed;
    parameters.num_threads = threads.min(request.conformers as usize) as i32;
    parameters.max_iterations = 100;
    parameters.timeout = 10;
    parameters.enforce_chirality = true;
    parameters.use_random_coords = request.ensemble.is_some();
    parameters.prune_rms_thresh = if request.ensemble.is_some() {
        -1.0
    } else {
        0.1
    };
    // Symmetry-aware pruning first enumerates the molecule's automorphisms,
    // with no deadline; for a symmetric C96H24 flake that search alone
    // outlasts the worker. Compare heavy atoms in atom order instead. Most
    // molecules prune as before. A symmetric one, or one whose nitro or
    // carboxylate oxygens could swap, may keep a symmetry copy of a seed,
    // which costs one more minimization; isotopic hydrogens (D, T) no longer
    // count toward the RMS.
    parameters.use_symmetry_for_pruning = false;
    parameters.clear_conformers = true;
    // Validation leaves room for each one-based conformer index in signed i32.
    parameters.enable_sequential_random_seeds = true;
    parameters.track_failures = true;
    parameters
}

fn embedding_failures(parameters: &EmbedParams) -> String {
    parameters
        .failures
        .iter()
        .enumerate()
        .filter(|(_, count)| **count != 0)
        .map(|(i, count)| format!("{i}:{count}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, PartialEq, Eq)]
enum EmbeddingRetry {
    WithoutBasicKnowledge,
    RandomCoordinates,
    SingleConformer,
}

fn embedding_retry(embedded: &EmbedMultipleConfsResult) -> Option<EmbeddingRetry> {
    // Pruning can time out after retaining some conformers.
    if !embedded.conf_ids.is_empty() || embedded.termination == EmbedTermination::Interrupted {
        return None;
    }
    let parameters = &embedded.params;
    let count = |cause: EmbedFailureCause| {
        u64::from(
            parameters
                .failures
                .get(cause as usize)
                .copied()
                .unwrap_or(0),
        )
    };
    let failures: u64 = parameters
        .failures
        .iter()
        .map(|&count| u64::from(count))
        .sum();
    if parameters.use_basic_knowledge && count(EmbedFailureCause::EtkMinimization) * 2 > failures {
        Some(EmbeddingRetry::WithoutBasicKnowledge)
    } else if !parameters.use_random_coords
        && count(EmbedFailureCause::InitialCoords) * 2 > failures
    {
        // Large flexible molecules (dendrimers, long chains) rarely give a
        // Euclidean random distance matrix, so the eigenvector start fails at
        // once. RDKit recommends random starting coordinates for them.
        Some(EmbeddingRetry::RandomCoordinates)
    } else if embedded.requested_num_confs > 1 && embedded.termination == EmbedTermination::TimedOut
    {
        Some(EmbeddingRetry::SingleConformer)
    } else {
        None
    }
}

fn embed(
    mol: &Molecule,
    request: &Request,
    cage: Option<&Cage>,
    threads: usize,
    diagnostics: &mut Vec<String>,
) -> Result<(EmbedMultipleConfsResult, &'static str)> {
    let mut parameters = embedding_parameters(request, threads);
    let mut method = if parameters.use_random_coords {
        "Rust random-start ETKDGv3"
    } else {
        "Rust ETKDGv3"
    };
    let mut calls = 0;
    let mut conformers = request.conformers;
    if cage.is_some() {
        // One seeded attempt diagnoses the known planarity incompatibility.
        // With clear_confs and one candidate, RMS pruning cannot reject it.
        let mut trial = parameters.clone();
        // Diagnose the eigenvector-start planarity failure even when the
        // production ensemble uses random starting coordinates.
        trial.use_random_coords = false;
        trial.max_iterations = 1;
        trial.num_threads = 1;
        trial.prune_rms_thresh = -1.;
        // The embedder returns its failure counters in the run parameters.
        let trial = mol
            .with_3d_conformers_result_with_params(1, &trial)
            .map_err(|error| error.to_string())?;
        calls += 1;
        let planarity_rejected = trial.termination == EmbedTermination::Completed
            && trial.conf_ids.is_empty()
            && trial.params.failures[EmbedFailureCause::EtkMinimization as usize] == 1;
        if planarity_rejected {
            parameters.use_basic_knowledge = false;
            method = "Rust cage ETDG";
            diagnostics.push(format!(
                "initialization=cage-ETDG; closed sp2 carbon cage; ETKDGv3 planarity trial rejected; trial_attempt_limit=1; trial_failure_counters={}; basic_knowledge=false; experimental_torsions=true",
                embedding_failures(&trial.params)
            ));
        }
    }
    loop {
        calls += 1;
        let embedded = match mol.with_3d_conformers_result_with_params(conformers, &parameters) {
            Ok(embedded) => embedded,
            Err(error) => {
                if request.relaxed
                    && request.rough
                    && request.ensemble.is_none()
                    && request.coordinates.is_empty()
                    && let Some(points) = relaxed::star_seed_after_embedding_error(mol)
                {
                    diagnostics.push(format!(
                        "initialization=rough-star; terminal ligands around one unsupported UFF shape; ETKDG strict-valence rejection={}",
                        error.to_string().chars().take(512).collect::<String>()
                    ));
                    let molecule = mol
                        .with_only_3d_conformer(points)
                        .map_err(|error| error.to_string())?;
                    return Ok((
                        EmbedMultipleConfsResult {
                            molecule,
                            conf_ids: vec![0],
                            termination: EmbedTermination::Completed,
                            requested_num_confs: conformers,
                            params: parameters,
                        },
                        "Rust rough star",
                    ));
                }
                return Err(error.to_string());
            }
        };
        // Each call retains its 100-attempt/10-second limits; the disposable
        // worker also bounds the entire operation. Count the cage pilot here.
        if calls >= 3 {
            return Ok((embedded, method));
        }
        match embedding_retry(&embedded) {
            Some(EmbeddingRetry::WithoutBasicKnowledge) => {
                diagnostics.push(format!(
                    "initialization=ETDG-fallback; requested={}; actual_count={conformers}; seed={}; prior_embedding_failure_counters={}; basic_knowledge=false; experimental_torsions=true; embedding_call_limit=3",
                    request.conformers, request.seed, embedding_failures(&embedded.params)
                ));
                parameters.use_basic_knowledge = false;
                method = if parameters.use_random_coords {
                    "Rust random-start ETDG"
                } else {
                    "Rust ETDG fallback"
                };
            }
            Some(EmbeddingRetry::RandomCoordinates) => {
                diagnostics.push(format!(
                    "initialization=random-coordinates; requested={}; actual_count={conformers}; seed={}; prior_embedding_failure_counters={}; random_coordinates=true; embedding_call_limit=3",
                    request.conformers, request.seed, embedding_failures(&embedded.params)
                ));
                parameters.use_random_coords = true;
                method = if parameters.use_basic_knowledge {
                    "Rust random-start ETKDGv3"
                } else {
                    "Rust random-start ETDG"
                };
            }
            Some(EmbeddingRetry::SingleConformer) => {
                diagnostics.push(format!(
                    "initialization=single-conformer; requested={}; prior_actual_count={conformers}; actual_count=1; seed={}; prior_embedding_failure_counters={}; embedding_call_limit=3",
                    request.conformers, request.seed, embedding_failures(&embedded.params)
                ));
                conformers = 1;
                parameters.num_threads = 1;
                // With no existing conformers, this has no pruning effect.
                parameters.prune_rms_thresh = -1.;
            }
            None => return Ok((embedded, method)),
        }
    }
}

struct Candidate {
    coordinates: Vec<[f64; 3]>,
    initial_energy: f64,
    energy: f64,
    converged: bool,
    rough_start_note: Option<String>,
}

fn embedded_candidate(
    mol: &Molecule,
    coordinates: &[[f64; 3]],
    expected: &StereoExpectation,
    cage: Option<&Cage>,
    request: &Request,
) -> Result<Candidate> {
    validate_geometry(mol, coordinates)?;
    expected.validate(mol, coordinates)?;
    if let Some(cage) = cage {
        cage.validate(mol, coordinates)?;
    }
    let positioned = mol
        .with_only_3d_conformer(coordinates.to_vec())
        .map_err(|error| error.to_string())?;
    let field = force_field(&positioned, request.field)?;
    let energy = energy(&field)?;
    Ok(Candidate {
        coordinates: coordinates.to_vec(),
        initial_energy: energy,
        energy,
        converged: false,
        rough_start_note: None,
    })
}

fn minimized(
    mol: &Molecule,
    coordinates: &[[f64; 3]],
    expected: &StereoExpectation,
    cage: Option<&Cage>,
    request: &Request,
    origin: Option<[f64; 3]>,
) -> Result<Candidate> {
    expected.validate(mol, coordinates)?;
    let positioned = mol
        .with_only_3d_conformer(coordinates.to_vec())
        .map_err(|error| error.to_string())?;
    let mut field = force_field(&positioned, request.field)?;
    let fixed: Vec<_> = request
        .fixed_atoms
        .iter()
        .copied()
        .map(AtomId::new)
        .collect();
    field
        .set_fixed_atoms_(&fixed)
        .map_err(|error| error.to_string())?;
    let initial = energy(&field)?;
    if let Some(origin) = origin {
        require(
            request.fixed_atoms.is_empty(),
            "centered generation cannot fix atoms",
        )?;
        let centered: Vec<_> = coordinates
            .iter()
            .map(|&point| sub(point, origin))
            .collect();
        field
            .set_positions_(&centered)
            .map_err(|error| error.to_string())?;
    }
    let outcome = field
        .minimize_with_params_(&ForceFieldMinimizeParams::new(
            request.max_iterations,
            1e-4,
            1e-6,
        ))
        .map_err(|error| error.to_string())?;
    require(
        outcome.iterations() <= request.max_iterations,
        "force-field optimizer exceeded its iteration limit",
    )?;
    if let Some(origin) = origin {
        let restored: Vec<_> = field
            .positions()
            .iter()
            .map(|point| std::array::from_fn(|axis| point[axis] + origin[axis]))
            .collect();
        field
            .set_positions_(&restored)
            .map_err(|error| error.to_string())?;
    }
    let final_energy = energy(&field)?;
    require(
        final_energy <= initial + 1e-6,
        "force-field minimization increased the energy",
    )?;
    let mut result = field.positions();
    let rough_start_note = if request.rough {
        relaxed::spread_misshaped_centres(mol, &mut result)
    } else {
        None
    };
    validate_geometry(mol, &result)?;
    // Only generated geometry: Relax may hold an angle the caller pinned.
    if !request.rough
        && request.field == ForceField::UFF
        && request.operation == Operation::Generate
    {
        reject_collapsed_ligands(mol, &result)?;
    }
    expected.validate(mol, &result)?;
    if let Some(cage) = cage {
        cage.validate(mol, &result)?;
    }
    for &index in &request.fixed_atoms {
        require(
            result[index] == coordinates[index],
            "force field changed a fixed atom coordinate",
        )?;
    }
    Ok(Candidate {
        coordinates: result,
        initial_energy: initial,
        energy: final_energy,
        converged: outcome.converged(),
        rough_start_note,
    })
}

fn conformer_threads(threads: usize, atoms: usize, heap_bytes: usize) -> usize {
    // Allow two dense (4n)^2 f64 matrices for each concurrent embedding or
    // minimization, using at most half the configured worker heap.
    // Saturation keeps even oversized arithmetic conservative; one worker is
    // still necessary when a single minimization exceeds this allowance.
    let dimension = atoms.max(1).saturating_mul(4);
    let bytes_per_thread = dimension
        .saturating_mul(dimension)
        .saturating_mul(2 * std::mem::size_of::<f64>());
    threads.min((heap_bytes / 2) / bytes_per_thread).max(1)
}

pub(super) fn solve(request: &Request, heap_bytes: usize) -> Result<Response> {
    let threads = if request.operation == Operation::Generate && request.conformers > 1 {
        std::thread::available_parallelism().map_or(1, |count| count.get().min(8))
    } else {
        1
    };
    solve_with_threads(request, threads, heap_bytes)
}

pub(super) fn solve_with_threads(
    request: &Request,
    threads: usize,
    heap_bytes: usize,
) -> Result<Response> {
    let original = molecule(request)?;
    let mut mol = with_hydrogens(&original, request.atoms.len(), false)?;
    let expected = StereoExpectation::new(&mol)?;
    // MMFF types none of these elements, so this is the UFF that generation
    // would fall back to; refuse before typing, which may fail for Og first.
    if request.operation == Operation::Generate && !request.rough {
        refuse_shapes_uff_gets_wrong(request)?;
    }
    let mut uff_type_fallback = false;
    let mut check = |field| {
        if request.relaxed {
            return relaxed::check_field(&mol, field);
        }
        match check_field_parameters(&mol, field) {
            Err(error) if field == ForceField::UFF => {
                // Strict sanitization can assign a geometry UFF has no type for.
                // Keep the validated connectivity and retry only the UFF typing.
                uff_type_fallback = relaxed::apply_uff_types(&mut mol, &request.atoms)?;
                if !uff_type_fallback {
                    return Err(error);
                }
                check_field_parameters(&mol, field)
            }
            result => result,
        }
    };
    // Generation may switch from MMFF to UFF. Relaxation and evaluation
    // stay in the requested field so their energies remain comparable.
    let fallback = match check(request.field) {
        Ok(()) => None,
        Err(error)
            if request.operation == Operation::Generate && request.field != ForceField::UFF =>
        {
            check(ForceField::UFF).map_err(|uff| format!("{error}; UFF fallback: {uff}"))?;
            Some(Request {
                field: ForceField::UFF,
                ..request.clone()
            })
        }
        Err(error) => return Err(error),
    };
    let field_note = fallback.as_ref().map(|_| {
        format!(
            "UFF used: {:?} parameters are unavailable for this molecule",
            request.field
        )
    });
    let request = fallback.as_ref().unwrap_or(request);
    let cage = Cage::from_molecule(&mol);
    validate_original_order(&mol, request.atoms.len())?;
    let parents = hydrogen_parents(&mol, request.atoms.len())?;
    let mut response = Response {
        coordinates: Vec::new(),
        hydrogen_parents: parents,
        original_count: request.atoms.len(),
        initial_energy: 0.,
        energy: 0.,
        gradient: None,
        converged: false,
        field: request.field,
        diagnostics: Vec::new(),
        ensemble: Vec::new(),
        approximations: field_note
            .into_iter()
            .chain(if request.relaxed || uff_type_fallback {
                relaxed::approximations(&mol, &request.atoms)?
            } else {
                Vec::new()
            })
            .collect(),
    };
    if request.operation == Operation::Generate {
        let minimize_seed = |coordinates: Vec<[f64; 3]>| {
            // The optimizer scales its stopping test by absolute XYZ. Center
            // these unpinned seeds, then restore the drawing's location.
            let origin = std::array::from_fn(|axis| {
                coordinates[..request.atoms.len()]
                    .iter()
                    .map(|point| point[axis])
                    .sum::<f64>()
                    / request.atoms.len() as f64
            });
            minimized(
                &mol,
                &coordinates,
                &expected,
                cage.as_ref(),
                request,
                Some(origin),
            )
        };
        if request.relaxed && relaxed::uses_drawing_seed(request) {
            let mut retry_note = String::new();
            let candidate = relaxed::starting_coordinates(&original, &mol, request)
                .map_err(|error| error.chars().take(512).collect::<String>())
                .and_then(|coordinates| {
                    minimize_seed(coordinates.clone()).or_else(|error| {
                        let error: String = error.chars().take(512).collect();
                        retry_note = format!(
                            "; hydrogens pre-relaxed with drawn atoms fixed after: {error}"
                        );
                        relaxed::relax_hydrogens(&mol, coordinates, request)
                            .and_then(minimize_seed)
                            .map_err(|retry| {
                                format!(
                                    "{error}; hydrogen pre-relaxation retry failed: {}",
                                    retry.chars().take(512).collect::<String>()
                                )
                            })
                    })
                });
            match candidate {
                Ok(candidate) => {
                    response.coordinates = candidate.coordinates;
                    response.initial_energy = candidate.initial_energy;
                    response.energy = candidate.energy;
                    response.converged = candidate.converged;
                    response.approximations.extend(candidate.rough_start_note);
                    response
                        .approximations
                        .push("Started from the drawn coordinates".into());
                    response.diagnostics.push(format!(
                        "initialization=relaxed-drawing; original drawing coordinates with deterministic out-of-plane perturbation; temporary hydrogens added with coordinate-aware AddHs; iteration_limit={}; converged={}{retry_note}",
                        request.max_iterations, response.converged
                    ));
                    return Ok(response);
                }
                Err(error) => response
                    .diagnostics
                    .push(format!("relaxed drawing seed rejected: {error}")),
            }
        }
        if !request.coordinates.is_empty() {
            match existing_coordinates(&original, &mol, &expected, cage.as_ref(), request)
                .and_then(minimize_seed)
            {
                Ok(candidate) => {
                    response.coordinates = candidate.coordinates;
                    response.initial_energy = candidate.initial_energy;
                    response.energy = candidate.energy;
                    response.converged = candidate.converged;
                    response.approximations.extend(candidate.rough_start_note);
                    response.diagnostics.push(format!(
                        "initialization=existing-3d; reused existing original-atom 3D coordinates; temporary hydrogens added with coordinate-aware AddHs; selection=validated existing geometry; iteration_limit={}; converged={}",
                        request.max_iterations, response.converged
                    ));
                    return Ok(response);
                }
                Err(error) => response.diagnostics.push(format!(
                    "existing original-atom coordinates ignored: {}",
                    error.chars().take(512).collect::<String>()
                )),
            }
        }
        if request.relaxed && !request.coordinates.is_empty() {
            response.approximations.push(
                if !expected.atoms.is_empty() || !expected.bonds.is_empty() {
                    "Started from generated coordinates to preserve drawn stereochemistry"
                } else {
                    "Started from generated coordinates after the drawing could not be used"
                }
                .into(),
            );
        }
        let threads = conformer_threads(threads, mol.num_atoms(), heap_bytes);
        let (embedded, method) = embed(
            &mol,
            request,
            cage.as_ref(),
            threads,
            &mut response.diagnostics,
        )
        .map_err(|error| {
            if request.relaxed {
                format!("{error}; {}", response.diagnostics.join("; "))
            } else {
                error
            }
        })?;
        let failures = embedding_failures(&embedded.params);
        let embedded_count = embedded.generated_count();
        let termination = embedded.termination;
        let generation_error = |error: String| {
            if request.relaxed {
                format!("{error}; {}", response.diagnostics.join("; "))
            } else {
                error
            }
        };
        require(
            embedded_count > 0,
            format!(
                "{method} could not generate a conformer; embedding_termination={termination:?}; embedding failure counters={failures}"
            ),
        )
        .map_err(generation_error)?;
        let mut best = f64::INFINITY;
        let mut valid = 0;
        let mut rejected = 0;
        let mut last_failure = String::new();
        let mut rough_start_note = None;
        let mut ids = embedded.conf_ids;
        if request.ensemble.is_some() {
            ids.sort_unstable();
        }
        let conformers = ids
            .into_iter()
            .map(|id| {
                embedded
                    .molecule
                    .conformers_3d()
                    .iter()
                    .find(|conformer| conformer.id() == id as usize)
                    .map(|conformer| conformer.coordinates())
                    .ok_or("embedding lost a conformer")
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Embedding supplies coordinates. Keep the atom types validated above,
        // including any UFF overrides that its own sanitization can discard.
        let evaluate_candidate = |coordinates: &[[f64; 3]]| {
            if request.ensemble == Some(Ensemble::Embedded) {
                embedded_candidate(&mol, coordinates, &expected, cage.as_ref(), request)
            } else {
                minimized(&mol, coordinates, &expected, cage.as_ref(), request, None)
            }
        };
        let mut record_candidate = |candidate: Result<Candidate>| match candidate {
            Ok(candidate) => {
                valid += 1;
                if request.ensemble.is_some() {
                    response.ensemble.push(EnsembleMember {
                        coordinates: candidate.coordinates.clone(),
                        energy: candidate.energy,
                        converged: candidate.converged,
                    });
                }
                if candidate.energy < best {
                    best = candidate.energy;
                    response.coordinates = candidate.coordinates;
                    response.initial_energy = candidate.initial_energy;
                    response.energy = candidate.energy;
                    response.converged = candidate.converged;
                    rough_start_note = candidate.rough_start_note;
                }
            }
            Err(error) => {
                rejected += 1;
                last_failure = error.chars().take(512).collect();
            }
        };
        if request.ensemble != Some(Ensemble::Embedded) && threads > 1 && conformers.len() > 1 {
            let worker_count = threads.min(conformers.len());
            let evaluate_candidate = &evaluate_candidate;
            std::thread::scope(|scope| {
                let workers: Vec<_> = (0..worker_count)
                    .map(|index| {
                        let start = index * conformers.len() / worker_count;
                        let end = (index + 1) * conformers.len() / worker_count;
                        let chunk = &conformers[start..end];
                        scope.spawn(move || {
                            chunk
                                .iter()
                                .copied()
                                .map(evaluate_candidate)
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                // Join contiguous ranges in ID order to preserve tie and rejection handling.
                for worker in workers {
                    let candidates = worker
                        .join()
                        .expect("conformer minimization worker panicked");
                    candidates.into_iter().for_each(&mut record_candidate);
                }
            });
        } else {
            conformers
                .into_iter()
                .map(evaluate_candidate)
                .for_each(record_candidate);
        }
        require(
            valid > 0,
            format!("all generated conformers failed validation: {last_failure}"),
        )
        .map_err(generation_error)?;
        response.approximations.extend(rough_start_note);
        let mut sampling = format!(
            "{method}; requested={}; actual_count={}; embedded={embedded_count}; embedding_termination={termination:?}; valid={valid}; rejected={rejected}; seed={}; selection=lowest energy among valid generated conformers; iteration_limit={}; converged={}; embedding_failure_counters={failures}",
            request.conformers,
            embedded.requested_num_confs,
            request.seed,
            request.max_iterations,
            response.converged
        );
        if let Some(mode) = request.ensemble {
            sampling.push_str(&format!(
                "; ensemble={mode:?}; ensemble_count={}",
                response.ensemble.len()
            ));
        }
        response.diagnostics.push(sampling);
        if !last_failure.is_empty() {
            response
                .diagnostics
                .push(format!("last_rejection={last_failure}"));
        }
    } else if request.operation == Operation::Relax {
        if let Some(cage) = &cage {
            cage.validate(&mol, &request.coordinates)?;
        }
        let candidate = minimized(
            &mol,
            &request.coordinates,
            &expected,
            cage.as_ref(),
            request,
            None,
        )?;
        response.coordinates = candidate.coordinates;
        response.initial_energy = candidate.initial_energy;
        response.energy = candidate.energy;
        response.converged = candidate.converged;
        response.diagnostics.push(format!(
            "bounded Rust relaxation; fixed_atoms={}; iteration_limit={}; converged={}",
            request.fixed_atoms.len(),
            request.max_iterations,
            response.converged
        ));
    } else {
        validate_geometry(&mol, &request.coordinates)?;
        expected.validate(&mol, &request.coordinates)?;
        if let Some(cage) = &cage {
            cage.validate(&mol, &request.coordinates)?;
        }
        let positioned = mol
            .with_only_3d_conformer(request.coordinates.clone())
            .map_err(|error| error.to_string())?;
        let field = force_field(&positioned, request.field)?;
        response.energy = energy(&field)?;
        response.initial_energy = response.energy;
        response.coordinates = field.positions();
        // Unconstrained: the physical derivative, whatever atoms a caller fixes.
        let gradient = field
            .gradient_unconstrained()
            .map_err(|error| error.to_string())?;
        require(
            gradient.len() == mol.num_atoms()
                && gradient.iter().flatten().all(|value| value.is_finite()),
            "force field produced an invalid analytic gradient",
        )?;
        response.gradient = Some(gradient);
        response
            .diagnostics
            .push("Rust energy and analytic gradient; no minimization".into());
    }
    Ok(response)
}

#[cfg(test)]
mod tests;

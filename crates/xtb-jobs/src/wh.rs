//! Rigid Woodward–Hoffmann teaching scans from a mapped drawing. Run on a background thread.
use crate::walsh;
use reshiki_model::{
    document::Document,
    reaction_mapping,
    reactions::{self, ts_plan},
    science,
};
use reshiki_optimize::{ANGSTROM_PER_BOHR, ts::encounter_complex};
use reshiki_qcdata::{
    self as qc, Frame, IrcEndpoint, IrcPath, Trajectory, XtbMethod, XtbSettings, walsh::MAX_SAMPLES,
};
use reshiki_xtb_worker::client::Cancel;
use std::{path::Path, sync::Arc};

mod endpoints;
mod geometry;
mod seed;
use endpoints::{Site, Species};

#[derive(Debug)]
pub struct Scan {
    /// Product-side frame, drawing correspondence and chemistry baseline for attachment.
    pub launch: science::Launch,
    /// Reference, reactant and product frames in that order, ready for science::attach.
    pub frames: Vec<Frame>,
    /// Native FormingBondScan result. Its path shares the existing orbital cache.
    pub result: qc::CalcResult,
}

impl Scan {
    pub fn path(&self) -> &IrcPath {
        self.result
            .run
            .as_ref()
            .and_then(|r| r.transition_state.as_ref())
            .and_then(|r| r.irc.as_ref())
            .expect("completed scan path")
    }
}

/// Build and optimize the drawn endpoints, place the reactants, evaluate 30 GFN2-xTB
/// single points (300 K electronic temperature), then follow and label the orbitals.
/// The progress callback counts completed single points. Cancellation publishes no partial scan.
pub fn calculate(
    executable: &Path,
    doc: &Document,
    arrow: u64,
    cancel: &Cancel,
    progress: impl FnMut(usize, usize),
) -> Result<Scan, String> {
    calculate_charged(executable, doc, arrow, &[], None, cancel, progress)
}

/// As [`calculate`], with reviewed net charges for species given by their drawing atoms
/// and an ALPB solvent for every optimization and single point.
/// A species not listed keeps the sum of its drawn atom charges.
pub fn calculate_charged(
    executable: &Path,
    doc: &Document,
    arrow: u64,
    charges: &[(Vec<u64>, i32)],
    solvent: Option<&str>,
    cancel: &Cancel,
    progress: impl FnMut(usize, usize),
) -> Result<Scan, String> {
    let started = std::time::Instant::now();
    let settings = settings_in(solvent);
    let input = prepare(doc, arrow, charges, cancel, |ids, forming_maps| {
        endpoints::load(
            executable,
            doc,
            ids,
            charge_of(charges, ids),
            forming_maps,
            cancel,
            Some(&settings),
        )
    })?;
    let samples = walsh::sample(
        executable,
        input.samples(),
        &settings,
        Some(MAX_SAMPLES / 2),
        cancel,
        progress,
    )?;
    let path = input.path(samples.energies)?;
    let diagram = walsh::analyze(
        &path,
        samples.frames,
        &input.forming,
        &input.breaking,
        cancel,
    )?;
    check(cancel)?;
    path.orbitals.publish(Arc::new(diagram));
    let frames: Vec<_> = [path.ts_index, 0, path.steps() - 1]
        .map(|k| path.frame(k).expect("full scan frame"))
        .into();
    let mapped = |i: usize| -> Result<qc::MappedAtom, String> {
        let id = input.launch.atoms[i].ok_or("Missing mapped forming atom")?;
        let a = doc.atom(id).ok_or("Missing mapped forming atom")?;
        Ok(qc::MappedAtom {
            element: a.element.clone(),
            number: a.map_num,
        })
    };
    let labels = |pairs: &[[usize; 2]]| {
        pairs
            .iter()
            .map(|&[a, b]| Ok([mapped(a)?, mapped(b)?]))
            .collect::<Result<Vec<_>, String>>()
    };
    let mapping = qc::TransitionStateMapping {
        formed: labels(&input.forming)?,
        broken: labels(&input.breaking)?,
        hydrogen_moves: labels(&input.transfers)?,
        automatic: false,
    };
    let metadata = qc::TransitionStateRun {
        independent_endpoints: None,
        separated_reactants_hartree: None,
        method: XtbMethod::Gfn2Xtb,
        arrow: Some(arrow),
        refined_from: None,
        context: None,
        free_energy: false,
        endpoint_energies_hartree: Some([
            path.trajectory.energies_hartree[0],
            *path.trajectory.energies_hartree.last().unwrap(),
        ]),
        endpoint_thermo: None,
        reached_positions_angstrom: vec![],
        saddle_converged: false,
        imaginary: 0,
        imaginary_cm1: None,
        climbing_image: 0,
        forming_bonds: input.forming,
        breaking_bonds: input.breaking,
        mapping,
        diagnostics: path.product_projection_diagnostic().into_iter().collect(),
        irc: Some(path),
    };
    let mut result = samples
        .reference
        .ok_or("Missing scan reference single point")?;
    result.input_frame = Some(input.launch.frame.hash());
    result.task = qc::Task::FormingBondScan;
    result.endpoints = Some(qc::Endpoints {
        reactant: frames[1].hash(),
        product: frames[2].hash(),
    });
    result.run = Some(qc::RunSummary {
        seconds: started.elapsed().as_secs_f64(),
        scf_iterations: samples.scf_iterations,
        finished: None,
        search: None,
        transition_state: Some(Box::new(metadata)),
    });
    result.validate(&frames[0]).map_err(|e| e.to_string())?;
    Ok(Scan {
        launch: input.launch,
        frames,
        result,
    })
}

/// Settings for reproducing a gas-phase scan diagram from its full or light path.
pub fn settings() -> XtbSettings {
    settings_in(None)
}

/// The scan's GFN2-xTB settings, in an ALPB solvent or the gas phase.
pub fn settings_in(solvent: Option<&str>) -> XtbSettings {
    XtbSettings {
        method: XtbMethod::Gfn2Xtb,
        conventions: Default::default(),
        solvent: solvent.map(|name| crate::method::solvent(qc::SolventModel::Alpb, name)),
        electronic_temperature_k: Some(300.),
        accuracy: Some(0.1),
        max_iterations: Some(1000),
        scf_retries: vec![],
        gfnff: None,
        mlip: None,
        threads: Some(1),
        convergence: None,
        fixed_atoms: vec![],
    }
}

/// The reviewed charge of the species made of exactly these atoms.
fn charge_of(charges: &[(Vec<u64>, i32)], ids: &[u64]) -> Option<i32> {
    charges.iter().find_map(|(atoms, charge)| {
        (atoms.len() == ids.len() && atoms.iter().all(|a| ids.contains(a))).then_some(*charge)
    })
}

fn check(cancel: &Cancel) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err("Forming-bond scan canceled".into())
    } else {
        Ok(())
    }
}

struct Input {
    product: Frame,
    product_projection_angstrom: Option<f64>,
    start: Vec<[f64; 3]>,
    launch: science::Launch,
    forming: Vec<[usize; 2]>,
    breaking: Vec<[usize; 2]>,
    transfers: Vec<[usize; 2]>,
}

fn prepare(
    doc: &Document,
    arrow: u64,
    charges: &[(Vec<u64>, i32)],
    cancel: &Cancel,
    mut load: impl FnMut(&[u64], &[[u32; 2]]) -> Result<Species, String>,
) -> Result<Input, String> {
    check(cancel)?;
    let rxn = reaction_mapping::reaction(doc, arrow).map_err(|e| e.to_string())?;
    let ids = |parts: &[reactions::Participant]| {
        parts
            .iter()
            .flat_map(|p| p.atoms.iter().copied())
            .collect::<Vec<_>>()
    };
    let parts = reactions::molecules(doc, &ids(&rxn.reactants));
    let parts: [Vec<u64>; 2] = parts
        .try_into()
        .map_err(|_| "Orbitals along the path needs two reactants for now")?;
    // Charges are checked below on the reviewed values, not as drawn.
    let plan = ts_plan::plan_for_review(doc, arrow).map_err(|e| e.to_string())?;
    let charge = |ids: &[u64]| {
        charge_of(charges, ids).unwrap_or_else(|| {
            ids.iter()
                .filter_map(|&id| doc.atom(id))
                .map(|a| a.charge)
                .sum()
        })
    };
    let products = reactions::molecules(doc, &ids(&rxn.products));
    if charge(&parts[0]) + charge(&parts[1]) != products.iter().map(|p| charge(p)).sum::<i32>() {
        return Err("Total charge differs between reactants and products".into());
    }
    // Every endpoint is a closed shell: an even electron count at its reviewed charge.
    for species in parts.iter().chain(&products) {
        let m = reshiki_model::chemistry::document::prepare(&reshiki_model::editing::selection(
            doc, species,
        ))
        .map_err(|e| e.to_string())?;
        let electrons = m
            .state
            .graph
            .atoms
            .iter()
            .zip(&m.state.valences)
            .map(|(a, v)| {
                i64::from(a.atomic_number)
                    + i64::from(a.explicit_hydrogens)
                    + i64::from(v.implicit_hydrogens)
            })
            .sum::<i64>()
            - i64::from(charge(species));
        if electrons % 2 != 0 {
            return Err("Orbitals along the path needs closed-shell molecules".into());
        }
    }
    // The planner starts from a 2→1 map's single product, else from the
    // reactants. Read its edits in the reaction arrow direction.
    let (form, break_, moves): (_, _, Vec<_>) = if plan.start == ts_plan::Side::Product {
        let moves = plan.hydrogen_moves.iter().map(|&(d, a)| (a, d)).collect();
        (&plan.break_, &plan.form, moves)
    } else {
        (&plan.form, &plan.break_, plan.hydrogen_moves.clone())
    };
    let map = |id| {
        doc.atom(id)
            .map(|a| a.map_num)
            .ok_or("Missing forming atom")
    };
    let maps = form
        .iter()
        .map(|&(a, b)| Ok([map(a)?, map(b)?]))
        .collect::<Result<Vec<_>, String>>()?;
    if maps.is_empty() {
        return Err("The map has no forming bonds".into());
    }
    // Each new bond joins the two reactants, and with two products each
    // broken bond joins them, or neither side can be placed 3.6 Å apart.
    let joins = |molecules: &[Vec<u64>], pair: [u32; 2]| {
        let side = |m| {
            molecules.iter().position(|ids| {
                ids.iter()
                    .any(|&id| doc.atom(id).is_some_and(|a| a.map_num == m))
            })
        };
        matches!(pair.map(side), [Some(x), Some(y)] if x != y)
    };
    if !maps.iter().all(|&pair| joins(&parts, pair)) {
        return Err("Orbitals along the path needs each new bond to join the two reactants".into());
    }
    if products.len() == 2
        && !break_
            .iter()
            .map(|&(a, b)| Ok([map(a)?, map(b)?]))
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .all(|pair| joins(&products, pair))
    {
        return Err(
            "Orbitals along the path needs each broken bond to join the two products".into(),
        );
    }
    let mut loaded = Vec::new();
    for ids in &products {
        loaded.push(load(ids, &maps)?);
        check(cancel)?;
    }
    let (mut product, split) = match <[_; 2]>::try_from(loaded) {
        Ok(halves) => (Species::joined(doc, &halves), Some(halves[0].sites.len())),
        Err(mut one) => (one.pop().ok_or("Missing product")?, None),
    };
    let index = |m| {
        product
            .sites
            .iter()
            .position(|&key| key == Site::Mapped(m))
            .ok_or("Missing mapped forming atom")
    };
    let forming = maps
        .iter()
        .map(|&[a, b]| Ok([index(a)?, index(b)?]))
        .collect::<Result<Vec<_>, String>>()?;
    let resolve = |&(a, b): &(u64, u64)| Ok([index(map(a)?)?, index(map(b)?)?]);
    let breaking: Vec<_> = break_.iter().map(resolve).collect::<Result<_, String>>()?;
    let transfers = moves
        .iter()
        .map(resolve)
        .collect::<Result<Vec<_>, String>>()?;
    // Two products move apart until each broken bond is 3.6 Å long, as the
    // reactants are placed below with each new bond 3.6 Å long.
    let apart = split.map(|split| {
        let contacts: Vec<_> = breaking
            .iter()
            .map(|&[a, b]| if a < split { [a, b] } else { [b, a] })
            .collect();
        move |xyz: &mut Vec<[f64; 3]>| -> Result<(), String> {
            let mut v: Vec<_> = xyz.iter().copied().map(glam::DVec3::from).collect();
            let approach = contacts
                .iter()
                .map(|&[a, b]| v[b] - v[a])
                .sum::<glam::DVec3>()
                .try_normalize()
                .ok_or("Undefined approach direction")?;
            geometry::separate(&mut v, &contacts, approach, |i| i < split)?;
            *xyz = v.iter().map(|p| p.to_array()).collect();
            Ok(())
        }
    });
    if let (Some(split), Some(apart)) = (split, &apart) {
        // They meet as for the reverse reaction, as a 2→2 search meets its
        // reactants: each keeps the orientation that placement gives it.
        let pairs = |p: &[[usize; 2]]| p.iter().map(|&[a, b]| (a, b)).collect::<Vec<_>>();
        let bohr: Vec<_> = product
            .frame
            .positions_angstrom
            .iter()
            .flatten()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect();
        let met = encounter_complex(
            &product.frame.numbers,
            &bohr,
            split,
            &pairs(&breaking),
            &pairs(&forming),
        )
        .map_err(|e| e.to_string())?;
        product.frame.positions_angstrom = met
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p.map(|x| x * ANGSTROM_PER_BOHR))
            .collect();
        apart(&mut product.frame.positions_angstrom)?;
    }
    let [first, second] = parts;
    let first = load(&first, &maps)?;
    check(cancel)?;
    let second = load(&second, &maps)?;
    check(cancel)?;

    let optimized = product.frame.positions_angstrom.clone();
    let start = geometry::place(&mut product, [&first, &second], &forming)?;
    if let Some(apart) = &apart {
        // A mirror projection above may have moved the products a little.
        // If they can no longer be set 3.6 Å apart, keep them as projected.
        let _ = apart(&mut product.frame.positions_angstrom);
        // The placed products are the scan's input geometry.
        product.launch.frame = Arc::new(product.frame.clone());
    }
    let displacement = optimized
        .iter()
        .zip(&product.frame.positions_angstrom)
        .map(|(a, b)| glam::DVec3::from(*a).distance((*b).into()))
        .fold(0., f64::max);
    // Report changes visible at the displayed 0.01 Å precision.
    let product_projection_angstrom = (displacement >= 0.005).then_some(displacement);
    if product.frame.masses_amu.is_empty() {
        product.frame.masses_amu = science::isotope_masses(&product.frame).unwrap_or_else(|| {
            product
                .frame
                .numbers
                .iter()
                .map(|&z| reshiki_model::chemistry::ELEMENTS[z as usize].average_mass_amu())
                .collect()
        });
    }
    Arc::make_mut(&mut product.launch.frame)
        .masses_amu
        .clone_from(&product.frame.masses_amu);
    Ok(Input {
        product: product.frame,
        product_projection_angstrom,
        start,
        launch: product.launch,
        forming,
        breaking,
        transfers,
    })
}

impl Input {
    fn samples(&self) -> Vec<(usize, f64, Frame)> {
        (0..MAX_SAMPLES)
            .map(|k| {
                let t = k as f64 / (MAX_SAMPLES - 1) as f64;
                let positions_angstrom: Vec<_> = self
                    .start
                    .iter()
                    .zip(&self.product.positions_angstrom)
                    .map(|(a, b)| std::array::from_fn(|d| (1. - t) * a[d] + t * b[d]))
                    .collect();
                let distance = self
                    .forming
                    .iter()
                    .map(|&[i, j]| {
                        glam::DVec3::from(positions_angstrom[i])
                            .distance(positions_angstrom[j].into())
                    })
                    .sum::<f64>()
                    / self.forming.len() as f64;
                (
                    k,
                    distance,
                    Frame {
                        positions_angstrom,
                        ..self.product.clone()
                    },
                )
            })
            .collect()
    }

    fn path(&self, energies_hartree: Vec<f64>) -> Result<IrcPath, String> {
        let mut distances = Vec::new();
        let mut positions = Vec::new();
        for (_, r, f) in self.samples() {
            distances.push(r);
            positions.extend(f.positions_angstrom.into_flattened());
        }
        let p = &self.product;
        let trajectory = Trajectory {
            numbers: p.numbers.clone(),
            isotopes: p.isotopes.clone(),
            masses_amu: p.masses_amu.clone(),
            charge: p.charge,
            multiplicity: p.multiplicity,
            positions_angstrom: positions,
            energies_hartree,
            labels: vec![],
            minimizer_energies_hartree: vec![],
            cluster_sizes: vec![],
            rmsd_to_best_angstrom: vec![],
        };
        let reference = MAX_SAMPLES / 2;
        let arc =
            IrcPath::geometric_arc_lengths(&trajectory, reference).map_err(|e| e.to_string())?;
        let path = IrcPath {
            trajectory,
            arc_lengths_sqrt_amu_bohr: arc,
            neb_arc_lengths_sqrt_amu_bohr: vec![],
            forming_distances_angstrom: distances,
            product_projection_angstrom: self.product_projection_angstrom,
            orbitals: Default::default(),
            orbital_geometries: vec![],
            ts_index: reference,
            reached: [IrcEndpoint::Reactant, IrcEndpoint::Product],
            completed: [true; 2],
            relaxed_ends: None,
        };
        path.validate().map_err(|e| e.to_string())?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests;

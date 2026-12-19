//! Prepare a gas-phase refinement and check its coordinates against the drawing.
use super::{
    element_name,
    stages::{Build, Model3dMethod},
};
use crate::{
    document::Document,
    geometry::{AtomProblem, Error, ForceField, Optimized, Prepared},
    models3d::Model3d,
    qcdata::{Frame, XtbMethod},
    science,
};
use reshiki_xtb_jobs::{Failure, run};
use reshiki_xtb_worker::protocol::Conventions;
use std::time::Instant;

/// An unsupported force-field shape that needs a usable xTB result.
pub struct Rough {
    atom: u64,
    symbol: String,
    method: XtbMethod,
}

impl Rough {
    pub fn method(&self) -> XtbMethod {
        self.method
    }

    pub fn status(&self) -> String {
        let symbol = &self.symbol;
        let name = element_name(symbol);
        let method = self.method.label();
        format!("{symbol} ({name}) needs xTB: building a rough start, then refining with {method}…")
    }
}

/// Permit a rough force-field start only for a known shape problem.
pub fn prepare(prepared: Prepared, rough: &mut Option<Rough>) -> Result<Prepared, Error> {
    match prepared.check_generation() {
        Ok(()) => Ok(prepared),
        Err(Error::Atom {
            atom,
            symbol,
            problem: AtomProblem::WrongShape { .. },
            ..
        }) => {
            let numbers = atomic_numbers(&prepared).collect::<Vec<_>>();
            *rough = Some(Rough {
                atom,
                symbol,
                method: refine_method(&numbers),
            });
            Ok(prepared.rough())
        }
        Err(error) => Err(error),
    }
}

/// Whether a generated conformer needs refinement before use.
pub(super) fn needed(build: &Build, field: ForceField) -> bool {
    build.rough.is_some()
        || build.relaxed()
        || !build.prepared.radicals().is_empty()
        || match build.method {
            Model3dMethod::Auto => {
                build.force_field == ForceField::Uff || field != build.force_field
            }
            Model3dMethod::Uff => false,
            _ => true,
        }
}

/// GFN2-xTB ends at Rn and keeps lanthanide f electrons in the core, so it
/// can reject the drawn spin. g-xTB covers H–Lr. From spread starts, we measured
/// tetrahedral ThCl₄ and octahedral UF₆ (U–F 1.97 Å) with g-xTB, and
/// square-planar XeF₄ and linear XeF₂ with GFN2-xTB. Generation already refuses
/// elements past Lr.
pub fn refine_method(numbers: &[u8]) -> XtbMethod {
    if numbers.iter().any(|&z| (57..=71).contains(&z) || z > 86) {
        XtbMethod::GXtb
    } else {
        XtbMethod::Gfn2Xtb
    }
}

pub fn unpaired_electrons(numbers: &[u8], charge: i32, unpaired: u32) -> u32 {
    let electrons = numbers.iter().map(|&z| i64::from(z)).sum::<i64>() - i64::from(charge);
    unpaired + u32::from((electrons - i64::from(unpaired)).rem_euclid(2) != 0)
}

pub fn spin_note(unpaired: u32) -> String {
    let plural = if unpaired == 1 { "" } else { "s" };
    format!("Odd electron count: calculated with {unpaired} unpaired electron{plural}")
}

/// A fixed per-coordinate offset in Å so an exactly symmetric start can leave a saddle.
pub fn nudge(index: usize, axis: usize) -> f64 {
    let hash = (3 * index as u64 + axis as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let unit = f64::from((hash ^ (hash >> 32)) as u32) / f64::from(u32::MAX);
    (2. * unit - 1.) * 0.05
}

fn atomic_numbers(prepared: &Prepared) -> impl Iterator<Item = u8> + '_ {
    prepared
        .molecule()
        .state
        .graph
        .atoms
        .iter()
        .map(|atom| atom.atomic_number)
}

fn frame(doc: &Document, prepared: &Prepared, model: &Model3d) -> Option<Frame> {
    let numbers: Vec<_> = atomic_numbers(prepared)
        .chain(std::iter::repeat_n(1, model.hydrogens.len()))
        .collect();
    let positions_angstrom = model
        .atoms
        .iter()
        .map(|atom| atom.xyz)
        .chain(model.hydrogens.iter().map(|hydrogen| hydrogen.xyz))
        .enumerate()
        .map(|(index, xyz)| {
            let mut xyz = xyz.map(f64::from);
            for (axis, coordinate) in xyz.iter_mut().enumerate() {
                *coordinate += nudge(index, axis);
            }
            xyz
        })
        .collect();
    let (charge, multiplicity) = science::drawn_state(doc, *prepared.ids().first()?);
    let unpaired = unpaired_electrons(&numbers, charge, multiplicity - 1);
    Some(Frame {
        numbers,
        positions_angstrom,
        isotopes: vec![],
        masses_amu: vec![],
        charge,
        multiplicity: unpaired + 1,
        drawing_atoms: prepared
            .ids()
            .iter()
            .copied()
            .map(Some)
            .chain(std::iter::repeat_n(None, model.hydrogens.len()))
            .collect(),
    })
}

/// The generated geometry and the electronic state used to refine it.
pub struct Refinement {
    model: Model3d,
    method: XtbMethod,
    field: ForceField,
    frame: Frame,
    spread: Option<String>,
}

/// A usable starting geometry and the refinement note to store with it.
pub struct Refined {
    pub model: Model3d,
    pub note: String,
    pub field: ForceField,
    pub numbers: Vec<u8>,
}

/// A failed required refinement identifies the atom that needed a rough start.
#[derive(Debug)]
pub struct Rejected {
    pub atom: u64,
    pub message: String,
}

impl Refinement {
    pub fn method(&self) -> XtbMethod {
        self.method
    }

    pub fn set_method(&mut self, method: XtbMethod) {
        self.method = method;
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn new(
        doc: &Document,
        prepared: &Prepared,
        model: Model3d,
        optimized: &Optimized,
    ) -> Option<Self> {
        let frame = frame(doc, prepared, &model)?;
        Some(Self {
            method: refine_method(&frame.numbers),
            field: optimized.force_field,
            frame,
            model,
            spread: optimized.approximations.iter().find_map(|note| {
                note.strip_prefix("Rough start for an xTB refinement: ")
                    .map(str::to_owned)
            }),
        })
    }

    /// Use the thread count selected by the caller for this gas-phase optimization.
    pub fn job(&self, threads: u32) -> run::Job {
        run::Job {
            optimize: true,
            frequencies: false,
            masses: None,
            isotope_labels: vec![],
            numbers: self.frame.numbers.clone(),
            positions: self.frame.positions_angstrom.clone(),
            charge: self.frame.charge,
            uhf: self.frame.multiplicity - 1,
            method: run::worker_method(self.method),
            conventions: Conventions::Axtb,
            scf: Default::default(),
            solvent: None,
            threads,
            fixed: vec![],
            tight: false,
            topology: None,
            mlip: None,
            max_steps: None,
            // Starting-geometry refinement only needs the relaxed coordinates and energy,
            // never orbital levels or bond orders.
            properties: Some(run::Properties {
                gradient: false,
                bond_orders: false,
                orbitals: reshiki_xtb_worker::protocol::OrbitalOutput::None,
            }),
            thermo: Default::default(),
        }
    }

    /// Validate the worker report before replacing any force-field coordinates.
    pub fn finish(
        mut self,
        doc: &Document,
        prepared: &Prepared,
        rough: Option<&Rough>,
        result: Result<&run::Report, &Failure>,
        started: Instant,
    ) -> Result<Refined, Rejected> {
        let result = result
            .map_err(|error| {
                let action = if rough.is_some() { "stopped" } else { "failed" };
                format!("{action}: {}", error.to_string().trim_end_matches('.'))
            })
            .and_then(|report| {
                self.check_positions(doc, prepared, report)?;
                Ok(report)
            });
        let note = match result {
            Ok(report) => {
                let note = refined_note(&self, report, started.elapsed().as_secs_f64());
                let positions = self.model.atoms.iter_mut().map(|atom| &mut atom.xyz).chain(
                    self.model
                        .hydrogens
                        .iter_mut()
                        .map(|hydrogen| &mut hydrogen.xyz),
                );
                for (xyz, position) in positions.zip(&report.positions) {
                    *xyz = position.map(|coordinate| coordinate as f32);
                }
                note
            }
            Err(reason) => {
                if let Some(rough) = rough {
                    let symbol = &rough.symbol;
                    let name = element_name(symbol);
                    let method = self.method.label();
                    return Err(Rejected {
                        atom: rough.atom,
                        message: format!(
                            "Can't build a starting 3D structure for {symbol} ({name}): {method} {reason}."
                        ),
                    });
                }
                let method = match self.method {
                    XtbMethod::Gfn2Xtb | XtbMethod::GXtb => "xTB",
                    XtbMethod::GfnFf | XtbMethod::Mlip => self.method.label(),
                };
                format!(
                    "{method} refinement {reason}; showing the {} model",
                    self.field
                )
            }
        };
        Ok(Refined {
            model: self.model,
            field: self.field,
            numbers: self.frame.numbers,
            note,
        })
    }

    fn check_positions(
        &mut self,
        doc: &Document,
        prepared: &Prepared,
        report: &run::Report,
    ) -> Result<(), String> {
        if report.positions.len() != self.frame.numbers.len() {
            return Err("returned a different number of atoms".into());
        }
        self.frame.positions_angstrom.clone_from(&report.positions);
        match science::stereo_changes(doc, &self.frame.drawing_atoms, &self.frame) {
            Ok(changes) if !changes.is_empty() => {
                return Err("changed the stereochemistry".into());
            }
            Err(_) => {
                let ids = prepared.ids();
                if doc
                    .atoms
                    .iter()
                    .any(|atom| atom.stereo.is_some() && ids.contains(&atom.id))
                    || doc.bonds.iter().any(|bond| {
                        (bond.stereo.is_some()
                            || bond.order == 1
                                && !bond.projection
                                && crate::bonds::is_stereo_marker(&bond.display))
                            && ids.contains(&bond.a)
                            && ids.contains(&bond.b)
                    })
                {
                    return Err("could not check the stereochemistry".into());
                }
            }
            Ok(_) => {}
        }
        // Each hydrogen must stay nearest the atom it belongs to.
        if !hydrogens_kept(prepared, &self.model, &report.positions) {
            return Err("moved a hydrogen to another atom".into());
        }
        Ok(())
    }
}

/// Whether the drawn and generated hydrogens are still nearest their bonded atoms.
fn hydrogens_kept(prepared: &Prepared, model: &Model3d, positions: &[[f64; 3]]) -> bool {
    let graph = &prepared.molecule().state.graph;
    let Some((drawn, generated)) = positions.split_at_checked(graph.atoms.len()) else {
        return false;
    };
    let distance =
        |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
    let nearest = |at: &[f64; 3], non_hydrogen: bool| {
        drawn
            .iter()
            .zip(&graph.atoms)
            .enumerate()
            .filter(|(_, (_, atom))| !non_hydrogen || atom.atomic_number != 1)
            .min_by(|(_, (a, _)), (_, (b, _))| distance(a, at).total_cmp(&distance(b, at)))
            .map(|(index, _)| index)
    };
    let generated_kept = model.hydrogens.iter().zip(generated).all(|(hydrogen, at)| {
        nearest(at, false).map(|index| index as u64) == Some(hydrogen.parent)
    });
    generated_kept
        && graph
            .atoms
            .iter()
            .zip(drawn)
            .enumerate()
            .all(|(index, (atom, at))| {
                if atom.atomic_number != 1 {
                    return true;
                }
                let mut neighbors = graph.bonds.iter().filter_map(|bond| {
                    if bond.a == index {
                        Some(bond.b)
                    } else if bond.b == index {
                        Some(bond.a)
                    } else {
                        None
                    }
                });
                match (neighbors.next(), neighbors.next()) {
                    // H₂ and bridging hydrogens have no single heavy parent.
                    (Some(parent), None)
                        if graph.atoms.get(parent).is_some_and(|a| a.atomic_number != 1) =>
                    {
                        nearest(at, true) == Some(parent)
                    }
                    _ => true,
                }
            })
        // No bond, drawn or to a generated hydrogen, may come apart: the
        // geometry worker refuses bonds over 4 Å too.
        && graph
            .bonds
            .iter()
            .map(|bond| (bond.a, bond.b))
            .chain(
                model
                    .hydrogens
                    .iter()
                    .enumerate()
                    .map(|(index, hydrogen)| (graph.atoms.len() + index, hydrogen.parent as usize)),
            )
            .all(|(a, b)| match (positions.get(a), positions.get(b)) {
                (Some(a), Some(b)) => distance(a, b) <= 16.,
                _ => false,
            })
}

fn refined_note(refining: &Refinement, report: &run::Report, seconds: f64) -> String {
    let method = refining.method.label();
    let steps = report.steps;
    let mut note = if report.converged {
        let step = if steps == 1 { "step" } else { "steps" };
        format!("Refined with {method} · {steps} {step}, {seconds:.1} s")
    } else {
        format!("Refined with {method} · stopped after {steps} steps, not converged")
    };
    if let Some(spread) = &refining.spread {
        note.push_str(&format!(" (start: {spread})"));
    }
    note
}

#[cfg(test)]
mod tests;

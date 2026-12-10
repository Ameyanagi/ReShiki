//! Retain the drawing-to-geometry correspondence while generating and optimizing each species.
use super::check;
use crate::run::{self, Job, Properties};
use reshiki_io::geometry::{Client, ForceField, Mode, Prepared};
use reshiki_model::{document::Document, science};
use reshiki_qcdata::{Frame, XtbSettings};
use reshiki_xtb_worker::{
    client::Cancel,
    protocol::{OrbitalOutput, ScfSettings},
};
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Site {
    Mapped(u32),
    Hydrogen(u32),
}

pub(super) struct Species {
    pub frame: Frame,
    pub sites: Vec<Site>,
    pub bonds: Vec<(usize, usize, u8)>,
    pub launch: science::Launch,
}

impl Species {
    /// Two species as one, the second's atoms after the first's, each in
    /// its own frame: place them before use.
    pub fn joined(doc: &Document, [a, b]: &[Species; 2]) -> Species {
        let (x, y) = (&a.frame, &b.frame);
        fn both<T: Clone>(x: &[T], y: &[T]) -> Vec<T> {
            [x, y].concat()
        }
        // A per-atom list one frame leaves empty is filled with its default.
        fn padded<T: Clone + Default>(x: &[T], nx: usize, y: &[T], ny: usize) -> Vec<T> {
            if x.is_empty() && y.is_empty() {
                return vec![];
            }
            let fill = |v: &[T], n| {
                if v.is_empty() {
                    vec![T::default(); n]
                } else {
                    v.to_vec()
                }
            };
            [fill(x, nx), fill(y, ny)].concat()
        }
        let (nx, ny) = (x.numbers.len(), y.numbers.len());
        let frame = Frame {
            numbers: both(&x.numbers, &y.numbers),
            positions_angstrom: both(&x.positions_angstrom, &y.positions_angstrom),
            isotopes: padded(&x.isotopes, nx, &y.isotopes, ny),
            masses_amu: if x.masses_amu.is_empty() || y.masses_amu.is_empty() {
                vec![]
            } else {
                both(&x.masses_amu, &y.masses_amu)
            },
            charge: x.charge + y.charge,
            multiplicity: 1,
            drawing_atoms: padded(&x.drawing_atoms, nx, &y.drawing_atoms, ny),
        };
        let atoms = both(&a.launch.atoms, &b.launch.atoms);
        let ids: Vec<_> = atoms.iter().flatten().copied().collect();
        Species {
            launch: science::Launch {
                frame: std::sync::Arc::new(frame.clone()),
                atoms,
                baseline: science::baseline(doc, &ids),
            },
            frame,
            sites: both(&a.sites, &b.sites),
            bonds: a
                .bonds
                .iter()
                .copied()
                .chain(b.bonds.iter().map(|&(i, j, order)| (i + nx, j + nx, order)))
                .collect(),
        }
    }
}

pub(super) fn load(
    executable: &Path,
    doc: &Document,
    ids: &[u64],
    charge: Option<i32>,
    forming_maps: &[[u32; 2]],
    cancel: &Cancel,
    optimize: Option<&XtbSettings>,
) -> Result<Species, String> {
    check(cancel)?;
    let charge = charge.unwrap_or_else(|| {
        ids.iter()
            .filter_map(|&id| doc.atom(id))
            .map(|a| a.charge)
            .sum()
    });
    if ids
        .iter()
        .filter_map(|&id| doc.atom(id))
        .any(|a| a.radical_electrons != 0)
    {
        return Err("Orbitals along the path needs closed-shell molecules".into());
    }
    let mut drawing = std::borrow::Cow::Borrowed(doc);
    let atom = *ids.first().ok_or("Empty scan fragment")?;
    let generate = science::launch(doc, atom, charge, 1).is_err();
    if generate {
        let prepared = Prepared::starting(doc, ids, Mode::Strict)
            .or_else(|_| Prepared::starting(doc, ids, Mode::Relaxed))
            .map_err(|e| e.to_string())?;
        let client =
            Client::new(executable.to_owned(), Default::default()).map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let field = if prepared.mmff_available() {
            ForceField::Mmff94s
        } else {
            ForceField::Uff
        };
        let generated=runtime.block_on(async{
            tokio::select!{g=client.generate(&prepared,field)=>g.map_err(|e|e.to_string()), _=async{while !cancel.is_cancelled(){tokio::time::sleep(Duration::from_millis(20)).await;}}=>Err("Forming-bond scan canceled".into())}
        })?;
        let model = prepared.model(&generated).map_err(|e| e.to_string())?;
        let d = drawing.to_mut();
        d.models
            .retain(|m| !m.linked_atoms.iter().any(|id| ids.contains(id)));
        d.models.push(model);
    }
    let mut launch = science::launch(&drawing, atom, charge, 1).map_err(|e| e.to_string())?;
    let parents =
        science::hydrogen_parents(&drawing, &launch).ok_or("Missing scan hydrogen attachments")?;
    let mut sites = Vec::new();
    for (&source, parent) in launch.atoms.iter().zip(parents) {
        let a = source.and_then(|id| doc.atom(id));
        if let Some(atom) = a.filter(|a| a.map_num > 0) {
            sites.push(Site::Mapped(atom.map_num));
            continue;
        }
        let parent = parent
            .or_else(|| {
                let atom = a.filter(|a| a.element == "H")?;
                doc.bonds.iter().find_map(|b| {
                    if b.a == atom.id {
                        Some(b.b)
                    } else if b.b == atom.id {
                        Some(b.a)
                    } else {
                        None
                    }
                })
            })
            .and_then(|id| doc.atom(id))
            .filter(|a| a.map_num > 0)
            .ok_or("Map each heavy atom and each transferred hydrogen")?;
        sites.push(Site::Hydrogen(parent.map_num));
    }
    let mut frame = (*launch.frame).clone();
    if generate && let Some(seed) = super::seed::from_drawing(&drawing, &launch, forming_maps) {
        frame.positions_angstrom = seed;
        launch.frame = std::sync::Arc::new(frame.clone());
    }
    if let Some(s) = optimize {
        let job = Job {
            optimize: true,
            frequencies: false,
            masses: None,
            isotope_labels: vec![],
            numbers: frame.numbers.clone(),
            positions: frame.positions_angstrom.clone(),
            charge,
            uhf: 0,
            method: run::worker_method(s.method),
            conventions: s.conventions,
            scf: ScfSettings {
                accuracy: s.accuracy,
                electronic_temperature_k: s.electronic_temperature_k,
                max_iterations: s.max_iterations,
                retries: vec![],
            },
            solvent: s.solvent.clone(),
            threads: 1,
            fixed: vec![],
            tight: true,
            topology: None,
            mlip: None,
            max_steps: None,
            thermo: Default::default(),
            properties: Some(Properties {
                gradient: false,
                bond_orders: false,
                orbitals: OrbitalOutput::None,
            }),
        };
        let r = run::run(executable, job, cancel, |_| {}).map_err(|e| e.to_string())?;
        if !r.converged {
            return Err("Scan endpoint optimization did not converge".into());
        }
        frame.positions_angstrom = r.positions;
    }
    let bonds = science::frame_bonds(&drawing, &launch.atoms).map_err(|e| e.to_string())?;
    Ok(Species {
        bonds,
        frame,
        sites,
        launch,
    })
}

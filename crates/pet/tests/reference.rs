//! Recreate reference.json with scripts/crystal_search/generate_pet_reference.py.
//! These tests use the publisher's checkpoint, never the Python interpreter.
use reshiki_pet::{Device, Frame, Model};
use serde::Deserialize;
use std::time::Instant;

#[derive(Deserialize)]
struct Reference {
    name: String,
    numbers: Vec<u8>,
    positions: Vec<[f64; 3]>,
    cell: [[f64; 3]; 3],
    energy_ev: f64,
    forces_ev_per_ang: Vec<[f64; 3]>,
    stress_gpa: [[f64; 3]; 3],
}
impl Reference {
    fn frame(&self) -> Frame<'_> {
        Frame {
            numbers: &self.numbers,
            positions: &self.positions,
            cell: self.cell,
        }
    }
}

fn delta(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .map(|(x, y)| (x - y).abs())
        .fold(0., f64::max)
}

fn check_reference(device: Device) {
    let cases: Vec<Reference> = serde_json::from_str(include_str!("reference.json")).unwrap();
    let start = Instant::now();
    let mut model = Model::load(std::env::var_os("RESHIKI_PET_MODEL").unwrap(), device).unwrap();
    eprintln!("load {:?}", start.elapsed());
    let frames = cases.iter().map(Reference::frame).collect::<Vec<_>>();
    let start = Instant::now();
    let batch = model.energies(&frames).unwrap();
    eprintln!("{} batched energies in {:?}", batch.len(), start.elapsed());
    assert_eq!(batch.len(), cases.len());
    let packed = model.evaluate_batch(&frames).unwrap();
    assert_eq!(packed.len(), cases.len());
    assert!(model.evaluate_batch(&[]).unwrap().is_empty());
    let mut ok = true;
    for ((case, energy), joined) in cases.iter().zip(batch).zip(packed) {
        let start = Instant::now();
        let p = model.evaluate(case.frame()).unwrap();
        let e = (case.energy_ev - p.energy_ev).abs() / case.numbers.len() as f64;
        let eb = (case.energy_ev - energy)
            .abs()
            .max((case.energy_ev - joined.energy_ev).abs())
            / case.numbers.len() as f64;
        let f = delta(&case.forces_ev_per_ang, &p.forces_ev_per_ang)
            .max(delta(&case.forces_ev_per_ang, &joined.forces_ev_per_ang));
        let s =
            delta(&case.stress_gpa, &p.stress_gpa).max(delta(&case.stress_gpa, &joined.stress_gpa));
        eprintln!(
            "{:28} {:?} ΔE {:.4e} batch {:.4e} F {:.4e} S {:.4e}",
            case.name,
            start.elapsed(),
            e,
            eb,
            f,
            s
        );
        ok &= e < 1e-5 && eb < 1e-5 && f < 1e-4 && s < 0.003;
    }
    // The same matrix sizes can describe a different species order,
    // graph, periodic image and cell. Device buffers and plans are reused.
    let cell = [[14., 0., 0.], [0., 14., 0.], [0., 0., 14.]];
    let first = Frame {
        numbers: &[8, 8, 79],
        positions: &[[0.; 3], [1.4, 0., 0.], [7., 0., 0.]],
        cell,
    };
    let permuted = Frame {
        numbers: &[79, 8, 8],
        positions: &[[7., 0., 0.], [15.4, 0., 0.], [0.; 3]],
        cell: [[14., 0., 0.], [0., 13., 0.], [0., 0., 14.]],
    };
    let a = model.evaluate(first).unwrap();
    let b = model.evaluate(permuted).unwrap();
    assert!((a.energy_ev - b.energy_ev).abs() < 1e-5);
    let mut reordered = b.forces_ev_per_ang;
    reordered.reverse();
    assert!(delta(&a.forces_ev_per_ang, &reordered) < 1e-4);
    assert!(a.forces_ev_per_ang[0][0].abs() > 0.01);
    assert!((a.stress_gpa[0][0] * 14. - b.stress_gpa[0][0] * 13.).abs() < 0.003);
    let c = model.energies(&[permuted]).unwrap()[0];
    assert!((c - b.energy_ev).abs() < 1e-5);
    let repeat = model.evaluate(first).unwrap();
    assert!((repeat.energy_ev - a.energy_ev).abs() < 1e-5);
    assert!(delta(&repeat.forces_ev_per_ang, &a.forces_ev_per_ang) < 1e-4);
    assert!(ok);
}

#[test]
#[ignore = "needs RESHIKI_PET_MODEL pointing to PET-OAM-L v0.1.1"]
fn cpu_reference() {
    check_reference(Device::Cpu);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "needs RESHIKI_PET_MODEL pointing to PET-OAM-L v0.1.1"]
fn metal_reference() {
    check_reference(Device::Metal);
}

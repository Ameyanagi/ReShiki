//! Run with `cargo run --release -p reshiki-pet --features engine --example silicon -- PATH [cpu|metal]`.
use reshiki_pet::{Device, Frame, Model};

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("Pass the path to pet-oam-l-v0.1.1.ckpt")?;
    let device = match args.next().as_deref() {
        None => Device::Cpu,
        Some(value) if value == "cpu" => Device::Cpu,
        Some(value) if value == "metal" => Device::Metal,
        _ => return Err("Choose cpu or metal".into()),
    };
    let mut model = Model::load(path, device)?;
    // Diamond Si primitive cell, with a small displacement on the second
    // atom so the forces are visible. Lattice vectors are rows in ångströms.
    let a = 5.43;
    let h = a / 2.;
    let q = a / 4.;
    let crystal = Frame {
        numbers: &[14, 14],
        positions: &[[0., 0., 0.], [q + 0.025, q, q]],
        cell: [[0., h, h], [h, 0., h], [h, h, 0.]],
    };
    let point = model.evaluate(crystal)?;
    println!("Energy (eV)        {:.8}", point.energy_ev);
    println!("Forces (eV/Å)      {:.6?}", point.forces_ev_per_ang);
    println!("Stress (GPa)       {:.6?}", point.stress_gpa);
    Ok(())
}

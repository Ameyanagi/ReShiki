//! Opt-in single-worker measurements on real GFN2-xTB valence spectra.
use super::executable;
use reshiki_qcdata::{
    IrcEndpoint, IrcPath, IrcRelaxedEnd, Trajectory, XtbSettings, walsh::WalshDiagram,
};
use reshiki_xtb_worker::client::Cancel;
use std::time::Instant;

fn path(t: Trajectory, ts: usize) -> IrcPath {
    IrcPath::new(
        t,
        ts,
        [IrcEndpoint::Reactant, IrcEndpoint::Product],
        [true; 2],
        std::array::from_fn(|_| IrcRelaxedEnd {
            energy_hartree: 0.,
            positions_angstrom: vec![],
        }),
    )
    .unwrap()
}

fn calculate(path: &IrcPath) -> WalshDiagram {
    let settings: XtbSettings =
        serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
    reshiki_xtb_jobs::walsh::calculate(executable(), path, &settings, &Cancel::default(), |_, _| {})
        .unwrap()
}

#[test]
#[ignore = "real GFN2 worker, compact full/light size and timing measurement"]
fn tridecane_path_orbital_storage() {
    // An all-trans, tetrahedral C13H28 chain. Stretch one terminal bond
    // slightly across 30 geometries so storage reflects changing MOs.
    let mut numbers = vec![];
    let mut xyz = vec![];
    for i in 0..13 {
        let sign = if i % 2 == 0 { 1. } else { -1. };
        let center = [
            1.54 * (2.0_f64 / 3.).sqrt() * f64::from(i),
            sign * 1.54 / (2. * 3.0_f64.sqrt()),
            0.,
        ];
        numbers.push(6);
        xyz.push(center);
        let mut hydrogen = |dir: [f64; 3]| {
            numbers.push(1);
            xyz.push(std::array::from_fn(|k| center[k] + 1.09 * dir[k]));
        };
        for z in [-1., 1.] {
            hydrogen([0., sign / 3.0_f64.sqrt(), z * (2.0_f64 / 3.).sqrt()]);
        }
        if i == 0 || i == 12 {
            hydrogen([
                if i == 0 { -1. } else { 1. } * (2.0_f64 / 3.).sqrt(),
                -sign / 3.0_f64.sqrt(),
                0.,
            ]);
        }
    }
    assert_eq!(numbers.len(), 41);
    let mut trajectory: Trajectory = serde_json::from_value(serde_json::json!({
        "numbers": numbers, "masses_amu":numbers.iter().map(|z|if *z==6 {12.}else{1.}).collect::<Vec<_>>(),
        "charge":0,"multiplicity":1,"energies_hartree":vec![0.;30]
    })).unwrap();
    for i in 0..30 {
        let mut frame = xyz.clone();
        frame[1][2] += f64::from(i) * 0.005;
        trajectory.positions_angstrom.extend(frame.into_flattened());
    }
    let path = path(trajectory, 15);
    let start = Instant::now();
    let diagram = calculate(&path);
    let elapsed = start.elapsed();
    let nao = diagram.frames[0].channels[0].energies_hartree.len();
    let heap = diagram.heap_bytes();
    let full = serde_json::to_vec_pretty(&diagram).unwrap().len();
    let light = serde_json::to_vec_pretty(&diagram.light()).unwrap().len();
    eprintln!(
        "C13H28, {} samples, {nao} valence orbitals: {elapsed:?}, heap {heap}, full JSON {full}, light JSON {light} bytes",
        diagram.frames.len()
    );
    assert!(light < full / 2);
    assert!(!diagram.light().has_coefficients());
}

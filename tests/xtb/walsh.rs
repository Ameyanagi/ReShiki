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

fn calculate(path: &IrcPath, changes: &[[usize; 2]]) -> WalshDiagram {
    let settings: XtbSettings =
        serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
    reshiki_xtb_jobs::walsh::calculate(
        executable(),
        path,
        &settings,
        changes,
        &Cancel::default(),
        |_, _| {},
    )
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
    let diagram = calculate(&path, &[[0, 1]]);
    let elapsed = start.elapsed();
    let nao = diagram.frames[0].channels[0].energies_hartree.len();
    let heap = diagram.heap_bytes();
    let full = serde_json::to_vec_pretty(&diagram).unwrap().len();
    let light = serde_json::to_vec_pretty(&diagram.light()).unwrap().len();
    eprintln!(
        "C13H28, {} samples, {nao} valence orbitals: {elapsed:?}, heap {heap}, full JSON {full}, light JSON {light} bytes",
        diagram.frames.len()
    );
    let baseline_full = serde_json::to_vec_pretty(&path).unwrap().len();
    let baseline_light = serde_json::to_vec_pretty(&path.light()).unwrap().len();
    path.orbitals.publish(std::sync::Arc::new(diagram.clone()));
    let full_path = serde_json::to_vec_pretty(&path).unwrap();
    let light_path = serde_json::to_vec_pretty(&path.light()).unwrap();
    for payload in [&light_path, &full_path] {
        let saved: IrcPath = serde_json::from_slice(payload).unwrap();
        saved.validate().unwrap();
        assert!(
            saved.orbitals.get().is_some(),
            "{:?}",
            saved.orbitals.warning()
        );
    }
    eprintln!(
        "Full IRC JSON {} → {} bytes, light IRC JSON {} → {} bytes",
        baseline_full,
        full_path.len(),
        baseline_light,
        light_path.len()
    );
    assert!(light < full / 2);
    assert!(!diagram.light().has_coefficients());
}

#[test]
#[ignore = "real GFN2 worker on the captured Claisen IRC"]
fn claisen_path_orbital_tracks() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../crates/qcdata/tests/fixtures/claisen-irc.json"
    ))
    .unwrap();
    let mut t: Trajectory = serde_json::from_value(fixture["irc"].clone()).unwrap();
    // This legacy fixture includes an extra relaxed minimum at each end.
    let width = t.numbers.len() * 3;
    let last = t.steps() - 1;
    t.positions_angstrom = t.positions_angstrom[width..width * last].to_vec();
    t.energies_hartree = t.energies_hartree[1..last].to_vec();
    let path = path(t, fixture["ts_index"].as_u64().unwrap() as usize - 1);
    let start = Instant::now();
    // Allyl vinyl ether forms C1–C6 and breaks O3–C4.
    // Discovered segments need to infer these changes from their own endpoints.
    let d = calculate(&path, &[]);
    let mut tracks: Vec<_> = d.tracks.iter().collect();
    tracks.sort_by(|a, b| {
        b.character
            .as_ref()
            .unwrap()
            .score_hartree
            .total_cmp(&a.character.as_ref().unwrap().score_hartree)
    });
    eprintln!(
        "Claisen: {} frames, {} tracks, {} sampled encounters, {:?}",
        d.frames.len(),
        tracks.len(),
        d.crossings.len(),
        start.elapsed()
    );
    for track in &tracks {
        let c = track.character.as_ref().unwrap();
        eprintln!(
            "{}: span {:.5} Eh, weight {:.3}, score {:.5} Eh",
            c.name, c.energy_span_hartree, c.reacting_weight, c.score_hartree
        );
    }
    use reshiki_qcdata::walsh::OrbitalKind;
    let ts = d
        .frames
        .iter()
        .position(|f| f.path_index == path.ts_index)
        .unwrap();
    for occupied in [true, false] {
        let ranked: Vec<_> = tracks
            .iter()
            .copied()
            .filter(|t| (d.point(t, ts).unwrap().occupation > 0.5) == occupied)
            .collect();
        for pair in [[0, 5], [2, 3]] {
            let rank = ranked
                .iter()
                .position(|t| {
                    let c = t.character.as_ref().unwrap();
                    matches!(c.kind, OrbitalKind::Sigma | OrbitalKind::SigmaStar)
                        && c.pair.is_some_and(|p| p.atoms == pair)
                })
                .map(|i| i + 1);
            eprintln!(
                "TS occupied={occupied}, reacting σ/σ* {pair:?}: rank {rank:?} of {}",
                ranked.len()
            );
            if !occupied || pair == [2, 3] {
                assert!(
                    rank.is_some_and(|r| r <= 4),
                    "pair {pair:?}, occupied={occupied}, rank {rank:?}"
                );
            }
        }
    }
    assert_eq!(tracks.len(), 32);
    assert_eq!(d.frames.len(), 30);
    assert!(tracks[0].character.as_ref().unwrap().score_hartree > 0.);
    for t in tracks {
        for k in 0..d.frames.len() {
            assert_eq!(d.point(t, k).unwrap().coefficients.unwrap().len(), 32);
        }
    }
}

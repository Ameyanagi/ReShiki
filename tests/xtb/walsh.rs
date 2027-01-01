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
        &[],
        &Cancel::default(),
        |_, _| {},
    )
    .unwrap()
}

#[test]
fn arrow_drawing_keeps_newly_sampled_tracks_on_the_selected_path() {
    use reshiki::document::Document;
    use std::{fs, time::Duration};

    let mut drawing: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../fixtures/transition-state-endpoints/claisen-desktop-save.rsk"
    ))
    .unwrap();
    let results = drawing["science"]["results"].as_array_mut().unwrap();
    results[0]["result"]["run"]["transition_state"]["irc"]
        .as_object_mut()
        .unwrap()
        .remove("orbitals");
    results.push(results[0].clone());
    for full in [false, true] {
        drawing["science"]["results"][1]["keep_full"] = full.into();
        let dir = tempfile::tempdir().unwrap();
        let bytes = serde_json::to_vec(&drawing).unwrap();
        let source = dir.path().join("path.rsk");
        fs::write(&source, &bytes).unwrap();
        let output = super::headless::run_cli(
            dir.path(),
            &[
                "path-orbitals",
                "--from",
                "path.rsk",
                "--result",
                "1",
                "--place-arrows",
                "arrows.rsk",
            ],
            b"",
            Duration::from_secs(120),
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read(source).unwrap(), bytes);
        let saved =
            Document::from_native_file(&fs::read(dir.path().join("arrows.rsk")).unwrap()).unwrap();
        assert!(saved.arrows.iter().any(|a| a.start_anchor.is_some()));
        let diagram = |index: usize| {
            saved.science.results[index]
                .result
                .run
                .as_ref()
                .unwrap()
                .transition_state
                .as_ref()
                .unwrap()
                .irc
                .as_ref()
                .unwrap()
                .orbitals
                .get()
        };
        assert!(diagram(0).is_none());
        let sampled = diagram(1).unwrap();
        assert!(!sampled.ibos.is_empty());
        assert_eq!(sampled.has_coefficients(), full);
    }
}

/// `ts --out-dir`'s irc-path.json keeps the path at full precision: reloaded, it gives
/// `path-orbitals` the live path's orbitals, which the compact f32 copy alone would not.
#[test]
fn irc_path_sidecar_recomputes_the_live_orbitals() {
    use reshiki::path_orbitals::irc::Sidecar;
    let water = [
        [0., 0., 0.1173],
        [0., 0.7572, -0.4692],
        [0., -0.7572, -0.4692],
    ];
    let mut trajectory: Trajectory = serde_json::from_value(serde_json::json!({
        "numbers": [8, 1, 1], "masses_amu": [15.999, 1.008, 1.008],
        "charge": 0, "multiplicity": 1, "energies_hartree": [-5.07, -5.06, -5.07]
    }))
    .unwrap();
    for i in 0..3 {
        let mut frame = water;
        frame[1][1] += f64::from(i) * 0.012_345_678_9;
        trajectory.positions_angstrom.extend(frame.as_flattened());
    }
    let live = path(trajectory, 1);
    let settings: XtbSettings =
        serde_json::from_value(serde_json::json!({"method": "gfn2_xtb", "threads": 1})).unwrap();
    let text = serde_json::to_vec(&Sidecar::new(
        true,
        settings,
        (vec![], vec![]),
        live.clone(),
    ))
    .unwrap();
    let reloaded = Sidecar::read(&text).unwrap().path;
    assert_eq!(reloaded, live);
    let compact: IrcPath = serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
    assert_ne!(
        compact.trajectory.positions_angstrom,
        live.trajectory.positions_angstrom
    );
    let levels = |d: &WalshDiagram| -> Vec<Vec<f64>> {
        d.frames
            .iter()
            .map(|f| f.channels[0].energies_hartree.clone())
            .collect()
    };
    assert_eq!(
        levels(&calculate(&reloaded, &[])),
        levels(&calculate(&live, &[]))
    );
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
    eprintln!(
        "Claisen worker + canonical + localized analysis {:?}",
        start.elapsed()
    );
    assert_eq!(d.ibos.len(), 17, "{:?}", d.ibo_warning);
    for (rank, t) in d.ibos.iter().enumerate() {
        eprintln!(
            "IBO {:2}: {} → {}, {:.4} e, frames {:?}, changes {:?}",
            rank + 1,
            t.changes[0].character.name,
            t.changes.last().unwrap().character.name,
            t.transferred_charge,
            t.transfer_frames,
            t.changes
                .iter()
                .map(|c| (c.frame, &c.character.name))
                .collect::<Vec<_>>()
        );
    }
    let arrows: Vec<_> = (0..d.ibos.len())
        .filter_map(|rank| d.curly_arrow(rank))
        .collect();
    assert_eq!(arrows.len(), 3);
    assert!(
        arrows
            .iter()
            .any(|(a, b)| a.name == "π C1=C2" && b.name == "σ C1–C6")
    );
    assert!(
        arrows
            .iter()
            .any(|(a, b)| a.name == "σ O3–C4" && b.name == "π C2=O3")
    );
    assert!(
        arrows
            .iter()
            .any(|(a, b)| a.name == "π C5=C6" && b.name == "π C4=C5")
    );
    assert!(d.ibos[2].transferred_charge > 0.75 && d.ibos[3].transferred_charge < 0.25);
    // Light saves keep the same ranks and charge redistribution. Reopen a
    // full path too, exercising document validation of every localized row.
    path.orbitals.publish(std::sync::Arc::new(d.clone()));
    for (saved, full) in [(&path, true), (&path.light(), false)] {
        let encoded = serde_json::to_vec(saved).unwrap();
        let restored: IrcPath = serde_json::from_slice(&encoded).unwrap();
        restored.validate().unwrap();
        let diagram = restored.orbitals.get().expect("valid localized cache");
        for (rank, t) in d.ibos.iter().enumerate() {
            let decoded = &diagram.ibos[rank];
            assert_eq!(t.changes, decoded.changes);
            assert_eq!(t.charges, decoded.charges);
            assert_eq!(t.transferred_charge, decoded.transferred_charge);
            assert_eq!(
                diagram.ibo_point(rank, 0).unwrap().coefficients.is_some(),
                full
            );
        }
    }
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

#[test]
#[ignore = "real GFN2 worker on the verified chloride + methyl bromide IRC"]
fn sn2_path_intrinsic_bond_orbitals() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../crates/qcdata/tests/fixtures/sn2-ibo-irc.json"
    ))
    .unwrap();
    let trajectory = serde_json::from_value(fixture["irc"].clone()).unwrap();
    let path = path(trajectory, fixture["ts_index"].as_u64().unwrap() as usize);
    let start = Instant::now();
    let d = calculate(&path, &[[0, 1], [1, 2]]);
    eprintln!(
        "SN2 worker + canonical + localized analysis {:?} for {} samples",
        start.elapsed(),
        d.frames.len()
    );
    assert_eq!(d.ibos.len(), 11, "{:?}", d.ibo_warning);
    let arrows: Vec<_> = d
        .ibos
        .iter()
        .enumerate()
        .filter_map(|(rank, t)| {
            let (a, b) = d.curly_arrow(rank)?;
            eprintln!(
                "SN2 {} → {}, {:.4} e, frames {:?}",
                a.name, b.name, t.transferred_charge, t.transfer_frames
            );
            Some((a.name.as_str(), b.name.as_str()))
        })
        .collect();
    assert!(arrows.contains(&("n Cl1", "σ Cl1–C2")), "{arrows:?}");
    assert!(arrows.contains(&("σ C2–Br3", "n Br3")), "{arrows:?}");
}

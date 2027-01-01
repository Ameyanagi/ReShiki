use super::*;
use reshiki_model::graphics::{
    OrbitalPathLink,
    path_animation::{PathFrames, StillFrame},
};

fn fixture(name: &str) -> Document {
    let path = format!(
        "{}/tests/fixtures/orbital-scene/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    Document::from_native_file(&std::fs::read(path).unwrap()).unwrap()
}

fn open(name: &str) -> Scene {
    Scene::open(&fixture(name), None)
        .map_err(|p| format!("{p:?}"))
        .unwrap()
}

fn shown(orbital: Pick) -> Shown {
    Shown {
        orbital,
        spin: None,
        iso: DEFAULT_ISO,
        colors: None,
    }
}

fn name(name: &str) -> Pick {
    Pick::Name(name.into())
}

/// The colour families of the surface fills: blue, orange, green, magenta.
fn families(svg: &str) -> [bool; 4] {
    let mut found = [false; 4];
    for fill in svg.split("fill=\"rgb(").skip(1) {
        let rgb: Vec<i32> = fill
            .split(')')
            .next()
            .unwrap()
            .split(',')
            .map(|v| v.parse().unwrap())
            .collect();
        let [r, g, b] = rgb[..] else { unreachable!() };
        found[0] |= b > r + 40 && b > g;
        found[1] |= r > b + 60 && r > g + 20;
        found[2] |= g > r + 60 && g > b + 60;
        found[3] |= r > g + 60 && b > g + 60;
    }
    found
}

fn root(svg: &str) -> &str {
    svg.split('>').next().unwrap()
}

const HYDROGEN: &str = "2\nhydrogen\nH -0.4 0 0\nH 0.4 0 0\n";

// The CLI serializes worker metadata with empty coefficient strings.
// The actual row-major values travel alongside it in named matrices.
fn raw_calculation() -> serde_json::Value {
    serde_json::json!({
        "method": "gxtb", "settings": {"charge": 0, "uhf": 0, "threads": 1},
        "orbitals": {
            "alpha": {"energies_hartree": [-0.5, 0.2], "occupations": [2, 0], "rows": [0, 1], "coefficients": ""},
            "beta": "restricted", "core_electrons": [0, 0],
            "basis": {"shells": [
                {"atom": 0, "l": 0, "pure": false, "exponents_per_bohr2": [1.2, 0.4], "coefficients": [0.6, 0.5]},
                {"atom": 1, "l": 0, "pure": false, "exponents_per_bohr2": [1.2, 0.4], "coefficients": [0.6, 0.5]}
            ]}
        },
        "arrays": [{"name":"coefficients_alpha","shape":[2,2],"chunks":1}],
        "coefficients_alpha": {"shape": [2, 2], "values": [0.6, 0.6, 0.9, -0.9]}
    })
}

#[test]
fn raw_cli_orbitals_mesh_and_turn_in_the_existing_scene() {
    for method in ["gfn2", "gxtb"] {
        let mut calc = raw_calculation();
        calc["method"] = method.into();
        let mut scene =
            Scene::open_orbitals(HYDROGEN.as_bytes(), calc.to_string().as_bytes(), None).unwrap();
        let info = scene.info();
        assert_eq!(
            (info.kind, info.atoms, info.orbitals.len()),
            ("single", 2, 2)
        );
        assert_eq!(info.orbitals[1].orbital, name("LUMO"));
        assert!(info.orbitals.iter().all(|o| o.available));
        scene.show(&[shown(name("LUMO"))]).unwrap();
        let still = scene.render(&View::default()).unwrap();
        assert_eq!(families(&still), [true, true, false, false]);
        let rotated = scene
            .render(&View {
                rotation: Some([0.9, 0.3, -0.2, 0.1]),
                ..View::default()
            })
            .unwrap();
        assert_ne!(rotated, still);
    }
}

#[test]
fn raw_path_follows_phase_and_builds_the_requested_frames_own_contractions() {
    let first = raw_calculation();
    let mut next = first.clone();
    for shell in next["orbitals"]["basis"]["shells"].as_array_mut().unwrap() {
        shell["coefficients"][0] = 0.3.into();
    }
    next["coefficients_alpha"]["values"] = serde_json::json!([-0.6, -0.6, -0.9, 0.9]);
    let xyz = format!("{HYDROGEN}{}", HYDROGEN.replace("0.4", "0.5"));
    let bytes = serde_json::to_vec(&[first, next]).unwrap();
    let mut scene = Scene::open_orbitals(xyz.as_bytes(), &bytes, Some(1)).unwrap();
    let info = scene.info().path.unwrap();
    assert_eq!((info.frames, info.samples, info.ts), (2, 2, 1));
    assert_eq!((info.reactant, info.product), (None, None));
    let level = Level::Canonical(Spin::Alpha, 1);
    let (a, row_a) = scene.row(level, 0).unwrap();
    let (b, row_b) = scene.row(level, 1).unwrap();
    assert_eq!(row_a, row_b);
    assert_eq!(row_b, [-0.9_f32 as f64, 0.9_f32 as f64]);
    assert_ne!(a.shells[0].coefficients, b.shells[0].coefficients);
    scene.show(&[shown(Pick::Index(1))]).unwrap();
    let last = scene.render(&View::default()).unwrap();
    assert_eq!(scene.drawn(), Some(1));
    let first = scene
        .render(&View {
            frame: Some(FrameRef::Index(0)),
            ..View::default()
        })
        .unwrap();
    assert_eq!(scene.drawn(), Some(0));
    assert_ne!(first, last);
}

#[test]
fn raw_frame_requests_keep_playback_meshes_and_fail_without_moving_the_cursor() {
    let bytes = serde_json::to_vec(&vec![raw_calculation(); 15]).unwrap();
    let mut scene = Scene::open_orbitals(HYDROGEN.repeat(15).as_bytes(), &bytes, Some(0)).unwrap();
    scene.show(&[shown(Pick::Index(0))]).unwrap();
    for _ in 0..10 {
        scene.build_next(30, 30);
    }
    let key = scene.shown[0].0;
    let missing: Vec<_> = (0..15).filter(|&i| scene.mesh(key, i).is_none()).collect();
    let cached = scene.built.clone();
    assert_eq!(cached.len(), 11);
    let current = missing[0];
    scene.render(&at(FrameRef::Index(current))).unwrap();
    assert_eq!(scene.drawn(), Some(current));
    for (k, frame, meshes) in cached {
        assert!(Arc::ptr_eq(scene.mesh(k, frame).unwrap(), &meshes));
    }
    // Simulate a sample without coefficients after an unsuccessful background build.
    let bad = missing[1];
    let Source::Path(path) = &mut scene.source else {
        unreachable!()
    };
    Arc::make_mut(&mut path.diagram).frames[bad].basis = None;
    scene.failed.push((key, bad));
    let error = scene.render(&at(FrameRef::Index(bad))).unwrap_err();
    assert!(matches!(error, Problem::Failed(message) if message == scene.missing));
    let Source::Path(path) = &scene.source else {
        unreachable!()
    };
    assert_eq!(path.current, current);
    assert_eq!(scene.drawn(), Some(current));
}

#[test]
fn raw_path_preserves_standalone_reference_rows_across_swaps_and_sign_changes() {
    let mut reference = raw_calculation();
    reference["coefficients_alpha"]["values"] = serde_json::json!([-0.5, -0.5, -0.75, 0.75]);
    let mut swapped = reference.clone();
    swapped["coefficients_alpha"]["values"] = serde_json::json!([0.75, -0.75, 0.5, 0.5]);
    let single =
        Scene::open_orbitals(HYDROGEN.as_bytes(), reference.to_string().as_bytes(), None).unwrap();
    let path = serde_json::json!([reference, swapped, reference, swapped, reference]);
    let path = Scene::open_orbitals(
        HYDROGEN.repeat(5).as_bytes(),
        path.to_string().as_bytes(),
        Some(2),
    )
    .unwrap();
    for rank in 0..2 {
        let level = Level::Canonical(Spin::Alpha, rank);
        let expected = single.row(level, 0).unwrap();
        for sample in 0..5 {
            assert_eq!(path.row(level, sample).unwrap(), expected, "{sample}");
        }
    }
}

#[test]
fn raw_open_shell_reads_gxtb_beta_matrix_or_shared_gfn2_spatial_rows() {
    let mut calc = raw_calculation();
    calc["settings"] = serde_json::json!({"charge": 1, "uhf": 1});
    calc["orbitals"]["alpha"]["occupations"] = serde_json::json!([1, 0]);
    let mut beta = calc["orbitals"]["alpha"].clone();
    beta["occupations"] = serde_json::json!([0, 0]);
    calc["orbitals"]["beta"] = serde_json::json!({"unrestricted": beta});
    let open = |c: &serde_json::Value| {
        Scene::open_orbitals(HYDROGEN.as_bytes(), c.to_string().as_bytes(), None)
    };
    assert!(open(&calc).is_err());
    calc["coefficients_beta"] = serde_json::json!({"shape":[2,2],"values":[0.5,0.5,0.8,-0.8]});
    let level = Level::Canonical(Spin::Beta, 0);
    assert_eq!(open(&calc).unwrap().row(level, 0).unwrap().1, [0.5, 0.5]);
    // The total is still one electron, but the requested spin is wrong.
    let mut wrong = calc.clone();
    wrong["orbitals"]["alpha"]["occupations"] = serde_json::json!([0.75, 0]);
    wrong["orbitals"]["beta"]["unrestricted"]["occupations"] = serde_json::json!([0.25, 0]);
    assert!(open(&wrong).is_err());
    calc["method"] = "gfn2".into();
    calc["orbitals"]["beta"] = serde_json::json!({"same_orbitals":{"occupations":[0,0]}});
    calc.as_object_mut().unwrap().remove("coefficients_beta");
    assert_eq!(open(&calc).unwrap().row(level, 0).unwrap().1, [0.6, 0.6]);
    calc["orbitals"]["beta"]["same_orbitals"]["occupations"] = serde_json::json!([0.25, 0]);
    assert!(open(&calc).is_err());
}

#[test]
fn raw_occupations_count_valence_electrons_including_fractional_levels() {
    let open = |xyz: &str, calc: &serde_json::Value| {
        Scene::open_orbitals(xyz.as_bytes(), calc.to_string().as_bytes(), None)
    };
    let mut calc: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/orbital-scene/h2-gxtb.json"
    ))
    .unwrap();
    assert!(open(HYDROGEN, &calc).is_ok());
    let oxygen = "2\noxygen\nO -0.6 0 0\nO 0.6 0 0\n";
    assert!(open(oxygen, &calc).is_err());
    let both = serde_json::json!([calc, calc]);
    assert!(open(&oxygen.repeat(2), &both).is_err());
    // Simulate two fractional levels and two electrons frozen in a Li core.
    calc["orbitals"]["alpha"]["occupations"] = serde_json::json!([1.875, 0.12500001]);
    calc["orbitals"]["core_electrons"] = serde_json::json!([2, 0]);
    assert!(open("2\nLiH\nLi 0 0 0\nH 1.6 0 0\n", &calc).is_ok());
}

#[test]
fn raw_orbitals_reject_malformed_matrices_geometry_and_path_pairings() {
    let calc = raw_calculation();
    let open = |xyz: &str, c: &serde_json::Value| {
        Scene::open_orbitals(xyz.as_bytes(), c.to_string().as_bytes(), None)
    };
    for (path, value) in [
        ("/coefficients_alpha/shape", serde_json::json!([1, 4])),
        ("/coefficients_alpha/values", serde_json::json!([1, 0])),
        ("/orbitals/basis/shells/1/atom", 0.into()),
        ("/orbitals/basis/shells/1/atom", 2.into()),
        ("/orbitals/alpha/rows", serde_json::json!([0, 0])),
        ("/orbitals/basis", serde_json::Value::Null),
        ("/settings/uhf", 1.into()),
    ] {
        let mut broken = calc.clone();
        *broken.pointer_mut(path).unwrap() = value;
        assert!(open(HYDROGEN, &broken).is_err(), "{path}");
    }
    let both = serde_json::json!([calc, calc]);
    assert!(open(HYDROGEN, &both).is_err());
    assert!(open(&HYDROGEN.repeat(2), &calc).is_err());
    assert!(open(&format!("{HYDROGEN}2\nnext\nLi 0 0 0\nH 1 0 0\n"), &both).is_err());
    assert!(
        Scene::open_orbitals(HYDROGEN.as_bytes(), calc.to_string().as_bytes(), Some(1)).is_err()
    );
}

#[test]
fn a_light_save_lists_every_level_and_keeps_its_placed_rows() {
    let info = open("butadiene.rsk").info();
    assert_eq!((info.result, info.kind, info.atoms), (0, "single", 10));
    let available: Vec<_> = info
        .orbitals
        .iter()
        .filter(|o| o.available)
        .map(|o| (&o.orbital, o.label.as_str()))
        .collect();
    assert_eq!(
        available,
        [(&name("HOMO"), "HOMO"), (&name("LUMO"), "LUMO")]
    );
    let below = info.orbitals.iter().find(|o| o.orbital == name("HOMO-1"));
    assert_eq!(below.map(|o| o.label.as_str()), Some("HOMO−1"));
}

#[test]
fn turning_keeps_the_frame_and_the_theme_and_background_apply() {
    let mut scene = open("butadiene.rsk");
    scene.show(&[shown(name("HOMO"))]).unwrap();
    let still = scene.render(&View::default()).unwrap();
    assert_eq!(families(&still), [true, true, false, false]);
    let view = View {
        rotation: Some([0.9, 0.3, -0.2, 0.1]),
        quality: Quality::Turning,
        ..View::default()
    };
    let turning = scene.render(&view).unwrap();
    assert_eq!(root(&turning), root(&still));
    assert_ne!(turning, still);
    assert!(turning.len() < still.len());

    let dark = scene
        .render(&View {
            theme: Theme::Dark,
            background: Some("#102030".into()),
            ..View::default()
        })
        .unwrap();
    assert!(dark.contains("fill=\"rgb(16,32,48)\""));
    assert!(!still.contains("<rect"));
    assert_eq!(root(&dark), root(&still));
    assert_ne!(dark, still);
}

#[test]
fn several_orbitals_share_one_depth_sorted_picture_in_their_own_colours() {
    let mut scene = open("butadiene.rsk");
    let lumo = Shown {
        colors: Some(["#20c020".into(), "#c020c0".into()]),
        iso: 0.03,
        ..shown(name("LUMO"))
    };
    scene.show(&[shown(name("HOMO")), lumo]).unwrap();
    let both = scene.render(&View::default()).unwrap();
    assert_eq!(families(&both), [true; 4]);
    scene.show(&[]).unwrap();
    assert_eq!(
        families(&scene.render(&View::default()).unwrap()),
        [false; 4]
    );
}

fn at(frame: FrameRef) -> View {
    View {
        frame: Some(frame),
        ..View::default()
    }
}

fn named_frame(name: &str) -> View {
    at(FrameRef::Name(name.into()))
}

/// The samples built for `key`, in build order.
fn samples(scene: &Scene, key: usize) -> Vec<usize> {
    let key = scene.shown[key].0;
    (scene.built.iter())
        .filter(|(k, ..)| *k == key)
        .map(|(_, s, _)| *s)
        .collect()
}

#[test]
fn a_path_lists_its_frames_and_draws_any_of_them() {
    let mut scene = open("claisen-path.rsk");
    let info = scene.info();
    assert_eq!((info.kind, info.atoms), ("path", 14));
    assert_eq!(
        info.path,
        Some(PathInfo {
            frames: 121,
            ts: 60,
            reactant: Some(0),
            product: Some(120),
            samples: 30,
        })
    );
    for orbital in [name("HOMO"), Pick::Localized { ibo: 0 }] {
        assert!(
            info.orbitals
                .iter()
                .any(|o| o.orbital == orbital && o.available && !o.label.is_empty())
        );
    }
    let Source::Path(path) = &scene.source else {
        unreachable!()
    };
    for (view, frame) in [
        (View::default(), 60),
        (named_frame("R"), 0),
        (named_frame("ts"), 60),
        (named_frame("P"), 120),
        (at(FrameRef::Index(30)), 30),
    ] {
        assert_eq!(
            view.frame.map_or(Ok(path.ts), |f| path.frame(&f)).ok(),
            Some(frame)
        );
    }
    // The molecule moves along the path; each frame draws on its own.
    let pictures: Vec<_> = ["R", "TS", "P"]
        .map(|frame| scene.render(&named_frame(frame)).unwrap())
        .into();
    assert!(pictures[0] != pictures[1] && pictures[1] != pictures[2]);
    for orbital in [name("HOMO"), Pick::Localized { ibo: 0 }] {
        scene.show(&[shown(orbital)]).unwrap();
        assert_eq!(
            families(&scene.render(&named_frame("TS")).unwrap()),
            [true, true, false, false]
        );
    }
}

#[test]
fn frames_a_scene_does_not_have_are_invalid() {
    let mut path = open("claisen-path.rsk");
    for view in [named_frame("X"), at(FrameRef::Index(121))] {
        assert!(matches!(path.render(&view), Err(Problem::Invalid(_))));
    }
    let mut single = open("butadiene.rsk");
    assert!(matches!(
        single.render(&named_frame("TS")),
        Err(Problem::Invalid(_))
    ));
}

#[test]
fn a_path_builds_the_shown_frame_first_then_outward_together() {
    let mut scene = open("claisen-path.rsk");
    // Only the transition state's sample builds when shown.
    scene.show(&[shown(name("HOMO"))]).unwrap();
    assert_eq!(samples(&scene, 0), [15]);
    // The reactant shows that sample until its own is built.
    let early = scene.render(&named_frame("R")).unwrap();
    assert_eq!(scene.drawn(), Some(15));
    assert_eq!(
        scene.build_next(30, 30),
        Progress {
            remaining: 28,
            nearer: true
        }
    );
    assert_eq!(scene.drawn(), Some(0));
    assert_ne!(scene.render(&named_frame("R")).unwrap(), early);
    // Then the far end, which brings the reactant nothing nearer.
    assert_eq!(
        scene.build_next(30, 30),
        Progress {
            remaining: 27,
            nearer: false
        }
    );
    // A second orbital reaches each sample with the first.
    scene
        .show(&[shown(name("HOMO")), shown(Pick::Localized { ibo: 0 })])
        .unwrap();
    assert_eq!(samples(&scene, 1), [15, 0]);
    assert_eq!(scene.build_next(30, 30).remaining, 27);
    assert_eq!(samples(&scene, 1), [15, 0, 29]);
    assert_eq!(scene.build_next(30, 30).remaining, 26);
    assert_eq!(samples(&scene, 0), [15, 0, 29, 1]);
    assert_eq!(samples(&scene, 1), [15, 0, 29, 1]);
    // A single geometry has nothing to build in the background.
    let mut single = open("butadiene.rsk");
    single.show(&[shown(name("HOMO"))]).unwrap();
    assert_eq!(single.build_next(30, 30), Progress::default());
}

#[test]
fn an_idle_path_builds_both_ends_from_a_frame_between_them() {
    let mut scene = open("claisen-path.rsk");
    scene.show(&[shown(name("HOMO"))]).unwrap();
    scene.render(&at(FrameRef::Index(20))).unwrap();
    let Source::Path(path) = &scene.source else {
        unreachable!()
    };
    let own = path.nearest(20);
    // The saddle's sample is built already, so it takes no place of the two.
    while scene.build_next(2, 2).remaining > 0 {}
    let mut built = samples(&scene, 0);
    built.sort();
    let mut ends = [0, own, 15, 29];
    ends.sort();
    assert_eq!(built, ends);
}

#[test]
fn a_path_keeps_only_the_window_near_the_frame_drawn_last_and_builds_a_key_once() {
    let mut scene = open("claisen-path.rsk");
    // The same orbital in other colours is one build.
    let recoloured = Shown {
        colors: Some(["#ff0000".into(), "#0000ff".into()]),
        ..shown(name("HOMO"))
    };
    scene.show(&[shown(name("HOMO")), recoloured]).unwrap();
    // The window: the frame's sample, the ends, then outward from the frame's,
    // six in all, and the saddle's, built when shown and always kept.
    let window = |scene: &Scene, frame: usize| -> Vec<usize> {
        let Source::Path(path) = &scene.source else {
            unreachable!()
        };
        let mut window = path_animation::build_order(30, 15, path.nearest(frame));
        window.retain(|&s| s != 15);
        window.truncate(6);
        window.push(15);
        window.sort();
        window
    };
    let built = |scene: &Scene| {
        let mut built: Vec<usize> = scene.built.iter().map(|(_, s, _)| *s).collect();
        built.sort();
        built
    };
    scene.render(&at(FrameRef::Index(20))).unwrap();
    while scene.build_next(5, 5).remaining > 0 {}
    let early = window(&scene, 20);
    assert_eq!(built(&scene), early);
    // Moving on drops the samples only the old window held.
    scene.render(&at(FrameRef::Index(100))).unwrap();
    while scene.build_next(5, 5).remaining > 0 {}
    let late = window(&scene, 100);
    assert_eq!(built(&scene), late);
    assert!(early.iter().any(|s| !late.contains(s)));
    // A playing path builds only the frame's own sample, and keeps the rest.
    scene.render(&at(FrameRef::Index(20))).unwrap();
    let Source::Path(path) = &scene.source else {
        unreachable!()
    };
    let own = path.nearest(20);
    assert!(!late.contains(&own));
    assert_eq!(scene.build_next(0, 30).remaining, 0);
    assert_eq!(scene.build_next(0, 30), Progress::default());
    let mut played = [late, vec![own]].concat();
    played.sort();
    assert_eq!(built(&scene), played);
}

#[test]
fn a_light_saved_path_opens_by_default_and_draws_its_frames_without_orbitals() {
    let mut doc = fixture("claisen-path.rsk");
    let stored = &mut doc.science.results[0];
    stored.result = Arc::new(stored.result.light(&[]));
    // Opened by default too, as result 0 is: the molecule and its levels.
    let mut scene = Scene::open(&doc, None).unwrap();
    let info = scene.info();
    let path = info.path.unwrap();
    assert_eq!((path.frames, path.ts, path.samples), (30, 15, 30));
    assert!(info.orbitals.iter().all(|o| !o.available));
    assert!(matches!(
        scene.show(&[shown(name("HOMO"))]),
        Err(Problem::Failed(_))
    ));
    assert!(scene.render(&named_frame("P")).unwrap().contains("<path"));
}

#[test]
fn a_light_save_opens_its_first_result_in_file_order_by_default() {
    let mut doc = fixture("butadiene.rsk");
    let butadiene = &mut doc.science.results[0];
    butadiene.result = Arc::new(butadiene.result.light(&[]));
    let mut claisen = fixture("claisen-path.rsk").science.results.remove(0);
    claisen.result = Arc::new(claisen.result.light(&[]));
    doc.science.results.insert(0, claisen);
    // The path comes first, so it opens, though the single geometry after
    // it could show its molecule too.
    let scene = Scene::open(&doc, None).unwrap();
    assert_eq!(scene.info().result, 0);
    assert!(scene.info().path.is_some());
}

/// A placed path animation's frame `frame` with `orbital` (the HOMO's
/// track at the saddle) the desktop's way: its frames bonded as IRC playback
/// bonds them, one reach for all, each frame's nearest sample meshed from the
/// track's phase-aligned row at the sample's geometry and registered as a
/// path mesh, the saddle's as the still orbital; drawn with no card in a
/// square the scene's size. `kept` carries one playing session's scratch
/// drawing from frame to frame, as the desktop's does.
fn desktop_path_frame(
    kept: &mut Scratch,
    doc: &Document,
    frame: usize,
    rotation: [f32; 4],
    theme: CanvasTheme,
) -> String {
    let result = &doc.science.results[0].result;
    let irc = result
        .run
        .as_ref()
        .unwrap()
        .transition_state
        .as_ref()
        .unwrap();
    let irc = irc.irc.as_ref().unwrap();
    let diagram = irc.orbitals.get().unwrap();
    let geometries: Vec<_> = (0..irc.steps())
        .map(|i| {
            let frame = irc.frame(i).unwrap();
            let bohr: Vec<f64> = (frame.positions_angstrom.iter().flatten())
                .map(|x| x / ANGSTROM_PER_BOHR)
                .collect();
            let bonds = reshiki_optimize::ts::bonds(&frame.numbers, &bohr).unwrap();
            EnergyProfileGeometry {
                frame,
                bonds: bonds.into_iter().map(|(a, b)| [a, b]).collect(),
                forming: vec![],
                breaking: vec![],
            }
        })
        .collect();
    let reach = (geometries.iter())
        .filter_map(|g| path_animation::frame_reach(g, Default::default()))
        .fold(0., f32::max);
    let saddle = (0..diagram.frames.len())
        .find(|&k| diagram.frames[k].path_index == irc.ts_index)
        .unwrap();
    // The levels' smeared occupations leave the LUMO a trace: the HOMO is
    // the last level more than half filled.
    let homo = diagram.frames[saddle].channels[0]
        .occupations
        .iter()
        .rposition(|&o| o > 1.)
        .unwrap();
    let track = (diagram.tracks.iter())
        .find(|t| t.channel == 0 && t.levels[saddle] == homo as u32)
        .unwrap();
    let figure = |sample: usize| {
        let point = diagram.point(track, sample).unwrap();
        let row: Vec<f64> = point
            .coefficients
            .unwrap()
            .iter()
            .map(|&c| f64::from(c))
            .collect();
        let points: Vec<[f32; 3]> = (irc.orbital_frame(point.path_index).unwrap())
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect();
        let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
        let field = orbital::OrbitalField::new(point.basis.unwrap(), &row, &centres).unwrap();
        let key = format!("{}claisen-homo-{sample}", draw::PATH_ORBITAL);
        if draw::path_registered(&key).is_none() {
            let meshes = orbital::orbital_meshes(&field, &points, DEFAULT_ISO).unwrap();
            draw::register_path(key.clone(), Arc::new(meshes));
        }
        Figure {
            orbital: OrbitalRef {
                result: key,
                spin: Spin::Alpha,
                index: 0,
                localized: false,
            },
            iso: DEFAULT_ISO,
            look: Look::default(),
            snapshot: None,
        }
    };
    let coordinate = irc.orbital_coordinates()[frame];
    let sample = path_animation::nearest_sample(&diagram, coordinate, |_| true).unwrap();
    let animation = PathAnimation {
        link: OrbitalPathLink {
            result: String::new(),
            attachment: 0,
        },
        path: PathFrames {
            numbers: vec![],
            charge: 0,
            multiplicity: 1,
            positions: Arc::from([]),
            samples: vec![],
        },
        source: String::new(),
        ts: irc.ts_index,
        ends: irc.reached,
        reach,
        still: StillFrame::Ts,
        still_geometry: geometries[irc.ts_index].clone(),
        rotation: [1., 0., 0., 0.],
        style: Default::default(),
        orbital: None,
        orbital_label: String::new(),
        surface: Some(figure(saddle)),
        panels: vec![],
        include_structure: false,
        show_labels: true,
        card: false,
        turn: false,
        still_only: false,
        repaired: false,
    };
    let g = Graphic::path_animation(0, Point::default(), SIDE, SIDE, animation.clone());
    let source = Document {
        canvas_theme: theme,
        ..Document::default()
    };
    let (ink, _) = path_animation::frame_view(
        kept,
        &g,
        &animation,
        &geometries[frame],
        rotation,
        Some(&figure(sample)),
        false,
        &source,
    )
    .unwrap();
    let (lo, hi) = g.frame_box();
    let svg = scene::svg_part_on(&ink, lo, hi, theme, Some(theme.background()));
    scene::inline_ids(&svg, Some("p"))
}

/// The scene's frame `frame` once its nearest sample is built, at
/// `rotation` as given (the scene normalizes it).
fn scene_path_frame(scene: &mut Scene, frame: usize, rotation: [f32; 4], theme: Theme) -> String {
    let view = View {
        frame: Some(FrameRef::Index(frame)),
        rotation: Some(rotation),
        theme,
        id_prefix: Some("p".into()),
        ..View::default()
    };
    scene.render(&view).unwrap();
    scene.build_next(30, 30);
    scene.render(&view).unwrap()
}

#[test]
fn a_path_frame_is_the_desktops_placed_animation_frame() {
    let doc = fixture("claisen-path.rsk");
    let mut scene = Scene::open(&doc, None).unwrap();
    scene.show(&[shown(name("HOMO"))]).unwrap();
    let given = PARITY_ROTATIONS[1];
    let norm = given.iter().map(|v| v * v).sum::<f32>().sqrt();
    let rotation = given.map(|v| v / norm);
    let mut kept = Scratch::default();
    for frame in [30, 60] {
        let headless = scene_path_frame(&mut scene, frame, given, Theme::Light);
        let desktop = desktop_path_frame(&mut kept, &doc, frame, rotation, CanvasTheme::Light);
        assert_eq!(headless, desktop);
        assert_eq!(families(&headless), [true, true, false, false]);
    }
}

#[test]
fn bad_requests_are_invalid_and_missing_rows_fail() {
    let mut scene = open("butadiene.rsk");
    fn invalid<T>(result: Result<T, Problem>) -> bool {
        matches!(result, Err(Problem::Invalid(_)))
    }
    assert!(invalid(scene.show(&[Shown {
        iso: 0.3,
        ..shown(name("HOMO"))
    }])));
    assert!(invalid(scene.show(&[shown(name("HOMO+1"))])));
    assert!(invalid(scene.show(&[shown(Pick::Localized { ibo: 0 })])));
    assert!(invalid(scene.show(&[Shown {
        colors: Some(["red".into(), "#000".into()]),
        ..shown(name("HOMO"))
    }])));
    assert!(invalid(scene.render(&View {
        rotation: Some([0.; 4]),
        ..View::default()
    })));
    assert!(matches!(
        scene.show(&[shown(name("HOMO-1"))]),
        Err(Problem::Failed(_))
    ));
}

/// The IDs an SVG defines, and those its references point at.
fn ids(
    svg: &str,
) -> (
    std::collections::HashSet<&str>,
    std::collections::HashSet<&str>,
) {
    let after = |marker: &'static str, end: char| {
        svg.split(marker)
            .skip(1)
            .filter_map(move |rest| rest.split(end).next())
    };
    (
        after(" id=\"", '"').collect(),
        after("url(#", ')').chain(after("href=\"#", '"')).collect(),
    )
}

#[test]
fn two_pictures_on_one_page_keep_their_own_definitions() {
    let mut scene = open("butadiene.rsk");
    scene.show(&[shown(name("HOMO"))]).unwrap();
    let a = scene.render(&View::default()).unwrap();
    let b = scene
        .render(&View {
            rotation: Some([0.9, 0.3, -0.2, 0.1]),
            ..View::default()
        })
        .unwrap();
    let ((a_defined, a_used), (b_defined, b_used)) = (ids(&a), ids(&b));
    assert!(!a_used.is_empty() && !b_used.is_empty());
    assert!(a_used.is_subset(&a_defined) && b_used.is_subset(&b_defined));
    assert!(a_defined.is_disjoint(&b_defined));
}

#[test]
fn a_rejected_selection_builds_and_keeps_nothing() {
    let mut scene = open("butadiene.rsk");
    let new_iso = Shown {
        iso: 0.04,
        ..shown(name("HOMO"))
    };
    let bad_colour = Shown {
        colors: Some(["red".into(), "#000".into()]),
        ..shown(name("LUMO"))
    };
    assert!(matches!(
        scene.show(&[new_iso.clone(), bad_colour]),
        Err(Problem::Invalid(_))
    ));
    assert!(scene.built.is_empty());
    // A later orbital without coefficients keeps the earlier build too.
    assert!(matches!(
        scene.show(&[new_iso, shown(name("HOMO-1"))]),
        Err(Problem::Failed(_))
    ));
    assert!(scene.built.is_empty());
}

#[test]
fn a_light_save_with_only_a_beta_row_opens_by_default() {
    let mut doc = fixture("butadiene.rsk");
    let result = Arc::make_mut(&mut doc.science.results[0].result);
    let orbitals = result.orbitals.as_mut().unwrap();
    let mut beta = orbitals.alpha.clone();
    orbitals.alpha.rows.clear();
    orbitals.alpha.coefficients.clear();
    beta.rows.truncate(1);
    let n = beta.coefficients.len() / 2;
    beta.coefficients.truncate(n);
    orbitals.beta = Beta::Unrestricted(beta);
    let scene = Scene::open(&doc, None)
        .map_err(|p| format!("{p:?}"))
        .unwrap();
    let info = scene.info();
    assert_eq!(info.kind, "single");
    assert!(
        info.orbitals
            .iter()
            .any(|o| o.spin == Some(Spin::Beta) && o.available)
    );
}

#[test]
fn a_crowded_or_huge_frame_is_refused_before_bonding() {
    let mut frame = scene_frame(&fixture("butadiene.rsk"));
    // Sixteen atoms on one spot: 15 neighbours each, 120 bonds in all.
    frame.numbers = vec![6; 16];
    frame.positions_angstrom = vec![[0.; 3]; 16];
    assert!(matches!(bonds(&frame, true), Err(Problem::Failed(_))));
    // An opened geometry bonds by covalent radii: a carbon 1.5 Å from 13
    // others has 13 neighbours.
    frame.numbers = vec![6; 14];
    frame.positions_angstrom = (0..14)
        .map(|i| {
            let (z, turn) = (1. - 2. * i as f64 / 13., i as f64 * 2.4);
            let r = (1. - z * z).sqrt();
            [1.5 * r * turn.cos(), 1.5 * r * turn.sin(), 1.5 * z]
        })
        .collect();
    frame.positions_angstrom[13] = [0.; 3];
    assert!(matches!(bonds(&frame, false), Err(Problem::Failed(_))));
    frame.numbers = vec![1; MAX_ATOMS + 1];
    frame.positions_angstrom = (0..=MAX_ATOMS).map(|i| [i as f64 * 3., 0., 0.]).collect();
    for path in [true, false] {
        assert!(matches!(bonds(&frame, path), Err(Problem::Failed(_))));
    }
    frame.numbers.pop();
    frame.positions_angstrom.pop();
    for path in [true, false] {
        assert_eq!(bonds(&frame, path).map(|b| b.len()).ok(), Some(0));
    }
}

fn scene_frame(doc: &Document) -> Frame {
    let result = &doc.science.results[0].result;
    doc.science.frame(&result.frame).unwrap().as_ref().clone()
}

/// The desktop's own route for a placed orbital: a figure on the linked
/// model naming the stored result and level, its meshes built from the stored
/// row and registered under the figure's key, then the document's export.
/// The scene's HOMO, drawn on that same model, must match it exactly.
/// `result`'s HOMO placed on `doc`'s first model the desktop's way (a
/// figure naming the stored result and level, meshed from the stored row),
/// exported; and the same document drawn with `scene`'s HOMO mesh.
fn desktop_and_scene_homo(
    mut doc: Document,
    result: &CalcResult,
    scene: &mut Scene,
) -> [String; 2] {
    doc.models.truncate(1);
    let orbitals = result.orbitals.as_ref().unwrap();
    let homo = orbitals
        .alpha
        .occupations
        .iter()
        .rposition(|&o| o > 0.)
        .unwrap();
    doc.models[0].surface = Some(Figure {
        orbital: OrbitalRef {
            result: reshiki_model::science::result_key(result),
            spin: Spin::Alpha,
            index: homo as u32,
            localized: false,
        },
        iso: DEFAULT_ISO,
        look: Look::default(),
        snapshot: None,
    });
    let model = &doc.models[0];
    assert!(draw::figure_ready(&doc, model));
    let basis = orbitals.basis.as_ref().unwrap();
    let n: usize = basis.shells.iter().map(Shell::n_functions).sum();
    let at = orbitals.alpha.rows.binary_search(&(homo as u32)).unwrap();
    let row: Vec<f64> = orbitals.alpha.coefficients[at * n..(at + 1) * n].to_vec();
    let points = model.frame_positions();
    let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
    let field = orbital::OrbitalField::new(basis, &row, &centres).unwrap();
    let meshes = orbital::orbital_meshes(&field, &points, DEFAULT_ISO).unwrap();
    draw::register(draw::key(&doc, model).unwrap(), Arc::new(meshes));
    let desktop = scene::svg(&doc);

    scene.show(&[shown(name("HOMO"))]).unwrap();
    let mut placed = doc;
    placed.models[0].surface.as_mut().unwrap().orbital.result = draw::EXPORT_ORBITAL.into();
    let headless = draw::with_export_meshes(scene.merged(0).unwrap(), || scene::svg(&placed));
    assert!(desktop.contains("fill-rule"));
    [desktop, headless]
}

#[test]
fn the_scenes_homo_is_the_desktops_placed_homo() {
    let doc = fixture("butadiene.rsk");
    let mut scene = Scene::open(&doc, None).unwrap();
    let result = doc.science.results[0].result.clone();
    let [desktop, headless] = desktop_and_scene_homo(doc, &result, &mut scene);
    assert_eq!(headless, desktop);
    if let Ok(out) = std::env::var("RESHIKI_SCENE_PARITY") {
        let out = std::path::PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("placed-homo-desktop.svg"), &desktop).unwrap();
        std::fs::write(out.join("placed-homo-scene.svg"), &headless).unwrap();
    }
}

/// A Molden fixture's bytes: ReShiki's own beside the scene fixtures, or a
/// producer's under the repository's `tests/fixtures/qc`.
fn molden(path: &str) -> Vec<u8> {
    std::fs::read(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

const GFN2_BUTADIENE: &str = "tests/fixtures/orbital-scene/butadiene-gfn2.molden";
const ORCA_WATER: &str = "../../tests/fixtures/qc/orca/orca611_water_tzvp.molden";
const PYSCF_CH2O: &str = "../../tests/fixtures/qc/pyscf/ch2o_ccpvtz_pure.molden";
const GXTB_HCL: &str = "../../tests/fixtures/qc/axtb/HCl-cart.molden";

#[test]
fn a_molden_homo_is_the_desktops_placed_homo_of_that_file() {
    for path in [GFN2_BUTADIENE, ORCA_WATER, PYSCF_CH2O, GXTB_HCL] {
        let bytes = molden(path);
        let mut scene = Scene::open_molden(&bytes, None).unwrap();
        assert!(
            scene
                .info()
                .warnings
                .iter()
                .all(|w| !w.contains("left out")),
            "{path}"
        );
        // The desktop opens the file by drawing its geometry and attaching
        // the reader's result to that model.
        let job = qcread::read_molden(path, &bytes).unwrap().jobs.remove(0);
        let frame = job.result_step().unwrap().frame.clone();
        let result = job.result.unwrap();
        let mut doc = scene.doc.clone();
        reshiki_model::science::import(&mut doc, 0, frame, vec![], result.clone()).unwrap();
        let [desktop, headless] = desktop_and_scene_homo(doc, &result, &mut scene);
        assert_eq!(headless, desktop, "{path}");
    }
}

/// A document's bonds as pairs of atom indices.
fn bond_pairs(doc: &Document) -> std::collections::BTreeSet<(usize, usize)> {
    let at = |id| doc.atoms.iter().position(|a| a.id == id).unwrap();
    doc.bonds
        .iter()
        .map(|b| (at(b.a).min(at(b.b)), at(b.a).max(at(b.b))))
        .collect()
}

/// The bonds the desktop draws for `frame` when it opens a calculation: the
/// geometry written as XYZ and read by the structure importer.
fn desktop_bonds(frame: &Frame) -> std::collections::BTreeSet<(usize, usize)> {
    let mut xyz = format!("{}\n\n", frame.numbers.len());
    for (number, [x, y, z]) in frame.numbers.iter().zip(&frame.positions_angstrom) {
        xyz.push_str(&format!("{number} {x} {y} {z}\n"));
    }
    let (doc, _) = crate::crystal::read("xyz", &xyz).unwrap();
    assert_eq!(doc.atoms.len(), frame.numbers.len());
    bond_pairs(&doc)
}

#[test]
fn a_molden_scene_bonds_its_atoms_as_the_desktop_opens_them() {
    for path in [GFN2_BUTADIENE, ORCA_WATER, PYSCF_CH2O] {
        let bytes = molden(path);
        let scene = Scene::open_molden(&bytes, None).unwrap();
        let job = qcread::read_molden(path, &bytes).unwrap().jobs.remove(0);
        let frame = job.result_step().unwrap().frame.clone();
        let bonds = bond_pairs(&scene.doc);
        assert!(!bonds.is_empty(), "{path}");
        assert_eq!(bonds, desktop_bonds(&frame), "{path}");
    }
    // H2 at 0.90 Å is bonded on the desktop, though the reaction viewer's
    // tighter rule would leave it apart.
    let mut frame = scene_frame(&fixture("butadiene.rsk"));
    frame.numbers = vec![1, 1];
    frame.positions_angstrom = vec![[0.; 3], [0.9, 0., 0.]];
    let scene: std::collections::BTreeSet<_> = bonds(&frame, false)
        .unwrap()
        .into_iter()
        .map(|[a, b]| (a, b))
        .collect();
    assert_eq!(scene, desktop_bonds(&frame));
    assert_eq!(scene.len(), 1);
}

#[test]
fn a_molden_file_with_only_beta_levels_lists_and_draws_them_as_beta() {
    // Alpha records without energies are dropped; beta's survive alone.
    let text = String::from_utf8(molden(
        "../../tests/fixtures/qc/cclib/molden5.7_dvb_un_sp.molden",
    ))
    .unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, line)| {
            !(line.trim_start().starts_with("Ene=")
                && lines.get(i + 1).is_some_and(|next| next.contains("Alpha")))
        })
        .map(|(_, line)| *line)
        .collect();
    let mut scene = Scene::open_molden(kept.join("\n").as_bytes(), None).unwrap();
    let info = scene.info();
    assert!(!info.orbitals.is_empty());
    assert!(
        info.orbitals
            .iter()
            .all(|o| o.spin == Some(Spin::Beta) && o.available),
        "{:?}",
        info.orbitals.first()
    );
    let beta = Shown {
        spin: Some(Spin::Beta),
        ..shown(name("HOMO"))
    };
    scene.show(&[beta]).unwrap();
    scene.show(&[shown(name("LUMO"))]).unwrap();
    assert!(matches!(
        scene.show(&[Shown {
            spin: Some(Spin::Alpha),
            ..shown(name("HOMO"))
        }]),
        Err(Problem::Invalid(_))
    ));
}

#[test]
fn a_molden_file_lists_its_levels_and_draws_them() {
    let mut scene = Scene::open_molden(&molden(GFN2_BUTADIENE), None).unwrap();
    let info = scene.info();
    assert_eq!((info.result, info.kind, info.atoms), (0, "single", 10));
    let homo = info.orbitals.iter().find(|o| o.label == "HOMO").unwrap();
    assert!(homo.available && homo.energy_ev.is_some());
    scene.show(&[shown(name("LUMO"))]).unwrap();
    assert!(
        scene
            .render(&View::default())
            .unwrap()
            .contains("fill-rule")
    );
}

#[test]
fn a_molden_file_whose_shapes_are_left_out_opens_with_its_levels_and_says_why() {
    // Without orca_2mkl's title the reader keeps ORCA's energies only.
    let text = String::from_utf8(molden(ORCA_WATER)).unwrap();
    let text = text.replace("Molden file created by orca_2mkl", "Molden file from ORCA");
    let mut scene = Scene::open_molden(text.as_bytes(), None).unwrap();
    let info = scene.info();
    let why = info
        .warnings
        .iter()
        .find(|w| w.starts_with("Orbital shapes left out"))
        .unwrap()
        .clone();
    assert!(
        info.orbitals
            .iter()
            .any(|o| o.label == "HOMO" && !o.available)
    );
    match scene.show(&[shown(name("HOMO"))]) {
        Err(Problem::Failed(message)) => assert_eq!(message, why),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_that_is_not_molden_fails_and_a_missing_result_is_invalid() {
    assert!(matches!(
        Scene::open_molden(b"CCO", None),
        Err(Problem::Failed(_))
    ));
    assert!(matches!(
        Scene::open_molden(&molden(GFN2_BUTADIENE), Some(1)),
        Err(Problem::Invalid(_))
    ));
}

/// Rotations the parity evidence compares at, `[w, x, y, z]`.
pub const PARITY_ROTATIONS: [[f32; 4]; 6] = [
    [1., 0., 0., 0.],
    [0.9, 0.3, -0.2, 0.1],
    [0.5, 0.5, 0.5, 0.5],
    [0.2, -0.7, 0.3, 0.6],
    [0.7, 0., 0.7, 0.],
    [0.35, 0.92, 0.15, -0.11],
];

/// The desktop's export of each parity view, for comparing the package's
/// renders with pixel by pixel:
/// `RESHIKI_SCENE_PARITY=<dir> cargo test -p reshiki-io --release parity -- --ignored`.
/// The meshes come from the desktop's mesher call and its path-orbital
/// registry, and the SVG from its figure export, framed as the scene frames.
#[test]
#[ignore = "writes evidence files"]
fn parity_references() {
    let out = std::path::PathBuf::from(std::env::var("RESHIKI_SCENE_PARITY").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    // The Claisen HOMO at the reactant, midway, the saddle and the product.
    let claisen = fixture("claisen-path.rsk");
    for (theme, canvas) in [("light", CanvasTheme::Light), ("dark", CanvasTheme::Dark)] {
        for (name, frame) in [("r", 0), ("mid", 30), ("ts", 60), ("p", 120)] {
            for (i, rotation) in PARITY_ROTATIONS.iter().enumerate() {
                let norm = rotation.iter().map(|v| v * v).sum::<f32>().sqrt();
                let rotation = rotation.map(|v| v / norm);
                let svg =
                    desktop_path_frame(&mut Scratch::default(), &claisen, frame, rotation, canvas);
                let file = format!("claisen-homo-{name}-{theme}-{i}.svg");
                std::fs::write(out.join(file), svg).unwrap();
            }
        }
    }
    let molden_scene = |path| Scene::open_molden(&molden(path), None).unwrap();
    for (scene, orbital, tag) in [
        (open("butadiene.rsk"), name("HOMO"), "butadiene-homo"),
        (
            molden_scene(GFN2_BUTADIENE),
            name("HOMO"),
            "molden-xtb-homo",
        ),
        (molden_scene(ORCA_WATER), name("HOMO"), "molden-orca-homo"),
        (molden_scene(PYSCF_CH2O), name("HOMO"), "molden-pyscf-homo"),
    ] {
        let level = scene.level(&orbital, None).unwrap();
        let (basis, row) = scene.row(level, 0).unwrap();
        let mut doc = scene.doc.clone();
        let points = doc.models[0].frame_positions();
        let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
        let field = orbital::OrbitalField::new(basis, &row, &centres).unwrap();
        let meshes = orbital::orbital_meshes(&field, &points, DEFAULT_ISO).unwrap();
        let key = format!("{}parity-{tag}", draw::PATH_ORBITAL);
        draw::register_path(key.clone(), Arc::new(meshes));
        doc.models[0].surface = Some(Figure {
            orbital: OrbitalRef {
                result: key,
                spin: Spin::Alpha,
                index: 0,
                localized: false,
            },
            iso: DEFAULT_ISO,
            look: Look::default(),
            snapshot: None,
        });
        for (theme, canvas) in [("light", CanvasTheme::Light), ("dark", CanvasTheme::Dark)] {
            doc.canvas_theme = canvas;
            for (i, rotation) in PARITY_ROTATIONS.iter().enumerate() {
                let norm = rotation.iter().map(|v| v * v).sum::<f32>().sqrt();
                doc.models[0].rotation = rotation.map(|v| v / norm);
                let (lo, hi) = models3d::frame(&doc, &doc.models[0]).unwrap();
                let svg = scene::svg(&doc);
                let (width, height) = (hi.x - lo.x, hi.y - lo.y);
                let framed = format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {width} {height}\" width=\"{width}\" height=\"{height}\">{}",
                    lo.x,
                    lo.y,
                    svg.split_once('>').unwrap().1
                );
                std::fs::write(out.join(format!("{tag}-{theme}-{i}.svg")), framed).unwrap();
            }
        }
    }
}

/// Mesh lines: the only strokes drawn at 0.9 opacity.
fn mesh_lines(svg: &str) -> usize {
    svg.matches("stroke-opacity=\"0.9\"").count()
}

/// Surface fills painted in `[r, g, b]`.
fn filled(svg: &str, [r, g, b]: [u8; 3]) -> usize {
    svg.matches(&format!("fill=\"rgb({r},{g},{b})\" fill-rule"))
        .count()
}

/// Mesh lines, opacity and the page colour each reach the picture, and the
/// next default render is opaque again.
fn assert_looks(scene: &mut Scene) {
    let view = |json: &str| serde_json::from_str::<View>(json).unwrap();
    let opaque = scene.render(&View::default()).unwrap();
    let outline = scene
        .render(&view(r#"{"surface":{"fill":"outline"}}"#))
        .unwrap();
    let meshed = scene
        .render(&view(r#"{"surface":{"fill":"outline","mesh":true}}"#))
        .unwrap();
    assert_eq!(mesh_lines(&outline), 0);
    assert!(mesh_lines(&meshed) > 0);
    let half = scene
        .render(&view(r#"{"surface":{"opacity":50}}"#))
        .unwrap();
    assert!(half.contains("<g opacity=\"0.5\">"));
    assert!(!opaque.contains("<g opacity="));
    // An outline paints the lobes in the page colour, the render's own
    // background when it gives one.
    let paper = CanvasTheme::Light.background();
    assert!(filled(&outline, paper) > 0);
    let dark = scene
        .render(&view(
            r##"{"background":"#102030","surface":{"fill":"outline"}}"##,
        ))
        .unwrap();
    assert_eq!(filled(&dark, paper), 0);
    assert!(filled(&dark, [0x10, 0x20, 0x30]) > 0);
    assert_eq!(scene.render(&View::default()).unwrap(), opaque);
}

#[test]
fn a_surface_look_applies_to_every_shown_orbital_and_is_validated() {
    let view = |json: &str| serde_json::from_str::<View>(json);
    let mut scene = open("butadiene.rsk");
    scene
        .show(&[shown(name("HOMO")), shown(name("LUMO"))])
        .unwrap();
    let opaque = scene.render(&View::default()).unwrap();
    let given = view(r#"{"surface":{}}"#).unwrap();
    assert_eq!(given.surface, Some(Look::default()));
    assert_eq!(view(r#"{"surface":null}"#).unwrap().surface, None);
    assert_eq!(scene.render(&given).unwrap(), opaque);
    for json in [
        r#"{"surface":{"opacity":50}}"#,
        r#"{"surface":{"fill":"outline","mesh":true}}"#,
        r#"{"surface":{"fill":"none","mesh":true,"opacity":20}}"#,
    ] {
        let svg = scene.render(&view(json).unwrap()).unwrap();
        assert_eq!(root(&svg), root(&opaque), "{json}");
        assert_ne!(svg, opaque, "{json}");
    }
    assert_looks(&mut scene);
    for (json, message) in [
        (r#"{"surface":{"fill":"none"}}"#, "requires mesh"),
        (r#"{"surface":{"opacity":10}}"#, "between 20 and 100"),
        (r#"{"surface":{"fill":"glass"}}"#, "unknown variant"),
        (r#"{"surface":{"Opacity":50}}"#, "unknown field `Opacity`"),
        (r#"{"surface":["solid",true,50]}"#, "must be an object"),
        (r#"{"surface":"outline"}"#, "must be an object"),
        (r#"{"surface":{"opacity":null}}"#, "opacity must be a value"),
        (
            r#"{"surface":{"fill":"outline","mesh":null}}"#,
            "mesh must be a value",
        ),
    ] {
        let error = view(json).unwrap_err().to_string();
        assert!(error.contains(message), "{json}: {error}");
    }
}

#[test]
fn a_surface_look_draws_a_path_frame_too() {
    let mut scene = open("claisen-path.rsk");
    scene.show(&[shown(name("HOMO"))]).unwrap();
    assert_looks(&mut scene);
}

#[test]
fn an_exported_mo_level_names_the_orbital_the_scene_shows_by_its_index() {
    use reshiki_model::{
        document::Point,
        graphics::{Graphic, GraphicStyle, mo_diagram::MoDiagram},
        science::result_key,
    };
    let mut doc = fixture("butadiene.rsk");
    let mut scene = Scene::open(&doc, None).unwrap();
    let info = scene.info();
    let result = &doc.science.results[info.result].result;
    let columns = orbital_levels::columns(result.orbitals.as_ref().unwrap());
    let molecule = doc.atoms.first().map_or(0, |a| a.id);
    let mo = MoDiagram::new(molecule, result_key(result), columns);
    let (width, height) = mo.natural_size(&doc.drawing_style);
    let id = doc.next_id();
    doc.graphics.push(Graphic::mo_diagram(
        id,
        Point::new(0., 0.),
        Point::new(width, height),
        mo,
        GraphicStyle::default(),
    ));
    let svg = reshiki_model::scene::svg(&doc);
    let attr = |tag: &str, name: &str| {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_owned())
    };
    let levels: Vec<_> = svg
        .split("<g class=\"mo-level\"")
        .skip(1)
        .map(|rest| {
            let tag = rest.split('>').next().unwrap();
            let index: usize = attr(tag, "data-index").unwrap().parse().unwrap();
            (
                index,
                attr(tag, "data-label").unwrap(),
                attr(tag, "data-energy-ev").unwrap(),
            )
        })
        .collect();
    assert!(levels.iter().any(|(_, label, _)| label == "HOMO"));
    let mut drawn = 0;
    for (index, label, energy) in levels {
        // A closed shell lists its one column in index order.
        let listed = &info.orbitals[index];
        assert_eq!(listed.label, label);
        assert_eq!(format!("{:.2}", listed.energy_ev.unwrap()), energy);
        // The viewer's `orbital="<index>"` draws that orbital, where this
        // light save keeps its coefficients.
        if listed.available {
            scene.show(&[shown(Pick::Index(index))]).unwrap();
            scene.render(&View::default()).unwrap();
            drawn += 1;
        }
    }
    assert!(drawn > 0);
}

#[test]
fn an_open_shell_level_names_its_spin_and_shows_by_index_in_that_spin() {
    use reshiki_model::{
        document::Point,
        graphics::{Graphic, GraphicStyle, mo_diagram::MoDiagram},
        science::result_key,
    };
    // Butadiene's radical cation: beta lacks the HOMO's electron.
    let mut doc = fixture("butadiene.rsk");
    let result = Arc::make_mut(&mut doc.science.results[0].result);
    let orbitals = result.orbitals.as_mut().unwrap();
    for q in &mut orbitals.alpha.occupations {
        *q /= 2.;
    }
    let mut beta = orbitals.alpha.clone();
    let homo = beta.occupations.iter().rposition(|&q| q > 0.5).unwrap();
    beta.occupations[homo] = 0.;
    for e in &mut beta.energies_hartree {
        *e += 0.01;
    }
    orbitals.beta = Beta::Unrestricted(beta);
    let mut scene = Scene::open(&doc, None)
        .map_err(|p| format!("{p:?}"))
        .unwrap();
    let info = scene.info();
    let result = &doc.science.results[info.result].result;
    let columns = orbital_levels::columns(result.orbitals.as_ref().unwrap());
    let mo = MoDiagram::new(doc.atoms[0].id, result_key(result), columns);
    let (width, height) = mo.natural_size(&doc.drawing_style);
    let id = doc.next_id();
    doc.graphics.push(Graphic::mo_diagram(
        id,
        Point::new(0., 0.),
        Point::new(width, height),
        mo,
        GraphicStyle::default(),
    ));
    let svg = reshiki_model::scene::svg(&doc);
    let attr = |tag: &str, name: &str| {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_owned())
    };
    let mut drawn = [0, 0];
    for tag in svg.split("<g class=\"mo-level\"").skip(1) {
        let tag = tag.split('>').next().unwrap();
        let spin = match attr(tag, "data-spin").as_deref() {
            Some("alpha") => Spin::Alpha,
            Some("beta") => Spin::Beta,
            other => panic!("an open shell's level has spin {other:?}"),
        };
        let index: usize = attr(tag, "data-index").unwrap().parse().unwrap();
        let label = attr(tag, "data-label").unwrap();
        let listed = (info.orbitals.iter())
            .find(|o| o.spin == Some(spin) && o.label == label)
            .unwrap();
        assert_eq!(
            format!("{:.2}", listed.energy_ev.unwrap()),
            attr(tag, "data-energy-ev").unwrap()
        );
        assert_eq!(
            listed.occupation.unwrap().to_string(),
            attr(tag, "data-occupation").unwrap()
        );
        // `{orbital: index, spin}` shows the orbital the scene lists by name.
        if listed.available {
            let mut by_index = shown(Pick::Index(index));
            by_index.spin = Some(spin);
            let mut by_name = shown(listed.orbital.clone());
            by_name.spin = Some(spin);
            scene.show(&[by_index]).unwrap();
            let indexed = scene.render(&View::default()).unwrap();
            scene.show(&[by_name]).unwrap();
            assert_eq!(indexed, scene.render(&View::default()).unwrap(), "{label}");
            drawn[usize::from(spin == Spin::Beta)] += 1;
        }
    }
    assert!(drawn[0] > 0 && drawn[1] > 0, "{drawn:?}");
}

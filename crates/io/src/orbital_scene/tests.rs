use super::*;

fn open(name: &str) -> Scene {
    let path = format!(
        "{}/tests/fixtures/orbital-scene/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let doc = Document::from_native_file(&std::fs::read(path).unwrap()).unwrap();
    Scene::open(&doc, None)
        .map_err(|p| format!("{p:?}"))
        .unwrap()
}

fn shown(orbital: Pick) -> Shown {
    Shown {
        orbital,
        spin: None,
        iso: ISO,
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

#[test]
fn a_path_draws_its_transition_state_canonical_and_localized_orbitals() {
    let mut scene = open("diels-alder-ts.rsk");
    let info = scene.info();
    assert_eq!((info.kind, info.atoms), ("path", 16));
    let pi = info
        .orbitals
        .iter()
        .find(|o| o.orbital == Pick::Localized { ibo: 0 })
        .unwrap();
    assert!(pi.available);
    assert!(!pi.label.is_empty());
    assert!(
        info.orbitals
            .iter()
            .any(|o| o.orbital == name("HOMO") && o.available)
    );
    for orbital in [name("HOMO"), Pick::Localized { ibo: 0 }] {
        scene.show(&[shown(orbital)]).unwrap();
        assert_eq!(
            families(&scene.render(&View::default()).unwrap()),
            [true, true, false, false]
        );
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
    for (fixture, orbital, tag) in [
        ("butadiene.rsk", name("HOMO"), "butadiene-homo"),
        ("diels-alder-ts.rsk", Pick::Localized { ibo: 0 }, "ts-ibo0"),
    ] {
        let scene = open(fixture);
        let level = scene.level(&orbital, None).unwrap();
        let (basis, row) = scene.row(level).unwrap();
        let mut doc = scene.doc.clone();
        let points = doc.models[0].frame_positions();
        let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
        let field = orbital::OrbitalField::new(basis, &row, &centres).unwrap();
        let meshes = orbital::orbital_meshes(&field, &points, ISO).unwrap();
        let key = format!("{}parity-{tag}", draw::PATH_ORBITAL);
        draw::register_path(key.clone(), Arc::new(meshes));
        doc.models[0].surface = Some(Figure {
            orbital: OrbitalRef {
                result: key,
                spin: Spin::Alpha,
                index: 0,
            },
            iso: ISO,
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

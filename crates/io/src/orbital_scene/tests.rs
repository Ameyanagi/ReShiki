use super::*;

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
    let headless = draw::with_export_meshes(scene.merged.clone().unwrap(), || scene::svg(&placed));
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

#[test]
fn a_molden_homo_is_the_desktops_placed_homo_of_that_file() {
    for path in [GFN2_BUTADIENE, ORCA_WATER, PYSCF_CH2O] {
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
    let molden_scene = |path| Scene::open_molden(&molden(path), None).unwrap();
    for (scene, orbital, tag) in [
        (open("butadiene.rsk"), name("HOMO"), "butadiene-homo"),
        (
            open("diels-alder-ts.rsk"),
            Pick::Localized { ibo: 0 },
            "ts-ibo0",
        ),
        (
            molden_scene(GFN2_BUTADIENE),
            name("HOMO"),
            "molden-xtb-homo",
        ),
        (molden_scene(ORCA_WATER), name("HOMO"), "molden-orca-homo"),
        (molden_scene(PYSCF_CH2O), name("HOMO"), "molden-pyscf-homo"),
    ] {
        let level = scene.level(&orbital, None).unwrap();
        let (basis, row) = scene.row(level).unwrap();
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

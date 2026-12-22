use super::*;
use reshiki_qcdata::Frame;

/// Ethane-like: two carbons `stretch` Å apart, three hydrogens each.
fn geometry(stretch: f64) -> EnergyProfileGeometry {
    let mut positions = vec![[0., 0., 0.], [stretch, 0., 0.]];
    for (c, side) in [(0., -1.), (stretch, 1.)] {
        for k in 0..3 {
            let a = f64::from(k) * 2. * std::f64::consts::PI / 3.;
            positions.push([c + side * 0.36, 1.03 * a.cos(), 1.03 * a.sin()]);
        }
    }
    let bonds = std::iter::once([0, 1])
        .filter(|_| stretch < 1.8)
        .chain((2..5).map(|h| [0, h]))
        .chain((5..8).map(|h| [1, h]))
        .collect();
    EnergyProfileGeometry {
        frame: Frame {
            numbers: vec![6, 6, 1, 1, 1, 1, 1, 1],
            positions_angstrom: positions,
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        },
        bonds,
        forming: vec![],
        breaking: vec![],
    }
}

fn animation(frames: &[EnergyProfileGeometry]) -> PathAnimation {
    let path = PathFrames {
        numbers: frames[0].frame.numbers.clone(),
        charge: 0,
        multiplicity: 1,
        positions: frames
            .iter()
            .flat_map(|g| g.frame.positions_angstrom.iter().flatten())
            .map(|&v| v as f32)
            .collect(),
        samples: vec![],
    };
    PathAnimation {
        link: OrbitalPathLink {
            result: "key".into(),
            attachment: 3,
        },
        source: path.fingerprint(),
        still_geometry: EnergyProfileGeometry {
            frame: path.frame(1).unwrap(),
            ..frames[1].clone()
        },
        path,
        ts: 1,
        ends: [IrcEndpoint::Reactant, IrcEndpoint::Product],
        reach: frames
            .iter()
            .filter_map(|g| frame_reach(g, Style::default()))
            .fold(0., f32::max),
        still: StillFrame::Ts,
        rotation: [1., 0., 0., 0.],
        style: Style::default(),
        orbital: None,
        orbital_label: String::new(),
        surface: None,
        panels: vec![],
        include_structure: false,
        show_labels: true,
        card: true,
        turn: false,
        still_only: false,
        repaired: false,
    }
}

/// Every primitive, inside the object's frame clip too.
fn leaves(primitives: &[Primitive]) -> Vec<&Primitive> {
    primitives
        .iter()
        .flat_map(|p| match p {
            Primitive::Clip { primitives, .. } => leaves(primitives),
            p => vec![p],
        })
        .collect()
}

fn balls(primitives: &[Primitive]) -> Vec<(Point, f32)> {
    leaves(primitives)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Sphere { center, radius, .. } => Some((*center, *radius)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_frame_shares_one_scale_inside_the_frame() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let a = animation(&frames);
    let g = Graphic::path_animation(7, Point::new(100., 50.), 270., 210., a.clone());
    let doc = Document::default();
    let (lo, hi) = g.frame_box();
    let mut radii = vec![];
    for frame in &frames {
        let ink = frame_primitives(&g, &a, frame, a.rotation, None, false, &doc);
        let card = leaves(&ink).into_iter().find_map(|p| match p {
            Primitive::Card { lo, hi, .. } => Some((*lo, *hi)),
            _ => None,
        });
        let (card_lo, card_hi) = card.expect("soft card");
        assert!((card_lo.x - lo.x).abs() < 2. && (card_hi.y - hi.y).abs() < 2.);
        let drawn = balls(&ink);
        assert_eq!(drawn.len(), 8);
        for (c, r) in &drawn {
            assert!(c.x - r >= lo.x && c.x + r <= hi.x && c.y - r >= lo.y && c.y + r <= hi.y);
        }
        // The first atom is a carbon: its ball keeps its size in every frame.
        radii.push(drawn.iter().map(|(_, r)| *r).fold(0., f32::max));
    }
    assert!(
        radii.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-3),
        "{radii:?}"
    );
}

#[test]
fn the_scene_draws_the_still_frame_unless_playback_hides_it() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let mut a = animation(&frames);
    a.card = false;
    let g = Graphic::path_animation(7, Point::new(0., 0.), 270., 210., a);
    let doc = Document {
        graphics: vec![g.clone()],
        ..Document::default()
    };
    assert!(doc.validate().is_ok());
    assert_eq!(balls(&crate::scene::primitives(&doc)).len(), 8);
    // Hidden, the object leaves only its live slot, which paints nothing.
    let hidden = still_primitives(&g, &doc, true);
    assert!(matches!(hidden.as_slice(), [slot] if is_live_slot(slot, &g)));
    assert!(
        !leaves(&crate::scene::primitives(&doc))
            .iter()
            .any(|p| matches!(p, Primitive::Card { .. }))
    );
    assert_eq!(doc.file_version(), crate::document::PATH_ANIMATIONS);
    let json = doc.file_json().unwrap();
    let reopened = Document::from_native_file(&json).unwrap();
    assert_eq!(reopened.graphics, doc.graphics);
    // The frames travel as packed f32, not as a JSON number per coordinate.
    let packed = reopened.graphics[0].path_animation.as_deref().unwrap();
    assert_eq!(packed.path.frame(2).unwrap().positions_angstrom[1][0], 3.0);
}

#[test]
fn the_claisen_path_keeps_its_frames_in_about_nine_kilobytes() {
    // 41 frames of 14 atoms: 6888 bytes of f32, 9184 in base64.
    let path = PathFrames {
        numbers: [6, 6, 8, 6, 6, 6].into_iter().chain([1; 8]).collect(),
        charge: 0,
        multiplicity: 1,
        positions: (0..41 * 14 * 3).map(|i| i as f32 * 0.01).collect(),
        samples: vec![],
    };
    let json = serde_json::to_string(&path).unwrap();
    assert!((9_000..9_500).contains(&json.len()), "{}", json.len());
    assert_eq!(serde_json::from_str::<PathFrames>(&json).unwrap(), path);

    use reshiki_qcdata::compact::worker;
    let worker::Save::Pending(request) = worker::prepare(&path).unwrap() else {
        panic!("Animation positions should be encoded off the page");
    };
    assert!(worker::finish(&request).unwrap() == serde_json::to_vec_pretty(&path).unwrap());
    let reply = worker::opened(&path).unwrap();
    assert_eq!(worker::restore::<PathFrames>(reply).unwrap(), path);
}

#[test]
fn still_frames_name_the_ends_and_reject_bad_data() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let mut a = animation(&frames);
    assert_eq!(
        [a.index(StillFrame::Reactant), a.index(StillFrame::Product)],
        [Some(0), Some(2)]
    );
    a.ends = [IrcEndpoint::Product, IrcEndpoint::Reactant];
    assert_eq!(
        [a.index(StillFrame::Reactant), a.index(StillFrame::Product)],
        [Some(2), Some(0)]
    );
    assert_eq!(a.frame_name(1), "TS‡");
    assert_eq!(a.frame_name(2), "R");
    // A partial path: its unclassified end is "End", with no Product still.
    a.ends = [IrcEndpoint::Reactant, IrcEndpoint::Other];
    assert_eq!(a.frame_name(2), "End");
    assert_eq!(a.named_stills(), [StillFrame::Ts, StillFrame::Reactant]);
    assert_eq!(a.index(StillFrame::Product), None);
    assert!(a.validate().is_ok());
    assert!(
        PathAnimation {
            still: StillFrame::Product,
            ..a.clone()
        }
        .validate()
        .is_err()
    );
    for broken in [
        PathAnimation { ts: 3, ..a.clone() },
        PathAnimation {
            still: StillFrame::Frame(9),
            ..a.clone()
        },
        PathAnimation {
            reach: f32::NAN,
            ..a.clone()
        },
        PathAnimation {
            rotation: [2., 0., 0., 0.],
            ..a.clone()
        },
        PathAnimation {
            path: PathFrames {
                positions: vec![0.; 7].into(),
                ..a.path.clone()
            },
            ..a.clone()
        },
    ] {
        assert!(broken.validate().is_err());
    }
}

#[test]
fn a_copy_edited_apart_from_its_frames_does_not_validate() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let a = animation(&frames);
    assert!(a.validate().is_ok());
    // The still frame moved apart from the kept frame it names.
    let mut still = a.clone();
    still.still_geometry = frames[2].clone();
    assert_eq!(
        still.validate().unwrap_err(),
        "The path animation's still frame does not match its saved frames"
    );
    // The kept frames changed after they were placed.
    let mut kept = a.clone();
    let mut positions = kept.path.positions.to_vec();
    positions[3] += 1.;
    kept.path.positions = positions.into();
    kept.still = StillFrame::Reactant;
    kept.still_geometry.frame = kept.path.frame(0).unwrap();
    assert_eq!(
        kept.validate().unwrap_err(),
        "The path animation's frames do not match their record"
    );
}

#[test]
fn long_paths_are_dropped_before_decoding_and_counted_for_undo() {
    let too_long = format!(
        r#"{{"numbers":[1],"charge":0,"multiplicity":2,"positions":"{}"}}"#,
        "A".repeat((PathFrames::MAX_VALUES + 4) * 4 / 3 * 4)
    );
    let read = serde_json::from_str::<PathFrames>(&too_long).unwrap();
    assert!(read.positions.is_empty(), "nothing decoded");
    // The undo budget sees the kept frames.
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let short = animation(&frames);
    let mut long = short.clone();
    long.path.positions = short.path.positions.repeat(300).into();
    let size = |a: PathAnimation| {
        crate::document::frame_bytes(&Document {
            graphics: vec![Graphic::path_animation(1, Point::default(), 90., 70., a)],
            ..Document::default()
        })
    };
    let added = long.path.positions.len() * 4 - short.path.positions.len() * 4;
    assert!(size(long) - size(short) >= added);
}

/// A saved drawing holding one animation, with `damage` applied to its JSON.
fn reopened(damage: impl FnOnce(&mut serde_json::Value)) -> Result<Document, String> {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let doc = Document {
        graphics: vec![Graphic::path_animation(
            7,
            Point::default(),
            270.,
            210.,
            animation(&frames),
        )],
        ..Document::default()
    };
    let mut json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    damage(&mut json["graphics"][0]["path_animation"]);
    Document::from_native_file(&serde_json::to_vec(&json).unwrap())
}

#[test]
fn damaged_frames_open_as_a_still_picture_with_one_warning() {
    let intact = reopened(|_| {}).unwrap();
    assert_eq!(repaired_warning(&intact), None);
    let still = intact.graphics[0]
        .path_animation
        .as_deref()
        .unwrap()
        .still_geometry
        .clone();
    type Damage = Box<dyn FnOnce(&mut serde_json::Value)>;
    let cases: [Damage; 5] = [
        // The still frame moved apart from its kept frame.
        Box::new(|a| {
            let x = a["still_geometry"]["frame"]["positions_angstrom"][0][0]
                .as_f64()
                .unwrap();
            a["still_geometry"]["frame"]["positions_angstrom"][0][0] = (x + 0.5).into();
        }),
        // The kept frames are not the ones placed.
        Box::new(|a| a["source"] = "0".repeat(32).into()),
        // Far more frames than a drawing keeps, as in a crafted file.
        Box::new(|a| {
            a["path"]["positions"] = "A".repeat((PathFrames::MAX_VALUES + 4) * 4 / 3 * 4).into();
        }),
        // Not base64.
        Box::new(|a| a["path"]["positions"] = "not*base64!".into()),
        // Five bytes: one whole f32 and a partial one.
        Box::new(|a| a["path"]["positions"] = "AAAAAAA=".into()),
    ];
    for damage in cases {
        let doc = reopened(damage).expect("the drawing opens");
        let a = doc.graphics[0].path_animation.as_deref().unwrap();
        assert!(a.still_only && a.repaired && a.path.is_empty());
        assert_eq!(a.still_geometry.frame.numbers, still.frame.numbers);
        assert_eq!(
            repaired_warning(&doc).as_deref(),
            Some("1 reaction animation had damaged frames and was kept as a still picture")
        );
        // It still draws its still frame, and saves and reopens as a picture.
        assert_eq!(balls(&crate::scene::primitives(&doc)).len(), 8);
        let again = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        let kept = again.graphics[0].path_animation.as_deref().unwrap();
        assert!(kept.still_only && !kept.repaired);
        assert_eq!(repaired_warning(&again), None);
    }
}

#[test]
fn a_draft_without_its_fingerprint_opens_and_trusts_its_frames() {
    let doc = reopened(|a| {
        a.as_object_mut().unwrap().remove("source");
    })
    .expect("the drawing opens");
    let a = doc.graphics[0].path_animation.as_deref().unwrap();
    assert!(!a.still_only && !a.path.is_empty());
    assert_eq!(a.source, a.path.fingerprint());
    assert_eq!(repaired_warning(&doc), None);
}

#[test]
fn a_saved_still_picture_never_carries_an_orbital() {
    use crate::models3d::surface::{Figure, OrbitalRef};
    // As the c0b34ce2b draft saved it: still-only, with its orbital kept.
    let doc = reopened(|a| {
        a["still_only"] = true.into();
        a["path"]["positions"] = "".into();
        a["orbital"] = serde_json::json!({"canonical": 5});
        let surface = Figure {
            orbital: OrbitalRef {
                result: "path:0123456789abcdef".into(),
                spin: reshiki_qcdata::Spin::Alpha,
                index: 0,
                localized: false,
            },
            iso: 0.05,
            look: Default::default(),
            snapshot: None,
        };
        a["surface"] = serde_json::to_value(surface).unwrap();
    })
    .expect("the drawing opens");
    let g = &doc.graphics[0];
    let a = g.path_animation.as_deref().unwrap();
    assert!(a.still_only);
    assert_eq!((a.orbital, a.surface.as_ref()), (None, None));
    assert_eq!(repaired_warning(&doc), None, "it was a picture already");
    // Even handed a surface, a still picture draws none.
    let mut carried = a.clone();
    carried.surface = Some(Figure {
        orbital: OrbitalRef {
            result: "path:0123456789abcdef".into(),
            spin: reshiki_qcdata::Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso: 0.05,
        look: Default::default(),
        snapshot: None,
    });
    let mut drawn = g.clone();
    drawn.path_animation = Some(Box::new(carried));
    let ink = still_primitives(&drawn, &doc, false);
    assert!(!ink.is_empty());
    assert!(
        !leaves(&ink)
            .iter()
            .any(|p| matches!(p, Primitive::Surface { .. })),
        "no orbital surface"
    );
}

/// A registered path orbital: an octahedron `half` Å out from `center`,
/// wider than the molecule.
fn big_orbital(center: [f32; 3], half: f32) -> Figure {
    use crate::models3d::surface::{OrbitalRef, draw, mesh::Mesh};
    let [x, y, z] = center;
    let positions = vec![
        [x + half, y, z],
        [x - half, y, z],
        [x, y + half, z],
        [x, y - half, z],
        [x, y, z + half],
        [x, y, z - half],
    ];
    let normals = positions
        .iter()
        .map(|[a, b, c]| [(a - x) / half, (b - y) / half, (c - z) / half])
        .collect();
    let triangles = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    let mesh = Mesh {
        positions,
        normals,
        triangles,
        positive: vec![true, false, true, false, true, false],
        orbital: vec![],
        esp: None,
        truncated: false,
    };
    let key = format!("path:big-test-orbital-{half}");
    draw::register_path(key.clone(), std::sync::Arc::new([mesh.clone(), mesh]));
    Figure {
        orbital: OrbitalRef {
            result: key,
            spin: reshiki_qcdata::Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso: 0.05,
        look: Default::default(),
        snapshot: None,
    }
}

#[test]
fn space_filling_and_an_orbital_stay_inside_the_frame() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    // The reach was fitted to the ball-and-stick frames at placement.
    let mut a = animation(&frames);
    a.style = Style::SpaceFilling;
    a.surface = Some(big_orbital([0.77, 0., 0.], 4.5));
    let g = Graphic::path_animation(7, Point::new(100., 50.), 270., 210., a.clone());
    let (lo, hi) = g.frame_box();
    let doc = Document {
        graphics: vec![g.clone()],
        ..Document::default()
    };
    let inside = |ink: &[Primitive]| {
        let drawn: Vec<Primitive> = leaves(ink)
            .into_iter()
            .filter(|p| !matches!(p, Primitive::Card { .. }))
            .cloned()
            .collect();
        assert!(
            drawn.iter().any(|p| matches!(p, Primitive::Surface { .. })),
            "the orbital is drawn"
        );
        let (a, b) = crate::scene::bounds(&drawn);
        assert!(
            a.x >= lo.x - 0.5 && a.y >= lo.y - 0.5 && b.x <= hi.x + 0.5 && b.y <= hi.y + 0.5,
            "ink {a:?}–{b:?} leaves the frame {lo:?}–{hi:?}"
        );
    };
    // Each playing frame on the canvas, with the still frame's orbital.
    for frame in &frames {
        inside(&frame_primitives(
            &g,
            &a,
            frame,
            a.rotation,
            a.surface.as_ref(),
            false,
            &doc,
        ));
    }
    // The still frame the scene, print and export draw.
    inside(&still_primitives(&g, &doc, false));
}

#[test]
fn a_rotated_animation_keeps_its_whole_picture() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let a = animation(&frames);
    let mut g = Graphic::path_animation(7, Point::new(100., 50.), 270., 210., a.clone());
    // Turned 45° about its centre.
    let (sin, cos) = std::f32::consts::FRAC_PI_4.sin_cos();
    let turn = |p: Point| Point::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
    let center = g.origin.offset(
        (g.axis_x.x + g.axis_y.x) / 2.,
        (g.axis_x.y + g.axis_y.y) / 2.,
    );
    g.axis_x = turn(g.axis_x);
    g.axis_y = turn(g.axis_y);
    g.origin = center.offset(
        -(g.axis_x.x + g.axis_y.x) / 2.,
        -(g.axis_x.y + g.axis_y.y) / 2.,
    );
    let doc = Document {
        graphics: vec![g.clone()],
        ..Document::default()
    };
    // The ink is drawn upright in the box the rotated frame covers, which
    // is also the picture CDXML and CDX export: nothing of it is cut.
    let (lo, hi) = g.frame_box();
    for ink in [
        frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc),
        still_primitives(&g, &doc, false),
    ] {
        assert!(
            !ink.iter().any(|p| matches!(p, Primitive::Clip { .. })),
            "nothing clips the picture"
        );
        let card = ink
            .iter()
            .find_map(|p| match p {
                Primitive::Card { lo, hi, .. } => Some((*lo, *hi)),
                _ => None,
            })
            .expect("soft card");
        let mut points = vec![card.0, card.1];
        for (c, r) in balls(&ink) {
            points.extend([c.offset(-r, -r), c.offset(r, r)]);
        }
        for p in points {
            assert!(
                p.x >= lo.x - 0.5 && p.y >= lo.y - 0.5 && p.x <= hi.x + 0.5 && p.y <= hi.y + 0.5,
                "{p:?} is outside the picture {lo:?}–{hi:?}"
            );
        }
    }
}

#[test]
fn only_the_stored_orbital_grows_the_scale() {
    let frames = [geometry(1.54), geometry(2.2), geometry(3.0)];
    let mut a = animation(&frames);
    let g = Graphic::path_animation(7, Point::new(100., 50.), 270., 210., a.clone());
    let doc = Document::default();
    // The scale every frame draws at: the carbon ball's radius.
    let carbon = |a: &PathAnimation, frame: usize, surface: Option<&Figure>| {
        let ink = frame_primitives(&g, a, &frames[frame], a.rotation, surface, false, &doc);
        balls(&ink).iter().map(|(_, r)| *r).fold(0., f32::max)
    };
    // Each playing frame hands in its own orbital, of its own size.
    let playing: Vec<_> = (0..frames.len())
        .map(|k| big_orbital([0.77, 0., 0.], 3. + k as f32))
        .collect();
    // No stored orbital: growth 1, however large the orbital handed in.
    let plain = carbon(&a, 1, None);
    for (k, surface) in playing.iter().enumerate() {
        assert!((carbon(&a, k, Some(surface)) - plain).abs() < 1e-4);
    }
    // A stored still orbital sets one scale for every frame.
    a.surface = Some(big_orbital([0.77, 0., 0.], 4.5));
    let still = carbon(&a, 1, a.surface.as_ref());
    assert!(still < plain, "the stored orbital grows the reach");
    for (k, surface) in playing.iter().enumerate() {
        assert!((carbon(&a, k, Some(surface)) - still).abs() < 1e-4);
    }
}

/// A kept scratch draws every frame, turned or not and in another style,
/// exactly as a fresh one does. While the atoms and bonds stay the same it
/// only moves the atoms of the drawing it made; a frame with other bonds
/// makes a new one.
#[test]
fn a_kept_scratch_draws_as_a_fresh_one_and_keeps_its_topology() {
    // The first two share their bonds; the third has lost the C–C bond.
    let frames = [geometry(1.54), geometry(1.7), geometry(2.2)];
    let base = animation(&frames);
    let doc = Document::default();
    let mut kept = Scratch::default();
    let made = |kept: &Scratch| kept.made.as_ref().map(|made| made.doc.atoms.as_ptr());
    let mut first = None;
    for (k, frame) in frames.iter().enumerate() {
        for style in [Style::BallStick, Style::SpaceFilling] {
            for turn in [0., 40.] {
                let a = PathAnimation {
                    style,
                    ..base.clone()
                };
                let g = Graphic::path_animation(7, Point::new(100., 50.), 270., 210., a.clone());
                let rotation = models3d::turn(a.rotation, turn, 10., false);
                let fresh = frame_primitives(&g, &a, frame, rotation, None, false, &doc);
                let (ink, _) =
                    frame_view(&mut kept, &g, &a, frame, rotation, None, false, &doc).unwrap();
                assert_eq!(
                    format!("{ink:?}"),
                    format!("{fresh:?}"),
                    "frame {k}, {style:?}, turned {turn}"
                );
                let now = made(&kept);
                match k {
                    0 | 1 => {
                        assert_eq!(*first.get_or_insert(now), now, "frame {k} moves the atoms")
                    }
                    _ => assert_ne!(first, Some(now), "other bonds make a new drawing"),
                }
            }
        }
    }
}

#[test]
fn a_frame_shows_the_nearest_usable_sample_and_samples_build_outward() {
    let frames: Vec<_> = [-2., -0.5, 0., 0.5, 2.]
        .iter()
        .enumerate()
        .map(|(i, x)| serde_json::json!({"path_index": i, "coordinate": x, "channels": []}))
        .collect();
    let diagram: WalshDiagram =
        serde_json::from_value(serde_json::json!({ "frames": frames })).unwrap();
    assert_eq!(nearest_sample(&diagram, 0.2, |_| true), Some(2));
    // Equally near: the first wins.
    assert_eq!(nearest_sample(&diagram, 0.25, |_| true), Some(2));
    assert_eq!(nearest_sample(&diagram, 0.2, |k| k != 2), Some(3));
    assert_eq!(nearest_sample(&diagram, 0.2, |_| false), None);
    // The shown sample, both ends and the saddle, then outward.
    assert_eq!(build_order(5, 2, 1), [1, 0, 2, 4, 3]);
    assert_eq!(build_order(1, 0, 0), [0]);
    assert!(build_order(0, 0, 0).is_empty());
}

#[test]
fn multi_orbital_path_animation_renders_synced_cells_and_label_toggle() {
    let frames = [geometry(1.5), geometry(1.8), geometry(2.2)];
    let mut a = animation(&frames);
    let doc = Document::default();
    let g = Graphic::path_animation(1, Point::new(200., 160.), 540., 260., a.clone());

    // Structure-only draws no label text.
    let plain = frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc);
    assert!(!plain.iter().any(|p| matches!(p, Primitive::Text { .. })));

    // Single orbital respects show_labels.
    a.orbital = Some(PathOrbital::Canonical(0));
    a.orbital_label = "HOMO".into();
    a.show_labels = true;
    let single_labeled = frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc);
    let labels: Vec<&str> = single_labeled
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["HOMO"]);

    a.show_labels = false;
    let single_unlabeled = frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc);
    assert!(
        !single_unlabeled
            .iter()
            .any(|p| matches!(p, Primitive::Text { .. }))
    );

    // Synced multi-orbital grid with optional Structure cell and label toggle.
    a.orbital = None;
    a.orbital_label.clear();
    a.panels = vec![
        PathOrbitalPanel {
            orbital: PathOrbital::Canonical(0),
            label: "HOMO".into(),
            surface: None,
        },
        PathOrbitalPanel {
            orbital: PathOrbital::Canonical(1),
            label: "LUMO".into(),
            surface: None,
        },
    ];
    a.include_structure = true;
    a.show_labels = true;
    assert!(a.is_multi_orbital());
    assert_eq!(a.cell_count(), 3);
    assert_eq!(
        a.all_orbitals(),
        vec![PathOrbital::Canonical(0), PathOrbital::Canonical(1)]
    );

    let multi = frame_primitives_multi(&g, &a, &frames[1], a.rotation, &[], false, &doc);
    let multi_labels: Vec<&str> = multi
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(multi_labels, ["Structure", "HOMO", "LUMO"]);
    // Only one outer card backs the entire synced grid.
    assert_eq!(
        multi
            .iter()
            .filter(|p| matches!(p, Primitive::Card { .. }))
            .count(),
        1
    );

    // Turning off include_structure drops the Structure cell.
    a.include_structure = false;
    assert_eq!(a.cell_count(), 2);
    let no_struct = frame_primitives_multi(&g, &a, &frames[1], a.rotation, &[], false, &doc);
    let no_struct_labels: Vec<&str> = no_struct
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(no_struct_labels, ["HOMO", "LUMO"]);

    // Turning off show_labels removes all captions while keeping every 3D cell.
    a.show_labels = false;
    let hidden = frame_primitives_multi(&g, &a, &frames[1], a.rotation, &[], false, &doc);
    assert!(!hidden.iter().any(|p| matches!(p, Primitive::Text { .. })));

    // Serde round-trip preserves new fields and rejects > MAX_PANELS.
    let json = serde_json::to_string(&a).unwrap();
    let back: PathAnimation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, a);
    assert!(back.validate().is_ok());

    a.panels = (0..=PathAnimation::MAX_PANELS)
        .map(|i| PathOrbitalPanel {
            orbital: PathOrbital::Canonical(i),
            label: format!("MO {i}"),
            surface: None,
        })
        .collect();
    assert!(a.validate().is_err());
}

#[test]
fn path_animation_labels_stay_readable_in_dark_mode_and_follow_custom_color() {
    use crate::canvas_theme::CanvasTheme;
    use crate::palette::Color;

    let frames = [geometry(1.5), geometry(1.8), geometry(2.2)];
    let mut a = animation(&frames);
    a.orbital = Some(PathOrbital::Canonical(0));
    a.orbital_label = "HOMO".into();
    a.show_labels = true;
    let mut g = Graphic::path_animation(1, Point::new(200., 160.), 540., 260., a.clone());
    let mut doc = Document {
        canvas_theme: CanvasTheme::Dark,
        ..Document::default()
    };

    // Default Ink emits canonical [24; 3], which Dark mode converts once to [231; 3].
    let drawn = frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc);
    let colors: Vec<[u8; 3]> = drawn
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { color, .. } => Some(doc.canvas_theme.color(*color)),
            _ => None,
        })
        .collect();
    assert_eq!(colors, vec![[231, 231, 231]]);

    // Custom stroke color displays identically on Dark canvas (no double-flip).
    g.style.stroke = Color::Custom([255, 210, 70]);
    doc.graphics.push(g.clone());
    let colored = frame_primitives(&g, &a, &frames[1], a.rotation, None, false, &doc);
    let custom_colors: Vec<[u8; 3]> = colored
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { color, .. } => Some(doc.canvas_theme.color(*color)),
            _ => None,
        })
        .collect();
    assert_eq!(custom_colors, vec![[255, 210, 70]]);
}

use super::*;
use crate::app::gif_export::{Motion, PlaybackMode};
use models3d::{Cell, ForceField, Hydrogen, Model3d, Placed, Style};

fn source() -> Source {
    let mut doc = Document::default();
    let cl = doc.add_atom("Cl", Point::new(-500., 20.));
    let mut other = Model3d::new(
        &doc,
        vec![Placed {
            id: cl,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::Mmff94s,
    );
    other.display = Display::ThreeD;
    doc.models.push(other);
    let c1 = doc.add_atom("C", Point::new(100., 55.));
    let c2 = doc.add_atom("C", Point::new(142., 35.));
    let o = doc.add_atom("O", Point::new(184., 55.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    let mut model = Model3d::new(
        &doc,
        vec![
            Placed {
                id: c1,
                xyz: [-1.2, -0.2, 0.1],
            },
            Placed {
                id: c2,
                xyz: [0.1, 0.5, -0.1],
            },
            Placed {
                id: o,
                xyz: [1.2, -0.3, 0.2],
            },
        ],
        vec![Hydrogen {
            parent: o,
            xyz: [1.9, 0.3, 0.1],
        }],
        ForceField::Mmff94s,
    );
    model.display = Display::Both;
    model.offset = Point::new(600., -50.);
    model.rotation = models3d::turn([1., 0., 0., 0.], 35., -24., false);
    doc.models.push(model);
    models3d::require_version(&mut doc);
    Source {
        name: "ethanol".into(),
        subject: "Ethanol".into(),
        doc,
        model: 1,
        motion: Motion::Model,
        mode: PlaybackMode::Loop,
        speed: 1.,
        zoom: 1.,
    }
}

fn options(movement: Movement, looped: bool) -> Options {
    Options {
        model: Settings {
            movement,
            seconds: 1,
            looped,
        },
        size: 96,
        fps: 8,
        background: Background::Transparent,
        ..Default::default()
    }
}

fn assert_framed(rgba: &[u8]) {
    assert_eq!(rgba.len(), 96 * 96 * 4);
    // Thin wireframe strokes can be narrower than a single preview pixel.
    assert!(rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count() > 10);
    for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
        if matches!(i % 96, 0 | 95) || matches!(i / 96, 0 | 95) {
            assert_eq!(p[3], 0, "clipped at pixel {i}");
        }
    }
}

#[test]
fn one_camera_and_model_survive_seeking_and_the_source_stays_intact() {
    let source = source();
    let before = source.doc.file_json().unwrap();
    let options = options(Movement::Turntable, true);
    let mut renderer = Renderer::new(&source, options).unwrap();
    assert_eq!(renderer.doc.models.len(), 1);
    assert_eq!(renderer.doc.atoms.len(), 3);
    assert_eq!(renderer.doc.bonds.len(), 2);
    let first = renderer.frame(0).unwrap();
    assert_eq!(
        renderer.doc.models[0].rotation,
        source.doc.models[1].rotation
    );
    let quarter = renderer.frame(2).unwrap();
    assert_ne!(first, quarter);
    assert_eq!(
        renderer.doc.models[0].rotation,
        models3d::turn(renderer.rotation, TAU * 25., 0., false)
    );
    assert_ne!(first, renderer.frame(7).unwrap());
    assert_eq!(quarter, renderer.frame(2).unwrap());
    assert_eq!(first, renderer.frame(0).unwrap());
    assert_eq!(before, source.doc.file_json().unwrap());
}

#[test]
fn rock_reaches_both_thirty_degree_extremes_and_single_turn_returns_home() {
    let source = source();
    let mut rock = Renderer::new(&source, options(Movement::Rock, true)).unwrap();
    for (index, angle) in [(2, FRAC_PI_6), (6, -FRAC_PI_6)] {
        assert_framed(&rock.frame(index).unwrap());
        assert_eq!(
            rock.doc.models[0].rotation,
            models3d::turn(rock.rotation, angle * 100., 0., false)
        );
    }
    let mut once = Renderer::new(&source, options(Movement::Turntable, false)).unwrap();
    assert_eq!(once.frame(0).unwrap(), once.frame(7).unwrap());
}

#[test]
fn morph_starts_flat_ends_in_3d_and_uses_the_same_frames_on_the_return() {
    let mut source = source();
    // A small model beside a much wider 2D drawing must stay in frame.
    source.doc.models[1].size *= 0.4;
    let mut once = Renderer::new(&source, options(Movement::Morph, false)).unwrap();
    let start = once.frame(0).unwrap();
    assert_eq!(once.doc.models[0].morph, Some(0.));
    let end = once.frame(7).unwrap();
    assert_eq!(once.doc.models[0].morph, None);
    assert_ne!(start, end);
    let looping = options(Movement::Morph, true);
    let mut renderer = Renderer::new(&source, looping).unwrap();
    let keys = sequence(looping);
    assert_eq!(keys, [0, 1, 2, 3, 4, 3, 2, 1]);
    let frames: Vec<_> = keys
        .into_iter()
        .map(|i| renderer.frame(i).unwrap())
        .collect();
    for frame in &frames {
        assert_framed(frame);
    }
    assert_eq!(frames[0], start);
    assert_eq!(frames[4], end);
    assert_eq!(frames[1], frames[7]);
    assert_eq!(
        sequence(Options::default()).len(),
        Options::default().fps * 4
    );
}

#[test]
fn wide_flat_layout_and_near_atom_stay_in_frame_at_maximum_perspective() {
    let mut source = source();
    source.doc.atoms[1].position = Point::new(-168., 20.);
    source.doc.atoms[2].position = Point::new(0., -20.);
    source.doc.atoms[3].position = Point::new(168., 20.);
    let model = &mut source.doc.models[1];
    model.size = 144.;
    model.perspective = 1.;
    model.rotation = [1., 0., 0., 0.];
    // The heavy-atom centre is the origin. The rightmost flat atom finishes
    // close to the camera, where perspective almost triples its radius.
    model.atoms[0].xyz = [-0.28, -0.22, -1.5];
    model.atoms[1].xyz = [-0.06, 0.36, 0.];
    model.atoms[2].xyz = [0.34, -0.14, 1.5];
    model.hydrogens[0].xyz = [1.12, -0.26, 0.96];

    for movement in [Movement::Morph, Movement::Turntable, Movement::Rock] {
        let mut options = options(movement, movement != Movement::Morph);
        options.model.seconds = 2;
        options.fps = 20;
        let mut renderer = Renderer::new(&source, options).unwrap();
        let half = renderer.half;
        let mut largest_radius = Vec::new();
        for index in sequence(options) {
            assert_framed(&renderer.frame(index).unwrap());
            let artwork = models3d::primitives(&renderer.doc);
            // A fully clipped atom would leave no pixels on the frame edge.
            let (lo, hi) = scene::bounds(&artwork);
            assert!(
                lo.x >= -half && lo.y >= -half && hi.x <= half && hi.y <= half,
                "{movement:?} frame {index} spans {lo:?} to {hi:?} outside ±{half}"
            );
            if movement == Movement::Morph {
                largest_radius.push(
                    artwork
                        .iter()
                        .filter_map(|p| match p {
                            scene::Primitive::Sphere { radius, .. } => Some(*radius),
                            _ => None,
                        })
                        .fold(0., f32::max),
                );
            }
        }
        if movement == Movement::Morph {
            assert!(largest_radius[0] > 0.);
            assert!(*largest_radius.last().unwrap() > 2.5 * largest_radius[0]);
        }
    }
}

#[test]
fn styles_keep_visible_pixels_and_transparency_or_white_paper() {
    let mut source = source();
    for style in [
        Style::BallStick,
        Style::Stick,
        Style::Wireframe,
        Style::SpaceFilling,
    ] {
        source.doc.models[1].style = style;
        let mut options = options(Movement::Turntable, true);
        let mut renderer = Renderer::new(&source, options).unwrap();
        for i in sequence(options) {
            assert_framed(&renderer.frame(i).unwrap());
        }
        options.background = Background::White;
        let mut white = Renderer::new(&source, options).unwrap();
        let frame = white.frame(0).unwrap();
        assert!(frame.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert_eq!(&frame[..4], &[255; 4]);
        assert!(frame.as_chunks::<4>().0.iter().any(|p| *p != [255; 4]));
    }
}

#[test]
fn crystals_reject_morphs_and_missing_models_report_an_error() {
    let mut source = source();
    source.doc.models[1].cell = Some(Cell {
        vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
        crossing: vec![],
    });
    assert!(Renderer::new(&source, options(Movement::Morph, false)).is_err());
    source.model = 2;
    assert!(Renderer::new(&source, options(Movement::Turntable, true)).is_err());
}

use super::*;
use crate::graphics::path_animation::{PathFrames, frame_reach};
use crate::graphics::{EnergyProfileGeometry, Graphic, OrbitalPathLink, PathAnimation, StillFrame};
use reshiki_qcdata::{Frame, IrcEndpoint};

/// H₂ stretching over three frames, placed in a 270 × 210 frame.
fn drawing(card: bool) -> (Document, u64) {
    let positions: Vec<f32> = [0.74_f32, 1.2, 2.0]
        .iter()
        .flat_map(|&d| [0., 0., 0., d, 0., 0.])
        .collect();
    let still = EnergyProfileGeometry {
        frame: Frame {
            numbers: vec![1, 1],
            positions_angstrom: vec![[0., 0., 0.], [f64::from(1.2_f32), 0., 0.]],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        },
        bonds: vec![[0, 1]],
        forming: vec![],
        breaking: vec![],
    };
    let path = PathFrames {
        numbers: vec![1, 1],
        charge: 0,
        multiplicity: 1,
        positions: positions.into(),
        samples: vec![],
    };
    let animation = PathAnimation {
        link: OrbitalPathLink {
            result: "key".into(),
            attachment: 1,
        },
        source: path.fingerprint(),
        path,
        ts: 1,
        ends: [IrcEndpoint::Reactant, IrcEndpoint::Product],
        reach: frame_reach(&still, Default::default()).unwrap() * 1.5,
        still: StillFrame::Ts,
        still_geometry: still,
        rotation: [1., 0., 0., 0.],
        style: Default::default(),
        orbital: None,
        orbital_label: String::new(),
        surface: None,
        panels: vec![],
        include_structure: false,
        show_labels: true,
        card,
        turn: false,
        still_only: false,
        repaired: false,
    };
    let mut doc = Document::default();
    let id = doc.next_id();
    doc.graphics.push(Graphic::path_animation(
        id,
        Point::new(0., 0.),
        270.,
        210.,
        animation,
    ));
    (doc, id)
}

fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(png).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    (info.width, info.height, pixels)
}

#[test]
fn the_still_travels_as_a_picture_of_its_whole_frame() {
    for card in [false, true] {
        let (doc, id) = drawing(card);
        let out = path_animation_pictures(&doc).unwrap();
        let g = out.graphics.iter().find(|g| g.id == id).unwrap();
        assert_eq!(g.kind, crate::graphics::GraphicKind::Picture);
        assert!(g.path_animation.is_none());
        assert_eq!(g.frame_box(), doc.graphics[0].frame_box());
        let (width, height, pixels) = decode(g.picture.as_ref().unwrap().png());
        // The frame's 270:210 aspect, uncropped.
        assert_eq!((width, height), (1600, 1244));
        // Beside the molecule, only the soft card is opaque.
        let alpha = pixels[((height / 2 * width + 20) * 4 + 3) as usize];
        assert_eq!(alpha == 0, !card, "card {card}: alpha {alpha}");
    }
    let (doc, _) = drawing(false);
    assert!(write(&doc, Default::default()).is_ok());
}

#[test]
fn a_turned_object_travels_as_the_upright_box_the_canvas_draws() {
    let (mut doc, id) = drawing(true);
    let g = &mut doc.graphics[0];
    // 270 × 210 turned a quarter turn: a 210-wide, 270-tall box.
    g.axis_x = Point::new(0., 270.);
    g.axis_y = Point::new(-210., 0.);
    let (lo, hi) = g.frame_box();
    let out = path_animation_pictures(&doc).unwrap();
    let picture = out.graphics.iter().find(|g| g.id == id).unwrap();
    assert_eq!(picture.origin, lo);
    assert_eq!(picture.axis_x, Point::new(hi.x - lo.x, 0.));
    assert_eq!(picture.axis_y, Point::new(0., hi.y - lo.y));
    let (width, height, _) = decode(picture.picture.as_ref().unwrap().png());
    assert_eq!((width, height), (1244, 1600));
}

#[test]
fn a_repaired_animation_exports_its_selected_still_with_no_path_frames() {
    let (mut doc, _) = drawing(false);
    let animation = doc.graphics[0].path_animation.as_deref_mut().unwrap();
    animation.still = StillFrame::Frame(2);
    animation.still_geometry.frame = animation.path.frame(2).unwrap();
    let mut file: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    let intact = Document::from_native_file(&serde_json::to_vec(&file).unwrap()).unwrap();
    file["graphics"][0]["path_animation"]["path"]["positions"] = "invalid*base64".into();
    let repaired = Document::from_native_file(&serde_json::to_vec(&file).unwrap()).unwrap();
    let still = repaired.graphics[0].path_animation.as_deref().unwrap();
    assert!(still.still_only && still.repaired);
    assert_eq!(
        (still.ts, still.still, still.frames()),
        (1, StillFrame::Frame(2), 0)
    );
    assert!(still.orbital.is_none() && still.surface.is_none());

    let picture = |doc: &Document| {
        let out = path_animation_pictures(doc).unwrap();
        out.graphics[0].picture.as_ref().unwrap().png().to_vec()
    };
    assert!(
        picture(&repaired) == picture(&intact),
        "CDXML picture changed after repair"
    );
    assert!(
        crate::export::drawing(&repaired, "png").unwrap()
            == crate::export::drawing(&intact, "png").unwrap(),
        "PNG export changed after repair"
    );
}

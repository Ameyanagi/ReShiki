//! Placed pieces in a drawing: saving, opening, copying and the edit guards.
use super::builtin;
use super::placed;
use crate::document::{DRAWING_ELEMENTS, Document, Point};
use crate::graphics::GraphicKind;

fn with_flask() -> Document {
    let mut doc = Document::default();
    let flask = builtin::find("reshiki/rbf-100-15").unwrap();
    let id = doc.next_id();
    let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
    doc.graphics
        .push(placed::graphic(id, flask, Point::new(200., 150.), scale));
    doc
}

#[test]
fn a_placed_piece_saves_at_version_40_with_its_definition_and_reopens_the_same() {
    let doc = with_flask();
    doc.validate().unwrap();
    let bytes = doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], DRAWING_ELEMENTS);
    assert_eq!(json["graphics"][0]["kind"], "piece");
    assert_eq!(json["piece_definitions"][0]["id"], "reshiki/rbf-100-15");
    let key = json["graphics"][0]["piece"]["definition"].as_str().unwrap();
    assert_eq!(
        key,
        placed::key(&builtin::find("reshiki/rbf-100-15").unwrap())
    );
    let back = Document::from_json(&bytes).unwrap();
    // Read any other way (recovery drafts, templates, engine replies), pieces link too.
    let raw: Document = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(raw.graphics, back.graphics);
    assert!(raw.graphics[0].piece.as_ref().unwrap().linked.is_some());
    assert_eq!(back.graphics, doc.graphics);
    assert!(back.graphics[0].piece.as_ref().unwrap().linked.is_some());
    assert_eq!(
        format!("{:?}", crate::scene::primitives(&back)),
        format!("{:?}", crate::scene::primitives(&doc))
    );
}

#[test]
fn a_drawing_without_the_definition_it_uses_does_not_open() {
    let doc = with_flask();
    let mut json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    let key = json["graphics"][0]["piece"]["definition"]
        .as_str()
        .unwrap()
        .to_owned();
    json["piece_definitions"] = serde_json::json!([]);
    let error = Document::from_json(json.to_string().as_bytes()).unwrap_err();
    assert!(
        error.starts_with(&format!("The drawing uses the equipment piece {key}"))
            && error.contains("but does not include it."),
        "{error}"
    );
    // An embedded definition is checked like a piece file.
    let mut json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    json["piece_definitions"][0]["joints"][0]["size"] = serde_json::json!("16/30");
    let error = Document::from_json(json.to_string().as_bytes()).unwrap_err();
    assert!(error.contains("not a standard taper size"), "{error}");
}

#[test]
fn the_flask_paints_glass_hatching_and_liquid_and_is_hit_inside_its_bulb() {
    use super::plan::{Ink, Pass, Weight};

    let mut doc = with_flask();
    let id = doc.graphics[0].id;
    super::solve::adjust::set(&mut doc, id, "fill", super::eval::Value::Number(0.4)).unwrap();
    let g = &doc.graphics[0];
    let plan = placed::plan(g);
    // A continuous bulb and neck need fewer paths than overlapping shapes.
    for pass in [Pass::Outline, Pass::Glass, Pass::Liquid] {
        assert!(plan.iter().any(|p| p.pass == pass), "missing {pass:?}");
    }
    assert!(plan.iter().any(|p| p.ink == Ink::Stroke(Weight::Hatch)));
    assert_eq!(crate::scene::primitives(&doc).len(), plan.len());
    let (lo, hi) = g.shape_bounds();
    // A 100 mL flask is about 58 mm across: 23 pt at 0.4 pt per mm.
    let width_pt = (hi.x - lo.x) * doc.drawing_style.points_per_world();
    assert!((22.0..27.0).contains(&width_pt), "{width_pt}");
    // Centred on the point it was placed at.
    let mid = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    assert!(mid.distance(Point::new(200., 150.)) < 0.01, "{mid:?}");
    // The bulb is low in the piece; a click inside it selects the flask.
    let bulb = Point::new(mid.x, hi.y - (hi.x - lo.x) / 2.);
    assert!(g.hit(bulb, 0.1));
    assert!(!g.hit(Point::new(hi.x + 5., hi.y + 5.), 0.1));
}

#[test]
fn new_glassware_controls_change_the_artwork_and_survive_reopening() {
    use super::eval::Value;
    for (piece, param, value) in [
        ("tlc-chamber", "lid", Value::State("off".into())),
        ("petri-dish", "lid", Value::State("off".into())),
        ("quartz-cuvette", "fill", Value::Number(0.3)),
        ("tlc-plate", "stage", Value::State("blank".into())),
        ("tlc-plate", "stage", Value::State("spotted".into())),
    ] {
        let mut doc = Document::default();
        let def = builtin::find(&format!("reshiki/{piece}")).unwrap();
        let id = doc.next_id();
        doc.graphics
            .push(placed::graphic(id, def, Point::default(), 1.));
        let initial = crate::scene::svg(&doc);
        super::solve::adjust::set(&mut doc, id, param, value).unwrap();
        let changed = crate::scene::svg(&doc);
        assert_ne!(initial, changed, "{piece}");
        let back = Document::from_json(&doc.file_json().unwrap()).unwrap();
        assert_eq!(crate::scene::svg(&back), changed, "{piece}");
    }
}

#[test]
fn copying_carries_the_definitions_and_deleting_the_last_piece_drops_them() {
    let doc = with_flask();
    let part = crate::editing::selection(&doc, &[doc.graphics[0].id]);
    let clipboard = serde_json::to_string(&part.current()).unwrap();
    let pasted = Document::from_json(clipboard.as_bytes()).unwrap();
    let mut target = Document::default();
    crate::editing::append(&mut target, &pasted, Point::new(10., 0.));
    assert_eq!(target.graphics.len(), 1);
    let written = |d: &Document| {
        serde_json::to_value(d).unwrap()["piece_definitions"]
            .as_array()
            .map_or(0, Vec::len)
    };
    assert_eq!(written(&target), 1);
    let mut emptied = doc.clone();
    emptied.delete(&[doc.graphics[0].id]);
    assert_eq!(written(&emptied), 0);
}

#[test]
fn a_piece_turns_and_scales_but_never_stretches_or_takes_point_edits() {
    let mut doc = with_flask();
    let id = doc.graphics[0].id;
    let before = doc.graphics[0].clone();
    crate::editing::transform_about(&mut doc, &[id], Point::new(0., 0.), 1.5, 30.);
    doc.validate().unwrap();
    let g = &doc.graphics[0];
    assert!(
        (g.axis_x.distance(Point::default()) / before.axis_x.distance(Point::default()) - 1.5)
            .abs()
            < 1e-4
    );
    // Stretching moves the piece with its centre and keeps its frame.
    let frame = (g.axis_x, g.axis_y);
    crate::editing::scale_axes_about(&mut doc, &[id], Point::new(0., 0.), 2., 1.);
    doc.validate().unwrap();
    assert_eq!((doc.graphics[0].axis_x, doc.graphics[0].axis_y), frame);
    let mut g = doc.graphics[0].clone();
    assert!(g.edit_point(0, Point::new(1., 1.)).is_err());
    assert_eq!(g.kind, GraphicKind::Piece);
    // Turning one way and back returns the piece to where it was.
    let before = doc.graphics[0].clone();
    let pivot = crate::editing::rotation_center(&doc, &[id]).unwrap();
    crate::editing::transform_about(&mut doc, &[id], pivot, 1., 30.);
    let pivot = crate::editing::rotation_center(&doc, &[id]).unwrap();
    crate::editing::transform_about(&mut doc, &[id], pivot, 1., -30.);
    assert!(doc.graphics[0].origin.distance(before.origin) < 1e-3);
    // A resize stops at 5 pt per mm.
    crate::editing::transform_about(&mut doc, &[id], Point::new(0., 0.), 20., 0.);
    doc.validate().unwrap();
    let g = &doc.graphics[0];
    let pt_per_mm = g.axis_x.distance(Point::default()) * doc.drawing_style.points_per_world();
    assert!(
        (pt_per_mm - placed::MAX_PT_PER_MM).abs() < 1e-3,
        "{pt_per_mm}"
    );
}

#[test]
fn a_skewed_or_unlinked_piece_is_refused() {
    let doc = with_flask();
    let mut g = doc.graphics[0].clone();
    g.axis_y.x += 0.5;
    assert!(
        g.validate()
            .unwrap_err()
            .contains("not stretched or skewed")
    );
    let mut g = doc.graphics[0].clone();
    if let Some(piece) = g.piece.as_mut() {
        piece.linked = None;
    }
    assert!(g.validate().unwrap_err().contains("is not in the drawing"));
    let mut g = doc.graphics[0].clone();
    g.piece
        .as_mut()
        .unwrap()
        .params
        .insert("fill".into(), super::eval::Value::State("full".into()));
    assert!(g.validate().is_err());
}

#[test]
fn every_built_in_piece_places_and_draws() {
    for d in builtin::catalogue() {
        let mut doc = Document::default();
        let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
        doc.graphics
            .push(placed::graphic(1, d.clone(), Point::new(0., 0.), scale));
        doc.validate().unwrap_or_else(|e| panic!("{}: {e}", d.id));
        assert!(!crate::scene::primitives(&doc).is_empty(), "{}", d.id);
    }
}

#[test]
fn rubber_keeps_its_colour_on_the_dark_canvas_while_glass_follows_the_paper() {
    let septum = builtin::find("reshiki/septum-15").unwrap();
    let mut doc = Document::default();
    let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
    doc.graphics
        .push(placed::graphic(1, septum, Point::new(0., 0.), scale));
    let dark = crate::canvas_theme::CanvasTheme::Dark;
    let fills: Vec<_> = placed::primitives(&doc.graphics[0], dark)
        .into_iter()
        .filter_map(|p| match p {
            crate::scene::Primitive::Path { style, .. } => style.fill,
            _ => None,
        })
        .collect();
    // Primitives are in light-canvas form; the dark canvas flips them back.
    let rubber = crate::palette::Color::Custom(dark.color([138, 47, 42]));
    assert!(fills.contains(&rubber), "{fills:?}");
    doc.graphics[0] = placed::graphic(
        1,
        builtin::find("reshiki/rbf-50-15").unwrap(),
        Point::new(0., 0.),
        scale,
    );
    assert!(
        placed::primitives(&doc.graphics[0], dark)
            .iter()
            .any(|p| matches!(p, crate::scene::Primitive::Path { style, .. }
                if style.fill == Some(crate::palette::Color::Custom([255; 3]))))
    );
}

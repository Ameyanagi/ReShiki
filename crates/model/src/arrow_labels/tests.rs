use super::*;
use crate::{
    arrows::{ArrowStyle, Preset},
    document::Document,
    typography::TextFormat,
};

const ARROW: u64 = 1;

#[test]
fn visual_sides_follow_the_dominant_axis_in_either_direction() {
    for (start, end, above, below) in [
        (
            Point::new(0., 0.),
            Point::new(100., 0.),
            Point::new(50., -25.),
            Point::new(50., 25.),
        ),
        (
            Point::new(0., 0.),
            Point::new(0., 100.),
            Point::new(-25., 50.),
            Point::new(25., 50.),
        ),
        (
            Point::new(0., 0.),
            Point::new(1., 100.),
            Point::new(-25., 50.),
            Point::new(25., 50.),
        ),
    ] {
        for (start, end) in [(start, end), (end, start)] {
            let arrow = Arrow::new(
                ARROW,
                start,
                end,
                Preset::Forward,
                ArrowStyle::preset(Preset::Forward),
            );
            assert_eq!(side_at(&arrow, above), Some(Side::Above));
            assert_eq!(side_at(&arrow, below), Some(Side::Below));
            assert_eq!(side_at(&arrow, start.lerp(end, 0.5)), Some(Side::Below));
        }
    }
}

fn scheme() -> Document {
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        ARROW,
        Point::new(0., 0.),
        Point::new(120., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    doc
}

/// Commit an edit as the editor does.
fn edit(doc: &mut Document, change: impl FnOnce(&mut Document)) {
    let before = doc.clone();
    change(doc);
    let _ = crate::transaction::reconcile(doc, before).unwrap();
}

/// Type text whose box is centred on `at`, as the text tool does.
fn type_text(doc: &mut Document, text: &str, at: Point) -> u64 {
    let id = doc.next_id();
    edit(doc, |doc| {
        let mut caption = Annotation {
            background: None,
            angle: 0.,
            id,
            position: Point::default(),
            text: text.into(),
            format: TextFormat::default(),
        };
        let (w, h) = caption.size();
        caption.position = at.offset(-w / 2., -h / 2.);
        doc.annotations.push(caption);
    });
    id
}

fn text(doc: &Document, id: u64) -> &Annotation {
    doc.annotations.iter().find(|a| a.id == id).unwrap()
}
fn arrow(doc: &Document) -> &Arrow {
    doc.arrows.iter().find(|a| a.id == ARROW).unwrap()
}
fn length(doc: &Document) -> f32 {
    let a = arrow(doc);
    a.start.distance(a.end)
}
fn side(doc: &Document, id: u64) -> Option<Side> {
    doc.arrow_labels
        .iter()
        .find(|l| l.annotation == id)
        .map(|l| l.side)
}
fn assert_centred(doc: &Document, id: u64) {
    let a = arrow(doc);
    let mid = a.start.lerp(a.end, 0.5);
    let c = centre(text(doc, id));
    assert!((c.x - mid.x).abs() < 1e-3, "{c:?} vs {mid:?}");
}

#[test]
fn typed_text_in_a_slot_attaches_centred_and_widens_the_arrow() {
    let mut doc = scheme();
    let wide = "Pd(PPh3)4, K2CO3, toluene/H2O, 80 °C, 12 h";
    let above = type_text(&mut doc, wide, Point::new(40., -12.));
    let below = type_text(&mut doc, "92%", Point::new(70., 14.));
    assert_eq!(side(&doc, above), Some(Side::Above));
    assert_eq!(side(&doc, below), Some(Side::Below));
    assert_centred(&doc, above);
    assert_centred(&doc, below);
    let (w, h) = text(&doc, above).size();
    let pad = doc.drawing_style.bond_length_world * 0.2;
    assert!(w > 120.);
    assert!((length(&doc) - (w + 2. * pad)).abs() < 1e-3);
    // The label clears the arrow on its side.
    assert!(text(&doc, above).position.y + h < 0.);
    assert!(text(&doc, below).position.y > 0.);
    // The arrow grew about its midpoint.
    let a = arrow(&doc);
    assert!((a.start.lerp(a.end, 0.5).x - 60.).abs() < 1e-3);
}

#[test]
fn unattached_text_keeps_its_existing_behaviour() {
    let mut doc = scheme();
    let far = type_text(&mut doc, "note", Point::new(60., -200.));
    let beside = type_text(&mut doc, "+", Point::new(-60., 0.));
    assert!(doc.arrow_labels.is_empty());
    assert_eq!(length(&doc), 120.);
    // Text already sitting in a slot is not captured by unrelated edits.
    let mut legacy = scheme();
    legacy.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 9,
        position: Point::new(50., -20.),
        text: "heat".into(),
        format: TextFormat::default(),
    });
    edit(&mut legacy, |doc| {
        doc.add_atom("C", Point::new(300., 0.));
    });
    assert!(legacy.arrow_labels.is_empty());
    let _ = (far, beside);
}

#[test]
fn labels_follow_the_arrow_and_shortening_stops_at_the_label() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "H2, Pd/C, EtOH", Point::new(60., -14.));
    let offset = {
        let t = text(&doc, id);
        t.position.y - arrow(&doc).start.y
    };
    edit(&mut doc, |doc| doc.translate(&[ARROW], 30., 50.));
    assert_centred(&doc, id);
    assert!((text(&doc, id).position.y - arrow(&doc).start.y - offset).abs() < 1e-3);

    let minimum = minimum_length(&doc, ARROW).unwrap();
    let start = arrow(&doc).start;
    edit(&mut doc, |doc| {
        doc.arrows[0].end = start.offset(5., 0.);
    });
    assert_eq!(arrow(&doc).start, start, "the undragged end stays");
    assert!((length(&doc) - minimum).abs() < 1e-3);
    assert_centred(&doc, id);

    // Lengthening by hand is unrestricted.
    edit(&mut doc, |doc| {
        doc.arrows[0].end = start.offset(400., 0.);
    });
    assert_eq!(length(&doc), 400.);
    assert_centred(&doc, id);
}

#[test]
fn editing_text_resyncs_a_fitted_arrow_but_keeps_a_lengthened_one() {
    let mut doc = scheme();
    let id = type_text(
        &mut doc,
        "NaBH4, MeOH, 0 °C to rt, 2 h",
        Point::new(60., -12.),
    );
    let fitted = length(&doc);
    assert!(fitted > 120.);
    let set_text = |doc: &mut Document, value: &str| {
        edit(doc, |doc| {
            doc.annotations
                .iter_mut()
                .find(|a| a.id == id)
                .unwrap()
                .text = value.into();
        })
    };
    set_text(
        &mut doc,
        "NaBH4, MeOH, 0 °C to rt, 2 h, then aq. NH4Cl workup",
    );
    assert!(length(&doc) > fitted);
    assert_centred(&doc, id);
    set_text(&mut doc, "NaBH4");
    let floor = doc.drawing_style.bond_length_world * (2.8 + 0.4);
    assert!((length(&doc) - floor).abs() < 1e-3);
    assert_centred(&doc, id);

    // A longer arrow chosen by the user only grows.
    edit(&mut doc, |doc| {
        let start = doc.arrows[0].start;
        doc.arrows[0].end = start.offset(300., 0.);
    });
    set_text(&mut doc, "LiAlH4");
    assert_eq!(length(&doc), 300.);
}

#[test]
fn dragging_text_away_detaches_and_across_changes_side() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "hν", Point::new(60., -12.));
    let position = text(&doc, id).position;
    // Perpendicular movement changes the gap while keeping horizontal centring.
    let gap_before = gap(&doc, id).unwrap();
    edit(&mut doc, |doc| doc.translate(&[id], 10., -3.));
    assert_eq!(side(&doc, id), Some(Side::Above));
    assert_centred(&doc, id);
    assert!((gap(&doc, id).unwrap() - gap_before - 3.).abs() < 1e-3);
    assert!((text(&doc, id).position.y - position.y + 3.).abs() < 1e-3);
    // Across the arrow.
    edit(&mut doc, |doc| doc.translate(&[id], 0., 70.));
    assert_eq!(side(&doc, id), Some(Side::Below));
    assert_centred(&doc, id);
    // A large perpendicular movement still adjusts the attached gap.
    edit(&mut doc, |doc| doc.translate(&[id], 0., 300.));
    assert_eq!(side(&doc, id), Some(Side::Below));
    assert!(gap(&doc, id).unwrap() > 250.);
    // Sideways escape detaches.
    edit(&mut doc, |doc| doc.translate(&[id], 1000., 0.));
    assert_eq!(side(&doc, id), None);
    assert!(text(&doc, id).position.y > 250.);
    // The detached arrow can be shortened freely.
    edit(&mut doc, |doc| doc.arrows[0].end = Point::new(10., 0.));
    assert_eq!(length(&doc), 10.);
}

#[test]
fn wide_text_started_mid_arrow_attaches() {
    let mut doc = scheme();
    let wide = "Pd(PPh3)4, K2CO3, toluene/H2O, 80 °C";
    let width = Annotation {
        background: None,
        angle: 0.,
        id: 0,
        position: Point::default(),
        text: wide.into(),
        format: TextFormat::default(),
    }
    .size()
    .0;
    // The text tool places the top-left corner at the click.
    let id = type_text(&mut doc, wide, Point::new(60. + width / 2., -12.));
    assert_eq!(side(&doc, id), Some(Side::Above));
    assert_centred(&doc, id);
}

#[test]
fn an_occupied_slot_leaves_new_text_unattached() {
    let mut doc = scheme();
    let first = type_text(&mut doc, "a", Point::new(60., -12.));
    let second = type_text(&mut doc, "b", Point::new(30., -12.));
    assert_eq!(side(&doc, first), Some(Side::Above));
    assert_eq!(side(&doc, second), None);
}

#[test]
fn vertical_arrows_take_labels_on_the_left_and_right() {
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        ARROW,
        Point::new(0., 0.),
        Point::new(0., 120.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let left = type_text(&mut doc, "KOH", Point::new(-15., 60.));
    let right = type_text(&mut doc, "EtOH", Point::new(15., 60.));
    assert_eq!(side(&doc, left), Some(Side::Above));
    assert_eq!(side(&doc, right), Some(Side::Below));
    assert!(centre(text(&doc, left)).x < 0.);
    assert!(centre(text(&doc, right)).x > 0.);
    assert!((centre(text(&doc, left)).y - 60.).abs() < 1e-3);
}

#[test]
fn bending_or_deleting_the_arrow_releases_text() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "Δ", Point::new(60., -12.));
    let mut bent = doc.clone();
    edit(&mut bent, |doc| {
        doc.arrows[0].control = Some(Point::new(60., 40.))
    });
    assert!(bent.arrow_labels.is_empty());
    assert!(bent.annotations.iter().any(|a| a.id == id));
    edit(&mut doc, |doc| doc.delete(&[ARROW]));
    assert!(doc.arrow_labels.is_empty());
    assert!(doc.annotations.iter().any(|a| a.id == id));
}

#[test]
fn straightened_arrows_keep_their_labels() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "Pd/C, H2, EtOAc, rt", Point::new(60., -12.));
    edit(&mut doc, |doc| {
        doc.arrows[0].control = Some(Point::new(60., 40.));
    });
    assert!(doc.arrow_labels.is_empty());
    edit(&mut doc, |doc| doc.arrows[0].straighten());
    edit(&mut doc, |doc| doc.translate(&[id], 0., -2.));
    assert_eq!(side(&doc, id), Some(Side::Above));
    let a = arrow(&doc);
    assert_eq!(a.control, Some(a.start.lerp(a.end, 0.5)));
    assert!(supports(a));
}

#[test]
fn deleting_the_text_removes_the_link() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "Δ", Point::new(60., -12.));
    edit(&mut doc, |doc| doc.delete(&[id]));
    assert!(doc.arrow_labels.is_empty());
    edit(&mut doc, |doc| doc.arrows[0].end = Point::new(10., 0.));
    assert_eq!(length(&doc), 10.);
}

#[test]
fn native_files_and_copies_keep_labels() {
    let mut doc = scheme();
    let above = type_text(
        &mut doc,
        "Pd/C, H2 (1 atm), EtOAc, rt",
        Point::new(60., -12.),
    );
    let below = type_text(&mut doc, "quant.", Point::new(60., 14.));
    let bytes = doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], crate::document::MULTI_NODE_ARROWS);
    assert_eq!(json["arrow_labels"][0]["side"], "above");
    let reopened = Document::from_native_file(&bytes).unwrap();
    assert_eq!(reopened.arrow_labels, doc.arrow_labels);
    assert_eq!(reopened.annotations, doc.annotations);
    assert_eq!(reopened.arrows, doc.arrows);

    // Copying the arrow alone copies its labels under new IDs.
    let part = crate::editing::selection(&doc, &[ARROW]);
    assert_eq!(part.arrow_labels.len(), 2);
    let mut pasted = doc.clone();
    let ids = crate::editing::append(&mut pasted, &part, Point::new(0., 100.));
    assert_eq!(ids.len(), 3);
    assert_eq!(pasted.arrow_labels.len(), 4);
    for label in &pasted.arrow_labels[2..] {
        assert!(ids.contains(&label.arrow) && ids.contains(&label.annotation));
    }
    pasted.validate().unwrap();

    // Copying the text alone yields ordinary text.
    let part = crate::editing::selection(&doc, &[below]);
    assert!(part.arrow_labels.is_empty());
    assert_eq!(part.annotations.len(), 1);
    let _ = above;
}

#[test]
fn invalid_links_are_rejected_on_open() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "Δ", Point::new(60., -12.));
    let mut duplicate = doc.clone();
    duplicate.arrow_labels.push(ArrowLabel {
        arrow: ARROW,
        annotation: id,
        side: Side::Below,
        gap: None,
    });
    assert!(duplicate.validate().is_err());
    let mut dangling = doc.clone();
    dangling.arrow_labels[0].arrow = 99;
    assert!(Document::from_json(&serde_json::to_vec(&dangling).unwrap()).is_err());
}

#[test]
fn custom_gap_survives_arrow_edits_and_multiline_format_changes() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "H2, Pd/C\nEtOH, rt", Point::new(60., -20.));
    let below = type_text(&mut doc, "92%", Point::new(60., 20.));
    edit(&mut doc, |doc| set_gap(doc, &[id], Some(36.)).unwrap());
    edit(&mut doc, |doc| set_gap(doc, &[below], Some(12.)).unwrap());
    for degrees in [0_f32, 30., 45., 90., 135., 180., 225., 270., 315.] {
        edit(&mut doc, |doc| {
            let angle = degrees.to_radians();
            doc.arrows[0].start = Point::new(30., 50.);
            doc.arrows[0].end = Point::new(30. + angle.cos() * 180., 50. + angle.sin() * 180.);
        });
        let dimension = gap_geometry(&doc, id).unwrap();
        assert!(
            (dimension.from.distance(dimension.to) - 36.).abs() < 1e-3,
            "{degrees}"
        );
        assert_eq!(side(&doc, id), Some(Side::Above));
        let lower = gap_geometry(&doc, below).unwrap();
        assert!((lower.from.distance(lower.to) - 12.).abs() < 1e-3);
        assert_eq!(side(&doc, below), Some(Side::Below));
    }
    edit(&mut doc, |doc| {
        let label = doc.annotations.iter_mut().find(|a| a.id == id).unwrap();
        label.text = "H2 (1 atm), Pd/C\nEtOH, room temperature, 2 h".into();
        label.format.style.size_pt = 18.;
        label.format.width_pt = Some(120.);
        doc.arrows[0].style.as_mut().unwrap().width_pt = 2.;
    });
    let dimension = gap_geometry(&doc, id).unwrap();
    assert!((dimension.from.distance(dimension.to) - 36.).abs() < 1e-3);
    assert_eq!(doc.arrow_labels[0].gap, Some(36.));
    edit(&mut doc, |doc| doc.translate(&[ARROW], 100., -30.));
    assert!(
        (gap_geometry(&doc, id)
            .unwrap()
            .from
            .distance(gap_geometry(&doc, id).unwrap().to)
            - 36.)
            .abs()
            < 1e-3
    );
    edit(&mut doc, |doc| doc.arrows[0].end = doc.arrows[0].start);
    assert!(
        (gap_geometry(&doc, id)
            .unwrap()
            .from
            .distance(gap_geometry(&doc, id).unwrap().to)
            - 36.)
            .abs()
            < 1e-3
    );
    assert!(
        (gap_geometry(&doc, below)
            .unwrap()
            .from
            .distance(gap_geometry(&doc, below).unwrap().to)
            - 12.)
            .abs()
            < 1e-3
    );
}

#[test]
fn custom_gap_copy_clipboard_and_old_destination_promote_only_when_needed() {
    let mut doc = scheme();
    doc.drawing_style.crossing_clearance_pt = crate::style::LEGACY_CROSSING_CLEARANCE_PT;
    let id = type_text(&mut doc, "NaBH4, MeOH", Point::new(60., -20.));
    edit(&mut doc, |doc| set_gap(doc, &[id], Some(48.)).unwrap());
    let part = crate::editing::selection(&doc, &[ARROW]);
    assert_eq!(part.arrow_labels[0].gap, Some(48.));
    part.validate().unwrap();
    let transported = Document::from_native_file(&part.file_json().unwrap()).unwrap();
    assert_eq!(transported.version, crate::document::ARROW_LABEL_GAPS);
    let mut target = Document::default();
    assert!(target.version < crate::document::ARROW_LABEL_GAPS);
    let ids = crate::editing::append(&mut target, &transported, Point::new(400., 70.));
    target.validate().unwrap();
    assert_eq!(target.version, crate::document::ARROW_LABEL_GAPS);
    let link = &target.arrow_labels[0];
    assert!(ids.contains(&link.arrow) && ids.contains(&link.annotation));
    assert_eq!(link.gap, Some(48.));
    let reopened = Document::from_native_file(&target.file_json().unwrap()).unwrap();
    assert_eq!(reopened.arrow_labels, target.arrow_labels);
    assert_eq!(reopened.annotations, target.annotations);
    // Copying text alone remains plain text and needs no gap-capable format.
    let text_only = crate::editing::selection(&doc, &[id]);
    assert!(text_only.arrow_labels.is_empty());
    assert_eq!(text_only.current().version, crate::document::DISTANCE_BONDS);
}

#[test]
fn custom_gap_native_version_auto_reset_and_authoritative_load() {
    let mut doc = scheme();
    doc.drawing_style.crossing_clearance_pt = crate::style::LEGACY_CROSSING_CLEARANCE_PT;
    let id = type_text(&mut doc, "heat", Point::new(60., -12.));
    assert_eq!(doc.current().version, 30);
    edit(&mut doc, |doc| set_gap(doc, &[id], Some(0.)).unwrap());
    let bytes = doc.file_json().unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], 31);
    assert_eq!(json["arrow_labels"][0]["gap"], 0.);
    // Passive open retains authored positions and the declared gap independently.
    json["arrow_labels"][0]["gap"] = 25.into();
    let mut restored = Document::from_native_file(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert_eq!(restored.annotations, doc.annotations);
    assert_eq!(restored.arrow_labels[0].gap, Some(25.));
    // Explicitly changing gap layout remains an editing operation.
    edit(&mut restored, |doc| set_gap(doc, &[id], Some(25.)).unwrap());
    let dim = gap_geometry(&restored, id).unwrap();
    assert!((dim.from.distance(dim.to) - 25.).abs() < 1e-3);
    json["version"] = 30.into();
    assert!(Document::from_native_file(&serde_json::to_vec(&json).unwrap()).is_err());
    edit(&mut doc, |doc| set_gap(doc, &[id], None).unwrap());
    let json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    assert_eq!(json["version"], 30);
    assert!(json["arrow_labels"][0].get("gap").is_none());
    let before = doc.clone();
    for invalid in [-1., f32::NAN, f32::INFINITY] {
        assert!(set_gap(&mut doc, &[id], Some(invalid)).is_err());
        assert_eq!(doc, before);
    }
}

#[test]
fn cdxml_notice_names_the_omitted_links() {
    let mut doc = scheme();
    assert_eq!(export_notice(&doc), None);
    type_text(&mut doc, "Δ", Point::new(60., -12.));
    assert_eq!(export_notice(&doc).as_deref(), Some(EXPORT_NOTICE));
}

#[test]
fn an_arrow_grown_to_its_text_follows_it_back_down() {
    let mut doc = scheme();
    doc.arrows[0].end = Point::new(20., 0.);
    let id = type_text(&mut doc, "MeOH", Point::new(10., -12.));
    let grown = length(&doc);
    assert!((grown - minimum_length(&doc, ARROW).unwrap()).abs() < 1e-3);
    edit(&mut doc, |doc| {
        doc.annotations
            .iter_mut()
            .find(|a| a.id == id)
            .unwrap()
            .text = "rt".into();
    });
    assert!(length(&doc) < grown);
    assert!((length(&doc) - minimum_length(&doc, ARROW).unwrap()).abs() < 1e-3);
}

#[test]
fn editing_text_already_beside_an_arrow_leaves_it_in_place() {
    let mut doc = scheme();
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 9,
        position: Point::new(40., -45.),
        text: "heat".into(),
        format: TextFormat::default(),
    });
    let before = doc.annotations[0].position;
    edit(&mut doc, |doc| doc.annotations[0].text = "heat, 2 h".into());
    assert!(doc.arrow_labels.is_empty());
    assert_eq!(doc.annotations[0].position, before);
    // Moving it attaches.
    edit(&mut doc, |doc| doc.translate(&[9], 1., 0.));
    assert_eq!(side(&doc, 9), Some(Side::Above));
}

#[test]
fn delete_and_cut_take_owned_text_with_the_arrow() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "Δ", Point::new(60., -12.));
    let free = type_text(&mut doc, "note", Point::new(60., -400.));
    let ids = with_labels(&doc, &[ARROW]);
    assert!(ids.contains(&id) && !ids.contains(&free));
    assert_eq!(with_labels(&doc, &[id]), vec![id]);
}

#[test]
fn dragging_onto_an_occupied_side_keeps_the_label_already_there() {
    let mut doc = scheme();
    let above = type_text(&mut doc, "a", Point::new(60., -12.));
    let below = type_text(&mut doc, "b", Point::new(60., 14.));
    edit(&mut doc, |doc| doc.translate(&[above], 0., 70.));
    assert_eq!(side(&doc, below), Some(Side::Below));
    assert_eq!(side(&doc, above), None);
}

#[test]
fn collapsing_an_end_onto_the_other_stops_at_the_label() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "H2O", Point::new(60., -12.));
    let start = arrow(&doc).start;
    edit(&mut doc, |doc| doc.arrows[0].end = start);
    assert_eq!(side(&doc, id), Some(Side::Above));
    assert_eq!(arrow(&doc).start, start);
    assert!(arrow(&doc).end.x > start.x);
    assert!((length(&doc) - minimum_length(&doc, ARROW).unwrap()).abs() < 1e-3);
}

#[test]
fn expansion_selection_takes_every_label_of_a_selected_labels_arrow() {
    let mut doc = scheme();
    let above = type_text(&mut doc, "Pd/C", Point::new(60., -12.));
    let below = type_text(&mut doc, "rt", Point::new(60., 14.));
    for order in [false, true] {
        if order {
            doc.arrow_labels.reverse();
        }
        for picked in [above, below] {
            let part = crate::editing::preserved_expansion_selection(&doc, &[picked]).unwrap();
            assert_eq!(part.arrow_labels.len(), 2);
            assert_eq!(part.annotations.len(), 2);
            assert_eq!(part.arrows.len(), 1);
        }
    }
}

#[test]
fn collapsing_a_straightened_arrow_keeps_its_label() {
    let mut doc = scheme();
    let id = type_text(&mut doc, "H2O", Point::new(60., -12.));
    edit(&mut doc, |doc| doc.arrows[0].straighten());
    let start = arrow(&doc).start;
    edit(&mut doc, |doc| doc.arrows[0].edit_handle(1, start));
    assert_eq!(side(&doc, id), Some(Side::Above));
    let a = arrow(&doc);
    assert_eq!(a.start, start);
    assert!(a.end.x > start.x);
    assert_eq!(a.control, Some(a.start.lerp(a.end, 0.5)));
    assert!((length(&doc) - minimum_length(&doc, ARROW).unwrap()).abs() < 1e-3);
}

#[test]
fn retype_rotated_text_does_not_reattach_a_detached_label() {
    let mut doc = scheme();
    // A rotated label whose centre sits in the free slot above the arrow.
    let id = doc.next_id();
    edit(&mut doc, |doc| {
        let mut label = Annotation {
            background: None,
            angle: 30.,
            id,
            position: Point::default(),
            text: "Δ".into(),
            format: TextFormat::default(),
        };
        let (w, h) = label.size();
        label.position = Point::new(60., -12.).offset(-w / 2., -h / 2.);
        doc.annotations.push(label);
    });
    assert_eq!(
        side(&doc, id),
        Some(Side::Above),
        "precondition: it attaches"
    );

    // Detach, as the Detach command does: drop the link, keep the text in place.
    edit(&mut doc, |doc| {
        doc.arrow_labels.retain(|l| l.annotation != id)
    });
    assert_eq!(side(&doc, id), None);

    // Retype to a wider value, repositioning to keep the centre — exactly what
    // the app's set_label_text does for rotated text. A resize preserves the
    // centre, so it is not a move and must not re-attach the detached label.
    edit(&mut doc, |doc| {
        let label = doc.annotations.iter_mut().find(|a| a.id == id).unwrap();
        let centre = label.centre();
        label.text = "ΔΔΔ".into();
        let (w, h) = label.size();
        label.position = centre.offset(-w / 2., -h / 2.);
    });
    assert_eq!(
        side(&doc, id),
        None,
        "a centre-preserving resize is not a move, so it must not re-attach"
    );

    // An explicit move still re-attaches: the fix must not break real moves.
    edit(&mut doc, |doc| doc.translate(&[id], 0., -1.));
    assert_eq!(side(&doc, id), Some(Side::Above));
}

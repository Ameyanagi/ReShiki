//! Annotation textbox backgrounds travel as a rectangle directly beneath
//! their text, one stacking layer below it.
use super::*;
use crate::{
    document::{Annotation, TextboxBackground},
    engine::TextMetrics,
    graphics::{Effects, Graphic, GraphicKind, GraphicStyle, LinePattern},
    palette::Color,
    typography::TextFormat,
};

const FILL: Color = Color::Custom([220, 230, 240]);
const STROKE: Color = Color::Custom([128, 0, 128]);

fn caption(id: u64, angle: f32, background: Option<TextboxBackground>) -> Annotation {
    Annotation {
        id,
        position: Point::new(10., 20.),
        text: "nuevo label".into(),
        format: TextFormat::default(),
        angle,
        background,
    }
}

fn background(style: GraphicStyle, padding_pt: f32) -> TextboxBackground {
    TextboxBackground { style, padding_pt }
}

/// The application's measured layout: the same typography layout the scene
/// grows the box from, in points like the engine's metrics.
fn metrics(document: &Document) -> HashMap<u64, TextMetrics> {
    let points_per_world = crate::style::DEFAULT.points_per_world();
    document
        .annotations
        .iter()
        .map(|a| {
            let layout = crate::typography::layout(&a.text, &a.format);
            (
                a.id,
                TextMetrics {
                    width: layout.width * points_per_world,
                    height: layout.height * points_per_world,
                    baseline: crate::style::text_ascent(&a.format.style) * points_per_world,
                },
            )
        })
        .collect()
}

fn exported(annotation: Annotation) -> String {
    let mut document = Document::default();
    document.annotations.push(annotation);
    let metrics = metrics(&document);
    write(
        &document,
        Options {
            text_layout: Some(&metrics),
            ..Default::default()
        },
    )
    .unwrap()
}

fn tree(xml: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse(xml).unwrap()
}

/// Each node's attribute, parsed as the floats it stores.
fn floats(xml: &str, tag: &str, key: &str) -> Vec<Vec<f64>> {
    tree(xml)
        .descendants()
        .filter(|n| n.has_tag_name(tag))
        .filter_map(|n| n.attribute(key))
        .map(|value| {
            value
                .split_whitespace()
                .map(|part| part.parse().unwrap())
                .collect()
        })
        .collect()
}

/// The colortable id of a stored color: ids follow the table's order from 2.
fn color_id(xml: &str, rgb: [u8; 3]) -> String {
    for (index, node) in tree(xml)
        .descendants()
        .filter(|n| n.has_tag_name("color"))
        .enumerate()
    {
        let channels = ["r", "g", "b"].map(|key| {
            node.attribute(key)
                .unwrap()
                .parse::<f64>()
                .unwrap()
                .mul_add(255., 0.5) as u8
        });
        if channels == rgb {
            return (index + 2).to_string();
        }
    }
    panic!("no color {rgb:?} in the colortable");
}

/// The unique anchor points of a closed curve, in order: each anchor stores
/// one incoming/anchor/outgoing triple.
fn curve_corners(xml: &str) -> Vec<(f64, f64)> {
    let points = floats(xml, "curve", "CurvePoints").remove(0);
    let anchors: Vec<(f64, f64)> = points
        .chunks(2)
        .step_by(3)
        .map(|pair| (pair[0], pair[1]))
        .collect();
    let mut corners = vec![];
    for anchor in anchors {
        if !corners.contains(&anchor) {
            corners.push(anchor);
        }
    }
    corners
}

/// The export's translation from world units to the page, derived from the
/// text node's own bounding box against the model's box around the text.
fn shift(xml: &str, a: &Annotation) -> (f64, f64) {
    let scale = 14.4 / 42.;
    let text = floats(xml, "t", "BoundingBox").remove(0);
    let (lo, _) = a.bounds();
    (
        text[0] - f64::from(lo.x) * scale,
        text[1] - f64::from(lo.y) * scale,
    )
}

#[test]
fn a_solid_fill_background_exports_a_box_strictly_below_its_text() {
    let a = caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a);
    // One closed fill curve, filled with the background's color.
    let curves = floats(&xml, "curve", "CurvePoints");
    assert_eq!(curves.len(), 1, "{xml}");
    let table = tree(&xml);
    let fill_curve = table
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .find(|n| n.attribute("FillType") == Some("Solid"))
        .expect("a filled curve");
    assert_eq!(
        fill_curve.attribute("color"),
        Some(color_id(&xml, [220, 230, 240]).as_str()),
        "{xml}"
    );
    // The box is the text's minimal bounding box grown by the padding on
    // every side: five stored points per side survive the world conversion.
    let text = floats(&xml, "t", "BoundingBox").remove(0);
    let box_points = floats(&xml, "curve", "CurvePoints").remove(0);
    let mut mins = [f64::MAX; 2];
    let mut maxs = [f64::MIN; 2];
    for pair in box_points.chunks(2) {
        for axis in 0..2 {
            mins[axis] = mins[axis].min(pair[axis]);
            maxs[axis] = maxs[axis].max(pair[axis]);
        }
    }
    let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-4, "{got} vs {want}");
    near(mins[0], text[0] - 5.);
    near(mins[1], text[1] - 5.);
    near(maxs[0], text[2] + 5.);
    near(maxs[1], text[3] + 5.);
    // Strictly beneath the text.
    let text_z: usize = tree(&xml)
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    let box_z: usize = fill_curve.attribute("Z").unwrap().parse().unwrap();
    assert!(box_z < text_z, "{box_z} against {text_z}");
}

#[test]
fn a_stroked_background_exports_its_width_pattern_and_colors() {
    let a = caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                stroke: STROKE,
                fill: Some(FILL),
                width_pt: 1.0,
                pattern: LinePattern::Dashed,
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a);
    // A fill curve and an outline curve share one group beneath the text.
    let table = tree(&xml);
    let group = table
        .descendants()
        .find(|n| n.has_tag_name("group"))
        .expect("a group of fill and outline");
    let curves: Vec<_> = group
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .collect();
    assert_eq!(curves.len(), 2, "{xml}");
    let fill = curves
        .iter()
        .find(|n| n.attribute("FillType") == Some("Solid"))
        .unwrap();
    assert_eq!(
        fill.attribute("color"),
        Some(color_id(&xml, [220, 230, 240]).as_str())
    );
    let outline = curves
        .iter()
        .find(|n| n.attribute("FillType") == Some("None"))
        .unwrap();
    assert_eq!(
        outline.attribute("color"),
        Some(color_id(&xml, [128, 0, 128]).as_str())
    );
    assert_eq!(outline.attribute("LineWidth"), Some("1.0"));
    assert_eq!(outline.attribute("LineType"), Some("Dashed"));
    let text_z: usize = tree(&xml)
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    let group_z: usize = group.attribute("Z").unwrap().parse().unwrap();
    assert!(group_z < text_z);
}

#[test]
fn a_shadowed_background_exports_its_shadow_and_a_rounded_corner() {
    let a = caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                effects: Effects {
                    shadow_pt: Some(4.),
                    ..Default::default()
                },
                corner_pt: Some(3.),
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a);
    // ChemDraw keeps the effects-bearing box as its own shape.
    let table = tree(&xml);
    let graphic = table
        .descendants()
        .filter(|n| n.has_tag_name("graphic"))
        .find(|n| n.attribute("GraphicType") == Some("Rectangle"))
        .expect("a native rectangle");
    assert_eq!(
        graphic.attribute("color"),
        Some(color_id(&xml, [220, 230, 240]).as_str())
    );
    let types: Vec<_> = graphic
        .attribute("RectangleType")
        .unwrap()
        .split_whitespace()
        .collect();
    assert!(types.contains(&"Shadow"), "{types:?}");
    assert!(types.contains(&"RoundEdge"), "{types:?}");
    assert_eq!(graphic.attribute("ShadowSize"), Some("400"));
    // Three stored points at the drawing's scale, in hundredths of a point.
    assert_eq!(graphic.attribute("CornerRadius"), Some("300"));
    let text_z: usize = tree(&xml)
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    let graphic_z: usize = graphic.attribute("Z").unwrap().parse().unwrap();
    assert!(graphic_z < text_z);
}

#[test]
fn a_rotated_annotation_exports_the_scene_turned_box_beneath_its_text() {
    let a = caption(
        7,
        30.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a.clone());
    // The turn keeps curves: a rotated rectangle is not ChemDraw's shape.
    assert!(
        !tree(&xml)
            .descendants()
            .any(|n| n.has_tag_name("graphic") && n.attribute("GraphicType").is_some()),
        "{xml}"
    );
    let corners = curve_corners(&xml);
    assert_eq!(corners.len(), 4, "{corners:?}");
    // The same four corners the scene grows and turns, on this page.
    let layout = crate::typography::layout(&a.text, &a.format);
    let pad = crate::style::DEFAULT.world(5.);
    let (w, h) = (layout.width + 2. * pad, layout.height + 2. * pad);
    let pivot = a.position.offset(layout.width / 2., layout.height / 2.);
    let origin = a.position.offset(-pad, -pad).turned(pivot, a.angle);
    let axis_x = Point::new(w, 0.).turned(Point::default(), a.angle);
    let axis_y = Point::new(0., h).turned(Point::default(), a.angle);
    let grown = [
        origin,
        origin.offset(axis_x.x, axis_x.y),
        origin.offset(axis_x.x + axis_y.x, axis_x.y + axis_y.y),
        origin.offset(axis_y.x, axis_y.y),
    ];
    let (shift_x, shift_y) = shift(&xml, &a);
    let scale = 14.4 / 42.;
    let mut expected: Vec<(f64, f64)> = grown
        .iter()
        .map(|p| {
            (
                f64::from(p.x) * scale + shift_x,
                f64::from(p.y) * scale + shift_y,
            )
        })
        .collect();
    expected.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut got = corners;
    got.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for (got, expected) in got.iter().zip(&expected) {
        assert!(
            (got.0 - expected.0).abs() < 1e-4 && (got.1 - expected.1).abs() < 1e-4,
            "{got:?} against {expected:?}"
        );
    }
    let text_z: usize = tree(&xml)
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    let box_z: usize = tree(&xml)
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    assert!(box_z < text_z);
}

#[tokio::test]
async fn a_round_trip_keeps_the_box_a_separate_object_beneath_the_text() {
    let xml = exported(caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                stroke: STROKE,
                fill: Some(FILL),
                width_pt: 1.0,
                ..Default::default()
            },
            5.,
        )),
    ));
    // Import stays separate: the box returns as its own filled rectangle
    // object — the same closed curves a drawn rectangle of this style
    // import as — and the caption as its own annotation.
    let imported = crate::formats::read(xml.into(), "cdxml").await.unwrap();
    assert_eq!(imported.graphics.len(), 1);
    assert_eq!(imported.annotations.len(), 1);
    assert_eq!(imported.graphics[0].style.fill, Some(FILL));
    assert!(
        imported.graphics[0].layer < 0,
        "{}",
        imported.graphics[0].layer
    );
    // A re-export keeps the rectangle beneath the text.
    let paths: HashMap<u64, Vec<PathCommand>> = imported
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let again = write(
        &imported,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let text_z: usize = tree(&again)
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .next()
        .unwrap();
    let box_z: usize = tree(&again)
        .descendants()
        .filter(|n| n.has_tag_name("curve") || n.has_tag_name("graphic"))
        .map(|n| n.attribute("Z").unwrap().parse().unwrap())
        .max()
        .unwrap();
    assert!(box_z < text_z, "{box_z} against {text_z}");
}

#[test]
fn a_shadow_below_a_fill_keeps_its_layer_order() {
    // Regression pin: a shadowed rectangle on layer -10 stays strictly
    // below a filled rectangle on layer -7.
    let style = |fill: Color, shadow_pt| GraphicStyle {
        fill: Some(fill),
        effects: Effects {
            shadow_pt,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut shadowed = Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        Point::new(0., 0.),
        Point::new(30., 20.),
        style(Color::Custom([0, 0, 255]), Some(2.)),
        Default::default(),
        false,
    );
    shadowed.layer = -10;
    let mut filled = Graphic::dragged(
        2,
        GraphicKind::Rectangle,
        Point::new(0., 50.),
        Point::new(30., 70.),
        style(Color::Custom([255, 0, 0]), None),
        Default::default(),
        false,
    );
    filled.layer = -7;
    let mut document = Document::default();
    document.graphics.push(shadowed);
    document.graphics.push(filled);
    let paths: HashMap<u64, Vec<PathCommand>> = document
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let xml = write(
        &document,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let table = tree(&xml);
    let red = color_id(&xml, [255, 0, 0]);
    let shadow_z = table
        .descendants()
        .filter(|n| n.has_tag_name("graphic"))
        .find_map(|n| {
            n.attribute("ShadowSize")
                .map(|_| n.attribute("Z").unwrap().parse::<usize>().unwrap())
        })
        .expect("the shadowed rectangle exports as a native shape");
    let fill_z = table
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .find(|n| n.attribute("color") == Some(red.as_str()))
        .and_then(|n| n.attribute("Z"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(shadow_z < fill_z, "{shadow_z} against {fill_z}");
}

#[test]
fn a_borderless_background_writes_exactly_what_no_background_writes() {
    let mut plain = Document::default();
    plain.annotations.push(caption(7, 0., None));
    let mut borderless = Document::default();
    borderless.annotations.push(caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    ));
    assert_eq!(
        write(&plain, Options::default()).unwrap(),
        write(&borderless, Options::default()).unwrap()
    );
    let xml = write(&plain, Options::default()).unwrap();
    // No box primitives at all: only the caption's text.
    assert!(
        !tree(&xml)
            .descendants()
            .any(|n| n.has_tag_name("curve") || n.has_tag_name("graphic")),
        "{xml}"
    );
}

/// A node's Z, parsed.
fn stacking_z(node: &roxmltree::Node<'_, '_>) -> usize {
    node.attribute("Z").unwrap().parse().unwrap()
}

/// Every distinct stacking ordinal in the export, ascending.
fn stacked_layers(xml: &str) -> Vec<usize> {
    let mut layers: Vec<usize> = tree(xml)
        .descendants()
        .filter_map(|n| n.attribute("Z"))
        .map(|z| z.parse().unwrap())
        .collect();
    layers.sort_unstable();
    layers.dedup();
    layers
}

#[test]
fn a_background_ranks_above_the_bond_it_covers_and_directly_beneath_its_caption() {
    // On the canvas a painted background box covers the bond beneath it, so
    // the box must rank above the bond, and directly beneath its own text.
    let mut document = Document::default();
    let first = document.add_atom("C", Point::new(0., 20.));
    let second = document.add_atom("C", Point::new(60., 20.));
    document.add_bond(first, second, 1, "plain");
    document.annotations.push(caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    ));
    let xml = write(&document, Options::default()).unwrap();
    let table = tree(&xml);
    let bond = table
        .descendants()
        .find(|n| n.has_tag_name("b"))
        .expect("the bond under the box");
    let fill = table
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .find(|n| n.attribute("FillType") == Some("Solid"))
        .expect("the box's fill curve");
    let text = table
        .descendants()
        .find(|n| {
            n.has_tag_name("t")
                && n.descendants()
                    .any(|d| d.has_tag_name("s") && d.text() == Some("nuevo label"))
        })
        .expect("the caption");
    assert!(
        stacking_z(&fill) > stacking_z(&bond),
        "{} against {}",
        stacking_z(&fill),
        stacking_z(&bond)
    );
    // Directly beneath the caption: no other object stacks between them.
    let layers = stacked_layers(&xml);
    let box_rank = layers
        .iter()
        .position(|&z| z == stacking_z(&fill))
        .expect("the box's layer");
    let text_rank = layers
        .iter()
        .position(|&z| z == stacking_z(&text))
        .expect("the caption's layer");
    assert_eq!(text_rank, box_rank + 1, "{layers:?}");
}

#[test]
fn two_overlapping_captions_keep_the_scene_box_then_text_order() {
    // The canvas draws annotation 0's box, then its glyphs, then annotation
    // 1's box, then its glyphs. The export must stack in that order.
    let mut document = Document::default();
    let style = || GraphicStyle {
        fill: Some(FILL),
        width_pt: 0.,
        ..Default::default()
    };
    document
        .annotations
        .push(caption(7, 0., Some(background(style(), 5.))));
    document
        .annotations
        .push(caption(8, 0., Some(background(style(), 5.))));
    let xml = write(&document, Options::default()).unwrap();
    let table = tree(&xml);
    // Both boxes and both captions sit at the same place, so document order
    // is the only order the two annotations keep apart.
    let boxes: Vec<usize> = table
        .descendants()
        .filter(|n| n.has_tag_name("curve") && n.attribute("FillType") == Some("Solid"))
        .map(|n| stacking_z(&n))
        .collect();
    let texts: Vec<usize> = table
        .descendants()
        .filter(|n| n.has_tag_name("t"))
        .map(|n| stacking_z(&n))
        .collect();
    assert_eq!(boxes.len(), 2, "{xml}");
    assert_eq!(texts.len(), 2, "{xml}");
    assert!(
        boxes[0] < texts[0] && texts[0] < boxes[1] && boxes[1] < texts[1],
        "{boxes:?} against {texts:?}"
    );
}

/// The colortable's rgb per stored color id: ids follow the table's order
/// from 2.
fn color_table(xml: &str) -> HashMap<String, [u8; 3]> {
    tree(xml)
        .descendants()
        .filter(|n| n.has_tag_name("color"))
        .enumerate()
        .map(|(index, node)| {
            let channels = ["r", "g", "b"].map(|key| {
                node.attribute(key)
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
                    .mul_add(255., 0.5) as u8
            });
            ((index + 2).to_string(), channels)
        })
        .collect()
}

/// Every curve's paint, in document order: fill type, curve type, line
/// type, line width and the color's rgb. Geometry, Z and grouping are
/// deliberately left out.
fn curve_paint(xml: &str) -> Vec<(String, String, String, String, [u8; 3])> {
    let table = color_table(xml);
    tree(xml)
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .map(|n| {
            let attribute = |key: &str| n.attribute(key).unwrap().to_owned();
            (
                attribute("FillType"),
                attribute("CurveType"),
                attribute("LineType"),
                attribute("LineWidth"),
                table[n.attribute("color").unwrap()],
            )
        })
        .collect()
}

#[test]
fn a_rotated_shadowed_background_casts_a_grey_shadow_curve() {
    // ChemDraw draws no shadow on curves, so the rotated box's shadow
    // travels as its own grey curve, the part a drawn rectangle exports.
    let a = caption(
        7,
        30.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                effects: Effects {
                    shadow_pt: Some(4.),
                    ..Default::default()
                },
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a);
    // The turn keeps curves: no native shape carries the shadow.
    assert!(
        !tree(&xml)
            .descendants()
            .any(|n| n.has_tag_name("graphic") && n.attribute("GraphicType").is_some()),
        "{xml}"
    );
    let table = tree(&xml);
    let curves: Vec<_> = table
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .collect();
    assert_eq!(curves.len(), 2, "{xml}");
    // The grey shadow shape goes first: filled, closed, in the shadow grey.
    let shadow = &curves[0];
    assert_eq!(shadow.attribute("FillType"), Some("Solid"), "{xml}");
    assert_eq!(shadow.attribute("Closed"), Some("yes"), "{xml}");
    assert_eq!(
        shadow.attribute("color"),
        Some(color_id(&xml, crate::graphics::SHADOW_RGB).as_str()),
        "{xml}"
    );
    // The box's own fill follows.
    assert_eq!(
        curves[1].attribute("color"),
        Some(color_id(&xml, [220, 230, 240]).as_str()),
        "{xml}"
    );
    // The shadow is the box's outline moved by one constant offset, the
    // shadow's own offset in the box's turned frame.
    let points = |n: &roxmltree::Node<'_, '_>| -> Vec<f64> {
        n.attribute("CurvePoints")
            .unwrap()
            .split_whitespace()
            .map(|part| part.parse().unwrap())
            .collect()
    };
    let (shadow_points, box_points) = (points(shadow), points(&curves[1]));
    assert_eq!(shadow_points.len(), box_points.len(), "{xml}");
    let (dx, dy) = (
        shadow_points[0] - box_points[0],
        shadow_points[1] - box_points[1],
    );
    assert!(dx.abs() > 1e-6 || dy.abs() > 1e-6, "no shadow offset");
    for (shadow, box_) in shadow_points.chunks(2).zip(box_points.chunks(2)) {
        assert!(
            (shadow[0] - box_[0] - dx).abs() < 1e-4 && (shadow[1] - box_[1] - dy).abs() < 1e-4,
            "{shadow_points:?} against {box_points:?}"
        );
    }
}

#[test]
fn a_rotated_shaded_background_marks_its_fill_shaded() {
    // A drawn rectangle's shaded closed fill travels as CurveType 257 with
    // FillType "Shaded"; the rotated box's fill must too.
    let a = caption(
        7,
        30.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                effects: Effects {
                    shaded: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            5.,
        )),
    );
    let xml = exported(a);
    let table = tree(&xml);
    let curves: Vec<_> = table
        .descendants()
        .filter(|n| n.has_tag_name("curve"))
        .collect();
    assert_eq!(curves.len(), 1, "{xml}");
    assert_eq!(curves[0].attribute("CurveType"), Some("257"), "{xml}");
    assert_eq!(curves[0].attribute("FillType"), Some("Shaded"), "{xml}");
}

#[test]
fn a_rotated_background_with_effects_exports_the_drawn_rectangle_curves() {
    // For the same style, the background box's curves are the drawn
    // rectangle's curves: a grey shadow, a shaded fill and the outline.
    let style = GraphicStyle {
        fill: Some(FILL),
        stroke: STROKE,
        width_pt: 1.0,
        effects: Effects {
            shadow_pt: Some(4.),
            shaded: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let box_xml = exported(caption(7, 30., Some(background(style.clone(), 5.))));
    // The same style drawn as its own turned rectangle.
    let mut document = Document::default();
    let mut rect = Graphic::dragged(
        3,
        GraphicKind::Rectangle,
        Point::new(0., 0.),
        Point::new(40., 25.),
        style,
        Default::default(),
        false,
    );
    rect.axis_x = rect.axis_x.turned(Point::default(), 30.);
    rect.axis_y = rect.axis_y.turned(Point::default(), 30.);
    document.graphics.push(rect);
    let paths: HashMap<u64, Vec<PathCommand>> = document
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let drawn_xml = write(
        &document,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let (drawn, box_) = (curve_paint(&drawn_xml), curve_paint(&box_xml));
    assert_eq!(drawn.len(), 3, "{drawn_xml}");
    assert_eq!(box_, drawn, "{box_xml}");
    // The three curves are the shadow, the shaded fill and the outline.
    assert_eq!(drawn[0].4, crate::graphics::SHADOW_RGB);
    assert_eq!(drawn[1].4, [220, 230, 240]);
    assert_eq!(drawn[1].1, "257");
    assert_eq!(drawn[1].0, "Shaded");
    assert_eq!(drawn[2].4, [128, 0, 128]);
}

/// A foreground rectangle (layer >= 0) filled with the given color.
fn foreground_rectangle(id: u64, fill: Color) -> Graphic {
    let mut rect = Graphic::dragged(
        id,
        GraphicKind::Rectangle,
        Point::new(0., 0.),
        Point::new(30., 30.),
        GraphicStyle {
            fill: Some(fill),
            ..Default::default()
        },
        Default::default(),
        false,
    );
    rect.layer = 0;
    rect
}

#[test]
fn a_plain_caption_after_a_boxed_one_rises_above_the_earlier_box() {
    // The canvas paints a plain caption's glyphs after an earlier caption's
    // box when it follows one in document order, so the export lifts it
    // into the band between the two boxed pairs instead of leaving it under
    // the first box; the foreground graphics still rank above the whole
    // band.
    const SECOND_FILL: Color = Color::Custom([230, 240, 220]);
    let mut document = Document::default();
    let mut first = caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    first.text = "boxed label".into();
    document.annotations.push(first);
    let mut plain = caption(
        8,
        0.,
        Some(background(
            GraphicStyle {
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    plain.text = "plain label".into();
    document.annotations.push(plain);
    let mut third = caption(
        9,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(SECOND_FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    third.text = "third label".into();
    document.annotations.push(third);
    document
        .graphics
        .push(foreground_rectangle(3, Color::Custom([0, 200, 0])));
    let paths: HashMap<u64, Vec<PathCommand>> = document
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let xml = write(
        &document,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let table = tree(&xml);
    let text_z = |label: &str| {
        stacking_z(
            &table
                .descendants()
                .find(|n| {
                    n.has_tag_name("t")
                        && n.descendants()
                            .any(|d| d.has_tag_name("s") && d.text() == Some(label))
                })
                .unwrap_or_else(|| panic!("the {label} caption")),
        )
    };
    let fill_z = |rgb: [u8; 3]| {
        stacking_z(
            &table
                .descendants()
                .find(|n| {
                    n.has_tag_name("curve")
                        && n.attribute("FillType") == Some("Solid")
                        && n.attribute("color") == Some(color_id(&xml, rgb).as_str())
                })
                .unwrap_or_else(|| panic!("the fill curve of {rgb:?}")),
        )
    };
    let rect_z = stacking_z(
        &table
            .descendants()
            .find(|n| {
                n.has_tag_name("curve")
                    && n.attribute("color") == Some(color_id(&xml, [0, 200, 0]).as_str())
            })
            .expect("the foreground rectangle's curve"),
    );
    let (box0, text0) = (fill_z([220, 230, 240]), text_z("boxed label"));
    let (text1, box2, text2) = (
        text_z("plain label"),
        fill_z([230, 240, 220]),
        text_z("third label"),
    );
    assert!(
        box0 < text0 && text0 < text1 && text1 < box2 && box2 < text2 && text2 < rect_z,
        "box {box0} < text {text0} < plain {text1} < box {box2} < text {text2} < rect {rect_z}"
    );
}

#[test]
fn a_painted_background_band_stays_below_a_foreground_rectangle() {
    // The canvas paints foreground graphics over every caption, so the
    // rectangle ranks above the caption's text, which ranks above its own
    // box, which still ranks above the bond it covers.
    let mut document = Document::default();
    let first = document.add_atom("C", Point::new(0., 20.));
    let second = document.add_atom("C", Point::new(60., 20.));
    document.add_bond(first, second, 1, "plain");
    document
        .graphics
        .push(foreground_rectangle(3, Color::Custom([0, 200, 0])));
    document.annotations.push(caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    ));
    let paths: HashMap<u64, Vec<PathCommand>> = document
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let xml = write(
        &document,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let table = tree(&xml);
    let bond = table
        .descendants()
        .find(|n| n.has_tag_name("b"))
        .expect("the bond under the box");
    let text = table
        .descendants()
        .find(|n| {
            n.has_tag_name("t")
                && n.descendants()
                    .any(|d| d.has_tag_name("s") && d.text() == Some("nuevo label"))
        })
        .expect("the caption");
    let box_z = stacking_z(
        &table
            .descendants()
            .find(|n| {
                n.has_tag_name("curve")
                    && n.attribute("FillType") == Some("Solid")
                    && n.attribute("color") == Some(color_id(&xml, [220, 230, 240]).as_str())
            })
            .expect("the box's fill curve"),
    );
    let rect_z = stacking_z(
        &table
            .descendants()
            .find(|n| {
                n.has_tag_name("curve")
                    && n.attribute("color") == Some(color_id(&xml, [0, 200, 0]).as_str())
            })
            .expect("the foreground rectangle's fill curve"),
    );
    assert!(
        rect_z > stacking_z(&text) && stacking_z(&text) > box_z && box_z > stacking_z(&bond),
        "rect {rect_z} against text {} against box {box_z} against bond {}",
        stacking_z(&text),
        stacking_z(&bond)
    );
}

#[test]
fn a_plain_caption_before_every_box_stays_below_the_band() {
    // A plain caption BEFORE every boxed one needs no slot: it already
    // keeps the middle layer beneath the band, the annotated pair takes
    // the band's box-then-text slots, and the foreground graphics still
    // rank above the whole band. A plain caption AFTER a boxed pair rises
    // instead — the next test pins that.
    let mut document = Document::default();
    let mut plain = caption(
        8,
        0.,
        Some(background(
            GraphicStyle {
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    plain.text = "plain label".into();
    let mut annotated = caption(
        7,
        0.,
        Some(background(
            GraphicStyle {
                fill: Some(FILL),
                width_pt: 0.,
                ..Default::default()
            },
            5.,
        )),
    );
    annotated.text = "boxed label".into();
    document.annotations.push(plain);
    document.annotations.push(annotated);
    document
        .graphics
        .push(foreground_rectangle(3, Color::Custom([0, 200, 0])));
    let paths: HashMap<u64, Vec<PathCommand>> = document
        .graphics
        .iter()
        .map(|g| (g.id, g.commands()))
        .collect();
    let xml = write(
        &document,
        Options {
            graphic_paths: Some(&paths),
            ..Default::default()
        },
    )
    .unwrap();
    let table = tree(&xml);
    let text_z = |text: &str| {
        stacking_z(
            &table
                .descendants()
                .find(|n| {
                    n.has_tag_name("t")
                        && n.descendants()
                            .any(|d| d.has_tag_name("s") && d.text() == Some(text))
                })
                .unwrap(),
        )
    };
    let box_z = stacking_z(
        &table
            .descendants()
            .find(|n| {
                n.has_tag_name("curve")
                    && n.attribute("FillType") == Some("Solid")
                    && n.attribute("color") == Some(color_id(&xml, [220, 230, 240]).as_str())
            })
            .expect("the box's fill curve"),
    );
    let rect_z = stacking_z(
        &table
            .descendants()
            .find(|n| {
                n.has_tag_name("curve")
                    && n.attribute("color") == Some(color_id(&xml, [0, 200, 0]).as_str())
            })
            .expect("the foreground rectangle's fill curve"),
    );
    assert!(
        text_z("plain label") < box_z
            && box_z < text_z("boxed label")
            && text_z("boxed label") < rect_z,
        "plain {} against box {box_z} against boxed {} against rect {rect_z}",
        text_z("plain label"),
        text_z("boxed label")
    );
}

#[test]
fn a_group_owns_native_and_single_curve_boxes_below_their_captions() {
    let mut doc = Document::default();
    let mut style = GraphicStyle {
        stroke: FILL,
        fill: Some(FILL),
        width_pt: 0.,
        ..Default::default()
    };
    style.effects.shadow_pt = Some(3.);
    let native = caption(1, 0., Some(background(style.clone(), 4.)));
    style.effects.shadow_pt = None;
    let mut curve = caption(2, 0., Some(background(style, 4.)));
    curve.position.y += 80.;
    let mut plain = caption(3, 0., None);
    plain.position.y += 160.;
    doc.annotations.extend([native, curve, plain]);
    doc.groups.push(crate::grouping::Group {
        id: 4,
        members: vec![1, 2, 3],
        integral: true,
        layout: None,
    });
    doc.validate().unwrap();
    let xml = write(&doc, Options::default()).unwrap();
    let binary = crate::exchange::to_cdx(&xml).unwrap();
    for source in [xml, crate::exchange::from_cdx(&binary).unwrap()] {
        let tree = tree(&source);
        let group = tree
            .descendants()
            .find(|n| n.has_tag_name("group"))
            .unwrap();
        let mut parts: Vec<_> = group.children().filter(|n| n.is_element()).collect();
        parts.sort_by_key(stacking_z);
        let layers: Vec<_> = parts.iter().map(|n| n.tag_name().name()).collect();
        assert_eq!(layers, ["graphic", "t", "curve", "t", "t"], "{source}");
    }
}

#[test]
fn a_table_cell_owns_the_whole_rotated_box_including_its_shadow() {
    use crate::graphics::table::{Cell, Table};
    let mut doc = Document::default();
    let style = GraphicStyle {
        stroke: STROKE,
        fill: Some(FILL),
        width_pt: 0.8,
        effects: Effects {
            shadow_pt: Some(3.),
            ..Default::default()
        },
        ..Default::default()
    };
    doc.annotations
        .push(caption(1, 20., Some(background(style, 6.))));
    let mut table = Graphic::dragged(
        2,
        GraphicKind::Table,
        Point::new(0., 10.),
        Point::new(240., 110.),
        Default::default(),
        Default::default(),
        false,
    );
    table.table = Some(Box::new(Table {
        cells: vec![Cell {
            id: 1,
            lo: Point::default(),
            hi: Point::new(1., 1.),
            members: vec![1],
            borders: vec![],
        }],
    }));
    doc.graphics.push(table);
    doc.validate().unwrap();
    let xml = write(&doc, Options::default()).unwrap();
    let binary = crate::exchange::to_cdx(&xml).unwrap();
    for source in [xml, crate::exchange::from_cdx(&binary).unwrap()] {
        let tree = tree(&source);
        let text = tree.descendants().find(|n| n.has_tag_name("t")).unwrap();
        let cell = text.parent().unwrap();
        assert!(cell.has_tag_name("page") && cell.has_attribute("BoundsInParent"));
        let box_group = cell
            .children()
            .find(|n| n.has_tag_name("group"))
            .expect("box in caption cell");
        let curves: Vec<_> = box_group
            .children()
            .filter(|n| n.has_tag_name("curve"))
            .collect();
        assert_eq!(curves.len(), 3, "{source}");
        assert!(curves.iter().all(|n| stacking_z(n) < stacking_z(&text)));
        assert_eq!(
            tree.descendants()
                .filter(|n| n.has_tag_name("curve"))
                .count(),
            3
        );
    }
}

#[test]
fn cell_text_and_its_box_share_the_wrapped_canvas_geometry() {
    use crate::graphics::table::{Cell, Table};
    for (angle, width, text) in [
        (0., 108., "alpha alpha alpha alpha alpha"),
        (20., 108., "hexamethylphosphoramide"),
        (0., 34., "ATP"),
    ] {
        let mut doc = Document::default();
        let style = GraphicStyle {
            fill: Some(FILL),
            width_pt: 0.,
            ..Default::default()
        };
        let mut a = caption(1, angle, Some(background(style, 2.)));
        a.text = text.into();
        a.format.alignment = crate::typography::TextAlign::Center;
        let mut table = Graphic::dragged(
            2,
            GraphicKind::Table,
            Point::default(),
            Point::new(width, 320.),
            Default::default(),
            Default::default(),
            false,
        );
        let cell = Cell {
            id: 1,
            lo: Point::default(),
            hi: Point::new(1., 1.),
            members: vec![1],
            borders: vec![],
        };
        let frame = cell.frame(&table).unwrap();
        let layout = crate::scene::table_annotation_layout(&a, frame);
        assert!(layout.height > 2. * a.size().1);
        let scale = crate::style::DEFAULT.points_per_world();
        let w = layout.width * scale;
        let h = layout.height * scale;
        let centre = a.position.offset(layout.width / 2., layout.height / 2.);
        let pivot = Point::new(centre.x * scale, centre.y * scale);
        table.table = Some(Box::new(Table { cells: vec![cell] }));
        doc.graphics.push(table);
        doc.annotations.push(a);
        let stored = metrics(&doc);
        for text_layout in [None, Some(&stored)] {
            let xml = write(
                &doc,
                Options {
                    text_layout,
                    ..Default::default()
                },
            )
            .unwrap();
            let binary = crate::exchange::to_cdx(&xml).unwrap();
            for source in [xml, crate::exchange::from_cdx(&binary).unwrap()] {
                // The cell starts at the world origin. Its page coordinates
                // are therefore the scene dimensions in points.
                let corners = curve_corners(&source);
                for dx in [-w / 2. - 2., w / 2. + 2.] {
                    for dy in [-h / 2. - 2., h / 2. + 2.] {
                        let expected = pivot.offset(dx, dy).turned(pivot, angle);
                        assert!(
                            corners
                                .iter()
                                .any(|&(x, y)| expected.distance(Point::new(x as f32, y as f32))
                                    < 0.001),
                            "missing {expected:?} in {corners:?}"
                        );
                    }
                }
                assert_eq!(
                    floats(&source, "t", "WordWrapWidth"),
                    [vec![f64::from(w.round_ties_even().max(10.))]]
                );
                let bounds = floats(&source, "t", "BoundingBox").remove(0);
                let (sin, cos) = angle.to_radians().sin_cos();
                let dx = (w * cos + h * sin) / 2.;
                let dy = (w * sin + h * cos) / 2.;
                for (actual, expected) in
                    bounds
                        .iter()
                        .zip([pivot.x - dx, pivot.y - dy, pivot.x + dx, pivot.y + dy])
                {
                    assert!((*actual - f64::from(expected)).abs() < 0.001, "{source}");
                }
            }
        }
    }
}

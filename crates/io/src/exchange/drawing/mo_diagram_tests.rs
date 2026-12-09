use super::*;
use crate::{
    document::Annotation,
    graphics::{Graphic, MoDiagram, MoPicture},
    models3d::surface::{Figure, OrbitalRef},
    orbital_levels::Column,
};
use reshiki_qcdata::Spin;

fn diagram() -> Document {
    let mut doc = Document::default();
    let molecule = doc.add_atom("C", Point::default());
    let result = "0123456789abcdef".to_owned();
    let mut mo = MoDiagram::new(
        molecule,
        result.clone(),
        vec![Column {
            spin: Spin::Alpha,
            label: String::new(),
            energies_ev: vec![-15., -10.95, -6.02, -1.],
            occupations: vec![2., 2., 0., 0.],
            occupied: Some(2),
        }],
    );
    mo.pictures.push(MoPicture {
        column: 0,
        figure: Figure {
            orbital: OrbitalRef {
                result,
                spin: Spin::Alpha,
                index: 1,
                localized: false,
            },
            iso: 0.05,
            look: Default::default(),
            snapshot: None,
        },
    });
    let id = doc.next_id();
    doc.graphics.push(Graphic::mo_diagram(
        id,
        Point::new(40., 20.),
        Point::new(360., 300.),
        mo,
        Default::default(),
    ));
    doc
}

fn scaled_diagram(font_size_pt: f32, scale: f32, angle: f32) -> Document {
    let mut doc = diagram();
    doc.drawing_style.font_size_pt = font_size_pt;
    let g = &mut doc.graphics[0];
    let (width, height) = g.mo.as_ref().unwrap().natural_size(&doc.drawing_style);
    g.axis_x = Point::new(width * scale, 0.).turned(Point::default(), angle);
    g.axis_y = Point::new(0., height * scale).turned(Point::default(), angle);
    doc
}

fn left_midpoint(a: &Annotation) -> Point {
    let (_, height) = a.size();
    a.position
        .offset(0., height / 2.)
        .turned(a.centre(), a.angle)
}

#[test]
fn a_saved_mo_diagram_keeps_its_svg_and_cdxml_bytes() {
    use crate::graphics::MoLayout;

    // Font registration mutates a shared cache. Run this test's registration
    // in its own process so concurrent layout tests see their normal fonts.
    const CHILD: &str = "RESHIKI_MO_GOLDEN_FONT_TEST";
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    crate::style::add_font(
        include_bytes!("../../../../../tests/fixtures/mo-layout/ReShikiMOFixtureSans-Regular.ttf")
            .to_vec(),
    )
    .unwrap();
    let bytes = include_bytes!("../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.rsk");
    let mut opened = Document::from_json(bytes).unwrap();
    opened.drawing_style.font_family = "ReShiki MO Fixture Sans".into();
    let saved = Document::from_json(&opened.file_json().unwrap()).unwrap();
    let svg = include_bytes!("../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.svg");
    let cdxml = include_str!("../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.cdxml");
    for reopened in [&opened, &saved] {
        assert_eq!(reopened.version, 50);
        assert_eq!(
            reopened.graphics[0].mo.as_ref().unwrap().layout,
            MoLayout::Legacy
        );
        assert_eq!(crate::export::drawing(reopened, "svg").unwrap(), svg);
        assert_eq!(write(reopened, Options::default()).unwrap(), cdxml);
    }
}

#[test]
fn grouped_mo_diagram_cdxml_preserves_each_level_label_and_bar() {
    use crate::graphics::MoLayout;

    let mut doc = Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.rsk"
    ))
    .unwrap();
    let graphic = &mut doc.graphics[0];
    let mo = graphic.mo.as_mut().unwrap();
    mo.layout = MoLayout::Grouped;
    let (w, h) = mo.natural_size(&doc.drawing_style);
    graphic.axis_x = Point::new(w, 0.);
    graphic.axis_y = Point::new(0., h);
    let (parts, labels) = graphic.mo_parts(&doc.drawing_style);
    assert_eq!(parts.iter().filter(|part| part.style.flat_caps).count(), 7);
    assert!(labels.iter().any(|label| label.text == "HOMO−2\n−10.70"));
    let xml = write(&doc, Options::default()).unwrap();
    let reopened = crate::chemistry::cdxml::import_cdxml(&xml)
        .unwrap()
        .document;
    for label in labels {
        assert!(
            reopened
                .annotations
                .iter()
                .any(|annotation| annotation.text == label.text),
            "Missing label {:?}",
            label.text
        );
    }
    let saved = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.version, crate::document::MO_GROUPED_LAYOUT);
    assert_eq!(saved.graphics, doc.graphics);
}

#[test]
fn frontier_labels_match_the_scene_in_cdxml() {
    use crate::graphics::MoLayout;

    let mut doc = Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.rsk"
    ))
    .unwrap();
    let graphic = &mut doc.graphics[0];
    graphic.mo.as_mut().unwrap().layout = MoLayout::Frontier;
    let (parts, labels) = graphic.mo_parts(&doc.drawing_style);
    assert_eq!(parts.iter().filter(|part| part.style.flat_caps).count(), 7);
    let xml = write(&doc, Options::default()).unwrap();
    let reopened = crate::chemistry::cdxml::import_cdxml(&xml)
        .unwrap()
        .document;
    let text: Vec<_> = reopened
        .annotations
        .iter()
        .map(|label| label.text.as_str())
        .collect();
    assert_eq!(
        text,
        labels
            .iter()
            .map(|label| label.text.as_str())
            .collect::<Vec<_>>()
    );
    assert!(text.contains(&"HOMO  −8.91"));
    assert!(text.contains(&"LUMO  1.63"));
    assert!(!text.iter().any(|label| label.starts_with("HOMO−")));
}

#[test]
fn mo_diagram_exports_grouped_lines_and_text_through_cdxml_and_cdx() {
    let doc = diagram();
    doc.validate().unwrap();
    let expected: Vec<_> = doc.graphics[0]
        .mo_parts(&doc.drawing_style)
        .1
        .into_iter()
        .map(|a| a.text)
        .collect();
    assert!(expected.iter().any(|text| text.contains("HOMO")));
    assert!(expected.iter().any(|text| text.contains("ΔE = 4.93 eV")));
    assert!(expected.iter().any(|text| text == "Energy (eV)"));
    // No caller-supplied vector geometry is needed for the diagram.
    let xml = write(&doc, Options::default()).unwrap();
    let decoded = crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml).unwrap()).unwrap();
    for xml in [&xml, &decoded] {
        let tree = roxmltree::Document::parse(xml).unwrap();
        let groups: Vec<_> = tree
            .descendants()
            .filter(|n| n.has_tag_name("group"))
            .collect();
        assert_eq!(groups.len(), 1);
        let group = groups[0];
        assert!(group.children().any(|n| n.has_tag_name("curve")));
        let labels: Vec<_> = group
            .children()
            .filter(|n| n.has_tag_name("t"))
            .map(|n| {
                assert_eq!(n.attribute("InterpretChemically"), Some("no"));
                n.descendants()
                    .filter(|n| n.has_tag_name("s"))
                    .filter_map(|n| n.text())
                    .collect::<String>()
            })
            .collect();
        assert_eq!(labels, expected);
        assert!(!tree.descendants().any(|n| n.has_tag_name("embeddedobject")));
    }
}

#[test]
fn wide_diagram_exports_the_axis_break_and_both_energy_bands() {
    let mut doc = diagram();
    let graphic = &mut doc.graphics[0];
    let mo = graphic.mo.as_mut().unwrap();
    mo.layout = crate::graphics::MoLayout::Legacy;
    mo.pictures.clear();
    mo.columns[0].energies_ev[0] = -560.;
    let (w, h) = mo.natural_size(&doc.drawing_style);
    graphic.axis_x = Point::new(w, 0.);
    graphic.axis_y = Point::new(0., h);
    let diagonal = |[x0, y0, x1, y1]: [f64; 4]| x0 < x1 && y0 > y1;
    let svg = crate::scene::svg(&doc);
    assert!(!svg.contains("Axis break"));
    let tree = roxmltree::Document::parse(&svg).unwrap();
    let svg_slashes = tree
        .descendants()
        .filter_map(|n| n.attribute("d"))
        .filter(|path| {
            let words: Vec<_> = path.split_whitespace().collect();
            let [x0, y0, x1, y1] = words.as_slice() else {
                return false;
            };
            let Some(x0) = x0.strip_prefix('M') else {
                return false;
            };
            let Some(x1) = x1.strip_prefix('L') else {
                return false;
            };
            diagonal([x0, y0, x1, y1].map(|s| s.parse().unwrap()))
        })
        .count();
    assert_eq!(svg_slashes, 2);
    let xml = write(&doc, Options::default()).unwrap();
    let decoded = crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml).unwrap()).unwrap();
    for xml in [&xml, &decoded] {
        assert!(!xml.contains("Axis break"));
        let tree = roxmltree::Document::parse(xml).unwrap();
        let curve_slashes = tree
            .descendants()
            .filter_map(|n| n.attribute("CurvePoints"))
            .filter(|points| {
                let coordinates: Vec<f64> = points
                    .split_whitespace()
                    .map(|s| s.parse().unwrap())
                    .collect();
                // A straight CDXML curve has six points including its controls.
                coordinates.len() == 12
                    && diagonal([
                        coordinates[0],
                        coordinates[1],
                        coordinates[10],
                        coordinates[11],
                    ])
            })
            .count();
        assert_eq!(curve_slashes, 2);
        for name in ["HOMO−1  −560.00 eV", "LUMO  −6.02 eV"] {
            assert!(
                tree.descendants().any(|node| node.text() == Some(name)),
                "missing {name} from exported diagram"
            );
        }
    }
}

#[test]
fn resized_mo_diagram_labels_roundtrip_through_the_strict_cdxml_and_cdx_reader() {
    // A default diagram at 40% and a natural-size 4 pt diagram both have
    // 3.28 pt tick labels. An enlarged, turned diagram also exercises the
    // upper limit and the new box placement about its row's anchor.
    for (font, scale, angle) in [(10., 0.4, 0.), (4., 1., 0.), (10., 20., 37.)] {
        let doc = scaled_diagram(font, scale, angle);
        doc.validate().unwrap();
        let expected = doc.graphics[0].mo_parts(&doc.drawing_style).1;
        assert!(
            expected
                .iter()
                .any(|a| !(4. ..=144.).contains(&a.format.style.size_pt))
        );
        let xml = write(&doc, Options::default()).unwrap();
        let decoded = crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml).unwrap()).unwrap();
        for (format, xml) in [("cdxml", &xml), ("cdx", &decoded)] {
            // This entry point does not apply the app importer's text-size
            // approximation, so an unsupported exported size fails here.
            let back = crate::chemistry::cdxml::import_cdxml(xml)
                .unwrap_or_else(|error| panic!("{format}, {font} pt at {scale}: {error}"))
                .document;
            back.validate().unwrap();
            assert_eq!(back.annotations.len(), expected.len());
            let atom = back.atoms[0].position;
            for (source, actual) in expected.iter().zip(&back.annotations) {
                assert_eq!(actual.text, source.text, "{format}");
                assert!(
                    (actual.format.style.size_pt - source.format.style.size_pt.clamp(4., 144.))
                        .abs()
                        < 0.026,
                    "{format}: {}",
                    source.text
                );
                let actual = left_midpoint(actual).offset(-atom.x, -atom.y);
                let expected = left_midpoint(source)
                    .offset(-doc.atoms[0].position.x, -doc.atoms[0].position.y);
                assert!(
                    actual.distance(expected) < 0.1,
                    "{format}: {} moved from {expected:?} to {actual:?}",
                    source.text
                );
            }
        }
        // Only the export approximation changes; the source diagram still
        // uses its original generated font sizes.
        assert_eq!(doc.graphics[0].mo_parts(&doc.drawing_style).1, expected);
    }
}

#[test]
fn mo_diagram_size_approximation_notice_reaches_editable_files_and_clipboard() {
    use crate::engine::export_notices::{Route, notices};
    let doc = scaled_diagram(10., 0.4, 0.);
    let notice = mo_diagram_export_notice(&doc).unwrap();
    assert!(notice.contains(MO_DIAGRAM_TEXT_SIZE_NOTICE));
    for format in ["cdxml", "cdx"] {
        let warnings = notices(
            &doc,
            format,
            Route::Prepared {
                source: &doc,
                figure_only: false,
            },
        );
        assert!(warnings.contains(&notice), "{format}");
    }
    let (_, warnings) = write_clipboard(&doc).unwrap();
    assert!(warnings.contains(&notice));
}

#[test]
fn mo_diagram_loss_notice_reaches_editable_files_and_clipboard() {
    use crate::engine::export_notices::{Route, notices};
    let doc = scaled_diagram(10., 1., 0.);
    for format in ["cdxml", "cdx", "mol"] {
        let warnings = notices(
            &doc,
            format,
            Route::Prepared {
                source: &doc,
                figure_only: false,
            },
        );
        assert_eq!(
            warnings.iter().any(|w| w == MO_DIAGRAM_EXPORT_NOTICE),
            format != "mol"
        );
    }
    let (_, warnings) = write_clipboard(&doc).unwrap();
    assert!(warnings.iter().any(|w| w == MO_DIAGRAM_EXPORT_NOTICE));
    assert!(mo_diagram_export_notice(&Document::default()).is_none());
}

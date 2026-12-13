// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use reshiki::{
    models3d::surface::volume::{Field, FieldData, Kind, Lattice},
    qcdata::Frame,
};
use std::sync::Arc;

const FRONT: [f32; 4] = [1., 0., 0., 0.];

fn molecule() -> Frame {
    Frame {
        numbers: vec![6, 8],
        positions_angstrom: vec![[-0.6, 0., 0.], [0.6, 0., 0.]],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    }
}

#[test]
fn contact_surface_and_plots_retain_native_paths_and_units() {
    let field = |kind, values| {
        Arc::new(
            Field::try_from(FieldData {
                kind,
                label: "Test".into(),
                lattice: Lattice {
                    size: [3; 3],
                    origin: [-1., -1., 0.],
                    axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                },
                values,
            })
            .unwrap(),
        )
    };
    let source = reshiki::calculation_stereo::drawing(&molecule()).unwrap().0;
    for igm in [false, true] {
        let surface = super::super::Surface::new(
            &molecule(),
            field(
                Kind::Gradient,
                (0..27).map(|i| if i == 13 { 1. } else { 0. }).collect(),
            ),
            0.5,
            Some(field(Kind::Scalar, vec![-LIMIT; 27])),
        )
        .unwrap();
        let data = Data::Contacts {
            surface,
            scatter: vec![[-LIMIT, 0.], [0., 0.03], [LIMIT, 0.04]],
            igm,
            source: String::new(),
        };
        let mut doc = diagram(0, FRONT, &data, None, &source).unwrap();
        doc.validate().unwrap();
        doc.group_selection(&doc.all_ids()).unwrap();
        let file = Document::from_json(&doc.file_json().unwrap()).unwrap();
        assert_eq!(file.groups.len(), 1);
        assert!(file.models[0].volume.as_ref().unwrap().is_contact());
        assert!(
            file.atoms
                .iter()
                .all(|a| a.purpose == Purpose::Illustration)
        );
        let ink = models3d::primitives(&file);
        assert!(
            ink.iter()
                .any(|p| matches!(p,reshiki::scene::Primitive::Surface { groups }
            if groups.iter().flat_map(|g| &g.fills).any(|f| f.color[2] > f.color[0])))
        );
        assert!(file.annotations.iter().any(|a| a.text == SIGNED));
        let graph = plot(&data, &Document::default()).unwrap();
        graph.validate().unwrap();
        assert!(graph.annotations.iter().any(|a| a.text == SIGNED));
        assert!(graph.annotations.iter().any(|a| a.angle == -90.
            && if igm {
                a.text.contains("e/bohr⁴")
            } else {
                a.text.contains("gradient")
            }));
        for value in [-LIMIT, 0., LIMIT] {
            assert!(
                graph
                    .graphics
                    .iter()
                    .any(|g| g.style.stroke.rgb() == contact_color(&Palette::of(&graph), value))
            );
        }
    }
}

#[test]
fn selected_critical_point_and_path_rotate_with_the_atoms() {
    let data = Data::Topology {
        points: vec![CriticalPoint {
            kind: CriticalKind::Bond,
            position: [0.; 3],
            density: 0.2,
            laplacian: -0.5,
            ellipticity: Some(0.),
            energy: None,
            path: vec![[-0.5, 0., 0.], [0.; 3], [0.5, 0., 0.]],
        }],
        source: String::new(),
    };
    let mut source = reshiki::calculation_stereo::drawing(&molecule()).unwrap().0;
    source.models[0].perspective = 0.5;
    let original = diagram(0, FRONT, &data, None, &source).unwrap();
    let turned = diagram(0, [0.70710677, 0., 0., 0.70710677], &data, Some(0), &source).unwrap();
    turned.validate().unwrap();
    assert_eq!(turned.graphics.len(), original.graphics.len() + 1);
    assert!(turned.annotations.iter().any(|a| a.text == "1"));
    let path = turned.graphics.iter().find(|g| g.path.len() == 3).unwrap();
    assert_eq!(path.style.pattern, reshiki::graphics::LinePattern::Dashed);
    let [Move(a), Line(_), Line(b)] = path.path.as_slice() else {
        panic!()
    };
    assert!((a.x - b.x).abs() < 1e-4 && a.y > b.y);
    let expected =
        models3d::project(&turned, &turned.models[0], &[[-0.5, 0., 0.], [0.5, 0., 0.]]).unwrap();
    assert_eq!(expected, [*a, *b]);
}

#[test]
fn current_projection_preserves_sign_and_out_of_plane_field() {
    let data = Data::Current {
        data: current::Data {
            scalar: None,
            arrows: vec![current::Arrow {
                position: [0.; 3],
                vector: [0., -2., 0.],
            }],
            axis: current::Axis::Z,
        },
        surface: None,
        iso: 0.05,
    };
    let source = reshiki::calculation_stereo::drawing(&molecule()).unwrap().0;
    let doc = diagram(0, FRONT, &data, None, &source).unwrap();
    doc.validate().unwrap();
    assert!(doc.annotations.iter().any(|a| a.text == "B₀ (+Z)"));
    let arrows: Vec<_> = doc.graphics.iter().filter(|g| g.heads.is_some()).collect();
    assert_eq!(arrows.len(), 1);
    let [Move(p), Line(q)] = arrows[0].path.as_slice() else {
        panic!()
    };
    assert!(q.y > p.y);
}

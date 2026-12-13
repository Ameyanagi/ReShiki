// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use reshiki::models3d::surface::mesh::EspSamples;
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
    let mesh = Arc::new(Mesh {
        positions: vec![[-0.2, 0., 0.], [0.2, 0., 0.], [0., 0.4, 0.]],
        normals: vec![[0., 0., 1.]; 3],
        triangles: vec![[0, 1, 2]],
        positive: vec![true],
        esp: Some(EspSamples {
            values: vec![-LIMIT; 3],
            limit: LIMIT,
        }),
        ..Default::default()
    });
    for igm in [false, true] {
        let data = Data::Contacts {
            mesh: Arc::clone(&mesh),
            scatter: vec![[-LIMIT, 0.], [0., 0.03], [LIMIT, 0.04]],
            igm,
            source: String::new(),
        };
        let mut doc = diagram(&molecule(), FRONT, &data, None, &Document::default()).unwrap();
        doc.validate().unwrap();
        doc.group_selection(&doc.all_ids()).unwrap();
        let file = Document::from_json(&doc.file_json().unwrap()).unwrap();
        assert_eq!(file.groups.len(), 1);
        let face = file
            .graphics
            .iter()
            .find(|g| g.style.effects.opacity.is_some() && g.style.fill.is_some())
            .unwrap();
        assert!(face.is_fill_only_path());
        let [r, g, b] = face.style.fill.unwrap().rgb();
        assert!(b > g && b > r);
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
            path: vec![[-0.5, 0., 0.], [0.; 3], [0.5, 0., 0.]],
        }],
        source: String::new(),
    };
    let original = diagram(&molecule(), FRONT, &data, None, &Document::default()).unwrap();
    let turned = diagram(
        &molecule(),
        [1., 0., 0., 1.],
        &data,
        Some(0),
        &Document::default(),
    )
    .unwrap();
    turned.validate().unwrap();
    assert_eq!(turned.graphics.len(), original.graphics.len() + 1);
    assert!(turned.annotations.iter().any(|a| a.text == "1"));
    let path = turned.graphics.iter().find(|g| g.path.len() == 3).unwrap();
    let [Move(a), Line(_), Line(b)] = path.path.as_slice() else {
        panic!()
    };
    assert!((a.x - b.x).abs() < 1e-4 && a.y > b.y);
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
        mesh: None,
        iso: 0.05,
    };
    let doc = diagram(&molecule(), FRONT, &data, None, &Document::default()).unwrap();
    doc.validate().unwrap();
    assert!(doc.annotations.iter().any(|a| a.text == "B (+Z)"));
    let arrows: Vec<_> = doc.graphics.iter().filter(|g| g.heads.is_some()).collect();
    assert_eq!(arrows.len(), 1);
    let [Move(p), Line(q)] = arrows[0].path.as_slice() else {
        panic!()
    };
    assert!(q.y > p.y);
}

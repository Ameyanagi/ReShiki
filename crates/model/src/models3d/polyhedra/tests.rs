use super::*;
use crate::{
    document::Point,
    models3d::{Cell, ForceField, Placed, Polyhedra, View, shown_sites},
};

fn crystal(sites: &[(&str, [f32; 3])], vectors: [[f32; 3]; 3]) -> (Document, Model3d) {
    let mut doc = Document::default();
    let mut atoms = Vec::new();
    for &(name, xyz) in sites {
        let id = doc.add_atom(name, Point::new(xyz[0] * 40., xyz[1] * 40.));
        atoms.push(Placed { id, xyz });
    }
    let cell = Cell {
        vectors,
        crossing: vec![],
    };
    let model = Model3d::new(&doc, atoms, vec![], ForceField::default()).with_cell(
        &doc,
        Some(cell),
        vec![],
    );
    (doc, model)
}

fn closed(shell: &Polyhedron, center: [f32; 3]) {
    let mut edges = HashSet::new();
    for face in &shell.faces {
        let p = |i: usize| shell.corners[face[i]].position;
        let normal = cross(sub(p(1), p(0)), sub(p(2), p(0)));
        assert!(dot(normal, sub(p(0), center)) > 0.);
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            assert!(edges.insert((a, b)));
        }
    }
    assert!(edges.iter().all(|&(a, b)| edges.contains(&(b, a))));
    let vertices: HashSet<_> = shell.faces.iter().flatten().collect();
    assert_eq!(vertices.len() + shell.faces.len(), edges.len() / 2 + 2);
}

#[test]
fn cube_faces_omit_interior_and_collinear_neighbours() {
    let mut sites = vec![("Ti", [0.; 3]), ("O", [1.2, 0., 0.]), ("O", [1.2, 1.2, 0.])];
    for x in [-1.2, 1.2] {
        for y in [-1.2, 1.2] {
            for z in [-1.2, 1.2] {
                sites.push(("O", [x, y, z]));
            }
        }
    }
    let (doc, model) = crystal(&sites, [[8., 0., 0.], [0., 8., 0.], [0., 0., 8.]]);
    let shell = geometry(&doc, &model, None).pop().unwrap();
    assert_eq!(shell.corners.len(), 10);
    assert_eq!(shell.faces.len(), 6);
    for face in &shell.faces {
        assert_eq!(face.len(), 4);
        assert!(
            face.iter()
                .all(|&i| shell.corners[i].position.map(f32::abs) == [1.2; 3])
        );
    }
    closed(&shell, [0.; 3]);
}

#[test]
fn rear_face_of_a_distorted_tetrahedron_can_have_a_nearer_centroid() {
    let (doc, mut model) = crystal(
        &[
            ("Ti", [4.; 3]),
            ("O", [3., 3.5, 4.9]),
            ("O", [5., 3.5, 4.9]),
            ("O", [4., 5.5, 2.1]),
            ("O", [4., 3.75, 3.]),
        ],
        [[8., 0., 0.], [0., 8., 0.], [0., 0., 8.]],
    );
    // The last oxygen projects strictly inside the front triangle, but
    // replacing its low vertex (z=2.1) with that oxygen raises the mean z.
    model.rotation = [1., 0., 0., 0.];
    model.perspective = 0.;
    let depths = |model: &Model3d| {
        let view = View::new(&doc, model).unwrap();
        let mut depths = vec![];
        view.shells
            .as_ref()
            .unwrap()
            .faces(&view, model, |_, z, _| depths.push(z));
        depths
    };
    model.polyhedra = Polyhedra::Only;
    let front = depths(&model);
    assert_eq!(front.len(), 1);
    assert!((front[0] + 0.1 / 3.).abs() < 1e-5);
    model.polyhedra = Polyhedra::WithAtoms;
    let all = depths(&model);
    assert_eq!(all.len(), 4);
    assert!(all.iter().any(|&z| z > front[0]));
}

#[test]
fn perovskite_keeps_the_whole_tio6_shell_at_boundaries_and_merges_sro12_faces() {
    let (mut doc, mut model) = crystal(
        &[
            ("Ti", [0.; 3]),
            ("Sr", [1.95; 3]),
            ("O", [1.95, 0., 0.]),
            ("O", [0., 1.95, 0.]),
            ("O", [0., 0., 1.95]),
        ],
        [[3.9, 0., 0.], [0., 3.9, 0.], [0., 0., 3.9]],
    );
    let ti = model.atoms[0].id;
    // The drawing's partial Ti-O topology gives no Sr-O neighbours.
    for (axis, oxygen) in model.atoms[2..].iter().enumerate() {
        doc.add_bond(ti, oxygen.id, 1, "plain");
        let mut image = [0; 3];
        image[axis] = -1;
        model.cell.as_mut().unwrap().crossing.push(Crossing {
            a: ti,
            b: oxygen.id,
            image,
            order: 1,
        });
    }
    doc.add_atom("Au", Point::default());
    assert_eq!(elements(&doc, &model), ["O", "Sr", "Ti"]);
    let shells = geometry(&doc, &model, None);
    assert_eq!(shells.len(), 2);
    let titanium = &shells[0];
    assert_eq!(titanium.center, ti);
    assert_eq!((titanium.corners.len(), titanium.faces.len()), (6, 8));
    closed(titanium, [0.; 3]);
    for oxygen in &model.atoms[2..] {
        assert_eq!(
            titanium
                .corners
                .iter()
                .filter(|p| p.atom == oxygen.id)
                .count(),
            2
        );
    }
    let sr = &shells[1];
    assert_eq!(sr.corners.len(), 12);
    assert_eq!(sr.faces.iter().filter(|face| face.len() == 4).count(), 6);
    assert_eq!(sr.faces.iter().filter(|face| face.len() == 3).count(), 8);
    closed(sr, [1.95; 3]);
    assert!(geometry(&doc, &model, Some(&[])).is_empty());
    model.repeat = [2, 1, 1];
    assert_eq!(
        geometry(&doc, &model, Some(&["Ti".into()])),
        std::slice::from_ref(titanium)
    );
    let shown: HashSet<_> = shown_sites(&doc, &model).into_iter().collect();
    assert!(shown.contains(&(ti, [2, 1, 1])));
    let far = titanium
        .corners
        .iter()
        .find(|p| p.position[0] > 1.)
        .unwrap();
    let copy = [2, 1, 1];
    assert!(!shown.contains(&(far.atom, zip3(far.image, copy, |a, b| a + b))));
    let shift = model.cell.as_ref().unwrap().at(copy.map(|x| x as f32));
    assert!((far.position[0] + shift[0] - 9.75).abs() < 1e-5);
}

#[test]
fn skew_lattice_uses_cartesian_distances_and_images_beyond_one_step() {
    let (doc, model) = crystal(
        &[
            ("Ti", [0.; 3]),
            ("O", [2., 0., 0.]),
            ("O", [8., 2., 0.]),
            ("O", [0., 0., 2.]),
        ],
        [[4., 0., 0.], [12., 4., 0.], [0., 0., 4.]],
    );
    let shells = geometry(&doc, &model, None);
    let shell = &shells[0];
    assert_eq!(shell.corners.len(), 6);
    assert!(shell.corners.iter().all(|p| length(p.position) == 2.));
    assert!(shell.corners.contains(&Corner {
        atom: model.atoms[2].id,
        image: [-2, 0, 0],
        position: [0., 2., 0.]
    }));
    closed(shell, [0.; 3]);
}

#[test]
fn explicit_nonmetal_centers_honor_long_bonds_and_reversed_crossings() {
    let (mut doc, mut model) = crystal(
        &[
            ("O", [8.5, -1.5, 1.5]),
            ("Si", [0.; 3]),
            ("O", [1.5, 1.5, 1.5]),
            ("O", [-1.5, 1.5, -1.5]),
            ("O", [1.5, -1.5, -1.5]),
        ],
        [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]],
    );
    let si = model.atoms[1].id;
    for p in &model.atoms[2..] {
        doc.add_bond(si, p.id, 1, "plain");
    }
    model.cell.as_mut().unwrap().crossing.push(Crossing {
        a: model.atoms[0].id,
        b: si,
        image: [1, 0, 0],
        order: 1,
    });
    assert!(geometry(&doc, &model, None).is_empty());
    let chosen = ["Si".into()];
    let shells = geometry(&doc, &model, Some(&chosen));
    assert_eq!(shells[0].corners.len(), 4);
    assert!(shells[0].corners.iter().any(|c| c.image == [-1, 0, 0]));
    closed(&shells[0], [0.; 3]);
    model.cell.as_mut().unwrap().vectors[0] = [0.; 3];
    assert!(geometry(&doc, &model, Some(&chosen)).is_empty());
}

#[test]
fn copies_of_one_metal_site_can_form_a_shell_but_a_plane_cannot() {
    let (doc, mut model) = crystal(
        &[("Fe", [0.; 3])],
        [[2.8, 0., 0.], [0., 2.8, 0.], [0., 0., 2.8]],
    );
    let shell = geometry(&doc, &model, None).pop().unwrap();
    assert_eq!(shell.corners.len(), 6);
    assert!(
        shell
            .corners
            .iter()
            .all(|p| p.atom == shell.center && p.image != [0; 3])
    );
    closed(&shell, [0.; 3]);
    // The four neighbours in the xy plane alone cannot enclose a volume.
    model.cell.as_mut().unwrap().vectors[2][2] = 8.;
    assert!(geometry(&doc, &model, None).is_empty());
    // An overfull shell is omitted rather than clipped to the first 16 images.
    model.cell.as_mut().unwrap().vectors = [[1.5, 0., 0.], [0., 1.5, 0.], [0., 0., 1.5]];
    assert!(geometry(&doc, &model, None).is_empty());
}

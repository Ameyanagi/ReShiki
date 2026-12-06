use super::*;
use reshiki::document::Point;
use reshiki::qcdata::Frame;
use std::sync::Arc;

fn frame(numbers: Vec<u8>, positions: Vec<[f64; 3]>, charge: i32) -> Arc<Frame> {
    Arc::new(Frame {
        numbers,
        positions_angstrom: positions,
        isotopes: vec![],
        masses_amu: vec![],
        charge,
        multiplicity: 1,
        drawing_atoms: vec![],
    })
}

fn angle(a: [f32; 3], vertex: [f32; 3], b: [f32; 3]) -> f32 {
    let u: Vec<f32> = a.iter().zip(&vertex).map(|(a, v)| a - v).collect();
    let w: Vec<f32> = b.iter().zip(&vertex).map(|(b, v)| b - v).collect();
    let dot: f32 = u.iter().zip(&w).map(|(u, w)| u * w).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (dot / norm(&u) / norm(&w)).acos().to_degrees()
}

/// Cl⁻ + CH₃Br: chloride meets carbon opposite bromine, and the implicit
/// hydrogens stay on carbon in one model of both molecules.
#[test]
fn chloride_meets_methyl_bromide_from_the_back() {
    let mut doc = Document::default();
    let cl = doc.add_atom("Cl", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    let br = doc.add_atom("Br", Point::new(88., 0.));
    doc.add_bond(c, br, 1, "solid");
    let chloride = (frame(vec![17], vec![[5., 5., 5.]], -1), vec![Some(cl)]);
    let methyl_bromide = (
        frame(
            vec![6, 35, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [1.95, 0., 0.],
                [-0.36, 1.03, 0.],
                [-0.36, -0.52, 0.89],
                [-0.36, -0.52, -0.89],
            ],
            0,
        ),
        vec![Some(c), Some(br), None, None, None],
    );
    let model = model(&doc, &[chloride, methyl_bromide], &[(cl, c)], &[(c, br)]).unwrap();
    assert_eq!(model.display, Display::Both);
    assert_eq!(model.notes, [NOTE]);
    assert!([cl, c, br].iter().all(|&id| model.contains(id)));
    let sources = model.frame_sources();
    let positions = model.frame_positions();
    let at = |id| positions[sources.iter().position(|s| *s == Some(id)).unwrap()];
    assert!(angle(at(cl), at(c), at(br)) > 170.);
    assert_eq!(sources.iter().filter(|s| s.is_none()).count(), 3);
    assert_eq!(model.hydrogens.len(), 3);
}

#[test]
fn a_change_outside_the_reactants_is_refused() {
    let mut doc = Document::default();
    let a = doc.add_atom("Cl", Point::new(0., 0.));
    let b = doc.add_atom("Br", Point::new(60., 0.));
    let reactants = [
        (frame(vec![17], vec![[0., 0., 0.]], -1), vec![Some(a)]),
        (frame(vec![35], vec![[0., 0., 0.]], -1), vec![Some(b)]),
    ];
    assert_eq!(
        model(&doc, &reactants, &[(a, 99)], &[]).unwrap_err(),
        "a changed bond is not in the reactants"
    );
}

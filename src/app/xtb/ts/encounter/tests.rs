use super::*;
use reshiki::document::Point;
use reshiki::qcdata::Frame;
use reshiki::reactions::ts_plan::Side;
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

fn plan(form: Vec<(u64, u64)>, break_: Vec<(u64, u64)>, hydrogen_moves: Vec<(u64, u64)>) -> TsPlan {
    TsPlan {
        start: Side::Reactant,
        start_atoms: vec![],
        mapped: vec![],
        mapped_hydrogens: vec![],
        dihydrogen: None,
        form,
        break_,
        hydrogen_moves,
        shape: (2, 2),
        drawn_charges: (0, 0),
        atoms: 0,
    }
}

fn gas() -> Level {
    Level {
        method: qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
    }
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
    let plan = plan(vec![(cl, c)], vec![(c, br)], vec![]);
    let model = model(&doc, &[chloride, methyl_bromide], &plan, gas(), false).unwrap();
    assert_eq!(model.display, Display::Both);
    assert_eq!(model.notes, [NOTE]);
    assert!([cl, c, br].iter().all(|&id| model.contains(id)));
    let sources = model.frame_sources();
    // The route in the model's own atom order, and the level.
    let local = |id| sources.iter().position(|s| *s == Some(id)).unwrap();
    let mut form = [local(cl), local(c)];
    form.sort_unstable();
    let mut break_ = [local(c), local(br)];
    break_.sort_unstable();
    let complex = model.encounter.as_ref().unwrap();
    assert_eq!(
        (complex.form.as_slice(), complex.break_.as_slice()),
        (&[form][..], &[break_][..])
    );
    assert_eq!(
        (complex.method, complex.solvent.as_deref()),
        (qcdata::XtbMethod::Gfn2Xtb, None)
    );
    assert!(fits(&model, &plan, gas(), false));
    assert!(!fits(
        &model,
        &plan,
        Level {
            solvent: Some("water"),
            ..gas()
        },
        false
    ));
    assert!(!fits(&model, &plan, gas(), true));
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
        model(
            &doc,
            &reactants,
            &plan(vec![(a, 99)], vec![], vec![]),
            gas(),
            false
        )
        .unwrap_err(),
        "a changed bond is not in the reactants"
    );
}

/// H₂O + NH₃ with every hydrogen implicit: the plan moves one from oxygen
/// to nitrogen, so nitrogen meets a water hydrogen on the O–H line.
#[test]
fn an_implicit_proton_transfer_places_the_base_beyond_the_hydrogen() {
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::new(0., 0.));
    let n = doc.add_atom("N", Point::new(60., 0.));
    let water = (
        frame(
            vec![8, 1, 1],
            vec![[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
            0,
        ),
        vec![Some(o), None, None],
    );
    let ammonia = (
        frame(
            vec![7, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [0., -0.38, 0.95],
                [0.82, -0.38, -0.48],
                [-0.82, -0.38, -0.48],
            ],
            0,
        ),
        vec![Some(n), None, None, None],
    );
    let model = model(
        &doc,
        &[water, ammonia],
        &plan(vec![], vec![], vec![(o, n)]),
        gas(),
        false,
    )
    .unwrap();
    assert_eq!(model.encounter.as_ref().unwrap().hydrogen_moves.len(), 1);
    let positions = model.frame_positions();
    let sources = model.frame_sources();
    let at = |id| positions[sources.iter().position(|s| *s == Some(id)).unwrap()];
    assert!(
        model
            .hydrogens
            .iter()
            .any(|h| angle(at(o), h.xyz, at(n)) > 170.),
        "no hydrogen lies between O and N"
    );
}

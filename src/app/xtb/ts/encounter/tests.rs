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

/// `model` launched from a drawing that holds it, as a search would.
fn launched(doc: &Document, model: &Model3d, atom: u64, charge: i32) -> Frame {
    let mut doc = doc.clone();
    doc.models.push(model.clone());
    let launch = reshiki::science::launch_model(&doc, atom, charge, 1).unwrap();
    (*launch.frame).clone()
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
    let frame = launched(&doc, &model, cl, -1);
    assert!(fits(&model, &plan, gas(), false, &frame));
    assert!(!fits(
        &model,
        &plan,
        Level {
            solvent: Some("water"),
            ..gas()
        },
        false,
        &frame
    ));
    assert!(!fits(&model, &plan, gas(), true, &frame));
    // Optimized into the products, it is no longer the reactants' complex.
    let mut reacted = frame.clone();
    let carbon = reacted.positions_angstrom[local(c)];
    for (id, distance) in [(cl, 1.8), (br, 3.5)] {
        let p = &mut reacted.positions_angstrom[local(id)];
        let d: Vec<f64> = p.iter().zip(&carbon).map(|(p, c)| p - c).collect();
        let norm = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        *p = std::array::from_fn(|k| carbon[k] + d[k] / norm * distance);
    }
    assert!(!fits(&model, &plan, gas(), false, &reacted));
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
    let plan = plan(vec![], vec![], vec![(o, n)]);
    let model = model(&doc, &[water, ammonia], &plan, gas(), false).unwrap();
    assert_eq!(model.encounter.as_ref().unwrap().hydrogen_moves.len(), 1);
    // The placed hydrogen must still be the donor's: one of ammonia's,
    // as in a hand-edited file, does not fit.
    let frame = launched(&doc, &model, o, 0);
    assert!(fits(&model, &plan, gas(), false, &frame));
    let sources = model.frame_sources();
    let nitrogen = sources.iter().position(|s| *s == Some(n)).unwrap();
    let ammonia_h = (0..frame.numbers.len())
        .find(|&h| {
            let [x, y, z] = frame.positions_angstrom[h];
            let [a, b, c] = frame.positions_angstrom[nitrogen];
            frame.numbers[h] == 1 && (x - a).powi(2) + (y - b).powi(2) + (z - c).powi(2) < 1.44
        })
        .unwrap();
    let mut edited = model.clone();
    edited.encounter.as_mut().unwrap().hydrogen_moves[0][1] = ammonia_h;
    assert!(!fits(&edited, &plan, gas(), false, &frame));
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

/// Water donating to iodide: a short O–H···I hydrogen bond (H···I 1.90 Å)
/// is within the perceived-bond cutoff, but the hydrogen is still nearer
/// oxygen for their sizes, so the complex is unreacted. With the hydrogen
/// moved onto iodine it has reacted.
#[test]
fn a_short_hydrogen_bond_is_not_a_reaction() {
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::new(0., 0.));
    let i = doc.add_atom("I", Point::new(60., 0.));
    let water = (
        frame(
            vec![8, 1, 1],
            vec![[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
            0,
        ),
        vec![Some(o), None, None],
    );
    let iodide = (frame(vec![53], vec![[5., 5., 5.]], -1), vec![Some(i)]);
    let plan = plan(vec![], vec![], vec![(o, i)]);
    let model = model(&doc, &[water, iodide], &plan, gas(), false).unwrap();
    let [donor, h, acceptor] = model.encounter.as_ref().unwrap().hydrogen_moves[0];
    let mut frame = launched(&doc, &model, o, -1);
    let along = |frame: &mut Frame, [to_h, to_i]: [f64; 2]| {
        let origin = frame.positions_angstrom[donor];
        let d: Vec<f64> = frame.positions_angstrom[h]
            .iter()
            .zip(&origin)
            .map(|(p, o)| p - o)
            .collect();
        let norm = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        let at = |r: f64| std::array::from_fn(|k| origin[k] + d[k] / norm * r);
        frame.positions_angstrom[h] = at(to_h);
        frame.positions_angstrom[acceptor] = at(to_i);
    };
    along(&mut frame, [1.00, 2.90]);
    assert!(fits(&model, &plan, gas(), false, &frame));
    along(&mut frame, [1.60, 3.20]);
    assert!(!fits(&model, &plan, gas(), false, &frame));
}

/// CH₃NH₂ + F⁻ with both N–H implicit, so either may move: placement saves
/// the one it aimed fluoride at, on the N–H line. The search's worker moves
/// a saved hydrogen while it is free (`ts_search` tests).
#[test]
fn placement_saves_the_hydrogen_it_aims_at() {
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(30., 0.));
    let f = doc.add_atom("F", Point::new(100., 0.));
    doc.add_bond(n, c, 1, "plain");
    let amine = (
        frame(
            vec![7, 1, 6, 1, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [-0.33, 0.94, 0.],
                [1.47, 0., 0.],
                [1.83, 1.03, 0.],
                [1.83, -0.51, 0.89],
                [1.83, -0.51, -0.89],
                [-0.34, -0.48, 0.83],
            ],
            0,
        ),
        vec![Some(n), None, Some(c), None, None, None, None],
    );
    let fluoride = (frame(vec![9], vec![[0.; 3]], -1), vec![Some(f)]);
    let plan = plan(vec![], vec![], vec![(n, f)]);
    let model = model(&doc, &[amine, fluoride], &plan, gas(), false).unwrap();
    let [donor, h, acceptor] = model.encounter.as_ref().unwrap().hydrogen_moves[0];
    let frame = launched(&doc, &model, n, -1);
    let at = |i: usize| frame.positions_angstrom[i].map(|x| x as f32);
    assert_eq!(frame.numbers[h], 1);
    assert!(angle(at(donor), at(h), at(acceptor)) > 170.);
    assert!(fits(&model, &plan, gas(), false, &frame));
}

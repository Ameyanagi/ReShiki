//! Choose a nearby, legible starting projection when Apply has no explicit view.
use reshiki::{crossings::projection_defects, document::Document, geometry::ViewFrame};

// Try close orientations first, so an equal score keeps the view closest to
// the one the user saw. Widen only to a small neighborhood of the fit.
const TILTS: [(f64, f64); 16] = [
    (12., 0.),
    (-12., 0.),
    (0., 12.),
    (0., -12.),
    (12., 12.),
    (12., -12.),
    (-12., 12.),
    (-12., -12.),
    (24., 0.),
    (-24., 0.),
    (0., 24.),
    (0., -24.),
    (24., 24.),
    (24., -24.),
    (-24., 24.),
    (-24., -24.),
];

pub(super) fn best_frame(
    drawing: &Document,
    ids: &[u64],
    displayed: &ViewFrame,
) -> Option<ViewFrame> {
    // The candidate scoring only needs this molecule's atoms and bond ink.
    let mut molecule = reshiki::editing::selection(drawing, ids);
    let mut best_score = projection_defects(&molecule);
    if best_score == (0, 0) {
        return None;
    }
    let positions: Vec<_> = molecule
        .atoms
        .iter()
        .map(|atom| displayed.unproject(atom.position, atom.depth))
        .collect();
    let mut best = None;
    for (x, y) in TILTS {
        let mut candidate = displayed.clone();
        candidate.rotate(x, y);
        for (atom, &position) in molecule.atoms.iter_mut().zip(&positions) {
            (atom.position, atom.depth) = candidate.project(position);
        }
        let score = projection_defects(&molecule);
        if score < best_score {
            best_score = score;
            best = Some(candidate);
            if score == (0, 0) {
                break;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::geometry::Point3;

    #[test]
    fn c60_apply_improves_rail_visibility_with_a_rigid_view_rotation() {
        let before = Document::from_json(include_bytes!(
            "../../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
        ))
        .unwrap();
        let displayed = ViewFrame {
            rotation: Default::default(),
            model_center: Point3::default(),
            drawing_center: Default::default(),
            depth_center: 0.,
            units_per_angstrom: 1.,
        };
        let best = best_frame(&before, &before.all_ids(), &displayed)
            .expect("a nearby frame gives C60 a clearer starting view");
        let mut after = before.clone();
        for atom in &mut after.atoms {
            (atom.position, atom.depth) =
                best.project(displayed.unproject(atom.position, atom.depth));
        }
        let baseline = projection_defects(&before);
        let candidate = projection_defects(&after);
        println!("C60 projection defects (bonds, double rails): {baseline:?} → {candidate:?}");
        assert!(candidate < baseline);
        assert_eq!(after.bonds, before.bonds);
        for bond in &after.bonds {
            let length = |doc: &Document| {
                let (a, b) = doc.atom(bond.a).zip(doc.atom(bond.b)).unwrap();
                a.position.distance(b.position).hypot(a.depth - b.depth)
            };
            assert!((length(&after) - length(&before)).abs() < 0.0001);
        }
    }
}

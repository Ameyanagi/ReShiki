//! Choose a legible starting projection before the optimizer shows its preview.
use reshiki::{
    crossings::projection_defects,
    document::Document,
    geometry::{Conformer, Prepared, ViewFrame},
};

const MAX_SEARCH_ATOMS: usize = 96;
const MAX_SEARCH_BONDS: usize = 144;

pub(super) fn starting_view(prepared: &Prepared, conformer: &Conformer) -> Option<ViewFrame> {
    let ids = prepared.ids();
    if prepared.has_retained_depth() || ids.len() > MAX_SEARCH_ATOMS {
        return None;
    }
    let fitted = prepared.view_frame(conformer).ok()?;
    let drawing = prepared.document(conformer, &fitted).ok()?;
    let candidate = best_frame(&drawing, ids, &fitted)?;
    prepared.document(conformer, &candidate).ok()?;
    Some(candidate)
}

// Try close orientations first, so an equal score keeps the view closest to
// the fitted orientation. Widen only to a small neighborhood of the fit.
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

fn best_frame(drawing: &Document, ids: &[u64], displayed: &ViewFrame) -> Option<ViewFrame> {
    // The candidate scoring only needs this molecule's atoms and bond ink.
    let mut molecule = reshiki::editing::selection(drawing, ids);
    if molecule.bonds.len() > MAX_SEARCH_BONDS {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    let start = iced::time::Instant::now();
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
        #[cfg(target_arch = "wasm32")]
        if start.elapsed() >= std::time::Duration::from_millis(40) {
            break;
        }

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
    fn retained_c60_view_skips_the_search_for_a_clearer_angle() {
        let drawing = Document::from_json(include_bytes!(
            "../../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
        ))
        .unwrap();
        let prepared = Prepared::new(&drawing, &drawing.all_ids()).unwrap();
        let units = f64::from(drawing.drawing_style.molecular_units_per_angstrom());
        let conformer = Conformer {
            positions: prepared
                .ids()
                .iter()
                .map(|&id| {
                    let atom = drawing.atom(id).unwrap();
                    Point3 {
                        x: f64::from(atom.position.x) / units,
                        y: -f64::from(atom.position.y) / units,
                        z: f64::from(atom.depth) / units,
                    }
                })
                .collect(),
            original_atom_count: prepared.ids().len(),
            hydrogen_parents: vec![],
        };

        let flat = prepared.clone().without_retained_depth();
        assert!(starting_view(&flat, &conformer).is_some());
        assert!(starting_view(&prepared, &conformer).is_none());
    }

    #[test]
    fn c60_starting_view_improves_rail_visibility_with_a_rigid_rotation() {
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
        let started = std::time::Instant::now();
        let best = best_frame(&before, &before.all_ids(), &displayed)
            .expect("a nearby frame gives C60 a clearer starting view");
        println!(
            "C60 initial view search took {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.
        );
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

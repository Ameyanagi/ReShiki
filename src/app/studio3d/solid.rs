//! Directional coverage at the selected atom. Only the center, atom
//! membership and explicit-H setting are shared with buried volume.
use super::{
    Contributors, Structure,
    analyze::{bondi_vdw_radius, norm3, orthonormal_basis},
    structure::{add3, len3, sub3},
};
use reshiki_buried_volume::solid::{Cap, Coverage};

pub(super) struct SolidAngle {
    pub origin: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub coverage: Coverage,
    pub count: usize,
    pub hydrogens: usize,
    pub periodic: bool,
}

/// The sphere is just a screen for the shadows. There is no radial cutoff.
pub(super) const DISPLAY_RADIUS: f64 = 3.5;

pub(super) fn measure(
    structure: &Structure,
    center: usize,
    include_h: bool,
    contributors: Option<&Contributors>,
) -> Result<SolidAngle, String> {
    let s = structure.with_displayed_bonds();
    let origin = s.atoms.get(center).ok_or("Choose a center.")?.xyz;
    let positions = s.complex_positions(center)?;
    let mut caps = Vec::new();
    let mut hydrogens = 0;
    let mut sum = [0.; 3];
    for (i, (atom, position)) in s.atoms.iter().zip(positions).enumerate() {
        if i == center
            || (!include_h && atom.element == "H")
            || contributors.is_some_and(|set| !set.includes(i))
        {
            continue;
        }
        let Some(xyz) = position else {
            if contributors.is_some_and(|set| !set.exclude) {
                return Err(
                    "The picks span separate periodic molecules. Isolate a single complex first."
                        .into(),
                );
            }
            continue;
        };
        let offset = sub3(xyz, origin);
        let Some(cap) = Cap::from_sphere(offset, bondi_vdw_radius(&atom.element)) else {
            return Err(format!(
                "The center is inside the van der Waals sphere of {}{}. Choose the metal as center or exclude this atom.",
                atom.display_symbol(),
                i + 1
            ));
        };
        hydrogens += usize::from(atom.element == "H");
        sum = add3(sum, norm3(offset));
        caps.push(cap);
    }
    let forward = if len3(sum) > 1e-7 {
        norm3(sum)
    } else {
        [0., 0., 1.]
    };
    let (east, north) = orthonormal_basis(forward);
    Ok(SolidAngle {
        origin,
        axes: [east, north, forward],
        count: caps.len(),
        hydrogens,
        periodic: s.cell.is_some(),
        coverage: Coverage::new(caps),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{
        Action, BuriedPick, FragmentKind, InspectorPage, Studio, ViewportEvent,
        handle_studio_local_action as act,
        structure::{ImageBond, Lattice},
        view,
    };
    use std::sync::Arc;

    #[test]
    fn solid_angle_for_smart_picked_phosphine_matches_independent_spherical_slices() {
        let mut s = Structure::empty();
        let ru = s.add_atom("Ru", [0.; 3], None);
        s.attach_fragment_with_site(Some(ru), [0., 0., 1.], FragmentKind::PMe3, None);
        s.attach_fragment_with_site(Some(ru), [0., 0., -1.], FragmentKind::Carbonyl, None);
        let mut studio = Studio::new(None, s.clone(), None, None, [1; 3]);
        studio.page = InspectorPage::Analyze;
        let start = (studio.state_id, studio.undo_stack.len());
        act(&mut studio, Action::SetSolidAngleMode(true));
        let full = studio.solid_angle_result().unwrap();
        assert_eq!(full.count, 15);
        act(&mut studio, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut studio, Action::SelectAtomFromList(2));
        act(&mut studio, Action::PickBuried(None));
        let single = studio.solid_angle_result().unwrap();
        assert_eq!((single.count, single.hydrogens), (13, 9));
        // Independent latitude integration of the union of azimuth
        // intervals. Six lateral hydrogens extend beyond the P and C caps.
        assert!(
            (single.coverage.steradians - 2.91783469276).abs() < 1e-7,
            "{}",
            single.coverage.steradians
        );
        assert!((single.coverage.equivalent_degrees() - 115.22912429).abs() < 1e-5);
        assert!(full.coverage.steradians > single.coverage.steradians);
        for back in [false, true] {
            act(&mut studio, Action::AlignSolidAngle { back });
            let vp = view::viewport(&studio, Default::default(), Default::default());
            assert!(vp.buried_volume.is_none());
            assert!(Arc::ptr_eq(vp.solid_angle.as_ref().unwrap(), &single));
            let forward = studio.camera.rotate_vec(single.axes[2]);
            assert!((forward[2] - if back { -1. } else { 1. }).abs() < 1e-6);
        }
        act(&mut studio, Action::SetBuriedRadius(2.));
        act(
            &mut studio,
            Action::Viewport(ViewportEvent::Orbit(17., -8., false)),
        );
        assert!(Arc::ptr_eq(&single, &studio.solid_angle_result().unwrap()));
        act(&mut studio, Action::ToggleBuriedIncludeH);
        let heavy = studio.solid_angle_result().unwrap();
        assert_eq!((heavy.count, heavy.hydrogens), (4, 0));
        let vp = view::viewport(&studio, Default::default(), Default::default());
        let set = vp.buried_contributors.unwrap();
        assert!(set.marked(2, "C", vp.buried_include_h));
        assert!(set.picked[3]);
        assert!(!set.marked(3, "H", vp.buried_include_h));
        assert!((heavy.coverage.steradians - 2.74373312496).abs() < 1e-7);
        assert!((heavy.coverage.equivalent_degrees() - 111.42839771).abs() < 1e-5);
        assert!(heavy.coverage.steradians < single.coverage.steradians);
        act(&mut studio, Action::ExcludeBuriedPicks(true));
        let other = studio.solid_angle_result().unwrap();
        assert_eq!(other.count, 2);
        assert!(other.coverage.steradians < full.coverage.steradians);
        assert_eq!(studio.structure, s);
        assert_eq!(start, (studio.state_id, studio.undo_stack.len()));
    }

    #[test]
    fn solid_angle_includes_distant_atoms_and_partial_hydrogen_shadows() {
        let mut s = Structure::empty();
        let m = s.add_atom("Fe", [0.; 3], None);
        s.add_atom("C", [0., 0., 10.], Some(m));
        s.add_atom("H", [2.4, 0., 0.], Some(m));
        let all = measure(&s, m, true, None).unwrap();
        let heavy = measure(&s, m, false, None).unwrap();
        assert!(heavy.coverage.steradians > 0.);
        assert!((all.coverage.steradians - heavy.coverage.steradians - 0.84178721448).abs() < 1e-8);
        s.atoms[1].xyz = [0., 0., 1.4];
        assert!(measure(&s, m, false, None).err().unwrap().contains("C2"));
    }

    #[test]
    fn solid_angle_matches_one_unwrapped_complex_across_the_cell_boundary() {
        let mut s = Structure::empty();
        s.add_atom("Pt", [0.; 3], None);
        s.add_atom("C", [3.4, 0., 0.], Some(0));
        let reference = measure(&s, 0, true, None).unwrap();
        s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        s.atoms[1].xyz[0] -= 10.;
        s.bonds.clear();
        s.crossings = Some(vec![ImageBond {
            a: 0,
            b: 1,
            image: [1, 0, 0],
            order: 1,
        }]);
        s.add_atom("N", [0., 3., 0.], None);
        let periodic = measure(&s, 0, true, None).unwrap();
        assert_eq!(periodic.count, 1);
        assert!((periodic.coverage.steradians - reference.coverage.steradians).abs() < 1e-8);
    }
}

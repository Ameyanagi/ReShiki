mod charges;
mod connectivity;
mod constraints;
mod copied_groups;
mod fragments;
mod neb;
mod periodic_frames;
mod trajectory;
mod transfer;

use super::compute::{ComputeConfig, ComputeTask, run_local_calculation};
use super::input::{InputConfig, InputFormat, generate_files};
use super::structure::{FragmentKind, Lattice, Preset, Structure};
use super::{Studio, StudioDocument};

#[test]
fn smart_selection_preserves_seed_order_across_components_and_duplicates() {
    use super::SmartSelectKind;
    let mut structure = Structure::preset(Preset::Ethanol);
    let isolated = structure.add_atom("C", [20., 0., 0.], None);
    let seeds = [1, isolated, 1, 0, usize::MAX];
    let (molecule, _) = structure
        .smart_select(&seeds, SmartSelectKind::Molecule)
        .unwrap();
    assert_eq!(molecule, [1, isolated, 0, 2, 3, 4, 5, 6, 7, 8]);
    let (carbon, _) = structure
        .smart_select(&seeds, SmartSelectKind::SameElement)
        .unwrap();
    assert_eq!(carbon, [1, isolated, 0]);
    let (local, _) = structure
        .smart_select(&[1, 1], SmartSelectKind::SameElement)
        .unwrap();
    assert_eq!(local, [1, 0]);
}

#[test]
fn match_buried_map_uses_the_reported_axes_and_keeps_the_working_structure() {
    use super::{Action, InspectorPage, ViewportEvent, handle_studio_local_action as act, view};
    use std::sync::Arc;
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    act(&mut studio, Action::SelectPage(InspectorPage::Analyze));
    let overlay =
        |s: &Studio| view::viewport(s, Default::default(), Default::default()).buried_volume;
    let first = studio.buried_volume_result().unwrap();
    assert!(overlay(&studio).is_none());
    act(&mut studio, Action::AlignBuriedVolume);
    assert!(Arc::ptr_eq(&first, &overlay(&studio).unwrap()));
    assert!(studio.camera.is_ortho());
    for (i, axis) in first.axes.iter().enumerate() {
        let v = studio.camera.rotate_vec(*axis);
        assert!((v[i] - 1.).abs() < 1e-5);
    }
    act(
        &mut studio,
        Action::Viewport(ViewportEvent::Orbit(5., 11., false)),
    );
    act(&mut studio, Action::Viewport(ViewportEvent::EndOrbit));
    assert!(Arc::ptr_eq(&first, &overlay(&studio).unwrap()));
    act(&mut studio, Action::SetBuriedCenterAtom(2));
    act(&mut studio, Action::SelectAtomFromList(0));
    let oxygen = overlay(&studio).unwrap();
    assert_eq!(oxygen.center_label, "O3");
    act(&mut studio, Action::UnpinBuriedCenter);
    assert_eq!(overlay(&studio).unwrap().center_atom, 0);
    act(&mut studio, Action::ToggleBuriedIncludeH);
    let no_h = overlay(&studio).unwrap();
    assert!(no_h.percent_buried < first.percent_buried);
    act(&mut studio, Action::SetBuriedRadius(4.3));
    let expanded = overlay(&studio).unwrap();
    assert_eq!(expanded.sphere_radius_a, 4.3);
    assert!(expanded.percent_buried < no_h.percent_buried);
    assert!(!studio.is_dirty() && !studio.can_undo());
    act(&mut studio, Action::SelectPage(InspectorPage::Compute));
    assert!(overlay(&studio).is_none());
    act(&mut studio, Action::SelectPage(InspectorPage::Analyze));
    assert!(Arc::ptr_eq(&expanded, &overlay(&studio).unwrap()));
    studio.selection = vec![0, 1];
    act(&mut studio, Action::SlideBondLength(1.94));
    assert!(overlay(&studio).is_none());
    act(&mut studio, Action::EndSliderDrag);
    assert!(!Arc::ptr_eq(&expanded, &overlay(&studio).unwrap()));
    act(&mut studio, Action::Undo);
    assert_eq!(expanded, overlay(&studio).unwrap());
    act(&mut studio, Action::ToggleBuriedVolume);
    assert!(overlay(&studio).is_none());
}

#[test]
fn buried_radius_drag_reuses_exact_values_without_editing() {
    use super::{Action, InspectorPage, SliderKind, handle_studio_local_action as act};
    use std::sync::Arc;
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    act(&mut studio, Action::SelectPage(InspectorPage::Analyze));
    act(&mut studio, Action::ToggleBuriedVolume);
    let start = (studio.state_id, studio.undo_stack.len());
    assert!(!studio.defer_control_refresh(&Action::SlideBuriedRadius(3.6)));
    act(&mut studio, Action::SlideBuriedRadius(3.6));
    assert!(studio.active_slider == Some(SliderKind::BuriedRadius));
    assert!(studio.defer_control_refresh(&Action::SlideBuriedRadius(3.7)));
    act(&mut studio, Action::SlideBuriedRadius(3.7));
    let live = studio.buried_volume_result().unwrap();
    assert_eq!(live.sphere_radius_a, 3.7);
    assert!(!studio.defer_control_refresh(&Action::EndSliderDrag));
    act(&mut studio, Action::EndSliderDrag);
    assert!(studio.active_slider.is_none());
    assert!(Arc::ptr_eq(&live, &studio.buried_volume_result().unwrap()));
    act(&mut studio, Action::SetBuriedRadius(3.8));
    assert!(studio.active_slider.is_none());
    assert_eq!(studio.buried_volume_result().unwrap().sphere_radius_a, 3.8);
    assert_eq!(start, (studio.state_id, studio.undo_stack.len()));
}

#[test]
fn leaving_the_studio_tab_ends_the_buried_radius_gesture() {
    use super::{Action, App, InspectorPage, view};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Analyze));
    let _ = app.studio3d_action(Action::ToggleBuriedVolume);
    let id = app.tab.id;
    let studio = app.tab.studio3d.as_ref().unwrap();
    let scope = studio.viewport_scope();
    let before = (studio.state_id, studio.undo_stack.len());
    let _ = app.studio3d_action(Action::SlideBuriedRadius(4.3));
    assert!(app.tab.studio3d.as_ref().unwrap().active_slider.is_some());
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.select_tab(app.tab_index(id).unwrap());
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_ne!(studio.viewport_scope(), scope);
    let vp = view::viewport(studio, Default::default(), Default::default());
    assert!(studio.active_slider.is_none());
    assert_eq!(vp.buried_volume.as_ref().unwrap().sphere_radius_a, 4.3);
    assert_eq!(before, (studio.state_id, studio.undo_stack.len()));
}

#[test]
fn analysis_pins_follow_atom_identity_across_undo_and_redo() {
    use super::{Action, handle_studio_local_action as act};
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let pins = |s: &Studio| (s.sterimol_axis, s.buried_center_atom);
    studio.selection = vec![0, 1];
    act(&mut studio, Action::NudgeSelected([0.1, 0., 0.]));
    act(&mut studio, Action::SetSterimolFromSelection);
    act(&mut studio, Action::SetBuriedCenterAtom(2));
    act(&mut studio, Action::Undo);
    assert_eq!(pins(&studio), (Some((0, 1)), Some(2)));
    act(&mut studio, Action::SwapSterimolAxis);
    act(&mut studio, Action::Redo);
    let swapped = (Some((1, 0)), Some(2));
    assert_eq!(pins(&studio), swapped);
    act(&mut studio, Action::DeleteSelected);
    assert_eq!(pins(&studio), (None, None));
    act(&mut studio, Action::Undo);
    assert_eq!(pins(&studio), swapped);
    act(&mut studio, Action::LoadPreset(Preset::Ethanol));
    assert_eq!(pins(&studio), (None, None));
    act(&mut studio, Action::Undo);
    assert_eq!(pins(&studio), swapped);
    act(&mut studio, Action::ToggleShowCell);
    act(&mut studio, Action::ClearSelection);
    assert_eq!(pins(&studio), swapped);
    act(&mut studio, Action::UnpinSterimolAxis);
    act(&mut studio, Action::UnpinBuriedCenter);
    act(&mut studio, Action::Undo);
    assert_eq!(pins(&studio), (None, None));
}

#[test]
fn supercell_bakes_nacl_2x2x2_to_64_atoms() {
    let mut s = Structure::preset(Preset::NaCl);
    assert_eq!(s.atoms.len(), 8);
    let n = s.bake_supercell([2, 2, 2]).expect("bake 2x2x2 NaCl");
    assert_eq!(n, 64);
    assert_eq!(s.atoms.len(), 64);
    let cell = s.cell.expect("periodic cell");
    let params = cell.parameters();
    assert!((params[0] - 11.2804).abs() < 1e-2);
}

#[test]
fn periodic_bond_counts_and_high_index_miller_slabs_are_exact() {
    let mut s = Structure::preset(Preset::CsPbI3Perovskite);
    assert_eq!(
        s.total_bond_count(),
        6,
        "cubic CsPbI3 has 6 unique periodic Pb-I bonds"
    );
    assert!(s.is_cubic());

    let slab_preset = Structure::preset(Preset::Pt111Slab);
    assert_eq!(
        slab_preset.total_bond_count(),
        62,
        "Pt(111)+CO has 60 Pt-Pt + 1 Pt-C + 1 C=O = 62 unique periodic bonds"
    );

    // 12-layer (100) slab of CsPbI3: 12 * 5 = 60 atoms with exact 1:1:3 stoichiometry.
    let n12 = s
        .cleave_miller_slab(1, 0, 0, 12, 12.0)
        .expect("cleave 12-layer (100)");
    assert_eq!(n12, 60);
    assert_eq!(s.atoms.iter().filter(|a| a.element == "Cs").count(), 12);
    assert_eq!(s.atoms.iter().filter(|a| a.element == "Pb").count(), 12);
    assert_eq!(s.atoms.iter().filter(|a| a.element == "I").count(), 36);
    assert!(s.frozen_count() > 0);

    // Ultra-high-index plane (100, 101, 0): true d_hkl = 6.29 / sqrt(100^2+101^2) ≈ 0.04425 Å (< 0.4 Å).
    let mut high = Structure::preset(Preset::CsPbI3Perovskite);
    let d_expected = 6.29 / (100.0_f64.powi(2) + 101.0_f64.powi(2)).sqrt();
    let d_got = high.miller_d_spacing(100, 101, 0).expect("d_hkl");
    assert!((d_got - d_expected).abs() < 1e-6);
    let nh = high
        .cleave_miller_slab(100, 101, 0, 12, 12.0)
        .expect("cleave ultra-high-index (100,101,0)");
    assert_eq!(nh, 60, "exact unimodular basis yields 12 * 5 = 60 atoms");
    assert_eq!(high.atoms.iter().filter(|a| a.element == "Cs").count(), 12);
    assert_eq!(high.atoms.iter().filter(|a| a.element == "Pb").count(), 12);
    assert_eq!(high.atoms.iter().filter(|a| a.element == "I").count(), 36);
}

#[test]
fn pt111_starter_retires_co_on_deletion_and_keeps_user_titles() {
    use super::{Action, handle_studio_local_action};

    let preset = Preset::Pt111Slab;
    let mut original = Structure::preset(preset);
    original.notes.push("Keep this note".into());
    let mut studio = Studio::new(None, original.clone(), Some(preset), None, [2, 2, 1]);
    studio.selection = vec![0];
    handle_studio_local_action(&mut studio, Action::DeleteSelected);
    assert_eq!(studio.title_name(), original.name);
    assert_eq!(studio.structure.notes, original.notes);
    handle_studio_local_action(&mut studio, Action::Undo);

    studio.selection = vec![12, 13];
    handle_studio_local_action(&mut studio, Action::DeleteSelected);
    assert_eq!(studio.title_name(), "Pt(111) slab");
    assert_eq!(studio.structure.notes, ["Keep this note"]);
    assert_eq!(studio.active_preset, None);
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, original);
    assert_eq!(studio.active_preset, Some(preset));
    handle_studio_local_action(&mut studio, Action::Redo);
    assert_eq!(studio.active_preset, None);
    handle_studio_local_action(&mut studio, Action::BakeSupercell);
    let saved = StudioDocument::from_studio(&studio)
        .to_json_pretty()
        .unwrap();
    let slab = StudioDocument::from_json(&saved).unwrap().structure;
    assert_eq!(slab.atoms.len(), 48);
    assert_eq!(slab.name, "Pt(111) slab");
    assert!(!slab.notes.iter().any(|note| note.contains("atop CO")));
    let input = InputConfig {
        format: InputFormat::Vasp,
        ..InputConfig::default()
    };
    let files = generate_files(&slab, &input, &ComputeConfig::default()).unwrap();
    assert!(
        files
            .iter()
            .any(|f| f.name == "POSCAR" && f.text.starts_with("Pt(111) slab - "))
    );

    // Even an exact copy from a file has no active starter.
    for (active, title) in [(None, "Pt(111) + CO"), (Some(preset), "Sample A")] {
        let mut tab = Studio::new(None, original.clone(), active, None, [1; 3]);
        tab.structure.name = title.into();
        tab.selection = vec![12, 13];
        handle_studio_local_action(&mut tab, Action::DeleteSelected);
        assert_eq!(tab.title_name(), title);
        assert_eq!(tab.structure.notes, original.notes);
    }
}

#[test]
fn studio_document_disk_round_trips_structure_cell_bonds_and_frozen_flags() {
    let s = Structure::preset(Preset::Pt111Slab);
    let studio = Studio::new(None, s.clone(), Some(Preset::Pt111Slab), None, [2, 2, 1]);
    let doc = StudioDocument::from_studio(&studio);
    let json = doc.to_json_pretty().expect("serialize studio document");
    let tmp = std::env::temp_dir().join("reshiki_studio3d_roundtrip_test.rsk3d.json");
    std::fs::write(&tmp, json.as_bytes()).expect("write temp studio file");
    assert!(super::is_studio3d_path(&tmp));
    let raw = std::fs::read_to_string(&tmp).expect("read temp studio file");
    let _ = std::fs::remove_file(&tmp);
    super::validate_studio3d_json(&raw).expect("validate studio json");
    let back = StudioDocument::from_json(&raw).expect("deserialize studio document");
    assert_eq!(back.structure.atoms.len(), s.atoms.len());
    assert_eq!(back.structure.bonds, s.bonds);
    assert_eq!(
        back.structure
            .atoms
            .iter()
            .map(|a| a.frozen)
            .collect::<Vec<_>>(),
        s.atoms.iter().map(|a| a.frozen).collect::<Vec<_>>(),
    );
    assert_eq!(back.structure.cell, s.cell);
    assert_eq!(back.repeat, [2, 2, 1]);
}

#[test]
fn caffeine_preset_is_true_1_3_7_trimethylxanthine() {
    let s = Structure::preset(Preset::Caffeine);
    assert_eq!(s.atoms.len(), 24);
    assert_eq!(s.bonds.len(), 25);
    // Verify exact textbook valences: every C = 4, every N = 3, every O = 2, every H = 1.
    for (i, atom) in s.atoms.iter().enumerate() {
        let val: u32 = s
            .bonds
            .iter()
            .filter(|b| b.a == i || b.b == i)
            .map(|b| u32::from(b.order))
            .sum();
        let expected = match atom.element.as_str() {
            "C" => 4,
            "N" => 3,
            "O" => 2,
            "H" => 1,
            _ => 0,
        };
        assert_eq!(
            val, expected,
            "atom #{i} ({}) has wrong valence",
            atom.element
        );
    }
    // Methyl #13 must attach to N7 (#6, bonded to C5 #4), not N9 (#8).
    assert!(
        s.bonds
            .iter()
            .any(|b| (b.a == 6 && b.b == 13) || (b.a == 13 && b.b == 6))
    );
    assert!(
        s.bonds
            .iter()
            .any(|b| ((b.a == 7 && b.b == 8) || (b.a == 8 && b.b == 7)) && b.order == 2)
    );
}

#[test]
fn dihedral_and_fragment_attach_work_cleanly() {
    let mut s = Structure::preset(Preset::Ethanol);
    let before_atoms = s.atoms.len();
    // Attach phenyl replacing terminal H on oxygen
    let h_idx = s.atoms.len() - 1;
    let _ = s.attach_fragment(Some(h_idx), FragmentKind::Methyl);
    assert_eq!(s.atoms.len(), before_atoms - 1 + 4);
    assert!(s.set_dihedral_deg_with_modes(
        [0, 1, 2, before_atoms - 1],
        90.0,
        super::structure::CoordMoveMode::Fixed,
        super::structure::CoordMoveMode::Group,
    ));
}

#[test]
fn coordination_polyhedra_and_pbc_bonds_detected_for_perovskite() {
    let mut s = Structure::preset(Preset::CsPbI3Perovskite);
    s.store_periodic_bonds();
    assert!(!s.crossings.as_ref().unwrap().is_empty());
    let polys = s.coordination_polyhedra();
    assert_eq!(polys.len(), 1);
    assert_eq!(polys[0].center_element, "Pb");
    assert_eq!(polys[0].faces.len(), 8); // Regular PbI6 octahedron has 8 triangular faces.
}

#[test]
fn frozen_atoms_emit_selective_dynamics_and_gaussian_flags() {
    let mut s = Structure::preset(Preset::Pt111Slab);
    assert!(s.frozen_count() > 0);
    let cfg = ComputeConfig::default();
    let mut inp = InputConfig {
        format: InputFormat::Vasp,
        ..InputConfig::default()
    };
    let vasp = generate_files(&s, &inp, &cfg).expect("vasp");
    assert!(vasp[0].text.contains("Selective dynamics"));
    assert!(vasp[0].text.contains("F F F"));
    assert!(vasp[0].text.contains("T T T"));
    assert!(vasp[2].text.contains("k_c = 1"));
    assert!(vasp[2].text.contains("  1\n"));

    s.cell = None;
    inp.format = InputFormat::Gaussian;
    let gjf = generate_files(&s, &inp, &cfg).expect("gaussian");
    assert!(gjf[0].text.contains(" -1 "));
}

#[test]
fn lattice_round_trip_parameters_and_fractional() {
    let lat = Lattice::from_parameters(4.5, 5.2, 6.8, 85.0, 95.0, 110.0).expect("valid cell");
    let p = lat.parameters();
    assert!((p[0] - 4.5).abs() < 1e-6);
    assert!((p[1] - 5.2).abs() < 1e-6);
    assert!((p[2] - 6.8).abs() < 1e-6);
    let frac = [0.25, 0.5, 0.75];
    let cart = lat.cartesian(frac);
    let back = lat.fractional(cart).expect("fractional");
    assert!((back[0] - frac[0]).abs() < 1e-6);
}

#[test]
fn local_optimizer_is_monotonic_read_only_and_converges_slab() {
    let s = Structure::preset(Preset::Pt111Slab);
    let orig_coords: Vec<[f64; 3]> = s.atoms.iter().map(|a| a.xyz).collect();
    let cfg = ComputeConfig {
        mlip_model: super::compute::MlipModel::UmaS1p1,
        task: ComputeTask::GeometryOpt,
        ..ComputeConfig::default()
    };
    let res = run_local_calculation(&s, &cfg);
    // Must NEVER mutate original structure during read-only preview run
    assert_eq!(
        s.atoms.iter().map(|a| a.xyz).collect::<Vec<_>>(),
        orig_coords
    );
    assert!(res.frames.len() >= 2);
    // Pure physical strain energy < 5 eV with monotonically non-increasing ΔE.
    assert!(res.frames[0].energy_ev.unwrap() >= 0.0 && res.frames[0].energy_ev.unwrap() < 5.0);
    assert!((res.frames[0].delta_e_ev.unwrap()).abs() < 1e-12);
    for pair in res.frames.windows(2) {
        assert!(
            pair[1].delta_e_ev.unwrap() <= pair[0].delta_e_ev.unwrap() + 1e-9,
            "ΔE rose: {} -> {}",
            pair[0].delta_e_ev.unwrap(),
            pair[1].delta_e_ev.unwrap()
        );
    }
    assert!(
        res.converged,
        "Pt(111)+CO preview should converge (steps={}, dE_end={:.4}, f0={:.3}, f_end={:.3})",
        res.frames.len() - 1,
        res.frames.last().map_or(0.0, |f| f.delta_e_ev.unwrap()),
        res.frames.first().and_then(|f| f.fmax_ev_a).unwrap_or(0.0),
        res.frames.last().and_then(|f| f.fmax_ev_a).unwrap_or(0.0),
    );
    assert!(res.executed_backend.contains("Local Preview"));
    assert!(res.target_engine.contains("OC20"));
    assert!(res.current_frame().unwrap().pressure.is_none());
}

#[test]
fn save_undo_then_different_edit_remains_dirty() {
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Caffeine),
        Some(Preset::Caffeine),
        None,
        [1, 1, 1],
    );
    assert!(!studio.is_dirty());
    // Edit 1, then Save.
    studio.selection = vec![0];
    super::handle_studio_local_action(&mut studio, super::Action::NudgeSelected([0.1, 0.0, 0.0]));
    assert!(studio.is_dirty());
    studio.mark_saved();
    assert!(!studio.is_dirty());
    // Undo edit 1 -> dirty, then make a DIFFERENT edit -> must STAY dirty.
    super::handle_studio_local_action(&mut studio, super::Action::Undo);
    assert!(studio.is_dirty());
    studio.selection = vec![0];
    super::handle_studio_local_action(&mut studio, super::Action::NudgeSelected([0.0, 0.25, 0.0]));
    assert!(
        studio.is_dirty(),
        "branching after Undo must never collide with saved state"
    );
}

#[test]
fn undo_during_an_atom_move_keeps_the_position_at_key_down_for_redo() {
    use super::{Action, ViewportEvent};
    use crate::app::{App, Message};

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::NudgeSelected([0.2, 0., 0.]));
    let studio = app.tab.studio3d.as_mut().unwrap();
    let before = studio.structure.clone();
    studio.dragging_snapshot = Some(studio.snapshot());
    let movement = |x| {
        Message::Studio3d(Action::Viewport(ViewportEvent::DragAtom {
            index: 0,
            delta_world: [x, 0., 0.],
        }))
    };
    let _ = app.update(movement(0.4));
    let held = app.tab.studio3d.as_ref().unwrap().structure.clone();
    assert_ne!(held, before);
    let _ = app.update(Message::Undo);
    let _ = app.update(movement(0.7));
    let _ = app.update(Message::Studio3d(Action::Viewport(
        ViewportEvent::EndAtomDrag,
    )));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.structure, before);
    assert!(studio.can_undo() && studio.can_redo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, held);
}

#[test]
fn hovering_the_canvas_during_a_slider_edit_keeps_one_undo_step() {
    use super::{Action, handle_studio_local_action as act, viewport::ViewportEvent};
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    studio.selection = vec![0, 1];
    let original = studio.structure.clone();
    act(&mut studio, Action::SlideBondLength(1.65));
    act(
        &mut studio,
        Action::Viewport(ViewportEvent::HoverAtom(Some(2))),
    );
    act(&mut studio, Action::SlideBondLength(1.7));
    act(&mut studio, Action::EndSliderDrag);
    assert_eq!(studio.undo_stack.len(), 1);
    act(&mut studio, Action::Undo);
    assert_eq!(studio.structure, original);
}

#[test]
fn changing_picks_discards_an_unfinished_slider_relaxation() {
    use super::{Action, App};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.selection = vec![0, 1];
    studio.relax_after_edit = true;
    let _ = app.studio3d_action(Action::SlideBondLength(1.65));
    assert!(app.tab.studio3d.as_ref().unwrap().active_slider.is_some());
    let _ = app.studio3d_action(Action::SelectAtomFromList(2));
    let _ = app.studio3d_action(Action::EndSliderDrag);
    assert!(!app.tab.studio3d.as_ref().unwrap().clean_job.running());
}

#[test]
fn slider_drags_group_into_one_undo_step_and_track_saved_fields() {
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Caffeine),
        Some(Preset::Caffeine),
        None,
        [1, 1, 1],
    );
    studio.selection = vec![0, 1];
    let orig_dist = studio.structure.measure_distance(0, 1).expect("distance");
    assert!(!studio.is_dirty());
    // Multi-tick slider drag should record a single undo step and mark dirty.
    super::handle_studio_local_action(&mut studio, super::Action::SlideBondLength(1.60));
    super::handle_studio_local_action(&mut studio, super::Action::SlideBondLength(1.75));
    super::handle_studio_local_action(&mut studio, super::Action::EndSliderDrag);
    assert!(studio.is_dirty());
    assert_eq!(studio.undo_stack.len(), 1);
    super::handle_studio_local_action(&mut studio, super::Action::Undo);
    assert!(!studio.is_dirty());
    let restored = studio.structure.measure_distance(0, 1).expect("distance");
    assert!((restored - orig_dist).abs() < 1e-6);

    // Persisted view/cell settings (`repeat`, `copy_opacity`, `show_cell`) also track dirty & undo.
    super::handle_studio_local_action(&mut studio, super::Action::SetRepeat(0, 2));
    assert!(studio.is_dirty());
    super::handle_studio_local_action(&mut studio, super::Action::SetCopyOpacity(0.55));
    super::handle_studio_local_action(&mut studio, super::Action::SetCopyOpacity(0.65));
    super::handle_studio_local_action(&mut studio, super::Action::EndSliderDrag);
    assert_eq!(studio.undo_stack.len(), 2);
    super::handle_studio_local_action(&mut studio, super::Action::Undo);
    assert!((studio.copy_opacity - 0.34).abs() < 1e-4);
    super::handle_studio_local_action(&mut studio, super::Action::Undo);
    assert_eq!(studio.repeat, [1, 1, 1]);
    assert!(!studio.is_dirty());
}

#[test]
fn save_close_pending_completes_and_cancels_cleanly() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    let studio_id = app.tab.id;
    assert_eq!(app.strip().count(), 2);
    // Make tab dirty.
    if let Some(studio) = &mut app.tab.studio3d {
        studio.selection = vec![0];
    }
    let _ = app.studio3d_action(super::Action::NudgeSelected([0.1, 0.0, 0.0]));
    assert!(app.dirty());
    let saved_state_id = app.tab.studio3d.as_ref().unwrap().state_id;

    // Canceled save clears `self.pending`.
    app.pending = Some(crate::app::Pending::CloseTab(studio_id));
    let _ = app.studio3d_action(super::Action::SavedStudioDoc(
        studio_id,
        saved_state_id,
        Ok(None),
    ));
    assert!(app.pending.is_none());
    assert_eq!(app.strip().count(), 2);

    // Failed save clears `self.pending`.
    app.pending = Some(crate::app::Pending::CloseTab(studio_id));
    let _ = app.studio3d_action(super::Action::SavedStudioDoc(
        studio_id,
        saved_state_id,
        Err("disk full".into()),
    ));
    assert!(app.pending.is_none());
    assert_eq!(app.strip().count(), 2);

    // Successful save finishes `Pending::CloseTab` and closes the tab.
    app.pending = Some(crate::app::Pending::CloseTab(studio_id));
    let _ = app.studio3d_action(super::Action::SavedStudioDoc(
        studio_id,
        saved_state_id,
        Ok(Some((
            "caffeine.rsk3d.json".into(),
            crate::app::files::watch::Fingerprint::exact(b"saved"),
        ))),
    ));
    assert!(app.pending.is_none());
    assert_eq!(app.strip().count(), 1);
}

#[test]
fn recovery_saves_and_restores_studio3d_tab_and_tracks_revision() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    app.tab.recovery = Some(reshiki::recovery::Recovery::in_directory(dir.path()).unwrap());
    let rev0 = app.tab.revision;
    if let Some(studio) = &mut app.tab.studio3d {
        studio.selection = vec![0];
    }
    let _ = app.studio3d_action(super::Action::NudgeSelected([0.42, 0.0, 0.0]));
    assert_ne!(app.tab.revision, rev0, "Studio edit must bump tab.revision");
    let edited_x = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0];
    let _ = app.studio3d_action(super::Action::ToggleLook);
    let _ = app.studio3d_action(super::Action::SetRenderStyle(super::RenderStyle::Wireframe));
    let json = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .to_recovery_json()
        .expect("studio recovery json");
    let store = reshiki::recovery::Recovery::in_directory(dir.path()).unwrap();
    let draft_path = dir.path().join("4294967294-studio-test.json");
    let rec = reshiki::recovery::Recovery {
        session: draft_path.clone(),
    };
    rec.save_replacing_with_studio3d(
        &app.tab.doc,
        Some(std::path::PathBuf::from("my_mol.rsk3d.json")),
        None,
        Some(&json),
    )
    .expect("write studio recovery draft");

    let drafts = store.discover().drafts;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].atoms, 24, "Draft metadata reports 3D atom count");
    let (mut app2, _) = crate::app::App::new();
    crate::app::recovery_manager::restore_test_draft(&mut app2, drafts[0].clone());
    let restored = app2.tab.studio3d.as_ref().expect("restored 3D Studio tab");
    assert_eq!(restored.suggested_filename(), "my_mol.rsk3d.json");
    assert_eq!(restored.look, super::Look::Glossy);
    assert_eq!(restored.render_style, super::RenderStyle::Wireframe);
    assert!(app2.dirty(), "recovered unsaved Studio tab must stay dirty");
    assert!(app2.tab.display_path().is_none());
    assert_eq!(app2.tab.name(), "my_mol.rsk3d.json (recovered)");
    assert!((restored.structure.atoms[0].xyz[0] - edited_x).abs() < 1e-6);
}

#[test]
fn import_targets_originating_tab_even_after_switching_tabs() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let tab_a = app.tab.id;
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let tab_b = app.tab.id;
    assert_ne!(tab_a, tab_b);
    let tab_b_atoms_before = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
    let xyz = "2\nH2\nH 0.0 0.0 0.0\nH 0.0 0.0 0.74\n".to_owned();
    let _ = app.studio3d_action(super::Action::ImportedFile(
        tab_a,
        super::persistence::prepare_import("h2.xyz".into(), xyz).map(Some),
    ));
    // Active tab B must be untouched.
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
        tab_b_atoms_before
    );
    // Originating tab A must have received the 2-atom H2 import.
    let tab_a_atoms = app
        .tabs
        .background
        .iter()
        .find(|t| t.id == tab_a)
        .and_then(|t| t.studio3d.as_ref())
        .map(|s| s.structure.atoms.len());
    assert_eq!(tab_a_atoms, Some(2));
    app.select_tab(app.tab_index(tab_a).unwrap());
    assert_eq!(app.tab.name(), "h2.xyz");
    let _ = app.studio3d_action(super::Action::Undo);
    assert_eq!(app.tab.name(), "Untitled 3D");
    let _ = app.studio3d_action(super::Action::Redo);
    assert_eq!(app.tab.name(), "h2.xyz");
}

#[test]
fn applying_the_initial_frame_leaves_undo_empty_and_the_next_frame_usable() {
    use super::{Action, handle_studio_local_action};

    let mut studio = Studio::new(None, Structure::preset(Preset::Benzene), None, None, [1; 3]);
    let result = run_local_calculation(
        &studio.structure,
        &ComputeConfig {
            task: ComputeTask::GeometryOpt,
            steps_input: "8".into(),
            ..Default::default()
        },
    );
    let original = studio.structure.clone();
    let next = result.frames[1].coords.clone();
    let source = studio.geometry_state_id;
    studio.compute_result = Some(result);
    studio.compute_source_state_id = Some(source);

    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    assert_eq!(studio.structure, original);
    assert!(!studio.is_dirty() && !studio.can_undo());
    assert_eq!(studio.geometry_state_id, source);
    assert_eq!(
        studio.compute_result.as_ref().unwrap().applied_frame,
        Some(0)
    );

    handle_studio_local_action(&mut studio, Action::Undo);
    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    assert!(studio.structure.atoms.iter().map(|a| a.xyz).eq(next));
    assert_eq!(
        studio.compute_result.as_ref().unwrap().applied_frame,
        Some(1)
    );
    assert_eq!(
        studio.compute_source_state_id,
        Some(studio.geometry_state_id)
    );
    assert!(studio.is_dirty() && studio.can_undo());

    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, original);
    assert!(!studio.is_dirty() && !studio.can_undo());
    let result = studio.compute_result.as_ref().unwrap();
    assert_eq!(result.applied_frame, Some(0));
    assert_eq!(result.active_frame, 1);
    assert_eq!(
        studio.compute_source_state_id,
        Some(studio.geometry_state_id)
    );
}

#[test]
fn aligning_an_applied_frame_requires_an_explicit_reapply() {
    use super::{Action, handle_studio_local_action};

    let original = Structure::preset(Preset::Benzene);
    let mut studio = Studio::new(None, original.clone(), None, None, [1; 3]);
    let mut result = run_local_calculation(
        &original,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    // A displaced, stretched frame stays distinct from frame zero after alignment.
    result.task = ComputeTask::GeometryOpt;
    let mut moved = result.frames[0].clone();
    for p in &mut moved.coords {
        p[0] = 1.1 * p[0] + 5.;
    }
    result.frames.push(moved);
    studio.compute_source_state_id = Some(studio.geometry_state_id);
    studio.compute_result = Some(result);

    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    let working = studio.structure.clone();
    let state = studio.geometry_state_id;
    handle_studio_local_action(&mut studio, Action::AlignFrameToStart);
    let result = studio.compute_result.as_ref().unwrap();
    assert_eq!(result.applied_frame, None);
    let aligned = result.frames[1].coords.clone();
    assert_eq!(studio.structure, working);
    assert_eq!(studio.geometry_state_id, state);
    assert_eq!(studio.undo_stack.len(), 1);

    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    assert_eq!(
        studio.compute_result.as_ref().unwrap().applied_frame,
        Some(1)
    );
    assert!(studio.structure.atoms.iter().map(|a| a.xyz).eq(aligned));
    assert_ne!(studio.structure, working);
    let reapplied = studio.structure.clone();
    handle_studio_local_action(&mut studio, Action::RevertTrajectory);
    assert_eq!(studio.structure, original);
    assert_eq!(studio.compute_result.as_ref().unwrap().active_frame, 0);

    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
    handle_studio_local_action(&mut studio, Action::AlignFrameToStart);
    assert_eq!(
        studio.compute_result.as_ref().unwrap().applied_frame,
        Some(0)
    );
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, reapplied);
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, working);
}

#[test]
fn stale_compute_results_are_discarded_and_refused_after_edits() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    let tab_id = app.tab.id;
    let initial_state = app.tab.studio3d.as_ref().unwrap().state_id;
    let fake_res = run_local_calculation(
        &app.tab.studio3d.as_ref().unwrap().structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    );
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute_job.start();
    let job_id = studio.compute_job.id;
    studio.compute_source_state_id = Some(initial_state);
    studio.selection = vec![0];
    // User edits an atom while compute is in flight.
    let _ = app.studio3d_action(super::Action::NudgeSelected([0.5, 0.0, 0.0]));
    let studio = app.tab.studio3d.as_mut().unwrap();
    let edited_x = studio.structure.atoms[0].xyz[0];
    assert!(!studio.compute_job.running());
    studio.compute_job.start();
    // A late completion for the canceled job must leave its replacement active.
    let _ = app.studio3d_action(super::Action::ComputeFinished(
        tab_id,
        job_id,
        initial_state,
        true,
        Ok(fake_res.clone()),
    ));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.compute_result.is_none());
    assert!(studio.compute_job.running());
    // Even if a stale result were somehow present, Apply must refuse to overwrite newer edits.
    if let Some(studio) = &mut app.tab.studio3d {
        studio.compute_result = Some(fake_res);
        studio.compute_source_state_id = Some(initial_state);
    }
    let _ = app.studio3d_action(super::Action::ApplyTrajectoryFrame);
    assert!((app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0] - edited_x).abs() < 1e-6);
}

#[test]
fn linked_2d_update_matches_source_atoms_and_reconciles_bond_deletions() {
    let (mut app, _) = crate::app::App::new();
    // Build a 2D tab with Model A (atoms 1-2, bonded) and Model B (atoms 3-4, bonded).
    let a1 = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::new(0.0, 0.0));
    let a2 = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(30.0, 0.0));
    app.tab.doc.add_bond(a1, a2, 1, "plain");
    let b1 = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(100.0, 0.0));
    let b2 = app
        .tab
        .doc
        .add_atom("S", reshiki::document::Point::new(130.0, 0.0));
    app.tab.doc.add_bond(b1, b2, 1, "plain");

    let make_model = |doc: &reshiki::document::Document, id1: u64, id2: u64| {
        reshiki::models3d::Model3d::new(
            doc,
            vec![
                reshiki::models3d::Placed {
                    id: id1,
                    xyz: [0.0, 0.0, 0.0],
                },
                reshiki::models3d::Placed {
                    id: id2,
                    xyz: [1.4, 0.0, 0.0],
                },
            ],
            Vec::new(),
            reshiki::models3d::ForceField::Mmff94s,
        )
    };
    let model_a = make_model(&app.tab.doc, a1, a2);
    let model_b = make_model(&app.tab.doc, b1, b2);
    assert_eq!(model_a.generated.as_ref().unwrap().bonds, [[0, 1]]);
    app.tab.doc.models.push(model_a);
    app.tab.doc.models.push(model_b);
    let tab_2d = app.tab.id;

    // Open Model A in linked 3D Studio tab.
    let _ = app.studio3d_action(super::Action::OpenLinkedFromSelection);
    // Remove the C-O bond in Studio and send back -> 2D bond (a1, a2) must be removed.
    if let Some(studio) = &mut app.tab.studio3d {
        studio.selection = vec![0, 1];
    }
    let _ = app.studio3d_action(super::Action::RemoveSelectedBond);
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert_eq!(app.tab.id, tab_2d);
    assert!(
        !app.tab
            .doc
            .bonds
            .iter()
            .any(|b| (b.a == a1 && b.b == a2) || (b.a == a2 && b.b == a1)),
        "bond deleted in Studio must be removed from linked 2D drawing"
    );
    assert!(
        app.tab
            .doc
            .bonds
            .iter()
            .any(|b| (b.a == b1 && b.b == b2) || (b.a == b2 && b.b == b1)),
        "unrelated molecule B bond must stay untouched"
    );

    let reopened =
        reshiki::document::Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    for doc in [&app.tab.doc, &reopened] {
        let model = &doc.models[0];
        assert_eq!(model.frame_sources(), [Some(a1), Some(a2)]);
        assert!(model.generated.as_ref().unwrap().bonds.is_empty());
        assert!(!model.is_stale(doc));
        let geometry = reshiki::models3d::export_geometry::geometry(doc, model).unwrap();
        assert_eq!(geometry.balls.len(), 2);
        assert!(geometry.bonds.is_empty());
        let studio = Structure::from_document_model(doc, 0).unwrap();
        assert!(
            studio.bonds.is_empty(),
            "reopening must keep the last bond deleted"
        );
        assert_eq!(doc.models[1].generated.as_ref().unwrap().bonds, [[0, 1]]);
    }

    // Now delete Model A in the 2D tab so Model B shifts to index 0, then switch to 3D tab and SendTo2d.
    let b_pos_before = app.tab.doc.models[1].frame_positions();
    app.tab.doc.models.remove(0);
    assert_eq!(app.tab.doc.models.len(), 1);
    app.select_tab(1);
    if let Some(studio) = &mut app.tab.studio3d {
        studio.selection = vec![0];
    }
    let _ = app.studio3d_action(super::Action::NudgeSelected([-2.0, 0.0, 0.0]));
    let _ = app.studio3d_action(super::Action::SendTo2d);
    // Model B at index 0 must NOT be overwritten; Studio inserts a new model instead.
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.models[0].frame_positions(), b_pos_before);
}

#[test]
fn linked_2d_update_preserves_a_hydrogen_reparented_in_another_studio() {
    use super::Action;

    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let first = app.tab.id;
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let left = s.add_atom("C", [0., 0., 0.], None);
    let right = s.add_atom("C", [1.54, 0., 0.], Some(left));
    let h = s.add_atom("H", [0.77, 0.8, 0.], Some(left));
    let _ = app.studio3d_action(Action::SendTo2d);
    let positions = app.tab.doc.models[0].frame_positions();
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let second = app.tab.id;

    // Only the model hydrogen's parent changes. The drawing graph and coordinates stay fixed.
    app.select_tab(app.tab_index(first).unwrap());
    app.tab.studio3d.as_mut().unwrap().selection = vec![left, h];
    let _ = app.studio3d_action(Action::RemoveSelectedBond);
    app.tab.studio3d.as_mut().unwrap().selection = vec![right, h];
    let _ = app.studio3d_action(Action::SetSelectedBond(1));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);
    let updated = app.tab.doc.models[0].clone();
    assert_eq!(updated.frame_positions(), positions);
    assert_eq!(updated.hydrogens[0].parent, updated.atoms[right].id);

    app.select_tab(app.tab_index(second).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.models[0], updated);
    let copy = &app.tab.doc.models[1];
    assert_eq!(copy.hydrogens[0].parent, copy.atoms[left].id);
}

#[test]
fn elements_cover_full_periodic_table_and_reject_unknown_symbols() {
    assert_eq!(super::structure::element_info("Se").0, 34);
    assert_eq!(super::structure::element_info("V").0, 23);
    assert_eq!(super::structure::element_info("W").0, 74);
    assert!((super::structure::element_mass("W", None) - 183.84).abs() < 0.1);
    assert_eq!(super::structure::element_info("Xx").0, 0);

    let mut s = Structure::preset(Preset::Ethanol);
    s.atoms[0].element = "Xx".into();
    assert!(s.validate_elements().is_err());
    assert!(s.to_qc_frame(0, 1).is_none());
    let err = generate_files(&s, &InputConfig::default(), &ComputeConfig::default())
        .expect_err("unknown element must be rejected before input export");
    assert!(err.contains("Xx"));
}

#[test]
fn oversized_slab_cleave_fails_without_modifying_structure_and_002_matches_001() {
    // Equivalent Miller indices (0, 0, 2) must reduce to (0, 0, 1).
    let mut s001 = Structure::preset(Preset::CsPbI3Perovskite);
    let mut s002 = Structure::preset(Preset::CsPbI3Perovskite);
    let d001 = s001.miller_d_spacing(0, 0, 1).expect("d(001)");
    let d002 = s002.miller_d_spacing(0, 0, 2).expect("d(002)");
    assert!((d001 - d002).abs() < 1e-9);
    let n1 = s001.cleave_miller_slab(0, 0, 1, 1, 10.0).expect("(001)");
    let n2 = s002.cleave_miller_slab(0, 0, 2, 1, 10.0).expect("(002)");
    assert_eq!(n1, n2);

    // Oversized slab cleave must return Err and leave original bulk structure intact.
    let mut big = Structure::preset(Preset::CsPbI3Perovskite);
    big.bake_supercell([6, 6, 6]).expect("216*5 = 1080 atoms");
    assert_eq!(big.bake_supercell([2, 1, 1]).unwrap(), 2160);
    assert_eq!(big.to_qc_frame(0, 1).unwrap().numbers.len(), 2160);
    let before = big.clone();
    let err = big
        .cleave_miller_slab(1, 0, 0, 12, 10.0)
        .expect_err("a slab larger than a calculation frame must fail");
    assert!(err.contains("limit"));
    assert_eq!(
        big, before,
        "failed cleave must not mutate working structure"
    );
}

#[test]
fn cell_opt_preserves_frozen_atoms_and_relaxes_pressurized_symmetric_crystal() {
    // Uniformly stretched symmetric cubic CsPbI3: atomic forces cancel by symmetry (fmax ≈ 0)
    // while hydrostatic pressure is nonzero -> CellOpt must still relax the cell.
    let mut stretched = Structure::preset(Preset::CsPbI3Perovskite);
    let mut cell = stretched.cell.expect("cell");
    for v in &mut cell.vectors {
        *v = super::structure::scale3(*v, 1.06);
    }
    for a in &mut stretched.atoms {
        a.xyz = super::structure::scale3(a.xyz, 1.06);
    }
    stretched.cell = Some(cell);
    let start_a = cell.parameters()[0];
    let cfg = ComputeConfig {
        task: ComputeTask::CellOpt,
        steps_input: "30".into(),
        ..ComputeConfig::default()
    };
    let res = run_local_calculation(&stretched, &cfg);
    assert!(
        res.frames.len() > 1,
        "stretched symmetric crystal under pressure must not exit at step 0"
    );
    let end_a = res.frames.last().unwrap().cell.unwrap().parameters()[0];
    assert!(
        end_a < start_a - 0.05,
        "CellOpt should shrink stretched cell ({start_a:.3} -> {end_a:.3})"
    );

    // Frozen sites follow the cell without moving relative to its lattice.
    stretched.atoms[1].frozen = true;
    let frozen = cell.fractional(stretched.atoms[1].xyz).unwrap();
    let res_frozen = run_local_calculation(&stretched, &cfg);
    assert!(res_frozen.frames.len() > 1);
    for frame in &res_frozen.frames {
        let frac = frame.cell.unwrap().fractional(frame.coords[1]).unwrap();
        assert!(super::structure::len3(super::structure::sub3(frac, frozen)) < 1e-9);
        assert_eq!(frame.forces[1], [0.; 3]);
    }
}

#[test]
fn compute_view_at_frame_zero_does_not_panic() {
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Pt111Slab),
        Some(Preset::Pt111Slab),
        None,
        [1, 1, 1],
    );
    studio.page = super::InspectorPage::Compute;
    let mut res = run_local_calculation(&studio.structure, &ComputeConfig::default());
    res.active_frame = 0;
    studio.compute_result = Some(res);
    // Building the iced view tree at frame 0 must not underflow/panic in debug builds.
    let _tree = super::view::view(
        &studio,
        reshiki::canvas_theme::CanvasTheme::Light,
        reshiki::canvas_theme::ColorTheme::default(),
        384.,
        false,
        None,
        Default::default(),
        None,
        None,
        &[],
        Vec::new(),
    );
}

#[test]
fn closing_window_during_studio_save_completes_exit_without_freezing() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let studio_id = app.tab.id;
    let state_id = app.tab.studio3d.as_ref().unwrap().state_id;
    // Simulate Save As in progress on an already-clean tab while the window closes.
    app.file_io.saving = true;
    app.file_io.saving_tab = Some(studio_id);
    let win_id = iced::window::Id::unique();
    let _ = app.close_after_recovery(win_id);
    assert!(app.exit.closing());
    assert!(
        !app.exit.committed(),
        "exit waits while Studio save is running"
    );
    // Delivering SavedStudioDoc through App::update must bypass exit_gate, clear file_io.saving,
    // and let start_autosave() finish exiting cleanly.
    let _ = app.update(crate::app::Message::Studio3d(
        super::Action::SavedStudioDoc(studio_id, state_id, Ok(None)),
    ));
    assert!(!app.file_io.saving);
    assert!(
        app.exit.committed(),
        "exit must complete once Studio save finishes"
    );
}

#[test]
fn display_setting_changes_do_not_discard_valid_calculations() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
    let tab_id = app.tab.id;
    let geom_id = app.tab.studio3d.as_ref().unwrap().geometry_state_id;
    let local_res = run_local_calculation(
        &app.tab.studio3d.as_ref().unwrap().structure,
        &app.tab.studio3d.as_ref().unwrap().compute,
    );
    let _ = app.studio3d_action(super::Action::RunLocalPreview);
    let job_id = app.tab.studio3d.as_ref().unwrap().compute_job.id;
    assert!(app.tab.studio3d.as_ref().unwrap().compute_job.running());
    assert!(!app.tab.studio3d.as_ref().unwrap().compute_is_worker);
    let _ = app.studio3d_action(super::Action::ComputeFinished(
        tab_id,
        job_id,
        geom_id,
        false,
        Ok(local_res),
    ));
    assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
    let expected_final_xyz = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .compute_result
        .as_ref()
        .unwrap()
        .current_frame()
        .unwrap()
        .coords[0];

    // Changing ghost repeat, opacity, or cell box visibility must keep the calculation valid.
    let _ = app.studio3d_action(super::Action::SetRepeat(0, 3));
    let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.55));
    let _ = app.studio3d_action(super::Action::EndSliderDrag);
    let _ = app.studio3d_action(super::Action::ToggleShowCell);
    assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());

    // Clicking Apply must still apply the computed coordinates.
    let _ = app.studio3d_action(super::Action::ApplyTrajectoryFrame);
    assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
    let applied_xyz = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz;
    assert!(super::structure::len3(super::structure::sub3(applied_xyz, expected_final_xyz)) < 1e-6);

    // Changing display settings during an in-flight worker job must also still accept ComputeFinished.
    let tab_id = app.tab.id;
    let geom_id = app.tab.studio3d.as_ref().unwrap().geometry_state_id;
    let fake_res = run_local_calculation(
        &app.tab.studio3d.as_ref().unwrap().structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    );
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute_result = None;
    studio.compute_job.start();
    let job_id = studio.compute_job.id;
    studio.compute_is_worker = true;
    studio.compute_source_state_id = Some(geom_id);
    let _ = app.studio3d_action(super::Action::SetRepeat(1, 3));
    let _ = app.studio3d_action(super::Action::ComputeFinished(
        tab_id,
        job_id,
        geom_id,
        true,
        Ok(fake_res),
    ));
    assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
}

#[test]
fn overlapping_save_clears_other_tabs_pending_close() {
    let (mut app, _) = crate::app::App::new();
    let tab_a = app.tab.id;
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let tab_b = app.tab.id;
    assert_ne!(tab_a, tab_b);
    // Tab A is already saving while the user closes dirty Studio tab B and chooses Save.
    app.file_io.saving = true;
    app.file_io.saving_tab = Some(tab_a);
    app.pending = Some(crate::app::Pending::CloseTab(tab_b));
    let _ = app.save_studio3d_document(false, None);
    assert!(
        app.pending.is_none(),
        "overlapping save from another tab must clear pending close"
    );
    assert!(app.status.contains("already in progress"));
}

#[test]
fn preset_and_unnormalized_bonds_can_be_edited_and_removed() {
    for preset in [Preset::Caffeine, Preset::Benzene, Preset::Ferrocene] {
        let s = Structure::preset(preset);
        assert!(
            s.bonds.iter().all(|b| b.a < b.b),
            "{preset:?} must normalize all stored bonds"
        );
    }
    let mut caff = Structure::preset(Preset::Caffeine);
    assert_eq!(caff.bonds.len(), 25);
    caff.toggle_or_set_bond(5, 0, 2);
    assert_eq!(
        caff.bonds.len(),
        25,
        "updating bond (5, 0) must edit existing bond instead of duplicating"
    );
    assert!(
        caff.bonds
            .iter()
            .any(|b| b.a == 0 && b.b == 5 && b.order == 2)
    );
    caff.remove_bond(5, 0);
    assert_eq!(caff.bonds.len(), 24, "removing bond (5, 0) must delete it");

    // Even if a raw unnormalized bond (5, 0) is present, both methods must match it.
    caff.bonds.push(super::structure::Bond3 {
        a: 5,
        b: 0,
        order: 1,
    });
    caff.toggle_or_set_bond(0, 5, 2);
    assert_eq!(caff.bonds.len(), 25);
    assert!(
        caff.bonds
            .iter()
            .any(|b| b.a == 0 && b.b == 5 && b.order == 2)
    );
    caff.remove_bond(0, 5);
    assert_eq!(caff.bonds.len(), 24);
}

#[test]
fn md_local_preview_is_rejected_even_when_worker_is_configured() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    {
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.compute.mlip_model = super::compute::MlipModel::UmaS1p1;
        studio.compute.task = ComputeTask::MolecularDynamics;
        // Point worker_cmd at a real executable so worker_is_available() is true.
        studio.compute.worker_cmd = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(studio.compute.worker_is_available());
        assert!(studio.compute.unavailability_reason(false, false).is_none());
        assert!(studio.compute.unavailability_reason(false, true).is_some());
    }
    let _ = app.studio3d_action(super::Action::RunLocalPreview);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(!studio.compute_job.running());
    assert!(studio.compute_result.is_none());
    assert!(studio.status.contains("NVT MD"));
}

#[test]
fn local_preview_runs_in_background_and_respects_cancellation() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    let initial_worker_status = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .compute
        .worker_status
        .clone();
    let _ = app.studio3d_action(super::Action::RunLocalPreview);
    {
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.compute_job.running());
        assert!(!studio.compute_is_worker);
    }
    let _ = app.studio3d_action(super::Action::CancelCompute);
    {
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(!studio.compute_job.running());
        assert_eq!(studio.compute.worker_status, initial_worker_status);
        assert_eq!(studio.status, "Calculation canceled");
    }
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let s = Structure::preset(Preset::Caffeine);
    let err = super::compute::run_local_calculation_cancellable(
        &s,
        &ComputeConfig::default(),
        Some(&cancel),
    )
    .unwrap_err();
    assert!(err.contains("canceled"));
}

#[test]
fn dialogs_take_escape_and_block_edits_before_studio_shortcuts() {
    use crate::app::Message;
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.selection = vec![0];
    let original = studio.structure.atoms.clone();
    app.updates.open = true;
    let _ = app.update(Message::Delete);
    let _ = app.update(Message::Escape);
    assert!(!app.updates.open);
    app.commands.open = true;
    let _ = app.update(Message::SelectAll);
    let _ = app.update(Message::Escape);
    assert!(!app.commands.open);
    app.help_open = true;
    let _ = app.update(Message::Escape);
    assert!(!app.help_open);
    app.tabs.menu = true;
    let _ = app.update(Message::Escape);
    assert!(!app.tabs.menu);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.structure.atoms, original);
    assert_eq!(studio.selection, vec![0]);
    let _ = app.update(Message::Escape);
    assert!(app.tab.studio3d.as_ref().unwrap().selection.is_empty());
}

#[test]
fn studio3d_shortcuts_run_through_gate_without_capturing_file_shortcuts() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    let initial_atoms = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
    app.tab.studio3d.as_mut().unwrap().selection = vec![0];

    // DeleteKey from global shortcut subscription (after unfocused widgets) deletes selected atom.
    let _ = app.update(crate::app::Message::Shortcut(
        crate::app::shortcuts::Action::DeleteKey,
    ));
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
        initial_atoms - 1
    );

    // Undo restores it cleanly.
    let _ = app.update(crate::app::Message::Undo);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
        initial_atoms
    );

    // 2D-only shortcuts like ContextKey must not mutate the hidden 2D document.
    let doc_before = app.tab.doc.clone();
    let _ = app.update(crate::app::Message::ContextKey("c".into()));
    assert_eq!(app.tab.doc, doc_before);
}

#[test]
fn native_models3d_scene_renders_molecules_and_periodic_crystals_with_crossings() {
    for preset in [
        Preset::Caffeine,
        Preset::CsPbI3Perovskite,
        Preset::Pt111Slab,
    ] {
        let s = Structure::preset(preset);
        let opts = super::structure::RenderSceneOptions {
            coords_override: None,
            cell_override: None,
            rotation: [1.0, 0.0, 0.0, 0.0],
            repeat: if preset.is_periodic() {
                [2, 2, 1]
            } else {
                [1, 1, 1]
            },
            copy_opacity: 0.34,
            show_cell: true,
            show_hydrogens: true,
            show_bond_orders: true,
            style: reshiki::models3d::Style::BallStick,
            look: reshiki::models3d::Look::Flat,
            labels: reshiki::models3d::Labels::Heteroatoms,
            perspective: 0.14,
            canvas_theme: reshiki::canvas_theme::CanvasTheme::Light,
            color_theme: reshiki::canvas_theme::ColorTheme::default(),
        };
        let doc = s.to_reshiki_document(opts);
        let model = doc.models.first().expect("model present");
        if let Some(lattice) = s.cell {
            let cell = model.cell.as_ref().expect("periodic cell present");
            assert!(
                !cell.crossing.is_empty(),
                "{preset:?} must populate periodic crossing bonds for native renderer"
            );
            // Every crossing endpoint must match a document atom in the model.
            let model_ids: std::collections::HashSet<u64> =
                model.atoms.iter().map(|a| a.id).collect();
            for c in &cell.crossing {
                assert!(
                    model_ids.contains(&c.a) && model_ids.contains(&c.b),
                    "{preset:?} crossing ({}, {}) must match model atom IDs",
                    c.a,
                    c.b
                );
            }
            // Direct doc.bonds must never contain cross-cell diagonal wrapping sticks.
            let pos_by_id: std::collections::HashMap<u64, [f64; 3]> = model
                .atoms
                .iter()
                .map(|a| (a.id, a.xyz.map(f64::from)))
                .collect();
            for bond in &doc.bonds {
                let pa = pos_by_id[&bond.a];
                let pb = pos_by_id[&bond.b];
                let direct_d = super::structure::len3(super::structure::sub3(pb, pa));
                let min_d = super::structure::len3(lattice.minimum_image(pa, pb));
                assert!(
                    direct_d <= min_d + 0.06,
                    "{preset:?} direct bond ({}, {}) wraps across cell: direct={direct_d:.2} vs min={min_d:.2}",
                    bond.a,
                    bond.b
                );
            }
        }
        let (lo, hi) = reshiki::models3d::frame(&doc, model).expect("frame bounds");
        assert!(hi.x > lo.x && hi.y > lo.y);
        let prims = reshiki::scene::primitives(&doc);
        assert!(
            !prims.is_empty(),
            "{preset:?} must emit native 3D primitives"
        );
        let xyzs: Vec<[f32; 3]> = s.atoms.iter().map(|a| a.xyz.map(|v| v as f32)).collect();
        let projected = reshiki::models3d::project(&doc, model, &xyzs).expect("projected");
        assert_eq!(projected.len(), s.atoms.len());
    }
}

#[test]
fn gaussview_element_fragments_substitute_hydrogens_and_add_valence() {
    use super::structure::{ElementGeometry, ElementPlacement};

    let mut s = Structure::empty();
    let c0 = s
        .place_element_fragment(
            "C",
            ElementGeometry::default_for("C"),
            ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
        )
        .expect("place CH4");
    assert_eq!(c0, 0);
    assert_eq!(s.atoms.len(), 5);
    assert_eq!(s.bonds.len(), 4);

    // Saturated CH4 carbon refuses a 5th bond and AddValence.
    assert!(s.add_single_valence_h(c0).is_err());
    assert!(
        s.place_element_fragment(
            "C",
            ElementGeometry::Tetrahedral,
            ElementPlacement::AttachToAtom(c0),
        )
        .is_err()
    );

    // 2. Clicking an H on Methane with O (Bent) converts CH4 -> Methanol (CH3OH: 6 atoms, 5 bonds).
    let h_idx = s.atoms.iter().position(|a| a.element == "H").unwrap();
    let o_idx = s
        .place_element_fragment(
            "O",
            ElementGeometry::default_for("O"),
            ElementPlacement::ReplaceHydrogen(h_idx),
        )
        .expect("replace H with -OH");
    assert_eq!(s.atoms[o_idx].element, "O");
    assert_eq!(s.atoms.len(), 6);
    assert_eq!(s.bonds.len(), 5);

    // 3. Clicking an H on Methanol's carbon with C (Tetrahedral) -> Ethanol (C2H5OH: 9 atoms, 8 bonds).
    let h_on_c = s
        .bonds
        .iter()
        .find_map(|b| {
            let other = if b.a == 0 {
                b.b
            } else if b.b == 0 {
                b.a
            } else {
                return None;
            };
            (s.atoms[other].element == "H").then_some(other)
        })
        .unwrap();
    s.place_element_fragment(
        "C",
        ElementGeometry::Tetrahedral,
        ElementPlacement::ReplaceHydrogen(h_on_c),
    )
    .expect("replace H with -CH3");
    assert_eq!(s.atoms.len(), 9);
    assert_eq!(s.bonds.len(), 8);

    // 4. Add Valence (+H) adds 1 H along rotation-invariant VSEPR open directions.
    let mut bare_c = Structure::empty();
    bare_c.add_atom("C", [0.0, 0.0, 0.0], None);
    let h1 = bare_c.add_single_valence_h(0).expect("H1");
    let h2 = bare_c.add_single_valence_h(0).expect("H2");
    let h3 = bare_c.add_single_valence_h(0).expect("H3");
    let h4 = bare_c.add_single_valence_h(0).expect("H4");
    assert!(bare_c.add_single_valence_h(0).is_err(), "CH4 is saturated");
    assert_eq!(bare_c.atoms.len(), 5);
    assert_eq!(bare_c.bonds.len(), 4);
    for &(i, j) in &[(h1, h2), (h1, h3), (h2, h3), (h1, h4), (h2, h4), (h3, h4)] {
        let ang = bare_c.measure_angle_deg(i, 0, j).unwrap();
        assert!(
            (ang - 109.47).abs() < 3.0,
            "CH4 tetrahedral angle ({i}, 0, {j}) should be ~109.5°, got {ang:.2}°"
        );
    }

    // 5. TrigonalPyramidal NH3 must have exact symmetric ~107° H-N-H angles.
    let mut nh3 = Structure::empty();
    let n_idx = nh3
        .place_element_fragment(
            "N",
            ElementGeometry::TrigonalPyramidal,
            ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
        )
        .expect("NH3");
    assert_eq!(nh3.atoms.len(), 4);
    for &(i, j) in &[(1, 2), (1, 3), (2, 3)] {
        let ang = nh3.measure_angle_deg(i, n_idx, j).unwrap();
        assert!(
            (ang - 107.0).abs() < 1.0,
            "NH3 H-N-H angle should be 107.0°, got {ang:.2}°"
        );
    }

    // 6. Alt+click replacing a Benzene C with N trims excess H -> Pyridine (C5H5N: 11 atoms, 11 bonds).
    let mut benz = Structure::preset(Preset::Benzene);
    assert_eq!(benz.atoms.len(), 12);
    benz.place_element_fragment(
        "N",
        ElementGeometry::TrigonalPlanar,
        ElementPlacement::ReplaceAtomInPlace(0),
    )
    .expect("replace C with N");
    assert_eq!(benz.atoms.len(), 11, "Pyridine has 11 atoms (C5H5N)");
    assert_eq!(benz.bonds.len(), 11, "Pyridine has 11 bonds");

    // 7. Replacing H on CH4 with =O (Terminal) drops a sibling H -> Formaldehyde CH2O (4 atoms, 3 bonds).
    let mut ch4 = Structure::empty();
    ch4.place_element_fragment(
        "C",
        ElementGeometry::Tetrahedral,
        ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
    )
    .expect("CH4");
    let h_sub = ch4.atoms.iter().position(|a| a.element == "H").unwrap();
    ch4.place_element_fragment(
        "O",
        ElementGeometry::Terminal,
        ElementPlacement::ReplaceHydrogen(h_sub),
    )
    .expect("CH4 -> CH2O");
    assert_eq!(ch4.atoms.len(), 4, "Formaldehyde CH2O has 4 atoms");
    assert!(
        ch4.bonds.iter().any(|b| b.order == 2),
        "must have C=O double bond"
    );

    // 8. Bond tool cycles order 1 -> 2 -> 3 -> 1.
    let mut h2 = Structure::empty();
    let a = h2.add_atom("C", [0.0, 0.0, 0.0], None);
    let b = h2.add_atom("C", [1.5, 0.0, 0.0], None);
    assert_eq!(h2.cycle_bond_order(a, b), 1);
    assert_eq!(h2.cycle_bond_order(a, b), 2);
    assert_eq!(h2.cycle_bond_order(a, b), 3);
    assert_eq!(h2.cycle_bond_order(a, b), 1);
}

#[test]
fn new_3d_tab_starts_empty_and_context_menu_does_not_mutate_atoms() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    {
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(
            studio.structure.atoms.is_empty(),
            "new standalone 3D tab must start empty"
        );
        assert_eq!(studio.tool, super::Tool::Select);
        assert_eq!(studio.label_mode, super::LabelMode::None);
    }
    // Sending an empty 3D tab to 2D is a clean no-op (stays on 3D tab, creates no empty model).
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert!(app.tab.studio3d.is_some());
    // Ghost opacity slider handler honors the full 0.05..=0.80 range, including the 0.14 slab default.
    let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.14));
    assert!((app.tab.studio3d.as_ref().unwrap().copy_opacity - 0.14).abs() < 1e-4);
    let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.05));
    assert!((app.tab.studio3d.as_ref().unwrap().copy_opacity - 0.05).abs() < 1e-4);

    // Load a preset, then verify right-click ContextMenu selects atom without mutating structure.
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
    let before = app.tab.studio3d.as_ref().unwrap().structure.clone();
    let _ = app.studio3d_action(super::Action::Viewport(super::ViewportEvent::ContextMenu {
        pos: iced::Point::new(120.0, 140.0),
        atom: Some(2),
    }));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.structure, before);
    assert_eq!(studio.selection, vec![2]);
    assert!(studio.context_menu.is_some());
    let _ = app.studio3d_action(super::Action::CloseContextMenu);
    assert!(app.tab.studio3d.as_ref().unwrap().context_menu.is_none());
}

fn check_single_atom_pick(tool: super::Tool, events: &[super::ViewportEvent]) {
    use super::{Action, handle_studio_local_action};

    let mut structure = Structure::empty();
    structure.add_atom("C", [0.; 3], None);
    let [x, y, z] = [1.235678, 0.7, -0.365432];
    structure.add_atom("C", [x, y, z], None);
    structure.atoms[1].isotope = Some(13);
    structure.atoms[1].magmom = 1.5;
    let mut tab = Studio::new(None, structure, None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
    handle_studio_local_action(&mut tab, Action::SetTool(tool));
    for event in events {
        handle_studio_local_action(&mut tab, Action::Viewport(event.clone()));
    }
    assert_eq!(tab.selection, [1]);
    assert_eq!(tab.atom_isotope_input, "13");
    assert_eq!(tab.atom_magmom_input, "1.5");
    assert!(!tab.can_undo());
    handle_studio_local_action(&mut tab, Action::SetAtomCoord(1, "2".into()));
    handle_studio_local_action(&mut tab, Action::ApplyAtomCoords);
    assert_eq!(tab.structure.atoms[1].xyz, [x, 2., z]);
    assert_eq!(tab.structure.atoms[0].xyz, [0.; 3]);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure.atoms[1].xyz, [x, y, z]);
    assert!(!tab.can_undo());
}

#[test]
fn bond_anchor_refreshes_the_selected_atom_fields() {
    check_single_atom_pick(
        super::Tool::Bond,
        &[super::ViewportEvent::ClickAtom {
            index: 1,
            additive: false,
            alt: false,
        }],
    );
}

#[test]
fn move_click_without_drag_refreshes_the_selected_atom_fields() {
    check_single_atom_pick(
        super::Tool::Move,
        &[
            super::ViewportEvent::BeginAtomDrag {
                index: 1,
                frame: None,
            },
            super::ViewportEvent::EndAtomDrag,
        ],
    );
}

#[test]
fn box_and_lasso_selection_region_and_shortcuts_work() {
    use iced::Point;

    // Point-in-polygon check on a concave L-shaped lasso polygon.
    let lasso = vec![
        Point::new(0.0, 0.0),
        Point::new(100.0, 0.0),
        Point::new(100.0, 40.0),
        Point::new(40.0, 40.0),
        Point::new(40.0, 100.0),
        Point::new(0.0, 100.0),
    ];
    assert!(super::viewport::point_in_polygon(
        Point::new(20.0, 20.0),
        &lasso
    ));
    assert!(super::viewport::point_in_polygon(
        Point::new(20.0, 80.0),
        &lasso
    ));
    assert!(!super::viewport::point_in_polygon(
        Point::new(80.0, 80.0),
        &lasso
    ));

    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Select);

    // 'l' switches to Lasso, 's' switches to Box Select, 'v' returns to Arrow (Select).
    let _ = app.update(crate::app::Message::ContextKey("l".into()));
    assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Lasso);
    let _ = app.update(crate::app::Message::ContextKey("s".into()));
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().tool,
        super::Tool::BoxSelect
    );
    let _ = app.update(crate::app::Message::ContextKey("v".into()));
    assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Select);

    // SelectRegion replaces selection, and additive=true extends it without duplicates.
    let _ = app.studio3d_action(super::Action::Viewport(
        super::ViewportEvent::SelectRegion {
            indices: vec![0, 1],
            additive: false,
        },
    ));
    assert_eq!(app.tab.studio3d.as_ref().unwrap().selection, vec![0, 1]);
    let _ = app.studio3d_action(super::Action::Viewport(
        super::ViewportEvent::SelectRegion {
            indices: vec![1, 2, 2, 3, 1],
            additive: true,
        },
    ));
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().selection,
        vec![0, 1, 2, 3]
    );
}

#[test]
fn internal_coordinate_end_modes_and_ring_safety() {
    use super::structure::{CoordMoveMode, len3, sub3};

    // Ethanol: C0 - C1 - O2 - H8 (plus hydrogens on C0: 3,4,5 and C1: 6,7)
    let base = Structure::preset(Preset::Ethanol);
    let c0 = 0;
    let c1 = 1;
    let o2 = 2;

    // 1. Bond length: Fix C0, Move C1 Group -> C0 stays fixed, C1 AND O2 translate identically.
    let mut s = base.clone();
    let orig_c0 = s.atoms[c0].xyz;
    let orig_c1_o2 = s.measure_distance(c1, o2).unwrap();
    assert!(s.set_bond_length_with_modes(c0, c1, 2.0, CoordMoveMode::Fixed, CoordMoveMode::Group));
    assert!(len3(sub3(s.atoms[c0].xyz, orig_c0)) < 1e-9);
    assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);
    assert!((s.measure_distance(c1, o2).unwrap() - orig_c1_o2).abs() < 1e-6);

    // 2. Bond length: Move C0 Group, Fix C1 -> C1 & O2 stay fixed, C0 & its H's move.
    let mut s = base.clone();
    let orig_c1 = s.atoms[c1].xyz;
    assert!(s.set_bond_length_with_modes(c0, c1, 2.0, CoordMoveMode::Group, CoordMoveMode::Fixed));
    assert!(len3(sub3(s.atoms[c1].xyz, orig_c1)) < 1e-9);
    assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);

    // 3. Bond length: Group / Group (symmetric) -> both C0 and C1 move by equal half-shift.
    let mut s = base.clone();
    let d0 = s.measure_distance(c0, c1).unwrap();
    assert!(s.set_bond_length_with_modes(
        c0,
        c1,
        d0 + 0.4,
        CoordMoveMode::Group,
        CoordMoveMode::Group
    ));
    assert!((len3(sub3(s.atoms[c0].xyz, base.atoms[c0].xyz)) - 0.2).abs() < 1e-6);
    assert!((len3(sub3(s.atoms[c1].xyz, base.atoms[c1].xyz)) - 0.2).abs() < 1e-6);

    // 4. Bond length: Fix C0, Move C1 Atom only -> O2 does NOT move.
    let mut s = base.clone();
    let orig_o2 = s.atoms[o2].xyz;
    assert!(s.set_bond_length_with_modes(c0, c1, 2.0, CoordMoveMode::Fixed, CoordMoveMode::Atom));
    assert!(len3(sub3(s.atoms[o2].xyz, orig_o2)) < 1e-9);
    assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);

    // 5. Ring safety: editing C0-C1 in Benzene with Group mode must NOT drag C3..C5 around ring.
    let mut benz = Structure::preset(Preset::Benzene);
    let orig_c3 = benz.atoms[3].xyz;
    assert!(benz.set_bond_length_with_modes(0, 1, 1.7, CoordMoveMode::Fixed, CoordMoveMode::Group));
    assert!(
        len3(sub3(benz.atoms[3].xyz, orig_c3)) < 1e-9,
        "ring bond stretch must fall back to moving only atom 1 without tearing ring"
    );

    // 6. Angle C0-C1-O2: Group / Group moves both ends symmetrically to exact target angle.
    let mut s = base.clone();
    assert!(s.set_bond_angle_deg_with_modes(
        c0,
        c1,
        o2,
        125.0,
        CoordMoveMode::Group,
        CoordMoveMode::Group
    ));
    assert!((s.measure_angle_deg(c0, c1, o2).unwrap() - 125.0).abs() < 1e-4);
    assert!(len3(sub3(s.atoms[c0].xyz, base.atoms[c0].xyz)) > 0.05);
    assert!(len3(sub3(s.atoms[o2].xyz, base.atoms[o2].xyz)) > 0.05);

    // 7. Dihedral H3-C0-C1-O2: Fix / Group rotates ALL of C1's substituents (O2 AND C1's H's)
    // together around C0-C1 while keeping C0's H3 fixed.
    let h_on_c0 = base
        .bonds
        .iter()
        .find_map(|b| {
            let o = if b.a == c0 {
                b.b
            } else if b.b == c0 {
                b.a
            } else {
                return None;
            };
            (base.atoms[o].element == "H").then_some(o)
        })
        .unwrap();
    let h_on_c1 = base
        .bonds
        .iter()
        .find_map(|b| {
            let o = if b.a == c1 {
                b.b
            } else if b.b == c1 {
                b.a
            } else {
                return None;
            };
            (base.atoms[o].element == "H").then_some(o)
        })
        .unwrap();
    let mut s = base.clone();
    let orig_o_h_dist = s.measure_distance(o2, h_on_c1).unwrap();
    assert!(s.set_dihedral_deg_with_modes(
        [h_on_c0, c0, c1, o2],
        120.0,
        CoordMoveMode::Fixed,
        CoordMoveMode::Group
    ));
    assert!((s.measure_dihedral_deg(h_on_c0, c0, c1, o2).unwrap() - 120.0).abs() < 1e-4);
    assert!(len3(sub3(s.atoms[h_on_c0].xyz, base.atoms[h_on_c0].xyz)) < 1e-9);
    assert!(
        (s.measure_distance(o2, h_on_c1).unwrap() - orig_o_h_dist).abs() < 1e-6,
        "rotating C1 group must keep rigid O-C1-H geometry intact"
    );
}

#[test]
fn native_forcefield_clean_gaussview_and_materials_tools_work() {
    use super::compute::{
        BackendFamily, ForceFieldKind, quick_clean_geometry, run_native_forcefield,
    };
    use super::structure::{AdsorbateKind, AdsorbateSite, SolventKind};

    // 1. Native COSMolKit MMFF94s force field relaxes perturbed Ethanol & respects frozen atoms.
    let mut eth = Structure::preset(Preset::Ethanol);
    eth.atoms[0].frozen = true;
    let frozen_pos = eth.atoms[0].xyz;
    eth.atoms[2].xyz[0] += 0.35; // Stretch C-O
    let cfg = ComputeConfig {
        family: BackendFamily::ForceField,
        force_field: ForceFieldKind::Mmff94s,
        task: ComputeTask::GeometryOpt,
        ..ComputeConfig::default()
    };
    let ff_res = run_native_forcefield(&eth, &cfg).expect("native MMFF94s");
    assert!(ff_res.executed_backend.contains("Native MMFF94s"));
    assert!(ff_res.final_frame().unwrap().delta_e_ev.unwrap() < 0.0);
    let p0 = ff_res.final_frame().unwrap().coords[0];
    assert!(super::structure::len3(super::structure::sub3(p0, frozen_pos)) < 1e-6);

    // Quick Clean cleans distorted Ethanol cleanly in place.
    let msg = quick_clean_geometry(&mut eth).expect("quick clean");
    assert!(msg.contains("Cleaned"));

    // 2. GaussView Duplicate, Point-Group Symmetry, Stereocenter Inversion, ModRedundant + MAGMOM.
    let mut benz = Structure::preset(Preset::Benzene);
    assert_eq!(benz.detect_point_group(0.05), "D6h");
    benz.atoms[0].xyz[2] += 0.06;
    let pg = benz.symmetrize(0.15);
    assert!(pg == "D6h" || pg == "D2h" || pg == "C2v" || pg == "Cs");
    let dup = benz.duplicate_atoms(&[0, 1, 6, 7], [3.0, 0.0, 0.0]);
    assert_eq!(dup.len(), 4);
    assert_eq!(benz.atoms.len(), 16);

    // Chiral inversion on tetrahedral CHBrClF flips signed volume of the 4 neighbors.
    let mut chiral = Structure::empty();
    let c0 = chiral
        .place_element_fragment(
            "C",
            super::structure::ElementGeometry::Tetrahedral,
            super::structure::ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
        )
        .unwrap();
    chiral.atoms[1].element = "F".into();
    chiral.atoms[2].element = "Cl".into();
    chiral.atoms[3].element = "Br".into();
    let signed_vol = |st: &Structure| -> f64 {
        let v1 = super::structure::sub3(st.atoms[1].xyz, st.atoms[c0].xyz);
        let v2 = super::structure::sub3(st.atoms[2].xyz, st.atoms[c0].xyz);
        let v3 = super::structure::sub3(st.atoms[3].xyz, st.atoms[c0].xyz);
        super::structure::dot3(v1, super::structure::cross3(v2, v3))
    };
    let v_before = signed_vol(&chiral);
    chiral
        .invert_stereocenter(c0)
        .expect("invert chiral center");
    let v_after = signed_vol(&chiral);
    assert!(v_before * v_after < 0.0, "chirality must invert sign");

    // Methane (4 identical H neighbors) must NOT be treated as a stereocenter.
    let mut methane = Structure::empty();
    let ch4_c = methane
        .place_element_fragment(
            "C",
            super::structure::ElementGeometry::Tetrahedral,
            super::structure::ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
        )
        .unwrap();
    assert!(!methane.is_tetrahedral_stereocenter(ch4_c));
    assert!(methane.invert_stereocenter(ch4_c).is_err());

    // ModRedundant scan + isotope in Gaussian: must produce valid `Opt=(ModRedundant,Tight)` (NO `=Tight` typo)
    // and drop `Freq` when a relaxed PES `S` scan is present.
    chiral.atoms[4].isotope = Some(2);
    chiral.atoms[0].magmom = 2.0;
    assert!(chiral.set_internal_scan(&[0, 1], 8, 0.05));
    let gjf = generate_files(
        &chiral,
        &InputConfig {
            format: InputFormat::Gaussian,
            ..InputConfig::default()
        },
        &ComputeConfig::default(),
    )
    .expect("gaussian");
    let route_line = gjf[0]
        .text
        .lines()
        .find(|l| l.starts_with('#'))
        .expect("route line");
    assert_eq!(
        route_line,
        "#p B3LYP/Def2SVP EmpiricalDispersion=GD3BJ Opt=(ModRedundant,Tight) SCF=Tight"
    );
    assert!(gjf[0].text.contains("H(Iso=2)"));
    assert!(gjf[0].text.contains("B 1 2 S 8 0.0500"));

    // Freeze-only ModRedundant also omits `Freq` (constrained geometries are not unconstrained stationary points).
    chiral.constraints.clear();
    assert!(chiral.toggle_internal_freeze(&[0, 1]));
    let gjf_freeze = generate_files(
        &chiral,
        &InputConfig {
            format: InputFormat::Gaussian,
            ..InputConfig::default()
        },
        &ComputeConfig::default(),
    )
    .expect("gaussian freeze");
    let freeze_route = gjf_freeze[0]
        .text
        .lines()
        .find(|l| l.starts_with('#'))
        .expect("freeze route");
    assert_eq!(
        freeze_route,
        "#p B3LYP/Def2SVP EmpiricalDispersion=GD3BJ Opt=(ModRedundant,Tight) SCF=Tight"
    );

    // Ring-bond dihedral on Caffeine (O#10–C#2–N#3–C#13) rotates the whole –CH3 methyl intact.
    let mut caf_dih = Structure::preset(Preset::Caffeine);
    let ch_before: Vec<(usize, f64)> = caf_dih
        .bonds
        .iter()
        .filter_map(|b| {
            if b.a == 12 {
                Some(b.b)
            } else if b.b == 12 {
                Some(b.a)
            } else {
                None
            }
        })
        .filter(|&n| caf_dih.atoms[n].element == "H")
        .map(|h| (h, caf_dih.measure_distance(12, h).unwrap()))
        .collect();
    assert_eq!(ch_before.len(), 3, "C#13 on Caffeine is a –CH3 methyl");
    assert!(caf_dih.set_dihedral_deg_with_modes(
        [9, 1, 2, 12],
        45.0,
        super::CoordMoveMode::Fixed,
        super::CoordMoveMode::Group,
    ));
    for (h, d0) in ch_before {
        let d1 = caf_dih.measure_distance(12, h).unwrap();
        assert!(
            (d1 - d0).abs() < 1e-6,
            "ring-bond dihedral must keep methyl C–H intact ({d0} vs {d1})"
        );
    }

    chiral.constraints.clear();
    let vasp = generate_files(
        &chiral,
        &InputConfig {
            format: InputFormat::Vasp,
            ..InputConfig::default()
        },
        &ComputeConfig::default(),
    )
    .expect("vasp");
    assert!(vasp[1].text.contains("ISPIN  = 2"));
    assert!(vasp[1].text.contains("MAGMOM ="));

    // 3. Materials Studio: Adsorbate Placer (CO keeps triple bond order 3), Periodic Coordination CN=6,
    //    Miller plane polygon, Doping, Vacancy, Interstitial, Solvation, and strict extXYZ parser.
    let mut slab = Structure::preset(Preset::Pt111Slab);
    let before_n = slab.atoms.len();
    let added = slab
        .place_adsorbate_on_slab(AdsorbateSite::Hollow, AdsorbateKind::Co, 1.95, 0.0)
        .expect("place *CO on hollow site");
    assert_eq!(added.len(), 2);
    assert_eq!(slab.atoms.len(), before_n + 2);
    let co_bond = slab
        .bonds
        .iter()
        .find(|b| b.connects(added[0], added[1]))
        .expect("C-O bond");
    assert_eq!(
        co_bond.order, 3,
        "adsorbate *CO must retain triple bond order 3"
    );

    let mut bulk = Structure::preset(Preset::CsPbI3Perovskite);
    // Image-aware periodic coordination: Pb (#1) has 6 octahedral I neighbors at 3.145 Å.
    let pb_idx = bulk.atoms.iter().position(|a| a.element == "Pb").unwrap();
    let pb_cn = bulk.atom_coordination_summary(pb_idx).unwrap();
    assert!(
        pb_cn.contains("CN = 6"),
        "expected CN = 6 for Pb in CsPbI3, got {pb_cn}"
    );
    assert!(
        pb_cn.contains("I×6"),
        "expected I×6 for Pb in CsPbI3, got {pb_cn}"
    );
    let poly = bulk.miller_plane_polygon(1, 1, 1).expect("(111) plane");
    assert!(poly.len() >= 3);

    // Strict extXYZ parser: ignores `vel:R:3` (never treats velocities as forces) and rejects species mismatch.
    let vel_xyz = "2\nProperties=species:S:1:pos:R:3:vel:R:3 energy=-1.0\nH 0 0 0 9 9 9\nH 0 0 0.74 8 8 8\n2\nProperties=species:S:1:pos:R:3:vel:R:3 energy=-1.1\nH 0 0 0 1 1 1\nH 0 0 0.75 2 2 2\n";
    let (_, vel_frames) = Structure::parse_multiframe_xyz("vel.extxyz", vel_xyz)
        .expect("parse vel extxyz")
        .expect("2 frames");
    assert!(vel_frames[0].fmax_ev_a.is_none());
    let bad_species_xyz =
        "2\nenergy=-1.0\nH 0 0 0\nH 0 0 0.74\n2\nenergy=-1.1\nH 0 0 0\nO 0 0 0.75\n";
    assert!(Structure::parse_multiframe_xyz("bad.xyz", bad_species_xyz).is_err());
    bulk.bake_supercell([2, 2, 2]).unwrap();
    assert_eq!(bulk.substitute_doping("Pb", "Sn", 2).unwrap(), 2);
    assert_eq!(bulk.atoms.iter().filter(|a| a.element == "Sn").count(), 2);
    let before_vac = bulk.atoms.len();
    bulk.create_vacancy("I").unwrap();
    assert_eq!(bulk.atoms.len(), before_vac - 1);
    let inter = bulk.insert_interstitial("Li").unwrap();
    assert_eq!(bulk.atoms[inter].element, "Li");

    let mut box_s = Structure::empty();
    let packed = box_s
        .pack_solvent(SolventKind::Water, 4)
        .expect("pack 4 H2O");
    assert_eq!(packed, 4);
    assert_eq!(box_s.atoms.len(), 12);
    assert!(box_s.steric_clashes().is_empty());

    // 4. Multi-frame ExtXYZ trajectory import.
    let traj_xyz = "\
2
energy=-10.0
H 0.0 0.0 0.0 0.0 0.0 0.2
H 0.0 0.0 0.9 0.0 0.0 -0.2
2
energy=-10.4
H 0.0 0.0 0.0 0.0 0.0 0.01
H 0.0 0.0 0.74 0.0 0.0 -0.01
";
    let (ts, frames) = Structure::parse_multiframe_xyz("h2_traj.extxyz", traj_xyz)
        .expect("traj ok")
        .expect("traj frames");
    assert_eq!(ts.atoms.len(), 2);
    assert_eq!(frames.len(), 2);
    assert!((frames[1].delta_e_ev.unwrap() - (-0.4)).abs() < 1e-6);
}

#[test]
fn full_frequency_stationarity_includes_forces_on_frozen_atoms() {
    use super::compute::{forces_from_gradient, stationary_for_thermochemistry};
    let mut structure = Structure::empty();
    structure.add_atom("O", [0.0; 3], None);
    structure.add_atom("H", [1.3, 0.0, 0.0], None);
    structure.add_atom("H", [-0.25, 0.95, 0.0], None);
    structure.atoms[0].frozen = true;
    structure.atoms[1].frozen = true;
    let gradient = [[-0.01, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0; 3]];
    let (_, movable) = forces_from_gradient(&structure, ComputeTask::GeometryOpt, &gradient);
    let (_, full) = forces_from_gradient(&structure, ComputeTask::Frequencies, &gradient);
    assert_eq!(movable, Some(0.0));
    assert!(full.is_some());
    assert!(!stationary_for_thermochemistry(full));
    assert!(!stationary_for_thermochemistry(None));
    assert!(stationary_for_thermochemistry(Some(0.0)));

    // A converged relaxation can still leave large forces on the frozen atoms.
    let mut result = run_local_calculation(
        &structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    );
    result.task = ComputeTask::GeometryOpt;
    result.converged = true;
    result.fmax_is_component = true;
    result.fmax_target = 0.01;
    let frame = result.frames.last_mut().unwrap();
    frame.fmax_comp_ev_a = movable;
    frame.fmax_ev_a = full;
    assert_eq!(
        result.frame_criterion(result.final_frame().unwrap()),
        movable
    );
    assert_eq!(result.force_target(), 0.01);
    result.task = ComputeTask::Frequencies;
    assert!(result.converged && result.non_stationary_frequencies());
    assert_eq!(result.frame_criterion(result.final_frame().unwrap()), full);
    assert_eq!(result.force_target(), 0.05);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn browser_clean_yields_during_periodic_pair_evaluation_and_honors_cancel() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // More than one chunk of pairs, with no forces to trigger a line-search step.
    let mut crystal = Structure::empty();
    crystal.cell = Lattice::from_parameters(800., 10., 10., 90., 90., 90.);
    for i in 0..192 {
        crystal.add_atom("He", [4. * f64::from(i), 0., 0.], None);
    }
    let cancel = AtomicBool::new(false);
    let config = ComputeConfig::default();
    let error = super::compute::run_browser_clean(&crystal, &config, &cancel, async || {
        cancel.store(true, Ordering::Relaxed);
    })
    .await
    .unwrap_err();
    assert_eq!(error, "Local preview canceled");
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn browser_clean_keeps_frozen_atoms_and_refuses_internal_freezes() {
    use super::compute::run_browser_clean;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let config = ComputeConfig::default();
    let mut structure = Structure::preset(Preset::Ethanol);
    structure.atoms[0].frozen = true;
    structure.atoms[1].xyz[0] += 0.2;
    let outcome = run_browser_clean(&structure, &config, &cancel, tokio::task::yield_now)
        .await
        .unwrap();
    assert_eq!(outcome.coords[0], structure.atoms[0].xyz);
    assert_eq!(outcome.held_frozen, 1);
    assert!(outcome.delta_e_ev < 0.);
    assert!(structure.toggle_internal_freeze(&[0, 1]));
    let error = run_browser_clean(&structure, &config, &cancel, tokio::task::yield_now)
        .await
        .unwrap_err();
    assert!(error.contains("frozen internal coordinates"));
}

#[test]
fn clean_under_updates_is_undoable_in_front_and_background_studio_tabs() {
    use crate::app::Message;
    for background in [false, true] {
        let (mut app, _) = crate::app::App::new();
        let drawing = app.tab.id;
        let drawing_revision = app.tab.revision;
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
        let id = app.tab.id;
        let revision = app.tab.revision;
        let studio = app.tab.studio3d.as_mut().unwrap();
        let mut coords: Vec<_> = studio.structure.atoms.iter().map(|a| a.xyz).collect();
        let original = coords[0];
        coords[0][0] += 0.1;
        let edited = coords[0];
        studio.clean_job.start();
        let result = Message::Studio3d(super::Action::CleanFinished(
            id,
            studio.clean_job.id,
            studio.geometry_state_id,
            false,
            Ok(super::CleanOutcome {
                coords,
                engine_label: "Test".into(),
                delta_e_ev: -0.1,
                fallback_note: None,
                internal_constraint_count: 0,
                held_frozen: 0,
            }),
        ));
        if background {
            app.select_tab(app.tab_index(drawing).unwrap());
        }
        app.updates.open = true;
        let _ = app.update(Message::Tab(id, Box::new(result)));
        assert!(app.updates.open);
        assert_eq!(app.tab.id, if background { drawing } else { id });
        app.in_tab(id, |app| {
            assert_eq!(app.tab.revision, revision + 1);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(!studio.clean_job.running() && studio.is_dirty());
            assert_eq!(studio.structure.atoms[0].xyz, edited);
        })
        .unwrap();
        let _ = app.update(Message::Escape);
        if background {
            assert_eq!(app.tab.revision, drawing_revision);
            app.select_tab(app.tab_index(id).unwrap());
        }
        let _ = app.update(Message::Undo);
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz,
            original
        );
    }
}

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
#[test]
#[ignore = "set RESHIKI_XTB_EXECUTABLE to an engine-enabled worker"]
fn native_gxtb_single_points_keep_the_open_shell_and_anion_energies_and_forces() {
    use super::compute::{BackendFamily, XtbMethod, run_native_worker};
    let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    let cfg = ComputeConfig {
        family: BackendFamily::Xtb,
        xtb_method: XtbMethod::GXtb,
        task: ComputeTask::SinglePoint,
        threads: 1,
        ..Default::default()
    };
    // Reference single points from the pinned g-xTB 2.0.1 worker, axtb
    // conventions, in eV and eV/Å. A GFN2 fallback has a different energy zero.
    for (a, b, distance, charge, energy, force) in [
        ("N", "O", 1.15, 0, -3_534.706_427, 0.611_980),
        ("O", "H", 0.97, -1, -2_062.578_458, 0.583_666),
    ] {
        let mut molecule = Structure::empty();
        molecule.add_atom(a, [0.; 3], None);
        molecule.add_atom(b, [distance, 0., 0.], Some(0));
        molecule.atoms[0].charge = charge;
        let result = run_native_worker(&exe, &molecule, &cfg, &Default::default(), |_| {}).unwrap();
        assert_eq!(result.target_engine, "g-xTB");
        assert!(result.executed_backend.contains("g-xTB"));
        let [frame] = &*result.frames else {
            panic!("Expected one single point")
        };
        assert!((frame.energy_ev.unwrap() - energy).abs() < 1e-3);
        assert!((frame.fmax_ev_a.unwrap() - force).abs() < 1e-3);
        assert_eq!(frame.forces.len(), 2);
    }
}

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
#[test]
#[ignore = "set RESHIKI_XTB_EXECUTABLE to an engine-enabled worker"]
fn native_frequencies_withhold_thermochemistry_until_frozen_atoms_can_relax() {
    use super::compute::{BackendFamily, XtbMethod};
    for xtb_method in XtbMethod::ALL {
        check_water_frequencies(ComputeConfig {
            family: BackendFamily::Xtb,
            xtb_method,
            ..ComputeConfig::default()
        });
    }
}

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
#[test]
#[ignore = "needs RESHIKI_XTB_EXECUTABLE and installed OrbMol-v2 fp16 weights"]
fn orbmol_frequencies_check_stationarity_on_the_full_molecule() {
    use super::compute::{BackendFamily, MlipModel};
    check_water_frequencies(ComputeConfig {
        family: BackendFamily::Mlip,
        mlip_model: MlipModel::OrbMolV2Fp16,
        native_device: crate::appearance::MlipDevicePref::Cpu,
        ..ComputeConfig::default()
    });
}

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
fn check_water_frequencies(mut cfg: ComputeConfig) {
    use super::compute::run_native_worker;
    let exe = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_XTB_EXECUTABLE")
            .expect("set RESHIKI_XTB_EXECUTABLE to an engine-enabled ReShiki binary"),
    );
    let mut water = Structure::empty();
    water.add_atom("O", [0.; 3], None);
    water.add_atom("H", [1.15, 0., 0.], Some(0));
    water.add_atom("H", [-0.25, 0.95, 0.], Some(0));
    cfg.task = ComputeTask::Frequencies;
    cfg.threads = 1;
    for frozen in [true, false] {
        water.atoms[0].frozen = frozen;
        water.atoms[1].frozen = frozen;
        let result = run_native_worker(&exe, &water, &cfg, &Default::default(), |_| {}).unwrap();
        assert!(
            result.converged,
            "{} (frozen = {frozen})",
            result.executed_backend
        );
        assert!(!result.modes.is_empty());
        assert_eq!(result.non_stationary_frequencies(), frozen);
        assert_eq!(result.zpe_ev.is_none(), frozen);
        assert_eq!(result.enthalpy_correction_ev.is_none(), frozen);
        assert_eq!(result.gibbs_correction_ev.is_none(), frozen);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn ssh_submission_is_single_flight_per_tab_and_keeps_the_receipt_after_polling() {
    use super::Action;
    use crate::app::Message;
    let (mut app, _) = crate::app::App::new();
    let drawing = app.tab.id;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let id = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.structure = Structure::preset(Preset::Ethanol);
    studio.input.format = InputFormat::Orca;
    studio.hpc.ssh_host = "test.invalid".into();
    studio.mark_saved();

    // Count tasks without polling their futures. No remote command can run.
    assert_eq!(app.studio3d_action(Action::SubmitHpcRemote).units(), 1);
    let reply = |action| Message::Tab(id, Box::new(Message::Studio3d(action)));
    let _ = app.update(reply(Action::HpcQueuePolled(id, Ok("queue".into()))));
    assert!(app.tab.studio3d.as_ref().unwrap().hpc_submitting);
    app.select_tab(app.tab_index(drawing).unwrap());
    app.select_tab(app.tab_index(id).unwrap());
    assert_eq!(app.studio3d_action(Action::SubmitHpcRemote).units(), 0);
    app.select_tab(app.tab_index(drawing).unwrap());
    let _ = app.update(reply(Action::HpcSubmitted(
        id,
        Ok("Submitted job 42".into()),
    )));
    let _ = app.update(reply(Action::HpcQueuePolled(id, Ok("running".into()))));
    assert_eq!(app.tab.id, drawing);
    let studio = app.studio3d_for_tab_mut(id).unwrap();
    assert!(!studio.hpc_submitting);
    assert_eq!(studio.hpc_receipt, "Submitted job 42");
    assert_eq!(studio.hpc_queue_output, "running");

    app.select_tab(app.tab_index(id).unwrap());
    let _ = app.studio3d_action(Action::BatchAddCurrent);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().batch_queue.len(), 1);
    assert_eq!(app.studio3d_action(Action::SubmitHpcRemote).units(), 1);
    assert_eq!(app.studio3d_action(Action::SubmitHpcRemote).units(), 0);
    let _ = app.update(reply(Action::HpcSubmitted(id, Err("Timeout".into()))));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(!studio.hpc_submitting);
    assert!(studio.status.contains("Timeout"));
    assert_eq!(app.studio3d_action(Action::SubmitHpcRemote).units(), 1);
    let _ = app.close_active_tab();
    assert_eq!(app.tab.id, drawing);
    let _ = app.update(reply(Action::HpcSubmitted(
        id,
        Ok("Submitted job 43".into()),
    )));
    assert!(app.status.contains("Submitted job 43"));
    assert!(!app.error);
}

#[test]
fn background_clean_and_compute_reach_studio_without_switching_tabs() {
    use crate::app::{
        Message,
        results::{self, Modal, Owner},
    };
    let (mut app, _) = crate::app::App::new();
    let drawing = app.tab.id;
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let id = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.clean_job.start();
    let result = Message::Studio3d(super::Action::CleanFinished(
        id,
        studio.clean_job.id,
        studio.geometry_state_id,
        false,
        Err("Canceled".into()),
    ));
    assert_eq!(results::async_result(&result), Some(Owner::Document));
    for modal in [
        Modal::AtomText,
        Modal::Preview,
        Modal::Optimization,
        Modal::UpdatesDialog,
    ] {
        assert!(results::admitted(modal, &result));
    }
    app.select_tab(app.tab_index(drawing).unwrap());
    let _ = app.update(Message::Tab(id, Box::new(result)));
    assert_eq!(app.tab.id, drawing);
    let studio = app.studio3d_for_tab_mut(id).unwrap();
    assert!(!studio.clean_job.running());

    studio.compute_job.start();
    let result = Message::Studio3d(super::Action::ComputeFinished(
        id,
        studio.compute_job.id,
        studio.geometry_state_id,
        false,
        Err("Calculation canceled".into()),
    ));
    let _ = app.update(Message::Tab(id, Box::new(result)));
    assert_eq!(app.tab.id, drawing);
    let studio = app.studio3d_for_tab_mut(id).unwrap();
    assert!(!studio.compute_job.running());
    assert_eq!(studio.status, "Calculation canceled");
}

#[test]
fn opening_the_studio_inspector_does_not_start_the_drawing_assistant() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    app.inspector_tab = crate::app::InspectorTab::Assistant;
    app.inspector_open = false;
    assert_eq!(app.toggle_inspector().units(), 0);
    assert!(app.inspector_open);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn studio_jobs_use_current_worker_preferences() {
    let (mut app, _) = crate::app::App::new();
    app.appearance.mlip.low_memory = true;
    app.xtb.settings.threads = 3;
    let cfg = app.studio3d_job_settings(ComputeConfig::default());
    assert!(cfg.low_memory);
    assert_eq!(cfg.threads, 3);
}

#[test]
fn element_change_updates_the_linked_drawing_and_saved_geometry() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let studio_index = app.tab_index(app.tab.id).unwrap();
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.structure.add_atom("C", [0.0; 3], None);
    studio.structure.add_atom("O", [1.2, 0.0, 0.0], Some(0));
    let _ = app.studio3d_action(super::Action::SendTo2d);
    let original = app.tab.doc.models[0].frame_sources();
    app.select_tab(studio_index);
    app.tab.studio3d.as_mut().unwrap().structure.atoms[1].element = "N".into();
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].frame_sources(), original);
    let saved = reshiki::document::Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.atom(original[1].unwrap()).unwrap().element, "N");
    assert_eq!(
        Structure::from_document_model(&saved, 0).unwrap().atoms[1].element,
        "N"
    );
    assert!(!saved.models[0].is_stale(&saved));
}

#[test]
fn second_send_to_2d_preserves_frame_order_display_and_reparents_hydrogens() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let mut interleaved = Structure::empty();
    interleaved.name = "InterleavedEthane".into();
    let c1 = interleaved.add_atom("C", [0.0, 0.0, 0.0], None);
    let h1 = interleaved.add_atom("H", [-0.6, 0.8, 0.0], Some(c1));
    let c2 = interleaved.add_atom("C", [1.54, 0.0, 0.0], Some(c1));
    let _h2 = interleaved.add_atom("H", [2.14, 0.8, 0.0], Some(c2));
    if let Some(st) = app.tab.studio3d.as_deref_mut() {
        st.structure = interleaved;
    }
    let studio_tab_idx = app.tab_index(app.tab.id).unwrap();
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert_eq!(app.tab.untitled_name.as_deref(), Some("InterleavedEthane"));
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(
        app.tab.doc.models[0].display,
        reshiki::models3d::Display::TwoD
    );
    let c1_doc_id = app.tab.doc.models[0].atoms[0].id;
    let c2_doc_id = app.tab.doc.models[0].atoms[1].id;
    assert_eq!(app.tab.doc.models[0].hydrogens[0].parent, c1_doc_id);

    use reshiki::models3d::surface::{Figure, OrbitalRef, Panel};
    let figure = Figure {
        orbital: OrbitalRef {
            result: "orbital".into(),
            spin: reshiki::qcdata::Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso: 0.04,
        look: Default::default(),
        snapshot: None,
    };
    app.tab.doc.models[0].surface = Some(figure.clone());
    app.tab.doc.models[0].panels.push(Panel {
        figure,
        caption: "HOMO".into(),
    });
    app.select_tab(studio_tab_idx);
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert_eq!(app.tab.doc.models[0].panels.len(), 1);
    assert!(app.tab.doc.models[0].surface.is_some());

    // Edit coordinates AND reparent H1 from C1 to C2 in 3D, then send a second time.
    app.select_tab(studio_tab_idx);
    if let Some(st) = app.tab.studio3d.as_deref_mut() {
        st.structure.atoms[c2].xyz = [1.62, 0.1, 0.2];
        st.structure.atoms[h1].xyz = [1.95, 0.9, 0.1];
        st.structure.bonds.retain(|b| !b.connects(c1, h1));
        st.structure.set_bond_order(c2, h1, 1);
    }
    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(
        app.tab.doc.models[0].display,
        reshiki::models3d::Display::TwoD
    );
    assert!(app.tab.doc.models[0].panels.is_empty());
    assert!(app.tab.doc.models[0].surface.is_none());
    let pos_after = app.tab.doc.models[0].frame_positions();
    assert_eq!(app.tab.doc.models[0].atoms.len(), 2);
    assert_eq!(app.tab.doc.models[0].hydrogens.len(), 2);
    assert_eq!(pos_after.len(), 4);
    assert!((pos_after[1][0] - 1.62).abs() < 1e-4);
    assert!((pos_after[2][0] - 1.95).abs() < 1e-4);
    assert_eq!(
        app.tab.doc.models[0].hydrogens[0].parent, c2_doc_id,
        "reparented implicit hydrogen must update its parent ID in the linked 2D model"
    );
}

#[test]
fn adsorbate_placer_avoids_existing_adsorbates_and_errors_when_full() {
    // Pt(111)+CO already has a top *CO at atom index 12 (C) and 13 (O).
    let mut slab = Structure::preset(Preset::Pt111Slab);
    let cell = slab.cell.unwrap();
    let existing_c = slab.atoms[12].xyz;
    let added = slab
        .place_adsorbate_on_slab(
            super::AdsorbateSite::Bridge,
            super::AdsorbateKind::Co,
            1.95,
            0.0,
        )
        .expect("bridge *CO on Pt(111)+CO must choose a non-clashing bridge site");
    let new_c = slab.atoms[added[0]].xyz;
    let cc_dist = super::structure::len3(cell.minimum_image(existing_c, new_c));
    assert!(
        cc_dist >= 2.15,
        "new bridge *CO must clear existing top *CO by >= 2.15 Å, got {cc_dist:.2} Å"
    );

    // Keep placing Top *CO until all 4 top Pt sites are occupied; the 4th placement (since 1 is
    // already occupied) must fail cleanly rather than silently overlapping an occupied site.
    let mut filled = Structure::preset(Preset::Pt111Slab);
    let mut ok_count = 0;
    let mut err_seen = false;
    for _ in 0..6 {
        match filled.place_adsorbate_on_slab(
            super::AdsorbateSite::Top,
            super::AdsorbateKind::Co,
            1.95,
            0.0,
        ) {
            Ok(_) => ok_count += 1,
            Err(msg) => {
                assert!(msg.contains("occupied or clash"));
                err_seen = true;
                break;
            }
        }
    }
    assert!(ok_count >= 1, "at least one free top site should succeed");
    assert!(
        err_seen,
        "once all top sites are occupied, placement must return an error"
    );
}

#[test]
fn separate_molecular_and_periodic_mlip_models_auto_switch_and_filter() {
    use super::compute::MlipModel;

    let mol_opts = MlipModel::options_for(false);
    let pbc_opts = MlipModel::options_for(true);
    assert!(mol_opts.contains(&MlipModel::OrbMolV2Fp16));
    assert!(pbc_opts.contains(&MlipModel::OrbV3Omat));
    assert!(
        !pbc_opts.contains(&MlipModel::OrbMolV2Fp16)
            && !pbc_opts.contains(&MlipModel::OrbMolV2Fp32),
        "molecular-only OrbMol-v2 must not appear in periodic model options"
    );

    let mut cfg = ComputeConfig::default();
    let mol = Structure::preset(Preset::Caffeine);
    let slab = Structure::preset(Preset::Pt111Slab);

    // User chooses different MLIPs for molecules vs periodic cells
    cfg.set_mlip_model_for(MlipModel::OrbMolV2Fp16, false);
    cfg.set_mlip_model_for(MlipModel::OrbV3Omat, true);

    cfg.sync_for_structure(&slab);
    assert_eq!(cfg.mlip_model, MlipModel::OrbV3Omat);
    assert!(cfg.mlip_model.supports_periodic());
    assert_eq!(
        cfg.unavailability_reason(true, false).is_none(),
        cfg.native_engine_ready(true)
    );

    cfg.sync_for_structure(&mol);
    assert_eq!(cfg.mlip_model, MlipModel::OrbMolV2Fp16);
    assert!(!cfg.mlip_model.supports_periodic());

    // Switching back to periodic restores the periodic MLIP automatically
    cfg.sync_for_structure(&slab);
    assert_eq!(cfg.mlip_model, MlipModel::OrbV3Omat);
}

#[test]
fn ordered_picking_double_click_reverse_and_frozen_protection() {
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Caffeine),
        Some(Preset::Caffeine),
        None,
        [1, 1, 1],
    );

    // Shift/Cmd additive picking preserves order and toggles in place
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::ClickAtom {
            index: 2,
            additive: false,
            alt: false,
        }),
    );
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::ClickAtom {
            index: 5,
            additive: true,
            alt: false,
        }),
    );
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::ClickAtom {
            index: 7,
            additive: true,
            alt: false,
        }),
    );
    assert_eq!(studio.selection, vec![2, 5, 7]);

    // Toggle middle atom off
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::ClickAtom {
            index: 5,
            additive: true,
            alt: false,
        }),
    );
    assert_eq!(studio.selection, vec![2, 7]);

    // Reverse order
    super::handle_studio_local_action(&mut studio, super::Action::ReverseSelection);
    assert_eq!(studio.selection, vec![7, 2]);

    // Additive click on empty space does not wipe selection
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::ClickEmpty {
            world: [0.0, 0.0, 0.0],
            snap_anchor: None,
            additive: true,
        }),
    );
    assert_eq!(studio.selection, vec![7, 2]);

    // Frozen atoms cannot be dragged or moved by internal-coordinate edits
    studio.structure.atoms[0].frozen = true;
    studio.structure.atoms[1].frozen = true;
    let p0 = studio.structure.atoms[0].xyz;
    let p1 = studio.structure.atoms[1].xyz;
    studio.selection = vec![0];
    studio.handle_viewport_event(super::ViewportEvent::BeginAtomDrag {
        index: 0,
        frame: None,
    });
    super::handle_studio_local_action(
        &mut studio,
        super::Action::Viewport(super::ViewportEvent::DragAtom {
            index: 0,
            delta_world: [1.0, 0.0, 0.0],
        }),
    );
    assert_eq!(studio.structure.atoms[0].xyz, p0);
    studio.handle_viewport_event(super::ViewportEvent::EndAtomDrag);
    assert!(studio.status.contains("frozen"));

    let moved = studio.structure.set_bond_length_with_modes(
        0,
        1,
        2.2,
        super::CoordMoveMode::Group,
        super::CoordMoveMode::Group,
    );
    assert!(
        !moved,
        "bond edit must refuse when both endpoints are frozen"
    );
    assert_eq!(studio.structure.atoms[0].xyz, p0);
    assert_eq!(studio.structure.atoms[1].xyz, p1);
}

#[test]
fn smart_select_covers_groups_rings_slab_layers_and_graph_ops() {
    use super::SmartSelectKind;

    let caf = Structure::preset(Preset::Caffeine);
    // Pick a methyl hydrogen (connected to a methyl carbon hanging off the xanthine ring)
    let caf_adj = caf.adjacency();
    let h_idx = caf
        .atoms
        .iter()
        .enumerate()
        .find_map(|(i, a)| {
            if a.element != "H" {
                return None;
            }
            let parent = *caf_adj.get(i)?.first()?;
            let h_count = caf_adj
                .get(parent)?
                .iter()
                .filter(|&&nb| caf.atoms[nb].element == "H")
                .count();
            (caf.atoms[parent].element == "C" && h_count == 3).then_some(i)
        })
        .expect("caffeine has methyl hydrogens");
    let (group, _) = caf
        .smart_select(&[h_idx], SmartSelectKind::Group)
        .expect("methyl group");
    assert_eq!(
        group.len(),
        4,
        "methyl group should select all 4 atoms of -CH3, got {group:?}"
    );
    assert!(group.contains(&h_idx));
    let (mol, _) = caf
        .smart_select(&[h_idx], SmartSelectKind::Molecule)
        .expect("whole caffeine molecule");
    assert_eq!(mol.len(), caf.atoms.len());

    let (grown, _) = caf
        .smart_select(&[h_idx], SmartSelectKind::Grow)
        .expect("grow");
    assert!(grown.len() > 1);
    let (inv, _) = caf
        .smart_select(&[h_idx], SmartSelectKind::Invert)
        .expect("invert");
    assert_eq!(inv.len(), caf.atoms.len() - 1);

    // Slab smart select: Layer, LayersBelow, and Adsorbate on Pt(111)+CO
    let slab = Structure::preset(Preset::Pt111Slab);
    let (ads, _) = slab
        .smart_select(&[12], SmartSelectKind::Adsorbate)
        .expect("select CO adsorbate");
    assert_eq!(ads.len(), 2, "CO adsorbate should be 2 atoms, got {ads:?}");
    assert!(ads.iter().all(|&i| slab.atoms[i].element != "Pt"));

    // Pick a middle-layer Pt atom (index 4 is in layer 2 of the 3-layer 2x2 Pt slab)
    let (layer, _) = slab
        .smart_select(&[4], SmartSelectKind::Layer)
        .expect("select single Pt slab layer");
    assert_eq!(layer.len(), 4, "2x2 Pt(111) layer has 4 Pt atoms");
    let (below, _) = slab
        .smart_select(&[4], SmartSelectKind::LayersBelow)
        .expect("select Pt layer and layers below");
    assert_eq!(
        below.len(),
        8,
        "layer 2 + bottom layer 1 of 2x2 Pt slab should be 8 atoms, got {}",
        below.len()
    );
}

#[test]
fn smart_select_includes_hydrogens_for_naphthyl_and_all_fragments() {
    use super::structure::FragmentKind;
    use super::{SmartSelectKind, ViewportEvent};
    use std::collections::HashSet;

    let attach_range = |s: &mut Structure, anchor: Option<usize>, kind: FragmentKind| {
        let start = s.attach_fragment(anchor, kind);
        (start..s.atoms.len()).collect::<Vec<_>>()
    };

    // 1. User repro: Ph-Ph-Naphthyl (biphenyl-naphthyl).
    let mut s = Structure::preset(Preset::Benzene);
    let h_mid = s.atoms.iter().position(|a| a.element == "H").unwrap();
    let mid_added = attach_range(&mut s, Some(h_mid), FragmentKind::Phenyl);
    assert_eq!(mid_added.len(), 11);
    let h_on_mid = mid_added
        .iter()
        .copied()
        .find(|&i| s.atoms[i].element == "H")
        .unwrap();
    let naph_added = attach_range(&mut s, Some(h_on_mid), FragmentKind::Naphthyl);
    assert_eq!(naph_added.len(), 17, "naphthyl substituent has 10 C + 7 H");
    let naph_set: HashSet<usize> = naph_added.iter().copied().collect();
    // Benzene originally had 12 atoms; replacing 1 H left 11 atoms (indices 0..11).
    let outer_ph_set: HashSet<usize> = (0..11).collect();
    // Middle phenyl had 11 atoms at 11..22; replacing 1 H left 10 atoms (indices 11..21).
    let mid_ph_set: HashSet<usize> = (11..21).collect();
    assert_eq!(naph_set, (21..38).collect::<HashSet<_>>());

    // Picking ANY atom (C or H) on naphthyl must select all 17 atoms (10 C + 7 H).
    for &idx in &naph_added {
        let (grp, _) = s.smart_select(&[idx], SmartSelectKind::Group).unwrap();
        let grp_set: HashSet<usize> = grp.into_iter().collect();
        assert_eq!(
            grp_set, naph_set,
            "Group on naphthyl atom {idx} ({}) must include all 10 C + 7 H",
            s.atoms[idx].element
        );
        let (ring, _) = s.smart_select(&[idx], SmartSelectKind::Ring).unwrap();
        let ring_set: HashSet<usize> = ring.into_iter().collect();
        assert_eq!(
            ring_set, naph_set,
            "Ring on naphthyl atom {idx} ({}) must include all 10 C + 7 H",
            s.atoms[idx].element
        );
    }
    // 2-atom bonded ring selection on naphthyl must also include all 17 atoms.
    let naph_bond = s
        .bonds
        .iter()
        .find(|b| {
            naph_set.contains(&b.a)
                && naph_set.contains(&b.b)
                && s.atoms[b.a].element == "C"
                && s.atoms[b.b].element == "C"
        })
        .unwrap();
    let (ring_grp, _) = s
        .smart_select(&[naph_bond.a, naph_bond.b], SmartSelectKind::Group)
        .unwrap();
    assert_eq!(ring_grp.into_iter().collect::<HashSet<_>>(), naph_set);

    // Outer phenyl: Group and Ring on any C or H selects just outer phenyl (11 atoms).
    for &idx in &outer_ph_set {
        let (grp, _) = s.smart_select(&[idx], SmartSelectKind::Group).unwrap();
        assert_eq!(
            grp.into_iter().collect::<HashSet<_>>(),
            outer_ph_set,
            "Group on outer phenyl atom {idx} ({}) should pick outer phenyl",
            s.atoms[idx].element
        );
        let (ring, _) = s.smart_select(&[idx], SmartSelectKind::Ring).unwrap();
        assert_eq!(ring.into_iter().collect::<HashSet<_>>(), outer_ph_set);
    }

    // Middle phenyl: Ring on any C or H selects just middle phenyl (10 atoms),
    // while Group selects the biphenyl substituent (21 atoms).
    let biphenyl_set: HashSet<usize> = outer_ph_set.union(&mid_ph_set).copied().collect();
    for &idx in &mid_ph_set {
        let (ring, _) = s.smart_select(&[idx], SmartSelectKind::Ring).unwrap();
        assert_eq!(ring.into_iter().collect::<HashSet<_>>(), mid_ph_set);
        let (grp, _) = s.smart_select(&[idx], SmartSelectKind::Group).unwrap();
        assert_eq!(grp.into_iter().collect::<HashSet<_>>(), biphenyl_set);
    }

    // 2. Every Ring fragment attached to benzene: both rings select all heavy + H atoms.
    for kind in FragmentKind::RINGS {
        let mut mol = Structure::preset(Preset::Benzene);
        let h = mol.atoms.iter().position(|a| a.element == "H").unwrap();
        let added = attach_range(&mut mol, Some(h), kind);
        let added_set: HashSet<usize> = added.iter().copied().collect();
        let ph_set: HashSet<usize> = (0..mol.atoms.len())
            .filter(|i| !added_set.contains(i))
            .collect();
        assert_eq!(ph_set.len(), 11);
        for &idx in &added {
            let (grp, _) = mol.smart_select(&[idx], SmartSelectKind::Group).unwrap();
            assert_eq!(
                grp.into_iter().collect::<HashSet<_>>(),
                added_set,
                "{kind:?}: Group on atom {idx} ({}) must pick full ring + H",
                mol.atoms[idx].element
            );
            let (ring, _) = mol.smart_select(&[idx], SmartSelectKind::Ring).unwrap();
            assert_eq!(
                ring.into_iter().collect::<HashSet<_>>(),
                added_set,
                "{kind:?}: Ring on atom {idx} ({}) must pick full ring + H",
                mol.atoms[idx].element
            );
        }
        for &idx in &ph_set {
            let (grp, _) = mol.smart_select(&[idx], SmartSelectKind::Group).unwrap();
            assert_eq!(
                grp.into_iter().collect::<HashSet<_>>(),
                ph_set,
                "{kind:?}: Group on host phenyl atom {idx} ({}) must pick full phenyl + H",
                mol.atoms[idx].element
            );
        }
    }

    // 3. Every Functional Group fragment attached to benzene: picking any atom of the
    // functional group selects the whole group, and picking any Ph atom selects all 11 Ph atoms.
    for kind in FragmentKind::GROUPS {
        let mut mol = Structure::preset(Preset::Benzene);
        let h = mol.atoms.iter().position(|a| a.element == "H").unwrap();
        let added = attach_range(&mut mol, Some(h), kind);
        let added_set: HashSet<usize> = added.iter().copied().collect();
        let ph_set: HashSet<usize> = (0..mol.atoms.len())
            .filter(|i| !added_set.contains(i))
            .collect();
        assert_eq!(ph_set.len(), 11);
        for &idx in &added {
            let (grp, _) = mol.smart_select(&[idx], SmartSelectKind::Group).unwrap();
            assert_eq!(
                grp.into_iter().collect::<HashSet<_>>(),
                added_set,
                "{kind:?}: Group on atom {idx} ({}) must pick full functional group",
                mol.atoms[idx].element
            );
        }
        for &idx in &ph_set {
            let (grp, _) = mol.smart_select(&[idx], SmartSelectKind::Group).unwrap();
            assert_eq!(
                grp.into_iter().collect::<HashSet<_>>(),
                ph_set,
                "{kind:?}: Group on host phenyl atom {idx} ({}) must pick full phenyl + H",
                mol.atoms[idx].element
            );
        }
    }

    // 4. Substituent on a secondary ring (Naph-Ph-CF3): Group on CF3 picks just CF3 (4 atoms).
    let mut npcf3 = Structure::preset(Preset::Benzene);
    let h1 = npcf3.atoms.iter().position(|a| a.element == "H").unwrap();
    let _naph = attach_range(&mut npcf3, Some(h1), FragmentKind::Naphthyl);
    let h_ph = (0..11)
        .find(|&i| npcf3.atoms.get(i).is_some_and(|a| a.element == "H"))
        .unwrap();
    let cf3 = attach_range(&mut npcf3, Some(h_ph), FragmentKind::Trifluoromethyl);
    let cf3_set: HashSet<usize> = cf3.iter().copied().collect();
    assert_eq!(cf3_set.len(), 4);
    for &idx in &cf3 {
        let (grp, _) = npcf3.smart_select(&[idx], SmartSelectKind::Group).unwrap();
        assert_eq!(
            grp.into_iter().collect::<HashSet<_>>(),
            cf3_set,
            "Group on -CF3 atom {idx} in Naph-Ph-CF3 must pick only -CF3"
        );
    }

    // 5. Standalone ligands: PMe3 (P is core, each CH3 is 4 atoms), H2O, NH3, CO.
    let mut pme3 = Structure::empty();
    let _ = attach_range(&mut pme3, None, FragmentKind::PMe3);
    assert_eq!(pme3.atoms.len(), 13);
    let p_idx = pme3.atoms.iter().position(|a| a.element == "P").unwrap();
    assert_eq!(
        pme3.smart_select(&[p_idx], SmartSelectKind::Group)
            .unwrap()
            .0
            .len(),
        13
    );
    for i in 0..pme3.atoms.len() {
        if i != p_idx {
            assert_eq!(
                pme3.smart_select(&[i], SmartSelectKind::Group)
                    .unwrap()
                    .0
                    .len(),
                4,
                "PMe3 methyl atom {i} ({}) must pick 4-atom CH3",
                pme3.atoms[i].element
            );
        }
    }
    for (kind, expected) in [
        (FragmentKind::Water, 3),
        (FragmentKind::Ammonia, 4),
        (FragmentKind::Carbonyl, 2),
    ] {
        let mut solo = Structure::empty();
        let _ = attach_range(&mut solo, None, kind);
        assert_eq!(solo.atoms.len(), expected);
        for i in 0..solo.atoms.len() {
            assert_eq!(
                solo.smart_select(&[i], SmartSelectKind::Group)
                    .unwrap()
                    .0
                    .len(),
                expected,
                "Standalone {kind:?} atom {i} must pick full {expected}-atom molecule"
            );
        }
    }

    // 6. Coordinated ligands on a metal (Ru + η5-Cp + CO + hydride H) + free benzene.
    let mut metal = Structure::empty();
    let ru = metal.add_atom("Ru", [0.0, 0.0, 0.0], None);
    let cp = attach_range(&mut metal, Some(ru), FragmentKind::Cp);
    let cp_set: HashSet<usize> = cp.iter().copied().collect();
    assert_eq!(cp_set.len(), 10, "η5-Cp has 5 C + 5 H");
    let co = attach_range(&mut metal, Some(ru), FragmentKind::Carbonyl);
    let co_set: HashSet<usize> = co.iter().copied().collect();
    assert_eq!(co_set.len(), 2);
    // Add a terminal metal hydride Ru-H.
    let hydride = metal.add_atom("H", [0.0, 0.0, -1.6], Some(ru));

    for &idx in &cp {
        let (lig, _) = metal.smart_select(&[idx], SmartSelectKind::Ligand).unwrap();
        assert_eq!(lig.into_iter().collect::<HashSet<_>>(), cp_set);
        let (ring, _) = metal.smart_select(&[idx], SmartSelectKind::Ring).unwrap();
        assert_eq!(ring.into_iter().collect::<HashSet<_>>(), cp_set);
        let (grp, _) = metal.smart_select(&[idx], SmartSelectKind::Group).unwrap();
        assert_eq!(
            grp.into_iter().collect::<HashSet<_>>(),
            cp_set,
            "Group on η5-Cp atom {idx} must pick Cp (10 atoms), not Ru"
        );
    }
    assert_eq!(
        metal
            .smart_select(&[hydride], SmartSelectKind::Group)
            .unwrap()
            .0,
        vec![hydride],
        "Metal hydride M-H must remain selectable as a 1-atom hydride group"
    );
    // An isolated two-atom metal hydride M-H must also select only H (not the metal).
    let mut mh = Structure::empty();
    let mh_ru = mh.add_atom("Ru", [0.0, 0.0, 0.0], None);
    let mh_h = mh.add_atom("H", [0.0, 0.0, 1.6], Some(mh_ru));
    assert_eq!(
        mh.smart_select(&[mh_h], SmartSelectKind::Group).unwrap().0,
        vec![mh_h],
        "Isolated two-atom M-H hydride must select only H, not the metal"
    );
    assert_eq!(
        metal
            .smart_select(&[co[0]], SmartSelectKind::Group)
            .unwrap()
            .0
            .into_iter()
            .collect::<HashSet<_>>(),
        co_set
    );

    // Double-clicking a free uncoordinated molecule in a metal-containing structure
    // must fall back from Ligand to Group instead of failing.
    let (free_start, _) =
        metal.attach_fragment_with_site(None, [8.0, 0.0, 0.0], FragmentKind::Phenyl, None);
    let free_set: HashSet<usize> = (free_start..metal.atoms.len()).collect();
    assert_eq!(free_set.len(), 12, "standalone benzene has 6 C + 6 H");
    let mut studio = Studio::new(None, metal, None, None, [1, 1, 1]);
    studio.handle_viewport_event(ViewportEvent::DoubleClickAtom {
        index: free_start,
        additive: false,
        triple: false,
    });
    assert_eq!(
        studio.selection.iter().copied().collect::<HashSet<_>>(),
        free_set,
        "Double-clicking free benzene next to a metal complex must select the ring via Group fallback"
    );
}

#[test]
fn relax_after_edit_holds_the_bond_and_moves_its_defining_atoms() {
    let mut caf = Structure::preset(Preset::Caffeine);
    // Stretch a C-N bond slightly and freeze an unrelated atom
    let bond = caf.bonds[0];
    let (a, b) = (bond.a, bond.b);
    let frozen_idx = (0..caf.atoms.len())
        .find(|&i| i != a && i != b)
        .expect("other atom");
    caf.atoms[frozen_idx].frozen = true;
    assert!(caf.set_bond_length_with_modes(
        a,
        b,
        1.75,
        super::CoordMoveMode::Fixed,
        super::CoordMoveMode::Group,
    ));
    let target_a = caf.atoms[a].xyz;
    let target_b = caf.atoms[b].xyz;
    let target_frozen = caf.atoms[frozen_idx].xyz;

    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let cancel_flag = std::sync::atomic::AtomicBool::new(false);
    let cfg = ComputeConfig {
        family: super::compute::BackendFamily::ForceField,
        force_field: super::compute::ForceFieldKind::Mmff94s,
        ..ComputeConfig::default()
    };
    let outcome = super::compute::run_relax_after_edit(
        &caf,
        super::compute::InternalConstraint::Bond { a, b },
        &cfg,
        &cancel,
        &cancel_flag,
    )
    .expect("constrained relax should succeed");
    let movement = caf.distance_between(outcome.coords[a], target_a)
        + caf.distance_between(outcome.coords[b], target_b);
    assert!(movement > 1e-4);
    let distance = caf.distance_between(outcome.coords[a], outcome.coords[b]);
    assert!((distance - 1.75).abs() < 1e-6);
    assert_eq!(outcome.coords[frozen_idx], target_frozen);
    assert_eq!(outcome.internal_constraint_count, 1);
    assert_eq!(outcome.held_frozen, 1);
}
#[test]
fn normal_mode_playback_pauses_without_editing_structure() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
    let tab = app.tab.id;
    let original = {
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.page = super::InspectorPage::Compute;
        let mut result = run_local_calculation(
            &studio.structure,
            &ComputeConfig {
                task: ComputeTask::SinglePoint,
                ..ComputeConfig::default()
            },
        );
        result.task = ComputeTask::Frequencies;
        result.modes.push(super::compute::VibrationalMode {
            freq_cm1: -25.0,
            ir_intensity_km_mol: Some(12.0),
            displacements: vec![[0.1, 0.0, 0.0]; studio.structure.atoms.len()],
        });
        studio.compute_result = Some(result);
        studio.structure.atoms.clone()
    };
    let _ = app.studio3d_action(super::Action::ToggleModeAnimation);
    let start = iced::time::Instant::now();
    let _ = app.studio3d_action(super::Action::ModeTick(tab, start));
    let revision = app.tab.studio3d.as_ref().unwrap().compute_result_rev;
    let _ = app.studio3d_action(super::Action::SelectAtomFromList(0));
    let initial = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .geometry_readout()
        .unwrap();
    let later = start + std::time::Duration::from_millis(50);
    let _ = app.update(crate::app::Message::Studio3d(super::Action::ModeTick(
        tab, later,
    )));
    assert_ne!(
        app.tab
            .studio3d
            .as_ref()
            .unwrap()
            .geometry_readout()
            .unwrap(),
        initial,
        "a single selected atom reports its displaced position",
    );
    let phase = app.tab.studio3d.as_ref().unwrap().mode_phase;
    assert!(phase > 0.0);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().compute_result_rev,
        revision,
        "phase motion should reuse the equilibrium scene"
    );
    let _ = app.studio3d_action(super::Action::ToggleModeAnimation);
    let _ = app.studio3d_action(super::Action::ModeTick(tab, later));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!((studio.mode_phase - phase).abs() < f64::EPSILON);
    assert_eq!(studio.structure.atoms, original);
    let _view = app.studio3d_body().expect("vibrational modes card");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relaxed_scan_records_each_increment_and_holds_other_constraints() {
    let mut structure = Structure::empty();
    structure.add_atom("O", [0.0, 0.0, 0.0], None);
    structure.add_atom("H", [0.96, 0.0, 0.0], None);
    structure.add_atom("H", [-0.24, 0.93, 0.0], None);
    structure.detect_bonds();
    structure.atoms[0].frozen = true;
    let original = structure.clone();
    let held_length = structure.measure_distance(0, 2).unwrap();
    structure
        .constraints
        .push(super::structure::InternalConstraint {
            atoms: vec![0, 2],
            scan: None,
        });
    let scan = super::structure::InternalConstraint {
        atoms: vec![0, 1],
        scan: Some((2, 0.05)),
    };
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let flag = std::sync::atomic::AtomicBool::new(false);
    let config = ComputeConfig {
        family: super::compute::BackendFamily::ForceField,
        force_field: super::compute::ForceFieldKind::Uff,
        ..ComputeConfig::default()
    };
    let result =
        super::compute::run_relaxed_scan_cancellable(&structure, &scan, &config, &cancel, &flag)
            .unwrap();
    assert_eq!(result.frames.len(), 3);
    for (i, frame) in result.frames.iter().enumerate() {
        let target = 0.96 + 0.05 * i as f64;
        assert_eq!(frame.scan_value, Some(target));
        assert_eq!(frame.scan_unit.as_deref(), Some("Å"));
        assert_eq!(frame.coords[0], original.atoms[0].xyz);
        assert!(
            (structure.distance_between(frame.coords[0], frame.coords[1]) - target).abs() < 1e-6
        );
        assert!(
            (structure.distance_between(frame.coords[0], frame.coords[2]) - held_length).abs()
                < 1e-6
        );
        assert!(
            (frame.delta_e_ev.unwrap()
                - (frame.energy_ev.unwrap() - result.frames[0].energy_ev.unwrap()))
            .abs()
                < 1e-12
        );
    }
    flag.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        super::compute::run_relaxed_scan_cancellable(&structure, &scan, &config, &cancel, &flag)
            .unwrap_err(),
        "Canceled"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_cell_opt_and_md_availability_gate_correctly() {
    let mut cfg = ComputeConfig {
        family: super::compute::BackendFamily::Mlip,
        mlip_model: super::compute::MlipModel::OrbV3Omat,
        task: ComputeTask::CellOpt,
        ..ComputeConfig::default()
    };
    // CellOpt requires periodic unit cell.
    assert!(cfg.unavailability_reason(false, false).is_some());
    // A desktop build without MLIP cannot use even an installed checkpoint.
    let expected = if !reshiki_xtb_worker::MLIP_INCLUDED {
        Some("Native MLIP engine requires a desktop build with --features mlip or xtb.")
    } else if cfg.mlip_model.installed_checkpoint().is_none() {
        Some(super::compute::MlipModel::WEIGHTS_REQUIRED)
    } else {
        None
    };
    assert_eq!(cfg.unavailability_reason(true, false), expected);
    // Native NVT MD requires an engine and cannot run as a local preview.
    cfg.task = ComputeTask::MolecularDynamics;
    cfg.family = super::compute::BackendFamily::ForceField;
    assert!(cfg.unavailability_reason(false, false).is_some());
    assert!(cfg.unavailability_reason(false, true).is_some());
    cfg.family = super::compute::BackendFamily::Xtb;
    assert_eq!(
        cfg.unavailability_reason(false, false).is_none(),
        reshiki_xtb_worker::INCLUDED
    );
    assert!(cfg.unavailability_reason(false, true).is_some());
}

#[test]
fn materials3d_studio_actions_reduce_sites_interface_and_kabsch_align() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
    let c_before = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .structure
        .cell
        .unwrap()
        .vectors[2];
    // Shear cell slightly then Minkowski-reduce it; slab must preserve c and C≡O triple bond.
    {
        let studio = app.tab.studio3d.as_mut().unwrap();
        let lat = studio.structure.cell.as_mut().unwrap();
        let a = lat.vectors[0];
        lat.vectors[1][0] += 2.0 * a[0];
        lat.vectors[1][1] += 2.0 * a[1];
        lat.vectors[1][2] += 2.0 * a[2];
    }
    let b_before = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .structure
        .cell
        .unwrap()
        .parameters()[1];
    let _ = app.studio3d_action(super::Action::ReduceCellMinkowski);
    let reduced_struct = &app.tab.studio3d.as_ref().unwrap().structure;
    let b_after = reduced_struct.cell.unwrap().parameters()[1];
    assert!(
        b_after < b_before - 0.1,
        "Minkowski should shorten b ({b_before} -> {b_after})"
    );
    assert_eq!(
        reduced_struct.cell.unwrap().vectors[2],
        c_before,
        "Slab reduction must preserve vacuum vector c"
    );
    assert!(
        reduced_struct.bonds.iter().any(|b| b.order == 3),
        "Reduce must preserve authored C≡O triple bond order"
    );

    // Site placement must reject clashing low height (0.8 Å) and non-finite tilt.
    {
        let studio = app.tab.studio3d.as_mut().unwrap();
        let site0 = studio
            .structure
            .enumerated_adsorption_sites(0.8, super::AdsorbateKind::Co, 0.)
            .unwrap()[0]
            .clone();
        assert!(site0.occupied);
        assert!(
            studio
                .structure
                .place_adsorbate_at_position(
                    site0.position,
                    site0.normal,
                    super::structure::AdsorbateKind::Co,
                    0.0
                )
                .is_err(),
            "0.8 Å Pt-C contact must be rejected as a clash"
        );
        let site_ok = studio
            .structure
            .enumerated_adsorption_sites(1.95, super::AdsorbateKind::Co, 0.)
            .unwrap()[0]
            .clone();
        assert!(
            studio
                .structure
                .place_adsorbate_at_position(
                    site_ok.position,
                    site_ok.normal,
                    super::structure::AdsorbateKind::Co,
                    f64::NAN
                )
                .is_err(),
            "NaN tilt must be rejected"
        );
    }

    // Toggle adsorption sites and click a free site to place adsorbate cleanly.
    let n_before = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
    let _ = app.studio3d_action(super::Action::ToggleAdsorptionSites);
    assert!(app.tab.studio3d.as_ref().unwrap().show_adsorption_sites);
    let free_idx = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .adsorption_markers()
        .unwrap()
        .iter()
        .position(|s| !s.occupied)
        .unwrap();
    let _ = app.studio3d_action(super::Action::Viewport(
        super::viewport::ViewportEvent::ClickAdsorptionSite(free_idx),
    ));
    assert!(app.tab.studio3d.as_ref().unwrap().structure.atoms.len() > n_before);

    // Build heterojunction interface from default Pt(111) + TiO2(001) pair via Zur-McGill!
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
    let _ = app.studio3d_action(super::Action::BuildInterfaceSlab);
    let iface = &app.tab.studio3d.as_ref().unwrap().structure;
    assert_eq!(
        iface.space_group.as_deref(),
        Some("Interface"),
        "Default Pt(111)/TiO2(001) interface must succeed: {}",
        app.tab.studio3d.as_ref().unwrap().status
    );
    assert!(iface.atoms.iter().any(|a| a.element == "Pt"));
    assert!(iface.atoms.iter().any(|a| a.element == "Ti"));

    // Kabsch-align a rotated trajectory frame back to frame 0 orientation AND rotate forces!
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
    {
        let studio = app.tab.studio3d.as_mut().unwrap();
        let coords0: Vec<[f64; 3]> = studio.structure.atoms.iter().map(|a| a.xyz).collect();
        // Rotate frame 1 by +90° around Z + translate; rotate its force vector by the same +90°.
        let coords1: Vec<[f64; 3]> = coords0
            .iter()
            .map(|p| [-p[1] + 5.0, p[0] - 2.0, p[2] + 1.0])
            .collect();
        let forces1: Vec<[f64; 3]> = vec![[0.0, 1.0, 0.0]; coords0.len()];
        let make_frame = |coords, forces| super::compute::TrajectoryFrame {
            energy_ev: Some(0.0),
            delta_e_ev: Some(0.0),
            fmax_ev_a: Some(0.01),
            fmax_comp_ev_a: None,
            pressure: None,
            stress_max_gpa: None,
            temperature_k: None,
            target_temperature_k: None,
            md_step: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            pet_component_count: 0,
            coords,
            cell: None,
            forces,
        };
        studio.compute_result = Some(super::compute::ComputeResult {
            executed_backend: "Test".into(),
            target_engine: "Test".into(),
            task: ComputeTask::GeometryOpt,
            fmax_target: 0.05,
            smax_target_gpa: None,
            fmax_is_component: false,
            converged: true,
            frames: vec![
                make_frame(coords0.clone(), Vec::new()),
                make_frame(coords1, forces1),
            ],
            modes: Vec::new(),
            zpe_ev: None,
            enthalpy_correction_ev: None,
            gibbs_correction_ev: None,
            active_frame: 1,
            applied_frame: None,
        });
        studio.compute_source_state_id = Some(studio.geometry_state_id);
    }
    let frames = &app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .compute_result
        .as_ref()
        .unwrap()
        .frames;
    let (rms, max) = frames[1].displacements_from(&frames[0]).unwrap();
    assert!(rms < 1e-6 && max < 1e-6);
    let _ = app.studio3d_action(super::Action::AlignFrameToStart);
    let studio = app.tab.studio3d.as_ref().unwrap();
    let res = studio.compute_result.as_ref().unwrap();
    let aligned =
        reshiki::materials3d::kabsch_align(&res.frames[1].coords, &res.frames[0].coords).unwrap();
    assert!(aligned.rmsd_ang < 1e-6);
    for (a, b) in res.frames[1].coords.iter().zip(res.frames[0].coords.iter()) {
        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(
            d < 1e-6,
            "Aligned frame should coincide with frame 0, got d={d}"
        );
    }
    // Rotating [0, 1, 0] back by -90° around Z must produce [1, 0, 0].
    let f_rot = res.frames[1].forces[0];
    assert!(
        (f_rot[0] - 1.0).abs() < 1e-6 && f_rot[1].abs() < 1e-6 && f_rot[2].abs() < 1e-6,
        "Kabsch Align must rotate force vectors along with coordinates, got {f_rot:?}"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn constrained_opt_and_scan_honor_selected_forcefield_family() {
    let mut structure = Structure::empty();
    structure.add_atom("O", [0.0, 0.0, 0.0], None);
    structure.add_atom("H", [1.15, 0.0, 0.0], None);
    structure.add_atom("H", [-0.25, 0.95, 0.0], None);
    structure.detect_bonds();
    structure
        .constraints
        .push(super::structure::InternalConstraint {
            atoms: vec![0, 1],
            scan: None,
        });
    let cfg = ComputeConfig {
        family: super::compute::BackendFamily::ForceField,
        force_field: super::compute::ForceFieldKind::Uff,
        task: ComputeTask::GeometryOpt,
        steps_input: "25".into(),
        ..ComputeConfig::default()
    };
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let flag = std::sync::atomic::AtomicBool::new(false);
    let res =
        super::compute::run_constrained_opt_cancellable(&structure, &cfg, &cancel, &flag).unwrap();
    assert!(
        res.executed_backend.contains("UFF"),
        "Constrained opt must honor explicit UFF selection, got {}",
        res.executed_backend
    );
    assert!(res.frames.len() > 1);
    for frame in &res.frames {
        assert_eq!(frame.forces.len(), structure.atoms.len());
        assert!(frame.fmax_ev_a.is_some_and(f64::is_finite));
        assert!(frame.fmax_comp_ev_a.is_some_and(f64::is_finite));
    }
    let final_coords = &res.final_frame().unwrap().coords;
    let held = structure.distance_between(final_coords[0], final_coords[1]);
    assert!(
        (held - 1.15).abs() < 1e-6,
        "Frozen O-H bond must stay at 1.15 Å, got {held:.6}"
    );
}

#[test]
fn reloading_the_same_preset_preserves_the_dirty_tab() {
    use super::Action;
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let edited_id = app.tab.id;
    app.tab.studio3d.as_mut().unwrap().selection = vec![0];
    let _ = app.studio3d_action(Action::NudgeSelected([0.2, 0., 0.]));
    let edited = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz;
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    assert_ne!(app.tab.id, edited_id);
    assert!(!app.tab.studio3d.as_ref().unwrap().is_dirty());
    app.select_tab(app.tab_index(edited_id).unwrap());
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.is_dirty());
    assert_eq!(studio.structure.atoms[0].xyz, edited);
}

#[test]
fn closing_studio_cancels_clean_and_compute_workers() {
    use std::sync::atomic::Ordering;
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let compute = studio.compute_job.start();
    let clean = studio.clean_job.start();
    let _ = app.close_active_tab();
    assert!(compute.flag.load(Ordering::Relaxed));
    assert!(clean.flag.load(Ordering::Relaxed));
    #[cfg(not(target_arch = "wasm32"))]
    assert!(compute.xtb.is_cancelled() && clean.xtb.is_cancelled());
}

#[tokio::test]
async fn new_studio_opens_on_a_clear_black_canvas() {
    use crate::app::{App, Message, drawing_polish_qa::Ui};
    use reshiki::canvas_theme::CanvasTheme;

    let size = iced::Size::new(1240., 800.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.recovered.clear();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    app.tab.doc.canvas_theme = CanvasTheme::Light;
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.doc.canvas_theme, CanvasTheme::Dark);
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.doc.canvas_theme, CanvasTheme::Light);
    let _ = app.studio3d_action(super::Action::OpenNewTab);
    assert!(!app.dirty());
    let output = std::env::var_os("RESHIKI_STUDIO_START_QA").map(std::path::PathBuf::from);
    let pixels = ui.capture_rgba(&app, output.as_deref());
    let controls = ui.semantics(&app);
    let control = |id: &str| {
        controls
            .nodes
            .iter()
            .find(|node| node.id == id && node.enabled)
            .unwrap_or_else(|| panic!("missing {id}"))
            .bounds
    };
    // Measure between Studio controls. The largest leaf in the full app
    // layout can be a transparent layer covering the toolbar as well.
    let rail = control("studio3d-rail-element-C");
    let toolbar = control("studio3d-import");
    let left = (rail.x + rail.width) as usize + 32;
    let right = control("studio3d-tab-Build").x as usize - 12;
    let top = (toolbar.y + toolbar.height) as usize + 12;
    let bottom = control("studio3d-theme").y as usize - 12;
    assert!(right > left + 400 && bottom > top + 400);
    for y in top..bottom {
        let row = y * size.width as usize;
        assert!(
            pixels.as_chunks::<4>().0[row + left..row + right]
                .iter()
                .all(|pixel| *pixel == [0, 0, 0, 255]),
            "unexpected marks on row {y}"
        );
    }
    control("studio3d-starter");
    control("studio3d-periodic-table");
    let _ = app.studio3d_action(super::Action::ToggleCanvasTheme);
    assert_eq!(app.tab.doc.canvas_theme, CanvasTheme::Light);
    let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "studio3d-fit")
    );
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn studio_rejects_drawing_menu_actions_before_starting_io() {
    use super::Action;
    use crate::app::macos_menu::{Command, Dispatch, resolve};

    let (mut app, _) = crate::app::App::new();
    app.tab.busy = false;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let hidden = app.tab.doc.clone();
    let original = app.tab.studio3d.as_ref().unwrap().structure.clone();
    let dispatch = |app: &mut crate::app::App, command| {
        let Dispatch::Messages(messages) = resolve(app, command) else {
            panic!("Expected messages for {command:?}")
        };
        for message in messages {
            let _ = app.update(message);
        }
    };
    for command in [
        Command::ImportSvg,
        Command::ImportStructureOrName,
        Command::PastePicture,
        Command::Cut,
        Command::CopyAsImage,
        Command::Print,
        Command::ExportPanel,
        Command::ExportPng,
        Command::ExportSvg,
        Command::ExportMol,
        Command::ExportAgain,
        Command::ExportQcInput,
        Command::PageSetup,
        Command::CopyAsSmiles,
        Command::CopyAsPng,
        Command::Duplicate,
        Command::CheckDrawing,
        Command::NameMolecule,
        Command::PredictNmr,
        Command::RedrawStereoBonds,
        Command::ReactionRoles,
        Command::AtomMaps,
        Command::BringToFront,
    ] {
        app.tab.studio3d.as_mut().unwrap().status.clear();
        dispatch(&mut app, command);
        assert_eq!(app.tab.reading_files, 0, "{command:?}");
        assert!(!app.tab.clipboard_busy && !app.copy_as_busy, "{command:?}");
        assert!(app.figure_exporting.is_none(), "{command:?}");
        assert_eq!(app.tab.doc, hidden, "{command:?}");
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.structure, original);
        assert!(
            studio.status.contains("drawing tab"),
            "{command:?}: {}",
            studio.status
        );
    }
    dispatch(&mut app, Command::ImportFile);
    assert_eq!(app.tab.reading_files, 1);
    let _ = app.studio3d_action(Action::ToggleStudio);
    assert!(!app.active_is_studio3d());
    dispatch(&mut app, Command::ImportSvg);
    assert_eq!(app.tab.reading_files, 1);
    dispatch(&mut app, Command::PastePicture);
    assert!(app.tab.clipboard_busy);
}

#[test]
fn header_toggle_replaces_blank_tabs_in_place_and_switches_populated_tabs() {
    use crate::app::{Message, tabs};
    use reshiki::document::Point;

    let (mut app, _) = crate::app::App::new();
    let first_tab = app.tab.id;
    assert!(!app.active_is_studio3d());
    assert_eq!(app.strip().count(), 1);

    // Blank 2D page -> clicking 3D replaces it in-place with 3D Studio.
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert!(app.active_is_studio3d());
    assert_eq!(app.tab.id, first_tab);
    assert_eq!(app.strip().count(), 1);

    // Blank 3D page -> clicking 3D replaces it in-place back to 2D.
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert!(!app.active_is_studio3d());
    assert_eq!(app.tab.id, first_tab);
    assert_eq!(app.strip().count(), 1);

    // Tab strip `+` button adds a new blank tab even when the current tab is blank.
    let _ = app.update(Message::Tabs(tabs::Action::New));
    assert_eq!(app.strip().count(), 2);
    let second_tab = app.tab.id;
    assert_ne!(second_tab, first_tab);
    assert!(!app.active_is_studio3d());

    // Clicking 3D on the new blank tab converts it in-place to 3D Studio.
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert!(app.active_is_studio3d());
    assert_eq!(app.tab.id, second_tab);
    assert_eq!(app.strip().count(), 2);

    // A blank tab must not intercept a switch to a workspace already open.
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.id, first_tab);
    assert!(!app.active_is_studio3d());
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.id, second_tab);
    assert!(app.active_is_studio3d());
    assert_eq!(app.strip().count(), 2);

    // Populate both tabs so neither is blank: toggling switches between them without duplicates.
    app.tab
        .studio3d
        .as_mut()
        .unwrap()
        .structure
        .add_atom("C", [0.0; 3], None);
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert!(!app.active_is_studio3d());
    assert_eq!(app.tab.id, first_tab);
    assert_eq!(app.strip().count(), 2);

    // Reopen the populated Studio from a blank drawing without replacing it.
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.id, second_tab);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure.atoms.len(), 1);
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert_eq!(app.tab.id, first_tab);
    app.tab.doc.add_atom("N", Point::new(0., 0.));
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    assert!(app.active_is_studio3d());
    assert_eq!(app.tab.id, second_tab);
    assert_eq!(app.strip().count(), 2);
}

#[test]
fn send_to_2d_preserves_3d_depth_for_2d_tilting() {
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(super::Action::ToggleStudio);
    let mut s = Structure::empty();
    s.name = "OctahedralRu".into();
    let ru = s.add_atom("Ru", [0.0, 0.0, 0.0], None);
    let _px = s.add_atom("Cl", [2.3, 0.0, 0.0], Some(ru));
    let _nx = s.add_atom("Cl", [-2.3, 0.0, 0.0], Some(ru));
    let _py = s.add_atom("N", [0.0, 2.1, 0.0], Some(ru));
    let _ny = s.add_atom("N", [0.0, -2.1, 0.0], Some(ru));
    let _pz = s.add_atom("O", [0.0, 0.0, 2.2], Some(ru));
    let _nz = s.add_atom("O", [0.0, 0.0, -2.2], Some(ru));
    app.tab.studio3d.as_mut().unwrap().structure = s;

    let _ = app.studio3d_action(super::Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert!(!app.active_is_studio3d());
    assert_eq!(app.tab.doc.atoms.len(), 7);

    // Non-planar 3D structure must retain real out-of-plane depth rather than being flattened.
    let depths: Vec<f32> = app.tab.doc.atoms.iter().map(|a| a.depth).collect();
    let max_depth = depths.iter().map(|z| z.abs()).fold(0.0_f32, f32::max);
    assert!(
        max_depth > 10.0,
        "Expected retained 3D depth on embedded 2D atoms, got {depths:?}"
    );

    // Every Ru-ligand 3D distance in (position.x, position.y, depth) must stay rigid under 2D 3D-tilt.
    let ids = app.tab.doc.all_ids();
    let dists_before: Vec<f32> = app
        .tab
        .doc
        .atoms
        .iter()
        .skip(1)
        .map(|a| {
            let ru_a = &app.tab.doc.atoms[0];
            let dx = a.position.x - ru_a.position.x;
            let dy = a.position.y - ru_a.position.y;
            let dz = a.depth - ru_a.depth;
            (dx * dx + dy * dy + dz * dz).sqrt()
        })
        .collect();
    let y_before: Vec<f32> = app.tab.doc.atoms.iter().map(|a| a.position.y).collect();

    reshiki::projection::tilt(&mut app.tab.doc, &ids, 45.0, true);
    let dists_after: Vec<f32> = app
        .tab
        .doc
        .atoms
        .iter()
        .skip(1)
        .map(|a| {
            let ru_a = &app.tab.doc.atoms[0];
            let dx = a.position.x - ru_a.position.x;
            let dy = a.position.y - ru_a.position.y;
            let dz = a.depth - ru_a.depth;
            (dx * dx + dy * dy + dz * dz).sqrt()
        })
        .collect();
    for (b, a) in dists_before.iter().zip(&dists_after) {
        assert!(
            (b - a).abs() < 1e-2,
            "3D bond length must remain invariant under 2D tilt: before={b}, after={a}"
        );
    }
    let y_changed = app
        .tab
        .doc
        .atoms
        .iter()
        .zip(&y_before)
        .any(|(a, &yb)| (a.position.y - yb).abs() > 5.0);
    assert!(
        y_changed,
        "2D tilt must visibly rotate out-of-plane atoms in screen space"
    );

    // Planar XY molecules still arrive cleanly with depth == 0.0.
    let (mut planar_app, _) = crate::app::App::new();
    let _ = planar_app.studio3d_action(super::Action::ToggleStudio);
    let mut flat = Structure::empty();
    let c0 = flat.add_atom("C", [0.0, 0.0, 0.0], None);
    flat.add_atom("O", [1.2, 0.0, 0.0], Some(c0));
    planar_app.tab.studio3d.as_mut().unwrap().structure = flat;
    let _ = planar_app.studio3d_action(super::Action::SendTo2d);
    assert!(
        planar_app.tab.doc.atoms.iter().all(|a| a.depth == 0.0),
        "Planar XY molecules should keep exact zero depth"
    );
}

#[test]
fn gaussview_bond_orders_emit_parallel_3d_cylinders_and_dashed_aromatic_rails() {
    use reshiki::scene::Primitive;

    let mut s = Structure::empty();
    let c0 = s.add_atom("C", [0.0, 0.0, 0.0], None);
    let c1 = s.add_atom("C", [1.34, 0.0, 0.0], None);
    s.set_bond_order(c0, c1, 2);

    let count_quads = |structure: &Structure, show_bond_orders: bool| -> (usize, usize) {
        let doc = structure.to_reshiki_document(super::structure::RenderSceneOptions {
            coords_override: None,
            cell_override: None,
            rotation: [1.0, 0.0, 0.0, 0.0],
            repeat: [1, 1, 1],
            copy_opacity: 0.34,
            show_cell: false,
            show_hydrogens: true,
            show_bond_orders,
            style: reshiki::models3d::Style::BallStick,
            look: reshiki::models3d::Look::Flat,
            labels: reshiki::models3d::Labels::None,
            perspective: 0.0,
            canvas_theme: reshiki::canvas_theme::CanvasTheme::Light,
            color_theme: reshiki::canvas_theme::ColorTheme::default(),
        });
        let prims = reshiki::models3d::primitives(&doc);
        let quads = prims
            .iter()
            .filter(|p| matches!(p, Primitive::ShadedQuad { .. }))
            .count();
        let dashed = prims
            .iter()
            .filter(|p| matches!(p, Primitive::Wire { dash, .. } if *dash > 0.0))
            .count();
        (quads, dashed)
    };

    // Double bond: 2 parallel rails × 2 half-bonds = 4 quads; single mode = 2 quads.
    assert_eq!(count_quads(&s, true), (4, 0));
    assert_eq!(count_quads(&s, false), (2, 0));

    // Triple bond: 3 parallel 3D rails × 2 half-bonds = 6 quads.
    s.set_bond_order(c0, c1, 3);
    assert_eq!(count_quads(&s, true), (6, 0));
    assert_eq!(count_quads(&s, false), (2, 0));

    // Aromatic bond: 1 solid rail (2 half-bond quads) + 1 dashed rail (2 dashed wires).
    s.bonds[0].order = 4;
    assert_eq!(count_quads(&s, true), (2, 2));
    assert_eq!(count_quads(&s, false), (2, 0));
}

#[test]
fn organometallic_coordination_geometries_cover_cn2_through_cn8() {
    use super::structure::{ElementGeometry, ElementPlacement};

    let opts = ElementGeometry::options_for("Fe");
    for required in [
        ElementGeometry::Bare,
        ElementGeometry::Linear,
        ElementGeometry::TrigonalPlanar,
        ElementGeometry::Tetrahedral,
        ElementGeometry::SquarePlanar,
        ElementGeometry::TrigonalBipyramidal,
        ElementGeometry::SquarePyramidal,
        ElementGeometry::Octahedral,
        ElementGeometry::PentagonalBipyramidal,
        ElementGeometry::SquareAntiprismatic,
    ] {
        assert!(opts.contains(&required), "Fe should offer {required:?}");
    }

    for (geom, expected_cn) in [
        (ElementGeometry::Linear, 2),
        (ElementGeometry::TrigonalPlanar, 3),
        (ElementGeometry::Tetrahedral, 4),
        (ElementGeometry::SquarePlanar, 4),
        (ElementGeometry::SeeSaw, 4),
        (ElementGeometry::TrigonalBipyramidal, 5),
        (ElementGeometry::SquarePyramidal, 5),
        (ElementGeometry::Octahedral, 6),
        (ElementGeometry::PentagonalBipyramidal, 7),
        (ElementGeometry::SquareAntiprismatic, 8),
    ] {
        let mut s = Structure::empty();
        let metal = s
            .place_element_fragment("Pt", geom, ElementPlacement::EmptySpace([0.; 3]))
            .expect("place organometallic center");
        assert_eq!(s.atoms[metal].element, "Pt");
        assert_eq!(
            s.atoms.len(),
            1 + expected_cn,
            "{geom:?} should place Pt + {expected_cn} ligands"
        );
        // No two ligands should clash or overlap.
        for i in 1..s.atoms.len() {
            for j in (i + 1)..s.atoms.len() {
                let d = s.measure_distance(i, j).unwrap();
                assert!(
                    d > 1.2,
                    "{geom:?} ligands #{i} and #{j} too close ({d:.3} Å)"
                );
            }
        }
        // Ghost preview must match committed placement atom count and positions.
        let empty = Structure::empty();
        let preview = empty
            .element_fragment_preview("Pt", geom, ElementPlacement::EmptySpace([0.; 3]))
            .expect("ghost preview");
        assert_eq!(preview.atoms.len(), s.atoms.len());
        assert_eq!(preview.bonds.len(), expected_cn);
        for (p, a) in preview.atoms.iter().zip(&s.atoms) {
            assert_eq!(p.0, a.element);
            assert!(
                (p.1[0] - a.xyz[0]).abs() < 1e-9
                    && (p.1[1] - a.xyz[1]).abs() < 1e-9
                    && (p.1[2] - a.xyz[2]).abs() < 1e-9
            );
        }
    }
}

#[test]
fn synced_zmatrix_follows_geometry_but_a_typed_draft_survives_edits() {
    use super::{Action, handle_studio_local_action as act, zmatrix};
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    act(&mut studio, Action::SyncZMatrixFromStructure);
    assert!(!studio.zmatrix_input.is_empty());
    act(&mut studio, Action::LoadPreset(Preset::Caffeine));
    assert!(
        studio.zmatrix_input.is_empty(),
        "stale matrix after replacement"
    );
    act(&mut studio, Action::SyncZMatrixFromStructure);
    act(&mut studio, Action::Undo);
    assert!(studio.zmatrix_input.is_empty(), "stale matrix after Undo");
    act(&mut studio, Action::SyncZMatrixFromStructure);
    studio.selection = vec![0];
    act(&mut studio, Action::NudgeSelected([0.25, 0., 0.]));
    assert!(
        studio.zmatrix_input.is_empty(),
        "stale matrix after moving one atom"
    );
    let draft = "O; H 1 0.96; H 1 0.96 2 104.5";
    act(&mut studio, Action::SetZMatrixInput(draft.into()));
    act(&mut studio, Action::Undo);
    assert_eq!(studio.zmatrix_input, draft);
    assert_eq!(
        zmatrix::parse_zmatrix(&studio.zmatrix_input)
            .unwrap()
            .atoms
            .len(),
        3
    );
}

#[test]
fn rebuilding_from_a_zmatrix_keeps_the_title_and_export_names() {
    use super::{Action, handle_studio_local_action as act};
    let mut structure = Structure::preset(Preset::Ethanol);
    structure.name = "Sample A".into();
    let mut studio = Studio::new(None, structure, None, None, [1; 3]);
    let save_name = studio.suggested_filename();
    let export_name = studio.generated_input_files().unwrap()[0].name.clone();

    // First change the atom count, then reorder the same three elements.
    for matrix in [
        "O; H 1 0.96; H 1 0.96 2 104.5",
        "H; O 1 0.96; H 2 0.96 1 104.5",
    ] {
        let before = studio.structure.clone();
        act(&mut studio, Action::SetZMatrixInput(matrix.into()));
        act(&mut studio, Action::ApplyZMatrix);
        assert_eq!(studio.structure.atoms.len(), 3, "{}", studio.status);
        assert_ne!(studio.structure.atoms[0].element, before.atoms[0].element);
        assert_eq!(studio.title_name(), "Sample A");
        act(&mut studio, Action::Undo);
        assert_eq!(studio.structure, before);
        act(&mut studio, Action::Redo);
        assert_eq!(studio.title_name(), "Sample A");
        assert_eq!(studio.suggested_filename(), save_name);
        assert_eq!(studio.generated_input_files().unwrap()[0].name, export_name);
    }
}

#[test]
fn loading_a_batch_structure_or_new_zmatrix_resets_electronic_overrides() {
    use super::{Action, handle_studio_local_action as act};
    let mut studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
    act(&mut studio, Action::BatchAddCurrent);
    act(&mut studio, Action::LoadPreset(Preset::Ethanol));
    studio.input.charge = "1".into();
    studio.input.multiplicity = "2".into();
    let before = studio.structure.clone();
    let input = studio.input.clone();
    act(
        &mut studio,
        Action::SetZMatrixInput("O; H 1 0.96; H 1 0.96 2 104.5".into()),
    );
    for (action, format) in [
        (Action::BatchLoadEntry(0), InputFormat::Vasp),
        (Action::ApplyZMatrix, InputFormat::Gaussian),
    ] {
        act(&mut studio, action);
        assert_eq!(studio.input.format, format);
        assert!(studio.input.charge.is_empty() && studio.input.multiplicity.is_empty());
        assert_eq!(
            studio.atom_table_fractional,
            studio.structure.cell.is_some()
        );
        assert!(studio.active_preset.is_none());
        assert!(studio.generated_input_files().is_ok(), "{}", studio.status);
        act(&mut studio, Action::Undo);
        assert_eq!(studio.structure, before);
        assert_eq!(studio.input, input);
    }
}

#[test]
fn switching_programs_keeps_user_keywords_and_restores_the_pre_gamess_basis() {
    use super::{Action, InputField, handle_studio_local_action as act, input};
    let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    act(&mut s, Action::SetInputFormat(InputFormat::Orca));
    let preset = input::templates_for(InputFormat::Orca, &[])
        .into_iter()
        .find(|t| t.0.name == "Refine electronic energy")
        .unwrap()
        .0;
    act(&mut s, Action::ApplyQcTemplate(preset));
    assert!(s.input.extra.contains("RIJCOSX"));
    act(
        &mut s,
        Action::InputField(InputField::Method, "PBE0".into()),
    );
    act(&mut s, Action::SetInputFormat(InputFormat::Gaussian));
    assert_eq!(s.input.format, InputFormat::Gaussian);
    assert!(
        !s.generated_input_files().unwrap()[0]
            .text
            .contains("RIJCOSX")
    );
    act(
        &mut s,
        Action::InputField(InputField::Extra, "MyKeyword".into()),
    );
    act(
        &mut s,
        Action::InputField(InputField::Basis, "def2-TZVP".into()),
    );
    act(&mut s, Action::SetInputFormat(InputFormat::Gamess));
    assert_ne!(s.input.basis, "def2-TZVP");
    act(&mut s, Action::SetInputFormat(InputFormat::Gaussian));
    assert_eq!(s.input.basis, "def2-TZVP");
    assert_eq!(s.input.extra, "MyKeyword");
    act(&mut s, Action::SetInputFormat(InputFormat::Gamess));
    act(
        &mut s,
        Action::InputField(InputField::Basis, "cc-pVTZ".into()),
    );
    act(&mut s, Action::SetInputFormat(InputFormat::Gaussian));
    assert_eq!(s.input.basis, "cc-pVTZ");
}

#[test]
fn studio_is_not_blank_with_typed_zmatrix_or_in_flight_import() {
    let mut studio = Studio::new(None, Structure::empty(), None, None, [1; 3]);
    assert!(studio.is_blank());

    studio.zmatrix_input = "O; H 1 0.96".into();
    assert!(!studio.is_blank());
    studio.zmatrix_input.clear();
    assert!(studio.is_blank());

    studio.pending_imports = 1;
    assert!(!studio.is_blank());
    studio.pending_imports = 0;
    assert!(studio.is_blank());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn changing_a_checked_worker_command_retires_only_its_own_status() {
    use super::{Action, MlipModel, handle_studio_local_action};
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let original = studio.structure.clone();
    let command = format!("\"{}\"", std::env::current_exe().unwrap().display());
    handle_studio_local_action(&mut studio, Action::SetupMlipWorker(MlipModel::UmaS1p1));
    handle_studio_local_action(&mut studio, Action::SetWorkerCmd(command.clone()));
    handle_studio_local_action(&mut studio, Action::TestMlipWorker);
    assert!(studio.status.starts_with("Found "));
    handle_studio_local_action(
        &mut studio,
        Action::SetWorkerCmd("missing-worker-for-test".into()),
    );
    assert!(studio.status.is_empty() && studio.compute.worker_status.is_empty());
    assert!(!studio.compute.worker_is_available());
    handle_studio_local_action(&mut studio, Action::TestMlipWorker);
    studio.status = "Selected 9 atoms".into();
    handle_studio_local_action(&mut studio, Action::SetWorkerCmd(command));
    assert_eq!(studio.status, "Selected 9 atoms");
    assert!(studio.compute.worker_status.is_empty());
    handle_studio_local_action(&mut studio, Action::TestMlipWorker);
    handle_studio_local_action(&mut studio, Action::SetMlipModel(MlipModel::LocalDemo));
    assert!(studio.status.is_empty() && studio.compute.worker_status.is_empty());
    assert_eq!(studio.structure, original);
    assert!(!studio.can_undo());
}

#[test]
fn missing_worker_cannot_launch_a_local_job_or_erase_the_trajectory() {
    use super::{Action, InspectorPage, MlipModel};
    use crate::app::{App, Message};
    let (mut app, _) = App::new();
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Compute),
        Action::SetMlipModel(MlipModel::UmaS1p1),
        Action::SetWorkerCmd(String::new()),
        Action::TestMlipWorker,
    ] {
        let _ = app.studio3d_action(action);
    }
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert!(!studio.compute.worker_status.contains("Local Preview"));
    studio.compute_result = Some(run_local_calculation(&studio.structure, &studio.compute));
    let original = studio.compute_result.as_ref().unwrap().frames.len();
    let history = studio.undo_stack.len();
    let _ = app.studio3d_action(Action::RunCompute);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(!studio.compute_job.running());
    assert!(studio.status.contains("executable"));
    assert_eq!(
        studio.compute_result.as_ref().unwrap().frames.len(),
        original
    );
    assert_eq!(studio.undo_stack.len(), history);
    let _ = app.studio3d_action(Action::ToggleMlipModels);
    assert!(app.tab.studio3d.as_ref().unwrap().mlip_models_open);
    let _ = app.studio3d_action(Action::SetTool(super::Tool::Atom));
    assert!(!app.tab.studio3d.as_ref().unwrap().mlip_models_open);
    let _ = app.studio3d_action(Action::ToggleMlipModels);
    let _ = app.update(Message::Escape);
    assert!(!app.tab.studio3d.as_ref().unwrap().mlip_models_open);
    let _ = app.studio3d_action(Action::SetMlipModel(MlipModel::LocalDemo));
    let _ = app.studio3d_action(Action::RunCompute);
    assert!(app.tab.studio3d.as_ref().unwrap().compute_job.running());
    let _ = app.studio3d_action(Action::CancelCompute);
}

#[test]
fn polymer_starters_load_the_periodic_cli_inputs_without_extra_preview_copies() {
    for (preset, counts) in [
        (Preset::Polyethylene, [32, 64, 0]),
        (Preset::IsotacticPp, [36, 72, 0]),
        (Preset::Pet, [40, 32, 16]),
    ] {
        let s = Structure::preset(preset);
        assert!(preset.is_periodic() && s.cell.is_some());
        assert_eq!(preset.preview_repeat(), [1; 3]);
        assert_eq!(s.atoms.len(), counts.iter().sum::<usize>());
        assert_eq!(
            ["C", "H", "O"].map(|symbol| s.atoms.iter().filter(|a| a.element == symbol).count()),
            counts
        );
        assert!(!s.bonds.is_empty());
    }
}

#[test]
fn md_preserves_requested_steps_and_bounds_saved_frames() {
    let mut cfg = ComputeConfig {
        task: ComputeTask::MolecularDynamics,
        mlip_model: super::compute::MlipModel::OrbV3Omat,
        ..Default::default()
    };
    assert_eq!(cfg.max_steps(), 1000);
    assert_eq!(cfg.md_save_every(12), 2);
    for steps in [1, 300, 301, 999, 1000, 10_001, 1_000_000] {
        cfg.set_step_count(steps.to_string());
        for n in [1, 12, 6000, reshiki::qcdata::MAX_FRAME_ATOMS] {
            let stride = cfg.md_save_every(n);
            let count = 1 + cfg.max_steps().div_ceil(stride);
            assert!(count <= reshiki::qcdata::MAX_FRAMES);
            assert!(count * n <= reshiki::qcdata::MAX_TRAJECTORY_ATOMS);
            assert_eq!(cfg.max_steps(), steps);
        }
    }
    cfg.task = ComputeTask::GeometryOpt;
    assert_eq!(cfg.max_steps(), 40);
    cfg.set_step_count("85".into());
    cfg.task = ComputeTask::MolecularDynamics;
    assert_eq!(cfg.max_steps(), 1_000_000);
    cfg.task = ComputeTask::CellOpt;
    assert_eq!(cfg.max_steps(), 85);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn md_live_preview_is_read_only_and_rejects_late_progress() {
    use super::{Action, InspectorPage, jobs::MdProgress};
    let (mut app, _) = crate::app::App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
    let id = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute.task = ComputeTask::MolecularDynamics;
    studio.compute_job.start();
    let original = studio.structure.atoms[0].xyz;
    let mut coords: Vec<_> = studio.structure.atoms.iter().map(|a| a.xyz).collect();
    coords[0][0] += 0.1;
    let moved = coords[0];
    let progress = Action::MdProgress(
        id,
        studio.compute_job.id,
        studio.geometry_state_id,
        MdProgress {
            step: 40,
            steps: 1000,
            seconds: 1.,
            temperature_k: 299.,
            time_fs: 1.,
            coords: coords.into(),
        },
    );
    let _ = app.studio3d_action(progress.clone());
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.displayed_structure().atoms[0].xyz, moved);
    assert!(studio.block_preview_edit());
    assert_eq!(studio.structure.atoms[0].xyz, original);
    assert!(studio.preview_structure.get().is_none());
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.atom_coord_inputs[0] = "12.".into();
    let revision = studio.compute_result_rev;
    let _ = app.studio3d_action(progress.clone());
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.compute_result_rev, revision);
    assert_eq!(studio.atom_coord_inputs[0], "12.");
    assert_eq!(studio.displayed_structure().atoms[0].xyz, original);
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
    let _ = app.studio3d_action(Action::CancelCompute);
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.status, "MD canceled");
    assert_eq!(studio.displayed_structure().atoms[0].xyz, original);
    studio.compute_job.start();
    let _ = app.studio3d_action(progress);
    assert!(app.tab.studio3d.as_ref().unwrap().md_progress.is_none());
}

#[cfg(all(any(feature = "xtb", feature = "mlip"), not(target_arch = "wasm32")))]
#[test]
#[ignore = "requires RESHIKI_XTB_EXECUTABLE and installed OrbMol-v2 compact and Orb-v3 OMat"]
fn native_md_runs_molecules_and_crystals_with_live_progress() {
    use super::compute::{BackendFamily, MlipModel, run_native_worker};
    let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    for (preset, model, steps) in [
        (Preset::Ethanol, MlipModel::OrbMolV2Fp16, 1_001),
        (Preset::Silicon, MlipModel::OrbV3Omat, 100),
    ] {
        let structure = Structure::preset(preset);
        let cfg = ComputeConfig {
            family: BackendFamily::Mlip,
            task: ComputeTask::MolecularDynamics,
            mlip_model: model,
            md_steps_input: Some(steps.to_string()),
            threads: 4,
            ..Default::default()
        };
        let stride = cfg.md_save_every(structure.atoms.len());
        let mut progress = Vec::new();
        let result = run_native_worker(&exe, &structure, &cfg, &Default::default(), |p| {
            assert_eq!(p.coords.len(), structure.atoms.len());
            assert!(p.temperature_k.is_finite());
            progress.push(p.step);
        })
        .unwrap();
        assert_eq!(progress[0], 0);
        assert_eq!(progress.last(), Some(&steps));
        assert!(progress.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(result.frames.len(), 1 + steps.div_ceil(stride));
        for (i, frame) in result.frames.iter().enumerate() {
            assert_eq!(frame.time_fs, Some((i * stride).min(steps) as f64));
            assert_eq!(frame.pressure.is_some(), structure.cell.is_some());
            assert!(frame.energy_ev.unwrap().is_finite());
            assert!(frame.coords.iter().flatten().all(|v| v.is_finite()));
        }
        eprintln!(
            "{preset:?}: {} · {} frames",
            result.executed_backend,
            result.frames.len()
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn periodic_polymer_md_uses_the_native_integrator_in_studio() {
    use super::compute::{BackendFamily, run_native_xtb_or_mlip};
    use reshiki_xtb_worker::client::Cancel;
    for preset in [Preset::Polyethylene, Preset::IsotacticPp, Preset::Pet] {
        let mut structure = Structure::preset(preset);
        structure.atoms[0].frozen = true;
        let mut cfg = ComputeConfig {
            family: BackendFamily::ForceField,
            polymer_ff: true,
            task: ComputeTask::MolecularDynamics,
            md_schedule_input: "0:300,2:500,4:300".into(),
            md_timestep_input: "0.5".into(),
            ..Default::default()
        };
        assert_eq!(cfg.unavailability_for_structure(&structure, false), None);
        assert!(cfg.native_engine_ready(true) && !cfg.worker_is_available());
        let mut progress = Vec::new();
        let report = run_native_xtb_or_mlip(&structure, &cfg, &Cancel::default(), |p| {
            progress.push(p.step)
        })
        .unwrap();
        assert!(report.executed_backend.contains("Polymer FF"));
        assert_eq!(progress.first(), Some(&0));
        assert_eq!(progress.last(), Some(&4));
        let last = report.frames.last().unwrap();
        assert_eq!(last.md_step, Some(4));
        assert_eq!(last.target_temperature_k, Some(300.));
        assert_eq!(last.time_fs, Some(2.));
        assert_eq!(last.coords[0], structure.atoms[0].xyz);
        assert!(last.pressure.is_some());
        cfg.task = ComputeTask::SinglePoint;
        let single = run_native_xtb_or_mlip(&structure, &cfg, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(single.frames[0].energy_ev, report.frames[0].energy_ev);
        cfg.task = ComputeTask::GeometryOpt;
        assert!(
            cfg.unavailability_for_structure(&structure, false)
                .is_some()
        );
    }
}

#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    any(feature = "mlip", feature = "xtb")
))]
#[test]
fn periodic_mace_metal_cannot_fall_back_to_preview_or_external_worker() {
    use super::compute::{BackendFamily, Device, MlipModel};
    let mut cfg = ComputeConfig {
        family: BackendFamily::Mlip,
        mlip_model: MlipModel::MaceMetal,
        task: ComputeTask::MolecularDynamics,
        device: Device::Cpu,
        ..Default::default()
    };
    assert!(MlipModel::options_for(true).contains(&MlipModel::MaceMetal));
    assert!(!MlipModel::options_for(false).contains(&MlipModel::MaceMetal));
    assert!(!cfg.worker_is_available());
    assert!(
        cfg.unavailability_reason(true, false)
            .unwrap()
            .contains("Metal")
    );
    assert!(cfg.unavailability_reason(true, true).is_some());
    cfg.device = Device::Metal;
    let installed =
        reshiki_mlip::mace_model_dir().is_some_and(|d| d.join("manifest.toml").is_file());
    assert_eq!(cfg.native_engine_ready(true), installed);
    for task in [ComputeTask::GeometryOpt, ComputeTask::CellOpt] {
        cfg.task = task;
        assert_eq!(cfg.unavailability_reason(true, false).is_none(), installed);
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop-lite")))]
#[test]
fn periodic_pet_opt_out_blocks_new_jobs_without_altering_a_saved_or_running_calculation() {
    use super::compute::{BackendFamily, MlipModel};
    use super::{Action, App};
    use crate::app::mlip::Action as MlipAction;
    use crate::appearance::MlipPrefs;

    assert!(
        !serde_json::from_str::<MlipPrefs>("{}")
            .unwrap()
            .pet_disabled
    );
    let (mut app, _) = App::new();
    let before = app.appearance.mlip.clone();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Silicon));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute.family = BackendFamily::Mlip;
    studio.compute.set_mlip_model_for(MlipModel::PetOamL, true);
    studio.compute_result = Some(run_local_calculation(
        &studio.structure,
        &ComputeConfig::default(),
    ));
    let _ = studio.compute_job.start();
    let id = studio.compute_job.id;
    let _ = app.mlip_settings_action(MlipAction::SetPetEnabled(false));
    let saved = serde_json::to_string(&app.appearance.mlip).unwrap();
    assert!(
        serde_json::from_str::<MlipPrefs>(&saved)
            .unwrap()
            .pet_disabled
    );
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert!(studio.compute_job.finish(id));
    let _ = app.studio3d_action(Action::RunCompute);
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.status, MlipModel::PET_DISABLED);
    assert!(!studio.compute_job.running());
    studio.status.clear();
    let _ = app.run_studio3d_clean(None, false);
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.status, MlipModel::PET_DISABLED);
    assert_eq!(studio.compute_job.id, id);
    assert!(studio.compute_result.is_some());
    assert_eq!(studio.compute.saved_method().as_id(), "pet-oam-l");
    let _ = app.studio3d_action(Action::EnablePet);
    assert_eq!(
        app.appearance.mlip,
        MlipPrefs {
            pet_disabled: false,
            ..before
        }
    );
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(
        studio
            .compute
            .disabled_model(app.appearance.mlip.pet_disabled)
            .is_none()
    );
    assert!(studio.compute_result.is_some());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn periodic_pet_picker_and_launch_follow_local_configuration() {
    use super::compute::{MlipModel, SavedComputeMethod};
    use crate::appearance::MlipDevicePref;
    use reshiki_xtb_jobs::periodic::PetConfig;

    let pet = MlipModel::PetOamL;
    assert_eq!(pet.label(), "PET-OAM-L (Rust)");
    assert_eq!(pet.catalog_id(), None);
    assert!(MlipModel::options_for(true).contains(&pet));
    assert!(!MlipModel::options_for(false).contains(&pet));
    assert_eq!(
        SavedComputeMethod::from_id("pet-oam-l"),
        SavedComputeMethod::Mlip(pet)
    );
    let mut cfg = ComputeConfig::default();
    cfg.set_mlip_model_for(MlipModel::UmaS1p1, true);
    cfg.set_mlip_model_for(pet, true);
    assert!(cfg.worker_cmd.is_empty() && !cfg.worker_is_available());
    assert_eq!(cfg.saved_method().as_id(), "pet-oam-l");
    cfg.sync_for_structure(&Structure::preset(Preset::Ethanol));
    assert_ne!(cfg.mlip_model, pet);
    let silicon = Structure::preset(Preset::Silicon);
    cfg.sync_for_structure(&silicon);
    assert_eq!(cfg.mlip_model, pet);
    assert!(!cfg.native_engine_ready(false));
    assert!(cfg.native_engine_status(false).is_none());
    let setup_reason = if PetConfig::from_env(Some(false)).is_ok() {
        None
    } else if !cfg!(any(feature = "mlip", feature = "xtb")) {
        Some(MlipModel::PET_SETUP_REQUIRED)
    } else if reshiki::mlip_download::pet_override().is_some() {
        Some(MlipModel::PET_OVERRIDE_INVALID)
    } else {
        Some(MlipModel::WEIGHTS_REQUIRED)
    };
    for (device, gpu) in [
        (MlipDevicePref::Auto, None),
        (MlipDevicePref::Cpu, Some(false)),
        (MlipDevicePref::Gpu, Some(true)),
    ] {
        cfg.native_device = device;
        let config = PetConfig::from_env(gpu);
        let ready = config.is_ok();
        if device == MlipDevicePref::Gpu && !cfg!(all(target_os = "macos", target_arch = "aarch64"))
        {
            assert!(!ready);
        }
        let (_, reason) = cfg
            .mlip_model_options(true)
            .find(|(m, _)| *m == pet)
            .unwrap();
        assert_eq!(reason, setup_reason);
        assert_eq!(cfg.native_engine_ready(true), ready);
        let status = cfg.native_engine_status(true);
        assert_eq!(status.is_some(), ready);
        match config {
            Ok(config) => {
                let backend = config.backend();
                assert!(status.unwrap().contains(backend));
                match device {
                    MlipDevicePref::Gpu => assert_eq!(backend, "Rust · Metal FP32"),
                    MlipDevicePref::Cpu if cfg!(target_os = "macos") => {
                        assert_eq!(backend, "Rust · Accelerate FP32");
                    }
                    MlipDevicePref::Cpu => assert_eq!(backend, "Rust · faer FP32"),
                    MlipDevicePref::Auto => assert!(backend.starts_with("Rust · ")),
                }
            }
            Err(error) => assert_eq!(cfg.launch_error(MlipModel::PET_SETUP_REQUIRED), error),
        }
        for task in [
            ComputeTask::SinglePoint,
            ComputeTask::GeometryOpt,
            ComputeTask::CellOpt,
            ComputeTask::MolecularDynamics,
        ] {
            cfg.task = task;
            assert_eq!(
                cfg.unavailability_for_structure(&silicon, false),
                (!ready).then_some(setup_reason.unwrap_or(MlipModel::PET_SETUP_REQUIRED))
            );
            assert!(cfg.unavailability_for_structure(&silicon, true).is_some());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn periodic_pet_and_mace_jobs_require_neutral_cells_and_ignore_electron_parity() {
    use super::compute::{MlipModel, native_job};
    let mut cell = Structure::empty();
    cell.cell = Structure::preset(Preset::Silicon).cell;
    cell.add_atom("Au", [0.; 3], None);
    cell.add_atom("Pd", [2., 0., 0.], None);
    cell.atoms[1].isotope = Some(106);
    cell.atoms[0].frozen = true;
    assert_eq!(cell.recommended_multiplicity(), 2);
    for mlip_model in [MlipModel::PetOamL, MlipModel::MaceMetal] {
        let mut cfg = ComputeConfig {
            mlip_model,
            native_tight: true,
            ..Default::default()
        };
        for task in [
            ComputeTask::SinglePoint,
            ComputeTask::GeometryOpt,
            ComputeTask::CellOpt,
            ComputeTask::MolecularDynamics,
        ] {
            cfg.task = task;
            let (job, backend, _) = native_job(&cell, &cfg).unwrap();
            assert_eq!((job.charge, job.uhf), (0, 0));
            assert!(job.mlip.is_none() && job.tight);
            assert_eq!(job.fixed, [0]);
            assert_eq!(job.optimize, task == ComputeTask::GeometryOpt);
            if task == ComputeTask::MolecularDynamics {
                assert!(job.masses.is_some());
                assert_eq!(job.isotope_labels, [79000, 46106]);
            }
            assert!(mlip_model.label().starts_with(&backend));
        }
        for task in [
            ComputeTask::Frequencies,
            ComputeTask::Conformers,
            ComputeTask::Neb,
        ] {
            cfg.task = task;
            assert!(native_job(&cell, &cfg).is_err());
        }
        cfg.task = ComputeTask::GeometryOpt;
        assert!(cfg.scan_unavailability(cell.engine_input()).is_some());
        let mut constrained = cell.clone();
        assert!(constrained.toggle_internal_freeze(&[0, 1]));
        assert!(
            cfg.unavailability_for_structure(&constrained, false)
                .unwrap()
                .contains("internal")
        );
        let mut charged = cell.clone();
        charged.atoms[0].charge = 1;
        assert!(
            cfg.unavailability_for_structure(&charged, false)
                .unwrap()
                .contains("neutral")
        );
        assert!(native_job(&charged, &cfg).is_err());
        assert!(native_job(&Structure::preset(Preset::Ethanol), &cfg).is_err());
    }
}

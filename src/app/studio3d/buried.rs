//! Atom membership shared by buried volume and solid angle. Selecting contributors
//! never changes the ordinary ordered selection, geometry or undo history.
use super::{Studio, structure::is_metal_element};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuriedPick {
    Ligand,
    Atom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Contributors {
    pub center: usize,
    pub picked: Arc<[bool]>,
    pub count: usize,
    pub exclude: bool,
}

impl Contributors {
    pub fn includes(&self, index: usize) -> bool {
        self.picked.get(index).is_some_and(|&on| on != self.exclude)
    }

    pub fn pick_count_label(&self, visible: usize) -> String {
        let hidden = self.count - visible;
        if hidden == 0 {
            format!("{visible} picked")
        } else {
            format!("{visible} picked · {hidden} H off")
        }
    }

    pub fn marked(&self, index: usize, element: &str, include_h: bool) -> bool {
        (include_h || element != "H") && self.picked.get(index) == Some(&true)
    }
}

impl Studio {
    pub(super) fn atom_label(&self, i: usize) -> String {
        self.structure.atoms.get(i).map_or_else(
            || format!("#{}", i + 1),
            |at| format!("{}{}", at.display_symbol(), i + 1),
        )
    }

    /// While switching ligands an empty picker still owns its center and
    /// filter rule. It contributes no filter to calculations or undo history.
    pub(super) fn active_contributors(&self) -> Option<&Contributors> {
        self.buried_contributors
            .as_ref()
            .filter(|set| set.count > 0)
    }

    pub(super) fn set_buried_pick(&mut self, kind: Option<BuriedPick>) {
        self.buried_pick = kind;
        if kind.is_none() {
            if self
                .buried_contributors
                .as_ref()
                .is_some_and(|set| set.count == 0)
            {
                self.buried_contributors = None;
            }
        } else if self.buried_contributors.is_none()
            && let Some(center) = self.steric_center()
        {
            self.buried_contributors = Some(Contributors {
                center,
                picked: vec![false; self.structure.atoms.len()].into(),
                count: 0,
                exclude: false,
            });
        }
    }

    /// A click toggles a whole component. Picking an incompletely selected
    /// ligand completes it. The next click on that ligand removes it.
    pub(super) fn pick_contributor(&mut self, index: usize, kind: BuriedPick) {
        let Some(atom) = self.structure.atoms.get(index) else {
            return;
        };
        let Some(group) = self.buried_contributors.as_mut() else {
            return;
        };
        let center = group.center;
        if index == center {
            self.status = format!(
                "{} is the sphere center. Pick a neighboring atom.",
                self.atom_label(center)
            );
            return;
        }
        let mut indices = match kind {
            BuriedPick::Ligand => {
                if is_metal_element(&atom.element) {
                    self.status =
                        "Pick a ligand atom. To pick another metal, use Pick atom.".into();
                    return;
                }
                self.structure.buried_ligand(index, center)
            }
            BuriedPick::Atom => vec![index],
        };
        // Toggle by the atoms that actually contribute. A whole-ligand pick
        // still remembers its H atoms when Include H is turned back on.
        let eligible = |i: usize| {
            self.buried_include_h
                || self
                    .structure
                    .atoms
                    .get(i)
                    .is_some_and(|a| a.element != "H")
        };
        if !indices.iter().copied().any(eligible) {
            self.status = "Turn on Include H to pick a hydrogen atom".into();
            return;
        }
        let add = indices
            .iter()
            .any(|&i| eligible(i) && group.picked.get(i) == Some(&false));
        // When the last heavy atom is removed individually, clear only this
        // ligand's hidden H picks, keeping other selected ligands intact.
        if kind == BuriedPick::Atom
            && !add
            && !self.buried_include_h
            && group
                .picked
                .iter()
                .enumerate()
                .any(|(i, &on)| on && !eligible(i))
        {
            let ligand = self.structure.buried_ligand(index, center);
            if !ligand
                .iter()
                .any(|&i| i != index && eligible(i) && group.picked.get(i) == Some(&true))
            {
                indices = ligand;
            }
        }
        let mask = Arc::make_mut(&mut group.picked);
        for i in indices {
            if let Some(picked) = mask.get_mut(i) {
                *picked = add;
            }
        }
        group.count = mask.iter().filter(|&&b| b).count();
        self.show_buried_pick_status();
    }

    pub(super) fn marked_sites<'a>(
        &'a self,
        group: &'a Contributors,
    ) -> impl Iterator<Item = usize> + 'a {
        self.structure
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, atom)| {
                group
                    .marked(i, &atom.element, self.buried_include_h)
                    .then_some(i)
            })
    }

    pub(super) fn show_buried_pick_status(&mut self) {
        let Some(group) = self.active_contributors() else {
            self.status = "Using all surrounding atoms".into();
            return;
        };
        let mode = if group.exclude {
            "Excluding"
        } else {
            "Including only"
        };
        let visible = if self.buried_include_h {
            group.count
        } else {
            self.marked_sites(group).count()
        };
        self.status = format!(
            "{mode} {} · Center {}",
            group.pick_count_label(visible),
            self.atom_label(group.center)
        );
    }

    pub(super) fn use_buried_selection(&mut self) {
        let center = match self.buried_selection_center() {
            Ok(center) => center,
            Err(message) => {
                self.status = message.into();
                return;
            }
        };
        let mut picked = vec![false; self.structure.atoms.len()];
        for &i in &self.selection {
            if i != center
                && let Some(site) = picked.get_mut(i)
            {
                *site = true;
            }
        }
        let count = picked.iter().filter(|&&b| b).count();
        if count == 0 {
            self.status = "Select atoms other than the sphere center".into();
            return;
        }
        self.buried_contributors = Some(Contributors {
            center,
            picked: picked.into(),
            count,
            exclude: self.buried_contributors.as_ref().is_some_and(|c| c.exclude),
        });
        self.show_buried_pick_status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{
        Action, InspectorPage, Preset, Structure, Tool, ViewportEvent,
        handle_studio_local_action as act, structure::Lattice, view,
    };

    #[test]
    fn fitting_copying_and_saving_keep_atom_clicks_with_the_steric_picker() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ferrocene));
        let _ = app.studio3d_action(Action::SetTool(Tool::Erase));
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Analyze));
        let before = app.tab.studio3d.as_ref().unwrap();
        let atoms = before.structure.atoms.clone();
        let edits = before.undo_stack.len();

        for (kind, count) in [(BuriedPick::Ligand, 10), (BuriedPick::Atom, 1)] {
            let _ = app.studio3d_action(Action::PickBuried(Some(kind)));
            let _ = app.studio3d_action(Action::FitCamera);
            let _ = app.studio3d_action(Action::CopyCluster);
            if kind == BuriedPick::Atom {
                // Drop the picker task before any save dialog or file access.
                let _ = app.save_studio3d_document(true, None);
            }
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::ClickAtom {
                index: 1,
                additive: false,
                alt: false,
            }));
            let s = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(s.structure.atoms, atoms);
            assert_eq!(s.undo_stack.len(), edits);
            assert_eq!(s.buried_pick, Some(kind));
            assert_eq!(s.active_contributors().unwrap().count, count);
            let _ = app.studio3d_action(Action::ResetBuriedPicks);
        }
        let s = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(s.tool, Tool::Erase);
        assert!(s.buried_pick.is_none());
    }

    #[test]
    fn buried_ligand_filter_matches_the_other_ring_without_moving_the_center() {
        let original = Structure::preset(Preset::Ferrocene);
        let mut s = Studio::new(None, original.clone(), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.show_buried_volume = true;
        s.tool = Tool::Erase;
        let start = (s.state_id, s.geometry_state_id, s.undo_stack.len());
        let full = s.buried_volume_result().unwrap();
        assert_eq!(full.ligands.len(), 20);
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        let hit = |index| {
            Action::Viewport(ViewportEvent::ClickAtom {
                index,
                additive: false,
                alt: false,
            })
        };
        act(&mut s, hit(0));
        assert!(s.active_contributors().is_none());
        act(&mut s, hit(1));
        let first = s.buried_volume_result().unwrap();
        assert_eq!((first.center_atom, first.ligands.len()), (0, 10));
        assert!(first.ligands.iter().all(|(xyz, _)| xyz[2] > 0.));
        assert!(first.percent_buried > 0. && first.percent_buried < full.percent_buried);
        let overlay = view::viewport(&s, Default::default(), Default::default());
        assert!(Arc::ptr_eq(overlay.buried_volume.as_ref().unwrap(), &first));
        assert!(overlay.picking_buried);
        assert_eq!(overlay.tool, Tool::Measure);
        act(&mut s, Action::ExcludeBuriedPicks(true));
        let other = s.buried_volume_result().unwrap();
        assert!(other.ligands.iter().all(|(xyz, _)| xyz[2] < 0.));
        assert_ne!(other.axes, first.axes);
        act(&mut s, Action::ResetBuriedPicks);
        assert_eq!(&full, &s.buried_volume_result().unwrap());
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut s, Action::SelectAtomFromList(19));
        assert_eq!(other, s.buried_volume_result().unwrap());
        act(&mut s, Action::ToggleBuriedIncludeH);
        assert_eq!(s.buried_volume_result().unwrap().ligands.len(), 5);
        act(&mut s, Action::ToggleBuriedIncludeH);
        act(&mut s, hit(1));
        assert_eq!(s.buried_volume_result().unwrap(), full);
        act(&mut s, hit(5));
        assert_eq!(s.buried_volume_result().unwrap(), other);
        act(&mut s, Action::PickBuried(Some(BuriedPick::Atom)));
        act(&mut s, hit(11));
        assert_eq!(s.buried_volume_result().unwrap().ligands.len(), 9);
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut s, hit(13));
        assert_eq!(s.buried_volume_result().unwrap(), other);
        act(&mut s, Action::PickBuried(None));
        assert_eq!(s.tool, Tool::Erase);
        act(&mut s, Action::PickBuried(Some(BuriedPick::Atom)));
        act(&mut s, Action::SetActiveElement("N".into()));
        assert!(s.buried_pick.is_none());
        assert_eq!(s.tool, Tool::Atom);
        assert_eq!(s.buried_volume_result().unwrap(), other);
        assert!(s.selection.is_empty());
        assert_eq!(s.structure.atoms, original.atoms);
        assert_eq!(start, (s.state_id, s.geometry_state_id, s.undo_stack.len()));
    }

    #[test]
    fn ligand_and_atom_picks_agree_when_hydrogens_are_excluded() {
        let mut m = Structure::empty();
        let fe = m.add_atom("Fe", [0.; 3], None);
        let n = m.add_atom("N", [2., 0., 0.], Some(fe));
        let h = m.add_atom("H", [2., 1., 0.], Some(n));
        let c = m.add_atom("C", [3., -1., 0.], Some(n));
        let o = m.add_atom("O", [-2., 0., 0.], Some(fe));
        let hydride = m.add_atom("H", [0., 0., -1.6], Some(fe));
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        act(&mut s, Action::ToggleBuriedIncludeH);
        let all = s.buried_volume_result().unwrap();
        let atom = || Action::PickBuried(Some(BuriedPick::Atom));
        let ligand = || Action::PickBuried(Some(BuriedPick::Ligand));
        act(&mut s, atom());
        for i in [n, c] {
            act(&mut s, Action::SelectAtomFromList(i));
        }
        assert_eq!(s.solid_angle_result().unwrap().count, 2);
        act(&mut s, ligand());
        act(&mut s, Action::SelectAtomFromList(n));
        assert!(s.active_contributors().is_none());
        assert_eq!(s.buried_volume_result().unwrap(), all);

        // The ligand still owns its H if Include H is turned back on.
        act(&mut s, Action::SelectAtomFromList(h));
        assert!(s.status.contains("2 picked · 1 H off"));
        act(&mut s, Action::ToggleBuriedIncludeH);
        assert!(s.status.contains("3 picked"));
        assert!(!s.status.contains("H off"));
        assert_eq!(s.solid_angle_result().unwrap().count, 3);
        act(&mut s, Action::ToggleBuriedIncludeH);
        act(&mut s, Action::ExcludeBuriedPicks(true));
        assert!(s.status.contains("Excluding 2 picked · 1 H off"));
        act(&mut s, Action::ExcludeBuriedPicks(false));
        assert!(s.status.contains("Including only 2 picked · 1 H off"));
        act(&mut s, atom());
        act(&mut s, Action::SelectAtomFromList(o));
        act(&mut s, Action::SelectAtomFromList(n));
        assert!(s.active_contributors().unwrap().picked[h]);
        act(&mut s, Action::SelectAtomFromList(c));
        let remaining = s.active_contributors().unwrap();
        assert_eq!(remaining.count, 1);
        assert!(remaining.picked[o]);
        act(&mut s, Action::SelectAtomFromList(o));
        assert!(s.active_contributors().is_none());
        act(&mut s, ligand());
        act(&mut s, Action::SelectAtomFromList(hydride));
        assert!(s.active_contributors().is_none());
        assert!(s.status.contains("Include H"));
    }

    #[test]
    fn buried_switching_excluded_ligands_keeps_the_center_and_rule_until_done() {
        let mut s = Studio::new(
            None,
            Structure::preset(Preset::Ferrocene),
            None,
            None,
            [1; 3],
        );
        s.page = InspectorPage::Analyze;
        let all = s.buried_volume_result().unwrap();
        let ligand = || Action::PickBuried(Some(BuriedPick::Ligand));
        act(&mut s, ligand());
        act(&mut s, Action::SelectAtomFromList(1));
        act(&mut s, Action::ExcludeBuriedPicks(true));
        act(&mut s, Action::PickBuried(None));
        act(&mut s, Action::SelectAtomFromList(3));
        assert_eq!(s.steric_center(), Some(0));
        act(&mut s, ligand());
        act(&mut s, Action::SelectAtomFromList(1));
        assert_eq!(s.steric_center(), Some(0));
        assert_eq!(s.buried_volume_result().unwrap(), all);
        assert_eq!(s.solid_angle_result().unwrap().count, 20);
        act(&mut s, Action::SelectAtomFromList(19));
        assert!(s.buried_contributors.as_ref().unwrap().exclude);
        let top = s.buried_volume_result().unwrap();
        assert_eq!(top.ligands.len(), 10);
        assert!(top.ligands.iter().all(|(xyz, _)| xyz[2] > 0.));
        act(&mut s, Action::SelectAtomFromList(19));
        act(&mut s, Action::PickBuried(None));
        assert!(s.buried_contributors.is_none());
        assert_eq!(s.steric_center(), Some(3));

        act(&mut s, Action::SelectAtomFromList(0));
        act(&mut s, ligand());
        act(&mut s, Action::ExcludeBuriedPicks(true));
        assert_eq!(s.buried_volume_result().unwrap(), all);
        act(&mut s, Action::SelectAtomFromList(19));
        assert_eq!(s.buried_volume_result().unwrap(), top);
        act(&mut s, Action::SelectAtomFromList(19));
        act(&mut s, Action::SelectPage(InspectorPage::Build));
        assert!(s.buried_contributors.is_none());
    }

    #[test]
    fn clearing_a_measurement_keeps_fixed_analysis_sites() {
        let mut m = Structure::empty();
        m.add_atom("Fe", [-7., 0., 0.], None);
        let pd = m.add_atom("Pd", [0., 0., 0.], None);
        m.add_atom("Cl", [2.3, 0., 0.], Some(pd));
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        act(&mut s, Action::SetBuriedCenterAtom(pd));
        s.selection = vec![pd, 2];
        act(&mut s, Action::SetSterimolFromSelection);
        let volume = s.buried_volume_result().unwrap();
        s.selection = vec![0, 2];
        act(&mut s, Action::ClearSelection);
        assert!(s.selection.is_empty());
        assert_eq!(s.steric_center(), Some(pd));
        assert!(Arc::ptr_eq(&volume, &s.buried_volume_result().unwrap()));
        assert_eq!(s.effective_sterimol_pair(), Some((pd, 2)));
        act(&mut s, Action::UnpinBuriedCenter);
        assert_eq!(s.steric_center(), Some(0));
        assert!(s.undo_stack.is_empty());
    }

    #[test]
    fn buried_selection_from_smart_ligand_keeps_the_entire_ligand() {
        use crate::app::studio3d::{FragmentKind, structure::SmartSelectKind};
        let mut m = Structure::empty();
        let ru = m.add_atom("Ru", [0.; 3], None);
        m.attach_fragment_with_site(Some(ru), [0., 0., 1.], FragmentKind::PMe3, None);
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.selection = vec![2];
        act(&mut s, Action::SmartSelect(SmartSelectKind::Ligand));
        assert_eq!(s.selection.len(), 13);
        let selection = s.selection.clone();
        act(&mut s, Action::UseBuriedSelection);
        assert_eq!(s.steric_center(), Some(ru));
        let set = s.active_contributors().unwrap();
        assert_eq!(set.count, 13);
        assert!(selection.iter().all(|&i| set.includes(i)));
        assert_eq!(s.selection, selection);
        assert!(s.solid_angle_result().is_ok());
        assert!(s.tolman_cone().unwrap().is_ok());
        assert!(s.undo_stack.is_empty());
    }

    #[test]
    fn buried_selection_requires_a_pin_for_a_bridging_ligand() {
        let mut m = Structure::empty();
        let a = m.add_atom("Pd", [-2., 0., 0.], None);
        let b = m.add_atom("Pd", [2., 0., 0.], None);
        let o = m.add_atom("O", [0., 0., 0.], Some(a));
        m.toggle_or_set_bond(o, b, 1);
        let h = m.add_atom("H", [0., 1., 0.], Some(o));
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.selection = vec![o, h];
        act(&mut s, Action::UseBuriedSelection);
        assert!(s.active_contributors().is_none());
        assert!(s.status.contains("Pin"), "{}", s.status);
        act(&mut s, Action::SetBuriedCenterAtom(b));
        act(&mut s, Action::UseBuriedSelection);
        assert_eq!(s.steric_center(), Some(b));
        assert_eq!(s.active_contributors().unwrap().count, 2);
    }

    #[test]
    fn selection_center_respects_explicit_choices_and_avoids_unbonded_guesses() {
        let mut m = Structure::empty();
        let a = m.add_atom("Pd", [0.; 3], None);
        let b = m.add_atom("Pt", [8., 0., 0.], None);
        let x = m.add_atom("Cl", [3., 0., 0.], None);
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.selection = vec![x];
        assert!(s.buried_selection_center().is_err());
        s.selection = vec![x, b];
        assert_eq!(s.buried_selection_center(), Ok(b));
        s.selection.push(a);
        assert!(s.buried_selection_center().is_err());
        s.selection = vec![b, x, a];
        assert_eq!(s.buried_selection_center(), Ok(b));
        act(&mut s, Action::SetBuriedCenterAtom(x));
        assert_eq!(s.buried_selection_center(), Ok(x));
        act(&mut s, Action::LoadPreset(Preset::Ethanol));
        s.selection = vec![2, 0, 1];
        act(&mut s, Action::UseBuriedSelection);
        assert_eq!(s.steric_center(), Some(2));
        assert_eq!(s.active_contributors().unwrap().count, 2);
    }

    #[test]
    fn buried_picks_follow_a_substituted_site_through_undo_and_redo() {
        let mut m = Structure::empty();
        let pd = m.add_atom("Pd", [0.; 3], None);
        let x = m.add_atom("Cl", [2.3, 0., 0.], Some(pd));
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        act(&mut s, Action::SetBuriedCenterAtom(pd));
        s.selection = vec![pd, x];
        act(&mut s, Action::SetSterimolFromSelection);
        act(&mut s, Action::UseBuriedSelection);
        s.selection = vec![x];
        for (action, element) in [
            (Action::SubstituteSelected("Br".into()), "Br"),
            (Action::Undo, "Cl"),
            (Action::Redo, "Br"),
        ] {
            act(&mut s, action);
            assert_eq!(s.structure.atoms[x].element, element);
            assert_eq!(s.buried_center_atom, Some(pd));
            assert_eq!(s.effective_sterimol_pair(), Some((pd, x)));
            assert!(s.active_contributors().unwrap().includes(x));
        }
    }

    #[test]
    fn appending_hydrogens_keeps_exact_site_picks_and_removing_sites_invalidates_them() {
        let mut m = Structure::empty();
        let pd = m.add_atom("Pd", [0.; 3], None);
        let carbon = m.add_atom("C", [2.1, 0., 0.], Some(pd));
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.selection = vec![carbon];
        act(&mut s, Action::UseBuriedSelection);
        assert_eq!(s.steric_center(), Some(pd));
        let before = s.active_contributors().unwrap().clone();
        act(&mut s, Action::AddHydrogens);
        assert_eq!(s.structure.atoms.len(), 5);
        let after = s.active_contributors().unwrap().clone();
        assert_eq!(&*after.picked, &[false, true, false, false, false]);
        assert_eq!(after.count, 1);
        assert!(s.status.contains("not picked"));
        act(&mut s, Action::Undo);
        assert_eq!(s.active_contributors(), Some(&before));
        act(&mut s, Action::Redo);
        assert_eq!(s.active_contributors(), Some(&after));
        s.selection = vec![carbon];
        act(&mut s, Action::SubstituteSelected("O".into()));
        assert!(s.structure.atoms.len() < 5);
        assert!(s.buried_contributors.is_none());
        assert!(s.status.contains("pins and picks reset"));
        act(&mut s, Action::Undo);
        assert_eq!(s.active_contributors(), Some(&after));
        act(&mut s, Action::Undo);
        act(&mut s, Action::ExcludeBuriedPicks(true));
        act(&mut s, Action::AddHydrogens);
        let excluded = s.active_contributors().unwrap();
        assert!(!excluded.includes(carbon));
        assert!((2..5).all(|h| excluded.includes(h)));
    }

    #[test]
    fn buried_manual_selection_follows_sites_across_real_edits_only() {
        let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        act(&mut s, Action::SetBuriedCenterAtom(0));
        s.selection = vec![0, 1, 2];
        act(&mut s, Action::UseBuriedSelection);
        let chosen = s.buried_volume_result().unwrap();
        assert_eq!(chosen.ligands.len(), 2);
        act(&mut s, Action::SelectAtomFromList(2));
        assert!(Arc::ptr_eq(&chosen, &s.buried_volume_result().unwrap()));
        act(&mut s, Action::NudgeSelected([0.15, 0., 0.]));
        assert_eq!(s.buried_contributors.as_ref().unwrap().count, 2);
        act(&mut s, Action::Undo);
        assert_eq!(chosen, s.buried_volume_result().unwrap());
        act(&mut s, Action::DeleteSelected);
        assert!(s.buried_contributors.is_none());
        act(&mut s, Action::Undo);
        assert_eq!(chosen, s.buried_volume_result().unwrap());
        act(&mut s, Action::LoadPreset(Preset::Ethanol));
        assert!(s.buried_contributors.is_none());
        act(&mut s, Action::Undo);
        assert_eq!(chosen, s.buried_volume_result().unwrap());
        act(&mut s, Action::Redo);
        assert!(s.buried_contributors.is_none());
    }

    #[test]
    fn buried_smart_pick_stops_at_nonmetal_center_and_filters_periodic_images() {
        let mut m = Structure::empty();
        m.add_atom("C", [0.5, 5., 5.], None);
        m.add_atom("N", [9.0, 5., 5.], Some(0));
        m.add_atom("H", [8.2, 5., 5.], Some(1));
        m.add_atom("O", [1.8, 5., 5.], Some(0));
        m.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut s, Action::SelectAtomFromList(2));
        let result = s.buried_volume_result().unwrap();
        assert_eq!(result.ligands.len(), 2);
        assert!(result.ligands.iter().all(|(xyz, _)| xyz[0] < 0.));
        act(&mut s, Action::ExcludeBuriedPicks(true));
        let other = s.buried_volume_result().unwrap();
        assert_eq!(other.ligands.len(), 1);
        assert!(other.ligands[0].0[0] > 0.);
        act(&mut s, Action::SelectPage(InspectorPage::Build));
        assert!(s.buried_pick.is_none());
        assert!(
            view::viewport(&s, Default::default(), Default::default())
                .buried_contributors
                .is_none()
        );
        act(&mut s, Action::ResetBuriedPicks);
        assert_eq!(s.buried_volume_result().unwrap().ligands.len(), 3);
    }
}

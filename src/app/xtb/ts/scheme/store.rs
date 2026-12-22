//! Store finished calculations from a reaction scheme.
use crate::app::App;

impl App {
    pub(in crate::app) fn xtb_finish_pending_scheme(&mut self) {
        if !self.tab.drawing_edit_active()
            && !self.tab.busy
            && let Some(refresh) = self
                .tab
                .xtb
                .scheme
                .as_mut()
                .and_then(|s| s.pending_save.take())
            && self.xtb_scheme_current()
        {
            self.xtb_store_scheme(refresh);
        }
    }

    pub(super) fn xtb_store_scheme(&mut self, refresh: bool) {
        let editing = self.tab.drawing_edit_active() || self.tab.busy;
        let Some(state) = &mut self.tab.xtb.scheme else {
            return;
        };
        if editing {
            state.pending_save = Some(refresh);
            return;
        }
        let before = self.tab.doc.clone();
        // Saved instances keep their own drawing atoms. An authored 2→2
        // saddle is stored on both reactants with its separated endpoints.
        let errors = reshiki::reaction_profile::run::store_results(
            &mut self.tab.doc,
            &state.plan,
            &state.work.report,
        );
        let save_error = (!errors.is_empty()).then(|| {
            format!(
                "Could not save every result with the drawing. {}",
                errors.join(" · ")
            )
        });
        if let Some(reason) = &save_error {
            state.work.error = Some(reason.clone());
        }
        if refresh {
            self.xtb_refresh_scheme_profile(before);
        } else if self.tab.doc != before {
            let status = self.status.clone();
            self.changed(before);
            if !self.error {
                self.status = status;
            }
        }
        if let Some(reason) = save_error {
            self.status = reason;
            self.error = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::xtb::{self, run};
    use reshiki::{
        calculation_result::{attach_drawn_result as save, same_drawn_atoms as same_atoms},
        document::{Arrow, Document, Point},
        qcdata::{self, CalcResult, Frame},
        reactions::{Participant, Reaction},
        science::{self, Launch},
    };
    use std::cell::Cell;
    use std::sync::Arc;

    fn water_result() -> (Arc<Frame>, Arc<CalcResult>) {
        let frame = Arc::new(Frame {
            numbers: vec![8, 1, 1],
            positions_angstrom: xtb::tests::START.to_vec(),
            charge: 0,
            multiplicity: 1,
            isotopes: vec![],
            masses_amu: vec![],
            drawing_atoms: vec![],
        });
        let mut result = run::example_computed(-1., 1.)
            .to_calc_result(&frame, qcdata::Task::Optimize, &run::example_engine(), None)
            .unwrap();
        if let qcdata::Settings::Xtb(settings) = &mut result.settings {
            settings.convergence = Some(qcdata::Convergence::Tight);
        }
        result.status = qcdata::Status::Converged;
        (frame, Arc::new(result))
    }

    fn app_with(
        doc: Document,
        plan: super::super::plan::Plan,
        work: super::super::run::State,
    ) -> App {
        let (mut app, _) = App::new();
        app.tab.doc = doc;
        app.tab.busy = false;
        app.tab.xtb.scheme = Some(super::super::State {
            options: vec![super::super::run::StepOptions::default(); plan.steps.len()],
            plan,
            endpoint_warning: false,
            name_requests: Vec::new(),
            refresh_names: false,
            level: crate::app::xtb::level::Level::gas(qcdata::XtbMethod::Gfn2Xtb),
            mlip: None,
            sheet: false,
            original: None,
            reviews: None,
            work,
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
            checked: Cell::new(None),
            pending_save: None,
        });
        app
    }

    #[test]
    fn finished_drawn_species_is_reusable_after_saving_and_added_water_stays_detached() {
        let mut doc = Document::default();
        let oxygen = doc.add_atom("O", Point::default());
        let (frame, result) = water_result();
        let launch = Launch {
            atoms: vec![Some(oxygen), None, None],
            baseline: science::baseline(&doc, &[oxygen]),
            frame: frame.clone(),
        };
        let frames = std::slice::from_ref(&frame);
        save(&mut doc, &[], Some(&launch), &result, frames).unwrap();
        assert!(doc.science.results.is_empty());
        for _ in 0..2 {
            save(&mut doc, &[oxygen], Some(&launch), &result, frames).unwrap();
        }
        assert_eq!(doc.science.results.len(), 1);
        let reopened = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert!(
            xtb::ts::energy::scheme_reusable(
                &reopened,
                &[oxygen],
                0,
                1,
                crate::app::xtb::level::Level::gas(qcdata::XtbMethod::Gfn2Xtb),
                false
            )
            .is_some()
        );
    }

    #[test]
    fn a_duplicate_owned_result_is_saved_with_its_own_drawing_atoms() {
        let mut doc = Document::default();
        let atoms: Vec<_> = [0., 240., 480.]
            .into_iter()
            .map(|x| doc.add_atom("O", Point::new(x, 0.)))
            .collect();
        let mut arrows = Vec::new();
        for index in 0..2 {
            let arrow = doc.next_id();
            doc.arrows.push(Arrow::new(
                arrow,
                Point::new(80. + index as f32 * 240., 0.),
                Point::new(160. + index as f32 * 240., 0.),
                Default::default(),
                Default::default(),
            ));
            let mut reaction = Reaction::new(arrow);
            reaction.reactants = vec![Participant {
                atoms: vec![atoms[index]],
                coefficient: 1,
            }];
            reaction.products = vec![Participant {
                atoms: vec![atoms[index + 1]],
                coefficient: 1,
            }];
            doc.reactions.push(reaction);
            arrows.push(arrow);
        }
        let plan = super::super::plan::Plan::read(&doc, &arrows).unwrap();
        assert_eq!(plan.species.len(), 1);
        let second = plan.species[0].instances[1][0];
        let (frame, result) = water_result();
        let launch = Launch {
            atoms: vec![Some(second), None, None],
            baseline: science::baseline(&doc, &[second]),
            frame: frame.clone(),
        };
        let mut work = super::super::run::State::default();
        work.report.species.push(super::super::run::SpeciesValue {
            species: 0,
            level: crate::app::xtb::level::Level::gas(qcdata::XtbMethod::Gfn2Xtb),
            frame,
            result,
            launch: Some(launch),
        });
        let mut app = app_with(doc, plan, work);
        app.xtb_store_scheme(false);
        assert_eq!(app.tab.doc.science.results.len(), 1);
        let link = &app.tab.doc.science.attachments[0];
        assert!(same_atoms(&link.atoms, &[second]));
        assert!(!link.atoms.contains(&Some(atoms[0])));
    }

    #[test]
    fn an_authored_two_to_two_saddle_is_saved_on_both_drawn_reactants() {
        // H2O + HCl → HOCl + H2: the search starts from both reactants.
        let mut doc = Document::default();
        let oxygen = doc.add_atom("O", Point::new(0., 0.));
        let chlorine = doc.add_atom("Cl", Point::new(120., 0.));
        let product = [
            doc.add_atom("O", Point::new(400., 0.)),
            doc.add_atom("Cl", Point::new(436., 0.)),
        ];
        doc.add_bond(product[0], product[1], 1, "plain");
        let hydrogen = doc.add_atom("H", Point::new(560., 0.));
        let arrow = doc.next_id();
        doc.arrows.push(Arrow::new(
            arrow,
            Point::new(200., 0.),
            Point::new(320., 0.),
            Default::default(),
            Default::default(),
        ));
        let participant = |atoms: &[u64]| Participant {
            atoms: atoms.to_vec(),
            coefficient: 1,
        };
        let mut reaction = Reaction::new(arrow);
        reaction.reactants = vec![participant(&[oxygen]), participant(&[chlorine])];
        reaction.products = vec![participant(&product), participant(&[hydrogen])];
        doc.reactions.push(reaction);
        let plan = super::super::plan::Plan::balanced_single(&doc, arrow).unwrap();
        let frame = Arc::new(Frame {
            numbers: vec![8, 17, 1],
            positions_angstrom: xtb::tests::START.to_vec(),
            charge: 0,
            multiplicity: 1,
            isotopes: vec![],
            masses_amu: vec![],
            drawing_atoms: vec![],
        });
        let result = Arc::new(
            run::example_computed(-1., 1.)
                .to_calc_result(&frame, qcdata::Task::Optimize, &run::example_engine(), None)
                .unwrap(),
        );
        let level = crate::app::xtb::level::Level::gas(qcdata::XtbMethod::Gfn2Xtb);
        let mut work = super::super::run::State::default();
        work.report.steps.push(Some(super::super::run::StepValue {
            ts: Some(result),
            frames: vec![frame.clone()],
            launch: Some(Launch {
                atoms: vec![Some(oxygen), Some(chlorine), None],
                baseline: science::baseline(&doc, &[oxygen, chlorine]),
                frame,
            }),
            ..super::super::run::StepValue::empty(arrow, level)
        }));
        let mut app = app_with(doc, plan, work);
        app.xtb_store_scheme(false);
        assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
        let link = &app.tab.doc.science.attachments[0];
        assert!(same_atoms(&link.atoms, &[oxygen, chlorine]));
    }
}

//! Sources of a molecule's 3D coordinates for the input-file dialog and
//! Undo status, including saved xTB results, Studio, imported files,
//! metal coordination and force-field generation.
use super::{conformers, model_matches, model_shows, results};
use crate::app::App;
use reshiki::models3d::{ForceField, Model3d};
use reshiki::qcdata::{CalcResult, Frame, Settings, Task};
use reshiki::science::{Attachment, Freshness, Science};
use std::collections::HashSet;

/// One geometry the input-file dialog can write.
pub(in crate::app) struct Source {
    /// The dialog's line, e.g. "xTB conformer 1 of 4 · GFN2-xTB · 26 Nov 12:46".
    pub label: String,
    /// For the file's title line, e.g. "GFN2-xTB conformer 1".
    pub short: String,
    /// `None` uses the 3D model as it is. `Some` supplies coordinates in frame order (Å).
    pub frame: Option<Frame>,
    /// Electronic state of the xTB result shown by the current 3D model.
    model_state: Option<(i32, u32)>,
}

impl Source {
    pub(in crate::app) fn saved(frame: Frame, label: String) -> Self {
        Self {
            label,
            short: String::new(),
            frame: Some(frame),
            model_state: None,
        }
    }

    pub fn electronic_state(&self) -> Option<(i32, u32)> {
        self.frame
            .as_ref()
            .map(|frame| (frame.charge, frame.multiplicity))
            .or(self.model_state)
    }
}

impl App {
    /// The model's geometry first, then other geometries from current xTB results.
    pub(in crate::app) fn xtb_geometry_sources(&self, atoms: &[u64]) -> Vec<Source> {
        let doc = &self.tab.doc;
        let science = &doc.science;
        let mut geometries = geometries(science);
        let model = doc
            .models
            .iter()
            .find(|m| atoms.iter().any(|&id| m.contains(id)))
            .map_or_else(
                || Source {
                    label: "No 3D model yet.".into(),
                    short: String::new(),
                    frame: None,
                    model_state: None,
                },
                |model| self.xtb_model_source(model),
            );
        let mut sources = vec![model];
        let mut physical_atoms: HashSet<_> = atoms.iter().copied().collect();
        for atom in &doc.atoms {
            if atom.attachment == Some(reshiki::attachments::Kind::MultiCenter) {
                physical_atoms.remove(&atom.id);
            }
        }
        let current = |link: &Attachment| {
            let mut ids = link.atoms.iter().flatten();
            ids.clone().count() == physical_atoms.len()
                && ids.all(|id| physical_atoms.contains(id))
                && link.freshness(doc) == Freshness::Current
        };
        if let Some((result, link, method)) = geometries
            .clone()
            .find(|(result, link, _)| conformers::is_search(result) && current(link))
            && let Some(path) = &result.trajectory
        {
            let count = path.steps();
            let energies = results::energies(result);
            for i in 0..count {
                if let Some(mut frame) = path.frame(i)
                    && !model_shows(doc, &link.atoms, &frame.positions_angstrom)
                {
                    let mut source = conformer(method, i, count);
                    if let Some((energy, lowest)) = energies.get(i).zip(energies.first()) {
                        let unit = self.appearance.energy_unit;
                        let delta =
                            unit.convert_kcal((energy - lowest) * conformers::KCAL_PER_HARTREE);
                        source
                            .label
                            .push_str(&format!(" · ΔE {delta:+.2} {}", unit.label()));
                    }
                    frame.drawing_atoms.clone_from(&link.atoms);
                    source.frame = Some(frame);
                    sources.push(source);
                }
            }
            // The geometry the search started from, as the model had it then.
            if let Some(start) = science.frame(&link.frame)
                && !model_shows(doc, &link.atoms, &start.positions_angstrom)
            {
                sources.push(Source {
                    label: "Start geometry before the conformer search".into(),
                    short: "start geometry before the conformer search".into(),
                    frame: Some(Frame {
                        drawing_atoms: link.atoms.clone(),
                        ..(**start).clone()
                    }),
                    model_state: None,
                });
            }
        }
        if let Some((result, link, method)) =
            geometries.find(|(result, link, _)| result.task == Task::Optimize && current(link))
            && let (Some(output), Some(input)) =
                (science.frame(&result.frame), science.frame(&link.frame))
        {
            let with_atoms = |frame: &Frame| Frame {
                drawing_atoms: link.atoms.clone(),
                ..frame.clone()
            };
            if !model_shows(doc, &link.atoms, &output.positions_angstrom) {
                sources.push(Source {
                    frame: Some(with_atoms(output)),
                    ..optimized(method)
                });
            }
            if input.positions_angstrom != output.positions_angstrom
                && !model_shows(doc, &link.atoms, &input.positions_angstrom)
            {
                sources.push(Source {
                    label: "Start geometry before xTB".into(),
                    short: "start geometry before xTB".into(),
                    frame: Some(with_atoms(input)),
                    model_state: None,
                });
            }
        }
        sources
    }

    /// Resolve only the geometry displayed by this particular model.
    pub(in crate::app) fn xtb_model_source(&self, model: &Model3d) -> Source {
        let science = &self.tab.doc.science;
        let source = geometries(science).find_map(|(result, link, method)| {
            let atom = link.atoms.iter().flatten().next()?;
            if !model.contains(*atom) {
                return None;
            }
            let shows = |xyz: &[[f64; 3]]| model_matches(model, &link.atoms, xyz);
            let (mut source, state) = if conformers::is_search(result) {
                let path = result.trajectory.as_ref()?;
                let count = path.steps();
                let step = (0..count).find(|&i| {
                    path.frame(i)
                        .is_some_and(|frame| shows(&frame.positions_angstrom))
                })?;
                (
                    conformer(method, step, count),
                    (path.charge, path.multiplicity),
                )
            } else {
                let output = science.frame(&result.frame)?;
                let source = if shows(&output.positions_angstrom) {
                    optimized(method)
                } else {
                    let input = science.frame(&link.frame)?;
                    let count = results::energies(result).len();
                    let step = (0..count.saturating_sub(1)).rev().find(|&i| {
                        results::step_positions(result, i, input, output)
                            .is_some_and(|xyz| shows(&xyz))
                    })?;
                    Source {
                        label: format!("xTB optimization step {step} · {method}"),
                        short: format!("{method} step {step}"),
                        frame: None,
                        model_state: None,
                    }
                };
                (source, (output.charge, output.multiplicity))
            };
            source.model_state = Some(state);
            if let Some(time) = results::finished_local(result) {
                source
                    .label
                    .push_str(&format!(" · {}", time.format("%-d %b %H:%M")));
            }
            Some(source)
        });
        source.unwrap_or_else(|| {
            let (label, short) = if model.studio_geometry {
                ("3D Studio geometry".into(), "3D Studio geometry".into())
            } else if model.is_file_derived() {
                ("From the file".into(), "geometry from the file".into())
            } else if model.coordination_guess {
                (
                    "From the drawn metal coordination".into(),
                    "drawn metal coordination".into(),
                )
            } else {
                let ff = match model.force_field {
                    ForceField::Mmff94 => "MMFF94",
                    ForceField::Mmff94s => "MMFF94s",
                    ForceField::Uff => "UFF",
                };
                (
                    format!("Force-field model ({ff})"),
                    format!("{ff} force-field model"),
                )
            };
            Source {
                label,
                short,
                frame: None,
                model_state: None,
            }
        })
    }
}

fn geometries(science: &Science) -> impl Iterator<Item = (&CalcResult, &Attachment, &str)> + Clone {
    science.results.iter().rev().filter_map(|stored| {
        let result = &*stored.result;
        let Settings::Xtb(settings) = &result.settings else {
            return None;
        };
        if !matches!(result.task, Task::Optimize | Task::Conformers) {
            return None;
        }
        let link = science.attachment(stored.attachment)?;
        Some((
            result,
            link,
            method_label(result).unwrap_or_else(|| settings.method.label()),
        ))
    })
}

fn method_label(result: &CalcResult) -> Option<&str> {
    let method = results::method_without_optimizer(result.provenance.method.as_deref()?);
    // A search records its recipe. Name the method that relaxed the kept geometries.
    if conformers::is_search(result) {
        if let Some((_, rerank)) = method.rsplit_once(" · ")
            && let Some(method) = rerank.strip_suffix(" re-rank")
        {
            return Some(method);
        }
        if let Some((minimizer, _)) = method.split_once(" ETKDG ") {
            return Some(minimizer);
        }
    }
    Some(method)
}

fn conformer(method: &str, step: usize, count: usize) -> Source {
    let k = step + 1;
    Source {
        label: format!("xTB conformer {k} of {count} · {method}"),
        short: format!("{method} conformer {k}"),
        frame: None,
        model_state: None,
    }
}

fn optimized(method: &str) -> Source {
    Source {
        label: format!("xTB optimized geometry · {method}"),
        short: format!("{method} optimized geometry"),
        frame: None,
        model_state: None,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::tests::{MOVED, START, event, optimized, water};
    use super::*;
    use crate::app::xtb::CalcTask;

    #[test]
    fn studio_xyz_transfer_and_optimization_track_the_displayed_source_through_undo() {
        use super::super::{Action as XtbAction, tests::send};
        use crate::app::{
            Message,
            studio3d::{Action, prepare_import},
        };

        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::ImportedFile(
            app.tab.id,
            prepare_import(
                "water.xyz".into(),
                "3\nwater\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n",
            )
            .map(Some),
        ));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.models[0].frame_positions().len(), 3);
        let source = |app: &App| app.xtb_model_source(&app.tab.doc.models[0]).short;
        assert_eq!(source(&app), "3D Studio geometry");

        app.xtb.settings.task = CalcTask::Optimize;
        send(&mut app, XtbAction::Run);
        assert!(app.xtb_running(), "{}", app.status);
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(source(&app), "GFN2-xTB optimized geometry");
        let _ = app.update(Message::Undo);
        assert_eq!(source(&app), "3D Studio geometry");
        let _ = app.update(Message::Redo);
        assert_eq!(source(&app), "GFN2-xTB optimized geometry");
    }

    #[test]
    fn an_optimization_names_the_model_and_offers_its_start() {
        let (mut app, oxygen) = water(CalcTask::Optimize);
        let sources = app.xtb_geometry_sources(&[oxygen]);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].label, "Force-field model (MMFF94s)");

        event(&mut app, optimized(&START, &MOVED));
        let sources = app.xtb_geometry_sources(&[oxygen]);
        assert_eq!(sources.len(), 2);
        assert!(
            sources[0]
                .label
                .starts_with("xTB optimized geometry · GFN2-xTB · ")
        );
        assert_eq!(sources[0].short, "GFN2-xTB optimized geometry");
        assert!(sources[0].frame.is_none());
        assert_eq!(sources[1].label, "Start geometry before xTB");
        assert_eq!(sources[1].short, "start geometry before xTB");
        let start = sources[1].frame.as_ref().unwrap();
        assert_eq!(
            start.positions_angstrom,
            START.map(|xyz| xyz.map(|x| f64::from(x as f32)))
        );
        assert_eq!(start.numbers, [8, 1, 1]);
        assert_eq!(start.drawing_atoms, [Some(oxygen), None, None]);

        app.tab.doc.atoms[0].charge = -1;
        let stale = app.xtb_geometry_sources(&[oxygen]);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].label, sources[0].label);
    }

    #[test]
    fn a_search_names_the_applied_conformer_and_offers_other_ranks() {
        let (mut app, oxygen) = App::xtb_searched_water();
        let sources = app.xtb_geometry_sources(&[oxygen]);
        assert_eq!(sources.len(), 4);
        assert!(
            sources[0]
                .label
                .starts_with("xTB conformer 1 of 3 · GFN2-xTB · ")
        );
        assert!(sources[0].frame.is_none());
        assert_eq!(
            sources[1].label,
            "xTB conformer 2 of 3 · GFN2-xTB · ΔE +0.63 kcal/mol"
        );
        assert_eq!(sources[1].short, "GFN2-xTB conformer 2");
        let second = sources[1].frame.as_ref().unwrap();
        assert_eq!(second.numbers, [8, 1, 1]);
        assert_eq!(second.drawing_atoms, [Some(oxygen), None, None]);
        let start = sources.last().unwrap();
        assert_eq!(start.label, "Start geometry before the conformer search");
        let start = start.frame.as_ref().unwrap();
        assert_eq!(
            start.positions_angstrom,
            START.map(|xyz| xyz.map(|x| f64::from(x as f32)))
        );
        assert_eq!(start.drawing_atoms, [Some(oxygen), None, None]);
        for (unit, delta) in [
            (crate::appearance::EnergyUnit::KjPerMol, "+2.63 kJ/mol"),
            (crate::appearance::EnergyUnit::Ev, "+0.03 eV"),
        ] {
            app.appearance.energy_unit = unit;
            let sources = app.xtb_geometry_sources(&[oxygen]);
            assert_eq!(
                sources[1].label,
                format!("xTB conformer 2 of 3 · GFN2-xTB · ΔE {delta}")
            );
        }
    }
}

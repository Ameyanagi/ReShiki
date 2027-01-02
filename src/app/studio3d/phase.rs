//! Read-only study of a single search report. Individual structures open in editable tabs.
mod chart;
mod comparison;
use comparison::{Comparison, Scores};
pub mod data;

use super::compute::{MlipModel, SavedComputeMethod};
use super::structure::{Lattice, Structure, atom};
use super::view::semibold;
use super::{App, Message, Studio};
use crate::app::workspace::{control, muted_text, panel};
use crate::appearance::{self, primary};
use data::{CompositionPoint, Diagram, Phase};
use iced::widget::{
    Space, canvas, checkbox, column, combo_box, container, responsive, row, scrollable, text,
};
use iced::{Alignment, Element, Length, Task, Theme};
use reshiki::accessibility::button;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum Action {
    Load,
    Loaded(Result<Option<Arc<Comparison>>, String>),
    Choose(Hull),
    Select(usize),
    Inspect(usize, usize),
    Find(String),
    Ties(bool),
    Guides(bool),
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hull {
    Sampled,
    Primary,
    Secondary,
}

pub(super) struct Browser {
    comparison: Option<Arc<Comparison>>,
    error: Option<String>,
    hull: Hull,
    // Indices into the immutable report. Changing models retains the selected ID.
    order: Vec<Vec<usize>>,
    diagram: Arc<Diagram>,
    formulas: combo_box::State<String>,
    selected: usize,
    candidate: usize,
    ties: bool,
    guides: bool,
}

// All indices come from the same immutable diagram. Each group is nonempty,
// order contains permutations of its candidates, and Studio dispatch checks
// the owning tab before applying an event from the plot or inspector.
#[allow(clippy::indexing_slicing)]
impl Browser {
    fn new(diagram: Arc<Diagram>) -> Self {
        let mut formulas: Vec<_> = diagram.points.iter().map(|p| p.formula.clone()).collect();
        formulas.sort();
        // Start on a low-gap ternary, preferring the center for equal gaps.
        let selected = diagram
            .points
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| {
                let dimensions = p.fractions.iter().filter(|&&x| x > 0.).count();
                let radius = p
                    .fractions
                    .iter()
                    .map(|x| (x - 1. / 3.).powi(2))
                    .sum::<f64>();
                (
                    3 - dimensions,
                    (p.candidates[0].gap.unwrap_or(0.) * 100.) as u64,
                    (radius * 1e6) as u64,
                )
            })
            .map_or(0, |(index, _)| index);
        let order = diagram
            .points
            .iter()
            .map(|p| (0..p.candidates.len()).collect())
            .collect();
        Self {
            order,
            comparison: None,
            error: None,
            hull: Hull::Sampled,
            diagram,
            formulas: combo_box::State::new(formulas),
            selected,
            candidate: 0,
            ties: true,
            guides: true,
        }
    }

    fn scores(&self) -> Option<&Scores> {
        let comparison = self.comparison.as_ref()?;
        match self.hull {
            Hull::Sampled => None,
            Hull::Primary => Some(&comparison.primary),
            Hull::Secondary => comparison.secondary.as_ref(),
        }
    }
    fn model(&self) -> &str {
        self.scores().map_or(&self.diagram.model, |m| &m.model)
    }
    fn energy(&self, s: &Phase) -> f64 {
        self.scores()
            .map_or(s.energy, |scores| scores.score(s).energy)
    }
    fn gap(&self, s: &Phase) -> Option<f64> {
        self.scores()
            .map_or(s.gap, |scores| Some(scores.score(s).gap))
    }
    fn best(&self, i: usize) -> &Phase {
        &self.diagram.points[i].candidates[self.order[i][0]]
    }
    fn choose(&mut self, hull: Hull) {
        self.hull = hull;
        self.order = self
            .diagram
            .points
            .iter()
            .map(|p| {
                let mut indices: Vec<_> = (0..p.candidates.len()).collect();
                indices.sort_by(|&i, &j| {
                    self.energy(&p.candidates[i])
                        .total_cmp(&self.energy(&p.candidates[j]))
                });
                indices
            })
            .collect();
    }

    fn at(&self, index: usize) -> &CompositionPoint {
        &self.diagram.points[index]
    }

    fn point(&self) -> &CompositionPoint {
        self.at(self.selected)
    }

    fn current(&self) -> &Phase {
        &self.point().candidates[self.candidate]
    }

    fn ranked(&self) -> impl Iterator<Item = (usize, &Phase)> {
        self.order[self.selected]
            .iter()
            .map(|&i| (i, &self.point().candidates[i]))
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.candidate = self.order[index][0];
    }

    fn display_formula(&self, units: usize) -> String {
        let mut formula = String::new();
        for (symbol, count) in self.diagram.elements.iter().zip(self.point().counts) {
            if count > 0 {
                formula.push_str(symbol);
                if count * units > 1 {
                    formula.push_str(&super::structure::to_subscript(count * units));
                }
            }
        }
        formula
    }

    fn structure(&self) -> Structure {
        let p = self.point();
        let s = self.current();
        let mut crystal = Structure::empty();
        crystal.name = format!("{} · #{}", p.formula, s.id);
        // Keep the diagram's element order, counting all sites in this cell.
        let units = s.species.len() / p.counts.iter().sum::<usize>();
        crystal.display_formula = Some(self.display_formula(units));
        crystal.cell = Some(Lattice { vectors: s.cell });
        // Studio retires this display label after a geometry edit. Keep the reported
        // cell and sites verbatim, without expanding or projecting symmetry.
        crystal.space_group = s
            .reported_group
            .as_ref()
            .map(|(symbol, _)| format!("Reported {symbol}"));
        crystal.atoms = s
            .species
            .iter()
            .zip(&s.positions)
            .map(|(symbol, &xyz)| atom(symbol, xyz))
            .collect();
        crystal.notes.push(format!(
            "{} · {:.6} eV/atom · {}",
            self.model(),
            self.energy(s),
            gap_label(self.gap(s), self.hull)
        ));
        crystal.detect_bonds();
        crystal
    }
}

impl App {
    pub(in crate::app) fn open_phase_diagram(&mut self, diagram: Arc<Diagram>) {
        let mut structure = Structure::empty();
        structure.name = format!("{} · {}", diagram.elements.join("–"), diagram.model);
        let mut studio = Studio::new(None, structure, None, None, [1; 3]);
        studio.phase = Some(Browser::new(diagram));
        self.add_imported_studio(studio);
    }

    pub(super) fn phase_action(&mut self, action: Action) -> Task<Message> {
        let Some(Studio {
            phase: Some(browser),
            image_owner,
            ..
        }) = self.tab.studio3d.as_deref_mut()
        else {
            return Task::none();
        };
        match action {
            Action::Load => {
                let diagram = Arc::clone(&browser.diagram);
                let tab_id = self.tab.id;
                let owner = *image_owner;
                return Task::perform(
                    async move {
                        let mut files = crate::app::files::pick(
                            "Open stability comparison from the same search",
                            Some(("Stability report", &["json"])),
                            false,
                            |_| reshiki::qcread::MAX_FILE_BYTES as u64,
                        )
                        .await?;
                        let Some(file) = files.pop() else {
                            return Ok(None);
                        };
                        let value = reshiki::task::spawn_blocking(move || {
                            comparison::parse(&diagram, &file.contents)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                        Ok(Some(Arc::new(value)))
                    },
                    move |res| {
                        Message::Tab(
                            tab_id,
                            Box::new(Message::Studio3d(super::Action::Phase(
                                owner,
                                Action::Loaded(res),
                            ))),
                        )
                    },
                );
            }
            Action::Loaded(Ok(None)) => {}
            Action::Loaded(Err(e)) => browser.error = Some(e),
            Action::Loaded(Ok(Some(data))) => {
                browser.comparison = Some(data);
                browser.error = None;
                browser.choose(Hull::Primary);
            }
            Action::Choose(hull) => browser.choose(hull),
            Action::Inspect(point, index) => {
                browser.select(point);
                browser.candidate = index;
            }
            Action::Ties(on) => browser.ties = on,
            Action::Guides(on) => browser.guides = on,
            Action::Select(index) => browser.select(index),
            Action::Find(formula) => {
                if let Some(index) = browser
                    .diagram
                    .points
                    .iter()
                    .position(|p| p.formula == formula)
                {
                    browser.select(index);
                }
            }
            Action::Open => {
                let structure = browser.structure();
                let repeat = if structure.atoms.len() <= 24 {
                    [2; 3]
                } else {
                    [1; 3]
                };
                let mut studio = Studio::new(None, structure, None, None, repeat);
                // A comparison can score a candidate with a different potential.
                // Only select built-in crystal engines. The CLI's MACE identifier
                // denotes native Metal here, not a saved external worker.
                let engine = match browser.model() {
                    "pet-oam-l" => Some(MlipModel::PetOamL),
                    "mace-mp-0b3" | "mace-mp-0b3-metal" => Some(MlipModel::MaceMetal),
                    "orb-v3-conservative-20-omat" => Some(MlipModel::OrbV3Omat),
                    _ => None,
                };
                if let Some(model) = engine {
                    studio
                        .compute
                        .apply_saved_method(SavedComputeMethod::Mlip(model), true);
                }
                studio.saved_state_id = 0;
                self.add_imported_studio(studio);
            }
        }
        Task::none()
    }
}

fn gap_label(gap: Option<f64>, hull: Hull) -> String {
    match gap {
        None => "Hull unavailable".into(),
        Some(x) if x <= 1e-7 => if hull == Hull::Sampled {
            "On sampled hull"
        } else {
            "On combined hull"
        }
        .into(),
        Some(x) if x < 0.05 => "<0.1 meV/atom above hull".into(),
        Some(x) => format!("{x:.1} meV/atom above hull"),
    }
}

pub(super) fn view(browser: &Browser) -> Element<'_, Action> {
    responsive(move |size| {
        let d = &browser.diagram;
        let model=browser.model();
        let scope=if browser.hull==Hull::Sampled {"Sampled hull"}else{"Combined hull"};
        let summary = format!("{}   ·   {scope}   ·   {model}", d.coverage);
        let header = row![
            column![
                text(format!("{}   /   Ternary phase diagram", d.elements.join("–"))).font(semibold()).size(17),
                text(summary).size(12).style(muted_text)
            ].spacing(3),
            Space::new().width(Length::Fill),
            button("phase-reference", "Load a stability comparison",text("Compare…").size(12)).style(appearance::secondary).padding([7,10]).on_press(Action::Load),
            (size.width>940.).then(||text("Find formula").size(12).style(muted_text)),
            combo_box(&browser.formulas, "Find formula…", Some(&browser.point().formula), Action::Find)
                .input_style(appearance::input_style)
                .menu_style(appearance::dropdown_menu)
                .width(140).size(13).padding(7)
        ].spacing(10).align_y(Alignment::Center);
        let mut controls = row![].spacing(15).align_y(Alignment::Center);
        if let Some(comparison)=&browser.comparison {
            let choice=|hull,label:String|button(format!("phase-hull-{hull:?}"), label.clone(), text(label).size(12))
                .padding([5,8]).checked(hull==browser.hull).style(control(hull==browser.hull)).on_press(Action::Choose(hull));
            controls=controls.push(choice(Hull::Sampled,"Sampled".into()))
                .push(choice(Hull::Primary,comparison.primary.model.clone()));
            if let Some(cross)=&comparison.secondary {
                controls=controls.push(choice(Hull::Secondary,cross.model.clone()));
            }
        }
        if browser.hull==Hull::Sampled && !d.ties.is_empty() {
            controls = controls.push(checkbox(browser.ties).label("Tie lines").size(14).text_size(12).on_toggle(Action::Ties));
        }
        if browser.comparison.is_none() || size.width>1050. { controls = controls.push(checkbox(browser.guides).label("Composition guides").size(14).text_size(12).on_toggle(Action::Guides)); }
        let chart = column![
            controls,
            canvas(chart::Plot(browser)).width(Length::Fill).height(Length::Fill),
            chart::legend(browser, size.width < 850.),
            text("Each marker shows the lowest energy at that composition. Percentages increase toward each corner.")
                .size(12).style(muted_text).center()
        ].align_x(Alignment::Center).spacing(10).padding([15,12]).width(Length::Fill).height(Length::Fill);
        let chart = container(chart).style(|t:&Theme| container::Style {background:Some(appearance::panel_colors(t).card.into()),..Default::default()});
        let detail = container(scrollable(inspector(browser)).width(Length::Fill).height(Length::Fill)).style(panel);
        let body: Element<'_,Action> = if size.width < 680. {
            column![chart.height(Length::FillPortion(3)), detail.height(Length::FillPortion(2))].into()
        } else {
            row![chart.width(Length::Fill), detail.width((size.width*0.3).clamp(272.,355.))].into()
        };
        column![container(header).style(panel).padding([12,20]).width(Length::Fill),
             browser.error.as_ref().map(|e|container(text(e).size(12).style(crate::app::workspace::error_text)).padding([6,16])),body].into()
    }).into()
}

fn inspector(b: &Browser) -> Element<'_, Action> {
    let p = b.point();
    let s = b.current();
    let composition = b
        .diagram
        .elements
        .iter()
        .zip(p.fractions)
        .map(|(el, x)| format!("{el} {:.1}%", x * 100.))
        .collect::<Vec<_>>()
        .join("   ");
    let mut items = column![
        text(b.display_formula(1)).font(semibold()).size(24),
        text(composition).size(13),
        text(gap_label(b.gap(s), b.hull)).size(15).font(semibold()),
        text(format!(
            "Selected #{}   ·   {} atoms in cell",
            s.id,
            s.species.len()
        ))
        .size(12)
        .style(muted_text),
        button(
            "phase-open",
            "Open selected structure in 3D",
            text("Open in 3D").size(13).width(Length::Fill).center()
        )
        .style(primary)
        .padding(8)
        .width(Length::Fill)
        .on_press(Action::Open),
    ]
    .width(Length::Fill)
    .spacing(10);
    let property = |title: &'static str, value: String| {
        row![
            text(title).size(12).style(muted_text).width(Length::Fill),
            text(value).size(12)
        ]
        .spacing(6)
    };
    if s.id != b.best(b.selected).id {
        let best = b.best(b.selected);
        items = items.push(
            text(format!(
                "Chart marker · #{} · {}",
                best.id,
                gap_label(b.gap(best), b.hull)
            ))
            .size(12)
            .style(muted_text),
        );
    }
    if let Some((symbol, number)) = &s.reported_group {
        let group = number.map_or_else(|| symbol.clone(), |n| format!("{symbol} (#{n})"));
        items = items.push(property("Reported space group", group));
    }
    items = items.push(property("Energy", format!("{:.5} eV/atom", b.energy(s))));
    if let Some(scores) = b.scores() {
        let score = scores.score(s);
        if let Some(c) = &b.comparison
            && let Some(secondary) = &c.secondary
        {
            items = items.push(
                text("Against fixed phases · same coordinates")
                    .size(12)
                    .font(semibold()),
            );
            for model in [&c.primary, secondary] {
                items = items.push(
                    row![
                        text(&model.model)
                            .size(12)
                            .width(Length::Fill)
                            .style(muted_text),
                        text(format!("{:+.2} meV/atom", model.score(s).vs_fixed)).size(12)
                    ]
                    .spacing(6),
                );
            }
            if b.hull == Hull::Secondary {
                items = items.push(
                    text("Single point without further relaxation")
                        .size(12)
                        .style(muted_text),
                );
            }
        } else {
            items = items.push(property(
                "vs. fixed phases",
                format!("{:+.2} meV/atom", score.vs_fixed),
            ));
        }
        if score.lowering > 50. {
            items=items.push(text(format!("Search phases lower the reference hull by {:.1} meV/atom here. Check the competing structures.",score.lowering)).size(12).style(muted_text));
        }
        if score.gap > 1e-7 {
            items = items
                .push(text("Competing phases").font(semibold()).size(14))
                .push(
                    text("Share of atoms in each phase")
                        .size(11.5)
                        .style(muted_text),
                );
            for (k, component) in score.mixture.iter().enumerate() {
                let share = format!("{:.1}%", component.fraction * 100.);
                if component.reference {
                    items = items.push(row![
                        text(format!("{}  ·  {}", component.formula, component.id))
                            .size(12)
                            .width(Length::Fill),
                        text(share).size(12)
                    ]);
                } else if let Some((point, index)) =
                    b.diagram.points.iter().enumerate().find_map(|(i, p)| {
                        p.candidates
                            .iter()
                            .position(|c| c.id == component.id)
                            .map(|j| (i, j))
                    })
                {
                    let label = format!("{}  ·  #{}", b.at(point).formula, component.id);
                    items = items.push(
                        button(
                            format!("phase-compared-{k}"),
                            format!("Inspect {label} {share}"),
                            row![
                                text(label).size(12).width(Length::Fill),
                                text(share).size(12)
                            ],
                        )
                        .style(appearance::secondary)
                        .padding([5, 9])
                        .width(Length::Fill)
                        .on_press(Action::Inspect(point, index)),
                    );
                }
            }
        }
    } else if let Some(formation) = s.formation {
        items = items.push(property("Formation", format!("{formation:+.4} eV/atom")));
    }
    if b.hull == Hull::Sampled && s.gap.is_some_and(|x| x > 1e-7) && !p.mixture.is_empty() {
        items = items
            .push(text("Competing phases").font(semibold()).size(14))
            .push(
                text("One lowest-energy mixture by atom fraction")
                    .size(11.5)
                    .style(muted_text),
            );
        for &(index, fraction) in &p.mixture {
            let other = b.at(index);
            let label = format!("{}  ·  #{}", other.formula, b.best(index).id);
            let share = format!("{:.1}%", fraction * 100.);
            items = items.push(
                button(
                    format!("phase-competitor-{index}"),
                    format!("Inspect {label}, {share}"),
                    row![
                        text(label).size(12).width(Length::Fill),
                        text(share).size(12)
                    ],
                )
                .padding([5, 9])
                .width(Length::Fill)
                .style(appearance::secondary)
                .on_press(Action::Select(index)),
            );
        }
    }
    items = items
        .push(Space::new().height(3))
        .push(
            text(format!(
                "Structures at {} ({})",
                b.display_formula(1),
                p.candidates.len()
            ))
            .font(semibold())
            .size(14),
        )
        .push(
            text("Relative to the lowest at this composition")
                .size(11.5)
                .style(muted_text),
        );
    for (rank, (i, other)) in b.ranked().enumerate() {
        let delta = (b.energy(other) - b.energy(b.best(b.selected))) * 1000.;
        let gap = if rank == 0 {
            "Lowest".to_string()
        } else {
            format!("+{delta:.2} meV/atom")
        };
        let active = b.candidate == i;
        items = items.push(
            button(
                format!("phase-candidate-{i}"),
                format!("Candidate {}, {gap}", other.id),
                row![
                    text(format!("#{}", other.id)).size(12).width(Length::Fill),
                    text(gap).size(12)
                ]
                .align_y(Alignment::Center)
                .spacing(4),
            )
            .checked(active)
            .style(control(active))
            .padding([7, 9])
            .width(Length::Fill)
            .on_press(Action::Inspect(b.selected, i)),
        );
    }
    if let Some(c) = &b.comparison
        && b.hull != Hull::Sampled
    {
        items=items.push(text(format!("Combined with fixed structures from {} ({}). Tie lines are hidden because the report omits reference geometries.",c.source,c.database_version)).size(12).style(muted_text));
    } else if s.gap.is_some()
        && !b
            .diagram
            .warnings
            .iter()
            .any(|w| w.contains("Missing competitors can change"))
    {
        items = items.push(text("This hull uses only the structures in this file. Missing competitors can change the ranking.").size(12).style(muted_text));
    }
    for warning in &b.diagram.warnings {
        items = items.push(text(warning).size(12).style(muted_text));
    }
    items.padding(18).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::persistence::{StudioImport, prepare_import};
    use serde_json::json;

    #[test]
    fn import_and_open_same_formula_preserves_periodic_geometry() {
        let candidate = |id: u32, energy: f64, offset: f64| {
            json!({
                "species":["Au","Pd","O","O"],"id":id,"energy_ev_per_atom":energy,
                "cell_ang":[[5,0,0],[0,5,0],[1,0,6]],
                "positions_ang":[[0,0,0],[1,1,1],[1,3,2],[3,offset,3]],
            })
        };
        let mut input = json!({"model":"pet-oam-l","elements":["Au","Pd","O"],"variable_composition":true,
            "atom_counts":[[1,1,2],[2,2,4],[1,0,0]],
            "candidates":[candidate(14,-2.,2.),candidate(9,-2.5,4.)]});
        input["candidates"][0]["space_group_symbol"] = json!("C2");
        input["candidates"][1]["space_group_symbol"] = json!("Cmmm");
        input["candidates"][1]["space_group_number"] = json!(65);
        let StudioImport::Phase(d) =
            prepare_import("result.json".into(), input.to_string().into_bytes()).unwrap()
        else {
            panic!("expected a study")
        };
        assert_eq!(
            d.coverage,
            "1 of 2 compositions   ·   2 structures   ·   up to 8 atoms/cell"
        );
        let mut app = App::new().0;
        app.open_phase_diagram(Arc::clone(&d));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(!studio.is_blank());
        let owner = studio.image_owner;
        let _ = app.studio3d_action(super::super::Action::Phase(
            owner + 1,
            Action::Inspect(0, 1),
        ));
        assert_eq!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .phase
                .as_ref()
                .unwrap()
                .candidate,
            0
        );
        let _ = app.studio3d_action(super::super::Action::Phase(owner, Action::Inspect(0, 1)));
        assert_eq!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .phase
                .as_ref()
                .unwrap()
                .candidate,
            1
        );
        let _ = app.studio3d_action(super::super::Action::Phase(owner, Action::Open));
        let opened = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(opened.structure.name, "AuPdO2 · #14");
        assert_eq!(
            opened.compute.saved_method(),
            SavedComputeMethod::Mlip(MlipModel::PetOamL)
        );
        let mut b = Browser::new(d);
        assert_eq!(b.point().formula, "AuPdO2");
        assert_eq!(b.structure().formula_unicode(), "AuPdO₂");
        assert_eq!(b.display_formula(2), "Au₂Pd₂O₄");
        assert_eq!(b.point().candidates[0].id, "9");
        assert_eq!(b.current().reported_group, Some(("Cmmm".into(), Some(65))));
        assert_eq!(b.structure().space_group.as_deref(), Some("Reported Cmmm"));
        assert!(b.point().mixture.is_empty());
        b.candidate = 1;
        let s = b.structure();
        assert_eq!(s.name, "AuPdO2 · #14");
        assert_eq!(s.space_group.as_deref(), Some("Reported C2"));
        assert_eq!(s.cell.unwrap().vectors[2], [1., 0., 6.]);
        assert_eq!(s.atoms[3].xyz, [3., 2., 3.]);
        let mut edited = s.clone();
        edited.atoms[3].xyz[0] += 0.1;
        edited.retire_changed_symmetry(&s);
        assert_eq!(edited.space_group.as_deref(), Some("P1 (modified)"));
        b.select(0);
        assert_eq!(b.candidate, 0);
    }

    #[tokio::test]
    #[ignore = "Opt-in Studio renders. Set RESHIKI_TERNARY_REPORT and RESHIKI_UI_QA_DIR."]
    async fn render_phase_study() {
        use crate::app::workspace::layout_snapshots::snapshot;
        use crate::appearance::Mode;
        use iced::advanced::renderer::Headless;
        let path = std::path::PathBuf::from(std::env::var_os("RESHIKI_TERNARY_REPORT").unwrap());
        let dir = std::path::PathBuf::from(std::env::var_os("RESHIKI_UI_QA_DIR").unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        let mut renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            None,
        )
        .await
        .unwrap();
        let (mut app, _) = App::new();
        let data = std::fs::read_to_string(path).unwrap();
        app.open_phase_diagram(Diagram::parse(&data).unwrap().into());
        if let Ok(formula) = std::env::var("RESHIKI_TERNARY_FORMULA") {
            let _ = app.phase_action(Action::Find(formula));
        }
        for (name, mode, w, h) in [
            ("light", Mode::Light, 1280., 820.),
            ("dark", Mode::Dark, 1320., 940.),
            ("compact", Mode::Light, 900., 640.),
        ] {
            app.appearance.mode = mode;
            snapshot(
                &mut app,
                &mut renderer,
                iced::Size::new(w, h),
                &dir.join(format!("phase-{name}.png")),
            );
        }
        if let Some(file) = std::env::var_os("RESHIKI_TERNARY_STABILITY") {
            let b = app.tab.studio3d.as_mut().unwrap().phase.as_mut().unwrap();
            let data = comparison::parse(&b.diagram, &std::fs::read(file).unwrap()).unwrap();
            let secondary = data.secondary.is_some();
            let _ = app.phase_action(Action::Loaded(Ok(Some(Arc::new(data)))));
            snapshot(
                &mut app,
                &mut renderer,
                iced::Size::new(1280., 820.),
                &dir.join("reference.png"),
            );
            if secondary {
                let _ = app.phase_action(Action::Choose(Hull::Secondary));
                snapshot(
                    &mut app,
                    &mut renderer,
                    iced::Size::new(1280., 820.),
                    &dir.join("cross.png"),
                );
            }
        }
        let _ = app.phase_action(Action::Open);
        let _ = app.studio3d_action(super::super::Action::SelectPage(
            super::super::InspectorPage::Cell,
        ));
        let _ = app.studio3d_action(super::super::Action::SetCopyOpacity(0.8));
        app.tab.studio3d.as_mut().unwrap().camera.zoom = 1.7;
        snapshot(
            &mut app,
            &mut renderer,
            iced::Size::new(1280., 820.),
            &dir.join("phase-3d.png"),
        );
        app.tab.doc.canvas_theme = reshiki::canvas_theme::CanvasTheme::Dark;
        app.appearance.mode = Mode::Dark;
        snapshot(
            &mut app,
            &mut renderer,
            iced::Size::new(1320., 940.),
            &dir.join("phase-3d-dark.png"),
        );
    }
}

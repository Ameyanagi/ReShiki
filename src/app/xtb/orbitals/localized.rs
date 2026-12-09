//! The Orbitals tab's localized orbitals of the shown xTB result: the
//! Canonical | Localized switch's grouped list, each occupied MO's makeup
//! from them, and placed localized figures, rebuilt from the occupied rows
//! a save keeps.
use super::levels::Column;
use super::{Action, COMPUTED, Target, off_thread, routed, send};
use crate::app::workspace::control;
use crate::app::xtb::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::{Column as Stack, Space, container, mouse_area, row, text};
use iced::{Color, Element, Length, Task};
use reshiki::models3d::surface::{Figure, OrbitalRef};
use reshiki::path_orbitals::{localized::named, report::names};
use reshiki::qcdata::walsh::{IboKind, Localized};
use reshiki::qcdata::{self, BasisSet, Beta, CalcResult, Settings, Spin};
use reshiki::science;
use std::sync::Arc;

/// One result's localized orbitals, with their basis and names.
pub(crate) struct Ibos {
    basis: BasisSet,
    localized: Localized,
    /// "π C3=O4", "n O1 (2)", without the spin.
    names: Vec<String>,
}

impl Ibos {
    /// Numbers names a spin shares in list order, "n O3 (1)" and "n O3 (2)",
    /// so rows and makeup lines tell them apart.
    fn new(basis: BasisSet, localized: Localized, names: Vec<String>) -> Self {
        let key = |i: usize| (localized.orbitals[i].spin, &names[i]);
        let numbered = (0..names.len())
            .map(|i| {
                let same: Vec<usize> = (0..names.len()).filter(|&j| key(j) == key(i)).collect();
                match same.iter().position(|&j| j == i) {
                    Some(n) if same.len() > 1 => format!("{} ({})", names[i], n + 1),
                    _ => names[i].clone(),
                }
            })
            .collect();
        Self {
            basis,
            localized,
            names: numbered,
        }
    }
}

impl std::fmt::Debug for Ibos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ibos({})", self.names.len())
    }
}

/// Why a result kept without every occupied row cannot be localized here.
pub(super) const ROWS_MISSING: &str = "Localized orbitals need every occupied orbital, and this file keeps only some. Open it in a build with the xTB engine, or rerun the calculation there with “Keep full results in this file”.";

/// A localization's outcome, by result key.
pub(super) type Outcome = Result<Arc<Ibos>, String>;

/// The list's groups and their colors, as the makeup bar shows them too.
const GROUPS: [(&str, [IboKind; 2], Color); 3] = [
    (
        "Lone pairs",
        [IboKind::LonePair, IboKind::LonePair],
        Color::from_rgb8(0xd0, 0x8a, 0x1e),
    ),
    (
        "π bonds",
        [IboKind::Pi, IboKind::DelocalizedPi],
        Color::from_rgb8(0x3d, 0x7d, 0xd8),
    ),
    (
        "σ bonds",
        [IboKind::Sigma, IboKind::Delocalized],
        Color::from_rgb8(0x5e, 0x9e, 0x6e),
    ),
];

fn color(kind: IboKind) -> Color {
    GROUPS
        .iter()
        .find(|(_, kinds, _)| kinds.contains(&kind))
        .map_or(Color::from_rgb8(0x88, 0x88, 0x88), |(_, _, color)| *color)
}

fn spin_prefix(spin: Option<Spin>) -> &'static str {
    match spin {
        None => "",
        Some(Spin::Alpha) => "α ",
        Some(Spin::Beta) => "β ",
    }
}

/// Whether `orbitals` keeps the basis and every occupied row.
fn whole(orbitals: &qcdata::Orbitals) -> bool {
    orbitals.basis.is_some()
        && science::occupied_rows(orbitals).all(|(spin, row)| {
            let set = match (spin, &orbitals.beta) {
                (Spin::Beta, Beta::Unrestricted(beta)) => beta,
                _ => &orbitals.alpha,
            };
            set.rows.binary_search(&row).is_ok()
        })
}

fn localize(frame: &qcdata::Frame, orbitals: &qcdata::Orbitals, cutoff: f64) -> Outcome {
    let atoms = names(&frame.numbers);
    let symbols: Vec<_> = atoms.iter().map(|n| n.symbol).collect();
    let localized = qcdata::walsh::localize_orbitals(frame, orbitals, &symbols, cutoff)
        .map_err(|error| format!("Localized orbitals are unavailable: {error}"))?;
    let names = (localized.orbitals.iter())
        .map(|o| named(&o.character, &atoms))
        .collect();
    let basis = orbitals.basis.clone().ok_or("Missing orbital basis")?;
    Ok(Arc::new(Ibos::new(basis, localized, names)))
}

impl App {
    /// The localized orbitals of result `key`, once localized.
    pub(super) fn xtb_ibos(&self, key: &str) -> Option<&Outcome> {
        let state = &self.tab.xtb.orbitals;
        state.ibos.iter().find(|(k, _)| k == key).map(|(_, o)| o)
    }

    /// The list shows localized orbitals of an xTB result: as switched, else
    /// when the placed figure is one.
    pub(super) fn xtb_localized_shown(&self, target: &Target) -> bool {
        let xtb = (self.xtb_orbital_stored())
            .is_some_and(|(_, stored)| matches!(stored.result.settings, Settings::Xtb(_)));
        xtb && self.tab.xtb.orbitals.localized.unwrap_or_else(|| {
            (target.placed.as_ref()).is_some_and(|figure| figure.orbital.localized)
        })
    }

    /// The chosen localized orbital: the placed one, else the tab's.
    pub(super) fn xtb_ibo_chosen(&self, target: &Target) -> Option<usize> {
        if let Some(figure) = target.placed.as_ref().filter(|f| f.orbital.localized) {
            return Some(figure.orbital.index as usize);
        }
        let (key, rank) = self.tab.xtb.orbitals.ibo.as_ref()?;
        (*key == target.key).then_some(*rank)
    }

    /// The figure of localized orbital `rank`, in the placed figure's look.
    pub(super) fn xtb_ibo_figure(&self, target: &Target, rank: usize) -> Option<Figure> {
        let Ok(ibos) = self.xtb_ibos(&target.key)? else {
            return None;
        };
        let orbital = OrbitalRef {
            result: target.key.clone(),
            spin: ibos
                .localized
                .orbitals
                .get(rank)?
                .spin
                .unwrap_or(Spin::Alpha),
            index: rank as u32,
            localized: true,
        };
        let state = &self.tab.xtb.orbitals;
        Some(match target.placed.clone() {
            Some(placed) => Figure {
                orbital,
                snapshot: None,
                ..placed
            },
            None => Figure {
                orbital,
                iso: state.iso,
                look: state.look,
                snapshot: None,
            },
        })
    }

    /// "π C3=O4", or "α π C3=O4" for an open shell.
    pub(super) fn xtb_ibo_label(&self, key: &str, rank: usize) -> Option<String> {
        let Ok(ibos) = self.xtb_ibos(key)? else {
            return None;
        };
        let orbital = ibos.localized.orbitals.get(rank)?;
        Some(format!(
            "{}{}",
            spin_prefix(orbital.spin),
            ibos.names.get(rank)?
        ))
    }

    /// The AO row of localized orbital `rank` of result `key`.
    pub(super) fn xtb_ibo_row(&self, key: &str, rank: usize) -> Option<(BasisSet, Vec<f64>)> {
        let Ok(ibos) = self.xtb_ibos(key)? else {
            return None;
        };
        let orbital = ibos.localized.orbitals.get(rank)?;
        let row = orbital.coefficients.iter().map(|&c| f64::from(c)).collect();
        Some((ibos.basis.clone(), row))
    }

    /// Orbitals of `result` with every occupied row: kept with it, or
    /// recomputed in this session.
    fn xtb_ibo_source(&self, result: &CalcResult) -> Option<qcdata::Orbitals> {
        if let Some(orbitals) = result.orbitals.as_ref().filter(|o| whole(o)) {
            return Some(orbitals.clone());
        }
        let key = science::result_key(result);
        let state = &self.tab.xtb.orbitals;
        (state.computed.iter())
            .find(|(k, _)| *k == key)
            .map(|(_, o)| o.as_ref())
            .filter(|o| whole(o))
            .cloned()
    }

    /// Localize `result` off the UI thread, or say it needs its occupied
    /// rows recomputed first (true).
    pub(super) fn xtb_ibos_start(&mut self, result: &Arc<CalcResult>) -> (Task<Message>, bool) {
        let key = science::result_key(result);
        let state = &self.tab.xtb.orbitals;
        let Settings::Xtb(settings) = &result.settings else {
            return (Task::none(), false);
        };
        if state.localizing.is_some() || state.ibos.iter().any(|(k, _)| *k == key) {
            return (Task::none(), false);
        }
        let Some(orbitals) = self.xtb_ibo_source(result) else {
            if super::super::available() {
                return (Task::none(), true);
            }
            self.xtb_ibos_done(key, Err(ROWS_MISSING.into()));
            return (Task::none(), false);
        };
        let Some(frame) = self.tab.doc.science.frame(&result.frame).cloned() else {
            return (Task::none(), false);
        };
        let cutoff = settings.primitive_cutoff();
        self.tab.xtb.orbitals.localizing = Some(key.clone());
        let tab = self.tab.id;
        let task = Task::perform(
            off_thread(move || localize(&frame, &orbitals, cutoff)),
            move |outcome| routed(tab, Action::Localizing(key.clone(), outcome)),
        );
        (task, false)
    }

    pub(super) fn xtb_ibos_done(&mut self, key: String, outcome: Outcome) {
        let state = &mut self.tab.xtb.orbitals;
        state.localizing.take_if(|k| *k == key);
        state.ibos.retain(|(k, _)| *k != key);
        state.ibos.push((key, outcome));
        if state.ibos.len() > COMPUTED {
            drop(state.ibos.remove(0));
        }
    }

    /// Choose localized orbital `rank`: the preview follows, or the placed
    /// figure becomes it, keeping every occupied row, as one Undo step.
    pub(super) fn xtb_ibo_choose(&mut self, rank: usize) {
        let Some(target) = self.xtb_orbital_target() else {
            return;
        };
        let Some(label) = self.xtb_ibo_label(&target.key, rank) else {
            return;
        };
        self.status = label;
        self.error = false;
        if target.placed.is_some()
            && let Some(figure) = self.xtb_ibo_figure(&target, rank)
        {
            let rows = science::figure_rows(&self.tab.doc.science, &figure.orbital);
            self.xtb_orbital_pin(&target, &rows, |placed| *placed = figure);
        }
        let state = &mut self.tab.xtb.orbitals;
        // A canonical level still being computed no longer replaces it.
        state.pending = None;
        state.ibo = Some((target.key, rank));
    }

    /// The hovered localized orbital's atoms where the canvas draws them.
    pub(in crate::app) fn xtb_ibo_highlight(&self) -> Vec<reshiki::document::Point> {
        (|| {
            let rank = self.tab.xtb.orbitals.hover?;
            if !self.xtb_view_visible(super::View::Orbitals) {
                return None;
            }
            let target = self.xtb_orbital_target()?;
            let Ok(ibos) = self.xtb_ibos(&target.key)? else {
                return None;
            };
            let doc = self.display_document();
            let model = doc.models.get(target.model?)?;
            let positions = model.frame_positions();
            let atoms = &ibos.localized.orbitals.get(rank)?.character.atoms;
            let points: Option<Vec<_>> = atoms.iter().map(|&a| positions.get(a).copied()).collect();
            reshiki::models3d::project(doc, model, &points?)
        })()
        .unwrap_or_default()
    }

    /// The Localized list: lone pairs, π bonds and σ bonds.
    pub(super) fn xtb_localized_list(&self, target: &Target, live: bool) -> Stack<'_, Message> {
        let list = Stack::new().spacing(2);
        let ibos = match self.xtb_ibos(&target.key) {
            Some(Ok(ibos)) => ibos,
            Some(Err(error)) => return list.push(line(error.clone(), Tone::Muted)),
            None => return list.push(line("Localizing the orbitals…", Tone::Muted)),
        };
        let chosen = self.xtb_ibo_chosen(target);
        let mut list = list;
        for (title, kinds, tint) in GROUPS {
            let members: Vec<_> = (ibos.localized.orbitals.iter().enumerate())
                .filter(|(_, o)| kinds.contains(&o.character.kind))
                .collect();
            if members.is_empty() {
                continue;
            }
            list = list.push(
                row![
                    container(Space::new().width(8).height(8))
                        .style(move |_| { container::Style::default().background(tint) }),
                    text(title).size(11),
                ]
                .spacing(6)
                .align_y(iced::Alignment::Center),
            );
            for (rank, orbital) in members {
                let on = chosen == Some(rank);
                let label = format!("{}{}", spin_prefix(orbital.spin), ibos.names[rank]);
                let button = reshiki::accessibility::button(
                    format!("xtb-ibo-{rank}"),
                    format!("Show {label}"),
                    text(label).size(12),
                )
                .padding([3, 8])
                .width(Length::Fill)
                .checked(on)
                .style(control(on))
                .on_press_maybe(live.then(|| send(Action::ChooseIbo(rank))));
                list = list.push(
                    mouse_area(button)
                        .on_enter(send(Action::HoverIbo(rank, true)))
                        .on_exit(send(Action::HoverIbo(rank, false))),
                );
            }
        }
        list.push(line(
            "Click one to show it; pointing at one marks its atoms.",
            Tone::Muted,
        ))
    }

    /// An occupied MO's makeup from the localized orbitals: a bar and
    /// "63% n O4 + 17% σ C3–H8 + 16% σ C2–C3".
    pub(super) fn xtb_makeup(
        &self,
        target: &Target,
        column: &Column,
        index: usize,
    ) -> Option<Element<'_, Message>> {
        let Ok(ibos) = self.xtb_ibos(&target.key)? else {
            return None;
        };
        let spin = match column.label.as_str() {
            "" => None,
            "β" => Some(Spin::Beta),
            _ => Some(Spin::Alpha),
        };
        let makeup = (ibos.localized.makeup.iter()).find(|m| m.mo == index && m.spin == spin)?;
        let mut parts: Vec<(usize, f64)> = (makeup.weights.iter().copied().enumerate())
            .filter(|&(_, w)| w >= 0.05)
            .collect();
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        parts.truncate(3);
        let words = (parts.iter())
            .map(|&(j, w)| format!("{:.0}% {}", w * 100., ibos.names[j]))
            .collect::<Vec<_>>()
            .join(" + ");
        let portion = |w: f64| (w * 100.).round().max(1.) as u16;
        let shown: f64 = parts.iter().map(|&(_, w)| w).sum();
        let mut bar = row![].height(4);
        for &(j, w) in &parts {
            let tint = color(ibos.localized.orbitals[j].character.kind);
            bar = bar.push(
                container(Space::new())
                    .width(Length::FillPortion(portion(w)))
                    .height(4)
                    .style(move |_| container::Style::default().background(tint)),
            );
        }
        if shown < 0.99 {
            bar = bar.push(
                container(Space::new())
                    .width(Length::FillPortion(portion(1. - shown)))
                    .height(4)
                    .style(|theme: &iced::Theme| {
                        container::Style::default()
                            .background(theme.extended_palette().background.strong.color)
                    }),
            );
        }
        Some(
            Stack::new()
                .spacing(2)
                .push(bar)
                .push(text(words).size(11))
                .into(),
        )
    }
}

/// Water's localized orbitals as a test writes them: two oxygen lone pairs
/// and two O–H bonds, the HOMO mostly the first lone pair.
#[cfg(test)]
pub(super) fn water_for_test(basis: BasisSet) -> Outcome {
    use reshiki::qcdata::walsh::{IboCharacter, LocalOrbital, MoMakeup};
    let orbital = |kind, atoms: Vec<usize>, ao: usize| {
        let mut coefficients = vec![0.; 6];
        coefficients[ao] = 1.;
        LocalOrbital {
            spin: None,
            occupation: 2.,
            character: IboCharacter {
                kind,
                atoms,
                name: String::new(),
            },
            populations: vec![1., 0., 0.],
            coefficients,
        }
    };
    let localized = Localized {
        orbitals: vec![
            orbital(IboKind::LonePair, vec![0], 3),
            orbital(IboKind::LonePair, vec![0], 2),
            orbital(IboKind::Sigma, vec![0, 1], 4),
            orbital(IboKind::Sigma, vec![0, 2], 5),
        ],
        makeup: (0..4)
            .map(|mo| MoMakeup {
                spin: None,
                mo,
                weights: if mo == 3 {
                    vec![0.63, 0.04, 0.17, 0.16]
                } else {
                    vec![0.25; 4]
                },
            })
            .collect(),
    };
    let names = ["n O1", "n O1", "σ O1–H2", "σ O1–H3"].map(String::from);
    Ok(Arc::new(Ibos::new(basis, localized, names.to_vec())))
}

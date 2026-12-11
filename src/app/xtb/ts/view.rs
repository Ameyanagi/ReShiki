//! Transition-state path profile and the saved saddle's details.
use super::irc::Profile;
use super::{Action, Session, irc};
use crate::app::widgets::{Fit, Segment, back_link, segmented};
use crate::app::workspace::{accessible_command, control, hover_hint, panel};
use crate::app::xtb::palette::{Action as PaletteAction, Shown};
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{Action as XtbAction, EnergyUnit, state};
use crate::app::{App, Message};
use iced::widget::{canvas, column, container, row, text, tooltip};
use iced::{Element, Length, Rectangle, Renderer, Theme, mouse};
use reshiki::qcdata::{CalcResult, Frame, KCAL_PER_HARTREE, Status, XtbMethod};
pub(in crate::app::xtb) use reshiki::reaction_energy::{reaction_energy_kcal, reaction_gibbs_kcal};

pub(super) use reshiki::xtb_data::ts::DISCOVERED_PATH;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) use reshiki::xtb_data::ts::IRC_RETURNS_TO_REACTANT;
use reshiki::xtb_data::ts::extra_thermo_imaginary;
pub(in crate::app::xtb) use reshiki::xtb_data::ts::method_name;
use reshiki::xtb_data::ts::{
    AssessmentIssue, IMAGINARY_CM1, assess_result, relative_energies, reported_reason,
};

pub(super) const OPTIMIZED_COMPLEX: &str = "optimized complex";
const RELOAD_NOTE: &str = "Run the search again to inspect structures along the saved path.";
/// Why a path's end can differ from the reaction energy of separate molecules.
const ENDPOINT_BASIS: &str = "the path's own end (the reaction energy uses separated species)";

pub(super) fn is_gfn2(result: &CalcResult) -> bool {
    method_name(result) == XtbMethod::Gfn2Xtb.label()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    CheckMap,
    RefineHighest,
    ShowWhere,
    FinerPath,
}

pub(super) fn finer_path_limit_note() -> String {
    let limit = reshiki::qcdata::MAX_TS_IMAGES;
    format!(
        "This search used the maximum of {limit} path points. Check the atom map or endpoints, \
         or use Recalculate to change the setup."
    )
}

impl Recovery {
    pub(super) fn button(
        self,
        app: &App,
        id: &'static str,
        arrow: Option<u64>,
        enabled: bool,
        has_endpoint: bool,
        show_where: Action,
    ) -> Option<Element<'static, Message>> {
        if self == Self::FinerPath
            && arrow.is_some_and(|arrow| app.xtb_finer_path_images(arrow).is_none())
        {
            return None;
        }
        let label = match self {
            Self::CheckMap => "Check the atom map",
            Self::RefineHighest => "Refine from the highest point",
            Self::ShowWhere => "Show where it leads",
            Self::FinerPath => "Try again with a finer path",
        };
        let missing_endpoint = self == Self::ShowWhere && !has_endpoint;
        let command: Element<'static, Message> = accessible_command(id, label, label)
            .style(crate::appearance::primary)
            .on_press_maybe(arrow.filter(|_| enabled && !missing_endpoint).map(|arrow| {
                Message::from(match self {
                    Self::CheckMap => Action::ReviewMap(arrow),
                    Self::RefineHighest => Action::Retry(arrow, super::Retry::RefineHighest),
                    Self::ShowWhere => show_where,
                    Self::FinerPath => Action::Retry(arrow, super::Retry::FinerPath),
                })
            }))
            .into();
        Some(if missing_endpoint {
            hover_hint(
                command,
                "This result has no saved endpoint",
                tooltip::Position::Top,
            )
            .into()
        } else {
            command
        })
    }
}

/// One interpretation of the saved result, shared by the card, Path and status.
/// A candidate's energy is never exposed as a barrier before these checks pass.
#[derive(Debug, PartialEq)]
pub(in crate::app::xtb) struct Presentation {
    pub method: String,
    pub refined_kcal: Option<f64>,
    pub reason: Option<String>,
    pub(super) recovery: Recovery,
    pub highest_path_kcal: Option<f64>,
    pub verification: String,
    pub path_summary: Option<String>,
}

impl Presentation {
    pub fn reliable(&self) -> bool {
        self.refined_kcal.is_some()
    }

    pub fn status_line(&self, unit: EnergyUnit) -> String {
        if let Some(summary) = &self.path_summary {
            return format!("{} · {summary}", self.method);
        }
        match self.barrier_line(unit) {
            Some(barrier) => format!("Transition state · {} · {barrier}", self.method),
            None => format!("{} · No reliable transition state found.", self.method),
        }
    }

    pub fn barrier_line(&self, unit: EnergyUnit) -> Option<String> {
        self.refined_kcal
            .map(|value| format!("ΔE‡ {}", unit.format(value)))
    }
}

pub(super) fn has_reached_endpoint(result: &CalcResult) -> bool {
    super::saved_search(result).is_some_and(|search| !search.reached_positions_angstrom.is_empty())
}

pub(in crate::app::xtb) fn presentation(
    result: &CalcResult,
    session: Option<&Session>,
) -> Presentation {
    let saved = super::saved_search(result);
    let checks = assess_result(result, session.map(|s| &s.extras));
    let recovery = match checks.issue {
        Some(AssessmentIssue::FrequencyDisagreement) => Recovery::FinerPath,
        Some(AssessmentIssue::ReturnedToReactant) => Recovery::CheckMap,
        Some(AssessmentIssue::WrongEndpoints) => Recovery::ShowWhere,
        None if checks.imaginary.is_some_and(|count| count >= 2)
            && session.is_some_and(|session| session.can_refine(result)) =>
        {
            Recovery::RefineHighest
        }
        None => Recovery::FinerPath,
    };
    let frequency_check = match (checks.imaginary, checks.imaginary_cm1) {
        _ if checks.issue == Some(AssessmentIssue::FrequencyDisagreement) => {
            "Frequency checks disagree".into()
        }
        _ if !checks.worker_verified => "Worker frequency check unavailable".into(),
        (Some(1), Some(frequency)) => {
            format!("✓ one imaginary frequency {:.0}i cm⁻¹", frequency.abs())
        }
        (Some(1), None) => "✓ one imaginary frequency".into(),
        _ => "Transition state not verified".into(),
    };
    let verification = if checks.connects {
        format!("{frequency_check} · ✓ path connects reactant and product")
    } else {
        frequency_check
    };
    let path_summary = saved
        .map(|r| &r.diagnostics)
        .or_else(|| session.map(|s| &s.extras.diagnostics))
        .and_then(|rows| rows.iter().find(|(label, _)| label == DISCOVERED_PATH))
        .map(|(_, summary)| summary.clone());
    Presentation {
        path_summary,
        method: method_name(result).to_owned(),
        refined_kcal: checks.refined_kcal,
        reason: checks.fallback_reason,
        recovery,
        highest_path_kcal: checks.highest_path_kcal,
        verification,
    }
}

/// Explain a short trace beside its profile, separately from the card's checks.
/// A saved relaxed end exists only after its minimization has converged.
pub(super) fn irc_path_detail(
    result: &CalcResult,
    session: Option<&Session>,
    stale: bool,
) -> Option<String> {
    use reshiki::qcdata::IrcEndpoint::{Other, Product, Reactant};

    let Some(path) = irc::saved(result) else {
        return legacy_irc_path_detail(result, session);
    };
    let negative_steps = path.ts_index;
    let positive_steps = path.steps().checked_sub(negative_steps + 1)?;
    let traced = reshiki::irc_summary::trace_detail(
        [negative_steps, positive_steps],
        path.completed,
        path.reached,
        path.relaxed_ends.is_some(),
    )?;
    let matching = match path.reached {
        [Other, Other] if stale => {
            "Neither end could be matched to an endpoint from the original run.".into()
        }
        [Other, Other] => "Neither end could be matched to a drawn endpoint.".into(),
        reached => {
            let (subject, endpoints) = match reached {
                [Reactant, Product] | [Product, Reactant] => {
                    ("The endpoints", "reactant and product")
                }
                [Reactant, Reactant] => ("Both endpoints", "reactant"),
                [Product, Product] => ("Both endpoints", "product"),
                [Reactant, _] | [_, Reactant] => ("One end", "reactant"),
                _ => ("One end", "product"),
            };
            let one_end = reached.contains(&Other);
            let mut text = if stale {
                format!("{subject} matched the {endpoints} the run was started from.")
            } else {
                let verb = if one_end { "matches" } else { "match" };
                format!("{subject} {verb} the drawn {endpoints}.")
            };
            if one_end {
                text.push_str(" The other could not be matched.");
            }
            text
        }
    };
    Some(format!("{traced} {matching}"))
}

fn step_count(steps: usize) -> String {
    format!("{steps} {}", if steps == 1 { "step" } else { "steps" })
}

/// Older results retained branch diagnostics but no ordered path or relaxed ends.
/// Keep their known side and step count without inventing missing geometries.
fn legacy_irc_path_detail(result: &CalcResult, session: Option<&Session>) -> Option<String> {
    let diagnostics = super::saved_search(result)
        .map(|search| search.diagnostics.as_slice())
        .or_else(|| session.map(|s| s.extras.diagnostics.as_slice()))?;
    let traced = diagnostics
        .iter()
        .filter_map(|(label, detail)| {
            if !matches!(label.as_str(), "IRC +mode" | "IRC −mode") {
                return None;
            }
            let (endpoint, points) = detail.split_once(" · downhill trace not converged · ")?;
            let steps = points.strip_suffix(" points")?.parse::<usize>().ok()?;
            let side = match endpoint {
                "reactant" => "on the reactant side",
                "product" => "on the product side",
                _ if label == "IRC +mode" => "in the +mode direction",
                _ => "in the −mode direction",
            };
            Some(format!("{} {side}", step_count(steps)))
        })
        .collect::<Vec<_>>();
    if traced.is_empty() {
        return None;
    }
    Some(format!("The path stopped after {}.", traced.join(" and ")))
}

/// Technical search detail belongs in Log, including after the file is reopened.
pub(in crate::app::xtb) fn search_log(
    result: &CalcResult,
    session: Option<&Session>,
    unit: EnergyUnit,
) -> String {
    if !super::is_ts(result) {
        return String::new();
    }
    let mut rows =
        super::saved_search(result).map_or_else(
            || {
                session.map_or_else(
                    || {
                        vec![
                ("Method".into(), "IDPP → CI-NEB → P-RFO → IRC".into()),
                (
                    "Images".into(),
                    super::path_energies(result).len().to_string(),
                ),
                (
                    "NEB iterations / convergence".into(),
                    "not saved with this result".into(),
                ),
                (
                    "Saddle steps / reason".into(),
                    reported_reason(result)
                        .unwrap_or("converged; detailed steps not saved")
                        .into(),
                ),
                (
                    "Worker check".into(),
                    result.vibrations.as_ref().map_or_else(
                        || "not saved".into(),
                        |v| {
                            format!(
                                "significant imaginary modes in the saved frequencies: {}",
                                v.frequencies_cm1
                                    .iter()
                                    .filter(|&&f| f < -IMAGINARY_CM1)
                                    .count()
                            )
                        },
                    ),
                ),
                (
                    "IRC branches".into(),
                    if matches!(result.status, Status::Converged) {
                        "reactant and product; branch details not saved"
                    } else {
                        "branch details not saved"
                    }
                    .into(),
                ),
                (
                    "Evaluations".into(),
                    result.run.as_ref().map_or_else(
                        || "not saved".into(),
                        |run| format!("{} worker evaluations recorded", run.scf_iterations.len()),
                    ),
                ),
                ("Hessians".into(), "count not saved with this result".into()),
            ]
                    },
                    |session| session.extras.diagnostics.clone(),
                )
            },
            |search| search.diagnostics.clone(),
        );
    rows.retain(|(label, _)| label != "Electronic method");
    if let Some(run) = &result.run {
        rows.push(("Total time".into(), format!("{:.2} s", run.seconds)));
    }
    let mut lines = vec![
        "Transition-state search".into(),
        format!("Electronic method: {}", method_name(result)),
    ];
    if super::saved_search(result).is_some_and(|search| search.refined_from.is_some()) {
        lines.push(
            "Starting saddle: GFN2-xTB; saddle, Hessian and IRC recalculated with g-xTB".into(),
        );
    }
    lines.extend(rows.into_iter().map(|(label, value)| {
        if label == "Folded the starting conformer"
            && let Some((distances, energy)) = value.rsplit_once(" (")
            && let Some(energy) = energy.strip_suffix(" kcal/mol)")
            && let Ok(kcal) = energy.parse::<f64>()
        {
            let plus = if kcal.is_sign_positive() { "+" } else { "" };
            format!("{label}: {distances} ({plus}{})", unit.format(kcal))
        } else {
            format!("{label}: {value}")
        }
    }));
    lines.join("\n")
}

message_from!(Action, |action| Message::Xtb(XtbAction::Ts(action)));

fn climbing_image(energies: &[f64], remembered: Option<usize>) -> usize {
    remembered
        .filter(|&index| index > 0 && index < energies.len().saturating_sub(1))
        .or_else(|| {
            energies
                .iter()
                .enumerate()
                .skip(1)
                .take(energies.len().saturating_sub(2))
                .reduce(|best, next| if next.1 > best.1 { next } else { best })
                .map(|(index, _)| index)
        })
        .unwrap_or(0)
}

fn profile_note(positions: bool, stale: bool) -> Option<&'static str> {
    if !positions {
        Some(RELOAD_NOTE)
    } else if stale {
        Some("The drawing changed; select a path point to inspect its saved energy.")
    } else {
        None
    }
}

fn selection_label(delta: f64, unit: EnergyUnit) -> String {
    format!("ΔE {}", unit.format(delta))
}

pub(in crate::app::xtb) fn path_endpoint_energy(
    result: &CalcResult,
    presentation: &Presentation,
) -> Option<f64> {
    reshiki::reaction_profile::search_energies(result, presentation.refined_kcal)
        .map(|(_, energy)| energy)
}

pub(super) fn reaction_gibbs_unavailable(result: &CalcResult) -> Option<String> {
    let search = super::saved_search(result)?;
    if !search.free_energy || reaction_gibbs_kcal(result).is_some() {
        return None;
    }
    let reason = search.diagnostics.iter().find_map(|(label, detail)| {
        let side = match label.as_str() {
            "Reactant thermochemistry" => "reactant",
            "Product thermochemistry" => "product",
            _ => return None,
        };
        let reason = detail.strip_prefix("Free energy unavailable: ")?;
        Some(format!("{side} frequency analysis failed ({reason})"))
    });
    Some(format!(
        "Reaction ΔG not reported: {}",
        reason.as_deref().unwrap_or("see the calculation log")
    ))
}

pub(super) fn barrier_gibbs_unavailable(result: &CalcResult) -> Option<String> {
    let frequency = extra_thermo_imaginary(&result.vibrations.as_ref()?.frequencies_cm1)?;
    Some(format!(
        "ΔG‡ not reported: a second small imaginary mode ({:.0}i cm⁻¹)",
        frequency.abs()
    ))
}

/// A Gibbs barrier needs the same verified saddle as the electronic barrier,
/// plus TS and reactant corrections evaluated under matching conditions.
pub(in crate::app::xtb) fn barrier_gibbs_kcal(result: &CalcResult) -> Option<f64> {
    if !presentation(result, None).reliable() {
        return None;
    }
    let search = super::saved_search(result)?;
    let [reactant, _] = search.endpoint_energies_hartree?;
    let [reactant_thermo, _] = search.endpoint_thermo.as_ref()?;
    let reactant_thermo = reactant_thermo.as_ref()?;
    let ts_thermo = result.thermo.as_ref()?;
    if result
        .vibrations
        .as_ref()
        .is_some_and(|v| extra_thermo_imaginary(&v.frequencies_cm1).is_some())
    {
        return None;
    }
    if (ts_thermo.temperature_k - reactant_thermo.temperature_k).abs() > 1e-6
        || (ts_thermo.pressure_pa - reactant_thermo.pressure_pa).abs() > 1e-3
        || (ts_thermo.frequency_scale - reactant_thermo.frequency_scale).abs() > 1e-12
        || (ts_thermo.rotor_cutoff_cm1 - reactant_thermo.rotor_cutoff_cm1).abs() > 1e-12
        || (ts_thermo.imaginary_cutoff_cm1 - reactant_thermo.imaginary_cutoff_cm1).abs() > 1e-12
    {
        return None;
    }
    let delta = (result.energy_hartree? + ts_thermo.gibbs_correction_hartree
        - reactant
        - reactant_thermo.gibbs_correction_hartree)
        * KCAL_PER_HARTREE;
    delta.is_finite().then_some(delta)
}

/// Copy and export the same reactant-relative quantities shown on Path.
pub(in crate::app::xtb) fn path_rows(
    result: &CalcResult,
    session: Option<&Session>,
    unit: EnergyUnit,
    reference: Option<&str>,
) -> Vec<(String, String)> {
    let search = super::saved_search(result);
    let refinement = search.is_some_and(|search| search.refined_from.is_some());
    let scan = search
        .and_then(|s| s.irc.as_ref())
        .filter(|p| !p.forming_distances_angstrom.is_empty());
    let deltas = if refinement || scan.is_some() {
        search
            .and_then(|search| search.endpoint_energies_hartree)
            .map(|[reactant, product]| vec![0., (product - reactant) * KCAL_PER_HARTREE])
            .unwrap_or_default()
    } else {
        relative_energies(
            super::path_energies(result),
            None,
            super::optimized_reactant_energy(result),
        )
        .0
    };
    let mut rows = vec![("Electronic method".into(), method_name(result).into())];
    rows.extend(
        deltas
            .iter()
            .enumerate()
            .map(|(index, &delta)| {
                let label = if index == 0 {
                    "R ΔE".into()
                } else if index + 1 == deltas.len() {
                    let product = scan.map_or("P", |p| p.product_label());
                    reference.map_or_else(
                        || format!("{product} ΔE"),
                        |reference| format!("{product} ΔE ({reference})"),
                    )
                } else if refinement {
                    "TS candidate ΔE".into()
                } else {
                    format!("Image {} ΔE", index + 1)
                };
                (label, unit.format(delta))
            })
            .collect::<Vec<_>>(),
    );
    if let Some(delta) = presentation(result, session).refined_kcal {
        rows.push(("TS‡ ΔE".into(), unit.format(delta)));
    }
    if let Some(delta) = barrier_gibbs_kcal(result) {
        rows.push(("TS‡ ΔG (298.15 K)".into(), unit.format(delta)));
    }
    if let Some(delta) = reaction_gibbs_kcal(result) {
        rows.push(("P ΔG (298.15 K)".into(), unit.format(delta)));
    }
    rows
}

impl App {
    /// The arrow whose search found no path to follow, so whose Path tab offers the
    /// orbitals along a rigid path instead: a current search without an IRC.
    pub(in crate::app::xtb) fn xtb_follow_orbitals_offer(&self, shown: &Shown<'_>) -> Option<u64> {
        let result = &shown.stored.result;
        (cfg!(all(not(target_arch = "wasm32"), feature = "xtb"))
            && crate::app::xtb::available()
            && !shown.stale
            && super::is_ts(result)
            && irc::saved(result).is_none())
        .then_some(shown.arrow)
        .flatten()
    }

    pub(in crate::app::xtb) fn xtb_ts_live_path(&self, live: &super::Live) -> Element<'_, Message> {
        PathChart::live(&live.energies, self.appearance.energy_unit).widget()
    }

    fn xtb_ts_path_chart(&self, shown: &Shown<'_>, refined_delta: Option<f64>) -> PathChart {
        use reshiki::qcdata::IrcEndpoint::{Other, Product, Reactant};

        let result = &shown.stored.result;
        let energies = super::path_energies(result);
        let reference = super::optimized_reactant_energy(result);
        let (neb, _) = relative_energies(energies, None, reference);
        let search = super::saved_search(result);
        let refinement = search.is_some_and(|search| search.refined_from.is_some());
        let mut chart = PathChart {
            selected: self.xtb_step().filter(|&index| index < energies.len()),
            climbing: climbing_image(
                energies,
                search
                    .map(|s| s.climbing_image)
                    .or_else(|| shown.ts.map(|s| s.extras.climbing)),
            ),
            interactive: !self.xtb_running(),
            stale: shown.stale,
            live: false,
            unit: self.appearance.energy_unit,
            deltas: neb,
            refined_delta,
            ts_note: self.xtb_ts_annotation(shown),
            coordinates: vec![],
            neb_overlay: vec![],
            thumbnails: vec![],
            endpoint_labels: ["R", "P"],
            relaxed_deltas: None,
            irc: false,
            refinement,
        };
        if let Some(path) = irc::saved(result).filter(|_| self.xtb_profile(result) == Profile::Irc)
            && let Some(reference) = reference
        {
            let delta = |energy: f64| (energy - reference) * KCAL_PER_HARTREE;
            chart.irc = true;
            chart.interactive = path.has_frames() && !shown.stale && !self.xtb_running();
            chart.selected = self.xtb_irc_shown_frame();
            chart.climbing = path.ts_index;
            chart.coordinates = path.arc_lengths_sqrt_amu_bohr.clone();
            if !refinement {
                chart.neb_overlay = path
                    .neb_arc_lengths_sqrt_amu_bohr
                    .iter()
                    .copied()
                    .zip(energies.iter().copied().map(delta))
                    .collect();
            }
            chart.deltas = path
                .trajectory
                .energies_hartree
                .iter()
                .copied()
                .map(delta)
                .collect();
            chart.relaxed_deltas = path
                .relaxed_ends
                .as_ref()
                .map(|ends| ends.each_ref().map(|end| delta(end.energy_hartree)));
            chart.endpoint_labels = path.reached.map(|reached| match reached {
                Reactant => "R",
                Product => path.product_label(),
                Other => "End",
            });
            if path.has_frames()
                && path.reached == [Reactant, Product]
                && let Some(models) = super::thumbnails::from_irc(&self.tab.doc, result, path)
            {
                chart.thumbnails = Vec::from(models);
            }
        } else if let Some(models) = super::thumbnails::from_result(&self.tab.doc, result) {
            chart.thumbnails = Vec::from(models);
        }
        chart
    }

    fn xtb_ts_annotation(&self, shown: &Shown<'_>) -> Option<String> {
        let result = &shown.stored.result;
        let search = super::saved_search(result);
        let maps = self.xtb_ts_atom_maps(shown);
        let mut notes = Vec::new();
        if let Some(ends) = result.endpoints
            && let Some(r) = self.tab.doc.science.frame(&ends.reactant)
            && let Some(p) = self.tab.doc.science.frame(&ends.product)
        {
            let changes = super::thumbnails::bond_changes(result, r, p);
            let distances = changes
                .forming
                .into_iter()
                .filter_map(|pair| {
                    let length = bond_length(shown.frame, pair)?;
                    Some(format!(
                        "{} {length:.2} Å",
                        bond_label(shown.frame, pair, &maps)
                    ))
                })
                .collect::<Vec<_>>();
            if !distances.is_empty() {
                notes.push(format!("forming {}", distances.join(", ")));
            }
        }
        if let Some(frequency) = search.and_then(|s| s.imaginary_cm1).or_else(|| {
            result
                .vibrations
                .as_ref()?
                .frequencies_cm1
                .iter()
                .copied()
                .find(|&f| f < -IMAGINARY_CM1)
        }) {
            notes.push(format!("{:.0}i cm⁻¹", frequency.abs()));
        }
        (!notes.is_empty()).then(|| notes.join(" · "))
    }

    fn xtb_ts_atom_maps(&self, shown: &Shown<'_>) -> Vec<Option<u32>> {
        shown
            .atoms
            .iter()
            .map(|id| {
                id.filter(|_| !shown.stale)
                    .and_then(|id| self.tab.doc.atom(id))
                    .map(|a| a.map_num)
                    .filter(|&n| n > 0)
            })
            .collect()
    }

    pub(in crate::app::xtb) fn xtb_profile_controls(
        &self,
        shown: &Shown<'_>,
    ) -> Element<'static, Message> {
        let result = &shown.stored.result;
        let profile = self.xtb_profile(result);
        let path = irc::saved(result);
        let refinement =
            super::saved_search(result).is_some_and(|search| search.refined_from.is_some());
        let tab = |id: &'static str, label: &'static str, choice, enabled: bool| {
            Segment::new(
                id,
                label,
                profile == choice,
                enabled.then(|| Action::Profile(choice).into()),
            )
        };
        let hint = match path {
            None => "No IRC energies were saved with this result",
            Some(path) if !path.has_frames() => "Open the full file to animate the IRC",
            Some(_) if refinement => {
                "ΔE is relative to the g-xTB optimized reactant. The saddle and both IRC branches use g-xTB."
            }
            _ => {
                "ΔE is relative to the optimized reactant. Gray dots show NEB images matched by mass-weighted arc length on each side of the saddle."
            }
        };
        let mut tabs = vec![tab("xtb-path-irc", "IRC", Profile::Irc, path.is_some()).hint(hint)];
        if !refinement {
            tabs.push(tab(
                "xtb-path-neb",
                "NEB band",
                Profile::Neb,
                !super::path_energies(result).is_empty(),
            ));
        }
        // The path switch shares this row, so Path stacks no extra switch row.
        let mut controls = row![].spacing(6).extend(self.xtb_path_switch(shown));
        if let Some(pair) = self.xtb_ts_linked_pair(result) {
            controls = controls.push(segmented(
                pair.into_iter().map(|saved| {
                    Segment::new(
                        if is_gfn2(saved) {
                            "xtb-path-method-gfn2"
                        } else {
                            "xtb-path-method-gxtb"
                        },
                        method_name(saved).to_owned(),
                        std::sync::Arc::ptr_eq(saved, result),
                        (!self.xtb_running()).then(|| {
                            Action::Card(super::card::Action::Result(saved.clone())).into()
                        }),
                    )
                }),
                Fit::Compact,
            ));
        }
        controls = controls.push(segmented(tabs, Fit::Compact));
        if profile == Profile::Irc && path.is_some_and(|p| p.has_frames()) {
            controls = controls.push(
                accessible_command("xtb-export-irc", "Export IRC (XYZ)", "Export IRC (XYZ)…")
                    .on_press(Action::ExportIrc.into()),
            );
        }
        controls.wrap().vertical_spacing(4).into()
    }

    /// The label for placing or showing `arrow`'s energy figure.
    pub(in crate::app::xtb) fn xtb_place_profile_label(&self, arrow: u64) -> &'static str {
        let placed = self.tab.doc.graphics.iter().any(|graphic| {
            (graphic.energy_profile.as_deref())
                .is_some_and(|profile| profile.linked && profile.source == Some(arrow))
        });
        // Without a reliable path profile, placing draws the endpoints alone.
        if placed {
            "Show energy profile"
        } else if !self.xtb_arrow_places_path_profile(arrow) {
            "Place endpoint energies"
        } else {
            "Place energy profile"
        }
    }

    /// Results' energy profile command beside the barrier. Once placed, the
    /// same message selects the placed figure.
    pub(in crate::app::xtb) fn xtb_place_profile_button(
        &self,
        arrow: u64,
        enabled: bool,
    ) -> Element<'static, Message> {
        let label = self.xtb_place_profile_label(arrow);
        crate::app::widgets::place_button("xtb-results-place-energy-profile", label, label)
            .on_press_maybe(enabled.then(|| Action::PlaceEnergyProfile(Some(arrow)).into()))
            .into()
    }

    /// The IRC's readout, frame slider and Play row, which the dock and the
    /// inspector pin below the scrolling Path tab.
    pub(in crate::app::xtb) fn xtb_irc_transport(
        &self,
        shown: &Shown<'_>,
    ) -> Option<Element<'static, Message>> {
        let result = &shown.stored.result;
        let path = irc::saved(result)
            .filter(|path| path.has_frames() && self.xtb_profile(result) == Profile::Irc)?;
        let reference = super::optimized_reactant_energy(result)?;
        let frame = self.xtb_irc_shown_frame()?;
        let sample = crate::app::animation::PathSample::from_irc(path, reference, frame)?;
        let (len, playing) = (path.steps(), self.xtb_irc_playing());
        let enabled = !self.xtb_running() && !shown.stale;
        let place = crate::app::widgets::place_button(
            "xtb-animate-irc-place",
            "Place the path animation on the drawing",
            "Place path animation",
        )
        .on_press_maybe(
            enabled.then(|| Action::Animation(super::path_animation::Action::Place).into()),
        );
        #[cfg(not(target_arch = "wasm32"))]
        let export = Some(crate::app::gif_export::button(
            "xtb-irc-export-animation",
            crate::app::gif_export::Action::OpenIrc,
            enabled,
        ));
        #[cfg(target_arch = "wasm32")]
        let export = None;
        Some(
            crate::app::widgets::Transport {
                id: "xtb-animate-irc",
                label: if playing {
                    "Pause"
                } else if self.xtb_irc_preview().is_some() {
                    "Play"
                } else {
                    "Animate IRC"
                },
                toggle: enabled.then(|| Action::PlayIrc.into()),
                playing,
                readout: sample.frame_label(frame, len),
                detail: Some(sample.readout(self.appearance.energy_unit, frame, len)),
                frame,
                len,
                seek: Some(Box::new(|frame| Action::IrcSeek(frame).into())),
                step: Some(|direction| Action::IrcStep(direction).into()),
                repeat: Some((self.appearance.playback_mode, |mode| {
                    Action::IrcMode(mode).into()
                })),
                speed: (self.appearance.playback_speed, |speed| {
                    Action::IrcSpeed(speed).into()
                }),
                place: Some(place.into()),
                export,
                more: None,
            }
            .view(),
        )
    }

    pub(in crate::app::xtb) fn xtb_ts_path<'a>(
        &'a self,
        shown: &Shown<'a>,
        inspector: bool,
    ) -> Element<'a, Message> {
        let result = &shown.stored.result;
        let energies = super::path_energies(result);
        let presentation =
            presentation(result, self.xtb_ts_refinement_session(&shown.stored.result));
        let chart = self.xtb_ts_path_chart(shown, presentation.refined_kcal);
        let selected = chart.selected;
        let deltas = chart.deltas.clone();
        let is_irc = chart.irc;
        let interactive = !self.xtb_running();
        let unit = chart.unit;
        let positions = shown.ts.is_some_and(|session| {
            session.extras.image_positions.len() == energies.len()
                && session
                    .extras
                    .image_positions
                    .iter()
                    .all(|image| image.len() == shown.frame.numbers.len())
        });
        let mut profile = column![].spacing(6);
        // The inspector places the profile under its header, above the
        // plots and the 3D box; the dock's card beside the plot has it.
        // A search without a reliable saddle has no profile worth placing.
        let mut place_profile = (shown.arrow)
            .filter(|_| !shown.unverified_path())
            .map(|arrow| self.xtb_place_profile_button(arrow, interactive && !shown.stale));
        if inspector {
            profile = profile
                .push(self.xtb_profile_controls(shown))
                .extend(place_profile.take());
        }
        let has_models = !chart.thumbnails.is_empty();
        // Narrow dock figures place TS above R/P. The extra model row is
        // 76 px. Below about 780 px window width the dock's 3:2 columns need it.
        let narrow_models = has_models
            && chart.refined_delta.is_some()
            && !inspector
            && self.canvas_column_width() < 780.;
        let height = if inspector && has_models {
            // Under the profile's 316 px stacking height R, TS and P share
            // one row, so the whole curve and its axis stay above the
            // pinned transport of a 320 × 852 pt window.
            312.
        } else if inspector {
            232.
        } else if has_models {
            // Space remaining between the dock header and its pinned Path controls.
            (crate::app::xtb::palette::path_dock_height(self.window_size.height) - 148.)
                .clamp(240., 320.)
        } else {
            (crate::app::xtb::palette::dock_height(self.window_size.height) - 148.)
                .clamp(146., 212.)
        } + if narrow_models { 76. } else { 0. };
        let frame = self.xtb_irc_shown_frame().unwrap_or(0);
        let mut chart = chart.widget_height(height);
        // The orbital diagram shares the x axis and the frame scrubber.
        if is_irc
            && let Some(orbitals) = self.xtb_orbital_diagram(
                result,
                Some(frame),
                if inspector { 200. } else { 220. },
                interactive && !shown.stale,
                shown.stale,
            )
        {
            chart = column![chart, orbitals].spacing(8).into();
        }
        // Clicking the plots focuses them: then Left and Right step the paused
        // path. The box beside them is outside this scope, with its own keys.
        if is_irc {
            chart = crate::app::animation::focus::scope(
                "xtb-animate-irc-plots",
                !self.xtb_irc_playing() && interactive && !shown.stale,
                |direction| Action::IrcStep(direction).into(),
                chart,
            );
        }
        // The path plays in its own 3D box: beside the plots in a wide dock,
        // under them in the inspector or a narrow window. The drawing stays.
        if is_irc && let Some(viewer) = self.xtb_irc_viewer() {
            let wide = !inspector && self.canvas_column_width() >= 780.;
            let size = if wide {
                (240., height.min(260.))
            } else {
                (0., 200.)
            };
            let model = irc::viewer::element(
                viewer,
                if wide {
                    Length::Fixed(size.0)
                } else {
                    Length::Fill
                },
                size.1,
                self.xtb_box_owner(0),
            );
            chart = if wide {
                row![chart, model].spacing(8).into()
            } else {
                column![chart, model].spacing(8).into()
            };
        }
        profile = profile.push(chart);
        if !is_irc && let Some(delta) = selected.and_then(|index| deltas.get(index).copied()) {
            let shown = super::super::state::energy(unit, delta);
            profile = profile.push(text(format!("ΔE {shown}")).size(12));
        }
        if !is_irc && !deltas.is_empty() {
            // The buttons also make every canvas point keyboard accessible.
            // They share one line, so P never wraps alone.
            let images = row(deltas.iter().enumerate().map(|(index, &delta)| {
                reshiki::accessibility::button(
                    format!("xtb-ts-image-{index}"),
                    selection_label(delta, unit),
                    text(if index == 0 {
                        "R"
                    } else if index + 1 == deltas.len() {
                        "P"
                    } else {
                        "•"
                    })
                    .size(11)
                    .width(Length::Fill)
                    .center(),
                )
                .padding([3, 0])
                .width(Length::Fill)
                .checked(selected == Some(index))
                .style(control(selected == Some(index)))
                .on_press_maybe(interactive.then(|| Action::Image(index).into()))
                .into()
            }))
            .spacing(2);
            // At most 30 pt per image, so a wide dock keeps them small.
            profile = profile.push(container(images).max_width(deltas.len() as f32 * 30.));
        } else if deltas.is_empty() {
            profile = profile.push(line("No path energy profile was saved.", Tone::Muted));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(controls) = self.xtb_walsh_controls(result, "xtb-irc-orbitals".into()) {
            profile = profile.push(controls);
        }
        let reached = self.xtb_reached_endpoint_selected();
        if has_reached_endpoint(result) {
            profile = profile.push(
                accessible_command(
                    "xtb-ts-reached-endpoint",
                    "Reached endpoint",
                    "Reached endpoint",
                )
                .checked(reached)
                .style(control(reached))
                .on_press_maybe(
                    (interactive && !shown.stale).then(|| Action::ReachedEndpoint.into()),
                ),
            );
        } else if presentation.recovery == Recovery::ShowWhere {
            profile = profile.push(line(
                "The reached geometry was not saved with this result.",
                Tone::Muted,
            ));
        }
        if (!is_irc && selected.is_some()) || reached {
            profile = profile.push(
                back_link("xtb-ts-back", "Back to results")
                    .on_press(Message::Xtb(XtbAction::Palette(PaletteAction::StepBack))),
            );
        }
        if !is_irc
            && !energies.is_empty()
            && let Some(note) = profile_note(positions, shown.stale)
        {
            profile = profile.push(line(note, Tone::Muted));
        }

        let mut details = column![
            text(
                presentation
                    .path_summary
                    .as_deref()
                    .unwrap_or(if presentation.reliable() {
                        "Transition state"
                    } else {
                        "No reliable transition state found."
                    })
                    .to_owned()
            )
            .size(14),
            line(method_name(result).to_owned(), Tone::Muted),
        ]
        .push(place_profile)
        .spacing(7);
        if let Some(reason) = &presentation.reason {
            details = details.push(line(reason.clone(), Tone::Warning));
        }
        if presentation.reliable() {
            details = details.push(line(presentation.verification.clone(), Tone::Good));
            if super::saved_search(result).is_some_and(|search| search.free_energy)
                && let Some(reason) = barrier_gibbs_unavailable(result)
            {
                details = details.push(line(reason, Tone::Warning));
            }
        }
        if presentation.reliable()
            && is_gfn2(result)
            && super::saved_search(result).is_some()
            && crate::app::xtb::available()
        {
            details = details.push(
                accessible_command(
                    "xtb-path-refine-gxtb",
                    "Refine with g-xTB",
                    "Refine with g-xTB",
                )
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    shown
                        .arrow
                        .filter(|_| !shown.stale && interactive)
                        .map(|arrow| Action::RefineGxtb(arrow, result.clone()).into()),
                ),
            );
        }
        details = details
            .push(reaction_gibbs_unavailable(result).map(|reason| line(reason, Tone::Warning)));
        if let Some(detail) = irc_path_detail(result, shown.ts, shown.stale) {
            details = details.push(line(detail, Tone::Muted));
        }
        if super::card::imaginary_mode(result).is_some() {
            details = details.push(
                accessible_command(
                    "xtb-ts-animate",
                    "Animate the saved imaginary mode",
                    "Animate imaginary mode",
                )
                .style(crate::appearance::secondary)
                .on_press_maybe(interactive.then(|| {
                    Message::Xtb(XtbAction::Vibrations(
                        crate::app::xtb::vibrations::Action::AnimateImaginary,
                    ))
                })),
            );
        }
        let maps = self.xtb_ts_atom_maps(shown);
        let geometry = self.xtb_ts_bond_geometry(shown, &maps);
        if !geometry.is_empty() {
            let distance = |value: String| {
                text(value)
                    .size(12)
                    .width(42)
                    .align_x(iced::alignment::Horizontal::Right)
            };
            let mut table = column![
                text("Bond distances (Å)").size(12),
                row![
                    text("Bond").size(11).width(Length::Fill),
                    distance("R".into()),
                    distance("TS".into()),
                    distance("P".into()),
                ]
                .spacing(6),
            ]
            .spacing(5);
            for [bond, reactant, ts, product] in geometry {
                table = table.push(
                    row![
                        text(bond).size(12).width(Length::Fill),
                        distance(reactant),
                        distance(ts),
                        distance(product),
                    ]
                    .spacing(6),
                );
            }
            details = details.push(table);
        }
        // Without a path there is no orbital diagram: Woodward–Hoffmann orbitals come
        // from a rigid path instead, the usual case for a forbidden reaction.
        if let Some(arrow) = self.xtb_follow_orbitals_offer(shown) {
            details = details
                .push(line(
                    "No path to follow, so no orbital diagram. A forbidden reaction often has no clean saddle: follow the orbitals on a rigid path instead.",
                    Tone::Muted,
                ))
                .push(
                    accessible_command(
                        "xtb-path-follow-orbitals",
                        "Follow the orbitals from reactants to product (orbital symmetry)",
                        "Orbitals along the path",
                    )
                    .style(crate::appearance::secondary)
                    .on_press_maybe(interactive.then(|| Action::FollowOrbitals(arrow).into())),
                );
        }
        // A failed search leads with its recovery, above the plot.
        let recovery = (!presentation.reliable() && crate::app::xtb::available()).then(|| {
            presentation
                .recovery
                .button(
                    self,
                    "xtb-ts-rerun-20",
                    shown.arrow,
                    self.xtb_ts_can_rerun(shown)
                        && (presentation.recovery != Recovery::ShowWhere || !shown.stale),
                    has_reached_endpoint(result),
                    Action::ReachedEndpoint,
                )
                .unwrap_or_else(|| line(finer_path_limit_note(), Tone::Muted))
        });
        details = details.push(line(
            "Semi-empirical barriers are rough estimates. Refine with DFT before quoting them.",
            Tone::Muted,
        ));
        details = details.push(
            accessible_command(
                "xtb-ts-path-export-input",
                "Export TS input",
                "Export TS input…",
            )
            .on_press(Action::Export.into()),
        );
        let card = container(details)
            .padding(12)
            .width(Length::Fill)
            .style(panel);
        let body: Element<'_, Message> = if inspector {
            column![profile, card].spacing(12).into()
        } else {
            row![
                container(profile).width(Length::FillPortion(3)),
                container(card).width(Length::FillPortion(2)),
            ]
            .spacing(18)
            .into()
        };
        column![recovery, body].spacing(12).into()
    }

    /// Compare the saved optimized endpoints, so reopened results use the same
    /// covalent-radius criterion as the search instead of the current drawing.
    fn xtb_ts_bond_geometry(&self, shown: &Shown<'_>, maps: &[Option<u32>]) -> Vec<[String; 4]> {
        let Some(endpoints) = shown.stored.result.endpoints else {
            return vec![];
        };
        let science = &self.tab.doc.science;
        let (Some(reactant), Some(product)) = (
            science.frame(&endpoints.reactant),
            science.frame(&endpoints.product),
        ) else {
            return vec![];
        };
        bond_geometry_rows(reactant, shown.frame, product, maps)
    }
}

fn bond_geometry_rows(
    reactant: &Frame,
    ts: &Frame,
    product: &Frame,
    maps: &[Option<u32>],
) -> Vec<[String; 4]> {
    let distance = |frame: &Frame, pair| {
        bond_length(frame, pair).map_or_else(|| "—".into(), |value| format!("{value:.2}"))
    };
    changed_bonds(reactant, product)
        .into_iter()
        .map(|(kind, pair)| {
            [
                format!("{kind} {}", bond_label(ts, pair, maps)),
                distance(reactant, pair),
                distance(ts, pair),
                distance(product, pair),
            ]
        })
        .collect()
}

fn bond_label(frame: &Frame, [a, b]: [usize; 2], maps: &[Option<u32>]) -> String {
    let atom = |index: usize| {
        format!(
            "{}{}",
            state::symbol(frame.numbers.get(index).copied().unwrap_or(0)),
            maps.get(index)
                .copied()
                .flatten()
                .map_or(index + 1, |number| number as usize)
        )
    };
    format!("{}···{}", atom(a), atom(b))
}

fn bond_length(frame: &Frame, [a, b]: [usize; 2]) -> Option<f64> {
    let a = frame.positions_angstrom.get(a)?;
    let b = frame.positions_angstrom.get(b)?;
    Some(
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt(),
    )
}

fn changed_bonds(reactant: &Frame, product: &Frame) -> Vec<(&'static str, [usize; 2])> {
    let changes = super::thumbnails::endpoint_changes(reactant, product);
    changes
        .forming
        .into_iter()
        .map(|pair| ("Forming", pair))
        .chain(changes.breaking.into_iter().map(|pair| ("Breaking", pair)))
        .collect()
}

/// Reactant-relative energy along a NEB or mass-weighted IRC coordinate.
struct PathChart {
    deltas: Vec<f64>,
    /// Only a verified refined saddle receives a TS marker.
    refined_delta: Option<f64>,
    selected: Option<usize>,
    climbing: usize,
    interactive: bool,
    stale: bool,
    live: bool,
    unit: EnergyUnit,
    /// Empty for the uniformly spaced NEB image coordinate.
    coordinates: Vec<f64>,
    /// NEB comparison samples in the same coordinate and energy reference.
    neb_overlay: Vec<(f64, f64)>,
    ts_note: Option<String>,
    thumbnails: Vec<crate::app::models3d::thumbnail::Thumbnail>,
    irc: bool,
    refinement: bool,
    /// IRC reaches may differ from the optimized, intended R and P structures.
    endpoint_labels: [&'static str; 2],
    relaxed_deltas: Option<[f64; 2]>,
}

pub(super) fn failed_band(
    band: &[reshiki_optimize::ts::Minimum],
    unit: EnergyUnit,
) -> Element<'static, Message> {
    let energies: Vec<_> = band.iter().map(|image| image.energy).collect();
    PathChart::live(&energies, unit).widget_height(125.)
}

impl PathChart {
    fn live(energies: &[f64], unit: EnergyUnit) -> Self {
        Self {
            deltas: relative_energies(energies, None, None).0,
            refined_delta: None,
            selected: None,
            climbing: 0,
            interactive: false,
            stale: false,
            live: true,
            unit,
            coordinates: vec![],
            neb_overlay: vec![],
            ts_note: None,
            thumbnails: vec![],
            irc: false,
            refinement: false,
            endpoint_labels: ["R", "P"],
            relaxed_deltas: None,
        }
    }

    fn widget(self) -> Element<'static, Message> {
        self.widget_height(260.)
    }

    fn widget_height(self, height: f32) -> Element<'static, Message> {
        reshiki::accessibility::image(
            "xtb-ts-path-profile",
            self.accessible_name(),
            canvas(self).width(Length::Fill).height(height),
        )
    }

    fn coordinate(&self, index: usize) -> f64 {
        self.coordinates.get(index).copied().unwrap_or(index as f64)
    }

    fn profile(&self) -> crate::app::energy_plot::profile::Profile {
        use crate::app::energy_plot::profile::{Marker, Profile, Sample, Side, Style};
        let mut markers = vec![];
        if !self.live && !self.deltas.is_empty() {
            let relaxed = self
                .relaxed_deltas
                .map_or([None; 2], |deltas| deltas.map(Some));
            for ((index, thumbnail), (label, relaxed)) in [(0, 0), (self.deltas.len() - 1, 2)]
                .into_iter()
                .zip(self.endpoint_labels.into_iter().zip(relaxed))
            {
                if !self.irc && index == 0 && thumbnail == 2 {
                    continue;
                }
                if let Some(&energy) = self.deltas.get(index).filter(|e| e.is_finite()) {
                    let x = self.coordinate(index);
                    markers.push(Marker {
                        sample: Sample {
                            x,
                            energy: relaxed.unwrap_or(energy),
                        },
                        label: label.into(),
                        side: Side::Below,
                        transition: false,
                        note: None,
                        thumbnail: (self.thumbnails.len() > thumbnail).then_some(thumbnail),
                        connector_from: relaxed.map(|_| Sample { x, energy }),
                        // The product end can differ from separated species.
                        tooltip: match relaxed {
                            Some(_) => Some("relaxed IRC end".into()),
                            None => (index > 0).then(|| format!("{label}, {ENDPOINT_BASIS}")),
                        },
                    });
                }
            }
            if let Some(delta) = self.refined_delta.filter(|delta| delta.is_finite()) {
                let x = if self.irc {
                    0.
                } else {
                    self.coordinate(self.climbing)
                };
                markers.push(Marker {
                    sample: Sample { x, energy: delta },
                    label: "TS‡".into(),
                    side: Side::Above,
                    transition: true,
                    note: self.ts_note.clone(),
                    thumbnail: (self.thumbnails.len() > 1).then_some(1),
                    connector_from: None,
                    tooltip: None,
                });
            }
        }
        // Thumbnails are packed in coordinate order (R, TS, P), independent of
        // whether the refined saddle marker is available.
        markers.sort_by(|a, b| a.sample.x.total_cmp(&b.sample.x));
        Profile {
            samples: self
                .deltas
                .iter()
                .enumerate()
                .map(|(index, &energy)| Sample {
                    x: self.coordinate(index),
                    energy,
                })
                .collect(),
            overlay: self
                .neb_overlay
                .iter()
                .map(|&(x, energy)| Sample { x, energy })
                .collect(),
            markers,
            selected: self.selected,
            style: Style::Line,
            unit: self.unit,
            x_title: if self.irc {
                "IRC path length s (amu½·bohr)"
            } else {
                "Reaction coordinate"
            }
            .into(),
            x_ticks: self.irc,
            highlight_curve: self.irc,
            stale: self.stale,
        }
    }

    #[cfg(test)]
    fn x(&self, index: usize, bounds: Rectangle) -> f32 {
        self.profile().x(self.coordinate(index), bounds)
    }

    fn nearest(&self, x: f32, bounds: Rectangle) -> Option<usize> {
        self.profile().nearest(x, bounds)
    }

    #[cfg(test)]
    fn energy_bounds(&self) -> (f64, f64) {
        self.profile().energy_bounds()
    }

    fn refined_ts_marker(&self) -> Option<(f64, String)> {
        self.refined_delta
            .filter(|delta| delta.is_finite())
            .map(|delta| (delta, format!("TS‡ {}", self.unit.number(delta))))
    }

    fn axis_title(&self) -> String {
        format!("ΔE ({})", self.unit.label())
    }

    fn endpoint_marker(&self, branch: usize) -> Option<String> {
        if self.live {
            return None;
        }
        let label = self.endpoint_labels.get(branch)?;
        let traced = if branch == 0 {
            self.deltas.first()
        } else {
            self.deltas.last()
        };
        let energy = self
            .relaxed_deltas
            .and_then(|deltas| deltas.get(branch).copied())
            .or(traced.copied())?;
        Some(format!("{label} {}", self.unit.number(energy)))
    }

    fn accessible_name(&self) -> String {
        let profile = if self.live {
            "Live reaction path"
        } else if self.irc {
            "IRC"
        } else {
            "Reaction path"
        };
        let mut name = format!(
            "{profile} energy profile · {} {} · {}",
            self.deltas.len(),
            if self.irc || self.refinement {
                "points"
            } else {
                "images"
            },
            self.axis_title()
        );
        if self.irc {
            name.push_str(" · IRC path length s (amu½·bohr)");
            if self.endpoint_labels[0] == "R" {
                name.push_str(", reactant side negative");
            }
            if !self.neb_overlay.is_empty() {
                name.push_str(" · Gray dots show NEB images matched by arc length");
            }
            if self.relaxed_deltas.is_some() {
                name.push_str(
                    " · Dotted connectors show where the IRC end was relaxed to the minimum",
                );
            }
        }
        for branch in 0..2 {
            if let Some(marker) = self.endpoint_marker(branch) {
                name.push_str(&format!(" · {marker} {}", self.unit.label()));
            }
        }
        if let Some((_, marker)) = self.refined_ts_marker() {
            name.push_str(&format!(" · {marker} {}", self.unit.label()));
            if let Some(note) = &self.ts_note {
                name.push_str(&format!(" · {note}"));
            }
        }
        if let Some(delta) = self.selected.and_then(|index| self.deltas.get(index)) {
            name.push_str(&format!(
                " · Selected {}",
                selection_label(*delta, self.unit)
            ));
        }
        name
    }
}

impl canvas::Program<Message> for PathChart {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if self.irc
            && matches!(
                event,
                iced::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
            )
        {
            return Some(canvas::Action::request_redraw());
        }
        let iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else {
            return None;
        };
        let point = cursor.position_in(bounds).filter(|_| self.interactive)?;
        let image = if self.irc {
            self.profile().nearest_point(point, bounds)
        } else {
            self.nearest(point.x, bounds)
        }?;
        Some(
            canvas::Action::publish(Message::from(if self.irc {
                Action::IrcSeek(image)
            } else {
                Action::Image(image)
            }))
            .and_capture(),
        )
    }

    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.interactive && cursor.is_over(bounds) && !self.deltas.is_empty() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let profile = self.profile();
        let layout = profile.layout(bounds);
        profile.draw(&mut frame, theme, &layout);
        for model in &layout.models {
            if let Some(thumbnail) = self.thumbnails.get(model.thumbnail) {
                thumbnail.draw(
                    &mut frame,
                    model.bounds.center(),
                    model.bounds.size(),
                    theme,
                );
            }
        }
        profile.draw_hover(&mut frame, theme, &layout, cursor.position_in(bounds));
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;

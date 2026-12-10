//! The results palette's widgets: headline, key numbers, the stale banner,
//! the result tabs, and the footer with file sizes.
use super::super::level::Level;
use super::super::results::{self, View};
use super::super::tone::{Tone, line};
use super::super::ts::scheme::PathSource;
use super::super::{Action as XtbAction, Failed, ScfRetry, state};
use super::{Action, Shown};
use crate::app::icons::{Glyph, Icon};
use crate::app::inspector::card;
use crate::app::popover::popover;
use crate::app::workspace::{accessible_command, control, hover_hint, muted_text, panel};
use crate::app::{App, Message};
use iced::widget::{
    Column, Space, button, canvas, checkbox, column, container, responsive, row, scrollable, text,
    tooltip,
};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};

const FOOTER_LINE_HEIGHT: f32 = 32.;
const CONFORMER_FOOTER_WRAP_WIDTH: f32 = 900.;
/// Failure details and the previous result scroll within this height.
const DETAILS_HEIGHT: f32 = 150.;
const LABEL_WIDTH: f32 = 130.;

/// The selected tab can be absent from another molecule's result.
pub(super) fn effective_view(selected: View, available: &[View]) -> View {
    if available.contains(&selected) {
        selected
    } else {
        View::Summary
    }
}

impl App {
    /// "Orbitals along the path · TS path" when the shown arrow has both, so the other is one click away.
    pub(in crate::app::xtb) fn xtb_path_switch(
        &self,
        shown: &Shown<'_>,
    ) -> Option<Element<'static, Message>> {
        use super::super::ts;
        let result = &shown.stored.result;
        let scan_shown = ts::wh::is_scan(result);
        if !scan_shown && !ts::is_ts(result) {
            return None;
        }
        // The arrow as the palette judges the shown result, like the card does.
        let arrow = shown.arrow?;
        let search = self.xtb_ts_preferred(&self.xtb_arrow_pick(arrow, super::PathKind::Search)?);
        let scan = self.xtb_arrow_pick(arrow, super::PathKind::Scan)?;
        let choice = |id: &'static str,
                      name: &'static str,
                      label: &'static str,
                      target: std::sync::Arc<reshiki::qcdata::CalcResult>,
                      active: bool| {
            accessible_command(id, name, label)
                .padding([2, 6])
                .checked(active)
                .style(control(active))
                .on_press_maybe((!active).then(|| send(Action::Path(target))))
        };
        Some(
            row![
                choice(
                    "xtb-path-switch-scan",
                    "Show the orbitals along the path",
                    "Orbitals along the path",
                    scan,
                    scan_shown
                ),
                choice(
                    "xtb-path-switch-ts",
                    "Show the transition-state path",
                    "TS path",
                    search,
                    !scan_shown
                ),
            ]
            .spacing(1)
            .into(),
        )
    }
}

fn send(action: Action) -> Message {
    Message::Xtb(XtbAction::Palette(action))
}

fn header_command(
    id: &'static str,
    (icon, label, hint): (Icon, &'static str, &'static str),
    action: Action,
    expanded: Option<bool>,
    compact: bool,
) -> Element<'static, Message> {
    let content = row![
        canvas(Glyph(icon, true)).width(24).height(24),
        (!compact).then(|| text(label).size(12)),
    ]
    .spacing(2)
    .align_y(Alignment::Center);
    let mut button = reshiki::accessibility::button(id, hint, content)
        .padding([2, 5])
        .style(crate::appearance::secondary)
        .on_press(send(action));
    if let Some(expanded) = expanded {
        button = button.expanded(expanded);
    }
    hover_hint(button, hint, tooltip::Position::Bottom).into()
}

/// A checkbox whose label can change, such as "Keep full results (+84 KB)".
fn toggle<'a>(
    id: &'static str,
    label: String,
    checked: bool,
    action: Action,
    inspector: bool,
) -> reshiki::accessibility::Button<'a, Message> {
    let message = send(action);
    reshiki::accessibility::button(
        id,
        label.clone(),
        checkbox(checked)
            .label(label)
            .on_toggle({
                let message = message.clone();
                move |_| message.clone()
            })
            .size(14)
            .text_size(12)
            .text_wrapping(wrapping(inspector)),
    )
    .checked(checked)
    .on_press(message)
    .padding(0)
    .style(|theme: &Theme, _| button::Style {
        text_color: theme.palette().text,
        ..Default::default()
    })
}

fn wrapping(inspector: bool) -> text::Wrapping {
    if inspector {
        text::Wrapping::default()
    } else {
        text::Wrapping::None
    }
}

fn footer_note<'a>(note: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(note).size(11).style(muted_text).into()
}

/// Text in the palette: greyed while the result is stale.
fn greyed(stale: bool) -> impl Fn(&Theme) -> text::Style {
    move |theme| text::Style {
        color: Some(if stale {
            Color {
                a: 0.55,
                ..crate::appearance::muted(theme)
            }
        } else {
            theme.palette().text
        }),
    }
}

impl App {
    /// The bottom palette sits immediately above the window's status bar.
    pub(in crate::app) fn xtb_bottom_palette(&self) -> Option<Element<'_, Message>> {
        if self.xtb.dock.inspector {
            return None;
        }
        let (content, _) = self.xtb_palette_content(false)?;
        let collapsed = self.tab.xtb.palette.collapsed;
        let view = self.tab.xtb.palette.view;
        // The Path figure needs a taller budget for molecular thumbnails;
        // the middle still scrolls between the pinned header and footer.
        let height = if collapsed {
            Length::Shrink
        } else {
            let tall_uv_vis = view == View::UvVis
                && !self.compact_inspector()
                && self.xtb_uv_vis_stacks_in_dock();
            Length::Fixed(if tall_uv_vis {
                super::sizing::stacked_spectrum_dock_height(self.window_size.height)
            } else if view == View::Path || self.xtb_scheme_palette_visible() {
                super::sizing::path_dock_height(self.window_size.height)
            } else {
                super::sizing::dock_height(self.window_size.height)
            })
        };
        Some(
            container(card(
                container(content)
                    .padding(if collapsed { 0 } else { 10 })
                    .height(if collapsed {
                        Length::Shrink
                    } else {
                        Length::Fill
                    }),
            ))
            .id("xtb-results-bottom")
            .padding([if collapsed { 2 } else { 4 }, 6])
            .width(Length::Fill)
            .height(height)
            .style(panel)
            .into(),
        )
    }

    /// The inspector's palette with its pinned Path controls under it.
    #[cfg(test)]
    pub(in crate::app) fn xtb_inspector_palette(&self) -> Option<Element<'_, Message>> {
        self.xtb_inspector_palette_parts()
            .map(|(palette, pinned)| column![palette].extend(pinned).spacing(8).into())
    }

    /// Results use the same surface and padding as the other inspector cards.
    /// The Path tab's Play and slider come apart, for the inspector to pin.
    pub(in crate::app) fn xtb_inspector_palette_parts(
        &self,
    ) -> Option<(Element<'_, Message>, Option<Element<'_, Message>>)> {
        if !self.xtb.dock.inspector {
            return None;
        }
        self.xtb_palette_content(true)
            .map(|(content, pinned)| (card(container(content).padding(10)), pinned))
    }

    /// The palette, and in the inspector the Path tab's Play and slider,
    /// which the inspector pins below its scroll area.
    fn xtb_palette_content(
        &self,
        inspector: bool,
    ) -> Option<(Element<'_, Message>, Option<Element<'_, Message>>)> {
        if !self.tab.xtb.palette.open {
            return None;
        }
        let collapsed = self.tab.xtb.palette.collapsed && !inspector;
        if self.xtb_scheme_palette_visible() {
            let header = self.xtb_palette_header(
                "Reaction scheme".into(),
                vec![View::Path],
                View::Path,
                inspector,
            );
            return Some((
                if collapsed {
                    header
                } else {
                    let path = self.xtb_discovered_path(PathSource::Scheme, inspector);
                    let body = if inspector {
                        path
                    } else {
                        scrollable(path).height(Length::Fill).into()
                    };
                    column![header, body].spacing(8).into()
                },
                None,
            ));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(progress) = self.xtb_scan_progress() {
            let header = self.xtb_palette_header(
                "Orbitals along the path".into(),
                vec![View::Path],
                View::Path,
                inspector,
            );
            return Some((
                if collapsed {
                    header
                } else {
                    column![header, progress].spacing(8).into()
                },
                None,
            ));
        }
        let drawing_name = || {
            self.tab
                .path
                .as_deref()?
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
        };
        if let Some(live) = self.xtb_palette_live_ts() {
            let saved = live
                .request
                .display_title
                .as_deref()
                .unwrap_or(&live.request.context.title);
            let title = results::title(Some(results::single_reaction_title(saved)));
            let header = self.xtb_palette_header(title, vec![View::Path], View::Path, inspector);
            let progress = row![
                container(line(live.line(), Tone::Muted)).width(Length::Fill),
                accessible_command(
                    "xtb-path-cancel",
                    "Cancel transition-state search",
                    "Cancel"
                )
                .on_press(Message::Xtb(XtbAction::Cancel)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            return Some((
                if collapsed {
                    header
                } else {
                    let path = if live.energies.is_empty() {
                        line("Path appears after the first iteration", Tone::Muted)
                    } else {
                        let chart = self.xtb_ts_live_path(live);
                        if inspector {
                            chart
                        } else {
                            scrollable(chart).height(Length::Fill).into()
                        }
                    };
                    column![header, progress, path].spacing(8).into()
                },
                None,
            ));
        }
        if self.tab.xtb.palette.view == View::Reaction
            && let Some((arrow, level)) = self.tab.xtb.palette.reaction_energy
        {
            let mut views = vec![View::Reaction];
            if let Some((_, shown)) = self.xtb_palette_result() {
                views.extend(View::available(&shown.result));
            }
            let title = self.xtb_reaction_label(arrow).title();
            let header = self.xtb_palette_header(title, views, View::Reaction, inspector);
            return Some((
                if collapsed {
                    header
                } else {
                    let body = self.xtb_reaction_energy_results(arrow, level);
                    let body = if inspector {
                        body
                    } else {
                        scrollable(body).height(Length::Fill).into()
                    };
                    column![header, body].spacing(8).into()
                },
                None,
            ));
        }
        let shown = self.xtb_shown();
        let arrow = self.xtb_palette_arrow(shown.as_ref());
        let failed = self.xtb_palette_failure(arrow);
        let result_formula = || {
            shown
                .as_ref()
                .map(|shown| results::display_formula(&state::formula(&shown.frame.numbers)))
        };
        let name = if let Some(shown) = shown.as_ref().filter(|shown| shown.stale) {
            super::ts::saved_search(&shown.stored.result)
                .and_then(|search| search.context.as_ref())
                .map(|context| {
                    let ends = shown.stored.result.endpoints.map_or([None; 2], |ends| {
                        [ends.reactant, ends.product]
                            .map(|frame| self.tab.doc.science.frame(&frame).map(AsRef::as_ref))
                    });
                    results::display_saved_reaction_title(&context.title, ends)
                })
                .or_else(result_formula)
        } else {
            arrow
                .and_then(|arrow| self.xtb_reaction_label(arrow).distinct_title())
                .or_else(|| {
                    let shown = shown.as_ref()?;
                    let atoms: Vec<_> = shown.atoms.iter().flatten().copied().collect();
                    super::ts::card::molecule_name(&self.tab.doc, &atoms)
                        .or_else(|| self.xtb_existing_molecule_name(&atoms))
                        .map(str::to_owned)
                })
                .or_else(drawing_name)
                .or_else(result_formula)
        };
        let title = results::title(name.as_deref());
        if let Some(failed) = failed.filter(|failed| failed.ts().is_none() || shown.is_none()) {
            let views = self
                .tab
                .xtb
                .palette
                .reaction_energy
                .map_or_else(Vec::new, |_| vec![View::Reaction, View::Summary]);
            let header = self.xtb_palette_header(title, views, View::Summary, inspector);
            return Some((
                if collapsed {
                    header
                } else {
                    {
                        let card = column![self.xtb_failure_card(failed, inspector)]
                            .extend(self.xtb_previous_result(failed, inspector))
                            .spacing(8);
                        let card: Element<'_, Message> = if inspector {
                            card.into()
                        } else {
                            scrollable(card).height(Length::Fill).into()
                        };
                        column![header, card].spacing(8).into()
                    }
                },
                None,
            ));
        }
        let Some(shown) = shown else {
            if arrow.is_some() {
                return None;
            }
            let header = self.xtb_palette_header(title, vec![], View::Summary, inspector);
            return Some((
                if collapsed {
                    header
                } else {
                    column![
                        header,
                        line("No xTB result for the selected molecule yet.", Tone::Muted),
                    ]
                    .spacing(8)
                    .into()
                },
                None,
            ));
        };
        let palette = &self.tab.xtb.palette;
        let mut views = View::available(&shown.stored.result);
        if palette.reaction_energy.is_some() {
            views.insert(0, View::Reaction);
        }
        let view = effective_view(palette.view, &views);
        let header = self.xtb_palette_header(title, views, view, inspector);
        if collapsed {
            return Some((header, None));
        }

        // A failed rerun stays above the scrolling body, before its previous result.
        let mut dock = column![header].spacing(4);
        if let Some(switch) = self.xtb_path_switch(&shown) {
            dock = dock.push(switch);
        }
        if let Some(failed) = failed.filter(|failed| failed.ts().is_some()) {
            dock = dock.push(self.xtb_failure_card(failed, inspector));
            dock = dock.push(line(
                results::previous_result(&shown.stored.result),
                Tone::Muted,
            ));
        }
        let mut esp_model = None;
        if view == View::Summary {
            let placed = self.xtb_esp_placed(&shown);
            let progress = self.xtb_esp_progress();
            if progress.is_none() {
                esp_model = placed;
            }
            dock = dock
                .push(self.xtb_esp_button(&shown, placed.is_some(), inspector))
                .extend(progress);
        }
        let mut content = column![].spacing(4);
        if view != View::Path {
            content =
                content.push(text(results::headline(&shown.stored.result, shown.frame)).size(12));
        }
        // The Conformers table lists every energy; its rows need the room, as
        // the docked UV-Vis chart needs it for its axes.
        if !matches!(view, View::Conformers | View::Path) && (inspector || view != View::UvVis) {
            content = content.extend(key_tiles(&shown, inspector, false));
        }
        // Method caveat applies to xTB and ML potential results, not imported files.
        if view != View::Path
            && matches!(
                shown.stored.result.settings,
                reshiki::qcdata::Settings::Xtb(_)
            )
        {
            content = content.push(line(
                results::limitations(&shown.stored.result),
                Tone::Muted,
            ));
        }
        if shown.stale {
            content = content.push(self.xtb_stale_banner(&shown));
        }
        if let Some(warning) = results::warning(&shown.stored.result, shown.info) {
            content = content.push(alert(true, warning.into(), String::new(), vec![]));
        }
        if let Some(warning) =
            results::structure_warning(&shown.stored.result, shown.input, shown.frame)
        {
            content = content.push(alert(true, warning, String::new(), vec![]));
        }
        // Play and the slider never scroll away.
        let mut transport = None;
        let body = match view {
            View::Reaction | View::Summary => summary(&shown, inspector, false),
            View::Vibrations => self.xtb_vibrations(&shown, inspector),
            View::UvVis => self.xtb_uv_vis(&shown, inspector),
            View::Steps => self.xtb_steps(&shown, inspector),
            View::Orbitals => self.xtb_orbitals_tab(inspector),
            View::Conformers => self.xtb_conformers_tab(&shown, inspector),
            View::Path if self.xtb_single_path_for(&shown.stored.result) => {
                self.xtb_discovered_path(PathSource::Single, inspector)
            }
            View::Path if super::ts::wh::is_scan(&shown.stored.result) => {
                self.xtb_scan_path(&shown, inspector)
            }
            View::Path => {
                transport = self.xtb_irc_transport(&shown);
                self.xtb_ts_path(&shown, inspector)
            }
            View::Log => log(&shown, &shown.method(), self.appearance.energy_unit),
        };
        content = content.push(container(body).padding([6, 0]));
        let middle: Element<'_, Message> = if inspector {
            content.into()
        } else {
            scrollable(container(content).padding(iced::Padding::ZERO.right(12)))
                .id("xtb-results-body")
                .height(Length::Fill)
                .into()
        };
        let footer = if inspector {
            self.xtb_footer(&shown, view, None, esp_model)
        } else {
            responsive(move |size| self.xtb_footer(&shown, view, Some(size.width), esp_model))
                .height(Length::Shrink)
                .into()
        };
        if inspector {
            return Some((dock.push(middle).push(footer).into(), transport));
        }
        Some((
            dock.push(middle).extend(transport).push(footer).into(),
            None,
        ))
    }

    /// The result title, tabs with `view` chosen, and dock commands.
    pub(in crate::app::xtb) fn xtb_palette_header(
        &self,
        title: String,
        views: Vec<View>,
        view: View,
        inspector: bool,
    ) -> Element<'_, Message> {
        let compact = !inspector && self.tab.xtb.palette.collapsed;
        let has_tabs = !views.is_empty();
        let tabs = row(views.into_iter().map(|choice| {
            let active = choice == view;
            reshiki::accessibility::button(
                format!("xtb-results-{}", choice.name().to_lowercase()),
                format!("{} tab", choice.name()),
                text(choice.name()).size(12),
            )
            .padding([5, 10])
            .checked(active)
            .style(control(active))
            .on_press(send(Action::View(choice)))
            .into()
        }))
        .spacing(4);
        let dock = header_command(
            "xtb-results-dock",
            if inspector {
                (
                    Icon::DockBottom,
                    "Dock bottom",
                    "Dock the xTB results at the bottom",
                )
            } else {
                (
                    Icon::DockRight,
                    "Dock right",
                    "Dock the xTB results in the right inspector",
                )
            },
            Action::Dock,
            None,
            compact,
        );
        let mut actions = row([dock]).spacing(4);
        if !inspector {
            actions = actions.push(header_command(
                "xtb-results-collapse",
                if compact {
                    (Icon::ChevronUp, "Expand", "Expand the xTB results")
                } else {
                    (Icon::ChevronDown, "Collapse", "Collapse the xTB results")
                },
                Action::Collapse,
                Some(!compact),
                compact,
            ));
        }
        actions = actions.push(header_command(
            "xtb-results-close",
            (Icon::Close, "Close", "Close the xTB results"),
            Action::Close,
            None,
            compact,
        ));
        if compact {
            let title = container(text(title).size(13).wrapping(text::Wrapping::None))
                .width(Length::Fill)
                .clip(true);
            return row![title, has_tabs.then_some(tabs), actions]
                .spacing(6)
                .align_y(Alignment::Center)
                .into();
        }
        // The narrow inspector gives a long title, such as two IUPAC names, its own
        // full-width line below the commands, where it can wrap without overlap.
        let title = text(title)
            .size(13)
            .width(Length::Fill)
            .wrapping(text::Wrapping::WordOrGlyph);
        let heading: Element<'_, Message> = if inspector {
            column![
                row![Space::new().width(Length::Fill), actions].align_y(Alignment::Center),
                title
            ]
            .spacing(4)
            .into()
        } else {
            row![title, actions]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
        };
        column![heading]
            .extend(has_tabs.then(|| tabs.wrap().vertical_spacing(4).into()))
            .spacing(6)
            .into()
    }

    fn xtb_reaction_energy_results(
        &self,
        arrow: u64,
        level: Option<Level>,
    ) -> Element<'_, Message> {
        let unit = self.appearance.energy_unit;
        let numbers = |energy, gibbs: Option<f64>, stale| {
            row![
                text(format!("ΔE {}", unit.format(energy)))
                    .size(22)
                    .style(greyed(stale)),
                gibbs.map(|gibbs| text(format!("ΔG {}", unit.format(gibbs)))
                    .size(22)
                    .style(greyed(stale))),
            ]
            .spacing(18)
            .wrap()
            .vertical_spacing(6)
        };
        let Some((species, inputs, totals)) =
            level.and_then(|level| self.xtb_reaction_energy_for_dock(arrow, level))
        else {
            if let Some((shown, energy)) = self.xtb_palette_path_energy(arrow) {
                let result = &shown.stored.result;
                return column![]
                    .push(shown.stale.then(|| self.xtb_stale_banner(&shown)))
                    .push(numbers(
                        energy,
                        super::ts::view::reaction_gibbs_kcal(result),
                        shown.stale,
                    ))
                    .push(line(
                        format!(
                            "{} · {}",
                            super::ts::view::method_name(result),
                            results::solvent(result),
                        ),
                        Tone::Muted,
                    ))
                    .spacing(6)
                    .into();
            }
            let message = level.map_or_else(
                || "Calculate again for current reaction energies.".into(),
                |level| {
                    format!(
                        "No current reaction energy at {}. Calculate again for current energies.",
                        level.label()
                    )
                },
            );
            return line(message, Tone::Muted);
        };
        let mut rows = column![
            numbers(totals.energy, totals.gibbs, false),
            line(totals.level.label(), Tone::Muted)
        ]
        .spacing(6);
        for (index, (species, input)) in species.iter().zip(inputs).enumerate() {
            let Some(frame) = input.frame(&self.tab.doc) else {
                continue;
            };
            let formula = state::formula(&frame.numbers);
            let role = if species.product {
                "Product"
            } else {
                "Reactant"
            };
            let name = if species.coefficient > 1 {
                format!("{role} · {} × {formula}", species.coefficient)
            } else {
                format!("{role} · {formula}")
            };
            let energy = input.result().energy_hartree.map_or_else(
                || "Energy unavailable".into(),
                |energy| format!("{energy:.6} Eh"),
            );
            let values = row![
                text(name.clone()).size(13).width(Length::Fill),
                text(energy.clone()).size(13)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let can_open = input.attachment().is_some();
            rows = rows.push(if can_open {
                reshiki::accessibility::button(
                    format!("xtb-reaction-species-{index}"),
                    format!("Show {name}, {energy}"),
                    values,
                )
                .padding([5, 8])
                .width(Length::Fill)
                .style(crate::app::workspace::control(false))
                .on_press(send(Action::ReactionSpecies(arrow, index)))
                .into()
            } else {
                Element::from(container(values).padding([5, 8]))
            });
        }
        rows.into()
    }

    /// The last run's failure and the actions available for it.
    fn xtb_failure_card(&self, failed: &Failed, inspector: bool) -> Element<'_, Message> {
        let retry = self.xtb_can_retry(failed);
        let (title, detail) = failed.explain(retry);
        let button = |id: &'static str, name: &'static str, label: &'static str, action| {
            reshiki::accessibility::button(id, name, text(label).size(12))
                .padding([6, 12])
                .style(crate::appearance::secondary)
                .on_press(Message::Xtb(action))
                .into()
        };
        let actions = match failed.failure.reason() {
            state::Failure::Scf(_) if retry => {
                let mut actions = vec![];
                for (retry, id, label) in [
                    (
                        ScfRetry::Iterations,
                        "xtb-retry-500",
                        "Retry with 500 SCF iterations",
                    ),
                    (ScfRetry::ForceField, "xtb-retry-gfn-ff", "Try GFN-FF"),
                ] {
                    if failed.supports_scf_retry(retry) {
                        actions.push(button(id, label, label, XtbAction::RetryScf(retry)));
                    }
                }
                if failed.scf_iteration_limit().is_some() {
                    actions.push(button(
                        "xtb-reset-retry",
                        "Reset Max SCF iterations to 250 and retry",
                        "Reset to 250 and retry",
                        XtbAction::ResetRetry,
                    ));
                }
                if failed
                    .request
                    .as_ref()
                    .is_some_and(|r| r.ts.is_none() && r.config.hotter().is_some())
                {
                    actions.push(button(
                        "xtb-retry-hot",
                        "Retry at electronic temperature 1000 K",
                        "Retry at 1000 K",
                        XtbAction::Retry,
                    ));
                }
                actions
            }
            state::Failure::Crashed { .. } => {
                let mut actions = vec![];
                if retry {
                    actions.push(button(
                        "xtb-run-again",
                        "Run the calculation again",
                        "Run again",
                        XtbAction::RunAgain,
                    ));
                }
                actions.push(button(
                    "xtb-copy-details",
                    "Copy the calculation details",
                    "Copy details",
                    XtbAction::CopyDetails,
                ));
                actions
            }
            _ => vec![],
        };
        let card = alert(false, title, detail, actions);
        if inspector {
            card
        } else {
            container(
                scrollable(card)
                    .id("xtb-failure-body")
                    .height(Length::Shrink),
            )
            .max_height(DETAILS_HEIGHT)
            .into()
        }
    }

    /// A failed run leaves the previous result available as a read-only summary.
    fn xtb_previous_result(
        &self,
        failed: &Failed,
        inspector: bool,
    ) -> Option<Element<'_, Message>> {
        let shown = self.xtb_last_successful(failed)?;
        let expanded = self.tab.xtb.palette.previous;
        let mut label = "Last successful run".to_owned();
        if let Some(finished) = results::finished_local(&shown.stored.result) {
            label.push_str(&format!(" · {}", finished.format("%-d %b %Y %H:%M")));
        }
        let mut previous = column![
            crate::app::workspace::disclosure("xtb-results-previous", label, expanded)
                .on_press(send(Action::Previous))
        ]
        .spacing(6);
        if expanded {
            let body = column![
                text(results::headline(&shown.stored.result, shown.frame))
                    .size(12)
                    .style(greyed(true))
            ]
            .extend(key_tiles(&shown, inspector, true))
            .push(summary(&shown, inspector, true))
            .spacing(6);
            previous = if inspector {
                previous.push(body)
            } else {
                previous.push(container(scrollable(body)).max_height(DETAILS_HEIGHT))
            };
        }
        Some(previous.into())
    }

    /// The newest converged result for the molecule whose run failed.
    fn xtb_last_successful(&self, failed: &Failed) -> Option<Shown<'_>> {
        if failed.ts().is_some() {
            return None;
        }
        let target = failed.atoms.iter().copied().collect();
        let entry = self
            .tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .rev()
            .find(|(_, stored)| {
                matches!(stored.result.status, reshiki::qcdata::Status::Converged)
                    && !super::ts::is_ts(&stored.result)
                    && self.xtb_result_belongs(stored, &target)
            })?;
        self.xtb_result(entry)
    }

    fn xtb_stale_banner(&self, shown: &Shown<'_>) -> Element<'_, Message> {
        let (message, action): (String, Element<'_, Message>) = match &self.tab.xtb.run {
            _ if super::ts::not_verified(&shown.stored.result) => (
                "Reaction freshness not verified. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            _ if super::ts::is_ts(&shown.stored.result) => (
                "The reaction changed after this search. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            Some(run) => (
                format!(
                    "Recalculating with the same settings · {}",
                    run.launch.as_ref().map_or_else(
                        || {
                            run.model_stage
                                .as_deref()
                                .unwrap_or("making the 3D model first (MMFF94s)")
                                .to_owned()
                        },
                        |_| run.progress.line(run.config.task, run.seconds())
                    )
                ),
                accessible_command("xtb-results-cancel", "Cancel the calculation", "Cancel")
                    .on_press(Message::Xtb(XtbAction::Cancel))
                    .into(),
            ),
            // Builds without the engine show stored results only, and the
            // card cannot repeat every stored calculation.
            None if !super::super::available() || !shown.repeatable() => (
                "The molecule changed after this calculation. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            None => (
                "The molecule changed after this calculation. Results are kept, greyed.".into(),
                reshiki::accessibility::button(
                    "xtb-results-recalculate",
                    "Recalculate xTB, rebuilding the 3D model first",
                    text("Recalculate (rebuilds the 3D model)").size(12),
                )
                .padding([6, 12])
                .style(crate::appearance::secondary)
                .on_press(send(Action::Recalculate))
                .into(),
            ),
        };
        container(
            row![text(message).size(12).width(Length::Fill), action,]
                .spacing(12)
                .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let warning = theme.palette().warning;
            container::Style {
                background: Some(Color { a: 0.12, ..warning }.into()),
                border: iced::Border {
                    color: warning,
                    width: 1.,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }
        })
        .into()
    }

    fn xtb_steps<'a>(&'a self, shown: &Shown<'a>, inspector: bool) -> Element<'a, Message> {
        let energies = results::energies(&shown.stored.result).to_vec();
        let last = energies.len().saturating_sub(1);
        let selected = self.xtb_step();
        // Steps preview only between runs: a run owns the model preview.
        let live = !shown.stale && self.tab.xtb.run.is_none();
        // Without a preview, the list marks the step the model shows (the
        // last one unless another step was used).
        let shows = (live && selected.is_none())
            .then(|| self.xtb_model_step(shown))
            .flatten();
        let chart = canvas(StepChart {
            energies: energies.clone(),
            selected: selected.or(shows).unwrap_or(last),
            live,
        })
        .width(if inspector {
            Length::Fill
        } else {
            Length::Fixed(420.)
        })
        .height(140.);
        let list = Column::with_children(energies.iter().enumerate().map(|(index, energy)| {
            let delta = index
                .checked_sub(1)
                .and_then(|before| energies.get(before))
                .map_or_else(
                    || "start".into(),
                    |before| state::scientific(energy - before),
                );
            let active = selected.or(shows).unwrap_or(last) == index;
            reshiki::accessibility::button(
                format!("xtb-step-{index}"),
                format!("Step {index}"),
                row![
                    text(format!("Step {index}")).size(12).width(70),
                    text(format!("{} Eh", state::signed(*energy, 6)))
                        .size(12)
                        .width(Length::Fill),
                    text(delta).size(11).style(muted_text),
                ]
                .spacing(8),
            )
            .padding([3, 8])
            .width(Length::Fill)
            .checked(active)
            .style(control(active))
            .on_press_maybe(live.then(|| send(Action::Step(index))))
            .into()
        }))
        .spacing(1);
        let palette = &self.tab.xtb.palette;
        let index = selected.or(shows).unwrap_or(last);
        let mut side = column![text(format!("Step {index} of {last}")).size(12)].spacing(6);
        // The stereo question belongs to the current preview.
        if palette.confirm.is_empty() || selected.is_none() {
            // Any step the model does not show already, the last one too
            // after another step was used.
            let usable = live
                && self.xtb_step_preview().is_some()
                && shown.step_positions(index).is_some_and(|positions| {
                    !super::super::model_shows(&self.tab.doc, shown.atoms, &positions)
                });
            side = side.push(
                reshiki::accessibility::button(
                    "xtb-use-step",
                    "Use this geometry",
                    text("Use this geometry").size(12),
                )
                .padding([6, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(usable.then(|| send(Action::UseStep))),
            );
            if selected.is_some() {
                side = side.push(
                    accessible_command(
                        "xtb-step-back",
                        "Show the result's geometry again",
                        "Back to result",
                    )
                    .on_press(send(Action::StepBack)),
                );
            }
            side = side.push(line(
                if live {
                    "Click a step to preview it on the 3D model. Esc returns to the result."
                } else {
                    "Recalculate to preview steps."
                },
                Tone::Muted,
            ));
        } else {
            for reason in &palette.confirm {
                side = side.push(text(reason.clone()).size(12));
            }
            side = side.push(
                row![
                    reshiki::accessibility::button(
                        "xtb-use-step-anyway",
                        "Use this geometry anyway",
                        text("Use anyway").size(12),
                    )
                    .padding([6, 12])
                    .style(crate::appearance::primary)
                    .on_press(send(Action::UseStepAnyway)),
                    accessible_command("xtb-keep-model", "Keep the 3D model", "Keep model")
                        .on_press(send(Action::KeepModel)),
                ]
                .spacing(8),
            );
        }
        if inspector {
            return column![chart, list, side].spacing(10).into();
        }
        row![
            chart,
            container(list).width(Length::FillPortion(3)),
            container(side).width(Length::FillPortion(2)),
        ]
        .spacing(16)
        .into()
    }

    fn xtb_esp_button(
        &self,
        shown: &Shown<'_>,
        placed: bool,
        inspector: bool,
    ) -> Element<'static, Message> {
        let label = if placed {
            "Remove ESP surface"
        } else {
            "ESP surface"
        };
        let problem = if placed {
            None
        } else {
            self.xtb_esp_target(shown).err()
        };
        let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
        let button = reshiki::accessibility::button(
            "xtb-esp-surface",
            label,
            text(label).size(12).wrapping(wrapping(inspector)),
        )
        .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
        .style(crate::appearance::outline)
        .on_press_maybe(
            (enabled && problem.is_none())
                .then(|| super::super::esp::send(super::super::esp::Action::Toggle)),
        );
        if let Some(problem) = problem {
            hover_hint(
                button.value(problem.clone()),
                problem,
                tooltip::Position::Bottom,
            )
            .into()
        } else {
            button.into()
        }
    }

    fn xtb_footer<'a>(
        &'a self,
        shown: &Shown<'a>,
        view: View,
        bottom_width: Option<f32>,
        esp_model: Option<usize>,
    ) -> Element<'a, Message> {
        let inspector = bottom_width.is_none();
        let mut actions = row![].spacing(10).align_y(Alignment::Center);
        let command = |id, name, label| {
            reshiki::accessibility::button(
                id,
                name,
                text(label).size(12).wrapping(wrapping(inspector)),
            )
            .padding([7, 9])
            .style(control(false))
        };
        match view {
            View::Reaction => {}
            View::Summary => {
                actions = actions
                    .push(
                        command("xtb-copy-methods", "Copy methods text", "Copy methods text")
                            .on_press(send(Action::CopyMethods)),
                    )
                    .push(
                        command("xtb-copy-table", "Copy the results table", "Copy table")
                            .on_press(send(Action::CopyTable)),
                    )
                    .push(
                        command(
                            "xtb-export-table",
                            "Export the results table as TSV",
                            "Export…",
                        )
                        .on_press(send(Action::Export)),
                    )
                    .push(toggle(
                        "xtb-labels",
                        "Show charges (on screen only)".into(),
                        self.tab.xtb.palette.labels,
                        Action::Labels(!self.tab.xtb.palette.labels),
                        inspector,
                    ))
                    .push(
                        command(
                            "xtb-place-charges",
                            "Place the partial charges in the drawing as atom labels",
                            "Place partial charges",
                        )
                        .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
                        .style(crate::appearance::outline)
                        .on_press_maybe(
                            (!shown.stale && !shown.stored.result.charges.is_empty())
                                .then(|| send(Action::PlaceCharges)),
                        ),
                    );
            }
            View::UvVis | View::Vibrations | View::Steps | View::Orbitals => {}
            View::Conformers => {
                actions = actions.push(super::super::conformers::footer(&shown.stored.result));
            }
            View::Path if !inspector && !super::ts::wh::is_scan(&shown.stored.result) => {
                actions = actions.push(self.xtb_profile_controls(shown))
            }
            View::Path => {}
            View::Log => {
                actions = actions.push(
                    command("xtb-copy-log", "Copy the log", "Copy").on_press(send(Action::CopyLog)),
                );
            }
        }
        let esp_controls = esp_model.and_then(|index| {
            let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
            let controls = self.cube_controls(index, enabled, true)?;
            Some(if inspector {
                controls
            } else {
                container(scrollable(controls).height(Length::Shrink))
                    .max_height(DETAILS_HEIGHT)
                    .into()
            })
        });
        let (saved, extra) = self.xtb_sizes(shown);
        let keep = shown.stored.keep_full;
        let storage = match view {
            View::Vibrations => {
                "Normal modes are recomputed when shown. Frequencies, intensities and thermochemistry stay in the file."
            }
            View::Steps => {
                "Keep full results to save every step. Otherwise, the file keeps the first and last steps."
            }
            View::Orbitals => match shown.stored.result.settings {
                reshiki::qcdata::Settings::Xtb(_) => {
                    "Orbitals are recomputed when shown. Placed orbitals stay in the drawing."
                }
                reshiki::qcdata::Settings::Imported { .. } => {
                    "Placed orbitals stay in the drawing. Keep full results to retain the orbital data from the imported file."
                }
            },
            View::Conformers => "Up to 32 ranked conformers stay in the file as compact frames.",
            _ => "Keep the complete calculation data in the drawing file.",
        };
        let mut storage_details = format!("{storage}\nSaved in file: {}", results::size(saved));
        if extra > 0 {
            storage_details.push_str(" · Keep full adds +");
            storage_details.push_str(&results::size(extra));
        }
        let toggle = hover_hint(
            toggle(
                "xtb-keep-full",
                "Keep full results in this file".into(),
                keep,
                Action::KeepFull(!keep),
                inspector,
            )
            .value(storage_details.clone()),
            storage_details.clone(),
            tooltip::Position::Top,
        );
        let expanded = self.tab.xtb.palette.storage_details;
        let details = accessible_command("xtb-storage-details", "Storage details", "Details")
            .padding([2, 6])
            .expanded(expanded)
            .on_press(send(Action::StorageDetails(!expanded)));
        let popup = expanded.then(|| {
            container(text(storage_details).size(12))
                .width(260)
                .padding(10)
                .style(crate::app::color_popover::surface)
                .into()
        });
        let details =
            Element::new(popover(details, popup, send(Action::StorageDetails(false))).align_end());
        let sizes = row![toggle, details].spacing(8).align_y(Alignment::Center);
        let note = shown.stored.result.omitted_bytes.map(|bytes| {
            // Imported results whose heavy data did not fit; the import lane
            // adds the source file and the reopen action here.
            footer_note(format!("Not saved in the file ({}).", results::size(bytes)))
        });
        let Some(width) = bottom_width else {
            return column![actions.wrap()]
                .spacing(6)
                .extend(esp_controls)
                .push(sizes)
                .extend(note)
                .into();
        };
        // Reserve space for the wrapping Summary and Conformers commands on every tab.
        let wraps = width < 760.
            || (shown.stored.result.task == reshiki::qcdata::Task::Conformers
                && width < CONFORMER_FOOTER_WRAP_WIDTH);
        let action_height = if wraps && view != View::Path {
            2. * FOOTER_LINE_HEIGHT + 4.
        } else {
            FOOTER_LINE_HEIGHT
        };
        let main = column![
            container(actions.wrap().vertical_spacing(4))
                .width(Length::Fill)
                .center_y(action_height)
                .clip(true),
        ]
        .extend(esp_controls)
        .push(
            container(sizes)
                .width(Length::Fill)
                .padding([2, 0])
                .clip(true),
        )
        .spacing(4);
        column![main]
            .extend(note.map(|note| container(note).clip(true).into()))
            .into()
    }
}

#[cfg(test)]
#[path = "failure_tests.rs"]
mod failure_tests;

/// An inline card with a round "!" icon: red for an error, amber for a
/// warning. The status bar repeats an error's sentence.
pub(in crate::app::xtb) fn alert<'a>(
    warning: bool,
    title: String,
    detail: String,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let icon = container(text("!").size(12).center())
        .width(20)
        .height(20)
        .center(20)
        .style(move |theme: &Theme| {
            let tone = if warning {
                theme.palette().warning
            } else {
                theme.palette().danger
            };
            container::Style {
                background: Some(tone.into()),
                text_color: Some(Color::WHITE),
                border: iced::Border {
                    radius: 10.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        });
    let mut words = column![text(title).size(12)].spacing(2);
    if !actions.is_empty() {
        words = words.push(row(actions).spacing(8).wrap().vertical_spacing(4));
    }
    if !detail.is_empty() {
        words = words.push(line(detail, Tone::Muted));
    }
    let content = row![icon, words.width(Length::Fill)]
        .spacing(10)
        .align_y(if warning {
            Alignment::Center
        } else {
            Alignment::Start
        });
    let card = container(content)
        .padding([8, 10])
        .width(Length::Fill)
        .style(move |theme: &Theme| {
            let tone = if warning {
                theme.palette().warning
            } else {
                theme.palette().danger
            };
            container::Style {
                background: Some(Color { a: 0.08, ..tone }.into()),
                border: iced::Border {
                    color: Color { a: 0.6, ..tone },
                    width: 1.,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }
        });
    card.into()
}

/// Small tiles for the numbers available in this result.
fn key_tiles<'a>(
    shown: &Shown<'a>,
    inspector: bool,
    previous: bool,
) -> Option<Element<'a, Message>> {
    let numbers = results::key_numbers(&shown.stored.result, shown.info);
    if numbers.is_empty() {
        return None;
    }
    let stale = shown.stale || previous;
    let tiles = row(numbers.into_iter().map(|(label, value)| {
        container(
            text(format!("{label} {value}"))
                .size(12)
                .style(greyed(stale)),
        )
        .padding([4, 8])
        .style(panel)
        .into()
    }))
    .spacing(6);
    Some(if inspector {
        tiles.wrap().vertical_spacing(4).into()
    } else {
        tiles.into()
    })
}

/// Label and value rows: two columns at the bottom, one in the inspector.
fn summary<'a>(shown: &Shown<'a>, inspector: bool, previous: bool) -> Element<'a, Message> {
    let rows = results::summary_grid_rows(&shown.stored.result, shown.input, shown.frame);
    let label_width = if inspector { 104. } else { LABEL_WIDTH };
    let column_of = |rows: &[(String, String)]| {
        Column::with_children(rows.iter().map(|(label, content)| {
            row![
                text(label.clone())
                    .size(12)
                    .style(move |theme| if previous {
                        greyed(true)(theme)
                    } else {
                        muted_text(theme)
                    })
                    .width(label_width),
                text(content.clone())
                    .size(12)
                    .width(Length::Fill)
                    .style(greyed(shown.stale || previous)),
            ]
            .spacing(8)
            .into()
        }))
        .spacing(6)
        .width(Length::Fill)
    };
    let tables = (!previous).then(|| tables(shown, inspector)).flatten();
    if inspector {
        let mut body = column![column_of(&rows)].spacing(12);
        if let Some(tables) = tables {
            body = body.push(tables);
        }
        return body.into();
    }
    let (left, right) = rows.split_at(rows.len().div_ceil(2));
    let mut body = row![column_of(left), column_of(right)].spacing(24);
    if let Some(tables) = tables {
        body = body.push(tables);
    }
    body.into()
}

/// Bond orders and orbital levels as small two-column tables.
fn tables<'a>(shown: &Shown<'a>, inspector: bool) -> Option<Element<'a, Message>> {
    let result = &shown.stored.result;
    let table = |title: &'static str,
                 rows: Vec<(String, String)>,
                 bonds: Vec<[u32; 2]>|
     -> Element<'a, Message> {
        let mut table = column![text(title).size(12).style(muted_text)].spacing(4);
        for (index, (name, value)) in rows.into_iter().enumerate() {
            let line = row![
                text(name).size(12).width(72).style(greyed(shown.stale)),
                text(value).size(12).style(greyed(shown.stale)),
            ]
            .spacing(8);
            let line: Element<'a, Message> = match bonds.get(index) {
                Some(&pair) => super::hover::row(line, super::BondHover::new(shown, pair)),
                None => line.into(),
            };
            table = table.push(line);
        }
        table.width(Length::Shrink).into()
    };
    let bonds = results::bond_orders(result, shown.frame);
    let levels: Vec<_> = results::levels(result)
        .into_iter()
        .map(|(name, ev)| (name, format!("{} eV", state::signed(ev, 2))))
        .collect();
    if bonds.is_empty() && levels.is_empty() {
        return None;
    }
    let mut both = row![].spacing(24);
    if !bonds.is_empty() {
        let pairs = results::displayed_bond_orders(result)
            .map(|bond| [bond.a, bond.b])
            .collect();
        both = both.push(table("Bond orders (≥ 0.1)", bonds, pairs));
    }
    if !levels.is_empty() {
        both = both.push(table("Orbital levels", levels, vec![]));
    }
    Some(if inspector {
        both.wrap().vertical_spacing(10).into()
    } else {
        both.into()
    })
}

fn log<'a>(
    shown: &Shown<'a>,
    method: &str,
    unit: super::super::EnergyUnit,
) -> Element<'a, Message> {
    let log = results::log_with_ts(
        &shown.stored.result,
        shown.input,
        shown.frame,
        shown.info,
        method,
        shown.ts,
        unit,
    );
    text(log)
        .size(11)
        .font(iced::Font::MONOSPACE)
        .width(Length::Fill)
        .style(greyed(shown.stale))
        .into()
}

/// Energy against step; a click previews the nearest step.
struct StepChart {
    energies: Vec<f64>,
    selected: usize,
    live: bool,
}

impl StepChart {
    const LEFT: f32 = 70.;
    const TOP: f32 = 14.;
    const BOTTOM: f32 = 36.;

    fn x(&self, index: usize, bounds: Rectangle) -> f32 {
        let span = (bounds.width - Self::LEFT - 10.).max(1.);
        Self::LEFT + span * index as f32 / self.energies.len().saturating_sub(1).max(1) as f32
    }

    fn y(energy: f64, bounds: Rectangle, lo: f64, hi: f64) -> f32 {
        let height = bounds.height - Self::TOP - Self::BOTTOM;
        Self::TOP + 4. + ((hi - energy) / (hi - lo).max(1e-9)) as f32 * (height - 8.)
    }

    fn ticks(&self) -> Vec<usize> {
        let last = self.energies.len().saturating_sub(1);
        let mut ticks = vec![0, last / 2, last];
        ticks.dedup();
        ticks
    }

    fn axis_labels(
        &self,
        theme: &Theme,
        bounds: Rectangle,
        lo: f64,
        hi: f64,
    ) -> (canvas::Text, Vec<canvas::Text>) {
        let color = Color {
            a: 0.75,
            ..theme.palette().text
        };
        let mut labels = [hi, lo]
            .into_iter()
            .map(|energy| canvas::Text {
                content: state::signed(energy, 5),
                position: Point::new(Self::LEFT - 4., Self::y(energy, bounds, lo, hi) - 6.),
                color,
                size: 10.into(),
                align_x: iced::alignment::Horizontal::Right.into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        labels.extend(self.ticks().into_iter().map(|index| canvas::Text {
            content: index.to_string(),
            position: Point::new(self.x(index, bounds), bounds.height - Self::BOTTOM + 4.),
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        }));
        labels.push(canvas::Text {
            content: "Optimization step".into(),
            position: Point::new(
                Self::LEFT + (bounds.width - Self::LEFT - 10.) / 2.,
                bounds.height - 12.,
            ),
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        });
        let y_title = canvas::Text {
            content: "Energy (Eh)".into(),
            position: Point::ORIGIN,
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        };
        (y_title, labels)
    }
}

impl canvas::Program<Message> for StepChart {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else {
            return None;
        };
        let point = cursor.position_in(bounds).filter(|_| self.live)?;
        let nearest = (0..self.energies.len()).min_by(|&a, &b| {
            (self.x(a, bounds) - point.x)
                .abs()
                .total_cmp(&(self.x(b, bounds) - point.x).abs())
        })?;
        Some(canvas::Action::publish(send(Action::Step(nearest))).and_capture())
    }

    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.live && cursor.is_over(bounds) {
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
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let muted = crate::appearance::muted(theme);
        let ink = if self.live {
            theme.palette().text
        } else {
            muted
        };
        let accent = theme.palette().primary;
        let height = bounds.height - Self::TOP - Self::BOTTOM;
        let width = bounds.width - Self::LEFT - 10.;
        frame.stroke(
            &canvas::Path::rectangle(
                Point::new(Self::LEFT, Self::TOP),
                iced::Size::new(width, height),
            ),
            canvas::Stroke::default()
                .with_color(Color { a: 0.4, ..muted })
                .with_width(1.),
        );
        let (lo, hi) = self
            .energies
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
                (lo.min(*e), hi.max(*e))
            });
        let y = |energy| Self::y(energy, bounds, lo, hi);
        let points: Vec<Point> = self
            .energies
            .iter()
            .enumerate()
            .map(|(index, e)| Point::new(self.x(index, bounds), y(*e)))
            .collect();
        frame.stroke(
            &canvas::Path::new(|path| {
                for (index, point) in points.iter().enumerate() {
                    if index == 0 {
                        path.move_to(*point);
                    } else {
                        path.line_to(*point);
                    }
                }
            }),
            canvas::Stroke::default().with_color(ink).with_width(1.4),
        );
        for (index, point) in points.iter().enumerate() {
            let chosen = index == self.selected;
            let dot = canvas::Path::circle(*point, if chosen { 4.5 } else { 2.5 });
            frame.fill(&dot, if chosen && self.live { accent } else { ink });
        }
        for index in self.ticks() {
            let x = self.x(index, bounds);
            frame.stroke(
                &canvas::Path::line(
                    Point::new(x, bounds.height - Self::BOTTOM),
                    Point::new(x, bounds.height - Self::BOTTOM + 3.),
                ),
                canvas::Stroke::default()
                    .with_color(Color { a: 0.4, ..muted })
                    .with_width(1.),
            );
        }
        let (y_title, labels) = self.axis_labels(theme, bounds, lo, hi);
        frame.with_save(|frame| {
            frame.translate(iced::Vector::new(1., Self::TOP + height / 2.));
            frame.rotate(-std::f32::consts::FRAC_PI_2);
            frame.fill_text(y_title);
        });
        for label in labels {
            frame.fill_text(label);
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod chart_tests {
    use super::*;

    #[test]
    fn step_axes_name_both_axes_and_use_theme_text_for_every_label() {
        let chart = StepChart {
            energies: vec![-20., -20.01, -20.012],
            selected: 2,
            live: true,
        };
        let bounds = Rectangle::with_size(iced::Size::new(420., 140.));
        for theme in [Theme::Light, Theme::Dark] {
            let (y_title, mut labels) = chart.axis_labels(&theme, bounds, -20.012, -20.);
            labels.push(y_title);
            for expected in ["Energy (Eh)", "Optimization step", "0", "1", "2"] {
                assert!(labels.iter().any(|label| label.content == expected));
            }
            for label in labels {
                assert_eq!(
                    label.color,
                    Color {
                        a: 0.75,
                        ..theme.palette().text
                    }
                );
                assert!(label.position.y >= 0. && label.position.y <= bounds.height - 10.);
            }
        }
    }
}

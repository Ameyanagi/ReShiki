//! The calculation results palette's widgets: the header with its tabs, the
//! Summary's key numbers, the stale banner, and the footer with file sizes.
use super::super::level::Level;
use super::super::results::{self, View};
use super::super::tone::{Tone, line};
use super::super::ts::scheme::PathSource;
use super::super::{Action as XtbAction, Failed, ScfRetry, state};
use super::{Action, Shown};
use crate::app::icons::{Glyph, Icon};
use crate::app::inspector::card;
use crate::app::popover::popover;
use crate::app::widgets::{Fit, Segment, track};
use crate::app::workspace::{accessible_command, control, hover_hint, muted_text, panel};
use crate::app::{App, Message};
use iced::widget::{
    Column, Row, Space, button, canvas, checkbox, column, container, responsive, row, scrollable,
    text, tooltip,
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
                .on_press_maybe((!active).then(|| Action::Path(target).into()))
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

message_from!(Action, |action| Message::Xtb(XtbAction::Palette(action)));

/// An icon-only dock command: `label` is its tooltip, `name` its accessible name.
fn header_command(
    id: &'static str,
    (icon, label, name): (Icon, &'static str, &'static str),
    action: Action,
    expanded: Option<bool>,
) -> Element<'static, Message> {
    let mut button =
        reshiki::accessibility::button(id, name, canvas(Glyph(icon, true)).width(24).height(24))
            .padding([2, 5])
            .style(crate::appearance::secondary)
            .on_press(action.into());
    if let Some(expanded) = expanded {
        button = button.expanded(expanded);
    }
    hover_hint(button, label, tooltip::Position::Bottom).into()
}

/// The result tabs in one recessed track, wrapping inside it when narrow.
fn result_tabs(views: Vec<View>, view: View) -> Element<'static, Message> {
    track(
        Row::with_children(views.into_iter().map(|choice| {
            Segment::new(
                format!("xtb-results-{}", choice.name().to_lowercase()),
                choice.name(),
                choice == view,
                Some(Action::View(choice).into()),
            )
            .name(format!("{} tab", choice.name()))
            .view(Fit::Dense)
        }))
        .spacing(2)
        .wrap()
        .vertical_spacing(2),
        Fit::Compact,
    )
}

/// The outcome and method under the title; the semi-empirical caveat waits
/// behind a small "i" badge, which Tab reaches and Enter opens.
fn subtitle<'a>(shown: &Shown<'_>, caveat: Option<String>, open: bool) -> Element<'a, Message> {
    let headline = text(results::headline(&shown.stored.result, shown.frame))
        .size(12)
        .style(muted_text)
        .width(Length::Fill)
        .wrapping(text::Wrapping::WordOrGlyph);
    row![headline]
        .push(caveat.map(|caveat| {
            // ASCII in a ring: every bundled interface font draws it. A fixed
            // size, so a wrapping headline never squeezes the ring.
            let ring = container(text("i").size(10).style(muted_text))
                .center(14)
                .style(|theme: &Theme| container::Style {
                    border: iced::Border {
                        color: crate::appearance::muted(theme),
                        width: 1.,
                        radius: 7.into(),
                    },
                    ..Default::default()
                });
            let badge = reshiki::accessibility::button(
                "xtb-method-limitations",
                "Method limitations",
                ring,
            )
            .width(16)
            .height(16)
            .padding(1)
            .value(caveat.clone())
            .expanded(open)
            .style(|_, _| button::Style::default())
            .on_press(Action::Details((!open).then_some(super::Details::Limitations)).into());
            let popup = open.then(|| {
                container(text(caveat.clone()).size(12))
                    .width(260)
                    .padding(10)
                    .style(crate::app::color_popover::surface)
                    .into()
            });
            let badge: Element<'a, Message> = if open {
                badge.into()
            } else {
                hover_hint(badge, caveat, tooltip::Position::Bottom).into()
            };
            Element::new(popover(badge, popup, Action::Details(None).into()).align_end())
        }))
        .spacing(4)
        .align_y(Alignment::Start)
        .into()
}

/// A checkbox whose label can change, such as "Keep full results (+84 KB)".
fn toggle<'a>(
    id: &'static str,
    label: String,
    checked: bool,
    action: Action,
    inspector: bool,
) -> reshiki::accessibility::Button<'a, Message> {
    let message = Message::from(action);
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
            } else if matches!(view, View::Path | View::Vibrations)
                || self.xtb_scheme_palette_visible()
            {
                // A pinned transport sits under these bodies.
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
        if let Some(content) = self.xtb_palette_progress(inspector) {
            return Some((content, None));
        }
        let shown = self.xtb_shown();
        let arrow = self.xtb_palette_arrow(shown.as_ref());
        let failed = self.xtb_palette_failure(arrow);
        let title = results::title(self.xtb_palette_name(shown.as_ref(), arrow).as_deref());
        if let Some(failed) = failed.filter(|failed| failed.ts().is_none() || shown.is_none()) {
            let views = self
                .tab
                .xtb
                .palette
                .reaction_energy
                .map_or_else(Vec::new, |_| vec![View::Reaction, View::Summary]);
            let header = self.xtb_palette_header(title, None, views, View::Summary, inspector);
            return Some((
                self.xtb_palette_shell(header, inspector, true, || {
                    column![self.xtb_failure_card(failed, inspector)]
                        .extend(self.xtb_previous_result(failed, inspector))
                        .spacing(8)
                        .into()
                }),
                None,
            ));
        }
        let Some(shown) = shown else {
            if arrow.is_some() {
                return None;
            }
            let header = self.xtb_palette_header(title, None, vec![], View::Summary, inspector);
            return Some((
                self.xtb_palette_shell(header, inspector, false, || {
                    line(
                        "No calculation result for the selected molecule yet.",
                        Tone::Muted,
                    )
                }),
                None,
            ));
        };
        self.xtb_result_palette(shown, failed, title, inspector)
    }

    /// The header alone while the bottom dock is collapsed; otherwise `body`
    /// under it, scrolling in the bottom dock when `scrolls`.
    fn xtb_palette_shell<'a>(
        &'a self,
        header: Element<'a, Message>,
        inspector: bool,
        scrolls: bool,
        body: impl FnOnce() -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        if !inspector && self.tab.xtb.palette.collapsed {
            return header;
        }
        let body = body();
        let body = if scrolls && !inspector {
            scrollable(body).height(Length::Fill).into()
        } else {
            body
        };
        column![header, body].spacing(8).into()
    }

    /// What the palette shows before a result: a reaction scheme, a scan or
    /// search in progress, or a reaction's energy.
    fn xtb_palette_progress(&self, inspector: bool) -> Option<Element<'_, Message>> {
        let path_header = |title: String| {
            self.xtb_palette_header(title, None, vec![View::Path], View::Path, inspector)
        };
        if self.xtb_scheme_palette_visible() {
            return Some(self.xtb_palette_shell(
                path_header("Reaction scheme".into()),
                inspector,
                true,
                || self.xtb_discovered_path(PathSource::Scheme, inspector),
            ));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(progress) = self.xtb_scan_progress() {
            return Some(self.xtb_palette_shell(
                path_header("Orbitals along the path".into()),
                inspector,
                false,
                || progress,
            ));
        }
        if let Some(live) = self.xtb_palette_live_ts() {
            let saved = live
                .request
                .display_title
                .as_deref()
                .unwrap_or(&live.request.context.title);
            let title = results::title(Some(results::single_reaction_title(saved)));
            return Some(
                self.xtb_palette_shell(path_header(title), inspector, false, || {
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
                    let path = if live.energies.is_empty() {
                        line("Path appears after the first iteration", Tone::Muted)
                    } else if inspector {
                        self.xtb_ts_live_path(live)
                    } else {
                        scrollable(self.xtb_ts_live_path(live))
                            .height(Length::Fill)
                            .into()
                    };
                    column![progress, path].spacing(8).into()
                }),
            );
        }
        let palette = &self.tab.xtb.palette;
        let (arrow, level) = palette
            .reaction_energy
            .filter(|_| palette.view == View::Reaction)?;
        let mut views = vec![View::Reaction];
        if let Some((_, shown)) = self.xtb_palette_result() {
            views.extend(View::available(&shown.result));
        }
        let title = self.xtb_reaction_label(arrow).title();
        let header = self.xtb_palette_header(title, None, views, View::Reaction, inspector);
        Some(self.xtb_palette_shell(header, inspector, true, || {
            self.xtb_reaction_energy_results(arrow, level)
        }))
    }

    /// The name after "Results ·": the reaction, molecule, drawing or formula.
    fn xtb_palette_name(&self, shown: Option<&Shown<'_>>, arrow: Option<u64>) -> Option<String> {
        let formula = || shown.map(|shown| state::display_formula(&shown.frame.numbers));
        if let Some(shown) = shown.filter(|shown| shown.stale) {
            return super::ts::saved_search(&shown.stored.result)
                .and_then(|search| search.context.as_ref())
                .map(|context| {
                    let ends = shown.stored.result.endpoints.map_or([None; 2], |ends| {
                        [ends.reactant, ends.product]
                            .map(|frame| self.tab.doc.science.frame(&frame).map(AsRef::as_ref))
                    });
                    results::display_saved_reaction_title(&context.title, ends)
                })
                .or_else(formula);
        }
        arrow
            .and_then(|arrow| self.xtb_reaction_label(arrow).distinct_title())
            .or_else(|| {
                let atoms: Vec<_> = shown?.atoms.iter().flatten().copied().collect();
                super::ts::card::molecule_name(&self.tab.doc, &atoms)
                    .or_else(|| self.xtb_existing_molecule_name(&atoms))
                    .map(str::to_owned)
            })
            .or_else(|| {
                self.tab
                    .path
                    .as_deref()?
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .or_else(formula)
    }

    /// A result with its tabs: the fixed header, the scrolling tab body and
    /// the footer.
    fn xtb_result_palette<'a>(
        &'a self,
        shown: Shown<'a>,
        failed: Option<&'a Failed>,
        title: String,
        inspector: bool,
    ) -> Option<(Element<'a, Message>, Option<Element<'a, Message>>)> {
        let palette = &self.tab.xtb.palette;
        let result = &shown.stored.result;
        let mut views = View::available(result);
        if palette.reaction_energy.is_some() {
            views.insert(0, View::Reaction);
        }
        let view = effective_view(palette.view, &views);
        // xTB's caveat waits behind the "i" badge; an ML potential says where each
        // property came from, so that stays in view.
        let caveat = matches!(result.settings, reshiki::qcdata::Settings::Xtb(_))
            .then(|| results::limitations(result));
        let (hint, provenance) = match caveat {
            Some(caveat) if caveat == results::LIMITATIONS => (Some(caveat), None),
            caveat => (None, caveat),
        };
        // The Path tab draws its own outcome.
        let limitations = palette.details == Some(super::Details::Limitations);
        let subtitle = (view != View::Path).then(|| subtitle(&shown, hint, limitations));
        let header = self.xtb_palette_header(title, subtitle, views, view, inspector);
        if !inspector && palette.collapsed {
            return Some((header, None));
        }

        // A failed rerun stays above the scrolling body, before its previous result.
        let mut dock = column![header].spacing(4);
        let scan = super::ts::wh::is_scan(result);
        // The Path tab's profile controls carry the path switch in their row.
        let profile_controls =
            view == View::Path && !scan && !(inspector && self.xtb_single_path_for(result));
        if !profile_controls {
            dock = dock.extend(self.xtb_path_switch(&shown));
        }
        if let Some(failed) = failed.filter(|failed| failed.ts().is_some()) {
            dock = dock
                .push(self.xtb_failure_card(failed, inspector))
                .push(line(results::previous_result(result), Tone::Muted));
        }
        if view == View::Summary {
            dock = dock.push(self.xtb_surfaces(&shown, inspector));
        }
        let mut content = column![].spacing(4);
        if view != View::Path
            && let Some(provenance) = provenance
        {
            content = content.push(line(provenance, Tone::Muted));
        }
        if shown.stale {
            content = content.push(self.xtb_stale_banner(&shown));
        }
        // Path shows this beside its barrier.
        if matches!(view, View::Reaction | View::Summary)
            && let Some(arrow) = shown.arrow
        {
            content = content.push(
                self.xtb_place_profile_button(arrow, !shown.stale && self.xtb_drawing_idle()),
            );
        }
        if let Some(warning) = results::warning(result, shown.info) {
            content = content.push(alert(true, warning.into(), String::new(), vec![]));
        }
        if let Some(warning) = results::structure_warning(result, shown.input, shown.frame) {
            content = content.push(alert(true, warning, String::new(), vec![]));
        }
        // Play and the slider never scroll away.
        let mut transport = None;
        let body = match view {
            View::Reaction | View::Summary => summary(&shown, inspector, false),
            View::Vibrations => {
                transport = Some(self.xtb_vibration_transport(&shown, inspector));
                self.xtb_vibrations(&shown, inspector)
            }
            View::UvVis => self.xtb_uv_vis(&shown, inspector),
            View::Steps => self.xtb_steps(&shown, inspector),
            View::Orbitals => self.xtb_orbitals_tab(inspector),
            View::Conformers => self.xtb_conformers_tab(&shown, inspector),
            View::Path if self.xtb_single_path_for(result) => {
                self.xtb_discovered_path(PathSource::Single, inspector)
            }
            View::Path if scan => self.xtb_scan_path(&shown, inspector),
            View::Path => {
                transport = self.xtb_irc_transport(&shown);
                self.xtb_ts_path(&shown, inspector)
            }
            View::Log => log(&shown, &shown.method(), self.appearance.energy_unit),
        };
        content = content.push(container(body).padding([6, 0]));
        if inspector {
            let footer = self.xtb_footer(&shown, view, None);
            return Some((dock.push(content).push(footer).into(), transport));
        }
        let middle = crate::app::widgets::padded_scrollable(content)
            .id("xtb-results-body")
            .height(Length::Fill);
        let footer = responsive(move |size| self.xtb_footer(&shown, view, Some(size.width)))
            .height(Length::Shrink);
        Some((
            dock.push(middle).extend(transport).push(footer).into(),
            None,
        ))
    }

    /// The result title with icon-only dock commands on its row, an optional
    /// subtitle, then the tabs with `view` chosen. Collapsed, all on one row.
    pub(in crate::app::xtb) fn xtb_palette_header<'a>(
        &self,
        title: String,
        subtitle: Option<Element<'a, Message>>,
        views: Vec<View>,
        view: View,
        inspector: bool,
    ) -> Element<'a, Message> {
        let collapsed = !inspector && self.tab.xtb.palette.collapsed;
        let tabs = (!views.is_empty()).then(|| result_tabs(views, view));
        let mut commands = row![header_command(
            "xtb-results-dock",
            if inspector {
                (
                    Icon::DockBottom,
                    "Dock bottom",
                    "Dock the calculation results at the bottom",
                )
            } else {
                (
                    Icon::DockRight,
                    "Dock right",
                    "Dock the calculation results in the right inspector",
                )
            },
            Action::Dock,
            None,
        )]
        .spacing(2);
        if !inspector {
            commands = commands.push(header_command(
                "xtb-results-collapse",
                if collapsed {
                    (Icon::ChevronUp, "Expand", "Expand the calculation results")
                } else {
                    (
                        Icon::ChevronDown,
                        "Collapse",
                        "Collapse the calculation results",
                    )
                },
                Action::Collapse,
                Some(!collapsed),
            ));
        }
        commands = commands.push(header_command(
            "xtb-results-close",
            (Icon::Close, "Close", "Close the calculation results"),
            Action::Close,
            None,
        ));
        if collapsed {
            let title = container(text(title).size(13).wrapping(text::Wrapping::None))
                .width(Length::Fill)
                .clip(true);
            return row![title, tabs, commands]
                .spacing(6)
                .align_y(Alignment::Center)
                .into();
        }
        // A long title, such as two IUPAC names, wraps beside the commands.
        let title = text(title)
            .size(13)
            .width(Length::Fill)
            .wrapping(text::Wrapping::WordOrGlyph);
        column![row![title, commands].spacing(6).align_y(Alignment::Center)]
            .push(subtitle)
            .push(tabs.map(|tabs| container(tabs).padding(iced::Padding::ZERO.top(4))))
            .spacing(2)
            .into()
    }

    fn xtb_reaction_energy_results(
        &self,
        arrow: u64,
        level: Option<Level>,
    ) -> Element<'_, Message> {
        let unit = self.appearance.energy_unit;
        let idle = self.xtb_drawing_idle();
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
            if let Some((shown, energy, gibbs, label)) = self.xtb_palette_path_reaction(arrow) {
                return column![]
                    .push(shown.stale.then(|| self.xtb_stale_banner(&shown)))
                    .push(numbers(energy, gibbs, shown.stale))
                    .push(line(label, Tone::Muted))
                    .push(self.xtb_place_profile_button(arrow, !shown.stale && idle))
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
            line(totals.level.label(), Tone::Muted),
            self.xtb_place_profile_button(arrow, idle),
        ]
        .spacing(6);
        for (index, (species, input)) in species.iter().zip(inputs).enumerate() {
            let Some(frame) = input.frame(&self.tab.doc) else {
                continue;
            };
            let formula = state::display_formula(&frame.numbers);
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
                .on_press(Action::ReactionSpecies(arrow, index).into())
                .into()
            } else {
                Element::from(container(values).padding([5, 8]))
            });
        }
        rows.into()
    }

    /// The current result's figures for Add's "From calculations", placed
    /// by the same messages as their Results tabs and ready by the same tests:
    /// one that cannot act now has no message.
    pub(in crate::app) fn xtb_calculated_figures(
        &self,
    ) -> Vec<(&'static str, &'static str, Option<Message>)> {
        use super::super::{esp, orbitals, ts, uv_vis, vibrations};
        let Some(shown) = self.xtb_shown() else {
            return Vec::new();
        };
        let result = &shown.stored.result;
        let views = View::available(result);
        let mut figures = Vec::new();
        let mut offer = |id, label, ready: bool, message: Message| {
            figures.push((id, label, ready.then_some(message)));
        };
        if let Some(arrow) = shown.arrow {
            offer(
                "add-calc-energy-profile",
                "Energy profile",
                !shown.stale,
                ts::Action::PlaceEnergyProfile(Some(arrow)).into(),
            );
        }
        if views.contains(&View::Orbitals) {
            let target = self.xtb_orbital_target();
            let ready = |test: fn(&Self, &orbitals::Target) -> bool| {
                target.as_ref().is_some_and(|target| test(self, target))
            };
            // A placed diagram is selected again.
            let diagram = target.as_ref().is_some_and(|t| t.diagram.is_some());
            offer(
                "add-calc-mo-diagram",
                "MO diagram",
                diagram || ready(Self::xtb_orbital_frontier_ready),
                orbitals::Action::PlaceDiagram {
                    for_selection: false,
                }
                .into(),
            );
            offer(
                "add-calc-frontier",
                "HOMO + LUMO panels",
                ready(Self::xtb_frontier_placeable),
                orbitals::Action::PlaceFrontier.into(),
            );
        }
        if views.contains(&View::Vibrations) {
            offer(
                "add-calc-ir",
                "IR spectrum",
                self.xtb_ir_figure().is_some(),
                vibrations::Action::PlaceSpectrum.into(),
            );
        }
        if views.contains(&View::UvVis) {
            offer(
                "add-calc-uv-vis",
                "UV-Vis spectrum",
                self.xtb_uv_figure().is_some(),
                uv_vis::Action::Place.into(),
            );
        }
        // Its target also says whether the result has an ESP at all.
        if self.xtb_esp_placed(&shown).is_none() && self.xtb_esp_target(&shown).is_ok() {
            offer(
                "add-calc-esp",
                "ESP surface",
                true,
                esp::Action::Toggle.into(),
            );
        }
        if ts::irc::saved(result).is_some_and(|path| path.has_frames()) {
            offer(
                "add-calc-path-animation",
                "Path animation",
                ts::irc::animatable(&shown).is_some(),
                ts::Action::Animation(ts::path_animation::Action::Place).into(),
            );
        }
        figures
    }

    /// Export's "Calculation & animation" shortcuts, through the Results'
    /// own messages: the animation that can play now, then the result's data
    /// file. The Results tab in view need not be the one that animates.
    pub(in crate::app) fn xtb_export_shortcuts(&self) -> (Option<Message>, Option<Message>) {
        let shown = self.xtb_shown();
        #[cfg(not(target_arch = "wasm32"))]
        let animation = {
            use crate::app::gif_export::Action as Gif;
            let mode = shown
                .as_ref()
                .is_some_and(|shown| self.xtb_vibrations_animatable(shown))
                .then_some(Gif::OpenMode);
            let irc = (shown.as_ref())
                .and_then(|shown| super::super::ts::irc::exportable(shown))
                .map(|_| Gif::OpenIrc);
            // A result with both offers the one its Results tab shows.
            let (first, second) = if self.tab.xtb.palette.view == View::Path {
                (irc, mode)
            } else {
                (mode, irc)
            };
            if let Some((graphic, _)) = self.selected_path_animation() {
                Some(Gif::OpenPath(graphic.id))
            } else if self.selected_energy_profile().is_some() {
                Some(Gif::OpenProfile)
            } else {
                first.or(second)
            }
            .map(Message::GifExport)
        };
        #[cfg(target_arch = "wasm32")]
        let animation = None;
        let data = shown.map(|shown| {
            if shown.stored.result.task == reshiki::qcdata::Task::Conformers {
                super::super::conformers::Action::Export(self.tab.xtb.palette.ensemble.export)
                    .into()
            } else {
                Action::Export.into()
            }
        });
        (animation, data)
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
                .on_press(Action::Previous.into())
        ]
        .spacing(6);
        if expanded {
            let body = column![
                text(results::headline(&shown.stored.result, shown.frame))
                    .size(12)
                    .style(greyed(true)),
                summary(&shown, inspector, true),
            ]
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
                        |_| run.progress.line_for(
                            run.config.task,
                            &run.engine_label,
                            run.seconds()
                        )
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
                .on_press(Action::Recalculate.into())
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
            .on_press_maybe(live.then(|| Action::Step(index).into()))
            .into()
        }))
        .spacing(1);
        let index = selected.or(shows).unwrap_or(last);
        let mut side = column![
            text(format!("Step {index} of {last}")).size(12),
            self.xtb_use_step_controls(shown, live, "step", "geometry"),
        ]
        .spacing(6);
        if !self.xtb_step_confirming() {
            side = side.push(line(
                if live {
                    "Click a step to preview it on the 3D model. Esc returns to the result."
                } else {
                    "Recalculate to preview steps."
                },
                Tone::Muted,
            ));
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

    /// Whether "Use this geometry" waits on its stereo question.
    pub(in crate::app::xtb) fn xtb_step_confirming(&self) -> bool {
        !self.tab.xtb.palette.confirm.is_empty() && self.xtb_step().is_some()
    }

    /// "Use this geometry" or "Use this conformer" for the previewed step
    /// with Back to model; while its stereo question is open, the reasons
    /// with Use anyway and Keep model. `key` names the controls' ids.
    pub(in crate::app::xtb) fn xtb_use_step_controls(
        &self,
        shown: &Shown<'_>,
        live: bool,
        key: &'static str,
        noun: &'static str,
    ) -> Element<'static, Message> {
        let selected = self.xtb_step();
        if self.xtb_step_confirming() {
            let use_anyway = format!("Use this {noun} anyway");
            return column(
                self.tab
                    .xtb
                    .palette
                    .confirm
                    .iter()
                    .map(|reason| text(reason.clone()).size(12).into()),
            )
            .push(
                row![
                    reshiki::accessibility::button(
                        format!("xtb-use-{key}-anyway"),
                        use_anyway,
                        text("Use anyway").size(12),
                    )
                    .padding([6, 12])
                    .style(crate::appearance::primary)
                    .on_press(Action::UseStepAnyway.into()),
                    accessible_command(
                        format!("xtb-{key}-keep"),
                        "Keep the 3D model",
                        "Keep model"
                    )
                    .on_press(Action::KeepModel.into()),
                ]
                .spacing(8),
            )
            .spacing(6)
            .into();
        }
        // Any step the model does not show already.
        let usable = live
            && self.xtb_step_preview().is_some()
            && selected
                .and_then(|index| shown.step_positions(index))
                .is_some_and(|positions| {
                    !super::super::model_shows(&self.tab.doc, shown.atoms, &positions)
                });
        let label = format!("Use this {noun}");
        let mut actions = row![
            reshiki::accessibility::button(
                format!("xtb-use-{key}"),
                label.clone(),
                text(label).size(12)
            )
            .padding([6, 12])
            .style(crate::appearance::primary)
            .on_press_maybe(usable.then(|| Action::UseStep.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if selected.is_some() {
            actions = actions.push(
                accessible_command(
                    format!("xtb-{key}-back"),
                    "Show the 3D model's geometry again",
                    "Back to model",
                )
                .on_press(Action::StepBack.into()),
            );
        }
        actions.wrap().vertical_spacing(4).into()
    }

    /// Summary's Surfaces group: the ESP surface's toggle with its progress,
    /// then its isovalue, range and opacity right under it once placed.
    fn xtb_surfaces(&self, shown: &Shown<'_>, inspector: bool) -> Element<'_, Message> {
        let placed = self.xtb_esp_placed(shown);
        let progress = self.xtb_esp_progress();
        let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
        let controls = placed
            .filter(|_| progress.is_none())
            .and_then(|index| self.cube_controls(index, enabled, true))
            .map(|controls| {
                if inspector {
                    controls
                } else {
                    container(scrollable(controls).height(Length::Shrink))
                        .max_height(DETAILS_HEIGHT)
                        .into()
                }
            });
        column![
            row![
                text("Surfaces").size(12).style(muted_text),
                self.xtb_esp_button(shown, placed.is_some()),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .extend(progress)
        .extend(controls)
        .spacing(6)
        .into()
    }

    fn xtb_esp_button(&self, shown: &Shown<'_>, placed: bool) -> Element<'static, Message> {
        let label = if placed {
            "Remove ESP surface"
        } else {
            "Place ESP surface"
        };
        let problem = if placed {
            None
        } else {
            self.xtb_esp_target(shown).err()
        };
        let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
        let button = crate::app::widgets::place_button("xtb-esp-surface", label, label)
            .on_press_maybe(
                (enabled && problem.is_none()).then(|| super::super::esp::Action::Toggle.into()),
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
    ) -> Element<'a, Message> {
        let inspector = bottom_width.is_none();
        let mut actions: Vec<Element<'a, Message>> = vec![];
        match view {
            View::Summary => {
                let labels = self.tab.xtb.palette.labels;
                actions.extend([
                    accessible_command(
                        "xtb-copy-methods",
                        "Copy methods text",
                        "Copy methods text",
                    )
                    .on_press(Action::CopyMethods.into())
                    .into(),
                    accessible_command("xtb-copy-table", "Copy the results table", "Copy table")
                        .on_press(Action::CopyTable.into())
                        .into(),
                    accessible_command(
                        "xtb-export-table",
                        "Export the results table as TSV",
                        "Export TSV…",
                    )
                    .on_press(Action::Export.into())
                    .into(),
                    toggle(
                        "xtb-labels",
                        "Show charges (on screen only)".into(),
                        labels,
                        Action::Labels(!labels),
                        inspector,
                    )
                    .into(),
                    crate::app::widgets::place_button(
                        "xtb-place-charges",
                        "Place the partial charges in the drawing as atom labels",
                        "Place partial charges",
                    )
                    .on_press_maybe(
                        (!shown.stale && !shown.stored.result.charges.is_empty())
                            .then(|| Action::PlaceCharges.into()),
                    )
                    .into(),
                ]);
            }
            View::Conformers => actions.push(super::super::conformers::footer(
                &shown.stored.result,
                self.tab.xtb.palette.ensemble.export,
            )),
            View::Path if !inspector && !super::ts::wh::is_scan(&shown.stored.result) => {
                actions.push(self.xtb_profile_controls(shown));
            }
            View::Log => actions.push(
                accessible_command("xtb-copy-log", "Copy the log", "Copy")
                    .on_press(Action::CopyLog.into())
                    .into(),
            ),
            View::Reaction
            | View::UvVis
            | View::Vibrations
            | View::Steps
            | View::Orbitals
            | View::Path => {}
        }
        // A tab without commands gives their row to its body.
        let actions = (!actions.is_empty()).then(|| {
            row(actions)
                .spacing(10)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(4)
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
        let expanded = self.tab.xtb.palette.details == Some(super::Details::Storage);
        let details = accessible_command("xtb-storage-details", "Storage details", "Details")
            .padding([2, 6])
            .expanded(expanded)
            .on_press(Action::Details((!expanded).then_some(super::Details::Storage)).into());
        let popup = expanded.then(|| {
            container(text(storage_details).size(12))
                .width(260)
                .padding(10)
                .style(crate::app::color_popover::surface)
                .into()
        });
        let details =
            Element::new(popover(details, popup, Action::Details(None).into()).align_end());
        let sizes = row![toggle, details].spacing(8).align_y(Alignment::Center);
        let note = shown.stored.result.omitted_bytes.map(|bytes| {
            // Imported results whose heavy data did not fit; the import lane
            // adds the source file and the reopen action here.
            footer_note(format!("Not saved in the file ({}).", results::size(bytes)))
        });
        let Some(width) = bottom_width else {
            return column![]
                .push(actions)
                .push(sizes)
                .extend(note)
                .spacing(6)
                .into();
        };
        // The wrapping Summary and Conformers commands keep one height as they wrap.
        let wraps = width < 760.
            || (shown.stored.result.task == reshiki::qcdata::Task::Conformers
                && width < CONFORMER_FOOTER_WRAP_WIDTH);
        let action_height = if wraps && view != View::Path {
            2. * FOOTER_LINE_HEIGHT + 4.
        } else {
            FOOTER_LINE_HEIGHT
        };
        column![]
            .push(actions.map(|actions| {
                container(actions)
                    .width(Length::Fill)
                    .center_y(action_height)
                    .clip(true)
            }))
            .push(
                container(sizes)
                    .width(Length::Fill)
                    .padding([2, 0])
                    .clip(true),
            )
            .extend(note.map(|note| container(note).clip(true).into()))
            .spacing(4)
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

/// Label and value rows, the key numbers first: two columns at the bottom,
/// one in the inspector.
fn summary<'a>(shown: &Shown<'a>, inspector: bool, previous: bool) -> Element<'a, Message> {
    let result = &shown.stored.result;
    let stale = shown.stale || previous;
    let label_width = if inspector { 104. } else { LABEL_WIDTH };
    // One value column: numbers end at its right edge, prose reads from the
    // left, and a conversion such as ZPVE's kcal/mol sits quietly below.
    let column_of = move |rows: Vec<results::SummaryRow>| {
        Column::with_children(rows.into_iter().map(|row| {
            let align = if row.numeric {
                Alignment::End
            } else {
                Alignment::Start
            };
            let value = column![
                text(row.value)
                    .size(12)
                    .width(Length::Fill)
                    .align_x(align)
                    .style(greyed(stale))
            ]
            .push(row.secondary.map(|secondary| {
                text(secondary)
                    .size(11)
                    .width(Length::Fill)
                    .align_x(align)
                    .style(muted_text)
            }))
            .width(Length::Fill);
            let label = text(row.label)
                .size(12)
                .width(label_width)
                .style(move |theme| {
                    if previous {
                        greyed(true)(theme)
                    } else {
                        muted_text(theme)
                    }
                });
            row![label, value].spacing(8).into()
        }))
        .spacing(6)
        .width(Length::Fill)
    };
    let metrics = column_of(results::key_numbers(result, shown.info));
    let mut rows = results::summary_grid_rows(result, shown.input, shown.frame);
    let tables = (!previous)
        .then(|| tables(shown, inspector, label_width))
        .flatten();
    if inspector {
        return column![metrics, column_of(rows)]
            .extend(tables)
            .spacing(12)
            .into();
    }
    let right = rows.split_off(rows.len().div_ceil(2));
    row![metrics, column_of(rows), column_of(right)]
        .extend(tables)
        .spacing(24)
        .into()
}

/// Bond orders and orbital levels as small two-column tables.
fn tables<'a>(
    shown: &Shown<'a>,
    inspector: bool,
    label_width: f32,
) -> Option<Element<'a, Message>> {
    let result = &shown.stored.result;
    // In the inspector's single column the values end with Energy's.
    let (name_width, value_width) = if inspector {
        (label_width, Length::Fill)
    } else {
        (72., Length::Fixed(72.))
    };
    let table = |title: &'static str,
                 rows: Vec<(String, String)>,
                 bonds: Vec<[u32; 2]>|
     -> Element<'a, Message> {
        let mut table = column![text(title).size(12).style(muted_text)].spacing(4);
        for (index, (name, value)) in rows.into_iter().enumerate() {
            let line = row![
                text(name)
                    .size(12)
                    .width(name_width)
                    .style(greyed(shown.stale)),
                text(value)
                    .size(12)
                    .width(value_width)
                    .align_x(Alignment::End)
                    .style(greyed(shown.stale)),
            ]
            .spacing(8);
            let line: Element<'a, Message> = match bonds.get(index) {
                Some(&pair) => super::hover::row(line, super::BondHover::new(shown, pair)),
                None => line.into(),
            };
            table = table.push(line);
        }
        table.into()
    };
    let bonds = results::bond_orders(result, shown.frame);
    let levels: Vec<_> = results::levels(result)
        .into_iter()
        .map(|(name, ev)| (name, format!("{} eV", state::signed(ev, 2))))
        .collect();
    if bonds.is_empty() && levels.is_empty() {
        return None;
    }
    let mut both = vec![];
    if !bonds.is_empty() {
        let pairs = results::displayed_bond_orders(result)
            .map(|bond| [bond.a, bond.b])
            .collect();
        both.push(table("Bond orders (≥ 0.1)", bonds, pairs));
    }
    if !levels.is_empty() {
        both.push(table("Orbital levels", levels, vec![]));
    }
    // The inspector stacks them, so each value ends at the card's edge.
    Some(if inspector {
        column(both).spacing(10).into()
    } else {
        row(both).spacing(24).into()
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
        Some(canvas::Action::publish(Action::Step(nearest).into()).and_capture())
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

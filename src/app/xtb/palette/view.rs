//! The calculation results palette's shell around the header, the tab body
//! and the footer, in the bottom dock or the inspector.
use super::super::results::{self, View};
use super::super::tone::{Tone, line};
use super::super::ts::scheme::PathSource;
use super::super::{Action as XtbAction, Failed, state};
use super::{Action, Shown};
use crate::app::inspector::card;
use crate::app::workspace::{accessible_command, panel};
use crate::app::{App, Message};
use iced::widget::{column, container, responsive, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Theme};

mod failure;
mod footer;
pub(super) mod header;
mod shortcuts;
mod steps;
mod summary;

pub(in crate::app::xtb) use failure::alert;
use header::subtitle;
use summary::summary;

/// The selected tab can be absent from another molecule's result.
pub(super) fn effective_view(selected: View, available: &[View]) -> View {
    if available.contains(&selected) {
        selected
    } else {
        View::Summary
    }
}

message_from!(Action, |action| Message::Xtb(XtbAction::Palette(action)));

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
        // The budget follows the result's tabs, not the selected one, so the
        // tab row stays put while switching tabs.
        let height = if collapsed {
            Length::Shrink
        } else {
            let views = self
                .xtb_shown()
                .map_or_else(Vec::new, |shown| View::available(&shown.stored.result));
            let has = |tab| view == tab || views.contains(&tab);
            let tall_uv_vis =
                has(View::UvVis) && !self.compact_inspector() && self.xtb_uv_vis_stacks_in_dock();
            Length::Fixed(if tall_uv_vis {
                super::sizing::stacked_spectrum_dock_height(self.window_size.height)
            } else if has(View::Path) || has(View::Vibrations) || self.xtb_scheme_palette_visible()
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
        // Titled as the result's own tabs are.
        let title = results::title(self.xtb_palette_name(None, Some(arrow)).as_deref());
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
            Some(results::Caveat::Standing(caveat)) => (Some(caveat), None),
            Some(results::Caveat::Provenance(caveat)) => (None, Some(caveat)),
            None => (None, None),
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
            && !shown.unverified_path()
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
        let width = inspector.then(|| self.inspector_width());
        let body = match view {
            View::Reaction => summary(&shown, width, false, None),
            View::Summary => summary(&shown, width, false, Some(self.xtb_surfaces(&shown))),
            View::Vibrations => {
                let (pinned, motion) = self.xtb_vibration_transport(&shown, inspector);
                transport = Some(pinned);
                column![self.xtb_vibrations(&shown, inspector)]
                    .push(motion)
                    .spacing(8)
                    .into()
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

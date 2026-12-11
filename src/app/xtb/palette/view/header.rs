//! The palette header with its title and dock commands, the method caveat,
//! the result tabs and the path switch.
use super::super::{Action, Details, PathKind, Shown};
use crate::app::icons::{Glyph, Icon};
use crate::app::popover::popover;
use crate::app::widgets::{Fit, Reach, Segment, dense_segmented, segmented};
use crate::app::workspace::{hover_hint, muted_text};
use crate::app::xtb::results::{self, View};
use crate::app::xtb::ts;
use crate::app::{App, Message};
use iced::widget::{button, canvas, column, container, row, text, tooltip};
use iced::{Alignment, Element, Length, Theme};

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

/// The result tabs' sideways scroller.
pub(in crate::app::xtb::palette) const TABS: &str = "xtb-results-tabs";

/// The result tabs in one recessed track, scrolled sideways when narrow.
fn result_tabs(views: Vec<View>, view: View, reach: Reach) -> Element<'static, Message> {
    dense_segmented(
        TABS,
        views
            .into_iter()
            .map(|choice| {
                Segment::new(
                    format!("xtb-results-{}", choice.name().to_lowercase()),
                    choice.name(),
                    choice == view,
                    Some(Action::View(choice).into()),
                )
                .name(format!("{} tab", choice.name()))
            })
            .collect(),
        reach,
        |step| Action::ScrollTabs(step).into(),
        |reach| Action::TabsScrolled(reach).into(),
    )
}

/// The outcome and method under the title; the semi-empirical caveat waits
/// behind a small "i" badge, which Tab reaches and Enter opens.
pub(super) fn subtitle<'a>(
    shown: &Shown<'_>,
    caveat: Option<&'static str>,
    open: bool,
) -> Element<'a, Message> {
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
            .value(caveat)
            .expanded(open)
            .style(|_, _| button::Style::default())
            .on_press(Action::Details((!open).then_some(Details::Limitations)).into());
            let popup = open.then(|| {
                container(text(caveat).size(12))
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

impl App {
    /// "Orbitals along the path · TS path" when the shown arrow has both, so the other is one click away.
    pub(in crate::app::xtb) fn xtb_path_switch(
        &self,
        shown: &Shown<'_>,
    ) -> Option<Element<'static, Message>> {
        let result = &shown.stored.result;
        let scan_shown = ts::wh::is_scan(result);
        if !scan_shown && !ts::is_ts(result) {
            return None;
        }
        // The arrow as the palette judges the shown result, like the card does.
        let arrow = shown.arrow?;
        let search = self.xtb_ts_preferred(&self.xtb_arrow_pick(arrow, PathKind::Search)?);
        let scan = self.xtb_arrow_pick(arrow, PathKind::Scan)?;
        let path = |key, name, label, target, active| {
            Segment::new(key, label, active, Some(Action::Path(target).into())).name(name)
        };
        Some(segmented(
            [
                path(
                    "xtb-path-switch-scan",
                    "Show the orbitals along the path",
                    "Orbitals along the path",
                    scan,
                    scan_shown,
                ),
                path(
                    "xtb-path-switch-ts",
                    "Show the transition-state path",
                    "TS path",
                    search,
                    !scan_shown,
                ),
            ],
            Fit::Compact,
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
        let tabs = (!views.is_empty()).then(|| result_tabs(views, view, self.tab.xtb.palette.tabs));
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
}

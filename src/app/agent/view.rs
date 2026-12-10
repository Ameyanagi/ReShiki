//! The attached agent's status-bar pill, consent banner and access list.
use super::{Action, Connection, Sharing};
use crate::app::{
    App, Message,
    document_tab::TabId,
    workspace::{control, muted_text, panel},
};
use iced::{
    Alignment, Border, Color, Element, Font, Length, Theme,
    widget::{Space, button, column, container, pick_list, row, rule, scrollable, stack, text},
};
use reshiki_agent::ops::policy::Access;

/// The name to show for a client: what it calls itself, which is only a
/// hint, with the names of well-known agents spelled as their makers do.
pub(crate) fn label(client: Option<&str>) -> String {
    match client {
        Some("claude-code") => "Claude Code".into(),
        Some("codex-mcp-client") => "Codex".into(),
        Some(name) => name.into(),
        None => "Agent".into(),
    }
}

fn bold() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..Font::with_name(reshiki::style::ui_font_family())
    }
}

fn message(action: Action) -> Message {
    Message::Agent(action)
}

/// "connected now", "connected 1 min", "connected 2 min"…
fn connected(connection: &Connection) -> String {
    match connection.since.elapsed().as_secs() / 60 {
        0 => "connected now".into(),
        minutes => format!("connected {minutes} min"),
    }
}

/// The teal of an attached agent, readable on the theme's background.
fn teal(theme: &Theme) -> Color {
    theme.palette().primary
}

/// A light wash of `color` for a fill behind text of that color.
fn wash(color: Color) -> Color {
    Color { a: 0.12, ..color }
}

impl App {
    /// The pill at the end of the status bar while an agent is attached:
    /// hollow while it can see nothing, filled once a tab is shared. It
    /// opens the access list.
    pub(in crate::app) fn agent_pill(&self) -> Option<Element<'_, Message>> {
        let connection = self.agent.connection()?;
        let name = label(connection.store.client());
        let shared = !connection.shared.is_empty();
        let mark = if shared { "●" } else { "○" };
        let pill = reshiki::accessibility::button(
            "agent-pill",
            format!(
                "{name}, {}; show what it can use",
                if shared {
                    "using shared drawings"
                } else {
                    "connected, nothing shared"
                }
            ),
            text(format!("{mark} {name}")).size(12).font(bold()),
        )
        .padding([3, 10])
        .on_press(message(Action::Pill))
        .style(move |theme: &Theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (border, ink, fill) = if shared {
                let teal = teal(theme);
                (teal, teal, wash(teal))
            } else {
                let muted = muted_text(theme).color.unwrap_or(theme.palette().text);
                (Color { a: 0.45, ..muted }, muted, Color::TRANSPARENT)
            };
            button::Style {
                background: Some(if hovered { wash(ink) } else { fill }.into()),
                text_color: ink,
                border: Border {
                    color: border,
                    width: 1.,
                    radius: 999.0.into(),
                },
                ..Default::default()
            }
        });
        let popup = self
            .agent
            .popover
            .then(|| self.agent_access_list(connection));
        Some(Element::new(
            crate::app::popover::popover(pill, popup, message(Action::HidePopover))
                .on_escape(message(Action::ClosePopover))
                .capture_plain_keys()
                .align_end(),
        ))
    }

    /// What the agent can use, tab by tab, with Revoke for each shared one
    /// and Disconnect for the whole connection.
    fn agent_access_list<'a>(&'a self, connection: &'a Connection) -> Element<'a, Message> {
        let name = label(connection.store.client());
        let who = connection.store.principal().clone();
        let header = row![
            text(name.clone()).size(13).font(bold()).width(Length::Fill),
            text(connected(connection)).size(11).style(muted_text),
        ]
        .align_y(Alignment::Center);
        let mut rows = column![].spacing(2);
        for tab in self.strip() {
            let row: Element<'a, Message> = match self.agent_shared(tab.id) {
                Some(access) => {
                    let what = match access {
                        Access::Edit => "edits",
                        Access::Read => "read",
                    };
                    row![
                        shared_mark(),
                        text(format!("{} · {what}", tab.name()))
                            .size(12)
                            .width(Length::Fill),
                        reshiki::accessibility::button(
                            format!("agent-revoke-{}", tab.id.0),
                            format!("Stop sharing {} with {name}", tab.name()),
                            text("Revoke").size(12),
                        )
                        .padding([4, 9])
                        .style(outlined)
                        .on_press(message(Action::Revoke(who.clone(), tab.id))),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .into()
                }
                None => text(format!("{} · not shared", tab.name()))
                    .size(12)
                    .style(muted_text)
                    .into(),
            };
            rows = rows.push(container(row).padding([5, 0]).width(Length::Fill));
        }
        let footer = row![
            text("Each agent edit is one Undo step.")
                .size(11)
                .style(muted_text)
                .width(Length::Fill),
            reshiki::accessibility::button(
                "agent-disconnect",
                format!("Disconnect {name}"),
                text("Disconnect").size(12),
            )
            .padding([4, 9])
            .style(outlined)
            .on_press(message(Action::Disconnect(who))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let rows = container(scrollable(rows).height(Length::Shrink)).max_height(260);
        container(column![header, rows, Space::new().height(4), footer].spacing(2))
            .width(320)
            .padding(12)
            .style(crate::app::color_popover::surface)
            .into()
    }

    /// The one-line request over the drawing while the agent waits for an
    /// answer. Its buttons never take keyboard focus from the drawing.
    pub(in crate::app) fn with_agent_banner<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let banner = self.agent.prompt().map(|(connection, prompt)| {
            let name = label(connection.store.client());
            // Disabled at first, so an early press neither answers on
            // release nor takes focus from the drawing.
            let armed = prompt.armed();
            let answer = |id: &str, title: &str, access: Option<Access>| {
                reshiki::accessibility::button(
                    id.to_owned(),
                    format!("{title}: {name}"),
                    text(title.to_owned()).size(12),
                )
                .padding([5, 11])
                .on_press_maybe(armed.then(|| message(Action::Banner(access))))
            };
            let bar = row![
                text(format!("{name} wants this drawing"))
                    .size(13)
                    .font(bold())
                    .width(Length::Fill),
                reshiki::accessibility::select(
                    "agent-scope",
                    format!("What {name} may use"),
                    Sharing::ALL.to_vec(),
                    self.agent.scope.to_string(),
                    |scope| message(Action::Scope(scope)),
                    pick_list(Sharing::ALL, Some(self.agent.scope), |scope| {
                        message(Action::PickScope(scope))
                    })
                    .text_size(12)
                    .padding([4, 8]),
                ),
                answer("agent-deny", "Deny", None).style(outlined),
                answer("agent-read", "Read", Some(Access::Read)).style(outlined),
                answer("agent-allow-edits", "Allow edits", Some(Access::Edit)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let request_edge = rule::vertical(3).style(|theme: &Theme| rule::Style {
                color: theme.palette().warning,
                radius: 1.5.into(),
                fill_mode: rule::FillMode::Padded(8),
                snap: true,
            });
            container(iced::widget::opaque(stack![
                container(bar)
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(banner_surface),
                request_edge,
            ]))
            .padding([10, 12])
            .width(Length::Fill)
            .into()
        });
        iced::widget::Stack::with_children([base])
            .extend(banner)
            .into()
    }

    /// What the agent may do with a tab, such as "shared with Claude Code,
    /// which can edit it"; `None` for a tab it cannot see.
    pub(in crate::app) fn agent_tab_access(&self, id: TabId) -> Option<String> {
        let access = self.agent_shared(id)?;
        let name = label(self.agent.connection()?.store.client());
        let verb = match access {
            Access::Edit => "edit",
            Access::Read => "read",
        };
        Some(format!("shared with {name}, which can {verb} it"))
    }

    /// The ring before the name of a tab the agent may use, with its tooltip.
    pub(in crate::app) fn agent_tab_mark(
        &self,
        id: TabId,
    ) -> Option<(Element<'_, Message>, String)> {
        let what = self.agent_tab_access(id)?;
        Some((shared_mark(), format!("S{}", &what[1..])))
    }
}

fn banner_surface(theme: &Theme) -> container::Style {
    let mut style = panel(theme);
    style.border.radius = 10.0.into();
    style
}

/// A teal ring: a tab or row the agent may use. A ring, so it never reads as
/// the tab's filled unsaved-changes dot.
fn shared_mark<'a>() -> Element<'a, Message> {
    container(Space::new().width(5).height(5))
        .padding(1)
        .style(|theme: &Theme| container::Style {
            border: Border {
                color: teal(theme),
                width: 2.,
                radius: 5.0.into(),
            },
            ..Default::default()
        })
        .into()
}

/// The banner's and the list's secondary buttons: outlined, quiet.
fn outlined(theme: &Theme, status: button::Status) -> button::Style {
    let base = control(false)(theme, status);
    button::Style {
        border: Border {
            color: Color {
                a: 0.35,
                ..theme.palette().text
            },
            width: 1.,
            radius: 7.0.into(),
        },
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{Mode, rgb};
    use reshiki::{
        canvas_theme::CanvasTheme,
        color_contrast::{TEXT_MIN, contrast},
    };

    #[test]
    fn banner_surface_is_opaque_and_readable_on_every_canvas() {
        let (mut app, _) = App::new();
        for mode in [Mode::Light, Mode::Dark] {
            app.appearance.mode = mode;
            for canvas in CanvasTheme::ALL {
                app.tab.doc.canvas_theme = canvas;
                let theme = app.theme();
                let style = banner_surface(&theme);
                let Some(iced::Background::Color(background)) = style.background else {
                    panic!("{mode} interface, {canvas} canvas needs a solid banner background");
                };
                let context = format!("{mode} interface, {canvas} canvas");
                assert_eq!(background.a, 1., "{context}: banner background opacity");
                let ink = style.text_color.unwrap_or(theme.palette().text);
                let ratio = contrast(rgb(ink), rgb(background));
                assert!(
                    ratio >= TEXT_MIN,
                    "{context}: banner text contrast {ratio:.2}:1"
                );
                let button_ink = outlined(&theme, button::Status::Active).text_color;
                let ratio = contrast(rgb(button_ink), rgb(background));
                assert!(
                    ratio >= TEXT_MIN,
                    "{context}: outlined button text contrast {ratio:.2}:1"
                );
            }
        }
    }
}

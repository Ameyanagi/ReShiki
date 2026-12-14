//! Align, distribute, order, flip and rotate at the right end of the Select context row.
use super::context_menu::{self, Page};
use super::{App, Message, workspace};
use iced::widget::{canvas, row, text, tooltip};
use iced::{Alignment, Element};
use reshiki::editing::{Arrange, Transform};

const MENU_BUTTON: f32 = 38.;
const ICON_BUTTON: f32 = 30.;
const GAP: f32 = 2.;
/// Width of the full group: three menu buttons, a divider, three icon buttons
/// and the Rotate field.
pub(super) const GROUP_WIDTH: f32 = 3. * MENU_BUTTON
    + 11.
    + 3. * ICON_BUTTON
    + super::numeric_transforms::ROTATION_FIELD
    + 7. * GAP;
/// Width of the collapsed `Arrange ▾` button.
pub(super) const COMPACT_WIDTH: f32 = 80.;

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Visible(bool),
    Layer(bool),
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Layer(bool),
    Align(Arrange),
    Reflect(bool),
    Rotate,
    /// "Align to key object": designate the object Align and Distribute reference.
    KeyObject,
}

impl Command {
    pub(super) const HORIZONTAL: [Self; 3] = [
        Self::Align(Arrange::AlignLeft),
        Self::Align(Arrange::AlignHorizontal),
        Self::Align(Arrange::AlignRight),
    ];
    pub(super) const VERTICAL: [Self; 3] = [
        Self::Align(Arrange::AlignTop),
        Self::Align(Arrange::AlignVertical),
        Self::Align(Arrange::AlignBottom),
    ];
    pub(super) const DISTRIBUTE: [Self; 2] = [
        Self::Align(Arrange::DistributeHorizontal),
        Self::Align(Arrange::DistributeVertical),
    ];
    pub(super) const ORDER: [Self; 2] = [Self::Layer(true), Self::Layer(false)];
    pub(super) const TRANSFORM: [Self; 3] =
        [Self::Reflect(true), Self::Reflect(false), Self::Rotate];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Layer(true) => "Bring to front",
            Self::Layer(false) => "Send to back",
            Self::Align(Arrange::AlignLeft) => "Align left",
            Self::Align(Arrange::AlignHorizontal) => "Align center",
            Self::Align(Arrange::AlignRight) => "Align right",
            Self::Align(Arrange::AlignTop) => "Align top",
            Self::Align(Arrange::AlignVertical) => "Align middle",
            Self::Align(Arrange::AlignBottom) => "Align bottom",
            Self::Align(Arrange::DistributeHorizontal) => "Distribute horizontally",
            Self::Align(Arrange::DistributeVertical) => "Distribute vertically",
            Self::Reflect(true) => "Flip horizontal",
            Self::Reflect(false) => "Flip vertical",
            Self::Rotate => "Rotate 180°",
            Self::KeyObject => "Align to key object",
        }
    }

    /// Why the command is unavailable, for its tooltip.
    pub(super) fn requirement(self) -> &'static str {
        match self {
            Self::Layer(_) => "Select graphics or bonds",
            Self::Align(Arrange::DistributeHorizontal | Arrange::DistributeVertical) => {
                "Select at least three objects"
            }
            Self::Align(_) => "Select at least two objects",
            Self::Reflect(_) | Self::Rotate => "Select objects first",
            Self::KeyObject => "Select objects first",
        }
    }

    /// Disabled menu row standing in for the command's whole group.
    pub(super) fn unavailable(self) -> &'static str {
        match self {
            Self::Layer(_) => "Order needs graphics or bonds",
            Self::Align(Arrange::DistributeHorizontal | Arrange::DistributeVertical) => {
                "Distribute needs 3 objects"
            }
            Self::Align(_) => "Align needs 2 objects",
            Self::Reflect(_) | Self::Rotate => "Flip and rotate need a selection",
            Self::KeyObject => "Align to key object needs a selection",
        }
    }

    pub(super) fn message(self) -> Message {
        match self {
            Self::Layer(front) => Message::ObjectToolbar(Action::Layer(front)),
            Self::Align(action) => Message::Arrange(action),
            Self::Reflect(horizontal) => Message::Transform(if horizontal {
                Transform::FlipHorizontal
            } else {
                Transform::FlipVertical
            }),
            Self::Rotate => Message::Transform(Transform::Rotate(180.)),
            Self::KeyObject => Message::AlignToKeyObject,
        }
    }

    pub(super) fn enabled(self, app: &App, objects: usize) -> bool {
        if app.tab.joining.is_some() {
            return false;
        }
        if app.selected_model_view().is_some() {
            return matches!(self, Self::Rotate);
        }
        match self {
            Self::Layer(_) => {
                app.tab
                    .doc
                    .graphics
                    .iter()
                    .any(|g| app.tab.selected.contains(&g.id))
                    || app
                        .tab
                        .doc
                        .bonds
                        .iter()
                        .any(|b| app.tab.selected.contains(&b.a) && app.tab.selected.contains(&b.b))
            }
            Self::Align(Arrange::DistributeHorizontal | Arrange::DistributeVertical) => {
                objects >= 3
            }
            Self::Align(_) => objects >= 2,
            Self::Reflect(_) | Self::Rotate => !app.tab.selected.is_empty(),
            Self::KeyObject => !app.tab.selected.is_empty(),
        }
    }
}

impl App {
    pub(super) fn object_toolbar_action(&mut self, action: Action) {
        match action {
            Action::Visible(visible) => {
                self.appearance.arrange_controls = visible;
                self.save_preference(super::settings_page::Section::Drawing, "arrange controls");
            }
            Action::Layer(front) => self.layer_objects(front, true, true),
        }
    }

    /// Graphics and bond depth are distinct drawing layers. A mixed toolbar
    /// selection changes both in one history step, using the existing commands'
    /// ordering rules. Text and arrows have no editable stacking order.
    pub(super) fn layer_objects(&mut self, front: bool, graphics: bool, bonds: bool) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        if graphics {
            let edge = if front {
                self.tab
                    .doc
                    .graphics
                    .iter()
                    .map(|g| g.layer)
                    .max()
                    .unwrap_or(0)
                    .max(0)
                    .saturating_add(1)
            } else {
                self.tab
                    .doc
                    .graphics
                    .iter()
                    .map(|g| g.layer)
                    .min()
                    .unwrap_or(0)
                    .min(0)
                    .saturating_sub(1)
            };
            for graphic in &mut self.tab.doc.graphics {
                if self.tab.selected.contains(&graphic.id) {
                    graphic.layer = edge;
                }
            }
        }
        if bonds {
            let edge = if front {
                self.tab
                    .doc
                    .bonds
                    .iter()
                    .map(|b| b.z_order)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1)
            } else {
                self.tab
                    .doc
                    .bonds
                    .iter()
                    .map(|b| b.z_order)
                    .min()
                    .unwrap_or(0)
                    .min(-1)
                    .saturating_sub(1)
            };
            for bond in &mut self.tab.doc.bonds {
                if self.tab.selected.contains(&bond.a) && self.tab.selected.contains(&bond.b) {
                    bond.z_order = edge;
                }
            }
        }
        self.changed(before);
    }

    /// Arrange group for the context row. `left` is its x offset over the
    /// canvas, which anchors the menus under their buttons.
    pub(super) fn arrange_group(&self, left: f32, compact: bool) -> Element<'_, Message> {
        let objects = self.alignment_count();
        let open = |page, x| Message::ContextMenu(context_menu::Action::Open(page, x));
        if compact {
            // Every arrange command needs a selection.
            let enabled = !self.tab.selected.is_empty();
            return self.menu_anchor(
                reshiki::accessibility::button(
                    "arrange-compact",
                    "Arrange: align, distribute, order, flip and rotate",
                    row![text("Arrange").size(12), workspace::caret(9.)]
                        .spacing(5)
                        .align_y(Alignment::Center),
                )
                .width(COMPACT_WIDTH)
                .padding([7, 9])
                .style(workspace::control(false))
                .on_press_maybe(enabled.then(|| open(Page::Arrange, left))),
                if enabled {
                    "Align, distribute, order, flip and rotate"
                } else {
                    "Arrange · Select objects first"
                },
            );
        }
        // Each menu's commands share one availability rule; `icon` stands for them.
        let menu = |icon: Command, page, name: &str, index: f32| {
            let enabled = icon.enabled(self, objects);
            self.menu_anchor(
                reshiki::accessibility::button(
                    format!("arrange-menu-{page:?}"),
                    name,
                    row![
                        canvas(Glyph(icon, enabled)).width(24).height(24),
                        workspace::caret(9.)
                    ]
                    .spacing(1)
                    .align_y(Alignment::Center),
                )
                .width(MENU_BUTTON)
                .padding([3, 3])
                .style(workspace::control(false))
                .on_press_maybe(enabled.then(|| open(page, left + index * (MENU_BUTTON + GAP)))),
                if enabled {
                    name.to_owned()
                } else {
                    format!("{name} · {}", icon.requirement())
                },
            )
        };
        let mut group = row![
            menu(
                Command::Align(Arrange::AlignLeft),
                Page::AlignObjects,
                "Align",
                0.
            ),
            menu(
                Command::Align(Arrange::DistributeHorizontal),
                Page::Distribute,
                "Distribute",
                1.
            ),
            menu(Command::Layer(true), Page::Order, "Order", 2.),
            workspace::divider(),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center);
        for command in Command::TRANSFORM {
            let enabled = command.enabled(self, objects);
            let keys = super::shortcuts::label(&command.message()).filter(|_| enabled);
            group = group.push(workspace::hover_keys(
                reshiki::accessibility::button(
                    match command {
                        Command::Reflect(true) => "arrange-flip-horizontal",
                        Command::Reflect(false) => "arrange-flip-vertical",
                        _ => "arrange-rotate",
                    },
                    command.name(),
                    canvas(Glyph(command, enabled)).width(24).height(24),
                )
                .width(ICON_BUTTON)
                .padding(3)
                .on_press_maybe(enabled.then(|| command.message()))
                .style(workspace::control(false)),
                &match (enabled, command) {
                    (false, _) => format!("{} · {}", command.name(), command.requirement()),
                    (true, Command::Reflect(_)) => {
                        format!("{}\nPreserves stereochemistry", command.name())
                    }
                    _ => command.name().to_owned(),
                },
                keys,
                tooltip::Position::Bottom,
            ));
        }
        group
            .push(self.rotation_field(Command::Rotate.enabled(self, objects)))
            .into()
    }
}

struct Glyph(Command, bool);
impl<Message> canvas::Program<Message> for Glyph {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        theme: &iced::Theme,
        bounds: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Path, Stroke};
        use iced::{Point, Size};
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let colors = crate::appearance::panel_colors(theme);
        let ink = if self.1 {
            theme.palette().text
        } else {
            colors.disabled
        };
        let line = |frame: &mut canvas::Frame, points: &[(f32, f32)]| {
            frame.stroke(
                &Path::new(|p| {
                    if let Some((&(x, y), rest)) = points.split_first() {
                        p.move_to(Point::new(x, y));
                        for &(x, y) in rest {
                            p.line_to(Point::new(x, y));
                        }
                    }
                }),
                Stroke::default().with_width(1.5).with_color(ink),
            );
        };
        let rect = |frame: &mut canvas::Frame, x, y, w, h, filled| {
            let path = Path::rectangle(Point::new(x, y), Size::new(w, h));
            if filled {
                frame.fill(&path, ink);
            } else {
                frame.stroke(&path, Stroke::default().with_width(1.3).with_color(ink));
            }
        };
        match self.0 {
            Command::Layer(front) => {
                rect(&mut frame, 3., 3., 12., 12., !front);
                // Clear the overlap so the foreground rectangle reads as stacked.
                frame.fill(
                    &Path::rectangle(Point::new(9., 9.), Size::new(12., 12.)),
                    colors.panel,
                );
                rect(&mut frame, 9., 9., 12., 12., front);
            }
            Command::Align(action) => {
                let transpose = matches!(
                    action,
                    Arrange::AlignTop
                        | Arrange::AlignVertical
                        | Arrange::AlignBottom
                        | Arrange::DistributeVertical
                );
                let map = |x, y| if transpose { (y, x) } else { (x, y) };
                let bar = |frame: &mut canvas::Frame, x, y, w, h| {
                    if transpose {
                        rect(frame, y, x, h, w, true);
                    } else {
                        rect(frame, x, y, w, h, true);
                    }
                };
                if matches!(
                    action,
                    Arrange::DistributeHorizontal | Arrange::DistributeVertical
                ) {
                    line(&mut frame, &[map(3., 2.), map(3., 22.)]);
                    line(&mut frame, &[map(21., 2.), map(21., 22.)]);
                    for (x, y, h) in [(3., 7., 10.), (10., 4., 16.), (18., 9., 6.)] {
                        bar(&mut frame, x, y, 3., h);
                    }
                } else {
                    let anchor = match action {
                        Arrange::AlignLeft | Arrange::AlignTop => 3.,
                        Arrange::AlignRight | Arrange::AlignBottom => 21.,
                        _ => 12.,
                    };
                    line(&mut frame, &[map(anchor, 2.), map(anchor, 22.)]);
                    for (y, w) in [(5., 13.), (14., 8.)] {
                        let x = if anchor == 3. {
                            4.
                        } else if anchor == 21. {
                            20. - w
                        } else {
                            12. - w / 2.
                        };
                        bar(&mut frame, x, y, w, 5.);
                    }
                }
            }
            Command::Reflect(horizontal) => {
                let map = |x, y| if horizontal { (x, y) } else { (y, x) };
                line(&mut frame, &[map(12., 2.), map(12., 22.)]);
                line(
                    &mut frame,
                    &[map(8., 5.), map(3., 18.), map(8., 18.), map(8., 5.)],
                );
                line(
                    &mut frame,
                    &[map(16., 5.), map(21., 18.), map(16., 18.), map(16., 5.)],
                );
            }
            Command::KeyObject => {
                // A key glyph on the glyph grid: ring, shaft and two teeth.
                frame.stroke(
                    &Path::circle(Point::new(8., 8.), 4.5),
                    Stroke::default().with_width(1.5).with_color(ink),
                );
                line(&mut frame, &[(11., 11.), (21., 21.)]);
                line(&mut frame, &[(15., 14.), (18., 11.)]);
                line(&mut frame, &[(18., 17.), (21., 14.)]);
            }
            Command::Rotate => {
                frame.stroke(
                    &Path::new(|p| {
                        p.move_to(Point::new(4., 14.));
                        p.bezier_curve_to(
                            Point::new(1., 2.),
                            Point::new(22., 2.),
                            Point::new(20., 14.),
                        );
                    }),
                    Stroke::default().with_width(1.5).with_color(ink),
                );
                line(&mut frame, &[(16., 11.), (20., 15.), (23., 10.)]);
                frame.fill_text(canvas::Text {
                    content: "180°".into(),
                    position: Point::new(2., 14.),
                    size: iced::Pixels(9.),
                    color: ink,
                    ..Default::default()
                });
            }
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;

//! The read-only editor a web page can mount: the drawing with pan and zoom,
//! which the page can load, save and export but the user cannot change.
use super::{
    App, Edit, Message, cube, equipment,
    workspace::{error_text, hover_hint, muted_text, panel},
    xtb,
};
use crate::canvas::{MoleculeCanvas, State, layered::canvas, viewer::Viewer};
use iced::widget::{Row, column, container, sensor, text, tooltip};
use iced::{Alignment, Element, Length};

/// Whether a read-only editor acts on `message`. Only what moves the view,
/// finishes showing the drawing or comes from the page is listed, so a new
/// command is refused until it is added here.
pub(super) fn allows(message: &Message) -> bool {
    match message {
        Message::Tab(_, message) => allows(message),
        Message::Canvas(edit) => edit.is_camera(),
        Message::Fit
        | Message::Zoom(_)
        | Message::Viewport(_)
        | Message::WindowSize(_)
        | Message::ModifiersChanged(_)
        | Message::Accessibility(_)
        | Message::LabelsReady(..)
        | Message::Cube(cube::Action::Built(..))
        | Message::Equipment(equipment::Action::LibrariesLoaded(..))
        // Rebuilds the surfaces a drawing was saved with.
        | Message::Xtb(xtb::Action::Esp(xtb::esp::Action::Done(..))) => true,
        #[cfg(target_arch = "wasm32")]
        Message::Host(request) => !matches!(
            request,
            crate::web::Request::Drag(_) | crate::web::Request::Drop(_)
        ),
        _ => false,
    }
}

impl App {
    /// The drawing over a bar with the status and the zoom controls.
    pub(super) fn viewer(&self) -> Element<'_, Message> {
        let scope = self.canvas_scope();
        let drawing: Element<'_, Edit> = canvas(Viewer(MoleculeCanvas {
            keyboard_target: None,
            keyboard_marker: false,
            ..self.molecule_canvas()
        }))
        .sync_state(|viewer, state| viewer.0.sync_pointer(state))
        .shifted(State::shifts)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
        let drawing = sensor(drawing.map(move |edit| Message::CanvasInput(scope, edit)))
            .on_show(Message::Viewport)
            .on_resize(Message::Viewport);
        let status = text(self.status.lines().next().unwrap_or_default())
            .size(11)
            .wrapping(text::Wrapping::None)
            .style(if self.error { error_text } else { muted_text });
        let status = container(hover_hint(
            status,
            self.status.as_str(),
            tooltip::Position::Top,
        ))
        .width(Length::Fill)
        .clip(true);
        let bar = Row::with_children([status.into()])
            .extend(self.zoom_controls())
            .spacing(8)
            .align_y(Alignment::Center)
            .height(32);
        reshiki::accessibility::focus_scope(column![
            drawing,
            container(bar)
                .id("status-bar")
                .padding([6, 14])
                .style(panel)
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Tool, inline_text};
    use super::*;
    use crate::canvas::Navigation;
    use iced::Vector;
    use reshiki::document::{Document, Point};

    fn viewer() -> App {
        let (mut app, _) = App::with_startup(crate::session::Arguments {
            read_only: true,
            ..Default::default()
        });
        let mut doc = Document::default();
        doc.add_atom("N", Point::default());
        assert_eq!(app.host_load(doc, vec![], None, None), Ok(()));
        app
    }

    #[test]
    fn user_actions_leave_the_drawing_as_it_was() {
        let mut app = viewer();
        let (doc, front) = (app.tab.doc.clone(), app.host_front());
        let tool = app.tool;
        app.tab.selected = doc.object_ids().collect();
        let click = || Message::Canvas(Edit::Click(Point::new(80., 0.)));
        for message in [
            Message::Tool(Tool::Atom),
            click(),
            Message::CanvasInput(app.canvas_scope(), Edit::Click(Point::new(80., 0.))),
            Message::Tab(app.tab.id, Box::new(click())),
            Message::Canvas(Edit::Touch(vec![Edit::Click(Point::new(80., 0.))])),
            Message::Delete,
            Message::Paste,
            Message::New,
            Message::InlineText(inline_text::Action::Begin(None, Point::new(-180., 0.))),
            Message::Undo,
            Message::Redo,
        ] {
            let _ = app.update(message);
        }
        assert!(super::super::same_drawing(&app.tab.doc, &doc));
        assert_eq!(app.host_front(), front);
        assert!(app.tool == tool);
        assert!(app.tab.inline_text.is_none());
        assert!(!app.dirty());
    }

    #[test]
    fn undo_and_redo_are_refused_even_with_history() {
        let mut app = viewer();
        let before = app.tab.doc.clone();
        app.tab.doc.add_atom("O", Point::new(42., 0.));
        app.changed(before);
        assert!(app.tab.history.can_undo());
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc.atoms.len(), 2);
    }

    #[test]
    fn the_view_still_moves_and_the_page_still_loads_and_saves() {
        let mut app = viewer();
        let front = app.host_front();
        let zoom = app.tab.camera.zoom;
        let _ = app.update(Message::Zoom(1.25));
        assert!(app.tab.camera.zoom > zoom);
        let center = app.tab.camera.center;
        let moved = Navigation::Pan(Vector::new(20., 5.));
        let _ = app.update(Message::CanvasInput(
            app.canvas_scope(),
            Edit::Navigate(moved, Vector::ZERO),
        ));
        assert_ne!(app.tab.camera.center, center);
        assert_eq!(app.host_front(), front);
        assert!(!app.dirty());
        assert_eq!(app.host_snapshot(None).map(|doc| doc.atoms.len()), Ok(1));
        let next = Document::default();
        assert_eq!(app.host_load(next, vec![], None, Some(&front)), Ok(()));
        assert!(app.tab.doc.atoms.is_empty());
        assert!(!app.dirty());
    }

    #[test]
    fn a_loaded_drawing_gets_its_stereo_labels_without_input() {
        use reshiki::atom_labels::refresh::Refresh;
        let mut app = viewer();
        let mut doc = Document::default();
        doc.atom_labels.stereo = true;
        let center = doc.add_atom("C", Point::default());
        for (element, x, y, display) in [
            ("F", 28., 0., "wedge"),
            ("Cl", -14., -24., "plain"),
            ("Br", -14., 24., "plain"),
        ] {
            let atom = doc.add_atom(element, Point::new(x, y));
            doc.add_bond(center, atom, 1, display);
        }
        assert_eq!(app.host_load(doc, vec![], None, None), Ok(()));
        // The tail host.rs runs after a load: one job, however often it runs.
        assert_eq!(app.sync_drawing_follow_ups(false).units(), 1);
        assert_eq!(app.sync_drawing_follow_ups(false).units(), 0);
        let front = app.host_front();
        let key = app.tab.label_refresh.pending_key().unwrap();
        let labels = Refresh::calculate(&app.tab.doc, &Refresh::default());
        let ready = Message::LabelsReady(key, labels.map(std::sync::Arc::new));
        let _ = app.update(Message::Tab(app.tab.id, Box::new(ready)));
        assert!(app.tab.doc.atom(center).unwrap().cip_label.is_some());
        assert_eq!(app.host_front(), front);
        assert!(!app.dirty());
    }

    #[test]
    fn a_host_theme_overrides_the_interface_but_not_the_setting() {
        for dark in [true, false] {
            let (mut app, _) = App::with_startup(crate::session::Arguments {
                host_dark: Some(dark),
                ..Default::default()
            });
            let mode = app.appearance.mode;
            assert_eq!(app.dark_interface(), dark);
            app.host_dark = Some(!dark);
            assert_eq!(app.dark_interface(), !dark);
            assert!(app.appearance.mode == mode);
            app.host_dark = None;
            assert_eq!(app.dark_interface(), mode.is_dark(app.tab.doc.canvas_theme));
        }
    }
}

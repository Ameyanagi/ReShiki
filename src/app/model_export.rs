//! Export the selected stored conformer through the usual file workflow.

use super::{
    App, Message,
    figure_export::{Kind, Prepared},
    inspector::Action,
    workspace::{hover_hint, muted_text},
};
use iced::{
    Alignment, Element, Length, Task,
    widget::{column, row, text, tooltip},
};
use reshiki::{
    clipboard::CopyFormat,
    document::Document,
    model_export::{self, Format},
};

const DEFAULT_STL_SIZE: &str = "100";

impl App {
    fn model_export_index(&self) -> Option<usize> {
        if self.tab.selected.is_empty() && self.tab.doc.models.len() == 1 {
            return Some(0);
        }
        self.selected_model()?.1
    }

    pub(super) fn model_copy_index(&self) -> Option<usize> {
        self.selected_model()?.1
    }

    pub(super) fn model_copy_target(
        &self,
        format: CopyFormat,
    ) -> Result<(usize, Format), &'static str> {
        if !format.available() {
            return Err(
                "GLB and STL file copy needs the desktop clipboard. Use Export to save a file.",
            );
        }
        let index = self
            .model_copy_index()
            .ok_or("Select one 3D model to copy.")?;
        if self.model_stale(index) {
            return Err("Update the 3D model before copying it.");
        }
        if self.tab.busy {
            return Err("Wait for the current operation to finish.");
        }
        let output = match format {
            CopyFormat::Glb => Format::Glb,
            CopyFormat::Stl => Format::Stl {
                longest_mm: self
                    .stl_size_mm()
                    .ok_or("Enter a positive STL size in Export.")?,
            },
            _ => return Err("Choose GLB or STL for the 3D model."),
        };
        Ok((index, output))
    }

    fn stl_size(&self) -> &str {
        self.tab
            .inspector_ui
            .stl_size
            .as_deref()
            .unwrap_or(DEFAULT_STL_SIZE)
    }

    fn stl_size_mm(&self) -> Option<f32> {
        self.stl_size()
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.)
    }

    pub(super) fn export_3d_model(&mut self, format: Format) -> Task<Message> {
        if self.tab.busy || self.figure_exporting.is_some() {
            return Task::none();
        }
        let Some(index) = self.model_export_index() else {
            self.status = "Select one 3D model to export.".into();
            self.error = true;
            return Task::none();
        };
        if self.model_stale(index) {
            self.status = "Update the 3D model before exporting it.".into();
            self.error = true;
            return Task::none();
        }
        self.figure_exporting = Some(crate::app::figure_export::Origin::Other);
        self.error = false;
        let extension = format.extension();
        self.status = format!(
            "Preparing {} export…",
            super::export_format_label(extension)
        );
        let doc = self.tab.doc.clone();
        let stem = self.export_stem();
        Task::perform(encode_model(doc, index, format), std::convert::identity).then(
            move |result| match result {
                Ok(bytes) => {
                    Prepared::new(bytes, extension, stem.clone(), Vec::new(), Kind::Figure).start()
                }
                Err(error) => Task::done(Message::FigureExported(Err(error))),
            },
        )
    }

    pub(super) fn model_export_controls(&self) -> Option<Element<'_, Message>> {
        if self.tab.doc.models.is_empty() {
            return None;
        }
        let index = self.model_export_index();
        let label = index.and_then(|i| self.tab.doc.models.get(i)).map_or_else(
            || "3D model".to_owned(),
            |model| format!("3D model · {}", super::models3d::name(model.style)),
        );
        let stale = index.is_some_and(|index| self.model_stale(index));
        let enabled =
            index.is_some() && !stale && !self.tab.busy && self.figure_exporting.is_none();
        let size = self.stl_size();
        let millimeters = self.stl_size_mm();
        let export = |format| Message::InspectorAction(Action::ExportModel(format));
        let button = |id, label, name, hint, message| {
            hover_hint(
                reshiki::accessibility::button(id, name, text(label).size(12))
                    .padding([7, 9])
                    .style(super::workspace::control(false))
                    .on_press_maybe(message),
                hint,
                tooltip::Position::Bottom,
            )
        };
        let stl_options = self.tab.inspector_ui.stl_options && enabled;
        let note = if index.is_none() {
            Some("Select one 3D model to export.")
        } else if stale {
            Some("Update the 3D model before exporting it.")
        } else if stl_options && millimeters.is_none() {
            Some("Enter a positive size in millimeters.")
        } else {
            None
        };
        Some(
            column![
                row![
                    text(label).size(12).width(Length::Fill),
                    button(
                        "export-model-glb",
                        model_export::GLB_LABEL,
                        model_export::GLB_LABEL,
                        "Color 3D model for PowerPoint and other viewers",
                        enabled.then(|| export(Format::Glb))
                    ),
                    button(
                        "export-model-stl",
                        "STL…",
                        "Export 3D-printing mesh as STL",
                        "STL mesh for 3D printing",
                        enabled
                            .then_some(Message::InspectorAction(Action::StlOptions(!stl_options)))
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                stl_options.then(|| column![
                    row![
                        text("Longest dimension").size(12),
                        reshiki::accessibility::text_input(
                            "export-model-stl-size",
                            "STL longest dimension (mm)",
                            DEFAULT_STL_SIZE,
                            size
                        )
                        .style(crate::appearance::input_style)
                        .on_input(|value| Message::InspectorAction(Action::StlSize(value)))
                        .size(12)
                        .padding(5)
                        .width(62),
                        text("mm").size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    row![button(
                        "export-model-stl-save",
                        "Save STL…",
                        "Save STL",
                        "Save the 3D-printing mesh",
                        millimeters.map(|longest_mm| export(Format::Stl { longest_mm })),
                    )]
                ]
                .spacing(4)),
                note.map(|note| text(note).size(11).style(muted_text)),
            ]
            .spacing(4)
            .into(),
        )
    }
}

/// File export and clipboard copy use the same stored model and encoder.
pub(super) async fn encode_model(
    doc: Document,
    index: usize,
    format: Format,
) -> Result<Vec<u8>, String> {
    #[cfg(target_arch = "wasm32")]
    crate::web::after_paint().await;
    reshiki::task::spawn_blocking(move || {
        let model = doc.models.get(index).ok_or("The 3D model is missing.")?;
        model_export::encode(&doc, model, format)
    })
    .await
    .map_err(|error| format!("Could not prepare the 3D model: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::{
        document::Point,
        models3d::{ForceField, Model3d, Placed},
    };

    fn add_model(app: &mut App, label: &str, x: f32) -> u64 {
        let doc = &mut app.tab.doc;
        let id = doc.add_atom(label, Point::new(x, 0.));
        doc.models.push(Model3d::new(
            doc,
            vec![Placed { id, xyz: [0.; 3] }],
            vec![],
            ForceField::default(),
        ));
        id
    }

    #[test]
    fn only_a_single_model_is_the_export_target() {
        let (mut app, _) = App::new();
        assert_eq!(app.model_export_index(), None);
        let first = add_model(&mut app, "O", 0.);
        assert_eq!(app.model_export_index(), Some(0));
        let second = add_model(&mut app, "N", 40.);
        assert_eq!(app.model_export_index(), None);
        app.tab.selected = vec![second];
        assert_eq!(app.model_export_index(), Some(1));
        app.tab.selected.push(first);
        assert_eq!(app.model_export_index(), None);
    }

    #[tokio::test]
    async fn wave_one_stl_size_only_appears_after_choosing_stl() {
        use crate::app::{InspectorTab, drawing_polish_qa::Ui};
        let (mut app, _) = App::new();
        app.tab.busy = false;
        add_model(&mut app, "O", 0.);
        let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
        let _ = app.update(Message::Inspector(InspectorTab::Export));
        let nodes = ui.semantics(&app).nodes;
        assert!(nodes.iter().all(|node| node.id != "export-model-stl-size"));
        ui.activate(&mut app, "export-model-stl");
        let nodes = ui.semantics(&app).nodes;
        assert!(nodes.iter().any(|node| node.id == "export-model-stl-size"));
        assert!(nodes.iter().any(|node| node.id == "export-model-stl-save"));
    }
}

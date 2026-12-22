//! Open and place sampled surfaces on the models they describe.

use super::widgets::{Fit, Segment, segmented};
use super::{
    App, InspectorTab, Message,
    document_tab::{DocumentTab, TabId},
};
use iced::widget::{Space, column, container, pick_list, row, slider, text};
use iced::{Alignment, Color, Element, Length, Task};
use reshiki::document::Document;
use reshiki::models3d::{
    self, Display,
    surface::{
        draw,
        mesh::Mesh,
        volume::{self, Esp, EspUnits, Volume},
    },
};
use reshiki::{qcdata::Settings, science};
use std::{path::Path, sync::Arc};

#[derive(Debug, Clone)]
pub struct Import {
    drawing: Document,
    warnings: Vec<String>,
}

pub(super) fn prepare(path: &Path, bytes: &[u8]) -> Result<Import, String> {
    let cube = reshiki::qcread::cube::read(&super::import::name(path), bytes)
        .map_err(|e| e.to_string())?;
    let (mut drawing, mut warnings) = super::frames_import::drawing(&cube.geometry)?;
    warnings.extend(cube.warning);
    let model = drawing.models.first_mut().ok_or("The cube has no model")?;
    let mut volume = Volume {
        geometry: cube.geometry,
        fields: cube.fields,
        placed: None,
        snapshot: None,
        panels: vec![],
        computed: None,
    };
    volume.placed = volume.placement(0);
    model.volume = Some(volume);
    drawing.require_version(reshiki::document::CUBE_SURFACES);
    Ok(Import { drawing, warnings })
}

#[derive(Default)]
pub(super) struct State {
    building: Option<u64>,
    synced: Option<(u64, u64, usize, u64)>,
    failed: Vec<(u64, String)>,
    sliding: Option<(u64, u64, usize, bool)>,
    panel_reveal: Option<PanelReveal>,
}

struct PanelReveal {
    mesh: u64,
    model: usize,
    document: (TabId, u64, u64),
    camera: crate::canvas::Camera,
}

#[derive(Clone, Debug)]
pub enum Action {
    Built(u64, Result<Meshes, String>),
    Edit(usize, Edit),
    /// Text typed in the Fixed ESP range field, applied once it is a range.
    RangeText(usize, String),
}

#[derive(Clone)]
pub struct Meshes(pub Arc<[Mesh; 2]>);

impl std::fmt::Debug for Meshes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Cube meshes")
            .field(&self.0.iter().map(|m| m.triangles.len()).collect::<Vec<_>>())
            .finish()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Field(usize),
    Iso(f32),
    Hide,
    RemoveComputed,
    Panel,
    RemovePanel(usize),
    Map(usize, usize),
    Unmap,
    /// A cube ESP's symmetric range in its own units; `None` is automatic.
    Range(Option<f32>),
    /// Every editable computed ESP's symmetric range (a.u.) in one Undo step, so
    /// molecules compare on one scale; `None` returns each to its own.
    Scale(Option<f32>),
    Release,
}

const KCAL_PER_HARTREE: f32 = reshiki::qcdata::KCAL_PER_HARTREE as f32;
/// Quick Fixed ESP ranges, ± kcal/mol.
const ESP_PRESETS: [f32; 3] = [25., 50., 75.];

fn matching(
    tab: &DocumentTab,
    incoming: &Volume,
    snapshot_only: bool,
) -> Option<(usize, Arc<reshiki::qcdata::Frame>)> {
    tab.doc
        .models
        .iter()
        .enumerate()
        .find_map(|(index, model)| {
            if model.cell.is_some() || (model.volume.is_none() && !model.is_file_derived()) {
                return None;
            }
            if model.volume.as_ref().is_some_and(Volume::needs_esp_fields) != snapshot_only {
                return None;
            }
            let points = model.in_frame_order(model.points(&tab.doc)?);
            if model
                .volume
                .as_ref()
                .is_some_and(|volume| !volume.matches(&points))
            {
                return None;
            }
            Some((index, incoming.geometry_for(&points)?))
        })
}

impl App {
    pub(super) fn open_cube(&mut self, path: &Path, mut cube: Import) -> Task<Message> {
        let name = super::import::name(path);
        let Some(mut incoming) = cube
            .drawing
            .models
            .first_mut()
            .and_then(|m| m.volume.take())
        else {
            return Task::none();
        };
        let tabs =
            || std::iter::once(&self.tab).chain(self.strip().filter(|t| t.id != self.tab.id));
        let target = tabs().find_map(|tab| {
            matching(tab, &incoming, false).map(|(index, geometry)| (tab.id, index, geometry))
        });
        let separate_esp =
            target.is_none() && tabs().any(|tab| matching(tab, &incoming, true).is_some());
        let index = if let Some((id, index, geometry)) = target {
            if let Some(tab) = self.tab_index(id) {
                self.select_tab(tab);
            }
            incoming.geometry = geometry;
            if !self.place_volume(index, incoming) {
                return Task::none();
            }
            let _ = self.xtb_action(super::xtb::Action::Palette(
                super::xtb::palette::Action::View(super::xtb::View::Summary),
            ));
            index
        } else {
            let Some(model) = cube.drawing.models.first_mut() else {
                return Task::none();
            };
            model.volume = Some(incoming);
            self.open_target(None);
            self.show_opened(cube.drawing, None);
            self.tab.untitled_name = Some(name.clone());
            self.tab.mark_saved(Document::default());
            0
        };
        if let Some(model) = self.tab.doc.models.get(index) {
            self.set_selection(model.linked_ids(&self.tab.doc));
        }
        let _ = self.show_inspector_tab(InspectorTab::Properties);
        self.tab
            .inspector_ui
            .update(super::inspector::Action::ModelControls(true));
        self.error = false;
        self.file_opened(path);
        self.status = if separate_esp {
            format!("Opened {name} separately · matching ESP is a snapshot")
        } else {
            format!("Opened {name} · Cube surfaces in 3D model controls")
        };
        for warning in cube.warnings {
            self.status.push_str(" · ");
            self.status.push_str(&warning);
        }
        Task::none()
    }

    pub(super) fn place_volume(&mut self, index: usize, incoming: Volume) -> bool {
        let before = self.tab.doc.clone();
        if !self.attach_volume(index, incoming) {
            return false;
        }
        self.changed(before);
        !self.error
    }

    pub(super) fn attach_volume(&mut self, index: usize, incoming: Volume) -> bool {
        let Some(model) = self.tab.doc.models.get_mut(index) else {
            return false;
        };
        if let Some(volume) = &mut model.volume {
            if let Err(error) = volume.attach(incoming) {
                self.status = error.into();
                self.error = true;
                return false;
            }
        } else {
            model.volume = Some(incoming);
        }
        if model.display == Display::TwoD {
            models3d::set_display(&mut self.tab.doc, index, Display::ThreeD);
        }
        models3d::require_version(&mut self.tab.doc);
        true
    }

    pub(super) fn cube_sync(&mut self) -> Task<Message> {
        if self.cubes.building.is_some() {
            return Task::none();
        }
        let doc = self.display_document();
        let stamp = (
            self.tab.file_epoch,
            self.tab.revision,
            std::ptr::from_ref(doc) as usize,
            draw::generation(),
        );
        if self.cubes.synced == Some(stamp) {
            return Task::none();
        }
        let needs_mesh = |model: &models3d::Model3d| {
            let build = draw::volume_build(doc, model)?;
            let key = draw::volume_key(&build);
            (draw::registered(key).is_none() && !self.cubes.failed.iter().any(|(k, _)| *k == key))
                .then_some((key, build, model.atoms.len() + model.hydrogens.len()))
        };
        let next = doc.models.iter().find_map(|model| {
            let volume = model.volume.as_ref()?;
            needs_mesh(model).or_else(|| {
                if volume.panels.is_empty() {
                    return None;
                }
                models3d::panels(doc, model)
                    .iter()
                    .find_map(|(panel, _)| needs_mesh(panel))
            })
        });
        self.cubes.synced = Some(stamp);
        let Some((key, build, atoms)) = next else {
            return Task::none();
        };
        self.cubes.building = Some(key);
        Task::perform(
            async move {
                #[cfg(target_arch = "wasm32")]
                let outcome = reshiki::browser_render::cube::meshes(build, atoms).await;
                #[cfg(not(target_arch = "wasm32"))]
                let outcome = reshiki::task::spawn_blocking(move || build.meshes(atoms))
                    .await
                    .map_err(|e| format!("The cube surface worker stopped: {e}"))
                    .and_then(|r| r);
                outcome.map(Meshes)
            },
            move |outcome| Message::Cube(Action::Built(key, outcome)),
        )
    }

    pub(super) fn invalidate_cube_sync(&mut self) {
        self.cubes.synced = None;
    }

    pub(super) fn cube_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Built(key, outcome) => {
                if self.cubes.building == Some(key) {
                    self.cubes.building = None;
                    self.cubes.synced = None;
                }
                let reveal = self.cubes.panel_reveal.take_if(|panel| panel.mesh == key);
                match outcome {
                    Ok(meshes) => {
                        draw::register(key, meshes.0);
                        // The surface can add an automatic ESP legend after placement.
                        // Respect navigation or edits made while its mesh was building.
                        if let Some(panel) = reveal
                            && panel.document
                                == (self.tab.id, self.tab.file_epoch, self.tab.revision)
                            && panel.camera.center == self.tab.camera.center
                            && panel.camera.zoom == self.tab.camera.zoom
                        {
                            self.reveal_model_panels(panel.model);
                        } else if self.tab.fit_to_view
                            && self
                                .tab
                                .doc
                                .models
                                .iter()
                                .any(|model| draw::key(&self.tab.doc, model) == Some(key))
                        {
                            self.fit();
                        }
                    }
                    Err(error) => {
                        self.cubes.failed.push((key, error));
                        if self.cubes.failed.len() > 24 {
                            self.cubes.failed.remove(0);
                        }
                    }
                }
            }
            Action::Edit(index, edit) => {
                if matches!(edit, Edit::Scale(_)) {
                    self.tab.xtb.esp_range_draft = None;
                }
                self.edit_cube(index, edit, false);
            }
            Action::RangeText(index, typed) => {
                if let Ok(kcal) = typed.trim().trim_start_matches('±').parse::<f32>()
                    && kcal.is_finite()
                    && kcal > 0.
                {
                    self.edit_cube(index, Edit::Scale(Some(kcal / KCAL_PER_HARTREE)), true);
                }
                self.tab.xtb.esp_range_draft = Some((typed, computed_limit(&self.tab.doc)));
            }
        }
        Task::none()
    }

    /// Edit model `index`'s surface; Scale edits all redrawable computed ESPs.
    /// Typing, like sliding, continues one Undo step.
    fn edit_cube(&mut self, index: usize, edit: Edit, typed: bool) {
        let slider = match edit {
            Edit::Iso(_) => Some(false),
            Edit::Range(Some(_)) => Some(true),
            Edit::Scale(_) if typed => Some(true),
            _ => None,
        };
        let continuing = slider.is_some_and(|range| {
            self.cubes.sliding == Some((self.tab.file_epoch, self.tab.revision, index, range))
        });
        self.cubes.sliding = None;
        if self.tab.busy
            || self.tab.optimization.is_some()
            || matches!(edit, Edit::Release)
            || (self.selected_model().and_then(|(_, model)| model) != Some(index)
                && self.xtb_esp_controls_index() != Some(index))
        {
            return;
        }
        if matches!(edit, Edit::RemoveComputed) {
            self.xtb_esp_remove(index);
            return;
        }
        let before = self.tab.doc.clone();
        let targets = if matches!(edit, Edit::Scale(_)) {
            0..self.tab.doc.models.len()
        } else {
            index..index + 1
        };
        let (mut changed, mut added_panel) = (false, false);
        for target in targets {
            let Some(volume) =
                (self.tab.doc.models.get_mut(target)).and_then(|m| m.volume.as_mut())
            else {
                continue;
            };
            apply(volume, edit, &before);
            let old = before.models.get(target).and_then(|m| m.volume.as_ref());
            added_panel |= old.is_some_and(|v| v.panels.len() < volume.panels.len());
            if old.and_then(|v| v.placed) != volume.placed {
                volume.snapshot = None;
            }
            changed |= old != Some(volume);
        }
        if changed {
            self.changed_continuing(before, continuing);
            if added_panel && !self.error {
                self.reveal_model_panels(index);
                self.cubes.panel_reveal = self
                    .tab
                    .doc
                    .models
                    .get(index)
                    .and_then(|model| draw::volume_build(&self.tab.doc, model))
                    .map(|build| draw::volume_key(&build))
                    .filter(|&key| draw::registered(key).is_none())
                    .map(|mesh| PanelReveal {
                        mesh,
                        model: index,
                        document: (self.tab.id, self.tab.file_epoch, self.tab.revision),
                        camera: self.tab.camera,
                    });
            }
            self.cubes.sliding =
                slider.map(|range| (self.tab.file_epoch, self.tab.revision, index, range));
        }
    }

    /// Bring model `index` with its panels and captions into view.
    pub(super) fn reveal_model_panels(&mut self, index: usize) {
        if let Some(model) = self.tab.doc.models.get(index)
            && let Some((lo, hi)) = models3d::frame_with_panels(&self.tab.doc, model)
        {
            self.reveal_placed_figure(lo, hi);
        }
    }

    pub(super) fn cube_controls(
        &self,
        index: usize,
        enabled: bool,
        summary: bool,
    ) -> Option<Element<'_, Message>> {
        let model = self.tab.doc.models.get(index)?;
        let volume = model.volume.as_ref()?;
        let remove_esp = || {
            super::workspace::accessible_command(
                "cube.esp.remove",
                "Remove ESP surface",
                "Remove ESP surface",
            )
            .on_press_maybe(
                (enabled && self.xtb_drawing_idle())
                    .then_some(Message::Cube(Action::Edit(index, Edit::RemoveComputed))),
            )
        };
        if volume.needs_esp_fields() {
            let rebuild = self.xtb_esp_rebuild_controls(index)?;
            return Some(if summary {
                rebuild
            } else {
                column![rebuild, remove_esp()].spacing(6).into()
            });
        }
        let active = volume
            .placed
            .filter(|p| {
                !summary
                    || volume.computed.as_ref().is_some_and(|computed| {
                        p.field == computed.density
                            && p.esp.is_some_and(|esp| esp.field == computed.potential)
                    })
            })
            .and_then(|p| Some((p, volume.fields.get(p.field)?)));
        let edit = move |action| Message::Cube(Action::Edit(index, action));
        let choices: Vec<_> = volume
            .fields
            .iter()
            .enumerate()
            .filter(|(field, _)| {
                volume
                    .computed
                    .as_ref()
                    .is_none_or(|esp| esp.potential != *field)
            })
            .map(|(field, data)| Choice {
                field,
                label: data.data().label.clone(),
            })
            .collect();
        let mut controls = column![].spacing(6);
        let mut dock_range = None;
        if !summary {
            controls = controls.push(text("Cube surfaces").size(12));
        }
        if let Some(computed) = &volume.computed
            && (summary || active.is_some_and(|(p, _)| p.field == computed.density))
            && self.tab.doc.science.results.iter().any(|stored| {
                matches!(stored.result.settings, Settings::Xtb(_))
                    && science::result_key(&stored.result) == computed.result
            })
        {
            controls = controls.push(
                text("Qualitative (minimal basis)")
                    .size(11)
                    .style(super::workspace::muted_text),
            );
        }
        if enabled && !summary {
            controls = controls.push(
                pick_list(
                    choices.clone(),
                    active
                        .and_then(|(p, _)| choices.iter().find(|c| c.field == p.field))
                        .cloned(),
                    move |choice| edit(Edit::Field(choice.field)),
                )
                .placeholder("Choose a cube field")
                .width(Length::Fill),
            );
        }
        let button = |key, label, action| {
            super::workspace::accessible_command(control_id(summary, key), label, label)
                .on_press_maybe(enabled.then(|| edit(action)))
        };
        let place = |key, label, action| {
            super::widgets::place_button(control_id(summary, key), label, label)
                .on_press_maybe(enabled.then(|| edit(action)))
        };
        if let Some((placed, field)) = active {
            controls = controls.push(value_slider(
                "Isovalue",
                SliderValue {
                    value: placed.iso,
                    peak: field.peak(),
                    floor: volume.iso_floor(placed.field),
                    kcal: false,
                },
                enabled,
                move |v| edit(Edit::Iso(v)),
                edit(Edit::Release),
            ));
            if !summary
                && volume.iso_floor(placed.field).is_none()
                && let Some((density, potential)) = volume.mapping(placed.field)
            {
                let mapping: Element<'_, Message> = if placed.esp.is_some() {
                    button("cube.unmap", "Remove ESP mapping", Edit::Unmap).into()
                } else {
                    let action = button(
                        "cube.map",
                        "Map ESP onto density",
                        Edit::Map(density, potential),
                    );
                    let detail = volume.pair(density, potential).map_or_else(
                        String::new,
                        |(density, esp)| {
                            format!(
                                "Density {} · ESP {}",
                                density.data().label,
                                esp.data().label
                            )
                        },
                    );
                    super::workspace::hover_hint(
                        action,
                        detail,
                        iced::widget::tooltip::Position::Top,
                    )
                    .into()
                };
                controls = controls.push(mapping);
            }
            if let Some(esp) = placed.esp
                && let Some(limit) = draw::esp_limit(&self.tab.doc, model)
            {
                let range = self.cube_esp_range(index, enabled, summary, volume, esp, limit);
                if summary && !self.xtb.dock.inspector {
                    dock_range = Some(range);
                } else {
                    controls = controls.push(range);
                }
            }
            let panel = if volume
                .panels
                .iter()
                .any(|p| p.placement.field == placed.field)
            {
                Some(button(
                    "cube.panel.remove",
                    "Remove surface panel",
                    Edit::RemovePanel(placed.field),
                ))
            } else if volume.panels.len() < volume::MAX_PANELS {
                Some(place("cube.panel.add", "Place as panel", Edit::Panel))
            } else {
                None
            };
            let mut actions = row![].spacing(4);
            if !summary {
                actions = actions.push(button("cube.hide", "Hide surface", Edit::Hide));
            }
            if let Some(panel) = panel {
                actions = actions.push(panel);
            }
            controls = controls.push(actions.wrap());
            if let Some(key) =
                draw::volume_build(&self.tab.doc, model).map(|build| draw::volume_key(&build))
            {
                let empty = draw::registered(key)
                    .is_some_and(|m| m.first().is_none_or(|mesh| mesh.triangles.is_empty()));
                let notice = self
                    .cubes
                    .failed
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, s)| s.as_str())
                    .or(if self.cubes.building == Some(key) {
                        Some("Drawing the surface…")
                    } else if empty {
                        Some("No surface at this isovalue")
                    } else {
                        None
                    });
                if let Some(notice) = notice {
                    controls =
                        controls.push(text(notice).size(11).style(super::workspace::muted_text));
                }
            }
        } else if summary {
            controls = controls.push(place(
                "cube.esp.show",
                "Show ESP surface",
                Edit::Field(volume.computed.as_ref()?.density),
            ));
        } else if !choices.is_empty() {
            controls = controls.push(place("cube.place", "Place surface", Edit::Field(0)));
        }
        if !summary && volume.computed.is_some() {
            controls = controls.push(remove_esp());
        }
        if let Some(range) = dock_range {
            return Some(row![controls, range].spacing(24).into());
        }
        Some(controls.into())
    }

    /// The ESP legend and its range: a cube ESP's own, or the Auto or Fixed
    /// kcal/mol scale every computed ESP shares.
    fn cube_esp_range(
        &self,
        index: usize,
        enabled: bool,
        summary: bool,
        volume: &Volume,
        esp: Esp,
        limit: f32,
    ) -> Element<'_, Message> {
        let edit = move |action| Message::Cube(Action::Edit(index, action));
        let id = |key: &str| control_id(summary, key);
        let units = volume.esp_units(esp);
        let controls = column![esp_bar(limit, units)].spacing(6);
        if units != EspUnits::KcalPerMol {
            let peak = volume
                .fields
                .get(esp.field)
                .map_or(limit, |field| field.peak());
            let value = SliderValue {
                value: limit,
                peak,
                floor: None,
                kcal: false,
            };
            return controls
                .push(value_slider(
                    "ESP range (±)",
                    value,
                    enabled,
                    move |v| edit(Edit::Range(Some(v))),
                    edit(Edit::Release),
                ))
                .push(esp.limit.is_some().then(|| {
                    super::workspace::accessible_command(
                        id("cube.esp.auto"),
                        "Auto range",
                        "Auto range",
                    )
                    .on_press_maybe(enabled.then(|| edit(Edit::Range(None))))
                }))
                .into();
        }
        let kcal = limit * KCAL_PER_HARTREE;
        let mode = |key: &str, label, chosen, action| {
            Segment::new(id(key), label, chosen, enabled.then(|| edit(action)))
                .name(format!("{label} ESP range"))
        };
        let fixed = esp.limit.is_some();
        let controls = controls.push(
            row![
                text("Color scale").size(12),
                Space::new().width(Length::Fill),
                segmented(
                    [
                        mode(
                            "cube.esp.range.auto",
                            "Auto",
                            !fixed,
                            if fixed {
                                Edit::Scale(None)
                            } else {
                                Edit::Release
                            },
                        ),
                        mode(
                            "cube.esp.range.fixed",
                            "Fixed",
                            fixed,
                            // Already Fixed keeps the typed range and any draft untouched.
                            if fixed {
                                Edit::Release
                            } else {
                                Edit::Scale(Some(kcal.round().max(1.) / KCAL_PER_HARTREE))
                            },
                        ),
                    ],
                    Fit::Compact,
                ),
            ]
            .align_y(Alignment::Center),
        );
        if !fixed {
            // Auto follows the surface: a readout, never a control.
            return controls
                .push(
                    text(format!(
                        "Auto range ±{} {}",
                        units.amount(limit),
                        units.label()
                    ))
                    .size(11)
                    .style(super::workspace::muted_text),
                )
                .into();
        }
        let (value, invalid_draft) = match &self.tab.xtb.esp_range_draft {
            Some((typed, at)) if *at == esp.limit => {
                let valid = typed
                    .trim()
                    .trim_start_matches('±')
                    .parse::<f32>()
                    .is_ok_and(|v| v.is_finite() && v > 0.);
                (typed.clone(), !valid)
            }
            _ if (kcal - kcal.round()).abs() < 0.05 => (format!("{kcal:.0}"), false),
            _ => (format!("{kcal:.1}"), false),
        };
        let mut input = reshiki::accessibility::text_input(
            id("cube.esp.range.value"),
            "Fixed ESP range in kcal/mol",
            "40",
            &value,
        )
        .size(12)
        .padding(3)
        .width(48);
        if enabled {
            input = input
                .on_input(move |typed| Message::Cube(Action::RangeText(index, typed)))
                .on_submit(edit(Edit::Scale(esp.limit)));
        }
        let presets = segmented(
            ESP_PRESETS.map(|preset| {
                Segment::new(
                    id(&format!("cube.esp.range.{preset}")),
                    format!("{preset}"),
                    (kcal - preset).abs() < 0.05,
                    enabled.then(|| edit(Edit::Scale(Some(preset / KCAL_PER_HARTREE)))),
                )
                .name(format!("± {preset} kcal/mol"))
            }),
            Fit::Compact,
        );
        controls
            .push(
                row![
                    text("±").size(12),
                    input,
                    text(units.label()).size(12),
                    Space::new().width(Length::Fill),
                    presets
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .push(invalid_draft.then(|| {
                text(format!(
                    "Showing ±{} {} — enter a positive number",
                    units.amount(limit),
                    units.label()
                ))
                .size(11)
                .style(super::workspace::muted_text)
            }))
            .into()
    }
}

/// Summary controls carry an `xtb-` prefix beside the model inspector's.
fn control_id(summary: bool, key: &str) -> String {
    if summary {
        format!("xtb-{key}")
    } else {
        key.into()
    }
}

/// Apply one volume's part of `edit` using the document before the edit.
fn apply(volume: &mut Volume, edit: Edit, before: &Document) {
    match edit {
        Edit::Field(field) => {
            volume.placed = volume.placement(field);
            // Showing a hidden computed surface creates a new placement.
            // Its sampling threshold is deliberately below the display iso.
            if let Some(placed) = &mut volume.placed
                && let Some(esp) = &mut placed.esp
            {
                placed.iso = reshiki_io::esp_scene::Options::default().iso;
                esp.limit = initial_computed_limit(before);
            }
        }
        Edit::Hide => volume.placed = None,
        Edit::Panel => {
            if let Some(placement) = volume.placed
                && volume.panels.len() < volume::MAX_PANELS
                && !volume.panels.iter().any(|p| p.placement == placement)
            {
                volume.panels.push(volume::Panel {
                    placement,
                    snapshot: None,
                });
            }
        }
        Edit::RemovePanel(field) => volume.panels.retain(|panel| panel.placement.field != field),
        Edit::Iso(iso) if iso.is_finite() && iso > 0. => {
            if let Some(mut placed) = volume.placed {
                placed.iso = iso.max(volume.iso_floor(placed.field).unwrap_or(0.));
                volume.placed = Some(placed);
            }
        }
        Edit::Map(density, potential) => {
            if volume.pair(density, potential).is_some()
                && let Some(mut placed) = volume
                    .placed
                    .filter(|p| p.field == density)
                    .or_else(|| volume.placement(density))
            {
                placed.esp = Some(Esp {
                    field: potential,
                    limit: None,
                });
                volume.placed = Some(placed);
            }
        }
        Edit::Unmap => {
            if let Some(placed) = &mut volume.placed {
                placed.esp = None;
            }
        }
        Edit::Range(limit) if limit.is_none_or(|limit| limit.is_finite() && limit > 0.) => {
            if let Some(esp) = volume.placed.as_mut().and_then(|p| p.esp.as_mut()) {
                esp.limit = limit;
            }
        }
        Edit::Scale(limit) if can_rescale(before, volume) => set_computed_limit(volume, limit),
        _ => {}
    }
}

/// Changing the range invalidates both the picture and its legend. Without
/// grids or a usable calculation, the saved picture must keep its own scale.
fn can_rescale(doc: &Document, volume: &Volume) -> bool {
    !volume.needs_esp_fields() || doc.science.esp_result(volume).is_ok()
}

/// The Fixed range (a.u.) editable computed ESPs and their panels share;
/// `None` is Auto.
pub(super) fn computed_limit(doc: &Document) -> Option<f32> {
    computed_esps(doc).find_map(|esp| esp.limit)
}

/// The range for a newly placed computed ESP: the shared Auto or Fixed scale
/// when a redrawable one is already shown or panelled, otherwise the headless
/// renderer's default. Imported cubes and saved pictures keep their own scale.
pub(super) fn initial_computed_limit(doc: &Document) -> Option<f32> {
    if computed_esps(doc).next().is_some() {
        computed_limit(doc)
    } else {
        Some(reshiki_io::esp_scene::Options::default().range_eh_per_e)
    }
}

/// Each redrawable computed ESP's mapping, shown or in a panel.
fn computed_esps(doc: &Document) -> impl Iterator<Item = Esp> + '_ {
    doc.models
        .iter()
        .filter_map(|model| model.volume.as_ref())
        .filter(|volume| can_rescale(doc, volume))
        .filter_map(|volume| {
            let potential = volume.computed.as_ref()?.potential;
            volume
                .placed
                .into_iter()
                .chain(volume.panels.iter().map(|panel| panel.placement))
                .filter_map(|placement| placement.esp)
                .find(|esp| esp.field == potential)
        })
}

/// Give a computed ESP, shown or in a placed panel, the shared range, or its
/// own with `None`; a panel whose range changes redraws.
pub(super) fn set_computed_limit(volume: &mut Volume, limit: Option<f32>) {
    let Some(potential) = volume.computed.as_ref().map(|c| c.potential) else {
        return;
    };
    let set = |esp: Option<&mut Esp>| match esp {
        Some(esp) if esp.field == potential && esp.limit != limit => {
            esp.limit = limit;
            true
        }
        _ => false,
    };
    set(volume.placed.as_mut().and_then(|p| p.esp.as_mut()));
    for panel in &mut volume.panels {
        if set(panel.placement.esp.as_mut()) {
            panel.snapshot = None;
        }
    }
}

struct SliderValue {
    value: f32,
    peak: f32,
    floor: Option<f32>,
    kcal: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    field: usize,
    label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn value_slider<'a>(
    label: &'static str,
    SliderValue {
        value,
        peak,
        floor,
        kcal,
    }: SliderValue,
    enabled: bool,
    update: impl Fn(f32) -> Message + 'a,
    release: Message,
) -> Element<'a, Message> {
    let row = row![
        text(label).size(12),
        Space::new().width(Length::Fill),
        text(if kcal {
            EspUnits::KcalPerMol.amount(value)
        } else {
            super::xtb::state::scientific(f64::from(value))
        })
        .size(12)
    ];
    let min = floor.map_or_else(
        || (f64::from(peak.min(value)) * 0.01).max(f64::from(f32::MIN_POSITIVE)),
        f64::from,
    );
    let max = f64::from(peak.max(value)).max(min);
    if enabled && max > min {
        let span = (max / min).ln();
        let start = ((f64::from(value) / min).ln() / span).clamp(0., 1.);
        column![
            row,
            slider(0_f32..=1000., (1000. * start) as f32, move |v| {
                update((min * (span * f64::from(v) / 1000.).exp()) as f32)
            })
            .on_release(release)
        ]
        .spacing(4)
        .into()
    } else {
        row.into()
    }
}

/// The canvas legend's smooth red–grey–blue bar under its unit: three
/// equal columns put 0 over the neutral midpoint.
fn esp_bar(limit: f32, units: EspUnits) -> Element<'static, Message> {
    let amount = units.amount(limit);
    let gradient = [0., 0.5, 1.].into_iter().fold(
        iced::gradient::Linear::new(std::f32::consts::FRAC_PI_2),
        |gradient, t| {
            let [r, g, b] = volume::esp_color(t);
            gradient.add_stop(t, Color::from_rgb8(r, g, b))
        },
    );
    let label = |content: String, align| {
        text(content)
            .size(11)
            .width(Length::FillPortion(1))
            .align_x(align)
    };
    column![
        text(format!("ESP ({})", units.label()))
            .size(11)
            .style(super::workspace::muted_text),
        container(Space::new())
            .width(Length::Fill)
            .height(8)
            .style(move |_| container::Style::default().background(gradient)),
        row![
            label(format!("−{amount}"), Alignment::Start),
            label("0".into(), Alignment::Center),
            label(format!("+{amount}"), Alignment::End),
        ]
    ]
    .spacing(3)
    .into()
}

#[cfg(test)]
mod tests;

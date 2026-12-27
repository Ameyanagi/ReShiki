//! Choose a CIF block before expanding its symmetry or extracting a molecule.
use super::{App, Message, Structure, Studio, TabId};
use crate::app::{
    files::Prepared,
    help::{Placement, modal},
    import::{self, Batch, Ticket},
    workspace::{accessible_command, control, muted_text},
};
use crate::branding::LITE;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, row, scrollable, text};
use iced::{Alignment, Element, Length, Task};
use reshiki::crystal::{CifBlock, cif_blocks};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub(crate) struct File {
    path: PathBuf,
    blocks: Arc<[CifBlock]>,
}

impl File {
    pub(in crate::app) fn parse(path: PathBuf, text: &str) -> Result<Self, String> {
        let blocks =
            cif_blocks(text).map_err(|e| format!("Could not read {}: {e}", import::name(&path)))?;
        Ok(Self {
            path,
            blocks: blocks.into(),
        })
    }
}

pub(super) enum Target {
    Open,
    Insert(TabId, Ticket),
    Reference { tab: TabId, periodic: bool },
}

pub(in crate::app) struct Dialog {
    file: File,
    target: Target,
    selected: usize,
    loading: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Choice {
    Drawing,
    Crystal,
    Molecule,
    Both,
}

#[derive(Debug, Clone)]
pub(crate) struct Imported(Structure);

#[derive(Debug, Clone)]
pub(crate) enum Opened {
    Drawing(Batch),
    Studio(Vec<Imported>),
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Select(usize),
    Open(Choice),
    Ready(Box<Result<Opened, String>>),
    Cancel,
}

pub(in crate::app) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    crate::app::widgets::standard_modal_key(
        key,
        modifiers,
        Message::CifImport(Action::Cancel),
        None,
    )
}

fn expand(block: &CifBlock, choice: Choice) -> Result<Opened, String> {
    let (doc, warnings, group) = block.read().map_err(|e| e.to_string())?;
    if choice == Choice::Drawing {
        return Ok(Opened::Drawing(Batch::one(doc, warnings)));
    }
    let mut crystal =
        Structure::from_document_model(&doc, 0).ok_or("The selected block has no 3D atoms")?;
    crystal.restore_imported_metal_contacts();
    crystal.name = format!("{} · crystal", block.name);
    crystal.space_group = Some(group.unwrap_or("Unverified").to_owned());
    let mut structures = Vec::new();
    if choice != Choice::Crystal {
        let mut molecule = crystal.isolated_molecule(None)?;
        molecule.name = format!("{} · molecule", block.name);
        structures.push(Imported(molecule));
    }
    if choice != Choice::Molecule {
        structures.push(Imported(crystal));
    }
    Ok(Opened::Studio(structures))
}

impl App {
    pub(in crate::app) fn choose_cif(
        &mut self,
        file: File,
        insert: Option<Ticket>,
    ) -> Task<Message> {
        self.clear_file_open_error();
        let direct = self.cif_imports.is_empty() && insert.is_some() && file.blocks.len() == 1;
        let target = insert.map_or(Target::Open, |ticket| Target::Insert(self.tab.id, ticket));
        self.cif_imports.push_back(Dialog::new(file, target));
        if direct {
            return self.cif_action(Action::Open(Choice::Drawing));
        }
        Task::none()
    }

    pub(in crate::app) fn cif_action(&mut self, action: Action) -> Task<Message> {
        let Some(dialog) = self.cif_imports.front_mut() else {
            return Task::none();
        };
        match action {
            Action::Ready(result) => {
                let opened = match *result {
                    Ok(opened) => opened,
                    Err(e) => {
                        dialog.loading = false;
                        dialog.error = Some(e);
                        return Task::none();
                    }
                };
                let Some(mut dialog) = self.cif_imports.pop_front() else {
                    return Task::none();
                };
                match opened {
                    Opened::Drawing(batch) => {
                        if let Target::Insert(tab, ticket) = dialog.target {
                            return self
                                .in_tab(tab, |app| {
                                    app.insert_cif(ticket, batch, import::name(&dialog.file.path))
                                })
                                .unwrap_or_else(Task::none);
                        }
                        return self.file_prepared(Some((
                            dialog.file.path,
                            Ok(Prepared::Records(Box::new(batch))),
                        )));
                    }
                    Opened::Studio(structures) => {
                        if let Target::Reference { tab, .. } = dialog.target {
                            if let Some(studio) = self.studio3d_for_tab_mut(tab)
                                && let Some(Imported(structure)) = structures.into_iter().next()
                                && let Err(error) =
                                    studio.load_reference_overlay(structure.name.clone(), structure)
                            {
                                dialog.loading = false;
                                dialog.error = Some(error);
                                self.cif_imports.push_front(dialog);
                            }
                            return Task::none();
                        }
                        for Imported(structure) in structures.into_iter().rev() {
                            let mut studio = Studio::new(None, structure, None, None, [1; 3]);
                            studio.saved_state_id = 0;
                            if dialog
                                .file
                                .blocks
                                .get(dialog.selected)
                                .is_some_and(|block| block.partial_sites > 0)
                            {
                                studio.status =
                                    "Partial occupancy · Check composition and bonds".into();
                            }
                            self.add_imported_studio(studio);
                        }
                    }
                }
            }
            _ if dialog.loading => {}
            Action::Cancel => {
                self.cif_imports.pop_front();
            }
            Action::Select(index) => {
                dialog.selected = index;
                dialog.error = None;
            }
            Action::Open(choice) => {
                if let Some(block) = dialog.file.blocks.get(dialog.selected).cloned() {
                    dialog.loading = true;
                    dialog.error = None;
                    return Task::perform(
                        async move {
                            reshiki::task::spawn_blocking(move || expand(&block, choice))
                                .await
                                .map_err(|e| e.to_string())?
                        },
                        |result| Message::CifImport(Action::Ready(Box::new(result))),
                    );
                }
            }
        }
        Task::none()
    }
}

impl Dialog {
    pub(super) fn new(file: File, target: Target) -> Self {
        Self {
            file,
            target,
            selected: 0,
            loading: false,
            error: None,
        }
    }

    /// Whether the chosen block can still go into this tab's drawing.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(in crate::app) fn inserts_into(&self, id: TabId) -> bool {
        matches!(self.target, Target::Insert(tab, _) if tab == id)
    }

    pub(in crate::app) fn view<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let send = Message::CifImport;
        let mut rows = column![].spacing(3);
        for (i, block) in self.file.blocks.iter().enumerate() {
            let selected = self.selected == i;
            let label = format!("{}   {}", i + 1, block.name);
            let formula = block.formula.as_deref().unwrap_or("—");
            let group = block.space_group.as_deref().unwrap_or("—");
            let details = if block.partial_sites > 0 {
                "Partial"
            } else {
                ""
            };
            let content = row![
                text(label.clone()).size(13).width(Length::FillPortion(4)),
                text(formula).size(12).width(Length::FillPortion(4)),
                text(group).size(12).width(Length::FillPortion(2)),
                text(details).size(12).width(58),
            ]
            .align_y(Alignment::Center)
            .spacing(8);
            rows = rows.push(
                reshiki::accessibility::button(
                    format!("cif-block-{i}"),
                    format!("{label} {formula} {group} {details}"),
                    content,
                )
                .checked(selected)
                .width(Length::Fill)
                .style(control(selected))
                .padding([8, 10])
                .on_press_maybe((!self.loading).then_some(send(Action::Select(i)))),
            );
        }
        let hint = if let Some(error) = &self.error {
            error
        } else if self.loading {
            "Reading structure…"
        } else if self
            .file
            .blocks
            .get(self.selected)
            .is_some_and(|block| block.partial_sites > 0)
        {
            "Partial occupancy. Check the imported composition and bonds before running calculations."
        } else if let Target::Reference { periodic, .. } = self.target {
            if periodic {
                "Choose a crystal with the same atoms in the same order to compare site shifts."
            } else {
                "Studio will compare the largest isolated molecule. Its atoms must match in order."
            }
        } else if LITE {
            "To edit the crystal in 3D, open this file in full ReShiki."
        } else {
            "The isolated molecule is the largest finite group of bonded atoms by non-hydrogen count."
        };
        let open = |id, label, choice| {
            accessible_command(id, label, label)
                .on_press_maybe((!self.loading).then_some(send(Action::Open(choice))))
        };
        let drawing = if matches!(self.target, Target::Insert(..)) {
            "Insert in 2D"
        } else {
            "Open in 2D"
        };
        let actions = row![
            accessible_command("cif-cancel", "Cancel", "Cancel")
                .on_press_maybe((!self.loading).then_some(send(Action::Cancel))),
            iced::widget::space::horizontal(),
        ];
        let actions = if let Target::Reference { periodic, .. } = self.target {
            let (label, choice) = if periodic {
                ("Use crystal as reference", Choice::Crystal)
            } else {
                ("Use isolated molecule", Choice::Molecule)
            };
            actions.push(open("cif-reference", label, choice).style(crate::appearance::primary))
        } else if LITE {
            actions.push(
                open("cif-drawing", drawing, Choice::Drawing).style(crate::appearance::primary),
            )
        } else {
            actions
                .push(open("cif-drawing", drawing, Choice::Drawing))
                .push(open("cif-crystal", "Open crystal", Choice::Crystal))
                .push(open("cif-molecule", "Isolate molecule", Choice::Molecule))
                .push(
                    open("cif-both", "Open both in 3D", Choice::Both)
                        .style(crate::appearance::primary),
                )
        }
        .spacing(8)
        .align_y(Alignment::Center);
        let content = column![
            text(if matches!(self.target, Target::Reference { .. }) {
                "Choose an overlay reference"
            } else {
                "Choose a crystal structure"
            })
            .size(17),
            text(import::name(&self.file.path))
                .size(12)
                .style(muted_text),
            scrollable(rows).height(Length::Fill),
            reshiki::accessibility::status(
                "cif-import-status",
                hint,
                if self.error.is_some() {
                    text(hint).size(12).style(text::danger)
                } else {
                    text(hint).size(12).style(muted_text)
                },
            ),
            actions,
        ]
        .spacing(12);
        modal(
            base,
            content.into(),
            726.,
            230. + (self.file.blocks.len().min(9) as f32) * 38.,
            Placement::Center,
            send(Action::Cancel),
        )
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::app::studio3d::{Action as StudioAction, persistence::prepare_import};
    use iced::futures::StreamExt;

    const CO2: &str = include_str!("../../../tests/fixtures/crystal/co2.cif");
    const SALT: &str = include_str!("../../../tests/fixtures/crystal/nacl.cif");

    async fn deliver(app: &mut App, message: Message) {
        let mut pending = vec![message];
        while let Some(message) = pending.pop() {
            if let Some(mut stream) = iced_runtime::task::into_stream(app.update(message)) {
                while let Some(event) = stream.next().await {
                    if let iced_runtime::Action::Output(result) = event {
                        pending.push(result);
                    }
                }
            }
        }
    }

    #[test]
    fn unexpanded_cif_does_not_assign_the_reported_group_to_studio() {
        let text = "data_salt\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\n_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\n_space_group_name_H-M_alt 'F m -3 m'\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nNa1 0 0 0\nCl1 0.5 0.5 0.5\n";
        for (reported, expected) in [("F m -3 m", "Unverified"), ("P 1", "P 1")] {
            let blocks = cif_blocks(&text.replace("F m -3 m", reported)).unwrap();
            assert_eq!(blocks[0].space_group.as_deref(), Some(reported));
            let Opened::Studio(tabs) = expand(&blocks[0], Choice::Crystal).unwrap() else {
                panic!()
            };
            assert_eq!(tabs[0].0.space_group.as_deref(), Some(expected));
        }
    }

    #[test]
    fn crystal_site_labels_follow_the_drawing_ids_through_studio_and_save() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let unrelated = app
            .tab
            .doc
            .add_atom("C", reshiki::document::Point::default());
        let blocks = cif_blocks(SALT).unwrap();
        let Opened::Studio(mut tabs) = expand(&blocks[0], Choice::Crystal).unwrap() else {
            panic!("expected a crystal");
        };
        let crystal = tabs.remove(0).0;
        let labels = |s: &Structure| {
            s.atoms
                .iter()
                .map(|a| (a.element.clone(), a.label.clone()))
                .collect::<Vec<_>>()
        };
        let expected = labels(&crystal);
        assert!(expected.iter().any(|(_, label)| label == "Na1"));
        assert!(expected.iter().any(|(_, label)| label == "Cl1"));
        let _ = app.studio3d_action(StudioAction::OpenNewTab);
        app.tab.studio3d.as_mut().unwrap().structure = crystal;
        let _ = app.studio3d_action(StudioAction::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let mut doc =
            reshiki::document::Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        let model = &doc.models[0];
        assert!(model.sites.iter().all(|site| site.id != unrelated));
        assert!(model.generated.is_none() && model.fingerprint.is_none());
        let reopened = Structure::from_document_model(&doc, 0).unwrap();
        assert_eq!(labels(&reopened), expected);

        doc.models[0].frame_atom_order = (0..expected.len()).rev().collect();
        let reversed = Structure::from_document_model(&doc, 0).unwrap();
        assert_eq!(
            labels(&reversed),
            expected.into_iter().rev().collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn studio_drop_selects_a_later_block_and_opens_independent_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pair.CIF");
        std::fs::write(&file, format!("{SALT}\n{CO2}")).unwrap();
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(StudioAction::OpenNewTab);
        let original = app.tab.id;
        let before = app.tab.studio3d.as_ref().unwrap().structure.clone();
        let count = app.strip().count();
        deliver(
            &mut app,
            Message::Imports(import::Action::Hovered(file.clone())),
        )
        .await;
        deliver(&mut app, Message::Imports(import::Action::Dropped(file))).await;
        let dialog = app
            .cif_imports
            .front()
            .expect("Studio drop opens the chooser");
        assert_eq!(dialog.file.blocks.len(), 2);
        assert_eq!(dialog.file.blocks[1].name, "co2");
        assert!(app.modal_dialog_open());
        deliver(&mut app, Message::CifImport(Action::Select(1))).await;
        deliver(&mut app, Message::CifImport(Action::Open(Choice::Both))).await;
        assert!(app.cif_imports.is_empty());
        assert_eq!(app.strip().count(), count + 2);
        let mut sizes = vec![];
        for tab in app.strip() {
            let Some(studio) = &tab.studio3d else {
                continue;
            };
            if tab.id == original {
                assert_eq!(studio.structure, before);
            } else {
                assert!(studio.is_dirty() && studio.saved_path().is_none());
                let periodic = studio.structure.cell.is_some();
                let config = &studio.compute;
                assert_eq!(
                    config.mlip_model,
                    if periodic {
                        config.periodic_mlip_model
                    } else {
                        config.molecular_mlip_model
                    }
                );
                assert!(
                    super::super::compute::MlipModel::options_for(periodic)
                        .contains(&config.mlip_model)
                );
                assert!(studio.structure.name.starts_with("co2"));
                assert!(!studio.compute_job.running());
                sizes.push((periodic, studio.structure.atoms.len()));
            }
        }
        sizes.sort();
        assert_eq!(sizes, [(false, 3), (true, 12)]);
    }

    #[tokio::test]
    async fn drawing_drop_preserves_direct_insert_and_multiblock_undo() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dry-ice.cif");
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.viewport = iced::Size::new(960., 680.);
        app.tab.doc.add_atom("F", Default::default());
        let before = app.tab.doc.clone();
        for multiple in [false, true] {
            let text = if multiple {
                format!("{SALT}\n{CO2}")
            } else {
                CO2.to_owned()
            };
            std::fs::write(&file, text).unwrap();
            deliver(
                &mut app,
                Message::Imports(import::Action::Dropped(file.clone())),
            )
            .await;
            if multiple {
                deliver(&mut app, Message::CifImport(Action::Select(1))).await;
                deliver(&mut app, Message::CifImport(Action::Open(Choice::Drawing))).await;
            }
            assert!(app.cif_imports.is_empty());
            assert_eq!(app.tab.doc.atoms.len(), 13, "{}", app.status);
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
        }
    }

    #[tokio::test]
    async fn overlay_uses_the_selected_cif_block_without_opening_or_replacing_a_tab() {
        for choice in [Choice::Crystal, Choice::Molecule] {
            let (mut app, _) = App::new();
            let Opened::Studio(mut structures) =
                expand(&cif_blocks(CO2).unwrap()[0], choice).unwrap()
            else {
                panic!()
            };
            let original = structures.pop().unwrap().0;
            let mut studio = Studio::new(None, original.clone(), None, None, [1; 3]);
            studio.begin_import();
            let tab = app.add_imported_studio(studio).unwrap().id;
            let count = app.strip().count();
            let result = prepare_import("pair.cif".into(), format!("{SALT}\n{CO2}")).map(Some);
            let _ = app.studio3d_action(StudioAction::ImportedReferenceOverlay(tab, result));
            assert!(app.modal_dialog_open());
            deliver(&mut app, Message::CifImport(Action::Select(1))).await;
            deliver(&mut app, Message::CifImport(Action::Open(choice))).await;
            assert!(app.cif_imports.is_empty());
            assert_eq!(app.strip().count(), count);
            assert_eq!(app.tab.id, tab);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.structure, original);
            assert_eq!(studio.pending_imports, 0);
            assert!(!studio.is_dirty());
            let reference = studio.reference_overlay.as_ref().unwrap();
            assert!(reference.label.contains("co2"));
            assert_eq!(reference.structure, original);
            let alignment = studio.active_reference_overlay().unwrap();
            assert!(alignment.all_rmsd_ang < 1e-6);
        }
    }

    #[tokio::test]
    async fn incompatible_cif_keeps_the_old_overlay_and_allows_retry_in_the_originating_tab() {
        let (mut app, _) = App::new();
        let Opened::Studio(mut structures) =
            expand(&cif_blocks(CO2).unwrap()[0], Choice::Crystal).unwrap()
        else {
            panic!()
        };
        let original = structures.pop().unwrap().0;
        let mut studio = Studio::new(None, original.clone(), None, None, [1; 3]);
        studio
            .load_reference_overlay("Before".into(), original)
            .unwrap();
        studio.show_reference_overlay = false;
        studio.begin_import();
        let tab = app.add_imported_studio(studio).unwrap().id;
        let _ = app.studio3d_action(StudioAction::OpenNewTab);
        let front = app.tab.id;
        assert_ne!(front, tab);
        let result = prepare_import("pair.cif".into(), format!("{SALT}\n{CO2}")).map(Some);
        app.handle_reference_overlay_import(tab, result);
        deliver(&mut app, Message::CifImport(Action::Open(Choice::Crystal))).await;
        let dialog = app.cif_imports.front().unwrap();
        assert!(dialog.error.as_ref().unwrap().contains("mismatch"));
        assert!(!dialog.loading);
        let mut ui = crate::app::drawing_polish_qa::Ui::with_backend(
            crate::MIN_DESKTOP_SIZE,
            false,
            Some("tiny-skia"),
        )
        .await;
        let tree = ui.semantics(&app);
        assert!(tree.nodes.iter().any(|node| {
            node.id == "cif-import-status"
                && node.name.contains("mismatch")
                && node.visible_bounds.is_some()
        }));
        assert!(
            tree.nodes
                .iter()
                .any(|node| node.id == "cif-reference" && node.enabled)
        );
        assert!(!tree.nodes.iter().any(|node| node.id == "cif-both"));
        let studio = app.studio3d_for_tab_mut(tab).unwrap();
        assert_eq!(studio.reference_overlay.as_ref().unwrap().label, "Before");
        assert!(!studio.show_reference_overlay);
        deliver(&mut app, Message::CifImport(Action::Select(1))).await;
        deliver(&mut app, Message::CifImport(Action::Open(Choice::Crystal))).await;
        assert!(app.cif_imports.is_empty());
        assert_eq!(app.tab.id, front);
        assert!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .reference_overlay
                .is_none()
        );
        let studio = app.studio3d_for_tab_mut(tab).unwrap();
        assert_eq!(
            studio.reference_overlay.as_ref().unwrap().label,
            "co2 · crystal"
        );
        assert!(studio.active_reference_overlay().is_some());
    }

    #[tokio::test]
    async fn picker_keeps_a_bad_block_in_the_chooser_for_retry_or_cancel() {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(StudioAction::OpenNewTab);
        let tab = app.tab.id;
        let count = app.strip().count();
        let bad = CO2.replace("_cell_length_a 5.624", "_cell_length_a ?");
        let result = prepare_import("retry.cif".into(), format!("{bad}\n{SALT}")).map(Some);
        let _ = app.studio3d_action(StudioAction::ImportedFile(tab, result));
        deliver(&mut app, Message::CifImport(Action::Open(Choice::Both))).await;
        assert!(app.cif_imports.front().unwrap().error.is_some());
        assert_eq!(app.strip().count(), count);
        deliver(&mut app, Message::CifImport(Action::Select(1))).await;
        assert!(app.cif_imports.front().unwrap().error.is_none());
        deliver(&mut app, Message::CifImport(Action::Cancel)).await;
        assert!(app.cif_imports.is_empty());
        assert_eq!(app.tab.id, tab);
    }
}

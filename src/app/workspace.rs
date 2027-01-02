use super::{
    App, InspectorTab, Message,
    icons::{Glyph, Icon},
    shortcuts::keys,
};
use crate::branding::LITE;
use crate::canvas::layered::canvas;
use crate::canvas::{ArrowOptions, Edit, GraphicOptions, MoleculeCanvas, Tool};
use iced::widget::{
    Space, button, checkbox, column, combo_box, container, mouse_area, responsive, rich_text, row,
    scrollable, sensor, span, text, tooltip,
};
use iced::{Alignment, Border, Color, Element, Length, Theme, keyboard::Modifiers};
use reshiki::bonds::BondPreset;
use reshiki::typography::{Script, StyleChange};
use std::{borrow::Cow, collections::HashSet};
mod inspector_divider;

#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
pub(super) mod layout_snapshots;
#[cfg(test)]
mod model_controls_qa;
#[cfg(test)]
mod model_face_qa;
#[cfg(test)]
mod model_menu_tests;
#[cfg(test)]
mod selection_canvas_qa;
#[cfg(test)]
mod status_tests;
#[cfg(test)]
mod template_tests;
#[cfg(test)]
mod view_parity_tests;

/// Counts used by molecular properties and both naming preview layouts.
pub(super) fn atom_bond_counts(atoms: usize, bonds: usize) -> String {
    format!(
        "{atoms} atom{} · {bonds} bond{}",
        if atoms == 1 { "" } else { "s" },
        if bonds == 1 { "" } else { "s" }
    )
}

impl App {
    fn keyboard_context_summary(&self) -> Option<String> {
        use reshiki::keyboard_drawing::Target;
        if let Some(id) = self.tab.keyboard_drawing.marked()
            && let Some(atom) = self.tab.doc.atom(id)
        {
            return Some(format!("{} #{id} marked", atom.element));
        }
        self.tab.keyboard_drawing.marker_point(&self.tab.doc)?;
        Some(match self.tab.keyboard_drawing.target() {
            // A selected arrow or figure, not the blank spot under the marker.
            Target::Blank(_) if !self.tab.selected.is_empty() && !self.selection_has_atoms() => {
                self.selection_summary()
            }
            Target::Blank(_) => "Empty position".into(),
            Target::Atom(id) => self.tab.doc.atom(id).map_or_else(
                || "Empty position".into(),
                |atom| format!("{} #{id}", atom.element),
            ),
            Target::Bond(a, b) => format!("Bond {a}–{b}"),
        })
    }

    pub(super) fn selection_has_atoms(&self) -> bool {
        let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
        self.tab.doc.atoms.iter().any(|a| selected.contains(&a.id))
    }

    pub(super) fn selection_summary(&self) -> String {
        match self.tab.view_selection.borrow().as_ref() {
            Some(view) => view
                .summary
                .get_or_init(|| self.describe_selection())
                .clone(),
            None => self.describe_selection(),
        }
    }

    fn describe_selection(&self) -> String {
        if self.selected_model_view().is_some() {
            return "3D view".into();
        }
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        let groups = self.tab.doc.outer_selected_groups(&self.tab.selected);
        let covered: std::collections::HashSet<_> = self
            .tab
            .doc
            .groups
            .iter()
            .filter(|g| groups.contains(&g.id))
            .flat_map(|g| &g.members)
            .collect();
        let atoms = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| selected.contains(&a.id))
            .count();
        let points = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| {
                selected.contains(&a.id) && a.element == "*" && a.display.variable.is_none()
            })
            .count();
        let bonds = self
            .tab
            .doc
            .bonds
            .iter()
            .filter(|b| selected.contains(&b.a) && selected.contains(&b.b))
            .count();
        let objects = self.tab.selected.len().saturating_sub(atoms);
        let mut parts = Vec::new();
        let mut add = |count: usize, label: &str| {
            if count > 0 {
                parts.push(format!(
                    "{count} {label}{}",
                    if count == 1 { "" } else { "s" }
                ));
            }
        };
        let all_grouped =
            !groups.is_empty() && self.tab.selected.iter().all(|id| covered.contains(id));
        if all_grouped {
            if let [group] = groups.as_slice() {
                if self
                    .selected_ir_figure()
                    .is_some_and(|(_, ir_group, _)| ir_group.id == *group)
                {
                    return "IR spectrum".into();
                }
                if self.selected_uv_figure().is_some_and(|(_, _, members)| {
                    members.len() == covered.len() && members.iter().all(|id| covered.contains(id))
                }) {
                    return "UV–vis spectrum".into();
                }
            }
            add(groups.len(), "group");
        } else {
            add(atoms.saturating_sub(points), "atom");
            add(points, "point");
        }
        add(bonds, "bond");
        if !all_grouped {
            if atoms == 0
                && objects == 1
                && let [id] = self.tab.selected.as_slice()
            {
                if let Some(graphic) = self
                    .tab
                    .doc
                    .graphics
                    .iter()
                    .find(|graphic| graphic.id == *id)
                {
                    let piece = graphic
                        .piece
                        .as_ref()
                        .and_then(|piece| piece.linked.as_ref())
                        .and_then(|definition| definition.names.get("en"));
                    parts.push(piece.cloned().unwrap_or_else(|| {
                        if graphic.ir.is_some() {
                            "IR spectrum".into()
                        } else if graphic.uv.is_some() {
                            "UV–vis spectrum".into()
                        } else {
                            graphic.kind.to_string()
                        }
                    }));
                } else if self.tab.doc.annotations.iter().any(|text| text.id == *id) {
                    parts.push("Text".into());
                } else if self.tab.doc.arrows.iter().any(|arrow| arrow.id == *id) {
                    let reaction = self.tab.doc.reactions.iter().any(|r| r.arrow == *id);
                    parts.push(if reaction { "Reaction arrow" } else { "Arrow" }.into());
                } else {
                    parts.push("1 other".into());
                }
            } else if objects > 0 {
                parts.push(format!(
                    "{objects} other{}",
                    if objects == 1 { "" } else { "s" }
                ));
            }
        }
        if parts.is_empty() {
            "No selection".into()
        } else {
            parts.join(" · ")
        }
    }

    pub(super) fn can_group(&self) -> bool {
        if self.selected_model_view().is_some() || self.tab.selected.len() <= 1 {
            return false;
        }
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        !self.tab.doc.groups.iter().any(|g| {
            g.members.len() == self.tab.selected.len()
                && g.members.iter().all(|id| selected.contains(id))
        })
    }

    fn text_style_active(&self) -> bool {
        self.tool == Tool::Text
            || self.tab.inline_text.is_some()
            || self.tab.atom_text.is_some()
            || self.tab.caption_target.is_some()
            || self.selected_labels().next().is_some()
            || self
                .tab
                .doc
                .annotations
                .iter()
                .any(|note| self.tab.selected.contains(&note.id))
    }

    fn style_bar(&self) -> Element<'_, Message> {
        let style = self.current_text_style();
        let script = self.toolbar_script();
        let toggle = |label: &'static str,
                      help: &'static str,
                      active: bool,
                      change: StyleChange|
         -> Element<'_, Message> {
            hover_hint(
                reshiki::accessibility::button(
                    format!("text-style-{}", help.to_lowercase().replace(' ', "-")),
                    help,
                    text(label).size(14),
                )
                .padding([5, 8])
                .style(control(active))
                .checked(active)
                .on_press(Message::TextStyle(change)),
                help,
                tooltip::Position::Bottom,
            )
            .into()
        };
        row![
            reshiki::accessibility::select(
                "text-style-font",
                "Font",
                reshiki::style::font_families().to_vec(),
                style.family.clone(),
                |family| Message::TextStyle(StyleChange::Family(family.into())),
                combo_box(
                    &self.font_options,
                    "Search fonts…",
                    Some(&style.family),
                    |family| Message::TextStyle(StyleChange::Family(family))
                )
                .id("text-style-font")
                .width(152)
                .input_style(crate::appearance::input_style)
                .menu_style(crate::appearance::dropdown_menu)
                .size(12)
                .padding(6),
            ),
            hover_hint(
                reshiki::accessibility::text_input(
                    "text-style-size",
                    "Font size in points",
                    "pt",
                    &self.tab.font_size_input
                )
                .style(crate::appearance::input_style)
                .on_input(Message::FontSize)
                .on_submit(Message::ApplyFontSize)
                .width(46)
                .size(12)
                .padding(6),
                "Font size in points · Enter to apply",
                tooltip::Position::Bottom
            ),
            text("pt").size(11).style(muted_text),
            divider(),
            toggle("B", "Bold", style.bold, StyleChange::Bold(!style.bold)),
            toggle(
                "I",
                "Italic",
                style.italic,
                StyleChange::Italic(!style.italic)
            ),
            toggle(
                "U",
                "Underline",
                style.underline,
                StyleChange::Underline(!style.underline)
            ),
            divider(),
            toggle(
                "CH₂",
                "Chemical formula formatting",
                style.formula,
                StyleChange::Formula(!style.formula)
            ),
            toggle(
                "x₂",
                "Subscript",
                script == Script::Subscript,
                StyleChange::Script(if script == Script::Subscript {
                    Script::Normal
                } else {
                    Script::Subscript
                })
            ),
            toggle(
                "x²",
                "Superscript",
                script == Script::Superscript,
                StyleChange::Script(if script == Script::Superscript {
                    Script::Normal
                } else {
                    Script::Superscript
                })
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    }

    // The 3D inspector needs space for all three coordinate columns.
    pub(super) fn studio_inspector_width(&self) -> f32 {
        if self.inspector_open {
            self.inspector_width().max(360.)
        } else {
            0.
        }
    }

    pub(super) fn workspace(&self) -> Element<'_, Message> {
        if self.phone_layout() {
            return self.phone_workspace();
        }
        if let Some(studio_body) = self.studio3d_body() {
            // Keep file results above Studio's own bottom status bar.
            let studio = iced::widget::Stack::with_children([studio_body])
                .extend(
                    self.inspector_open
                        .then(|| inspector_divider::handle(self.studio_inspector_width())),
                )
                .extend(self.file_feedback_view().map(|feedback| {
                    container(feedback)
                        .padding(iced::Padding::default().bottom(36))
                        .into()
                }));
            return column![self.command_bar(), self.with_drop_overlay(studio.into())]
                .height(Length::Fill)
                .into();
        }
        if self.inspector_tab == InspectorTab::ThemeGenerator && self.theme_library.editor.is_some()
        {
            return self.theme_generator_workspace();
        }
        self.drawing_workspace()
    }

    /// The drawing with what floats over it, reporting its size.
    pub(super) fn drawing_paper(&self) -> Element<'_, Message> {
        let scope = self.canvas_scope();
        let drawing = self
            .drawing_canvas()
            .map(move |edit| Message::CanvasInput(scope, edit));
        let canvas = self.with_star_prompt(self.with_model_notice(drawing));
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let canvas = self.with_agent_banner(canvas);
        self.with_drop_overlay(
            sensor(super::atom_text::canvas_anchor(
                self.with_context_menu(self.with_inline_text(canvas)),
            ))
            .on_show(Message::Viewport)
            .on_resize(Message::Viewport)
            .into(),
        )
    }

    fn drawing_workspace(&self) -> Element<'_, Message> {
        let background = |element| {
            if self.label_click_through() {
                // Only the drawing stays live; a click anywhere else commits.
                iced::widget::mouse_area(reshiki::accessibility::inert(element))
                    .on_press(Message::AtomText(super::atom_text::Action::Apply))
                    .into()
            } else if self.context_menu.is_some() {
                reshiki::accessibility::inert(element)
            } else {
                element
            }
        };
        let mut content = column![background(self.command_bar())];
        let paper = iced::widget::Stack::with_children([self.drawing_paper()])
            .extend(self.file_feedback_view().map(background));
        let overlay = self.inspector_overlay_width() > 0.;
        // Cover only the paper, leaving the context bar and bottom dock interactive.
        let paper = iced::widget::Stack::with_children([paper.into()]).extend(overlay.then(|| {
            let panel = iced::widget::mouse_area(background(self.inspector()))
                .on_enter(Message::Canvas(Edit::Hover(None)));
            container(super::nmr::blocking_surface(panel))
                .align_right(Length::Fill)
                .height(Length::Fill)
                .into()
        }));
        // Keep the paper in the same slot when the recovery banner changes.
        let recovery = column![].extend(self.recovery_notice().map(background));
        let mut workspace = column![background(self.context_bar()), recovery, paper]
            .height(Length::Fill)
            .width(Length::Fill);
        if let Some(results) = self.xtb_bottom_palette() {
            workspace = workspace.push(background(results));
        }
        let mut body = row![background(self.tool_palette()), workspace].height(Length::Fill);
        if self.inspector_open && !overlay {
            body = body.push(background(self.inspector()));
        }
        let mut body = iced::widget::stack![body];
        if self.inspector_open
            && !overlay
            && self.context_menu.is_none()
            && !self.label_click_through()
        {
            body = body.push(inspector_divider::handle(self.inspector_width()));
        }
        content = content.push(body);
        content = content.push(background(self.status_bar()));
        content.height(Length::Fill).into()
    }

    fn drawing_canvas(&self) -> Element<'_, Edit> {
        canvas(self.molecule_canvas())
            .sync_state(MoleculeCanvas::sync_pointer)
            .shifted(crate::canvas::State::shifts)
            .describe(MoleculeCanvas::describe_figures)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    pub(super) fn molecule_canvas(&self) -> MoleculeCanvas<'_> {
        let tube_bend = self.tube_bend_canvas();
        let show_keyboard_target = tube_bend.is_none() && self.keyboard_drawing_active();
        MoleculeCanvas {
            pointer: Some(&self.canvas_pointer),
            selection_scope: self.canvas_scope(),
            inspector_overlay_width: self.inspector_overlay_width(),
            phone: self.phone_layout(),
            selection_inspector_inset: if self.compact_inspector()
                && !self.inspector_open
                && !self.phone_layout()
            {
                self.inspector_preferred_width
                    .min(self.max_inspector_width())
                    + INSPECTOR_REVEAL_MARGIN
            } else {
                0.
            },
            nmr: self.nmr_canvas(),
            locant_highlight: self
                .pulse_atoms()
                .unwrap_or_else(|| self.naming_canvas_highlight()),
            point_highlight: self.xtb_ibo_highlight(),
            problem_atom: self.model_failure_atom(),
            reaction_preview: self.reaction_preview(),
            optimizer: self.optimization_canvas(),
            tube_bend,
            equipment_authoring: self
                .tab
                .equipment_authoring
                .as_ref()
                .map(|s| s.measurement()),
            keyboard_target: if show_keyboard_target {
                self.tab.keyboard_drawing.point(self.display_document())
            } else {
                None
            },
            keyboard_marker: show_keyboard_target && self.keyboard_marker_visible(),
            morph: self.model_morph(),
            model_generation: self.model_generation(),
            result_label: self.xtb_label(),
            bond_changes: self.xtb_reaction_bond_marks(),
            outdated_models: self.outdated_models(),
            outdated_figures: self.outdated_figures(),
            selected_model_view: self.selected_model_view(),
            element: self.atom_tool_element(),
            atom_label: (self.element == super::palettes::R_GROUP)
                .then_some(super::palettes::R_GROUP),
            joining: self.tab.joining.as_ref().map(|s| (&s.prepared, s.anchor)),
            color_pick: self.tab.color_pick.is_some(),
            hidden_annotation: self.inline_label_id(),
            bond_drawing: self.tab.bond_drawing,
            chain_drawing: self.tab.chain_drawing,
            ms_label_threshold: self.toolbar.ms_label_threshold,
            ms_ion: self.tab.inspector_ui.isotope_ion,
            graphics: GraphicOptions {
                table_grid: self.tab.table_inputs.grid,
                table_cell: self.active_table_cell(),
                constrain: self.toolbar.graphic(self.tool).is_some_and(|p| p.constrain),
                arc: self.tab.arc_editor.geometry,
                style: &self.tab.graphic_style,
                point: self.tab.path_point,
                phase: self.tab.orbital_phase,
                flipped: self.tab.phase_flipped,
                attach: self.tab.attach_symbols,
                snap: self.tab.snap_orbitals,
                bracket_sides: self.tab.bracket_sides,
                superscript: self
                    .tab
                    .bracket_superscript
                    .text(&self.tab.bracket_superscript_input),
                revision: self.tab.revision,
                profile_animation: self.profile_animation_overlay(),
                path_animation: self.path_animation_overlay(),
                playback_speed: self.appearance.playback_speed,
            },
            arrows: ArrowOptions {
                preset: self.tab.arrow_style,
                style: &self.tab.arrows.style,
                source: self.tab.arrows.source(),
                attach_targets: self.tab.arrows.attach_targets,
                arc: self.tab.arrows.arc,
            },
            doc: self.display_document(),
            reviewing_pair: self.tab.mapping.review_pair.is_some() && self.tool.selects(),
            selected: if self.tab.inline_text.is_some()
                || self.tab.equipment_authoring.is_some()
                || self.tube_bend_active()
            {
                &[]
            } else {
                &self.tab.selected
            },
            key_object: self
                .tab
                .key_object
                .active(self.display_document(), &self.tab.selected)
                .unwrap_or(&[]),
            tool: self.tool,
            camera: self.tab.camera,
            grid: self.grid,
            guides: self.guides,
            smart_guides: self.appearance.smart_guides,
            ring_size: self.ring_size,
            aromatic_ring: self.aromatic_ring,
            template_connection: self
                .tab
                .joining
                .as_ref()
                .map(|s| s.mode)
                .unwrap_or(self.templates.connection),
            template: self
                .templates
                .library
                .get(self.template_index)
                .filter(|_| self.tool == Tool::Template)
                .map(|t| (t, self.templates.anchor)),
            piece: self
                .equipment
                .armed
                .as_ref()
                .filter(|_| self.tool == Tool::Equipment),
            icon: self.armed_icon(),
            connect: self.connecting().and_then(|c| {
                let (s, m) = c.shown()?;
                Some((c.ids.as_slice(), s, m))
            }),
        }
    }

    /// Clean up runs at once with the current options, which its ▾ menu sets.
    fn cleanup_button(&self) -> Element<'_, Message> {
        use super::cleanup::Action;
        use reshiki::cleanup::{Layout, Orientation, Scope};
        use reshiki::style::units::{self, Unit};
        let open = self.cleanup_menu;
        let run = Message::Cleanup(Action::Begin);
        // A forced engine shows in the button's hint and accessible name.
        let title = match self.cleanup_options.layout {
            Layout::Automatic => "Clean up",
            Layout::Native => "Clean up (Native)",
            Layout::CoordGen => "Clean up (CoordGen)",
        };
        let main = icon_button(
            Icon::Cleanup,
            keyed(title, &run),
            (!self.tab.busy).then_some(run.clone()),
            false,
        );
        let options = hover_hint(
            reshiki::accessibility::button(
                "header-cleanup-options",
                "Clean up options",
                container(caret(10.)).center(Length::Fill),
            )
            .width(16)
            .height(36)
            .padding(0)
            .style(control(open))
            .expanded(open)
            .on_press(Message::Cleanup(Action::Menu(!open))),
            "Clean up options",
            tooltip::Position::Bottom,
        );
        let popup = open.then(|| {
            let chosen = self.cleanup_options;
            let item = |id: &'static str, label: String, on: bool, action| {
                reshiki::accessibility::button(
                    id,
                    label.clone(),
                    row![
                        text(if on { "✓" } else { "" }).size(12).width(14),
                        text(label).size(12)
                    ]
                    .align_y(Alignment::Center),
                )
                .checked(on)
                .padding([6, 8])
                .width(Length::Fill)
                .style(control(false))
                .on_press(Message::Cleanup(action))
            };
            let orientation = |id, label: &str, mode| {
                item(
                    id,
                    label.into(),
                    chosen.orientation() == mode,
                    Action::Orientation(mode),
                )
            };
            let layout = |id, label: &str, layout| {
                item(
                    id,
                    label.into(),
                    chosen.layout == layout,
                    Action::Layout(layout),
                )
            };
            let scope = |id, label: &str, scope| {
                item(
                    id,
                    label.into(),
                    chosen.scope == scope,
                    Action::Scope(scope),
                )
            };
            let on = self.appearance.cleanup_style_bond_length;
            let points = self.tab.doc.drawing_style.bond_length_pt;
            let length = units::format((points * 100.).round() / 100., Unit::Points);
            container(
                // Short windows scroll the menu rather than clip its last rows.
                scrollable(
                    column![
                        // The engine of later Clean ups; picking one redraws
                        // nothing. Pinned atoms keep their fixed-atom solver.
                        container(section("Layout")).padding([4, 8]),
                        layout("cleanup-layout-auto", "Automatic", Layout::Automatic),
                        layout("cleanup-layout-native", "Native", Layout::Native),
                        layout("cleanup-layout-coordgen", "CoordGen", Layout::CoordGen),
                        container(section("Orientation")).padding([4, 8]),
                        orientation("cleanup-keep", "Keep", Orientation::Keep),
                        orientation("cleanup-free", "Free", Orientation::Free),
                        orientation("cleanup-iupac", "IUPAC fused rings", Orientation::Iupac),
                        container(section("With a selection")).padding([4, 8]),
                        scope("cleanup-atoms", "Selected atoms", Scope::SelectedAtoms),
                        scope(
                            "cleanup-molecules",
                            "Whole molecules",
                            Scope::SelectedMolecules
                        ),
                        container(section("Bond length")).padding([4, 8]),
                        item(
                            "cleanup-style-length",
                            format!("Also set bond length to the style ({length} pt)"),
                            on,
                            Action::StyleBondLength(!on),
                        ),
                        container(section("Schemes")).padding([4, 8]),
                        item(
                            "cleanup-reaction",
                            keyed("Clean up reaction", &Message::Cleanup(Action::Scheme)),
                            false,
                            Action::Scheme,
                        ),
                        reshiki::accessibility::button(
                            "cleanup-cycle",
                            "Clean up cycle",
                            row![text("").size(12).width(14), text("Clean up cycle").size(12)]
                                .align_y(Alignment::Center),
                        )
                        .padding([6, 8])
                        .width(Length::Fill)
                        .style(control(false))
                        .on_press_maybe(
                            self.can_tidy_cycle()
                                .then_some(Message::Cycle(super::cycles::Action::Tidy)),
                        ),
                    ]
                    .spacing(1),
                )
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new()
                        .width(3)
                        .scroller_width(3)
                        .spacing(3),
                )),
            )
            .width(300)
            .padding(5)
            .style(super::color_popover::surface)
            .into()
        });
        Element::new(
            super::popover::popover(
                row![main, options].align_y(Alignment::Center),
                popup,
                Message::Cleanup(Action::Menu(false)),
            )
            .align_end(),
        )
    }

    fn check_button(&self) -> Element<'_, Message> {
        use super::stereo::Action;
        let findings = self.tab.stereo_notes.len();
        let open = self.check_results && findings > 0;
        let hint = match findings {
            _ if self.tab.busy => "Checking…".to_owned(),
            0 => "Check drawing".to_owned(),
            1 => "Check drawing · 1 finding".to_owned(),
            n => format!("Check drawing · {n} findings"),
        };
        let message = match findings {
            _ if self.tab.busy => None,
            0 => Some(Message::Analyze),
            _ => Some(Message::Stereo(Action::Results(!open))),
        };
        let mut button = reshiki::accessibility::button(
            "header-check",
            hint.clone(),
            iced::widget::canvas(Glyph(Icon::Check, message.is_some()))
                .width(24)
                .height(24),
        )
        .width(36)
        .height(36)
        .padding(6)
        .style(control(open))
        .on_press_maybe(message);
        if findings > 0 {
            button = button.expanded(open);
        }
        let mut anchor = iced::widget::stack![button];
        if findings > 0 {
            anchor = anchor.push(
                container(
                    container(text(findings.to_string()).size(9).line_height(1.))
                        .padding([2, 4])
                        .style(|theme: &Theme| container::Style {
                            background: Some(
                                crate::appearance::themed(theme, Color::from_rgb8(168, 52, 47))
                                    .into(),
                            ),
                            text_color: Some(Color::WHITE),
                            border: Border {
                                color: theme.palette().background,
                                width: 1.5,
                                radius: 7.0.into(),
                            },
                            ..Default::default()
                        }),
                )
                .width(Length::Fill)
                .align_right(Length::Fill),
            );
        }
        let anchor: Element<'_, Message> = if open {
            anchor.into()
        } else {
            hover_hint(anchor, hint, tooltip::Position::Bottom).into()
        };
        let popup = open.then(|| {
            let header = row![
                section("Findings"),
                Space::new().width(Length::Fill),
                accessible_command("check-again", "Check drawing again", "Check again")
                    .padding([4, 8])
                    .style(crate::appearance::secondary)
                    .on_press_maybe((!self.tab.busy).then_some(Message::Analyze)),
            ]
            .padding(iced::Padding::ZERO.left(8).bottom(4))
            .align_y(Alignment::Center);
            // The findings scroll under the header and above their fixes,
            // which stay in reach at the minimum window size.
            let findings = scrollable(self.stereo_findings(column![].spacing(2), "check"))
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new()
                        .width(3)
                        .scroller_width(3)
                        .spacing(3),
                ));
            let mut list =
                column![header, container(findings).max_height(FINDINGS_HEIGHT)].spacing(2);
            if let Some(fixes) = self.stereo_fixes("check") {
                list = list.push(fixes);
            }
            container(list)
                .width(320)
                .padding(8)
                .style(super::color_popover::surface)
                .into()
        });
        Element::new(
            super::popover::popover(anchor, popup, Message::Stereo(Action::Results(false)))
                .align_end(),
        )
    }

    fn command_bar(&self) -> Element<'_, Message> {
        responsive(move |size| {
            let search = Message::Commands(super::command_palette::Action::Open);
            let keys = super::shortcuts::label(&search).unwrap_or_default();
            self.command_bar_at(size.width, &keys)
        })
        .height(Length::Shrink)
        .into()
    }

    fn command_bar_at(&self, width: f32, search_keys: &str) -> Element<'_, Message> {
        // The browser build updates with its page, and neither it nor ReShiki
        // Lite has an assistant.
        let browser = cfg!(target_arch = "wasm32");
        let updates = !browser && !LITE;
        let drawing = !self.active_is_studio3d();
        let diagram = self
            .tab
            .studio3d
            .as_ref()
            .is_some_and(|s| s.is_phase_diagram());
        let focus = self.drawing_focus();
        let name = crate::branding::NAME;
        let settings = Message::Settings(super::settings_page::Action::Open(None));
        let search = Message::Commands(super::command_palette::Action::Open);
        let search_label = if drawing {
            "Search commands, structures and names"
        } else {
            "Search 3D Studio commands"
        };
        let bar = row![
            hover_hint(
                reshiki::accessibility::button(
                    "header-about",
                    if updates {
                        format!("About {name}; check for updates")
                    } else {
                        format!("About {name}")
                    },
                    crate::branding::wordmark(21.0)
                )
                .padding(0)
                .style(button::text)
                .on_press(Message::Updates(super::updates::Action::Show(true))),
                if updates {
                    format!("About {name} · Check for updates")
                } else {
                    format!("About {name}")
                },
                tooltip::Position::Bottom
            ),
            divider(),
            icon_button(
                Icon::New,
                keyed("New", &Message::New),
                Some(Message::New),
                false
            ),
            icon_button(
                Icon::Open,
                keyed("Open", &Message::Open),
                Some(Message::Open),
                false
            ),
            icon_button(
                Icon::Save,
                keyed(if drawing { "Save" } else { "Save structure and input setup" }, &Message::Save),
                (!diagram).then_some(Message::Save),
                false
            ),
            icon_button(
                Icon::SaveAs,
                keyed(if drawing { super::files::SAVE_AS } else { "Save structure and input setup as…" }, &Message::SaveAs),
                (!diagram).then_some(Message::SaveAs),
                false
            ),
            divider(),
            icon_button(
                Icon::Undo,
                keyed(&self.history_command_name(false), &Message::Undo),
                if let Some(studio) = &self.tab.studio3d {
                    studio.can_undo().then_some(Message::Undo)
                } else {
                    self.text_history_available(false)
                        .unwrap_or_else(|| self.tool != Tool::MsScissors && self.tab.history.can_undo())
                        .then_some(Message::Undo)
                },
                false
            ),
            icon_button(
                Icon::Redo,
                keyed(&self.history_command_name(true), &Message::Redo),
                if let Some(studio) = &self.tab.studio3d {
                    studio.can_redo().then_some(Message::Redo)
                } else {
                    self.text_history_available(true)
                        .unwrap_or_else(|| self.tool != Tool::MsScissors && self.tab.history.can_redo())
                        .then_some(Message::Redo)
                },
                false
            ),
            divider(),
            responsive(move |size| self.tab_strip(size.width))
                .width(Length::Fill)
                .height(Length::Shrink),
            hover_hint(
                reshiki::accessibility::button(
                    "header-search",
                    format!("{search_label}; {search_keys}"),
                    canvas(Glyph(Icon::Search, true)).width(24).height(24),
                )
                .width(36)
                .height(36)
                .padding(6)
                .style(control(self.commands.open))
                .on_press_maybe((!diagram).then(|| search.clone())),
                keyed(search_label, &search),
                tooltip::Position::Bottom,
            ),
            drawing.then(|| self.check_button()),
            drawing.then(|| self.cleanup_button()),
            if LITE {
                None
            } else if focus {
                Some(hover_hint(
                    reshiki::accessibility::button(
                        "header-full-workspace",
                        "Leave 2D drawing mode and show all tools",
                        text("2D").size(13).center(),
                    )
                    .width(36)
                    .height(36)
                    .padding(0)
                    .style(control(true))
                    .on_press(Message::Settings(super::settings_page::Action::DrawingFocus(false))),
                    "2D drawing mode · Show all tools",
                    tooltip::Position::Bottom,
                ))
            } else {
                let in_3d = self.active_is_studio3d();
                let has_3d = self.strip().any(|tab| tab.studio3d.is_some());
                let (label, tip) = if in_3d {
                    ("Return to 2D drawing", "Return to 2D drawing")
                } else if has_3d {
                    ("Switch to 3D Studio", "Switch to 3D Studio")
                } else {
                    (
                        "Open 3D Studio",
                        "Open 3D Studio (molecules, periodic supercells, MLIP & Gaussian/VASP inputs)",
                    )
                };
                Some(hover_hint(
                    reshiki::accessibility::button(
                        "header-studio-3d",
                        label,
                        canvas(super::studio3d::icons::StudioGlyph {
                            icon: super::studio3d::icons::StudioIcon::Cube3d,
                            active: in_3d,
                        })
                        .width(22)
                        .height(22),
                    )
                    .width(36)
                    .height(36)
                    .padding(7)
                    .style(control(in_3d))
                    .on_press(Message::Studio3d(super::studio3d::Action::ToggleStudio)),
                    tip,
                    tooltip::Position::Bottom,
                ))
            },
            divider(),
            (drawing && !browser && !LITE).then(|| icon_button(
                Icon::Assistant(self.assistant.busy),
                if self.assistant.busy {
                    "Assistant · Working"
                } else {
                    "Assistant"
                },
                Some(Message::Assistant(super::assistant::Action::Open)),
                self.inspector_open && self.inspector_tab == InspectorTab::Assistant
            )),
            icon_button(
                Icon::Settings,
                keyed("Settings", &settings),
                Some(settings.clone()),
                self.settings.open
            ),
            icon_button(
                Icon::Inspector,
                "Show/hide side panel",
                (!diagram).then_some(Message::ToggleInspector),
                !diagram && self.inspector_open
            )
        ]
        // Keep three ordinary tabs beside Search at the minimum window size,
        // including the longer Ctrl+K hint on Windows and Linux.
        .spacing(if width < 1200. { 2 } else { 4 })
        .align_y(Alignment::Center);
        container(bar).padding([9, 14]).style(panel).into()
    }

    fn tool_palette(&self) -> Element<'_, Message> {
        use reshiki::graphics::GraphicKind as G;
        let ring = if let Tool::RingPreset(preset) = self.toolbar.ring {
            super::palettes::ring_hint(
                &preset.to_string(),
                &super::palettes::Action::RingPreset(preset),
            )
        } else if self.aromatic_ring {
            "Rings · r".into()
        } else {
            super::palettes::ring_hint(
                &format!("{}-membered", self.ring_size),
                &super::palettes::Action::Ring(self.ring_size, false),
            )
        };
        let chain = format!("Straight chain · {}", keys(Modifiers::SHIFT, "X"));
        let atom = format!(
            "Atom label · {}",
            super::palettes::element_hint(&self.element)
        );
        let single = super::palettes::bond_hint(BondPreset::Single, "Single bond");
        let double = super::palettes::bond_hint(BondPreset::Double, "Double bond");
        let triple = super::palettes::bond_hint(BondPreset::Triple, "Triple bond");
        let other_bonds = self.toolbar.bond.bond_preset().map_or_else(
            || "Other bonds".into(),
            |preset| super::palettes::bond_hint(preset, preset.name()),
        );
        let arrow = format!("{} · e", self.tab.arrow_style);
        let rectangle = self.toolbar.rectangle.kind.to_string();
        let ellipse = self.toolbar.ellipse.kind.to_string();
        let brackets = super::palettes::graphic_hint(
            self.toolbar.bracket.kind,
            &self.toolbar.bracket.kind.to_string(),
        );
        let graphic_hint = |tool, fallback| match tool {
            Tool::Graphic(kind) => super::palettes::graphic_hint(kind, &kind.to_string()),
            _ => String::from(fallback),
        };
        let symbols = graphic_hint(self.toolbar.symbol, "Chemical symbols");
        let orbitals = graphic_hint(self.toolbar.orbital, "Orbitals");
        let keyboard = self.keyboard_drawing_active();
        let selection = row![
            self.tool_palette_button(
                Tool::Select,
                if keyboard {
                    "Select / move · Esc or toolbar"
                } else {
                    "Select / move · v"
                },
            ),
            self.tool_palette_button(
                Tool::Lasso,
                if keyboard {
                    "Lasso select · Toolbar"
                } else {
                    "Lasso select · l"
                },
            ),
        ]
        .spacing(4);
        let eraser = self.tool_palette_button(Tool::Erase, "Eraser");
        let cut = (Tool::MsScissors, "MS Scissors · Drag across bonds");
        let scissors = (!LITE).then(|| self.tool_palette_button(cut.0, cut.1));
        let mut grid = column![selection].spacing(TOOL_GAP);
        if self.show_tilt() {
            grid = grid
                .push(row![eraser, self.tool_palette_button(Tool::Tilt, "3D tilt")].spacing(4))
                .push(scissors);
        } else {
            grid = grid.push(row![eraser, scissors].spacing(4));
        }
        let tools = [
            (Tool::Bond(1), single.as_str()),
            (Tool::Bond(2), double.as_str()),
            (Tool::Bond(3), triple.as_str()),
            (self.toolbar.bond, other_bonds.as_str()),
            (Tool::Atom, atom.as_str()),
            (self.toolbar.ring, ring.as_str()),
            (Tool::Chain(reshiki::chains::ChainMode::Straight), &chain),
            (
                Tool::Chain(reshiki::chains::ChainMode::Snaking),
                "Snaking chain",
            ),
            (Tool::Arrow, arrow.as_str()),
            (Tool::Text, "Text label · t"),
            (Tool::Graphic(G::Line), "Graphic line"),
            (Tool::Graphic(G::Arc), "Arc"),
            (Tool::Graphic(G::Curve), "Bézier curve"),
            (Tool::Graphic(G::Path), "Pen path"),
            (
                Tool::Graphic(self.toolbar.rectangle.kind),
                rectangle.as_str(),
            ),
            (Tool::Graphic(self.toolbar.ellipse.kind), ellipse.as_str()),
            (Tool::Graphic(self.toolbar.bracket.kind), brackets.as_str()),
            (Tool::Graphic(G::Table), "Table"),
            (self.toolbar.symbol, symbols.as_str()),
            (self.toolbar.orbital, orbitals.as_str()),
            (Tool::Equipment, super::equipment::INSERT),
            (Tool::Icons, "Icons"),
        ];
        let listed = |tool| !LITE || super::palettes::core(tool);
        // ReShiki Lite lists the core tools, then the tool in hand if it is
        // another one. It takes the free place in the last row, so choosing it
        // by key or Search moves neither the tools nor the atoms.
        let in_hand = std::iter::once(cut)
            .chain(tools)
            .find(|&(tool, _)| tool == self.tool && !listed(tool));
        let mut tools = tools
            .into_iter()
            .filter(|&(tool, _)| listed(tool))
            .chain(in_hand);
        while let Some((tool, hint)) = tools.next() {
            let mut line = row![self.tool_palette_button(tool, hint)].spacing(4);
            if let Some((tool, hint)) = tools.next() {
                line = line.push(self.tool_palette_button(tool, hint));
            }
            grid = grid.push(line);
        }
        let mut atoms = column![section("Atoms")].spacing(ATOM_GAP);
        for line in PALETTE_ELEMENTS {
            atoms = atoms.push(
                row(line
                    .iter()
                    .map(|&symbol| self.element_palette_button(symbol).into()))
                .spacing(ATOM_GAP),
            );
        }
        // Tools and atoms scroll together, so either list can grow. The
        // area spans the panel's full width to keep its scrollbar right of
        // the atoms. The first row needs 3 px inside the viewport for the
        // accessible focus ring; bottom padding lets the last row clear the fade.
        let tools = scrollable(
            container(
                column![grid, atoms.width(3. * ATOM_BUTTON + 2. * ATOM_GAP)]
                    .spacing(10)
                    .align_x(Alignment::Center),
            )
            .center_x(Length::Fill)
            .padding(iced::Padding::ZERO.top(3).bottom(PALETTE_FADE)),
        )
        .height(Length::Fill)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(6)
                .scroller_width(6)
                .margin(1),
        ));
        let fade = column![
            Space::new().height(Length::Fill),
            container(
                container(Space::new())
                    .width(Length::Fill)
                    .height(PALETTE_FADE)
                    .style(palette_fade)
            )
            // Keep the scrollbar clear of the fade.
            .padding([0, 8]),
        ];
        let palette = column![
            iced::widget::stack![tools, fade].height(Length::Fill),
            self.help_palette_button()
        ]
        .spacing(10)
        .align_x(Alignment::Center);
        container(palette)
            .width(PALETTE_WIDTH)
            .height(Length::Fill)
            .padding([if self.compact_tool_palette() { 10 } else { 14 }, 0])
            .style(panel)
            .into()
    }

    pub(super) fn isotope_label_cutoff(&self, scope: &'static str) -> Element<'_, Message> {
        #[derive(Clone, Copy, PartialEq)]
        struct Percent(u8);
        impl std::fmt::Display for Percent {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}%", self.0)
            }
        }
        tool_choice(
            scope,
            "threshold",
            "Minimum relative abundance for peak labels",
            vec![
                Percent(0),
                Percent(10),
                Percent(25),
                Percent(50),
                Percent(75),
                Percent(100),
            ],
            Some(Percent(self.toolbar.ms_label_threshold)),
            |p| Message::MsLabelThreshold(p.0),
        )
    }

    // Leave the last atom row above the fade even when 3D tilt adds a row.
    fn compact_tool_palette(&self) -> bool {
        self.window_size.height < 760.
    }

    fn tool_palette_button(&self, tool: Tool, hint: &str) -> Element<'_, Message> {
        let family = super::palettes::family(tool);
        let height = if self.compact_tool_palette() {
            24.
        } else {
            TOOL_BUTTON_HEIGHT
        };
        let icon = if tool == Tool::Ring {
            Icon::Ring(self.ring_size, self.aromatic_ring)
        } else if tool == Tool::Arrow {
            Icon::Arrow(self.tab.arrow_style)
        } else {
            Icon::Tool(tool)
        };
        // Vector tools can share a renderer layer. A separate clipped
        // layer per icon adds GPU passes to every canvas redraw.
        let item = iced::widget::canvas(super::tool_button::ToolButton {
            tool,
            icon,
            active: self.tool == tool,
            opens_on_click: family == Some(super::palettes::Family::Bonds),
        })
        .width(TOOL_BUTTON_WIDTH)
        .height(height);
        let item = reshiki::accessibility::button(format!("tool-{tool:?}"), hint.to_owned(), item)
            .padding(0)
            .width(TOOL_BUTTON_WIDTH)
            .height(height)
            .checked(self.tool == tool)
            .style(|_, _| iced::widget::button::Style::default())
            .on_press(if family == Some(super::palettes::Family::Bonds) {
                Message::Palette(super::palettes::Action::Open(tool))
            } else {
                Message::Tool(tool)
            });
        if self.palette.is_some() {
            item.into()
        } else {
            hover_hint(item, hint.to_owned(), tooltip::Position::Right).into()
        }
    }

    fn element_palette_button(&self, symbol: &'static str) -> tooltip::Tooltip<'_, Message> {
        hover_hint(
            reshiki::accessibility::button(
                format!("element-{symbol}"),
                super::palettes::element_hint(symbol),
                // The asterisk sits high and small at the label size.
                text(symbol)
                    .size(if symbol == "*" { 18 } else { 13 })
                    .center(),
            )
            .checked(self.tool == Tool::Atom && self.element == symbol)
            .width(Length::Fill)
            .height(30)
            .on_press(Message::Element(symbol.into()))
            .style(element_control(
                self.tool == Tool::Atom && self.element == symbol,
                &self.tab.doc,
                symbol,
            )),
            super::palettes::element_hint(symbol),
            tooltip::Position::Right,
        )
    }

    fn help_palette_button(&self) -> tooltip::Tooltip<'_, Message> {
        hover_hint(
            reshiki::accessibility::button(
                "help-open",
                "Help and keyboard shortcuts",
                column![
                    iced::widget::canvas(Glyph(Icon::Keyboard, true))
                        .width(24)
                        .height(24),
                    text("Help").size(10),
                ]
                .spacing(3)
                .align_x(Alignment::Center),
            )
            .padding([5, 10])
            .on_press(Message::ToggleHelp)
            .style(control(self.help_open)),
            format!("Help · {}", super::help::registry::finder_keys()),
            tooltip::Position::Right,
        )
    }

    /// Bond length and angle constraints differ from the document's.
    fn bond_drawing_changed(&self) -> bool {
        (self.tab.bond_drawing.length - self.tab.doc.drawing_style.bond_length_world).abs() > 0.001
            || self.tab.chain_drawing.angle != 120.
            || !self.tab.bond_drawing.fixed_length
            || !self.tab.bond_drawing.fixed_angles
    }

    /// Width of `bond_constraints`: two checkboxes (13 px box, 8 px gap), the
    /// Length field, 6 px gaps and the measured labels.
    fn constraints_width() -> f32 {
        2. * 21. + UNIT_FIELD + 12. + text_width("Length", 11.) + text_width("Angles", 11.)
    }

    /// Length and Angles for drawing and bonded movement; their Reset is a
    /// row command, so that it can fold into ⋯.
    fn bond_constraints(&self, scope: &'static str) -> Element<'_, Message> {
        row![
            tool_toggle(
                scope,
                "fixed-length",
                "Length",
                self.tab.bond_drawing.fixed_length,
                Message::FixedLength(!self.tab.bond_drawing.fixed_length),
                checkbox(self.tab.bond_drawing.fixed_length)
                    .label("Length")
                    .on_toggle(Message::FixedLength)
                    .size(13)
                    .text_size(11),
            ),
            container(accessible_unit_field(
                tool_input(
                    scope,
                    "bond-length",
                    "Bond length (pt)",
                    "14.4",
                    &self.tab.drawing_length_input
                )
                .on_input(Message::DrawingLength),
                "pt",
            ))
            .width(UNIT_FIELD),
            tool_toggle(
                scope,
                "fixed-angles",
                "Angles",
                self.tab.bond_drawing.fixed_angles,
                Message::FixedAngles(!self.tab.bond_drawing.fixed_angles),
                checkbox(self.tab.bond_drawing.fixed_angles)
                    .label("Angles")
                    .on_toggle(Message::FixedAngles)
                    .size(13)
                    .text_size(11),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    }

    /// Width of the tool options before the row commands, from their leading
    /// divider, for the rows that fold. The selection summary is separate.
    fn options_width(&self) -> f32 {
        let lead = 2. * CONTEXT_GAP + DIVIDER;
        match self.tool {
            tool if tool.bond_preset().is_some() => {
                let preset = BondPreset::ALL
                    .iter()
                    .map(|p| text_width(&p.to_string(), 12.))
                    .fold(0., f32::max);
                // A shrinking pick list: label, handle (text size) and padding.
                lead + preset + 12. + 15. + CONTEXT_GAP + Self::constraints_width()
            }
            Tool::Chain(mode) => {
                lead + text_width(chain_atoms_label(mode), 11.)
                    + 4.
                    + 49.
                    + CONTEXT_GAP
                    + text_width("Angle", 11.)
                    + 4.
                    + UNIT_FIELD
                    + CONTEXT_GAP
                    + Self::constraints_width()
            }
            Tool::Graphic(reshiki::graphics::GraphicKind::Orbital(_)) => {
                let chooser = reshiki::scientific::OrbitalKind::ALL
                    .iter()
                    .map(|kind| text_width(&kind.to_string(), 12.))
                    .fold(0., f32::max);
                // snap_orbitals_toggle: 14 px box, 8 px gap and its label.
                let label = text_width(super::graphics::SNAP_ORBITALS_LABEL, 11.);
                lead + chooser + 12. + 15. + CONTEXT_GAP + 22. + label
            }
            Tool::EditPoints
                if self.selected_path().is_some() || self.selected_node_arrow().is_some() =>
            {
                lead + ["Corner", "Smooth", "Symmetric", "Done"]
                    .map(|label| text_width(label, 12.) + 18.)
                    .into_iter()
                    .sum::<f32>()
                    + 3. * CONTEXT_GAP
            }
            Tool::Arrow => {
                let widest = |labels: Vec<String>| {
                    labels
                        .iter()
                        .map(|label| text_width(label, 12.))
                        .fold(0., f32::max)
                        + 12.
                        + 15.
                };
                lead + widest(
                    reshiki::arrows::Preset::ALL
                        .iter()
                        .map(|p| p.to_string())
                        .collect(),
                ) + CONTEXT_GAP
                    + widest(
                        reshiki::arrows::Body::ALL
                            .iter()
                            .map(|b| b.to_string())
                            .collect(),
                    )
            }
            _ if self.show_bonded_move_controls() => lead + Self::constraints_width(),
            _ => 0.,
        }
    }

    fn show_bonded_move_controls(&self) -> bool {
        // Give the marked atom and Connect priority until the mark is cleared.
        !(self.keyboard_drawing_active() && self.tab.keyboard_drawing.marked().is_some())
            && self.moving_bonded_selection()
    }

    /// A partial selection drags bonded atoms along, following Length / Angles.
    fn moving_bonded_selection(&self) -> bool {
        matches!(self.tool, Tool::Select | Tool::Lasso) && {
            // The responsive row asks this more than once. Index the expanded
            // IDs so a whole-drawing selection does not scan them per bond.
            let selected: std::collections::HashSet<_> = self
                .tab
                .doc
                .expand_abbreviation_selection(&self.tab.selected)
                .into_iter()
                .collect();
            self.tab
                .doc
                .bonds
                .iter()
                .any(|bond| selected.contains(&bond.a) != selected.contains(&bond.b))
        }
    }

    /// Context row commands, most important first: a short row folds them
    /// into ⋯ from the end. Selection commands come before global ones.
    pub(super) fn context_commands(&self) -> Vec<RowCommand> {
        let xtb = !self.drawing_focus() && super::xtb::can_calculate();
        let reactions = xtb && super::xtb::available();
        let keyboard = self.keyboard_drawing_active();
        let mut commands = if keyboard {
            self.keyboard_drawing_commands()
        } else {
            Vec::new()
        };
        let constraints = self.tool.bond_preset().is_some()
            || matches!(self.tool, Tool::Chain(_))
            || self.moving_bonded_selection();
        if constraints && self.bond_drawing_changed() {
            commands.push(RowCommand {
                label: "Reset",
                menu: "Reset bonds",
                message: Message::ResetBondDrawing,
                enabled: true,
            });
        }
        if !matches!(self.tool, Tool::Select | Tool::Lasso) {
            return commands;
        }
        if !self.tab.selected.is_empty() && self.selected_model_view().is_none() {
            // ReShiki Lite leaves this and Keyboard drawing to Search.
            if !LITE && self.can_define_equipment() {
                commands.push(RowCommand {
                    label: super::equipment_authoring::DEFINE,
                    menu: super::equipment_authoring::DEFINE,
                    message: Message::EquipmentAuthoring(super::equipment_authoring::Action::Begin),
                    enabled: true,
                });
            }
            // Joining and attaching need atoms; an arrow or a figure has none.
            if self.selection_has_atoms() {
                commands.extend(self.selected_join_commands());
                commands.extend(self.selected_attach_commands());
            }
            commands.extend(self.path_head_commands());
            commands.push(RowCommand {
                label: "Group",
                menu: "Group",
                message: Message::Group,
                enabled: self.can_group(),
            });
            if !self
                .tab
                .doc
                .outer_selected_groups(&self.tab.selected)
                .is_empty()
            {
                commands.push(RowCommand {
                    label: "Ungroup",
                    menu: "Ungroup",
                    message: Message::Ungroup,
                    enabled: true,
                });
            }
        }
        if !self.tab.doc.atoms.is_empty() {
            commands.push(RowCommand {
                label: "Labels…",
                menu: "Compound labels…",
                message: Message::CompoundLabels(super::compound_numbers::Action::Open(Vec::new())),
                enabled: !self.tab.busy,
            });
        }
        if !self.tab.doc.compound_numbers.is_empty() {
            commands.push(RowCommand {
                label: "Renumber",
                menu: "Renumber",
                message: Message::RenumberCompounds,
                enabled: !self.tab.busy,
            });
        }
        if self.selected_model_view().is_none() {
            commands.extend(self.depth_commands());
        }
        if reactions && self.xtb_scheme_selection() {
            let label = if self.selected_cycle().is_some() {
                "Calculate cycle…"
            } else {
                "Calculate scheme…"
            };
            commands.push(RowCommand {
                label,
                menu: label,
                message: super::xtb::ts::scheme::open_message(),
                enabled: self.xtb_can_open_scheme(),
            });
        } else if reactions
            && let Some(arrow) = self
                .selected_reaction_arrow()
                .filter(|arrow| super::xtb::ts::review::reaction_arrow(&self.tab.doc, arrow.id))
        {
            use super::xtb::{Action, ts};
            commands.push(RowCommand {
                label: "Calculate",
                menu: "Calculate",
                message: Message::Xtb(Action::Ts(ts::Action::Calculate(arrow.id))),
                enabled: self.xtb_can_calculate_reaction(arrow.id),
            });
        }
        if !keyboard && !LITE {
            commands.push(RowCommand {
                label: "Keyboard drawing",
                menu: "Keyboard drawing",
                message: Message::KeyboardDrawing(super::keyboard_drawing::Action::Toggle),
                enabled: !self.tab.busy,
            });
        }
        if self.drawing_focus() {
            return commands;
        }
        commands.push(RowCommand {
            label: if xtb {
                "3D model ▾"
            } else {
                "3D optimize…"
            },
            menu: if xtb {
                "3D model menu"
            } else {
                "3D optimize…"
            },
            message: if xtb {
                Message::ContextMenu(super::context_menu::Action::Open(
                    super::context_menu::Page::Model3d,
                    0.,
                ))
            } else {
                Message::Optimization(super::optimization::Action::Begin)
            },
            enabled: !self.tab.doc.atoms.is_empty() && !self.tab.busy,
        });
        commands
    }

    /// Show the next step of the two-atom action and a way to cancel it.
    fn keyboard_drawing_commands(&self) -> Vec<RowCommand> {
        use super::keyboard_drawing::Action;
        use reshiki::keyboard_drawing::Target;
        let target = self.tab.keyboard_drawing.target();
        if let Some(marked) = self.tab.keyboard_drawing.marked() {
            let mut commands = Vec::new();
            if let Target::Atom(id) = target
                && self
                    .tab
                    .doc
                    .atom(marked)
                    .is_some_and(reshiki::joining::coordination_donor)
                && self
                    .tab
                    .doc
                    .atom(id)
                    .is_some_and(reshiki::joining::coordination_metal)
            {
                // This is the next drawing step for a donor and a metal.
                commands.push(RowCommand {
                    label: "Coordinate",
                    menu: "Coordinate marked donor to metal",
                    message: Message::KeyboardDrawing(Action::Coordinate),
                    enabled: true,
                });
            }
            commands.extend([
                RowCommand {
                    label: "Connect",
                    menu: "Connect to marked atom",
                    message: Message::KeyboardDrawing(Action::Connect),
                    enabled: matches!(target, Target::Atom(id) if id != marked),
                },
                RowCommand {
                    label: "Clear",
                    menu: "Clear marked atom",
                    message: Message::KeyboardDrawing(Action::ClearMark),
                    enabled: true,
                },
            ]);
            return commands;
        }
        if matches!(target, Target::Atom(_)) {
            vec![RowCommand {
                label: "Mark",
                menu: "Mark atom",
                message: Message::KeyboardDrawing(Action::Mark),
                enabled: true,
            }]
        } else {
            vec![]
        }
    }

    /// Arrowheads for a selected open path.
    fn path_head_commands(&self) -> Vec<RowCommand> {
        use reshiki::arrows::Head;
        let Some(graphic) = self.selected_open_paths().next() else {
            return vec![];
        };
        let heads = graphic.heads.unwrap_or_default();
        [(true, heads.tail), (false, heads.head)]
            .into_iter()
            .map(|(start, current)| {
                let add = current == Head::None;
                let label = match (start, add) {
                    (true, true) => "Start head",
                    (true, false) => "No start head",
                    (false, true) => "End head",
                    (false, false) => "No end head",
                };
                let head = if add { Head::Full } else { Head::None };
                RowCommand {
                    label,
                    menu: label,
                    message: Message::Graphics(if start {
                        super::graphics::Action::Tail(head)
                    } else {
                        super::graphics::Action::Head(head)
                    }),
                    enabled: true,
                }
            })
            .collect()
    }

    /// Depth appearance of a tilted drawing.
    fn depth_commands(&self) -> Vec<RowCommand> {
        use super::depth_appearance::Action;
        let doc = &self.tab.doc;
        // A flat drawing has no depth commands, regardless of selection.
        if doc.depth_appearance.is_empty() && doc.atoms.iter().all(|a| a.depth == 0.) {
            return vec![];
        }
        let ids = self.depth_ids();
        let shown = reshiki::depth_appearance::has(doc, &ids);
        if !shown
            && !doc
                .atoms
                .iter()
                .any(|a| a.depth != 0. && ids.binary_search(&a.id).is_ok())
        {
            return vec![];
        }
        let automatic = reshiki::depth_appearance::is_automatic_for(&self.tab.doc, &ids);
        let mut commands = vec![if automatic {
            RowCommand {
                label: "Freeze depth",
                menu: "Freeze depth appearance",
                message: Message::DepthAppearance(Action::Enhance(false)),
                enabled: true,
            }
        } else {
            RowCommand {
                label: "Enhance depth",
                menu: "Enhance depth appearance",
                message: Message::DepthAppearance(Action::Enhance(true)),
                enabled: true,
            }
        }];
        if shown {
            commands.push(RowCommand {
                label: "Clear depth",
                menu: "Clear depth appearance",
                message: Message::DepthAppearance(Action::Clear),
                enabled: true,
            });
            if !self.tab.selected.is_empty() {
                commands.push(RowCommand {
                    label: "Original ink",
                    menu: "Use original ink for selection",
                    message: Message::DepthAppearance(Action::OriginalInk),
                    enabled: true,
                });
            }
        }
        commands
    }

    pub(super) fn context_bar(&self) -> Element<'_, Message> {
        if self.tube_bend_active() {
            return context_frame(row![text("Tube bend").size(12)].align_y(Alignment::Center));
        }
        if self.tab.optimization.is_some() {
            return context_frame(
                row![
                    text(tool_name(self.tool).0).size(12),
                    text(if self.tool == Tool::Tilt {
                        "Drag to rotate the preview"
                    } else {
                        "Drag unpinned atoms · Shift-click selects"
                    })
                    .size(11)
                    .style(muted_text),
                    Space::new().width(Length::Fill),
                    hover_hint(
                        reshiki::accessibility::button(
                            "context-3d-properties",
                            "Open 3D preview controls in Properties",
                            text("3D preview →").size(12),
                        )
                        .on_press(Message::Inspector(InspectorTab::Properties))
                        .padding([7, 9])
                        .style(control(false)),
                        "Open 3D preview controls in Properties",
                        tooltip::Position::Bottom,
                    ),
                ]
                .spacing(CONTEXT_GAP)
                .align_y(Alignment::Center),
            );
        }
        if self.tab.joining.is_some() {
            return context_frame(self.join_bar());
        }
        if self.tool == Tool::MsScissors {
            let width = self.canvas_column_width();
            return context_frame(
                row![
                    hover_hint(
                        text(tool_name(self.tool).0).size(12),
                        self.tool.hint(),
                        tooltip::Position::Bottom,
                    ),
                    text(if width < 500. {
                        ""
                    } else if width < 640. {
                        "Shift-drag to add"
                    } else if width < 865. {
                        "Drag to cut · Shift-drag to add"
                    } else {
                        "Drag across bonds · Shift-drag to add · Click blank space to clear"
                    })
                    .size(11)
                    .style(muted_text),
                    Space::new().width(Length::Fill),
                    (width >= 550.).then(|| {
                        text(if width >= 700. {
                            "Ion / adduct"
                        } else {
                            "Adduct"
                        })
                        .size(12)
                    }),
                    self.isotope_ion_choice("ms-scissors"),
                    hover_hint(
                        text(if width < 550. {
                            "Label ≥"
                        } else {
                            "Label peaks ≥"
                        })
                        .size(12),
                        "Minimum relative abundance for peak labels. All peaks remain visible.",
                        tooltip::Position::Bottom,
                    ),
                    self.isotope_label_cutoff("ms-scissors"),
                    accessible_command("ms-scissors-done", "Exit MS Scissors", "Done")
                        .on_press(Message::Tool(Tool::Select)),
                ]
                .spacing(CONTEXT_GAP)
                .align_y(Alignment::Center),
            );
        }
        if !self.text_style_active() {
            let commands =
                responsive(move |size| self.context_row(size.width)).height(Length::Shrink);
            return if self.tab.selected.is_empty() {
                context_frame(commands)
            } else {
                context_frame(
                    row![commands, self.color_button()]
                        .spacing(CONTEXT_GAP)
                        .align_y(Alignment::Center),
                )
            };
        }
        context_frame(
            responsive(move |size| {
                let context_width = if self.tool.selects() && self.appearance.arrange_controls {
                    // Keep Arrange accessible alongside the font and size controls.
                    (size.width * 0.5).clamp(280., 640.)
                } else {
                    165.
                };
                let context_width = if self.keyboard_drawing_active() {
                    context_width.max(370.)
                } else {
                    context_width
                };
                let style_width = (size.width - context_width).clamp(0., 590.);
                // Scrolls sideways when narrow, with a thin bar under the fields.
                // Equal padding holds the bar and keeps the fields centered
                // whether or not it shows.
                let typography = scrollable(container(self.style_bar()).padding([3.5, 0.]))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(3).scroller_width(3),
                    ))
                    .width(Length::Fill);
                row![
                    container(self.context_row(size.width - style_width)).width(Length::Fill),
                    // The menus stay outside the scrolling part, which would clip them.
                    row![
                        typography,
                        self.alignment_menu(),
                        self.color_button(),
                        self.symbol_button()
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .width(style_width),
                ]
                .align_y(Alignment::Center)
                .into()
            })
            .height(Length::Shrink),
        )
    }

    /// Tool name, options and commands, plus the arrange group for selection
    /// tools. A short row folds commands into ⋯ instead of scrolling.
    fn context_row(&self, width: f32) -> Element<'_, Message> {
        let keyboard = self.keyboard_drawing_active();
        let (name, short) = if keyboard {
            (Cow::Borrowed("Keyboard"), Cow::Borrowed("Keys"))
        } else {
            tool_name(self.tool)
        };
        let commands = self.context_commands();
        let chips: Vec<Option<String>> = commands.iter().map(|c| c.keycap()).collect();
        let widths: Vec<f32> = commands
            .iter()
            .zip(&chips)
            .map(|(c, chip)| {
                text_width(c.label, 12.)
                    + 18.
                    + chip
                        .as_deref()
                        .map_or(0., |key| KEYCAP_GAP + keycap_width(key))
            })
            .collect();
        let select = matches!(self.tool, Tool::Select | Tool::Lasso);
        let arrange = (select && self.appearance.arrange_controls).then_some((
            super::object_toolbar::GROUP_WIDTH,
            super::object_toolbar::COMPACT_WIDTH,
        ));
        // The summary `selection_tool_options` shows: the keyboard target's
        // while its marker is shown, otherwise the selection's.
        let summary = if keyboard && let Some(summary) = self.keyboard_context_summary() {
            Some(summary)
        } else {
            (select && !self.tab.selected.is_empty()).then(|| self.selection_summary())
        };
        let options = self.options_width();
        let fit = fit(
            width,
            &Fold {
                name: (
                    text_width(&name, 12.) + if keyboard { 18. } else { 0. },
                    text_width(&short, 12.) + if keyboard { 18. } else { 0. },
                ),
                options,
                summary: summary
                    .as_ref()
                    .map_or(0., |s| 2. * CONTEXT_GAP + DIVIDER + text_width(s, 11.)),
                commands: &widths,
                keep_first: keyboard
                    && commands.first().is_some_and(|command| {
                        matches!(&command.message, Message::KeyboardDrawing(_))
                    }),
                arrange,
            },
        );
        let (options_list, hint) = self.tool_options(fit.summary, "context");
        // A shortened name or hidden summary stays in the name's tooltip.
        let mut about = vec![];
        if fit.short {
            about.push(name.to_string());
        }
        if let Some(summary) = summary.filter(|_| !fit.summary) {
            about.push(summary);
        }
        about.push(hint.into_owned());
        let name: Element<'_, Message> = if keyboard {
            let active = self.tab.keyboard_drawing.active_label(&self.tab.doc);
            let marked = self
                .tab
                .keyboard_drawing
                .marked()
                .map(|id| format!(" · Marked atom {id}"))
                .unwrap_or_default();
            hover_hint(
                reshiki::accessibility::button(
                    "keyboard-done",
                    format!("Leave keyboard drawing · F8 · Active {active}{marked}"),
                    text(if fit.short { short } else { name }).size(12),
                )
                .checked(true)
                .value(active.clone())
                .padding([7, 9])
                .style(control(true))
                .on_press(Message::KeyboardDrawing(
                    super::keyboard_drawing::Action::Leave,
                )),
                format!("Keyboard drawing · {active}{marked}\nTurn off · F8"),
                tooltip::Position::Bottom,
            )
            .into()
        } else {
            hover_hint(
                text(if fit.short { short } else { name })
                    .size(12)
                    .style(crate::appearance::text_color(ink())),
                about.join(" · "),
                tooltip::Position::Bottom,
            )
            .into()
        };
        let mut row = row![name].spacing(CONTEXT_GAP).align_y(Alignment::Center);
        if !options_list.is_empty() {
            row = row.push(divider());
        }
        for option in options_list {
            row = row.push(option);
        }
        let (folded, compact) = (fit.folded, fit.compact);
        let shown = commands.len() - folded;
        let mut x = CONTEXT_PADDING + fit.fixed;
        for (index, ((c, w), chip)) in commands.iter().zip(&widths).zip(chips).enumerate() {
            if index == shown {
                break;
            }
            let key = chip.map(|key| keycap(key, c.enabled));
            let name = text(c.label).size(12);
            let label = if matches!(c.message, Message::KeyboardDrawing(_)) {
                row![key, name]
            } else {
                row![name, key]
            }
            .spacing(KEYCAP_GAP)
            .align_y(Alignment::Center);
            let message = if c.model_menu() {
                Message::ContextMenu(super::context_menu::Action::Open(
                    super::context_menu::Page::Model3d,
                    x + CONTEXT_GAP,
                ))
            } else {
                c.message.clone()
            };
            let mut button = reshiki::accessibility::button(
                if c.model_menu() {
                    "context-3d-model".into()
                } else {
                    keyboard_control_id(&c.message)
                        .map_or_else(|| format!("context-command-{index}"), str::to_owned)
                },
                c.menu,
                label,
            )
            .padding([7, 9])
            .style(control(false))
            .on_press_maybe(c.enabled.then_some(message));
            if c.model_menu() {
                button = button.expanded(
                    self.context_menu
                        .as_ref()
                        .is_some_and(|menu| menu.page == super::context_menu::Page::Model3d),
                );
            }
            row = row.push(hover_keys(
                button,
                c.menu,
                super::shortcuts::label(&c.message),
                tooltip::Position::Bottom,
            ));
            x += CONTEXT_GAP + w;
        }
        if folded > 0 {
            let labels: Vec<_> = commands
                .iter()
                .skip(shown)
                .flat_map(|c| {
                    if c.model_menu() {
                        self.model_commands().into_iter().map(|c| c.menu).collect()
                    } else {
                        vec![c.menu]
                    }
                })
                .collect();
            let page = super::context_menu::Page::More(folded);
            row = row.push(
                self.menu_anchor(
                    reshiki::accessibility::button(
                        "context-overflow",
                        format!("More: {}", labels.join(", ")),
                        iced::widget::canvas(Glyph(Icon::More, true))
                            .width(24)
                            .height(24),
                    )
                    .width(MORE_WIDTH)
                    .padding(3)
                    .style(control(false))
                    .on_press(Message::ContextMenu(
                        super::context_menu::Action::Open(page, x + CONTEXT_GAP),
                    )),
                    format!("More: {}", labels.join(", ")),
                ),
            );
        }
        if let Some((full, short)) = arrange {
            let group = if compact { short } else { full };
            row = row.push(
                container(self.arrange_group(CONTEXT_PADDING + width - group, compact))
                    .width(Length::Fill)
                    .align_right(Length::Fill),
            );
        }
        row.into()
    }

    /// Keep the tooltip wrapper stable so opening a menu preserves its button
    /// focus. The inert context bar suppresses its overlays while a menu is open.
    pub(super) fn menu_anchor<'a>(
        &self,
        anchor: impl Into<Element<'a, Message>>,
        hint: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Element<'a, Message> {
        hover_hint(anchor, hint, tooltip::Position::Bottom).into()
    }

    /// Inspector defaults reuse context controls with their own semantic IDs.
    /// Graphics keep their dedicated panel (including its own arc preset IDs).
    pub(super) fn property_tool_options(
        &self,
    ) -> (Vec<Element<'_, Message>>, std::borrow::Cow<'static, str>) {
        match self.tool {
            tool if tool.bond_preset().is_some() => self.tool_options(false, "properties"),
            Tool::Chain(_) | Tool::Atom | Tool::Ring | Tool::RingPreset(_) | Tool::Arrow => {
                self.tool_options(false, "properties")
            }
            _ => (vec![], self.tool.hint().into()),
        }
    }

    /// Options for the current tool, and the usage hint shown on the tool
    /// name (`Tool::hint`). `summary` shows the selection summary of the
    /// selection tools.
    fn tool_options(
        &self,
        summary: bool,
        scope: &'static str,
    ) -> (Vec<Element<'_, Message>>, std::borrow::Cow<'static, str>) {
        let options = match self.tool {
            tool if tool.bond_preset().is_some() => {
                vec![
                    tool_choice(
                        scope,
                        "bond-preset",
                        "Bond type",
                        BondPreset::ALL.to_vec(),
                        tool.bond_preset(),
                        |preset| {
                            Message::Tool(match preset {
                                BondPreset::Single => Tool::Bond(1),
                                BondPreset::Double => Tool::Bond(2),
                                BondPreset::Triple => Tool::Bond(3),
                                BondPreset::Wedge => Tool::Wedge,
                                BondPreset::HashedWedge => Tool::Hash,
                                BondPreset::Wavy => Tool::Wavy,
                                other => Tool::StyledBond(other),
                            })
                        },
                    ),
                    self.bond_constraints(scope),
                ]
            }
            // The tool name shows the mode; the palette switches it.
            Tool::Chain(mode) => self.chain_tool_options(mode, scope),
            Tool::StretchBond { .. } => {
                vec![
                    reshiki::accessibility::button(
                        "stretch-done",
                        "Finish stretching bonds",
                        text("Done").size(12),
                    )
                    .padding([7, 9])
                    .on_press(Message::Tool(Tool::Select))
                    .style(control(false))
                    .into(),
                ]
            }
            Tool::Graphic(kind) => self.graphic_tool_options(kind),
            Tool::EditPoints => {
                let mut options = self.edit_points_node_options();
                options.push(
                    hover_hint(
                        reshiki::accessibility::button(
                            "edit-points-done",
                            "Finish editing points",
                            text("Done").size(12),
                        )
                        .padding([7, 9])
                        .on_press(Message::Tool(Tool::Select))
                        .style(control(false)),
                        "Return to Select · Esc",
                        tooltip::Position::Bottom,
                    )
                    .into(),
                );
                options
            }
            Tool::Template => {
                vec![
                    text(
                        self.templates
                            .library
                            .get(self.template_index)
                            .map(|t| t.name.as_str())
                            .unwrap_or("Template"),
                    )
                    .size(12)
                    .into(),
                    done("Cancel"),
                ]
            }
            Tool::Equipment => {
                vec![
                    text(
                        self.equipment
                            .armed
                            .as_deref()
                            .map_or("Choose a piece", super::equipment::name),
                    )
                    .size(12)
                    .into(),
                    done("Cancel"),
                ]
            }
            Tool::Icons => {
                vec![
                    text(
                        self.icons
                            .armed
                            .map_or_else(|| "Choose an icon".into(), |c| c.name()),
                    )
                    .size(12)
                    .into(),
                    hover_hint(
                        command("Done", Message::Icons(super::icon_browser::Action::Close)),
                        "Close Icons and return to Select · Esc",
                        tooltip::Position::Bottom,
                    )
                    .into(),
                ]
            }
            Tool::Ring | Tool::RingPreset(_) => self.ring_tool_options(scope),
            Tool::Arrow => {
                vec![
                    tool_choice(
                        scope,
                        "arrow-preset",
                        "Arrow type",
                        reshiki::arrows::Preset::ALL.to_vec(),
                        Some(self.tab.arrow_style),
                        Message::ArrowStyle,
                    ),
                    hover_hint(
                        tool_choice(
                            scope,
                            "arrow-body",
                            "Arrow body",
                            reshiki::arrows::Body::ALL.to_vec(),
                            Some(self.tab.arrows.style.body),
                            |body| Message::ArrowAction(super::arrows::Action::Body(body)),
                        ),
                        "Body · The look only; the arrow keeps its meaning",
                        tooltip::Position::Bottom,
                    )
                    .into(),
                ]
            }
            Tool::Atom => {
                let invalid = self.custom_element_invalid;
                let field = tool_input(
                    scope,
                    "element",
                    if invalid {
                        "Element symbol · Not an element · try Si, Fe, Na"
                    } else {
                        "Element symbol"
                    },
                    "Symbol: Si, Na, Fe…",
                    &self.custom_element,
                )
                .on_input(Message::CustomElement)
                .on_submit(Message::ApplyElement)
                .size(12)
                .padding(6)
                .width(160)
                .style(move |theme, status| {
                    let mut style = crate::appearance::input_style(theme, status);
                    if invalid {
                        style.border.color = theme.palette().danger;
                    }
                    style
                });
                let hint = || {
                    text("Not an element · try Si, Fe, Na")
                        .size(11)
                        .style(error_text)
                };
                let field = if scope == "properties" {
                    column![field].push(invalid.then(hint)).spacing(3).into()
                } else {
                    let hint =
                        invalid.then(|| container(hint()).padding([4, 8]).style(panel).into());
                    Element::new(super::popover::popover(field, hint, Message::Escape).passive())
                };
                vec![
                    text(format!("Element: {}", self.element)).size(12).into(),
                    field,
                    accessible_command(format!("{scope}-apply-element"), "Use element", "Use")
                        .on_press(Message::ApplyElement)
                        .into(),
                ]
            }
            Tool::Tilt => self.tilt_tool_options(),
            Tool::Select | Tool::Lasso => self.selection_tool_options(summary),
            _ => vec![],
        };
        // Ring keeps its size shortcut, drawn in the shortcut font.
        let hint = if matches!(
            self.tool,
            Tool::Ring | Tool::RingPreset(reshiki::rings::Preset::Regular)
        ) {
            format!(
                "{} · {} keeps ring size",
                self.tool.hint(),
                keys(Modifiers::SHIFT, "R")
            )
            .into()
        } else {
            self.tool.hint().into()
        };
        (options, hint)
    }

    fn chain_tool_options(
        &self,
        mode: reshiki::chains::ChainMode,
        scope: &'static str,
    ) -> Vec<Element<'_, Message>> {
        vec![
            hover_hint(
                row![
                    text(chain_atoms_label(mode)).size(11),
                    tool_input(
                        scope,
                        "chain-atoms",
                        "Chain atom count",
                        "Auto",
                        &self.tab.chain_atoms_input
                    )
                    .on_input(Message::ChainAtoms)
                    .width(49)
                    .size(12)
                    .padding(5),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                "Includes attachment atoms · Auto places 6 atoms per click",
                tooltip::Position::Bottom,
            )
            .into(),
            row![
                text("Angle").size(11),
                container(accessible_unit_field(
                    tool_input(
                        scope,
                        "chain-angle",
                        "Chain angle (degrees)",
                        "120",
                        &self.tab.chain_angle_input
                    )
                    .on_input(Message::ChainAngle),
                    "°",
                ))
                .width(UNIT_FIELD),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into(),
            self.bond_constraints(scope),
        ]
    }

    fn graphic_tool_options(
        &self,
        kind: reshiki::graphics::GraphicKind,
    ) -> Vec<Element<'_, Message>> {
        use reshiki::graphics::GraphicKind as G;
        if kind == G::Table {
            return vec![
                text(format!(
                    "{} × {} cells",
                    self.tab.table_inputs.grid[0], self.tab.table_inputs.grid[1]
                ))
                .size(12)
                .into(),
            ];
        }
        let chooser: Element<'_, Message> = match kind {
            G::TlcPlate => text("TLC plate").size(12).into(),
            G::Symbol(k) => {
                crate::appearance::pick_list(reshiki::scientific::SymbolKind::ALL, Some(k), |k| {
                    Message::Graphics(super::graphics::Action::ScientificKind(G::Symbol(k)))
                })
                .text_size(12)
                .padding(5)
                .into()
            }
            G::Orbital(k) => {
                crate::appearance::pick_list(reshiki::scientific::OrbitalKind::ALL, Some(k), |k| {
                    Message::Graphics(super::graphics::Action::ScientificKind(G::Orbital(k)))
                })
                .text_size(12)
                .padding(5)
                .into()
            }
            _ => crate::appearance::pick_list(G::DRAWABLE, Some(kind), |kind| {
                Message::Tool(Tool::Graphic(kind))
            })
            .text_size(12)
            .padding(5)
            .into(),
        };
        let mut options = vec![chooser];
        if kind == G::Arc {
            options.push(self.arc_presets(false));
        }
        if matches!(kind, G::Orbital(_)) {
            options.push(self.snap_orbitals_toggle());
        }
        options
    }

    fn ring_tool_options(&self, scope: &'static str) -> Vec<Element<'_, Message>> {
        use reshiki::rings::Preset;
        let preset = if let Tool::RingPreset(p) = self.tool {
            p
        } else {
            Preset::Regular
        };
        let mut options = vec![tool_choice(
            scope,
            "ring-preset",
            "Ring preset",
            Preset::ALL.to_vec(),
            Some(preset),
            |p| {
                Message::Tool(if p == Preset::Regular {
                    Tool::Ring
                } else {
                    Tool::RingPreset(p)
                })
            },
        )];
        if preset != Preset::Regular {
            return options;
        }
        options.extend([
            text("Size").size(11).style(muted_text).into(),
            tool_choice(
                scope,
                "ring-size",
                "Ring size",
                vec![3_u8, 4, 5, 6, 7, 8],
                Some(self.ring_size),
                Message::RingSize,
            ),
            tool_toggle(
                scope,
                "aromatic-ring",
                "Aromatic",
                self.aromatic_ring,
                Message::AromaticRing(!self.aromatic_ring),
                // A separate label draws the shortcut in the shortcut font.
                row![
                    checkbox(self.aromatic_ring)
                        .on_toggle(Message::AromaticRing)
                        .size(14),
                    mouse_area(keyed_text(
                        "Aromatic",
                        Some(keys(Modifiers::SHIFT, "R")),
                        ""
                    ))
                    .on_press(Message::AromaticRing(!self.aromatic_ring))
                    .interaction(iced::mouse::Interaction::Pointer),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ),
        ]);
        options
    }

    fn tilt_tool_options(&self) -> Vec<Element<'_, Message>> {
        let enabled = crate::canvas::tilt::available(&self.tab.doc, &self.tab.selected);
        let mut tilts = row![].spacing(4);
        for (label, transform) in [
            ("X −15°", reshiki::editing::Transform::TiltX(-15.)),
            ("X +15°", reshiki::editing::Transform::TiltX(15.)),
            ("Y −15°", reshiki::editing::Transform::TiltY(-15.)),
            ("Y +15°", reshiki::editing::Transform::TiltY(15.)),
        ] {
            tilts = tilts.push(
                command(label, Message::Transform(transform))
                    .on_press_maybe(enabled.then_some(Message::Transform(transform))),
            );
        }
        let depth = Message::InspectorAction(super::inspector::Action::DepthBonds);
        vec![
            tilts.into(),
            hover_hint(
                command("Front bonds", depth.clone()).on_press_maybe(enabled.then_some(depth)),
                "Emphasize front bonds using the retained projection depth",
                tooltip::Position::Bottom,
            )
            .into(),
            done("Done"),
        ]
    }

    fn selection_tool_options(&self, summary: bool) -> Vec<Element<'_, Message>> {
        let mut options = Vec::new();
        if summary
            && self.keyboard_drawing_active()
            && let Some(summary) = self.keyboard_context_summary()
        {
            options.push(
                hover_hint(
                    text(summary).size(11).style(muted_text),
                    self.tab.keyboard_drawing.active_label(&self.tab.doc),
                    tooltip::Position::Bottom,
                )
                .into(),
            );
        } else if summary && !self.tab.selected.is_empty() {
            options.push(
                hover_hint(
                    text(self.selection_summary()).size(11).style(muted_text),
                    format!(
                        "Click a bond’s middle to select it. Shift-click toggles it. {} selects the whole drawing.\nRotate: drag the round handle (Shift: 15° steps) · {}",
                        keys(Modifiers::COMMAND, "A"),
                        super::shortcuts::rotation_keys()
                    ),
                    tooltip::Position::Bottom,
                )
                .into(),
            );
        }
        // Keep bonded-movement controls in this fixed-height row: a
        // second row would move the canvas between the two clicks
        // used to select a molecule.
        if self.show_bonded_move_controls() {
            if !options.is_empty() {
                options.push(divider());
            }
            options.push(
                hover_hint(
                    self.bond_constraints("context"),
                    format!(
                        "Bonded movement follows Length / Angles · {}: free movement",
                        crate::platform::alt_key()
                    ),
                    tooltip::Position::Bottom,
                )
                .into(),
            );
        }
        options
    }

    pub(super) fn compact_inspector(&self) -> bool {
        self.window_size.width < 1180.
    }

    pub(super) fn inspector_docked_width(&self) -> f32 {
        if self.compact_inspector() {
            0.
        } else {
            self.inspector_width()
        }
    }

    pub(super) fn inspector_overlay_width(&self) -> f32 {
        if self.compact_inspector() {
            self.inspector_width()
        } else {
            0.
        }
    }

    pub(super) fn uncovered_paper_width(&self, paper_width: f32) -> f32 {
        (paper_width - self.inspector_overlay_width()).max(0.)
    }

    /// Keep the clicked point 16 px inside the paper when a panel covers it.
    pub(super) fn pan_inspector_covered_anchor(&mut self, anchor: reshiki::document::Point) {
        let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let right = (self.uncovered_paper_width(paper.width) - INSPECTOR_REVEAL_MARGIN).max(0.);
        let x = self.tab.camera.screen(anchor, paper).x;
        self.tab.camera.center.x += (x - right).max(0.) / self.tab.camera.zoom;
    }

    pub(super) fn canvas_column_width(&self) -> f32 {
        self.window_size.width - PALETTE_WIDTH - self.inspector_docked_width()
    }

    /// One width for every tab, so the tab strip never moves under the pointer.
    pub(super) fn inspector_width(&self) -> f32 {
        if self.inspector_open {
            self.inspector_preferred_width
                .min(self.max_inspector_width())
        } else {
            0.
        }
    }

    fn max_inspector_width(&self) -> f32 {
        if self.compact_inspector() {
            // The inspector overlays the paper and leaves 60% of the window visible.
            return (0.4 * self.window_size.width - PALETTE_WIDTH)
                .floor()
                .max(260.);
        }
        let width = self.window_size.width;
        (width / 2.)
            .max(480.)
            .min((width - PALETTE_WIDTH - 160.).max(0.))
    }

    pub(super) fn resize_inspector(&mut self, width: f32) {
        if self.inspector_open && width.is_finite() {
            let old_width = self.inspector_docked_width();
            let max = self.max_inspector_width();
            self.inspector_preferred_width = width.round().clamp(260., max.max(260.));
            self.preserve_inspector_page_position(old_width, self.viewport);
        }
    }

    /// Records the viewport the canvas will get after the inspector changed
    /// from `old_width`, so `set_viewport` keeps the camera for that resize.
    pub(super) fn expect_inspector_width_change(&mut self, old_width: f32) {
        let new_width = self.inspector_docked_width();
        if old_width != new_width {
            self.tab.inspector_ui.expect_viewport(iced::Size::new(
                self.viewport.width + old_width - new_width,
                self.viewport.height,
            ));
        }
    }

    /// A page change moves only the inspector's left edge. Keep the drawing
    /// anchored to the window, including when a handler already adjusted the
    /// viewport while revealing a selection or optimization controls.
    pub(super) fn preserve_inspector_page_position(
        &mut self,
        old_width: f32,
        old_viewport: iced::Size,
    ) {
        let change = old_width - self.inspector_docked_width();
        if change == 0. {
            return;
        }
        let size = iced::Size::new(old_viewport.width + change, old_viewport.height);
        self.tab.camera.center.x +=
            (size.width - self.viewport.width) / (2. * self.tab.camera.zoom);
        self.viewport = size;
        self.tab.inspector_ui.expect_viewport(size);
    }

    /// The inspector's panel at the current tab's width.
    fn inspector_frame<'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        container(content)
            .width(self.inspector_width())
            .height(Length::Fill)
            .style(panel)
            .into()
    }

    fn inspector(&self) -> Element<'_, Message> {
        if self.inspector_tab == InspectorTab::Reactions {
            return self.inspector_frame(self.reactions_inspector());
        }
        if self.inspector_tab == InspectorTab::DrawingStyle {
            return self.inspector_frame(self.drawing_style_panel());
        }
        // The icon grid owns its fixed search and scrolling body.
        if self.inspector_tab == InspectorTab::Icons {
            return self.inspector_frame(self.icons_panel());
        }
        let selected_tab = (!super::inspector_pages::is_page(self.inspector_tab))
            .then(|| self.inspector_parent_tab());
        let tabs = inspector_tabs(
            INSPECTOR_TABS
                .into_iter()
                .filter(|&(_, tab)| {
                    tab != InspectorTab::Predict
                        || selected_tab == Some(tab)
                        || self.show_predict_tab()
                })
                .map(|(label, tab)| {
                    let selected = selected_tab == Some(tab)
                        || (tab == InspectorTab::Templates
                            && selected_tab == Some(InspectorTab::Import));
                    (
                        format!("inspector-tab-{tab:?}"),
                        label,
                        selected,
                        Message::Inspector(tab),
                    )
                }),
        );
        // A GitHub drawing's History: a clock just after the track, next in
        // focus order.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let history = self
            .github
            .locate(self.tab.path.as_deref())
            .is_some()
            .then(|| {
                let selected = selected_tab == Some(InspectorTab::Versions);
                hover_hint(
                    reshiki::accessibility::button(
                        "inspector-history",
                        "History",
                        iced::widget::canvas(Glyph(Icon::History, true))
                            .width(14)
                            .height(14),
                    )
                    .checked(selected)
                    .padding((HISTORY_BUTTON - 14.) / 2.)
                    .style(segment(selected))
                    .on_press(Message::GitHub(super::github::Action::ShowVersions)),
                    "History",
                    tooltip::Position::Bottom,
                )
            });
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        let history: Option<Element<'_, Message>> = None;
        let header = row![tabs, history]
            .spacing(HISTORY_GAP)
            .align_y(iced::Alignment::Center);
        let mut header = column![container(header).padding([6., SEGMENT_MARGIN])];
        let mut pinned = None;
        let body = match self.inspector_tab {
            _ if self.tube_bend_active() => self.tube_bend_panel(),
            _ if self.tab.equipment_authoring.is_some() => self.equipment_authoring_panel(),
            InspectorTab::Reactions => self.reactions_panel(),
            InspectorTab::Assistant => self.assistant_panel(),
            InspectorTab::Pages => self.pages_panel(),
            InspectorTab::DrawingStyle => self.drawing_style_panel(),
            InspectorTab::ThemeGenerator => self.theme_generator_panel(),
            InspectorTab::Properties if self.tab.joining.is_some() => self.join_panel(),
            InspectorTab::Properties => {
                if let Some(actions) = self.inspector_structure_actions() {
                    header = header.push(container(actions).padding([2, 16]));
                }
                self.properties_panel()
            }
            InspectorTab::IsotopeEnvelope => self.isotope_envelope_panel(),
            InspectorTab::Predict => {
                let (body, transport) = self.predict_inspector_parts();
                pinned = transport;
                body
            }
            InspectorTab::Labels => self.atom_labels_panel(),
            InspectorTab::Abbreviations => self.abbreviations_panel(),
            InspectorTab::Templates => self.templates_panel(),
            InspectorTab::Equipment => self.equipment_panel(),
            InspectorTab::Icons => self.icons_panel(),
            InspectorTab::Import => column![
                panel_action("← Add", Message::Inspector(InspectorTab::Templates)),
                self.import_panel(),
            ]
            .spacing(8)
            .into(),
            InspectorTab::Names => self.naming_inspector(),
            InspectorTab::Export => self.export_panel(),
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            InspectorTab::Versions => self.versions_panel(),
            // The browser and ReShiki Lite have no GitHub drawings.
            #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
            InspectorTab::Versions => Space::new().into(),
        };
        let mut content = column![header];
        // Keep each page's original header, scrolling body and composer below
        // the shared tabs; ordinary panels use the inspector scroll area.
        content = if matches!(
            self.inspector_tab,
            InspectorTab::Names | InspectorTab::Assistant
        ) {
            content.push(body)
        } else {
            content.push(
                scrollable(container(body).padding([8, 16]))
                    .id("inspector-content")
                    .on_scroll(|viewport| Message::InspectorScroll(viewport.absolute_offset().y))
                    .height(Length::Fill),
            )
        };
        if self.tab.equipment_authoring.is_some() {
            content = content.push(container(self.equipment_authoring_footer()).padding([10, 16]));
            return self.inspector_frame(reshiki::accessibility::focus_scope(content));
        }
        if self.inspector_tab == InspectorTab::Properties && self.tab.optimization.is_some() {
            content = content.push(container(self.optimization_footer()).padding([10, 16]));
            // The 3D preview is modal: Tab cycles its controls, Cancel and Apply last.
            return self.inspector_frame(reshiki::accessibility::focus_scope(content));
        }
        // Keep Run or the path transport visible below the scrolling body.
        if let Some(transport) = pinned {
            content = content
                .push(hairline())
                .push(container(transport).padding([8, 16]));
        }
        self.inspector_frame(content)
    }

    fn templates_panel(&self) -> Element<'_, Message> {
        use super::template_library::Action as A;
        let action = Message::Templates;
        let state = &self.templates;
        let mut body = column![].spacing(8);
        if let Some(error) = &state.notice {
            body = body.push(text(error).size(12).style(error_text));
        }
        if let Some(editor) = &state.editor {
            return body.push(self.template_editor(editor)).into();
        }
        body = self.template_browse_controls(body);
        if state.active
            && let Some(t) = state.library.get(self.template_index)
        {
            body = self.active_template_details(body, t);
        }
        if state.undo.is_some() {
            body = body.push(panel_action("Undo library change", action(A::Restore)));
        }
        if !state.active {
            body = self.template_library_browser(body);
        }
        body.into()
    }

    fn template_browse_controls<'a>(
        &'a self,
        mut body: iced::widget::Column<'a, Message>,
    ) -> iced::widget::Column<'a, Message> {
        use super::template_library::{Action as A, Filter};
        let action = Message::Templates;
        let state = &self.templates;
        if !state.active {
            let mut search = column![self.add_search()].spacing(8);
            if state.collection != "All collections" && !state.query.trim().is_empty() {
                search = search.push(
                    row![
                        text(format!("In {}", state.collection))
                            .size(11)
                            .style(muted_text)
                            .width(Length::Fill),
                        command("Search all", action(A::SearchAll))
                            .style(crate::appearance::secondary),
                    ]
                    .spacing(3)
                    .align_y(Alignment::Center),
                );
            }
            let empty = self.tab.doc.object_ids().next().is_none();
            let source = if empty {
                "Draw a structure or import a file to get started."
            } else if self.tab.selected.is_empty() {
                "Create a template from the whole drawing"
            } else {
                "Create a template from the selection"
            };
            let create =
                accessible_panel_action("add-save-template", "New template", "+ New template")
                    .style(crate::appearance::primary)
                    .on_press_maybe((!empty && !state.pending()).then(|| action(A::BeginSave)));
            let import = accessible_panel_action(
                "add-import-library",
                "Import templates",
                "Import templates…",
            )
            .on_press_maybe((!state.pending()).then(|| action(A::Import)));
            let tools = column![
                row![
                    hover_hint(create, source, tooltip::Position::Bottom),
                    hover_hint(
                        import,
                        "Choose ReShiki drawings, ChemDraw files or template libraries",
                        tooltip::Position::Bottom
                    )
                ]
                .spacing(6),
                empty.then(|| text(source).size(11).style(muted_text)),
                inspector_tabs(
                    [
                        (Filter::All, "All"),
                        (Filter::Mine, "My templates"),
                        (Filter::Favorites, "Favorites"),
                    ]
                    .map(|(filter, label)| (
                        format!("template-filter-{filter:?}"),
                        label,
                        state.filter == filter,
                        action(A::Filter(filter)),
                    ))
                ),
            ]
            .spacing(8);
            body = body
                .push(search.extend(self.add_from_calculations()))
                .push(tools);
        } else {
            let label = match state.filter {
                Filter::Mine => "← My templates",
                Filter::Favorites => "← Favorites",
                Filter::All => "← Browse templates",
            };
            body = body.push(
                accessible_command("template-browse", label, label).on_press(action(A::Browse)),
            );
        }
        body
    }

    fn active_template_details<'a>(
        &'a self,
        mut body: iced::widget::Column<'a, Message>,
        t: &'a reshiki::templates::Template,
    ) -> iced::widget::Column<'a, Message> {
        use super::template_library::Action as A;
        let action = Message::Templates;
        let state = &self.templates;
        let preview: Element<'_, reshiki::templates::Anchor> =
            canvas(crate::canvas::TemplateAnchorPreview {
                document: &t.document,
                anchor: state.anchor,
                locants: Some(&t.locants),
            })
            .width(Length::Fill)
            .height(145)
            .into();
        body = body.push(horizontal_line()).push(text(&t.name).size(14));
        if self.template_index >= reshiki::templates::LIBRARY.len() {
            body = body.push(text(&t.group).size(12).style(muted_text));
        }
        if t.is_layout() {
            // A whole figure: no atom to attach, placed once.
            return body
                .push(
                    canvas(crate::canvas::TemplateThumbnail(&t.document, None))
                        .width(Length::Fill)
                        .height(145),
                )
                .push(
                    row![
                        panel_action("Place", Message::InsertTemplate(self.template_index))
                            .style(crate::appearance::primary),
                        panel_action(
                            if state.library.favorite(&t.id) {
                                "★ Saved"
                            } else {
                                "☆ Favorite"
                            },
                            action(A::Favorite(self.template_index))
                        )
                    ]
                    .spacing(6),
                )
                .push(
                    text("Click the canvas or a page to place it.")
                        .size(11)
                        .style(muted_text),
                )
                .push(text(&t.note).size(11).style(muted_text));
        }
        body = body
            .push(
                crate::appearance::pick_list(
                    [
                        reshiki::templates::Connection::Connect,
                        reshiki::templates::Connection::ShareAtom,
                        reshiki::templates::Connection::FuseBond,
                    ],
                    Some(state.connection),
                    |mode| Message::Templates(A::Connection(mode)),
                )
                .text_size(12)
                .width(Length::Fill),
            )
            .push(preview.map(|a| Message::Templates(A::Anchor(a))))
            .push(text(state.connection.hint()).size(11).style(muted_text))
            .push(
                row![
                    text(super::template_library::anchor_label(t, state.anchor))
                        .size(11)
                        .width(Length::Fill),
                    command("Auto", action(A::Anchor(reshiki::templates::Anchor::Auto)))
                        .style(crate::appearance::secondary)
                ]
                .align_y(Alignment::Center),
            )
            .push(
                row![
                    panel_action("Place", Message::InsertTemplate(self.template_index))
                        .style(crate::appearance::primary),
                    panel_action(
                        if state.library.favorite(&t.id) {
                            "★ Saved"
                        } else {
                            "☆ Favorite"
                        },
                        action(A::Favorite(self.template_index))
                    )
                ]
                .spacing(6),
            )
            .push(
                checkbox(state.repeat)
                    .label("Keep placing")
                    .text_size(12)
                    .size(14)
                    .on_toggle(|v| Message::Templates(A::Repeat(v))),
            )
            .push(
                text(if state.repeat {
                    "Click again to add another copy. Esc finishes placement."
                } else {
                    "Returns to Select after one placement."
                })
                .size(11)
                .style(muted_text),
            );
        if !t.note.is_empty() {
            body = body.push(text(&t.note).size(11).style(muted_text));
        }
        if self.template_index >= reshiki::templates::LIBRARY.len() {
            body = body
                .push(
                    row![
                        panel_action("Edit", action(A::EditDetails)),
                        panel_action("Remember anchor", action(A::RememberAnchor))
                    ]
                    .spacing(5),
                )
                .push(
                    panel_action("Replace from selection", action(A::Replace)).on_press_maybe(
                        (!self.tab.selected.is_empty()).then(|| action(A::Replace)),
                    ),
                )
                .push(panel_action("Remove template", action(A::Remove)));
        }
        body
    }

    fn template_library_browser<'a>(
        &'a self,
        mut body: iced::widget::Column<'a, Message>,
    ) -> iced::widget::Column<'a, Message> {
        use super::template_library::{Action as A, Filter};
        let action = Message::Templates;
        let state = &self.templates;
        let categories = state.collection == "All collections"
            && state.query.trim().is_empty()
            && state.filter == Filter::All;
        let mut navigation = row![].spacing(5).align_y(Alignment::Center);
        if categories {
            navigation = navigation.push(section("Categories"));
        } else if state.collection != "All collections" || !state.query.trim().is_empty() {
            navigation = navigation.push(
                accessible_command("template-back", "Back to previous templates", "← Back")
                    .on_press(action(A::Browse)),
            );
        }
        navigation = navigation.push(Space::new().width(Length::Fill));
        if state.can_forward() {
            navigation = navigation.push(
                accessible_command("template-forward", "Forward in templates", "Forward →")
                    .on_press(action(A::Forward)),
            );
        }
        if categories {
            let mut categories =
                std::collections::BTreeMap::<&str, &reshiki::templates::Template>::new();
            for template in state.library.iter() {
                for name in super::template_library::categories(template) {
                    categories.entry(name).or_insert(template);
                }
            }
            body = body.push(navigation);
            let entries: Vec<_> = categories.into_iter().collect();
            for tiles in entries.chunks(3) {
                let mut line = row![].spacing(6);
                for (name, sample) in tiles {
                    line = line.push(template_tile(
                        format!("template-category-{name}"),
                        name,
                        &sample.document,
                        action(A::Collection((*name).into())),
                    ));
                }
                body = body.push(line);
            }
            return body;
        }
        let mut matches: Vec<_> = state
            .library
            .iter()
            .enumerate()
            .filter(|(i, t)| state.matches(*i, t))
            .collect();
        // Longer custom names and collection labels need more room than a tile.
        let full_width = |&(index, t): &(usize, &reshiki::templates::Template)| {
            index >= reshiki::templates::LIBRARY.len() || t.is_layout()
        };
        if !state.query.trim().is_empty() {
            matches.sort_by_cached_key(|(_, t)| state.search_rank(t));
        } else if state.filter == Filter::Mine {
            // Show additions immediately, even in a long personal library.
            matches.reverse();
        } else {
            matches.sort_by_key(|entry| !full_width(entry));
        }
        let empty = matches.is_empty();
        body = body.push(
            navigation.push(
                text(format!(
                    "{} · {} {}",
                    if state.collection == "All collections" {
                        match state.filter {
                            Filter::All => "Results",
                            Filter::Mine => "My templates",
                            Filter::Favorites => "Favorites",
                        }
                    } else {
                        &state.collection
                    },
                    matches.len(),
                    if matches.len() == 1 {
                        "template"
                    } else {
                        "templates"
                    }
                ))
                .size(11)
                .style(muted_text),
            ),
        );
        // Group only adjacent results so the layout preserves search order.
        for group in matches.chunk_by(|a, b| full_width(a) == full_width(b)) {
            if group.first().is_some_and(full_width) {
                for &(index, template) in group {
                    body = body.push(
                        reshiki::accessibility::button(
                            format!("template-tile-{}", template.id),
                            format!("{} · {}", template.name, template.group),
                            template_row(&template.document, &template.name, &template.group),
                        )
                        .padding(4)
                        .width(Length::Fill)
                        .style(control(false))
                        .on_press(Message::InsertTemplate(index)),
                    );
                }
            } else {
                for tiles in group.chunks(3) {
                    let mut line = row![].spacing(6);
                    for &(index, template) in tiles {
                        line = line.push(template_tile(
                            format!("template-tile-{}", template.id),
                            &template.name,
                            &template.document,
                            Message::InsertTemplate(index),
                        ));
                    }
                    body = body.push(line);
                }
            }
        }
        if empty {
            body = body.push(
                text(if !state.query.trim().is_empty() || state.collection != "All collections" {
                    "No matching templates. Try a different name or search all categories."
                } else if state.filter == Filter::Mine {
                    "Save a selection or a whole drawing with New template. You can also import .rsk, .cdx, .cdxml and .reshiki-templates files."
                } else {
                    "Open a template and choose ☆ Favorite to keep it here."
                })
                    .size(12)
                    .style(muted_text),
            );
        }
        body
    }

    fn abbreviations_panel(&self) -> Element<'_, Message> {
        use super::abbreviations::Action as A;
        let action = Message::Abbreviations;
        let selected: Vec<_> = self
            .tab
            .doc
            .abbreviations
            .iter()
            .filter(|g| g.members.iter().any(|id| self.tab.selected.contains(id)))
            .collect();
        let choices: Vec<String> = reshiki::abbreviations::group_labels()
            .into_iter()
            .chain(reshiki::ligands::LABELS.iter().map(|s| (*s).into()))
            .chain(reshiki::chemistry::abbreviations::residue_labels())
            .collect();
        let findable = reshiki::chemistry::abbreviations::residue(&self.abbreviations.preset)
            .is_some()
            || reshiki::chemistry::abbreviations::lookup(&self.abbreviations.preset)
                .is_ok_and(|group| group.is_some());
        // Disabled commands say what they need.
        let item = |label, message: Message, enabled: bool, hint, reason| {
            hover_hint(
                panel_action(label, message.clone()).on_press_maybe(enabled.then_some(message)),
                if enabled { hint } else { reason },
                tooltip::Position::Top,
            )
        };
        let wait = "Wait for the current chemistry job to finish";
        let label = self.abbreviations.label.trim();
        let mut fragment_labels = column![
            crate::appearance::text_input("Label, e.g. Ar", &self.abbreviations.label)
                .on_input(move |s| action(A::Label(s)))
                .on_submit(action(A::Contract))
                .size(13),
            crate::appearance::text_input(
                "From the right (optional)",
                &self.abbreviations.reverse_label
            )
            .on_input(move |s| action(A::ReverseLabel(s)))
            .on_submit(action(A::Contract))
            .size(13),
        ]
        .spacing(6);
        for warning in self.tab.doc.contract_label_warnings(
            &self.tab.selected,
            label,
            &self.abbreviations.reverse_label,
        ) {
            fragment_labels = fragment_labels.push(text(warning).size(11).style(muted_text));
        }
        let fragment_labels = hover_hint(
            fragment_labels,
            reshiki::abbreviations::CONTRACT_LABEL_HINT,
            tooltip::Position::Top,
        );
        let mut body = column![
            command("‹ Properties", Message::Inspector(InspectorTab::Properties)),
            text("Chemical abbreviations").size(18),
            text("Compact labels with the complete molecule inside.").size(12).style(muted_text),
            row![
                item("Expand selected", action(A::Expand), !selected.is_empty(), "Restore the atoms and bonds of the selected abbreviations", "Select an abbreviation first"),
                item("Expand all", action(A::ExpandAll), !self.tab.doc.abbreviations.is_empty(), "Restore every abbreviation in the drawing", "The drawing has no abbreviations"),
            ]
            .spacing(6),
            horizontal_line(),
            section("Common group or residue"),
            crate::appearance::pick_list(choices, Some(self.abbreviations.preset.clone()), move |s| action(A::Preset(s))).width(Length::Fill).text_size(14),
            item(
                "Find selected label",
                action(A::FindLabel),
                !self.tab.busy && !self.tab.doc.atoms.is_empty() && findable,
                "Contracts matching groups or amino-acid residues into the selected label",
                if self.tab.busy { wait } else if !findable { "Find supports catalog groups and amino-acid residues" } else { "Draw or import a molecule first" },
            ),
            item(
                "Replace selected endpoint",
                action(A::Replace),
                !self.tab.busy && !self.tab.selected.is_empty(),
                "Replaces one terminal atom or an existing abbreviation. Its connecting bond stays in place.",
                if self.tab.busy { wait } else { "Select one terminal atom or an existing abbreviation" },
            ),
            horizontal_line(),
            item(
                "Contract common groups",
                action(A::Find),
                !self.tab.busy && !self.tab.doc.atoms.is_empty(),
                "Contracts recognized common groups into labels",
                if self.tab.busy { wait } else { "Draw or import a molecule first" },
            ),
            text(if self.tab.selected.is_empty() { "Searches the whole drawing." } else { "Complete groups in the selection only." }).size(11).style(muted_text),
            horizontal_line(),
            section("Name a selected fragment"),
            fragment_labels,
            item(
                "Abbreviate selection",
                action(A::Contract),
                !self.tab.selected.is_empty() && !label.is_empty(),
                "Select a connected fragment whose outside bonds meet at most two selected atoms. A custom name does not change its chemistry.",
                if self.tab.selected.is_empty() { "Select a connected fragment first" } else { "Enter a label first" },
            ),
            item(
                "Save as abbreviation",
                action(A::Define),
                !self.tab.selected.is_empty() && !label.is_empty(),
                "Saves the selected group and its one outside bond to your abbreviations, so typing this label on any endpoint creates it.",
                if self.tab.selected.is_empty() { "Select a group with one bond to the rest of the drawing" } else { "Enter a label first" },
            ),
            horizontal_line(),
        ].spacing(10);
        if let Some(warning) = &self.abbreviations.catalog_warning {
            body = body.push(
                text(warning)
                    .size(11)
                    .style(crate::appearance::text_color(Color::from_rgb8(182, 66, 61))),
            );
        }
        for group in selected {
            let atoms = group
                .members
                .iter()
                .filter(|id| self.tab.doc.atom(**id).is_some_and(|a| a.element != "*"))
                .count();
            body = body.push(
                text(format!(
                    "{} · {} atom{}",
                    group.label,
                    atoms,
                    if atoms == 1 { "" } else { "s" }
                ))
                .size(12)
                .style(crate::appearance::text_color(Color::from_rgb8(
                    17, 126, 108,
                ))),
            );
        }
        body.into()
    }

    fn atom_labels_panel(&self) -> Element<'_, Message> {
        use super::atom_labels::{Action as A, Scope};
        use reshiki::atom_labels::{Carbons, HydrogenPosition};
        let ids = self.label_ids();
        let atoms: Vec<_> = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| ids.contains(&a.id))
            .collect();
        let carbon_values: Vec<_> = atoms
            .iter()
            .map(|a| {
                a.display
                    .carbons
                    .unwrap_or(self.tab.doc.atom_labels.carbons)
            })
            .collect();
        let carbons = if atoms.is_empty() {
            Some(self.tab.doc.atom_labels.carbons)
        } else {
            carbon_values
                .first()
                .copied()
                .filter(|c| carbon_values.iter().all(|v| v == c))
        };
        let hydrogens = if atoms.is_empty() {
            self.tab.doc.atom_labels.hydrogens
        } else {
            atoms
                .iter()
                .all(|a| reshiki::atom_labels::hydrogens(a, &self.tab.doc))
        };
        let stereo = if atoms.is_empty() {
            self.tab.doc.atom_labels.stereo
        } else {
            atoms.iter().all(|a| {
                a.display
                    .stereo
                    .show
                    .unwrap_or(self.tab.doc.atom_labels.stereo)
            })
        };
        let stereo_groups = if atoms.is_empty() {
            self.tab.doc.atom_labels.stereo_groups
        } else {
            atoms.iter().all(|a| {
                a.display
                    .stereo_group
                    .show
                    .unwrap_or(self.tab.doc.atom_labels.stereo_groups)
            })
        };
        let position = atoms
            .first()
            .map(|a| a.display.hydrogen_position)
            .filter(|p| atoms.iter().all(|a| a.display.hydrogen_position == *p));
        let notes = reshiki::atom_labels::hidden_label_notes(&self.tab.doc, &atoms);
        let mut hydrogen_control = column![
            checkbox(hydrogens)
                .label("Show implied hydrogens")
                .text_size(12)
                .on_toggle(|v| Message::Labels(A::Hydrogens(v)))
        ]
        .spacing(4);
        if let Some(note) = notes.hydrogens {
            hydrogen_control = hydrogen_control.push(text(note).size(11).style(muted_text));
        }
        let mut charge_control = column![
            checkbox(atoms.iter().all(|a| !a.display.hide_charge))
                .label("Show charge labels")
                .text_size(12)
                .on_toggle(|v| Message::Labels(A::Charges(v)))
        ]
        .spacing(4);
        if let Some(note) = notes.charges {
            charge_control = charge_control.push(text(note).size(11).style(muted_text));
        }
        let mut body = column![
            command("‹ Properties", Message::Inspector(InspectorTab::Properties)),
            section("Atom labels"),
            crate::appearance::pick_list(
                [Scope::Drawing, Scope::Selection],
                Some(self.tab.labels.scope),
                |s| Message::Labels(A::Scope(s))
            )
            .text_size(12)
            .width(Length::Fill),
            text(format!("{} atoms in scope", ids.len()))
                .size(11)
                .style(muted_text),
            text("Carbon labels").size(12),
            crate::appearance::pick_list(Carbons::ALL, carbons, |v| Message::Labels(A::Carbons(v)))
                .placeholder("Mixed")
                .text_size(12)
                .width(Length::Fill),
            hydrogen_control,
            charge_control,
            text("Hydrogen position").size(12),
            crate::appearance::pick_list(HydrogenPosition::ALL, position, |v| Message::Labels(
                A::Position(v)
            ))
            .placeholder("Mixed")
            .text_size(12)
            .width(Length::Fill),
        ]
        .spacing(9);
        if let Some(attachment) = self.label_attachment_picker(&atoms) {
            body = body
                .push(text("Bond attachment (text labels)").size(12))
                .push(attachment);
        }
        body = body.push(
            column![
                text("Display settings keep the molecular composition intact.")
                    .size(11)
                    .style(muted_text),
                horizontal_line(),
                section("Atom numbers"),
                row![
                    crate::appearance::text_input("1, atom1, a, α…", &self.tab.labels.seed)
                        .on_input(|s| Message::Labels(A::Seed(s)))
                        .on_submit(Message::Labels(A::Number))
                        .size(12)
                        .padding(7),
                    command("Number", Message::Labels(A::Number))
                        .style(crate::appearance::secondary)
                        .on_press_maybe((!ids.is_empty()).then_some(Message::Labels(A::Number))),
                    command("IUPAC locants", Message::Labels(A::IupacLocants))
                        .style(crate::appearance::secondary)
                        .on_press_maybe(
                            (!self.tab.selected.is_empty() && !self.tab.labels.locants_running())
                                .then_some(Message::Labels(A::IupacLocants))
                        )
                ]
                .spacing(5),
                text("Sequence follows atom creation/import order.")
                    .size(11)
                    .style(muted_text),
                checkbox(self.tab.labels.ring_atoms_only)
                    .label("Ring atoms only")
                    .text_size(12)
                    .on_toggle(|value| Message::Labels(A::RingAtomsOnly(value))),
                self.locant_numbering_controls(),
                panel_action("Clear numbers", Message::Labels(A::ClearNumbers)),
            ]
            .spacing(9),
        );
        if ids.len() == 1 {
            body = body.push(text("Custom atom number").size(12)).push(
                row![
                    crate::appearance::text_input("e.g. Cα or 12a", &self.tab.labels.number)
                        .on_input(|s| Message::Labels(A::Text(s)))
                        .on_submit(Message::Labels(A::ApplyText))
                        .size(12)
                        .padding(7),
                    command("Set", Message::Labels(A::ApplyText))
                        .style(crate::appearance::secondary)
                ]
                .spacing(5),
            );
        }
        body = self.atom_label_stereo_section(body, stereo, stereo_groups);
        self.atom_label_indicator_section(body)
    }

    fn locant_numbering_controls(&self) -> Element<'_, Message> {
        use super::atom_labels::Action as A;
        if let Some(count) = self.tab.labels.locants_replacements(
            &self.tab.doc,
            self.tab.file_epoch,
            self.tab.revision,
        ) {
            return column![
                text(format!("Replace {count} existing atom numbers?")).size(12),
                row![
                    panel_action("Replace", Message::Labels(A::ReplaceLocants)),
                    panel_action("Cancel", Message::Labels(A::CancelLocants)),
                ]
                .spacing(5),
            ]
            .spacing(5)
            .into();
        }
        if self.tab.labels.locants_running() {
            return row![
                text("Generating parent locants…")
                    .size(11)
                    .style(muted_text),
                command("Cancel", Message::Labels(A::CancelLocants))
                    .style(crate::appearance::secondary),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .into();
        }
        Space::new().height(0).into()
    }

    fn atom_label_stereo_section<'a>(
        &'a self,
        mut body: iced::widget::Column<'a, Message>,
        stereo: bool,
        stereo_groups: bool,
    ) -> iced::widget::Column<'a, Message> {
        use super::atom_labels::Action as A;
        use reshiki::atom_labels::AxialDescriptors;
        body = body
            .push(horizontal_line())
            .push(section("Stereochemistry"))
            .push(hover_hint(
                checkbox(stereo)
                    .label("Show stereodescriptors\n(R/S, E/Z…)")
                    .text_size(12)
                    .on_toggle(|v| Message::Labels(A::Stereo(v))),
                "R/S: stereocenter; swaps in the mirror image.\n\
                     r/s: pseudoasymmetric center; unchanged in the mirror image.\n\
                     E/Z: double bond; unchanged in the mirror image.\n\
                     M/P: axial or planar chirality (Ra/Sa when chosen).\n\
                     seqCis/seqTrans: enantiomorphic double bond; swaps in the mirror image.",
                tooltip::Position::Left,
            ))
            .push(hover_hint(
                checkbox(stereo_groups)
                    .label("Show stereo groups\n(abs, and1, or1)")
                    .text_size(12)
                    .on_toggle(|v| Message::Labels(A::StereoGroups(v))),
                "abs: configuration exactly as drawn.\n\
                     and1: racemic; the drawn form and its mirror image, 1:1.\n\
                     or1: one of the two forms, not known which.\n\
                     Centers with the same label flip together. Set groups in the inspector's Stereo groups section.",
                tooltip::Position::Left,
            ))
            .push(
                checkbox(self.tab.doc.atom_labels.dl_descriptors)
                    .label("Show D/L for amino acids and sugars")
                    .text_size(12)
                    .on_toggle(|v| Message::Labels(A::DlDescriptors(v))),
            )
            .push(
                checkbox(self.tab.doc.atom_labels.roman_stereo_parentheses)
                    .label("Upright stereo parentheses (whole drawing)")
                    .text_size(12)
                    .on_toggle(|v| Message::Labels(A::RomanStereoParentheses(v))),
            )
            .push(
                checkbox(self.tab.doc.atom_labels.mark_undefined_stereocentres)
                    .label("Mark undefined stereocenters")
                    .text_size(12)
                    .on_toggle_maybe((stereo && self.tab.doc.atom_labels.stereo).then_some(|v| Message::Labels(A::MarkUndefined(v)))),
            )
            .push(
                checkbox(self.tab.doc.atom_labels.undefined_xi)
                    .label("Use Ξ/ξ for undefined (IUPAC)")
                    .text_size(12)
                    .on_toggle_maybe((stereo && self.tab.doc.atom_labels.stereo && self.tab.doc.atom_labels.mark_undefined_stereocentres).then_some(|v| Message::Labels(A::UndefinedXi(v)))),
            )
            .push(hover_hint(
                checkbox(self.tab.doc.atom_labels.steroid_alpha_beta)
                    .label("Steroid α/β (3β, 5α…)")
                    .text_size(12)
                    .on_toggle_maybe(stereo.then_some(|v| Message::Labels(A::SteroidAlphaBeta(v)))),
                "α: below the ring plane, β: above it, in standard steroid orientation; other centers keep R/S",
                tooltip::Position::Left,
            ))
            .push(
                text("Labels update after chemical edits. (?) or (Ξ)/(ξ) marks undefined configuration when enabled.")
                    .size(11)
                    .style(muted_text),
            )
            .push(text("Axial descriptors").size(12))
            .push(
                crate::appearance::pick_list(
                    AxialDescriptors::ALL,
                    Some(self.tab.doc.atom_labels.axial_descriptors),
                    |value| Message::Labels(A::AxialDescriptors(value)),
                )
                .text_size(12)
                .width(Length::Fill),
            )
            .push(
                text("Applies to the whole drawing.")
                    .size(11)
                    .style(muted_text),
            );
        if let Some(notice) = &self.tab.chemistry_notice {
            let line = text(notice).size(11);
            // Generic structures wait for expansion: information, not an error.
            body = body.push(if notice == reshiki::atom_labels::refresh::GENERIC_NOTICE {
                line.style(muted_text)
            } else {
                line.style(crate::appearance::text_color(Color::from_rgb8(182, 66, 61)))
            });
        }
        body = body
            .push(
                panel_action("Check drawing", Message::Analyze)
                    .on_press_maybe((!self.tab.busy).then_some(Message::Analyze)),
            )
            .push(
                checkbox(self.appearance.iupac_style_notes)
                    .label("IUPAC style notes in Check drawing")
                    .text_size(12)
                    .on_toggle(|v| Message::Stereo(super::stereo::Action::IupacStyleNotes(v))),
            );
        self.stereo_note_lines(body, "stereo")
    }

    /// The stereo findings and their fixes; `ids` keeps the accessibility
    /// ids of the findings list apart from the panel's.
    pub(super) fn stereo_note_lines<'a>(
        &'a self,
        body: iced::widget::Column<'a, Message>,
        ids: &str,
    ) -> iced::widget::Column<'a, Message> {
        let body = self.stereo_findings(body, ids);
        match self.stereo_fixes(ids) {
            Some(fixes) => body.push(fixes),
            None => body,
        }
    }

    fn stereo_findings<'a>(
        &'a self,
        mut body: iced::widget::Column<'a, Message>,
        ids: &str,
    ) -> iced::widget::Column<'a, Message> {
        for (index, note) in self.tab.stereo_notes.iter().enumerate() {
            body = body.push(
                reshiki::accessibility::button(
                    format!("{ids}-finding-{index}"),
                    note.message.as_str(),
                    row![finding_dot(), text(&note.message).size(12)]
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .on_press(Message::Stereo(super::stereo::Action::Select(index)))
                .width(Length::Fill)
                .padding([6, 8])
                .style(control(false)),
            );
        }
        body
    }

    /// Reverse and Redraw stereo bonds, when a finding has stereo bonds to fix.
    fn stereo_fixes<'a>(&self, ids: &str) -> Option<Element<'a, Message>> {
        use super::stereo::Action;
        use reshiki::chemistry::stereo_lint::Kind;
        let notes = &self.tab.stereo_notes;
        // Undefined stereocentres have no stereo bonds to fix.
        if !notes.iter().any(|note| note.kind != Kind::Undefined) {
            return None;
        }
        let mut actions = row![].spacing(6);
        if notes.iter().any(|note| note.kind == Kind::Reversed) {
            actions = actions.push(
                accessible_command(format!("{ids}-reverse"), "Reverse", "Reverse")
                    .on_press(Message::Stereo(Action::Reverse))
                    .style(crate::appearance::secondary),
            );
        }
        actions = actions.push(
            accessible_command(
                format!("{ids}-redraw"),
                "Redraw stereo bonds",
                "Redraw stereo bonds",
            )
            .on_press(Message::Stereo(Action::Redraw))
            .style(crate::appearance::secondary),
        );
        Some(container(actions).padding([4, 0]).into())
    }

    fn atom_label_indicator_section<'a>(
        &'a self,
        body: iced::widget::Column<'a, Message>,
    ) -> Element<'a, Message> {
        use super::atom_labels::Action as A;
        body.push(horizontal_line())
            .push(section("Indicator appearance"))
            .push(
                row![
                    crate::appearance::text_input("Size in pt", &self.tab.labels.size)
                        .on_input(|s| Message::Labels(A::Size(s)))
                        .on_submit(Message::Labels(A::ApplySize))
                        .size(12)
                        .padding(7),
                    text("pt").size(11),
                    command("Apply", Message::Labels(A::ApplySize))
                        .style(crate::appearance::secondary)
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .push(panel_action(
                "Use current toolbar text style",
                Message::Labels(A::ToolbarStyle),
            ))
            .push(panel_action(
                "Position numbers & stereo labels",
                Message::Labels(A::PositionIndicators),
            ))
            .push(panel_action(
                "Restore automatic positions",
                Message::Labels(A::ResetPositions),
            ))
            .push(panel_action(
                "Use drawing label defaults",
                Message::Labels(A::ResetOverrides),
            ))
            .into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        let summary = self.status.lines().next().unwrap_or(&self.status);
        let error = self.error;
        // A GitHub question, such as a drawing changed there, is amber.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let amber = self.github.amber.as_deref() == Some(self.status.as_str());
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        let amber = false;
        let style = move |theme: &Theme| {
            if error {
                error_text(theme)
            } else if amber {
                text::Style {
                    color: Some(crate::appearance::readable(
                        theme.palette().warning,
                        &[theme.palette().background],
                        reshiki::color_contrast::TEXT_TARGET,
                    )),
                }
            } else {
                muted_text(theme)
            }
        };
        // One line in the room left beside the controls; the full text of
        // long or multi-line messages is a tooltip.
        let line = responsive(move |size| {
            // Key symbols, as in "⇧⌘G ungroups", use the shortcut font.
            let message: Element<'_, Message> = if summary.contains(super::shortcuts::symbol) {
                rich_text(super::shortcuts::spans(summary))
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .style(style)
                    .into()
            } else {
                text(summary)
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .style(style)
                    .into()
            };
            let has_details = self.status.contains('\n') || text_width(summary, 11.) > size.width;
            if !has_details {
                return container(message).id("status-message").into();
            }
            // Keep the cue outside the clipped message so it remains visible
            // beside the controls.
            row![
                container(hover_hint(
                    message,
                    self.status.as_str(),
                    tooltip::Position::Top
                ))
                .id("status-message")
                .width(Length::Fill)
                .clip(true),
                hover_hint(
                    container(text("…").size(14).style(style))
                        .id("status-details")
                        .padding([0, 3]),
                    self.status.as_str(),
                    tooltip::Position::Top,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        })
        .height(Length::Shrink);
        let mut status = row![].spacing(8).align_y(Alignment::Center);
        // GitHub first: its button (outside, so the controls never squeeze
        // it out), then the chip of the drawing in front.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        {
            status = status.push(self.github_chip());
        }
        status = if let Some((key, progress, owns_status)) = self.engine_progress() {
            let id = if owns_status {
                "status-message"
            } else {
                "engine-progress"
            };
            let controls = row![
                container(text(progress).size(11).style(muted_text)).id(id),
                hover_hint(
                    accessible_command("engine.cancel", "Cancel chemistry operation", "Cancel")
                        .on_press(Message::CancelEngine(key)),
                    "Cancel this operation · Esc",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if owns_status {
                status.push(controls.width(Length::Fill))
            } else {
                status.push(line).push(controls)
            }
        } else {
            status.push(line)
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((id, name)) = self.orca_progress() {
            status = status
                .push(text(format!("Converting {name}…")).size(11))
                .push(
                    accessible_command("orca.cancel", "Cancel ORCA conversion", "Cancel")
                        .on_press(Message::Orca(super::files::orca::Action::Cancel(id))),
                );
        }
        if self.xtb_running()
            && !self.xtb_live_path_controls_visible()
            && !self.xtb_reaction_card_shows_live_search()
        {
            status = status.push(hover_hint(
                accessible_command("xtb.status.cancel", "Cancel calculation", "Cancel")
                    .on_press(Message::Xtb(super::xtb::Action::Cancel)),
                "Cancel the calculation · Esc",
                tooltip::Position::Top,
            ));
        }
        if self.updates.available() {
            status = status.push(
                accessible_command("status-update", "Update available", "Update available")
                    .on_press(Message::Updates(super::updates::Action::Show(true)))
                    .style(control(true)),
            );
        }
        // Only a failed recovery save shows a dot: the tab's dot already
        // says what is unsaved.
        if self.tab.autosave_status.starts_with("Recovery save failed") {
            status = status.push(hover_hint(
                container(
                    container(Space::new().width(7).height(7)).style(move |theme| {
                        container::Style {
                            background: Some(
                                crate::appearance::themed(theme, Color::from_rgb8(168, 52, 47))
                                    .into(),
                            ),
                            border: Border {
                                radius: 4.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }
                    }),
                )
                .padding(5),
                self.tab.autosave_status.as_str(),
                tooltip::Position::Top,
            ));
        }
        let controls = iced::widget::Row::with_children(self.document_settings())
            .spacing(8)
            .align_y(Alignment::Center)
            .height(32)
            .push(divider())
            .push(self.view_menu())
            .extend(self.zoom_controls());
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let controls = match self.agent_pill() {
            Some(pill) => controls.push(pill),
            None => controls,
        };
        // One row at every width: the message shortens, its full text stays
        // in the tooltip, and the controls keep their place.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let content = row![self.github_button()];
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        let content = row![];
        let content = content
            .push(status.width(Length::Fill).height(32))
            .push(controls)
            .spacing(8)
            .align_y(Alignment::Center);
        container(content)
            .id("status-bar")
            .padding([6, 14])
            .style(panel)
            .into()
    }

    pub(super) fn zoom_controls(&self) -> [Element<'_, Message>; 4] {
        [
            accessible_command("status-zoom-out", "Zoom out", "−")
                .on_press(Message::Zoom(0.8))
                .into(),
            text(format!("{:.0}%", self.tab.camera.zoom * 100.0))
                .size(11)
                .width(38)
                .center()
                .into(),
            accessible_command("status-zoom-in", "Zoom in", "+")
                .on_press(Message::Zoom(1.25))
                .into(),
            accessible_command("status-fit", "Fit drawing in view", "Fit")
                .on_press(Message::Fit)
                .into(),
        ]
    }

    /// The combined style chooser and the canvas light/dark control.
    fn document_settings(&self) -> [Element<'_, Message>; 2] {
        let dark = self.tab.doc.canvas_theme.is_dark();
        [
            self.status_style(),
            hover_hint(
                reshiki::accessibility::button(
                    "canvas-theme",
                    "Dark canvas",
                    iced::widget::canvas(Glyph(if dark { Icon::Moon } else { Icon::Sun }, true))
                        .width(24)
                        .height(24),
                )
                .padding(3)
                .style(control(false))
                .checked(dark)
                .on_press(Message::CanvasTheme(self.tab.doc.canvas_theme.toggled())),
                if dark {
                    "Dark canvas · Switch to light · Remembered for new drawings and imports"
                } else {
                    "Light canvas · Switch to dark · Remembered for new drawings and imports"
                },
                tooltip::Position::Top,
            )
            .into(),
        ]
    }
}

pub(super) fn template_row<'a>(
    drawing: &'a reshiki::document::Document,
    name: &'a str,
    group: &'a str,
) -> iced::widget::Row<'a, Message> {
    row![
        canvas(crate::canvas::TemplateThumbnail(drawing, None))
            .width(64)
            .height(44),
        column![text(name).size(12), text(group).size(11).style(muted_text)]
            .spacing(3)
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
}

fn template_tile<'a>(
    id: String,
    title: &'a str,
    document: &'a reshiki::document::Document,
    message: Message,
) -> Element<'a, Message> {
    let preview = canvas(crate::canvas::TemplateThumbnail(document, None))
        .width(54)
        .height(42);
    hover_hint(
        reshiki::accessibility::button(
            id,
            title,
            column![
                preview,
                text(title)
                    .size(11)
                    .height(31)
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            ]
            .spacing(3)
            .align_x(Alignment::Center),
        )
        .padding([4, 5])
        .width(90)
        .style(control(false))
        .on_press(message),
        title,
        tooltip::Position::Left,
    )
    .into()
}

const PALETTE_WIDTH: f32 = 104.;
pub(super) const INSPECTOR_WIDTH: f32 = 320.;
const INSPECTOR_REVEAL_MARGIN: f32 = 16.;
/// The inspector's tab strip: a segmented control. Equal segments cannot fit
/// "Properties" at 12 px, so each grows with its label.
const INSPECTOR_TABS: [(&str, InspectorTab); 4] = [
    ("Properties", InspectorTab::Properties),
    ("Predict", InspectorTab::Predict),
    ("Add", InspectorTab::Templates),
    ("Export", InspectorTab::Export),
];
/// The tallest the Check drawing findings grow before they scroll; with the
/// header and fixes it fits under the button in the minimum 680 pt window.
const FINDINGS_HEIGHT: f32 = 360.;
/// The tab track's distance from the panel's edges, and its rim around the
/// segments.
pub(super) const SEGMENT_MARGIN: f32 = 4.;
const TRACK_INSET: f32 = 2.;
/// A GitHub drawing's History clock after the track: a 14 px glyph in a
/// 20 px button, 4 px from the track.
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop-lite"),
    allow(dead_code, reason = "This edition has no GitHub drawings")
)]
const HISTORY_BUTTON: f32 = 20.;
const HISTORY_GAP: f32 = 4.;
/// A tab segment's share of the track: its label's width plus 3 px on each
/// side, so every label keeps that margin whenever the labels fit at all.
fn segment_portion(label: &str) -> u16 {
    text_width(label, 12.).ceil() as u16 + 6
}
const TOOL_BUTTON_WIDTH: f32 = 32.;
/// Leave room for the atom rows below the drawing tools at the default height.
const TOOL_BUTTON_HEIGHT: f32 = 28.;
const TOOL_GAP: f32 = 1.;
/// The scrolled tools and atoms fade out this far above the Help button.
const PALETTE_FADE: f32 = 16.;
const ATOM_BUTTON: f32 = 28.;
const ATOM_GAP: f32 = 2.;
/// The ATOMS buttons by line: H first, then the common organic elements, as
/// in Ketcher's atom toolbar; the dummy atom and R group get their own line.
const PALETTE_ELEMENTS: [&[&str]; 4] = [
    &["H", "C", "N"],
    &["O", "S", "P"],
    &["F", "Cl", "Br"],
    &["*", super::palettes::R_GROUP],
];
const CONTEXT_HEIGHT: f32 = 46.;
const CONTEXT_PADDING: f32 = 14.;
pub(super) const CONTEXT_GAP: f32 = 10.;
const DIVIDER: f32 = 11.;
const MORE_WIDTH: f32 = 30.;
/// A context row field with its unit inside.
const UNIT_FIELD: f32 = 54.;

/// The context bar's frame, the full row width, around the tool row or the
/// bar of a modal state (3D preview, Move & attach, Coordinate in place).
fn context_frame<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([5., CONTEXT_PADDING])
        .center_y(CONTEXT_HEIGHT)
        .clip(true)
        .style(panel)
        .into()
}

/// A context row command that can fold into the ⋯ menu.
pub(super) struct RowCommand {
    pub label: &'static str,
    /// The full name: in the ⋯ menu, the tooltip and the accessibility tree.
    pub menu: &'static str,
    pub message: Message,
    pub enabled: bool,
}

impl RowCommand {
    pub(super) fn model_menu(&self) -> bool {
        matches!(
            self.message,
            Message::ContextMenu(super::context_menu::Action::Open(
                super::context_menu::Page::Model3d,
                _
            ))
        )
    }

    /// The single key of a keyboard drawing command, shown on its button.
    fn keycap(&self) -> Option<String> {
        matches!(self.message, Message::KeyboardDrawing(_))
            .then(|| super::shortcuts::label(&self.message))
            .flatten()
    }
}

/// Space between a command's label and its keycap.
const KEYCAP_GAP: f32 = 6.;

/// Width of `keycap`: the key, its padding and its border.
fn keycap_width(key: &str) -> f32 {
    text_width(key, 11.) + 12.
}

/// A key drawn as a small outlined cap beside its command.
fn keycap<'a>(key: String, enabled: bool) -> Element<'a, Message> {
    container(
        rich_text(super::shortcuts::spans(&key))
            .size(11)
            .line_height(1.),
    )
    .padding([1, 5])
    .style(move |theme: &Theme| {
        let ink = if enabled {
            theme.palette().text
        } else {
            crate::appearance::muted(theme)
        };
        container::Style {
            text_color: Some(ink),
            border: Border {
                color: Color { a: 0.35, ..ink },
                width: 1.,
                radius: 4.0.into(),
            },
            ..Default::default()
        }
    })
    .into()
}

/// Shared by the inline context row and its foreground overflow menu.
pub(super) fn keyboard_control_id(message: &Message) -> Option<&'static str> {
    use super::keyboard_drawing::Action;
    match message {
        Message::KeyboardDrawing(Action::Mark) => Some("keyboard-mark"),
        Message::KeyboardDrawing(Action::Connect) => Some("keyboard-connect"),
        Message::KeyboardDrawing(Action::ClearMark) => Some("keyboard-clear-mark"),
        Message::KeyboardDrawing(Action::Coordinate) => Some("keyboard-coordinate"),
        Message::Join(super::joining::Action::BeginCoordination) => Some("coordination.begin"),
        Message::KeyboardDrawing(Action::Leave) => Some("keyboard-done"),
        _ => None,
    }
}

/// Measured widths of a context row's parts.
struct Fold<'a> {
    /// The tool name and its short form.
    name: (f32, f32),
    /// Tool options from their leading divider, without the summary.
    options: f32,
    /// The selection summary with its divider and gaps, or 0.
    summary: f32,
    commands: &'a [f32],
    /// The next keyboard drawing step stays out of overflow when it fits.
    keep_first: bool,
    /// The full and collapsed arrange group.
    arrange: Option<(f32, f32)>,
}

/// How a context row fits its width.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    /// Commands folded into ⋯, from the end.
    folded: usize,
    /// The arrange group is one Arrange ▾ button.
    compact: bool,
    /// The selection summary is shown.
    summary: bool,
    /// The tool name is its short form.
    short: bool,
    /// Width of the name, options and summary, before the commands.
    fixed: f32,
}

/// Fold commands from the end, collapse Arrange, then shorten the summary
/// and tool name. The next keyboard step folds only if those changes are insufficient.
fn fit(width: f32, row: &Fold<'_>) -> Fit {
    let n = row.commands.len();
    let with = |folded, compact, summary: bool, short: bool| {
        let name = if short { row.name.1 } else { row.name.0 };
        Fit {
            folded,
            compact,
            summary,
            short,
            fixed: name + row.options + if summary { row.summary } else { 0. },
        }
    };
    let total = |fit: &Fit| {
        fit.fixed
            + row
                .commands
                .iter()
                .take(n - fit.folded)
                .map(|w| CONTEXT_GAP + w)
                .sum::<f32>()
            + if fit.folded > 0 {
                CONTEXT_GAP + MORE_WIDTH
            } else {
                0.
            }
            + row.arrange.map_or(0., |(full, short)| {
                CONTEXT_GAP + if fit.compact { short } else { full }
            })
    };
    let compact = row.arrange.is_some();
    let summary = row.summary > 0.;
    let short = row.name.1 < row.name.0;
    let limit = n.saturating_sub(usize::from(row.keep_first));
    (0..=limit)
        .map(|folded| with(folded, false, true, false))
        .chain(compact.then(|| with(limit, true, true, false)))
        .chain(summary.then(|| with(limit, compact, false, false)))
        .chain(short.then(|| with(limit, compact, !summary, true)))
        .chain(row.keep_first.then(|| with(n, compact, false, short)))
        .find(|fit| total(fit) <= width)
        .unwrap_or_else(|| with(n, compact, !summary, short))
}

fn chain_atoms_label(mode: reshiki::chains::ChainMode) -> &'static str {
    if mode == reshiki::chains::ChainMode::Snaking {
        "Max atoms"
    } else {
        "Atoms"
    }
}

/// Returns to Select, like Escape.
fn done(label: &str) -> Element<'_, Message> {
    hover_hint(
        command(label, Message::Tool(Tool::Select)),
        "Return to Select · Esc",
        tooltip::Position::Bottom,
    )
    .into()
}

/// Width of one line of interface text, measured like the text widget does.
pub(crate) fn text_width(label: &str, size: f32) -> f32 {
    font_width(
        label,
        size,
        iced::Font::with_name(reshiki::style::ui_font_family()),
    )
}

/// Width of one line of text in `font`.
pub(super) fn font_width(label: &str, size: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::Paragraph as _;
    iced::advanced::graphics::text::Paragraph::with_text(iced::advanced::Text {
        content: label,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    })
    .min_width()
}

// Keep every hover label readable and visually consistent. Menus have their
// own overlays and do not use this wrapper.
pub(super) fn hover_hint<'a>(
    content: impl Into<Element<'a, Message>>,
    label: impl Into<std::borrow::Cow<'a, str>>,
    position: tooltip::Position,
) -> tooltip::Tooltip<'a, Message> {
    let label = label.into();
    // Key symbols, as in "Redo · ⇧⌘Z", use the shortcut font.
    let label: Element<'a, Message> = if label.contains(super::shortcuts::symbol) {
        rich_text(super::shortcuts::spans(&label)).size(12).into()
    } else {
        // File paths in hints can hold words wider than the tooltip.
        text(label)
            .size(12)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
    };
    hint_tooltip(content, label, position)
}

/// A hover hint whose first line ends with a shortcut, drawn in the
/// shortcut font, so a long hint cannot wrap the shortcut away from its name.
pub(super) fn hover_keys<'a>(
    content: impl Into<Element<'a, Message>>,
    hint: &str,
    keys: Option<String>,
    position: tooltip::Position,
) -> tooltip::Tooltip<'a, Message> {
    let (title, detail) = hint.split_once('\n').unwrap_or((hint, ""));
    hint_tooltip(content, keyed_text(title, keys, detail), position)
}

/// `title · keys` with the shortcut in the shortcut font, then `detail` on
/// the next line if it is not empty.
pub(super) fn keyed_text<'a>(
    title: &str,
    keys: Option<String>,
    detail: &str,
) -> Element<'a, Message> {
    let mut spans: Vec<text::Span<'a>> = vec![span(title.to_owned())];
    if let Some(keys) = keys {
        spans.push(span(" · "));
        spans.extend(super::shortcuts::spans(&keys));
    }
    if !detail.is_empty() {
        spans.push(span(format!("\n{detail}")));
    }
    rich_text(spans).size(12).into()
}

fn hint_tooltip<'a>(
    content: impl Into<Element<'a, Message>>,
    label: impl Into<Element<'a, Message>>,
    position: tooltip::Position,
) -> tooltip::Tooltip<'a, Message> {
    tooltip(
        content,
        container(label).max_width(300).padding([7, 10]).style(tip),
        position,
    )
    .padding(0)
    .gap(7)
    .delay(std::time::Duration::from_millis(500))
    .snap_within_viewport(true)
}

/// A named numeric input with its unit inside the right edge of the field.
pub(super) fn accessible_unit_field<'a>(
    input: reshiki::accessibility::TextInput<'a, Message>,
    unit: &'a str,
) -> Element<'a, Message> {
    iced::widget::stack![
        input
            .size(12)
            .padding(iced::Padding {
                top: 5.,
                right: 18.,
                bottom: 5.,
                left: 5.,
            })
            .width(Length::Fill),
        // The degree sign is too small to see at the other units' size.
        container(
            text(unit)
                .size(if unit == "°" { 16 } else { 11 })
                .style(muted_text)
        )
        .padding([0, 4])
        .align_right(Length::Fill)
        .center_y(Length::Fill),
    ]
    .width(Length::Fill)
    .into()
}

/// The context row and Properties share values/actions, but each visible
/// instance needs its own native identity and keyboard focus target.
pub(super) fn tool_choice<'a, T: ToString + PartialEq + Clone + 'a>(
    scope: &'static str,
    key: &'static str,
    name: &'static str,
    options: Vec<T>,
    selected: Option<T>,
    on_select: impl Fn(T) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let value = selected
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    reshiki::accessibility::select(
        format!("{scope}-{key}"),
        name,
        options.clone(),
        value,
        on_select,
        crate::appearance::close_on_escape(
            crate::appearance::pick_list(options, selected, on_select)
                .text_size(12)
                .padding(5),
        ),
    )
    .into()
}

fn tool_input<'a>(
    scope: &'static str,
    key: &'static str,
    name: &'static str,
    placeholder: &str,
    value: &str,
) -> reshiki::accessibility::TextInput<'a, Message> {
    reshiki::accessibility::text_input(format!("{scope}-{key}"), name, placeholder, value)
        .style(crate::appearance::input_style)
}

fn tool_toggle<'a>(
    scope: &'static str,
    key: &'static str,
    name: &'static str,
    checked: bool,
    message: Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    reshiki::accessibility::button(format!("{scope}-{key}"), name, content)
        .checked(checked)
        .on_press(message)
        .padding(0)
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.palette().text,
            ..Default::default()
        })
        .into()
}

/// A panel action: a full-width secondary button, so it reads as a control
/// rather than a label. Two side by side share the row.
pub(super) fn panel_action(label: &str, message: Message) -> button::Button<'_, Message> {
    button(text(label).size(12).width(Length::Fill).center())
        .padding([6, 8])
        .width(Length::Fill)
        .on_press(message)
        .style(crate::appearance::secondary)
}

pub(super) fn accessible_panel_action<'a>(
    id: &'static str,
    name: &'static str,
    label: &'a str,
) -> reshiki::accessibility::Button<'a, Message> {
    reshiki::accessibility::button(id, name, text(label).size(12).width(Length::Fill).center())
        .padding([6, 8])
        .width(Length::Fill)
        .style(crate::appearance::secondary)
}

pub(super) fn command(label: &str, message: Message) -> button::Button<'_, Message> {
    button(text(label).size(12))
        .padding([7, 9])
        .on_press(message)
        .style(crate::appearance::secondary)
}
/// A `command` with an accessibility id and name, for controls that
/// assistive technology and tests activate by id. The caller sets its action.
pub(super) fn accessible_command<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    label: impl text::IntoFragment<'a>,
) -> reshiki::accessibility::Button<'a, Message> {
    reshiki::accessibility::button(id, name, text(label).size(12))
        .padding([7, 9])
        .style(crate::appearance::secondary)
}
pub(super) fn inspector_tabs<'a, M: Clone + 'static>(
    tabs: impl IntoIterator<Item = (String, &'static str, bool, M)>,
) -> container::Container<'a, M> {
    container(row(tabs.into_iter().map(
        |(id, label, selected, action)| {
            reshiki::accessibility::button(
                id,
                format!("{label} tab"),
                text(label).size(12).width(Length::Fill).center(),
            )
            .checked(selected)
            .width(Length::FillPortion(segment_portion(label)))
            .padding([4, 0])
            .style(segment(selected))
            .on_press(action)
            .into()
        },
    )))
    .padding(TRACK_INSET)
    .width(Length::Fill)
    .style(segment_track)
}

/// A fold's heading, with the state marker aligned to the panel's right edge.
pub(super) fn disclosure_heading<'a, M: Clone + 'static>(
    title: impl text::IntoFragment<'a>,
    expanded: bool,
) -> iced::widget::Row<'a, M> {
    row![
        text(title).size(13).width(Length::Fill),
        text(if expanded { "−" } else { "+" })
            .size(16)
            .style(muted_text),
    ]
    .align_y(Alignment::Center)
}

pub(super) fn disclosure_control<'a, M: Clone + 'static>(
    id: impl Into<String>,
    name: impl Into<String>,
    heading: impl Into<Element<'a, M>>,
    expanded: bool,
) -> reshiki::accessibility::Button<'a, M> {
    reshiki::accessibility::button(id, name, heading)
        .expanded(expanded)
        .padding([6, 8])
        .width(Length::Fill)
        .style(control(false))
}

pub(super) fn disclosure<'a, M: Clone + 'static>(
    id: impl Into<String>,
    title: impl Into<std::borrow::Cow<'a, str>>,
    expanded: bool,
) -> reshiki::accessibility::Button<'a, M> {
    let title = title.into();
    disclosure_control(
        id,
        title.to_string(),
        disclosure_heading(title, expanded),
        expanded,
    )
}

/// A checkbox that publishes its id, name and checked state; `message` is
/// the toggle, or `None` while it is unavailable.
pub(super) fn accessible_checkbox<'a>(
    id: impl Into<String>,
    label: &'static str,
    checked: bool,
    message: Option<Message>,
) -> reshiki::accessibility::Button<'a, Message> {
    named_checkbox(id, label, label, checked, message)
}

/// A repeated field can announce the step or molecule its checkbox edits.
pub(super) fn named_checkbox<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    label: &'static str,
    checked: bool,
    message: Option<Message>,
) -> reshiki::accessibility::Button<'a, Message> {
    let toggle = message.clone();
    reshiki::accessibility::button(
        id,
        name,
        checkbox(checked)
            .label(label)
            .on_toggle_maybe(toggle.map(|message| move |_| message.clone()))
            .size(14)
            .text_size(12),
    )
    .checked(checked)
    .on_press_maybe(message)
    .padding(0)
    .style(|theme: &Theme, _| button::Style {
        text_color: theme.palette().text,
        ..Default::default()
    })
}
/// `title · keys` with the shortcut of `message`, for plain-text hints.
pub(super) fn keyed(title: &str, message: &Message) -> String {
    match super::shortcuts::label(message) {
        Some(keys) => format!("{title} · {keys}"),
        None => title.to_owned(),
    }
}
/// A `command` labeled `label · keys` with the command's shortcut, in the
/// notation of the menus.
pub(super) fn keyed_command<'a>(label: &str, message: Message) -> button::Button<'a, Message> {
    button(keyed_text(label, super::shortcuts::label(&message), ""))
        .padding([7, 9])
        .on_press(message)
        .style(crate::appearance::secondary)
}
pub(super) fn icon_button(
    icon: Icon,
    hint: impl Into<std::borrow::Cow<'static, str>>,
    message: Option<Message>,
    active: bool,
) -> Element<'static, Message> {
    icon_button_at(icon, hint, message, active, tooltip::Position::Bottom, 36.)
}
/// An `icon_button` for the status bar: as high as its row, the hint above.
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
pub(super) fn status_icon_button(
    icon: Icon,
    hint: impl Into<std::borrow::Cow<'static, str>>,
    message: Option<Message>,
    active: bool,
) -> Element<'static, Message> {
    icon_button_at(icon, hint, message, active, tooltip::Position::Top, 32.)
}
fn icon_button_at(
    icon: Icon,
    hint: impl Into<std::borrow::Cow<'static, str>>,
    message: Option<Message>,
    active: bool,
    position: tooltip::Position,
    size: f32,
) -> Element<'static, Message> {
    let hint = hint.into();
    let id = match icon {
        Icon::New => "header-new",
        Icon::Open => "header-open",
        Icon::Save => "header-save",
        Icon::SaveAs => "header-save-as",
        Icon::Assistant(_) => "header-assistant",
        Icon::Check => "header-check",
        Icon::Cleanup => "header-cleanup",
        Icon::Undo => "header-undo",
        Icon::Redo => "header-redo",
        Icon::Import => "header-import",
        Icon::Export => "header-export",
        Icon::Inspector => "header-inspector",
        Icon::Cloud => "status-github",
        Icon::Keyboard => "help-open",
        Icon::Settings => "header-settings",
        _ => "header-other",
    };
    hover_hint(
        reshiki::accessibility::button(
            id,
            hint.to_string(),
            iced::widget::canvas(Glyph(icon, message.is_some()))
                .width(24)
                .height(24),
        )
        .width(size)
        .height(size)
        .padding((size - 24.) / 2.)
        .style(control(active))
        .on_press_maybe(message),
        hint,
        position,
    )
    .into()
}
/// A small heading. Callers write it in sentence case; it is drawn in capitals.
pub(super) fn section<'a>(label: &str) -> iced::widget::Text<'a> {
    text(label.to_uppercase()).size(10).style(muted_text)
}
/// The marker of a Check drawing finding, in the color of its count badge.
fn finding_dot<'a>() -> Element<'a, Message> {
    container(Space::new().width(6).height(6))
        .style(|theme: &Theme| container::Style {
            background: Some(
                crate::appearance::themed(theme, Color::from_rgb8(168, 52, 47)).into(),
            ),
            border: Border {
                radius: 3.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}
fn ink() -> Color {
    Color::from_rgb8(37, 43, 51)
}
pub(super) fn muted_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(crate::appearance::muted(theme)),
    }
}

/// Explicitly styled counts and details inside a segment keep their contrast on every state.
#[cfg(any(not(any(target_arch = "wasm32", feature = "desktop-lite")), test))]
pub(super) fn segment_detail(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(crate::appearance::panel_colors(theme).segment_muted_text),
    }
}

pub(super) fn error_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(crate::appearance::readable(
            crate::appearance::themed(theme, Color::from_rgb8(168, 52, 47)),
            &[theme.palette().background],
            reshiki::color_contrast::TEXT_TARGET,
        )),
    }
}

pub(super) fn muted() -> Color {
    Color::from_rgb8(107, 116, 127)
}
/// The dropdown arrow used by pick lists, for buttons that open menus.
pub(super) fn caret(size: f32) -> iced::widget::Text<'static> {
    use iced::advanced::text::Renderer as _;
    text(iced::Renderer::ARROW_DOWN_ICON.to_string())
        .font(iced::Renderer::ICON_FONT)
        .size(size)
        .shaping(text::Shaping::Basic)
}
pub(super) fn divider() -> Element<'static, Message> {
    container(
        container(Space::new().width(1).height(20)).style(|theme| container::Style {
            background: Some(crate::appearance::panel_colors(theme).border.into()),
            ..Default::default()
        }),
    )
    .padding([0, 5])
    .into()
}
pub(super) fn horizontal_line() -> Element<'static, Message> {
    container(hairline()).padding([7, 0]).into()
}
/// A 1 px rule across the panel in its border color.
pub(super) fn hairline() -> Element<'static, Message> {
    container(Space::new().height(1).width(Length::Fill))
        .style(|theme| container::Style {
            background: Some(crate::appearance::panel_colors(theme).border.into()),
            ..Default::default()
        })
        .into()
}
/// Theme colors belong on the tile; symbols retain strong interface contrast.
/// Use the interface's palette lightness when canvas and chrome modes differ.
pub(super) fn element_control<'a>(
    active: bool,
    doc: &'a reshiki::document::Document,
    symbol: &'a str,
) -> impl Fn(&Theme, button::Status) -> button::Style + 'a {
    element_swatch_control(active, move |mode| {
        reshiki::canvas_theme::element_swatch(doc, symbol, mode)
    })
}

pub(super) fn element_swatch_control(
    active: bool,
    swatch: impl Fn(reshiki::canvas_theme::CanvasTheme) -> Option<[u8; 3]>,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        use reshiki::canvas_theme::CanvasTheme;
        let mut style = control(active)(theme, status);
        if active {
            style.border.width = 2.;
        }
        let mode = if crate::appearance::is_dark(theme) {
            CanvasTheme::Dark
        } else {
            CanvasTheme::Light
        };
        if let Some(rgb) = swatch(mode).filter(|_| status != button::Status::Disabled) {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = crate::appearance::from_rgb(reshiki::color_contrast::tile(
                rgb,
                mode.is_dark(),
                active,
                hovered,
            ));
            style.background = Some(background.into());
            if active {
                style.border.color = crate::appearance::focus_border(theme, background);
            }
            style.text_color = theme.palette().text;
        }
        style
    }
}

pub(super) fn control(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = crate::appearance::panel_colors(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = status == button::Status::Disabled;
        let active = active && !disabled;
        button::Style {
            background: if active {
                Some(colors.selection.into())
            } else if hovered {
                Some(colors.hover.into())
            } else {
                None
            },
            text_color: if disabled {
                colors.disabled
            } else if active {
                colors.selection_text
            } else {
                theme.palette().text
            },
            border: Border {
                color: if active {
                    crate::appearance::focus_border(theme, colors.selection)
                } else {
                    Color::TRANSPARENT
                },
                width: 1.,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

/// The track behind a group of tab segments.
pub(in crate::app) fn segment_track(theme: &Theme) -> container::Style {
    let colors = crate::appearance::panel_colors(theme);
    container::Style {
        background: Some(colors.raised.into()),
        border: Border {
            color: colors.border,
            width: 1.,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

/// A tab segment: the selected one has its own surface inside the track.
pub(in crate::app) fn segment(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = crate::appearance::panel_colors(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if selected {
            Some(colors.selected_segment)
        } else {
            hovered.then_some(colors.hover)
        };
        button::Style {
            background: background.map(Into::into),
            // An unchosen disabled option fades below the muted enabled ones.
            text_color: if status == button::Status::Disabled {
                background.map_or(colors.disabled.scale_alpha(0.55), |surface| {
                    crate::appearance::readable(colors.disabled, &[surface], 3.)
                })
            } else if selected {
                theme.palette().text
            } else if hovered {
                colors.segment_muted_text
            } else {
                crate::appearance::muted(theme)
            },
            border: Border {
                color: match (selected, crate::appearance::is_dark(theme)) {
                    (true, true) => colors.border,
                    (true, false) => colors.control_border,
                    (false, _) => Color::TRANSPARENT,
                },
                width: 1.,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}
/// The panel color fading in toward the bottom of the scrolled tools.
fn palette_fade(theme: &Theme) -> container::Style {
    let Some(iced::Background::Color(color)) = panel(theme).background else {
        return container::Style::default();
    };
    container::Style {
        background: Some(
            iced::gradient::Linear::new(0.)
                .add_stop(0., color)
                .add_stop(1., Color { a: 0., ..color })
                .into(),
        ),
        ..Default::default()
    }
}
pub(super) fn panel(theme: &Theme) -> container::Style {
    let colors = crate::appearance::panel_colors(theme);
    container::Style {
        background: Some(colors.panel.into()),
        text_color: Some(theme.palette().text),
        border: Border {
            color: colors.border,
            width: 1.,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn tip(theme: &Theme) -> container::Style {
    let colors = crate::appearance::panel_colors(theme);
    container::Style {
        background: Some(colors.tooltip.into()),
        text_color: Some(colors.tooltip_text),
        border: Border {
            radius: 5.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}
/// The context row's tool name and the short form a short row uses.
pub(super) fn tool_name(tool: Tool) -> (Cow<'static, str>, Cow<'static, str>) {
    let name = match tool {
        Tool::Select => return ("Select / move".into(), "Select".into()),
        Tool::Lasso => return ("Lasso select".into(), "Lasso".into()),
        Tool::Chain(reshiki::chains::ChainMode::Straight) => {
            return ("Straight chain".into(), "Chain".into());
        }
        // "Max atoms" beside it still marks the snaking mode.
        Tool::Chain(_) => return ("Snaking chain".into(), "Chain".into()),
        Tool::Tilt => "3D tilt",
        Tool::MsScissors => "MS Scissors",
        Tool::StretchBond { .. } => "Stretch bond",
        Tool::Atom => "Atom label",
        // The bond pick list beside it names the preset.
        Tool::Bond(_) | Tool::StyledBond(_) | Tool::Wedge | Tool::Hash | Tool::Wavy => "Bond",
        Tool::Ring | Tool::RingPreset(_) => "Ring",
        Tool::Template => "Template",
        Tool::Equipment => "Equipment",
        Tool::Icons => "Icons",
        Tool::Arrow => "Reaction arrow",
        Tool::Text => "Text label",
        Tool::Erase => "Eraser",
        Tool::Graphic(kind) => {
            let name = kind.to_string();
            return (name.clone().into(), name.into());
        }
        Tool::EditPoints => "Edit points",
    };
    (name.into(), name.into())
}

#[cfg(test)]
mod drawing_mode_tests;
#[cfg(test)]
mod inspector_motion_qa;
#[cfg(test)]
mod inspector_motion_tests;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod side_panel_tests;

#[cfg(test)]
#[test]
fn wave_one_selection_names_the_graphic_kind() {
    let (mut app, _) = App::new();
    let id = app.tab.doc.next_id();
    app.tab
        .doc
        .graphics
        .push(reshiki::graphics::Graphic::dragged(
            id,
            reshiki::graphics::GraphicKind::Rectangle,
            reshiki::document::Point::default(),
            reshiki::document::Point::new(40., 20.),
            Default::default(),
            Default::default(),
            false,
        ));
    app.tab.selected = vec![id];
    assert_eq!(app.selection_summary(), "Rectangle");
    assert_eq!(
        tool_name(Tool::Graphic(reshiki::graphics::GraphicKind::Table)).0,
        "Table"
    );
}

#[cfg(test)]
#[test]
fn panel_styles_follow_surface_contrast_in_both_modes() {
    use crate::app::tabs::tab_style;
    use crate::appearance::{Mode, rgb};
    use reshiki::color_contrast::{contrast, luminance};
    let (mut app, _) = App::new();
    for mode in [Mode::Light, Mode::Dark] {
        app.appearance.mode = mode;
        let theme = app.theme();
        let shell = theme.palette().background;
        let Some(iced::Background::Color(panel)) = panel(&theme).background else {
            panic!("the panel must have an opaque surface");
        };
        let Some(iced::Background::Color(track)) = segment_track(&theme).background else {
            panic!("the segment track must have an opaque surface");
        };
        let disabled = control(false)(&theme, button::Status::Disabled).text_color;
        let unselected = segment(false)(&theme, button::Status::Active).text_color;
        for surface in [shell, panel, track] {
            assert_eq!(disabled.a, 1.);
            assert!(
                contrast(rgb(disabled), rgb(surface)) >= 3.,
                "{mode}: disabled controls on {surface:?}"
            );
            assert!(contrast(rgb(theme.palette().text), rgb(surface)) >= 4.5);
        }
        let selected = segment(true)(&theme, button::Status::Active);
        let Some(iced::Background::Color(selected_surface)) = selected.background else {
            panic!("a selected segment must have an opaque surface");
        };
        let hovered = segment(false)(&theme, button::Status::Hovered);
        let Some(iced::Background::Color(hover_surface)) = hovered.background else {
            panic!("a hovered segment must have an opaque surface");
        };
        for other in [track, hover_surface] {
            assert!(
                luminance(rgb(selected_surface)) > luminance(rgb(other)),
                "{mode}: selected segment must be lighter than {other:?}",
            );
        }
        let active_document = tab_style(true)(&theme, button::Status::Active);
        let Some(iced::Background::Color(active_tab)) = active_document.background else {
            panic!("the active document tab must have an opaque surface");
        };
        let hovered_document = tab_style(false)(&theme, button::Status::Hovered);
        let Some(iced::Background::Color(hovered_tab)) = hovered_document.background else {
            panic!("the hovered document tab must have an opaque surface");
        };
        for other in [panel, hovered_tab] {
            assert!(
                luminance(rgb(active_tab)) > luminance(rgb(other)),
                "{mode}: active document tab must be lighter than {other:?}",
            );
        }
        let detail = segment_detail(&theme).color.unwrap();
        assert_eq!(detail.a, 1.);
        for surface in [selected_surface, hover_surface, panel, track] {
            let ratio = contrast(rgb(detail), rgb(surface));
            assert!(
                ratio >= 4.5,
                "{mode}: segment detail text on {surface:?} has {ratio:.2}:1 contrast",
            );
        }
        assert!(contrast(rgb(hovered.text_color), rgb(hover_surface)) >= 4.5);
        assert!(contrast(rgb(hovered_document.text_color), rgb(hovered_tab)) >= 4.5);
        if mode == Mode::Dark {
            for (surface, minimum) in [(track, 1.3), (hover_surface, 1.2)] {
                assert!(contrast(rgb(selected_surface), rgb(surface)) >= minimum);
            }
            for (surface, minimum) in [(panel, 1.3), (hovered_tab, 1.2)] {
                assert!(contrast(rgb(active_tab), rgb(surface)) >= minimum);
            }
        } else {
            for surface in [selected_surface, track, hover_surface] {
                assert!(contrast(rgb(selected.border.color), rgb(surface)) >= 3.);
            }
        }
        let disabled_selected = segment(true)(&theme, button::Status::Disabled);
        assert!(contrast(rgb(disabled_selected.text_color), rgb(selected_surface)) >= 3.);
        let secondary = crate::appearance::secondary(&theme, button::Status::Active);
        let primary = crate::appearance::primary(&theme, button::Status::Active);
        let destructive = |status| crate::appearance::destructive(&theme, status);
        for style in [
            selected,
            active_document,
            secondary,
            primary,
            destructive(button::Status::Active),
            destructive(button::Status::Hovered),
        ] {
            let Some(iced::Background::Color(background)) = style.background else {
                panic!("the button must have an opaque surface");
            };
            assert!(
                contrast(rgb(style.text_color), rgb(background)) >= 4.5,
                "{mode}: button label on {background:?}"
            );
        }
        assert!(contrast(rgb(unselected), rgb(track)) >= 4.5);
    }
}

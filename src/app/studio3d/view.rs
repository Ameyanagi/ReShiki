//! Native ReShiki-styled 3D Studio workspace (`view(&Studio) -> Element<Action>`).
//! Built exclusively on ReShiki's own design primitives (`appearance::primary`,
//! `appearance::secondary`, `appearance::outline`, `workspace::control`,
//! `workspace::segment_track`, `workspace::segment`) — calm, zero box-soup,
//! completely decoupled from `App`.
mod build;
mod cache;
mod cell;
mod compute;
#[cfg(test)]
mod hud_tests;
mod input;

use super::icons::{StudioGlyph, StudioIcon};
use super::structure::{PERIODIC_PICKER_ROWS, Preset, SmartSelectKind};
use super::viewport::{RenderStyle, Tool, Viewport, ViewportEvent};
use super::{Action, INSPECTOR_SCROLL_ID, InspectorPage, Studio, ViewDirection};
use crate::app::mlip::State as MlipState;
use crate::app::workspace::{
    SEGMENT_MARGIN, control, disclosure, error_text, inspector_tabs, muted_text, panel, segment,
    segment_track,
};
use crate::appearance::secondary;
use build::build_page;
pub(super) use cache::ViewCache;
use cell::cell_page;
use compute::compute_page;
use iced::widget::{
    Space, button, canvas, column, container, mouse_area, responsive, row, scrollable, sensor,
    stack, text, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};
use input::input_page;
use reshiki::accessibility::{self, button as action_button};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d::Look;

/// Matches ReShiki's calm 2D left-rail 3-column element grid.
const RAIL_ATOM_ROWS: [[&str; 3]; 3] = [["H", "C", "N"], ["O", "S", "P"], ["F", "Cl", "Br"]];

pub(super) fn view<'a>(
    studio: &'a Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
    inspector_width: f32,
    source: Option<String>,
    mlip: &'a MlipState,
) -> Element<'a, Action> {
    let ctx_bar = context_bar(studio, source);
    let left_rail = tool_rail(studio);
    let center = viewport_area(studio, canvas_theme, color_theme);
    let status = status_bar(studio, canvas_theme, color_theme);

    let mut body = row![left_rail, center]
        .height(Length::Fill)
        .width(Length::Fill);
    if inspector_width > 0. {
        body = body.push(inspector_panel(studio, mlip, inspector_width));
    }

    column![ctx_bar, body, status]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Calm single-row context bar matching ReShiki's 2D context bar:
/// borderless ghost actions separated by vertical hairlines, and at most one primary CTA.
fn context_bar(studio: &Studio, source: Option<String>) -> Element<'_, Action> {
    let is_periodic = studio.structure.cell.is_some();
    let mode_track = segmented_pair(
        ("Molecule", !is_periodic, Action::SetPeriodic(false)),
        ("Periodic", is_periodic, Action::SetPeriodic(true)),
        156.0,
    );

    let preset_picker = starter_picker("studio3d-starter", studio.active_preset);

    let energy_badge: Element<'_, Action> = if studio.live_md().is_none()
        && let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
        && (studio.previewing()
            || res.applied_frame == Some(res.active_frame)
            || res.frames.len() == 1)
        && frame.delta_e_ev.is_some()
    {
        let engine_short = if res.is_local_preview() {
            "Local Preview"
        } else if res.executed_backend.starts_with("Imported trajectory") {
            "Trajectory"
        } else {
            res.executed_backend
                .split(" · ")
                .next()
                .unwrap_or(&res.executed_backend)
        };
        let energy = frame.energy_change_label(2);
        let label = match res.frame_criterion(frame) {
            Some(fm) if res.uses_projected_force() => {
                format!("{engine_short}: ΔE {energy} · |Fα| {fm:.3} eV/Å")
            }
            Some(fm) => format!("{engine_short}: ΔE {energy} · {fm:.3} eV/Å"),
            None => format!("{engine_short}: ΔE {energy}"),
        };
        let badge_style = if res.converged && !res.non_stationary_frequencies() {
            neutral_pill_surface
        } else {
            amber_pill_surface
        };
        container(text(label).size(11).wrapping(text::Wrapping::None))
            .padding([4, 9])
            .style(badge_style)
            .into()
    } else {
        Space::new().width(0).into()
    };

    let has_atoms = !studio.structure.atoms.is_empty();
    let send_btn = if let Some(source) = source {
        let mut short: String = source.chars().take(15).collect();
        if short.len() < source.len() {
            short.push('…');
        }
        studio_hint(
            action_button(
                "studio3d-send",
                format!("Update 2D model in {source}"),
                text(format!("Update 2D model · {short}"))
                    .size(12)
                    .wrapping(text::Wrapping::None),
            )
            .padding([6, 10])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::SendTo2d)),
            format!("Update 2D model in {source}"),
            tooltip::Position::Bottom,
        )
    } else {
        action_button(
            "studio3d-send",
            "Send to 2D",
            text("Send to 2D").size(12).wrapping(text::Wrapping::None),
        )
        .padding([6, 10])
        .style(control(false))
        .on_press_maybe(has_atoms.then_some(Action::SendTo2d))
        .into()
    };

    let export_btn: Element<'_, Action> = action_button(
        "studio3d-export-input",
        "Export input",
        text("Export input…")
            .size(12)
            .wrapping(text::Wrapping::None),
    )
    .padding([6, 10])
    .checked(studio.page == InspectorPage::Input)
    .style(control(studio.page == InspectorPage::Input))
    .on_press(Action::SelectPage(InspectorPage::Input))
    .into();

    let bar = row![
        mode_track,
        v_divider(),
        preset_picker,
        action_button(
            "studio3d-import",
            "Import structure",
            text("Import…").size(12).wrapping(text::Wrapping::None)
        )
        .padding([6, 10])
        .style(control(false))
        .on_press(Action::ImportFile),
        Space::new().width(Length::Fill),
        energy_badge,
        send_btn,
        export_btn,
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .padding([6, 14])
        .style(panel)
        .into()
}

fn starter_picker(id: &'static str, preset: Option<Preset>) -> Element<'static, Action> {
    accessibility::select(
        id,
        "Starter structure",
        Preset::ALL.to_vec(),
        preset.map_or("", Preset::label),
        Action::LoadPreset,
        crate::appearance::pick_list(Preset::ALL.as_slice(), preset, Action::LoadPreset)
            .placeholder("Starter structure…")
            .width(196)
            .text_size(12),
    )
    .into()
}

/// Left tool rail matching ReShiki's authentic 2D rail:
/// monochrome vector glyphs + calm 3-column borderless ATOMS grid.
fn tool_rail(studio: &Studio) -> Element<'_, Action> {
    let mut rail = column![].spacing(4).align_x(Alignment::Center);
    for tool in Tool::ALL {
        let active = studio.tool == tool;
        let glyph = canvas(StudioGlyph {
            icon: tool.icon(),
            active,
        })
        .width(20)
        .height(20);
        let btn = action_button(format!("studio3d-tool-{tool:?}"), tool.label(), glyph)
            .checked(active)
            .width(38)
            .height(34)
            .padding([7, 9])
            .style(control(active))
            .on_press(Action::SetTool(tool));
        rail = rail.push(studio_hint(
            btn,
            format!("{} · {}", tool.label(), tool.hint()),
            tooltip::Position::Right,
        ));
    }

    rail = rail.push(h_divider(44.0));
    rail = rail.push(text("ATOMS").size(9.5).style(muted_text));

    // 3-column borderless element grid matching ReShiki's 2D rail.
    for row_syms in RAIL_ATOM_ROWS {
        let mut r = row![].spacing(1);
        for sym in row_syms {
            let active = studio.tool == Tool::Atom && studio.active_element == sym;
            r = r.push(
                action_button(
                    format!("studio3d-element-{sym}"),
                    format!("Place {sym}"),
                    text(sym).size(11.5).center(),
                )
                .checked(active)
                .width(20)
                .height(24)
                .padding([3, 0])
                .style(control(active))
                .on_press(Action::SetActiveElement(sym.to_owned())),
            );
        }
        rail = rail.push(r);
    }

    // Active custom element indicator when outside the 3×3 organic grid (e.g. Cs, Pb, I, Pt)
    let in_grid = RAIL_ATOM_ROWS
        .iter()
        .flatten()
        .any(|&s| s == studio.active_element);
    if !in_grid {
        rail = rail.push(
            action_button(
                "studio3d-element-custom",
                format!("Place {}", studio.active_element),
                text(&studio.active_element).size(11.5).center(),
            )
            .checked(studio.tool == Tool::Atom)
            .width(52)
            .height(24)
            .padding([3, 0])
            .style(control(studio.tool == Tool::Atom))
            .on_press(Action::SetTool(Tool::Atom)),
        );
    }

    // Centered Periodic Table button inside the 68px rail.
    let pt_btn = action_button(
        "studio3d-table",
        "Periodic table",
        column![
            canvas(StudioGlyph {
                icon: StudioIcon::PeriodicTable,
                active: studio.periodic_picker_open,
            })
            .width(16)
            .height(16),
            text("Table").size(9.5).style(muted_text),
        ]
        .spacing(2)
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(56)
    .expanded(studio.periodic_picker_open)
    .height(38)
    .padding([4, 2])
    .style(control(studio.periodic_picker_open))
    .on_press(Action::TogglePeriodicPicker);
    rail = rail.push(studio_hint(
        pt_btn,
        "Periodic table element picker (Cs, Pb, I, Pt, Ti, Fe…)",
        tooltip::Position::Right,
    ));

    let help_btn = action_button(
        "studio3d-help",
        "Studio help",
        column![
            canvas(StudioGlyph {
                icon: StudioIcon::Help,
                active: false,
            })
            .width(16)
            .height(16),
            text("Help").size(9.5).style(muted_text),
        ]
        .spacing(2)
        .align_x(Alignment::Center)
        .width(Length::Fill),
    )
    .width(56)
    .padding([5, 2])
    .style(control(false))
    .on_press(Action::OpenHelp);

    let rail_col = column![
        scrollable(rail.width(Length::Fill))
            .style(slim_scrollbar)
            .height(Length::Fill),
        help_btn,
    ]
    .spacing(6)
    .align_x(Alignment::Center)
    .width(Length::Fill)
    .height(Length::Fill);

    container(rail_col)
        .width(68)
        .height(Length::Fill)
        .padding([10, 4])
        .style(panel)
        .into()
}

pub(super) fn viewport(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Viewport<'_> {
    let result = studio.compute_result.as_ref().filter(|_| {
        studio.page == InspectorPage::Compute && !studio.show_working && studio.live_md().is_none()
    });
    let mode = studio.mode_displacement();
    let force_vectors = result
        .filter(|_| studio.compute.show_force_vectors)
        .and_then(|result| result.current_frame())
        .map(|frame| frame.forces.as_slice());
    let preview_frame_id = result
        .filter(|_| studio.previewing())
        .map(|r| r.active_frame)
        .or_else(|| studio.live_md().map(|md| md.step));
    let analysis = studio.analysis();
    let dragging = studio.dragging_snapshot.is_some();
    let miller_preview = (studio.page == InspectorPage::Cell
        && studio.show_miller_preview
        && studio.structure.cell.is_some()
        && !analysis.is_slab)
        .then(|| studio.miller_indices())
        .flatten();
    let adsorbate_preview = (!dragging && studio.page == InspectorPage::Cell && analysis.is_slab)
        .then(|| studio.adsorbate_preview())
        .flatten();
    let adsorption_sites = if !dragging
        && studio.show_adsorption_sites
        && analysis.is_slab
        && preview_frame_id.is_none()
    {
        studio.adsorption_markers().unwrap_or_default()
    } else {
        Default::default()
    };
    let structure = studio.equilibrium_structure();
    let polyhedra = if dragging || studio.live_md().is_some() || !studio.show_polyhedra {
        Default::default()
    } else {
        analysis.polyhedra.clone()
    };
    Viewport {
        structure,
        measurement_structure: if studio.selection.len() >= 2 {
            studio.displayed_structure()
        } else {
            structure
        },
        state_id: studio.state_id,
        image_owner: studio.image_owner,
        compute_result_rev: studio.compute_result_rev,
        preview_frame_id,
        live_md: studio.live_md().is_some(),
        animating: studio.page == InspectorPage::Compute && studio.mode_animating,
        mode_displacement: mode,
        camera: studio.camera,
        interaction_frame: studio
            .interaction_frame
            .filter(|_| preview_frame_id.is_none() && mode.is_none() && !studio.mode_animating),
        selection: &studio.selection,
        hover: studio.hover,
        bond_anchor: studio.bond_anchor,
        tool: studio.tool,
        active_element: &studio.active_element,
        active_geometry: studio.active_geometry,
        active_fragment: studio.active_fragment,
        render_style: studio.render_style,
        look: studio.look,
        label_mode: studio.label_mode,
        repeat: studio.repeat,
        copy_opacity: studio.copy_opacity,
        show_cell: studio.show_cell,
        show_hydrogens: studio.show_hydrogens,
        polyhedra,
        clashes: if dragging || studio.live_md().is_some() {
            Default::default()
        } else {
            analysis.clashes.clone()
        },
        adsorption_sites,
        miller_preview,
        adsorbate_preview,
        suppress_placement_ghost: studio.context_menu.is_some()
            || studio.page != InspectorPage::Build,
        force_vectors,
        canvas_theme,
        color_theme,
    }
}

fn viewport_area(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    let vp: Element<'_, Action> = Element::from(
        canvas(viewport(studio, canvas_theme, color_theme))
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .map(Action::Viewport);

    let tracked_vp = sensor(vp)
        .key(studio.image_owner)
        .on_show(Action::ViewportSize)
        .on_resize(Action::ViewportSize);

    // Lay out against the canvas's actual allocation, even before a resize notification.
    let overlay = responsive(move |size| viewport_hud(studio, size.width));
    let mut layers = stack![tracked_vp, overlay]
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(menu) = studio.context_menu {
        layers = layers.push(context_menu_overlay(studio, menu));
    }

    let frame_bar: Element<'_, Action> = if let Some(md) = studio.live_md() {
        let label = format!(
            "Live MD · {:.3} ps · {:.1} K",
            md.time_fs / 1000.,
            md.temperature_k
        );
        container(accessibility::status(
            "studio3d-md-preview",
            label.clone(),
            text(label).size(12).font(semibold()),
        ))
        .padding([7, 12])
        .width(Length::Fill)
        .style(panel)
        .into()
    } else if studio.page == InspectorPage::Compute
        && let Some(result) = &studio.compute_result
        && (result.frames.len() > 1 || studio.mode_preview())
    {
        let label = if studio.mode_preview() {
            format!("Vibration preview · Mode {}", studio.active_mode + 1)
        } else if studio.show_working {
            "Working structure".to_string()
        } else {
            result.frame_label()
        };
        let mut bar = row![accessibility::status(
            "studio3d-frame-status",
            label.clone(),
            text(label).size(12).font(semibold())
        ),]
        .align_y(Alignment::Center)
        .spacing(8);
        if studio.previewing() {
            bar = bar.push(accessibility::static_text(
                "studio3d-working-target",
                "Save and Send to 2D use the working structure.",
                text("Save and Send to 2D use the working structure.")
                    .size(11)
                    .style(muted_text),
            ));
            if !studio.mode_preview() {
                bar = bar.push(
                    action_button(
                        "studio3d-frame-apply",
                        "Apply this frame",
                        text("Apply this frame").size(11.5),
                    )
                    .padding([5, 8])
                    .style(crate::appearance::primary)
                    .on_press(Action::ApplyTrajectoryFrame),
                );
            }
            bar = bar.push(
                action_button(
                    "studio3d-frame-return",
                    "Return to working structure",
                    text("Return to working structure").size(11.5),
                )
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::ReturnToWorkingStructure),
            );
        } else if studio.show_working {
            bar = bar.push(
                action_button(
                    "studio3d-frame-preview",
                    "Preview current frame",
                    text("Preview frame").size(11.5),
                )
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::ScrubTrajectory(result.active_frame)),
            );
        }
        container(bar.wrap())
            .padding([5, 12])
            .width(Length::Fill)
            .style(panel)
            .into()
    } else {
        Space::new().height(0).into()
    };
    column![frame_bar, layers]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn viewport_hud(studio: &Studio, width: f32) -> Element<'_, Action> {
    // Top-left structure summary badge with Unicode formula and compact periodic metadata.
    let analysis = studio.analysis();
    let n_atoms = studio.structure.atoms.len();
    let frozen_n = studio.structure.frozen_count();
    let is_periodic = studio.structure.cell.is_some();
    let mut subtitle_parts: Vec<String> = vec![format!(
        "{n_atoms} {}",
        if n_atoms == 1 { "atom" } else { "atoms" }
    )];
    if !is_periodic {
        let n_bonds = studio.structure.total_bond_count();
        subtitle_parts.push(format!(
            "{n_bonds} {}",
            if n_bonds == 1 { "bond" } else { "bonds" }
        ));
        if studio.dragging_snapshot.is_none()
            && studio.live_md().is_none()
            && let Some(group) = &analysis.point_group
        {
            subtitle_parts.push(group.clone());
        }
    } else {
        if let Some(sg) = &studio.equilibrium_structure().space_group {
            // Keep the compact Hermann-Mauguin symbol or slab name.
            let short_sg = sg.split(" (").next().unwrap_or(sg);
            subtitle_parts.push(short_sg.to_owned());
        }
        if studio.repeat != [1, 1, 1] {
            subtitle_parts.push(format!(
                "{}×{}×{}",
                studio.repeat[0], studio.repeat[1], studio.repeat[2]
            ));
        }
    }

    let mut hud_left_row = if n_atoms == 0 {
        row![
            text(studio.title_name())
                .size(12)
                .font(semibold())
                .wrapping(text::Wrapping::WordOrGlyph),
            text("· Empty").size(11.5).style(muted_text),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
    } else {
        row![
            text(analysis.formula.clone())
                .size(12.5)
                .font(semibold())
                .wrapping(text::Wrapping::WordOrGlyph),
            text(format!("· {}", subtitle_parts.join(" · ")))
                .size(11.5)
                .wrapping(text::Wrapping::WordOrGlyph)
                .style(muted_text),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
    };

    if frozen_n > 0 {
        let frozen_swatch = container(Space::new().width(8).height(8)).style(|theme: &Theme| {
            let c = if crate::appearance::is_dark(theme) {
                Color::from_rgb8(116, 186, 245)
            } else {
                Color::from_rgb8(36, 112, 196)
            };
            container::Style {
                background: None,
                border: Border {
                    color: c,
                    width: 2.0,
                    radius: 4.0.into(),
                },
                ..Default::default()
            }
        });
        hud_left_row = hud_left_row.push(
            row![
                text("·").size(11.5).style(muted_text),
                frozen_swatch,
                text(format!("{frozen_n} frozen"))
                    .size(11.5)
                    .style(muted_text),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }

    if matches!(studio.tool, Tool::Select | Tool::BoxSelect | Tool::Lasso) {
        let sel_mode = container(
            row([
                ("Rotate", Tool::Select),
                ("Box", Tool::BoxSelect),
                ("Lasso", Tool::Lasso),
            ]
            .map(|(label, tool)| {
                action_button(
                    format!("studio3d-select-{tool:?}"),
                    tool.label(),
                    text(label).size(10.5).wrapping(text::Wrapping::None),
                )
                .checked(studio.tool == tool)
                .padding([2, 6])
                .style(segment(studio.tool == tool))
                .on_press(Action::SetTool(tool))
                .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track);
        hud_left_row = hud_left_row.push(v_divider()).push(sel_mode);
    } else if studio.tool == Tool::Atom {
        let preview = studio
            .active_geometry
            .fragment_preview(&studio.active_element, n_atoms > 0);
        hud_left_row = hud_left_row.push(v_divider()).push(
            text(format!(
                "Placing: {preview} ({})",
                studio.active_geometry.short_label()
            ))
            .size(11)
            .style(muted_text),
        );
    } else if studio.tool == Tool::Fragment {
        hud_left_row = hud_left_row.push(v_divider()).push(
            text(format!("Placing: {}", studio.active_fragment.full_label()))
                .size(11)
                .style(muted_text),
        );
    } else if studio.tool == Tool::Measure {
        hud_left_row = hud_left_row.push(v_divider()).push(
            text(if studio.previewing() {
                "Click 2–4 atoms to measure"
            } else {
                "Click 2–4 atoms to measure & edit"
            })
            .size(11)
            .style(muted_text),
        );
    }

    let clashes = &analysis.clashes;
    if studio.dragging_snapshot.is_none()
        && let Some(&(ca, cb, _)) = clashes.first()
    {
        let clash_lbl = if clashes.len() == 1 {
            "1 clash".to_owned()
        } else {
            format!("{} clashes", clashes.len())
        };
        hud_left_row = hud_left_row.push(v_divider()).push(
            action_button(
                "studio3d-clashes",
                format!("Select clashing pair, {clash_lbl}"),
                text(clash_lbl).size(10.5).style(error_text),
            )
            .padding([2, 6])
            .style(control(false))
            .on_press(Action::SelectClashPair(ca, cb)),
        );
    }

    let hud_left = container(hud_left_row.wrap())
        .padding([5, 9])
        .style(hud_card);

    // Top-right display bar: segmented style track and ReShiki-native look/label toggles.
    let style_track = container(
        row(RenderStyle::ALL.into_iter().map(|s| {
            let active = studio.render_style == s;
            action_button(
                format!("studio3d-style-{s:?}"),
                s.label(),
                text(s.label()).size(11).wrapping(text::Wrapping::None),
            )
            .checked(active)
            .padding([3, 6])
            .style(segment(active))
            .on_press(Action::SetRenderStyle(s))
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

    let mut hud_right_row = row![style_track, v_divider()]
        .spacing(2)
        .align_y(Alignment::Center);
    if !analysis.polyhedra.is_empty() {
        hud_right_row = hud_right_row.push(studio_hint(
            action_button(
                "studio3d-poly",
                "Coordination polyhedra",
                text("Poly").size(11).wrapping(text::Wrapping::None),
            )
            .checked(studio.show_polyhedra)
            .padding([3, 6])
            .style(control(studio.show_polyhedra))
            .on_press(Action::TogglePolyhedra),
            "Toggle coordination polyhedra",
            tooltip::Position::Bottom,
        ));
    }
    let look_label = match studio.look {
        Look::Flat => "Flat",
        Look::Glossy => "Glossy",
    };
    hud_right_row = hud_right_row
        .push(studio_hint(
            action_button(
                "studio3d-look",
                "Glossy shading",
                text(look_label).size(11).wrapping(text::Wrapping::None),
            )
            .checked(studio.look == Look::Glossy)
            .padding([3, 6])
            .style(control(studio.look == Look::Glossy))
            .on_press(Action::ToggleLook),
            "Switch ReShiki 3D shading look (Flat / Glossy)",
            tooltip::Position::Bottom,
        ))
        .push(studio_hint(
            action_button(
                "studio3d-labels",
                format!("Cycle atom labels, {}", studio.label_mode.label()),
                text(format!("Labels: {}", studio.label_mode.label()))
                    .size(11)
                    .wrapping(text::Wrapping::None),
            )
            .padding([3, 6])
            .style(control(false))
            .on_press(Action::CycleLabelMode),
            "Cycle atom labels (Off / Hetero / All / #Idx)",
            tooltip::Position::Bottom,
        ));
    if analysis.has_hydrogens {
        hud_right_row = hud_right_row.push(studio_hint(
            action_button(
                "studio3d-hydrogens",
                "Show hydrogen atoms",
                text("H").size(11).wrapping(text::Wrapping::None),
            )
            .checked(studio.show_hydrogens)
            .padding([3, 6])
            .style(control(studio.show_hydrogens))
            .on_press(Action::ToggleHydrogens),
            "Toggle hydrogen atoms",
            tooltip::Position::Bottom,
        ));
    }

    let hud_right = container(hud_right_row.wrap())
        .padding([3, 5])
        .style(hud_card);

    // Reserve the display controls' natural width first. Below that plus a
    // typical summary and tool selector, give each card a full line.
    let top: Element<'_, Action> = if width < 760. {
        column![hud_left, container(hud_right).align_right(Length::Fill)]
            .spacing(6)
            .into()
    } else {
        row![container(hud_left).align_left(Length::Fill), hud_right]
            .spacing(8)
            .into()
    };

    // Bottom-right axis view and projection controls.
    let view_dirs: &[(&str, ViewDirection)] = if studio.structure.cell.is_some() {
        &[
            ("a", ViewDirection::A),
            ("b", ViewDirection::B),
            ("c", ViewDirection::C),
            ("a*", ViewDirection::AStar),
            ("Iso", ViewDirection::Iso),
        ]
    } else {
        &[
            ("X", ViewDirection::A),
            ("Y", ViewDirection::B),
            ("Z", ViewDirection::C),
            ("Iso", ViewDirection::Iso),
        ]
    };
    let proj_label = if studio.camera.is_ortho() {
        "Ortho"
    } else {
        "Persp"
    };
    let cam_bar = container(
        row![
            row(view_dirs.iter().map(|&(lbl, dir)| {
                action_button(
                    format!("studio3d-view-{dir:?}"),
                    format!("View along {lbl}"),
                    text(lbl).size(11.5).wrapping(text::Wrapping::None),
                )
                .padding([4, 8])
                .style(control(false))
                .on_press(Action::LookAlong(dir))
                .into()
            }))
            .spacing(2),
            v_divider(),
            action_button(
                "studio3d-projection",
                "Orthographic projection",
                text(proj_label).size(11.5).wrapping(text::Wrapping::None)
            )
            .checked(studio.camera.is_ortho())
            .padding([4, 8])
            .style(control(studio.camera.is_ortho()))
            .on_press(Action::TogglePerspective),
            action_button(
                "studio3d-fit",
                "Fit camera",
                text("Fit").size(11.5).wrapping(text::Wrapping::None)
            )
            .padding([4, 8])
            .style(control(false))
            .on_press(Action::FitCamera),
        ]
        .spacing(3)
        .align_y(Alignment::Center),
    )
    .padding([4, 6])
    .style(hud_card);

    let mut overlay_col = column![top]
        .spacing(8)
        .padding(12)
        .width(Length::Fill)
        .height(Length::Fill);

    if studio.periodic_picker_open {
        overlay_col = overlay_col.push(periodic_table_popover(studio));
    } else if n_atoms == 0 && !matches!(studio.tool, Tool::Atom | Tool::Fragment) {
        overlay_col = overlay_col.push(container(empty_start()).center(Length::Fill));
    } else {
        overlay_col = overlay_col.push(Space::new().height(Length::Fill));
        if n_atoms == 0 {
            let target = if studio.tool == Tool::Atom {
                studio
                    .active_geometry
                    .fragment_preview(&studio.active_element, false)
            } else {
                studio.active_fragment.full_label().to_owned()
            };
            let label = format!("Place {target} at origin");
            overlay_col = overlay_col.push(
                container(
                    action_button("studio3d-place-origin", label.clone(), text(label).size(12))
                        .padding([6, 12])
                        .style(crate::appearance::primary)
                        .on_press(Action::Viewport(ViewportEvent::ClickEmpty {
                            world: [0.; 3],
                            snap_anchor: None,
                            additive: false,
                        })),
                )
                .center_x(Length::Fill),
            );
        } else if studio.tool == Tool::Measure {
            overlay_col = overlay_col.push(measurement_picker(studio));
        }
    }

    overlay_col =
        overlay_col.push(row![Space::new().width(Length::Fill), cam_bar].align_y(Alignment::End));

    overlay_col.into()
}

fn empty_start() -> Element<'static, Action> {
    let hint = "Choose an element, then click in the viewport to place it.";
    container(
        column![
            text("Start a structure").size(15).font(semibold()),
            accessibility::static_text(
                "studio3d-empty-hint",
                hint,
                text(hint).size(11.5).style(muted_text)
            ),
            row![
                action_button(
                    "studio3d-empty-carbon",
                    "Place carbon",
                    text("Place carbon").size(12)
                )
                .padding([7, 12])
                .style(crate::appearance::primary)
                .on_press(Action::SetActiveElement("C".into())),
                action_button(
                    "studio3d-empty-element",
                    "Choose element",
                    text("Choose element").size(12)
                )
                .padding([7, 12])
                .style(secondary)
                .on_press(Action::TogglePeriodicPicker),
            ]
            .spacing(8),
            row![
                starter_picker("studio3d-empty-starter", None),
                action_button(
                    "studio3d-empty-import",
                    "Import structure",
                    text("Import…").size(12)
                )
                .padding([7, 12])
                .style(secondary)
                .on_press(Action::ImportFile),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .padding(16)
    .style(hud_card)
    .into()
}

fn measurement_picker(studio: &Studio) -> Element<'_, Action> {
    let atoms = &studio.structure.atoms;
    let target = studio
        .measurement_atom
        .trim()
        .trim_start_matches('#')
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| atoms.get(i).map(|atom| (i, atom)));
    let label = target.map_or_else(
        || "Pick atom".to_owned(),
        |(i, atom)| format!("Pick {} #{}", atom.display_symbol(), i + 1),
    );
    let action = target.map(|(i, _)| Action::SelectAtomFromList(i));
    container(
        row![
            text(format!("Atom # (1–{})", atoms.len())).size(11.5),
            accessibility::text_input(
                "studio3d-measure-number",
                format!("Atom number, 1 to {}", atoms.len()),
                "Number",
                &studio.measurement_atom
            )
            .on_input(Action::SetMeasurementAtom)
            .on_submit_maybe(action.clone())
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5)
            .width(82),
            action_button(
                "studio3d-measure-pick",
                label.clone(),
                text(label).size(11.5)
            )
            .padding([5, 8])
            .style(secondary)
            .on_press_maybe(action),
            action_button(
                "studio3d-measure-clear",
                "Clear measurement",
                text("Clear").size(11.5)
            )
            .padding([5, 8])
            .style(control(false))
            .on_press_maybe((!studio.selection.is_empty()).then_some(Action::ClearSelection)),
        ]
        .align_y(Alignment::Center)
        .spacing(6)
        .wrap(),
    )
    .padding([5, 9])
    .style(hud_card)
    .into()
}

fn context_menu_overlay(studio: &Studio, menu: super::ContextMenuState) -> Element<'_, Action> {
    let menu_w = 188.0_f32;
    let menu_h = if studio.selection.is_empty() {
        196.0_f32
    } else {
        268.0_f32
    };
    let max_x = (studio.viewport_size.width - menu_w - 8.0).max(8.0);
    let max_y = (studio.viewport_size.height - menu_h - 8.0).max(8.0);
    let x = menu.pos.x.clamp(8.0, max_x);
    let y = menu.pos.y.clamp(8.0, max_y);

    let mut items = column![].spacing(2).width(Length::Fill);
    let has_atoms = !studio.structure.atoms.is_empty();
    let sel_len = studio.selection.len();

    if sel_len > 0 {
        let header = if sel_len == 1
            && let Some(&idx) = studio.selection.first()
            && let Some(atom) = studio.structure.atoms.get(idx)
        {
            format!("{} #{}", atom.element, idx + 1)
        } else {
            format!("{sel_len} atoms selected")
        };
        items = items.push(
            container(text(header).size(10.5).font(semibold()).style(muted_text)).padding([3, 8]),
        );
        items = items.push(context_menu_item(
            "Copy XYZ",
            false,
            Action::CopySelectedXyz,
        ));
        items = items.push(context_menu_item(
            "Duplicate",
            false,
            Action::DuplicateSelected,
        ));
        if sel_len == 1
            && studio
                .selection
                .first()
                .is_some_and(|&i| studio.structure.remaining_valence(i).is_none_or(|r| r >= 1))
        {
            items = items.push(context_menu_item(
                "Add valence (+H)",
                false,
                Action::ContextAddValence,
            ));
        }
        let any_unfrozen = studio
            .selection
            .iter()
            .any(|&i| studio.structure.atoms.get(i).is_some_and(|a| !a.frozen));
        items = items.push(context_menu_item(
            if any_unfrozen { "Freeze" } else { "Unfreeze" },
            false,
            Action::ToggleFreezeSelected,
        ));
        items = items.push(context_menu_item("Delete", true, Action::DeleteSelected));
        items = items.push(h_divider(menu_w - 16.0));
        items = items.push(context_menu_item(
            "Select group",
            false,
            Action::SmartSelect(SmartSelectKind::Group),
        ));
        if studio.structure.has_metals() {
            items = items.push(context_menu_item(
                "Select ligand",
                false,
                Action::SmartSelect(SmartSelectKind::Ligand),
            ));
        }
        if studio.analysis().is_slab {
            items = items.push(context_menu_item(
                "Select slab layer",
                false,
                Action::SmartSelect(SmartSelectKind::Layer),
            ));
            items = items.push(context_menu_item(
                "Select layers below",
                false,
                Action::SmartSelect(SmartSelectKind::LayersBelow),
            ));
        }
        items = items.push(context_menu_item(
            "Select molecule",
            false,
            Action::SmartSelect(SmartSelectKind::Molecule),
        ));
        items = items.push(context_menu_item(
            "Select all",
            false,
            Action::SelectAllAtoms,
        ));
        items = items.push(context_menu_item("Deselect", false, Action::ClearSelection));
        items = items.push(context_menu_item("Fit view", false, Action::FitCamera));
    } else {
        if has_atoms {
            items = items.push(context_menu_item(
                "Select all",
                false,
                Action::SelectAllAtoms,
            ));
            items = items.push(context_menu_item(
                "Copy XYZ",
                false,
                Action::CopySelectedXyz,
            ));
            items = items.push(context_menu_item(
                "Add hydrogens (+H)",
                false,
                Action::AddHydrogens,
            ));
            items = items.push(context_menu_item(
                "Center structure",
                false,
                Action::CenterStructure,
            ));
            items = items.push(h_divider(menu_w - 16.0));
        }
        items = items.push(context_menu_item("Fit view", false, Action::FitCamera));
        items = items.push(context_menu_item("Reset view", false, Action::ResetView));
    }

    let card = container(items)
        .width(menu_w)
        .padding([6, 4])
        .style(context_menu_card);

    let positioned = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: y,
            left: x,
            right: 0.0,
            bottom: 0.0,
        });

    let backdrop = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(Action::CloseContextMenu)
        .on_right_press(Action::CloseContextMenu);

    stack![backdrop, positioned]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn context_menu_item(
    label: &'static str,
    danger: bool,
    action: Action,
) -> Element<'static, Action> {
    let txt = if danger {
        text(label).size(12).style(error_text)
    } else {
        text(label).size(12)
    };
    action_button(format!("studio3d-menu-{action:?}"), label, txt)
        .width(Length::Fill)
        .padding([5, 10])
        .style(control(false))
        .on_press(action)
        .into()
}

fn periodic_table_popover(studio: &Studio) -> Element<'_, Action> {
    let mut grid = column![
        row![
            text("Select Element").size(12).font(semibold()),
            Space::new().width(Length::Fill),
            action_button(
                "studio3d-table-close",
                "Close periodic table",
                text("×").size(14)
            )
            .padding([1, 6])
            .style(control(false))
            .on_press(Action::TogglePeriodicPicker),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(5);

    for row_syms in PERIODIC_PICKER_ROWS {
        let mut r = row![].spacing(3);
        for &sym in row_syms {
            let active = studio.active_element == sym;
            r = r.push(
                action_button(
                    format!("studio3d-table-{sym}"),
                    format!("Choose {sym}"),
                    text(sym).size(11).center(),
                )
                .checked(active)
                .width(30)
                .height(26)
                .padding([3, 0])
                .style(control(active))
                .on_press(Action::PickPeriodicElement(sym.to_owned())),
            );
        }
        grid = grid.push(r);
    }

    container(grid)
        .width(292)
        .padding(10)
        .style(hud_card)
        .into()
}

fn inspector_panel<'a>(studio: &'a Studio, mlip: &'a MlipState, width: f32) -> Element<'a, Action> {
    let tabs = inspector_tabs(InspectorPage::ALL.map(|page| {
        (
            format!("studio3d-tab-{page:?}"),
            page.label(),
            studio.page == page,
            Action::SelectPage(page),
        )
    }));

    let body: Element<'_, Action> = match studio.page {
        InspectorPage::Build => build_page(studio),
        InspectorPage::Cell => cell_page(studio),
        InspectorPage::Compute => compute_page(studio, mlip),
        InspectorPage::Input => input_page(studio),
    };

    let content = column![
        container(tabs).padding([6., SEGMENT_MARGIN]),
        scrollable(container(body).padding([8, 16]).width(Length::Fill))
            .id(INSPECTOR_SCROLL_ID)
            .height(Length::Fill),
    ];

    container(content)
        .width(width)
        .height(Length::Fill)
        .style(panel)
        .into()
}

fn status_bar(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    let readout_widget: Element<'_, Action> = if let Some(geom) = studio.geometry_readout() {
        accessibility::status(
            "studio3d-measurement",
            geom.clone(),
            text(geom)
                .size(11.5)
                .font(Font::MONOSPACE)
                .style(muted_text),
        )
    } else {
        text("Drag: rotate · Middle-drag: move · Scroll: zoom · Right-click: menu")
            .size(11.5)
            .style(muted_text)
            .into()
    };

    let color_picker = studio_hint(
        accessibility::select(
            "studio3d-color",
            "Element color theme",
            ColorTheme::ALL.to_vec(),
            color_theme.to_string(),
            Action::SetColorTheme,
            crate::appearance::pick_list(
                ColorTheme::ALL.as_slice(),
                Some(color_theme),
                Action::SetColorTheme,
            )
            .text_size(11.0)
            .padding([3, 7]),
        ),
        "3D element color theme (Publication / Presentation / Pastel / Jmol / VESTA)",
        tooltip::Position::Top,
    );

    let dark = canvas_theme.is_dark();
    let theme_btn = studio_hint(
        action_button(
            "studio3d-theme",
            "Dark canvas",
            canvas(crate::app::icons::Glyph(
                if dark {
                    crate::app::icons::Icon::Moon
                } else {
                    crate::app::icons::Icon::Sun
                },
                true,
            ))
            .width(18)
            .height(18),
        )
        .padding([3, 5])
        .checked(dark)
        .style(control(false))
        .on_press(Action::ToggleCanvasTheme),
        if dark {
            "Dark canvas · Switch to light"
        } else {
            "Light canvas · Switch to dark"
        },
        tooltip::Position::Top,
    );

    let bar = row![
        accessibility::status(
            "studio3d-status",
            &studio.status,
            text(&studio.status).size(11.5)
        ),
        Space::new().width(Length::Fill),
        readout_widget,
        v_divider(),
        color_picker,
        theme_btn,
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .padding([5, 14])
        .style(panel)
        .into()
}

#[cfg(not(target_arch = "wasm32"))]
fn run_scan_button(index: usize, label: String, running: bool) -> Element<'static, Action> {
    action_button(
        format!("studio3d-run-scan-{index}"),
        label.clone(),
        text(label).size(11),
    )
    .padding([4, 8])
    .style(secondary)
    .on_press_maybe((!running).then_some(Action::RunScan(index)))
    .into()
}

fn studio_hint<'a>(
    content: impl Into<Element<'a, Action>>,
    hint: impl Into<String>,
    position: tooltip::Position,
) -> Element<'a, Action> {
    tooltip(
        content,
        container(text(hint.into()).size(11))
            .padding([4, 8])
            .style(hud_card),
        position,
    )
    .gap(6)
    .into()
}

fn semibold() -> Font {
    Font {
        weight: iced::font::Weight::Semibold,
        ..Font::with_name(reshiki::style::ui_font_family())
    }
}

fn full_button<'a>(
    label: impl Into<String>,
    size: f32,
    padding: [u16; 2],
) -> accessibility::Button<'a, Action> {
    let label = label.into();
    action_button(
        format!("studio3d-action-{label}"),
        label.clone(),
        text(label).size(size).width(Length::Fill).center(),
    )
    .width(Length::Fill)
    .padding(padding)
}

fn toggle_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        if active {
            control(true)(theme, status)
        } else {
            secondary(theme, status)
        }
    }
}

fn tab_row<'a, Label: Into<String>>(
    tabs: impl IntoIterator<Item = (Label, bool, Action)>,
    size: f32,
    padding: [u16; 2],
) -> container::Container<'a, Action> {
    container(
        row(tabs.into_iter().map(|(label, selected, action)| {
            let label = label.into();
            action_button(
                format!("studio3d-tab-option-{action:?}"),
                label.clone(),
                text(label)
                    .size(size)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .checked(selected)
            .width(Length::Fill)
            .padding(padding)
            .style(segment(selected))
            .on_press(action)
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track)
}

fn segmented_pair_fill<'a>(
    left: (&'static str, bool, Action),
    right: (&'static str, bool, Action),
) -> Element<'a, Action> {
    segmented_pair(left, right, Length::Fill)
}

fn segmented_pair<'a>(
    left: (&'static str, bool, Action),
    right: (&'static str, bool, Action),
    width: impl Into<Length>,
) -> Element<'a, Action> {
    container(
        row([left, right].map(|(label, selected, action)| {
            reshiki::accessibility::button(
                format!("studio3d-option-{action:?}"),
                label,
                text(label)
                    .size(11.5)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .checked(selected)
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(selected))
            .on_press(action)
            .into()
        }))
        .spacing(2),
    )
    .width(width)
    .padding(2)
    .style(segment_track)
    .into()
}

fn section_card<'a>(
    studio: &Studio,
    title: &'static str,
    content: Element<'a, Action>,
) -> Element<'a, Action> {
    section_card_lazy(studio, title, || content)
}

fn section_card_lazy<'a>(
    studio: &Studio,
    title: &'static str,
    content: impl FnOnce() -> Element<'a, Action>,
) -> Element<'a, Action> {
    let expanded = !studio.collapsed_sections.contains(title);
    let mut body = column![
        disclosure(format!("studio3d-section-{title}"), title, expanded)
            .padding(10)
            .on_press(Action::ToggleSection(title))
    ];
    if expanded {
        body = body.push(container(content()).padding(Padding {
            top: 2.,
            right: 10.,
            bottom: 12.,
            left: 10.,
        }));
    }
    crate::app::inspector::card(body)
}

fn labeled_input<'a>(
    label: &'static str,
    value: &'a str,
    on_input: impl Fn(String) -> Action + 'a,
) -> Element<'a, Action> {
    labeled_input_with_hint(label, "", value, on_input)
}

fn labeled_input_with_hint<'a>(
    label: &'static str,
    hint: &str,
    value: &str,
    on_input: impl Fn(String) -> Action + 'a,
) -> Element<'a, Action> {
    column![
        text(label).size(10.5).style(muted_text),
        accessibility::text_input(format!("studio3d-field-{label}"), label, hint, value)
            .on_input(on_input)
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

fn v_divider() -> Element<'static, Action> {
    container(Space::new().width(1).height(18))
        .style(|theme: &Theme| container::Style {
            background: Some(
                if crate::appearance::is_dark(theme) {
                    Color::from_rgb8(50, 58, 66)
                } else {
                    Color::from_rgb8(218, 224, 230)
                }
                .into(),
            ),
            ..Default::default()
        })
        .into()
}

fn h_divider(width: f32) -> Element<'static, Action> {
    container(Space::new().width(width).height(1))
        .style(|theme: &Theme| container::Style {
            background: Some(
                if crate::appearance::is_dark(theme) {
                    Color::from_rgb8(50, 58, 66)
                } else {
                    Color::from_rgb8(224, 229, 234)
                }
                .into(),
            ),
            ..Default::default()
        })
        .into()
}

fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn destructive_button(theme: &Theme, status: button::Status) -> button::Style {
    let dark = crate::appearance::is_dark(theme);
    let p = theme.palette();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let surface = if dark { p.background } else { Color::WHITE };
    let bg = if dark {
        mix_color(surface, p.danger, if hovered { 0.28 } else { 0.14 })
    } else if hovered {
        mix_color(surface, p.danger, 0.12)
    } else {
        surface
    };
    let fg = p.danger;
    let border_c = mix_color(surface, p.danger, if dark { 0.45 } else { 0.34 });
    button::Style {
        background: Some(bg.into()),
        text_color: fg,
        border: Border {
            color: border_c,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

fn slim_scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let dark = crate::appearance::is_dark(theme);
    let active = matches!(
        status,
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. }
    );
    let scroller_color = if dark {
        Color::from_rgba(0.68, 0.74, 0.82, if active { 0.55 } else { 0.28 })
    } else {
        Color::from_rgba(0.32, 0.38, 0.46, if active { 0.48 } else { 0.24 })
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: scroller_color.into(),
            border: Border {
                radius: 4.0.into(),
                ..Default::default()
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            shadow: Shadow::default(),
            icon: Color::TRANSPARENT,
        },
    }
}

fn bordered_surface(background: Color, border: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(background.into()),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius.into(),
        },
        ..Default::default()
    }
}

fn stepper_capsule(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(32, 38, 45), Color::from_rgb8(56, 65, 76))
    } else {
        (Color::WHITE, Color::from_rgb8(212, 218, 225))
    };
    bordered_surface(background, border, 6.0)
}

fn notice_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(32, 37, 44), Color::from_rgb8(54, 62, 72))
    } else {
        (
            Color::from_rgb8(245, 247, 250),
            Color::from_rgb8(222, 228, 234),
        )
    };
    bordered_surface(background, border, 6.0)
}

fn context_menu_card(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(26, 31, 39), Color::from_rgb8(64, 74, 88))
    } else {
        (
            Color::from_rgb8(255, 255, 255),
            Color::from_rgb8(208, 215, 224),
        )
    };
    container::Style {
        shadow: crate::appearance::surface_shadow(Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if dark { 0.42 } else { 0.16 }),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
        }),
        ..bordered_surface(background, border, 8.0)
    }
}

fn hud_card(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (
            Color::from_rgba(0.10, 0.12, 0.15, 0.92),
            Color::from_rgba(0.32, 0.38, 0.44, 0.7),
        )
    } else {
        (
            Color::from_rgba(1.0, 1.0, 1.0, 0.94),
            Color::from_rgba(0.84, 0.87, 0.90, 0.9),
        )
    };
    container::Style {
        shadow: crate::appearance::surface_shadow(Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.05),
            offset: Vector::new(0.0, 1.5),
            blur_radius: 4.0,
        }),
        ..bordered_surface(background, border, 8.0)
    }
}

fn neutral_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(34, 40, 48), Color::from_rgb8(62, 72, 84))
    } else {
        (
            Color::from_rgb8(242, 245, 248),
            Color::from_rgb8(216, 222, 229),
        )
    };
    bordered_surface(background, border, 12.0)
}

fn blue_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(26, 46, 68), Color::from_rgb8(76, 138, 206))
    } else {
        (
            Color::from_rgb8(232, 243, 255),
            Color::from_rgb8(152, 192, 236),
        )
    };
    bordered_surface(background, border, 12.0)
}

fn amber_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let p = theme.palette();
    let surface = if dark { p.background } else { Color::WHITE };
    bordered_surface(
        mix_color(surface, p.warning, if dark { 0.22 } else { 0.16 }),
        mix_color(surface, p.warning, if dark { 0.65 } else { 0.55 }),
        12.0,
    )
}

fn amber_notice_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let p = theme.palette();
    let surface = if dark { p.background } else { Color::WHITE };
    bordered_surface(
        mix_color(surface, p.warning, if dark { 0.18 } else { 0.11 }),
        mix_color(surface, p.warning, if dark { 0.58 } else { 0.48 }),
        6.0,
    )
}

fn code_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let (background, border) = if dark {
        (Color::from_rgb8(17, 20, 24), Color::from_rgb8(42, 48, 56))
    } else {
        (
            Color::from_rgb8(245, 247, 250),
            Color::from_rgb8(218, 224, 230),
        )
    };
    bordered_surface(background, border, 6.0)
}

//! Native ReShiki-styled 3D Studio workspace (`view(&Studio) -> Element<Action>`).
//! Built exclusively on ReShiki's own design primitives (`appearance::primary`,
//! `appearance::secondary`, `appearance::outline`, `workspace::control`,
//! `workspace::segment_track`, `workspace::segment`) — calm, zero box-soup,
//! completely decoupled from `App`.
mod build;
mod cell;
mod compute;
mod input;

use super::icons::{StudioGlyph, StudioIcon};
use super::structure::{PERIODIC_PICKER_ROWS, Preset, SmartSelectKind};
use super::viewport::{RenderStyle, Tool, Viewport};
use super::{Action, INSPECTOR_SCROLL_ID, InspectorPage, Studio, ViewDirection};
use crate::app::mlip::State as MlipState;
use crate::app::workspace::{control, error_text, muted_text, panel, segment, segment_track};
use crate::appearance::secondary;
use build::build_page;
use cell::cell_page;
use compute::compute_page;
use iced::widget::{
    Space, button, canvas, column, container, mouse_area, row, scrollable, sensor, stack, text,
    text_input, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};
use input::input_page;
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d::Look;

/// Matches ReShiki's calm 2D left-rail 3-column element grid.
const RAIL_ATOM_ROWS: [[&str; 3]; 3] = [["H", "C", "N"], ["O", "S", "P"], ["F", "Cl", "Br"]];

pub(super) fn view<'a>(
    studio: &'a Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
    inspector_open: bool,
    mlip: &'a MlipState,
) -> Element<'a, Action> {
    let ctx_bar = context_bar(studio);
    let left_rail = tool_rail(studio);
    let center = viewport_area(studio, canvas_theme, color_theme);
    let status = status_bar(studio, canvas_theme, color_theme);

    let mut body = row![left_rail, center]
        .height(Length::Fill)
        .width(Length::Fill);
    if inspector_open {
        body = body.push(inspector_panel(studio, mlip));
    }

    column![ctx_bar, body, status]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Calm single-row context bar matching ReShiki's 2D context bar:
/// borderless ghost actions separated by vertical hairlines, and at most one primary CTA.
fn context_bar(studio: &Studio) -> Element<'_, Action> {
    let is_periodic = studio.structure.cell.is_some();
    let mode_track = segmented_pair(
        ("Molecule", !is_periodic, Action::SetPeriodic(false)),
        ("Periodic", is_periodic, Action::SetPeriodic(true)),
        156.0,
    );

    let preset_picker = crate::appearance::pick_list(
        Preset::ALL.as_slice(),
        studio.active_preset,
        Action::LoadPreset,
    )
    .placeholder("Starter structure…")
    .width(196)
    .text_size(12);

    let energy_badge: Element<'_, Action> = if let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
    {
        let engine_short = if res.is_local_preview() {
            format!("Preview #{}", res.active_frame)
        } else {
            let short = res
                .executed_backend
                .split(" · ")
                .next()
                .unwrap_or(&res.executed_backend);
            format!("{short} #{}", res.active_frame)
        };
        let label = match res.frame_criterion(frame) {
            Some(fm) if res.uses_projected_force() => format!(
                "{engine_short}: ΔE {:+.2} eV · |Fα| {fm:.3} eV/Å",
                frame.delta_e_ev
            ),
            Some(fm) => format!(
                "{engine_short}: ΔE {:+.2} eV · {fm:.3} eV/Å",
                frame.delta_e_ev
            ),
            None => format!("{engine_short}: ΔE {:+.2} eV", frame.delta_e_ev),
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

    let linked = studio.origin.is_some() && !studio.origin_stale;
    let send_label = if linked {
        "Update 2D model"
    } else {
        "Send to 2D"
    };

    // Consistent calm context bar: Send to 2D & Export input… stay uniform ghost controls
    // Keep Export input styled consistently across tabs.
    let has_atoms = !studio.structure.atoms.is_empty();
    let send_btn: Element<'_, Action> = if linked {
        button(text(send_label).size(12).wrapping(text::Wrapping::None))
            .padding([6, 10])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::SendTo2d))
            .into()
    } else {
        button(text(send_label).size(12).wrapping(text::Wrapping::None))
            .padding([6, 10])
            .style(control(false))
            .on_press_maybe(has_atoms.then_some(Action::SendTo2d))
            .into()
    };

    let export_btn: Element<'_, Action> = button(
        text("Export input…")
            .size(12)
            .wrapping(text::Wrapping::None),
    )
    .padding([6, 10])
    .style(control(studio.page == InspectorPage::Input))
    .on_press(Action::SelectPage(InspectorPage::Input))
    .into();

    let bar = row![
        mode_track,
        v_divider(),
        preset_picker,
        button(text("Import…").size(12).wrapping(text::Wrapping::None))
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
        let btn = button(glyph)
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
                button(text(sym).size(11.5).center())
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
            button(text(&studio.active_element).size(11.5).center())
                .width(52)
                .height(24)
                .padding([3, 0])
                .style(control(studio.tool == Tool::Atom))
                .on_press(Action::SetTool(Tool::Atom)),
        );
    }

    // Centered Periodic Table button inside the 68px rail.
    let pt_btn = button(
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
    .height(38)
    .padding([4, 2])
    .style(control(studio.periodic_picker_open))
    .on_press(Action::TogglePeriodicPicker);
    rail = rail.push(studio_hint(
        pt_btn,
        "Periodic table element picker (Cs, Pb, I, Pt, Ti, Fe…)",
        tooltip::Position::Right,
    ));

    let help_btn = button(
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
    // Read-only trajectory preview on Compute; all other pages display the committed working structure.
    let preview_frame = (studio.page == InspectorPage::Compute)
        .then(|| {
            studio
                .compute_result
                .as_ref()
                .and_then(|r| r.current_frame())
        })
        .flatten();
    let mode = (studio.page == InspectorPage::Compute && studio.mode_phase != 0.0)
        .then(|| {
            studio
                .compute_result
                .as_ref()?
                .modes
                .get(studio.active_mode)
        })
        .flatten();
    let preview_coords = preview_frame.map(|frame| frame.coords.as_slice());
    let preview_cell = preview_frame.and_then(|f| f.cell);
    let force_vectors = (studio.page == InspectorPage::Compute
        && studio.compute.show_force_vectors)
        .then(|| preview_frame.map(|f| f.forces.as_slice()))
        .flatten();

    let preview_frame_id = (studio.page == InspectorPage::Compute)
        .then(|| studio.compute_result.as_ref().map(|r| r.active_frame))
        .flatten();
    let miller_preview = (studio.page == InspectorPage::Cell
        && studio.show_miller_preview
        && studio.structure.cell.is_some()
        && !studio.structure.is_slab())
    .then(|| {
        Some((
            studio.miller_inputs[0].trim().parse::<i32>().ok()?,
            studio.miller_inputs[1].trim().parse::<i32>().ok()?,
            studio.miller_inputs[2].trim().parse::<i32>().ok()?,
        ))
    })
    .flatten();
    let adsorbate_preview = (studio.page == InspectorPage::Cell && studio.structure.is_slab())
        .then(|| {
            let h = studio
                .adsorbate_height_input
                .trim()
                .parse::<f64>()
                .unwrap_or(1.95);
            let tilt = studio
                .adsorbate_tilt_input
                .trim()
                .parse::<f64>()
                .unwrap_or(0.0);
            let (surf, base, _) = studio
                .structure
                .resolve_adsorbate_site(studio.adsorbate_site, studio.adsorbate_kind, h, tilt)
                .ok()?;
            Some((
                surf,
                base,
                format!(
                    "{} · {} ({h:.2} Å)",
                    studio.adsorbate_site.label(),
                    studio.adsorbate_kind.label()
                ),
            ))
        })
        .flatten();
    let adsorption_sites =
        if studio.show_adsorption_sites && studio.structure.is_slab() && preview_coords.is_none() {
            let h = studio
                .adsorbate_height_input
                .trim()
                .parse::<f64>()
                .unwrap_or(1.95);
            studio.structure.enumerated_adsorption_sites(h)
        } else {
            Vec::new()
        };
    // Read-only previews use the same starting image indices as Apply.
    let structure = preview_frame
        .and(studio.pre_apply_structure.as_ref())
        .unwrap_or(&studio.structure);
    Viewport {
        structure,
        state_id: studio.state_id,
        image_owner: studio.image_owner,
        compute_result_rev: studio.compute_result_rev,
        preview_frame_id,
        preview_coords,
        mode_displacement: mode.map(|mode| {
            (
                mode.displacements.as_slice(),
                studio.mode_phase.sin() * f64::from(studio.mode_amplitude),
            )
        }),
        preview_cell,
        camera: studio.camera,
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
        show_polyhedra: studio.show_polyhedra && studio.structure.has_polyhedra(),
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
        .on_show(Action::ViewportSize)
        .on_resize(Action::ViewportSize);

    // Top-left structure summary badge with Unicode formula and compact periodic metadata.
    let n_atoms = studio.structure.atoms.len();
    let n_bonds = studio.structure.total_bond_count();
    let frozen_n = studio.structure.frozen_count();
    let is_periodic = studio.structure.cell.is_some();
    let mut subtitle_parts: Vec<String> = vec![format!(
        "{n_atoms} {}",
        if n_atoms == 1 { "atom" } else { "atoms" }
    )];
    if !is_periodic {
        subtitle_parts.push(format!(
            "{n_bonds} {}",
            if n_bonds == 1 { "bond" } else { "bonds" }
        ));
        if n_atoms > 1 {
            subtitle_parts.push(studio.structure.detect_point_group(0.25));
        }
    } else {
        if let Some(sg) = &studio.structure.space_group {
            // Keep compact Hermann-Mauguin symbol (e.g. "Pm3̄m" or "(111) slab") so HUD never overflows.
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
            text(studio.title_name()).size(12).font(Font {
                weight: iced::font::Weight::Semibold,
                ..Font::with_name(reshiki::style::ui_font_family())
            }),
            text("· Empty").size(11.5).style(muted_text),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
    } else {
        row![
            text(studio.structure.formula_unicode())
                .size(12.5)
                .font(Font {
                    weight: iced::font::Weight::Semibold,
                    ..Font::with_name(reshiki::style::ui_font_family())
                }),
            text(format!("· {}", subtitle_parts.join(" · ")))
                .size(11.5)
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
        hud_left_row = hud_left_row
            .push(text("·").size(11.5).style(muted_text))
            .push(frozen_swatch)
            .push(
                text(format!("{frozen_n} frozen"))
                    .size(11.5)
                    .style(muted_text),
            );
    }

    if matches!(studio.tool, Tool::Select | Tool::BoxSelect | Tool::Lasso) {
        let sel_mode = container(
            row![
                button(text("Rotate").size(10.5).wrapping(text::Wrapping::None))
                    .padding([2, 6])
                    .style(segment(studio.tool == Tool::Select))
                    .on_press(Action::SetTool(Tool::Select)),
                button(text("Box").size(10.5).wrapping(text::Wrapping::None))
                    .padding([2, 6])
                    .style(segment(studio.tool == Tool::BoxSelect))
                    .on_press(Action::SetTool(Tool::BoxSelect)),
                button(text("Lasso").size(10.5).wrapping(text::Wrapping::None))
                    .padding([2, 6])
                    .style(segment(studio.tool == Tool::Lasso))
                    .on_press(Action::SetTool(Tool::Lasso)),
            ]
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
            text("Click 2–4 atoms to measure & edit")
                .size(11)
                .style(muted_text),
        );
    }

    let clashes = studio.structure.steric_clashes();
    if let Some(&(ca, cb, _)) = clashes.first() {
        let clash_lbl = if clashes.len() == 1 {
            "1 clash".to_owned()
        } else {
            format!("{} clashes", clashes.len())
        };
        hud_left_row = hud_left_row.push(v_divider()).push(
            button(text(clash_lbl).size(10.5).style(error_text))
                .padding([2, 6])
                .style(control(false))
                .on_press(Action::SelectClashPair(ca, cb)),
        );
    }

    let hud_left = container(hud_left_row).padding([5, 9]).style(hud_card);

    // Top-right display bar: segmented style track and ReShiki-native look/label toggles.
    let style_track = container(
        row(RenderStyle::ALL.into_iter().map(|s| {
            let active = studio.render_style == s;
            button(text(s.label()).size(11).wrapping(text::Wrapping::None))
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
    if studio.structure.has_polyhedra() {
        hud_right_row = hud_right_row.push(studio_hint(
            button(text("Poly").size(11).wrapping(text::Wrapping::None))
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
            button(text(look_label).size(11).wrapping(text::Wrapping::None))
                .padding([3, 6])
                .style(control(studio.look == Look::Glossy))
                .on_press(Action::ToggleLook),
            "Switch ReShiki 3D shading look (Flat / Glossy)",
            tooltip::Position::Bottom,
        ))
        .push(studio_hint(
            button(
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
    let has_hydrogens = studio.structure.atoms.iter().any(|a| a.element == "H");
    if has_hydrogens {
        hud_right_row = hud_right_row.push(studio_hint(
            button(text("H").size(11).wrapping(text::Wrapping::None))
                .padding([3, 6])
                .style(control(studio.show_hydrogens))
                .on_press(Action::ToggleHydrogens),
            "Toggle hydrogen atoms",
            tooltip::Position::Bottom,
        ));
    }

    let hud_right = container(hud_right_row).padding([3, 5]).style(hud_card);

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
                button(text(lbl).size(11.5).wrapping(text::Wrapping::None))
                    .padding([4, 8])
                    .style(control(false))
                    .on_press(Action::LookAlong(dir))
                    .into()
            }))
            .spacing(2),
            v_divider(),
            button(text(proj_label).size(11.5).wrapping(text::Wrapping::None))
                .padding([4, 8])
                .style(control(studio.camera.is_ortho()))
                .on_press(Action::TogglePerspective),
            button(text("Fit").size(11.5).wrapping(text::Wrapping::None))
                .padding([4, 8])
                .style(control(false))
                .on_press(Action::FitCamera),
        ]
        .spacing(3)
        .align_y(Alignment::Center),
    )
    .padding([4, 6])
    .style(hud_card);

    let mut overlay_col = column![
        row![hud_left, Space::new().width(Length::Fill), hud_right].align_y(Alignment::Start),
    ]
    .spacing(8)
    .padding(12)
    .width(Length::Fill)
    .height(Length::Fill);

    if studio.periodic_picker_open {
        overlay_col = overlay_col.push(periodic_table_popover(studio));
    }

    overlay_col = overlay_col
        .push(Space::new().height(Length::Fill))
        .push(row![Space::new().width(Length::Fill), cam_bar].align_y(Alignment::End));

    let mut layers = stack![tracked_vp, overlay_col]
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(menu) = studio.context_menu {
        layers = layers.push(context_menu_overlay(studio, menu));
    }

    layers.into()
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
            container(
                text(header)
                    .size(10.5)
                    .font(Font {
                        weight: iced::font::Weight::Semibold,
                        ..Font::with_name(reshiki::style::ui_font_family())
                    })
                    .style(muted_text),
            )
            .padding([3, 8]),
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
        if studio.structure.is_slab() {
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
    button(txt)
        .width(Length::Fill)
        .padding([5, 10])
        .style(control(false))
        .on_press(action)
        .into()
}

fn periodic_table_popover(studio: &Studio) -> Element<'_, Action> {
    let mut grid = column![
        row![
            text("Select Element").size(12).font(Font {
                weight: iced::font::Weight::Semibold,
                ..Font::with_name(reshiki::style::ui_font_family())
            }),
            Space::new().width(Length::Fill),
            button(text("×").size(14))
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
                button(text(sym).size(11).center())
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

fn inspector_panel<'a>(studio: &'a Studio, mlip: &'a MlipState) -> Element<'a, Action> {
    let tabs = container(
        row(InspectorPage::ALL.into_iter().map(|page| {
            let active = studio.page == page;
            button(
                text(page.label())
                    .size(12)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([6, 4])
            .style(segment(active))
            .on_press(Action::SelectPage(page))
            .into()
        }))
        .spacing(2),
    )
    .padding(3)
    .style(segment_track);

    let body: Element<'_, Action> = match studio.page {
        InspectorPage::Build => build_page(studio),
        InspectorPage::Cell => cell_page(studio),
        InspectorPage::Compute => compute_page(studio, mlip),
        InspectorPage::Input => input_page(studio),
    };

    let content = column![
        tabs,
        scrollable(
            container(body)
                .padding(Padding {
                    top: 2.0,
                    right: 14.0,
                    bottom: 8.0,
                    left: 2.0,
                })
                .width(Length::Fill),
        )
        .id(INSPECTOR_SCROLL_ID)
        .style(slim_scrollbar)
        .height(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Fill);

    container(content)
        .width(384)
        .height(Length::Fill)
        .padding(Padding {
            top: 10.0,
            right: 4.0,
            bottom: 10.0,
            left: 12.0,
        })
        .style(panel)
        .into()
}

fn status_bar(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    let readout_widget: Element<'_, Action> = if let Some(geom) = studio.geometry_readout() {
        text(geom)
            .size(11.5)
            .font(Font::MONOSPACE)
            .style(muted_text)
            .into()
    } else {
        text("Drag: rotate · Middle-drag: move · Scroll: zoom · Right-click: menu")
            .size(11.5)
            .style(muted_text)
            .into()
    };

    let color_picker = studio_hint(
        crate::appearance::pick_list(
            ColorTheme::ALL.as_slice(),
            Some(color_theme),
            Action::SetColorTheme,
        )
        .text_size(11.0)
        .padding([3, 7]),
        "3D element color theme (Publication / Presentation / Pastel / Jmol / VESTA)",
        tooltip::Position::Top,
    );

    let dark = canvas_theme.is_dark();
    let theme_btn = studio_hint(
        button(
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
        text(&studio.status).size(11.5),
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
    button(text(label).size(11))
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

fn segmented_pair_fill<'a>(
    left: (&'static str, bool, Action),
    right: (&'static str, bool, Action),
) -> Element<'a, Action> {
    container(
        row![
            button(
                text(left.0)
                    .size(11.5)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(left.1))
            .on_press(left.2),
            button(
                text(right.0)
                    .size(11.5)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(right.1))
            .on_press(right.2),
        ]
        .spacing(2),
    )
    .width(Length::Fill)
    .padding(2)
    .style(segment_track)
    .into()
}

fn segmented_pair<'a>(
    left: (&'static str, bool, Action),
    right: (&'static str, bool, Action),
    width: f32,
) -> Element<'a, Action> {
    container(
        row![
            button(
                text(left.0)
                    .size(11.5)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(left.1))
            .on_press(left.2),
            button(
                text(right.0)
                    .size(11.5)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(right.1))
            .on_press(right.2),
        ]
        .spacing(2),
    )
    .width(width)
    .padding(2)
    .style(segment_track)
    .into()
}

fn section_card<'a>(title: &'static str, content: Element<'a, Action>) -> Element<'a, Action> {
    container(
        column![
            text(title)
                .size(12)
                .font(Font {
                    weight: iced::font::Weight::Semibold,
                    ..Font::with_name(reshiki::style::ui_font_family())
                })
                .style(muted_text),
            content,
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding(11)
    .style(card_surface)
    .into()
}

fn labeled_input<'a>(
    label: &'static str,
    value: &'a str,
    on_input: impl Fn(String) -> Action + 'a,
) -> Element<'a, Action> {
    column![
        text(label).size(10.5).style(muted_text),
        text_input("", value)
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

fn stepper_capsule(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(32, 38, 45)
            } else {
                Color::WHITE
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(56, 65, 76)
            } else {
                Color::from_rgb8(212, 218, 225)
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

fn card_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(26, 30, 36)
            } else {
                Color::WHITE
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(46, 53, 62)
            } else {
                Color::from_rgb8(224, 229, 235)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

fn notice_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(32, 37, 44)
            } else {
                Color::from_rgb8(245, 247, 250)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(54, 62, 72)
            } else {
                Color::from_rgb8(222, 228, 234)
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

fn context_menu_card(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(26, 31, 39)
            } else {
                Color::from_rgb8(255, 255, 255)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(64, 74, 88)
            } else {
                Color::from_rgb8(208, 215, 224)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        shadow: crate::appearance::surface_shadow(Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if dark { 0.42 } else { 0.16 }),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
        }),
        ..Default::default()
    }
}

fn hud_card(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgba(0.10, 0.12, 0.15, 0.92)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.94)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgba(0.32, 0.38, 0.44, 0.7)
            } else {
                Color::from_rgba(0.84, 0.87, 0.90, 0.9)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        shadow: crate::appearance::surface_shadow(Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.05),
            offset: Vector::new(0.0, 1.5),
            blur_radius: 4.0,
        }),
        ..Default::default()
    }
}

fn neutral_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(34, 40, 48)
            } else {
                Color::from_rgb8(242, 245, 248)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(62, 72, 84)
            } else {
                Color::from_rgb8(216, 222, 229)
            },
            width: 1.0,
            radius: 12.0.into(),
        },
        ..Default::default()
    }
}

fn blue_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(26, 46, 68)
            } else {
                Color::from_rgb8(232, 243, 255)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(76, 138, 206)
            } else {
                Color::from_rgb8(152, 192, 236)
            },
            width: 1.0,
            radius: 12.0.into(),
        },
        ..Default::default()
    }
}

fn amber_pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let p = theme.palette();
    let surface = if dark { p.background } else { Color::WHITE };
    container::Style {
        background: Some(mix_color(surface, p.warning, if dark { 0.22 } else { 0.16 }).into()),
        border: Border {
            color: mix_color(surface, p.warning, if dark { 0.65 } else { 0.55 }),
            width: 1.0,
            radius: 12.0.into(),
        },
        ..Default::default()
    }
}

fn amber_notice_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    let p = theme.palette();
    let surface = if dark { p.background } else { Color::WHITE };
    container::Style {
        background: Some(mix_color(surface, p.warning, if dark { 0.18 } else { 0.11 }).into()),
        border: Border {
            color: mix_color(surface, p.warning, if dark { 0.58 } else { 0.48 }),
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

fn code_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(17, 20, 24)
            } else {
                Color::from_rgb8(245, 247, 250)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(42, 48, 56)
            } else {
                Color::from_rgb8(218, 224, 230)
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

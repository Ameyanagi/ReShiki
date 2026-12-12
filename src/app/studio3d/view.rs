//! Native ReShiki-styled 3D Studio workspace (`view(&Studio) -> Element<Action>`).
//! Built exclusively on ReShiki's own design primitives (`appearance::primary`,
//! `appearance::secondary`, `appearance::outline`, `workspace::control`,
//! `workspace::segment_track`, `workspace::segment`) — calm, zero box-soup,
//! completely decoupled from `App`.
use super::compute::{
    BackendFamily, ComputeResult, ComputeTask, ConvergenceChart, Device, ForceFieldKind, MlipModel,
    XtbMethod, has_frozen_internal, mlip_protocol_preview,
};
use super::icons::{StudioGlyph, StudioIcon};
use super::input::{InputFormat, generate_files, vasp_potcar_order};
use super::structure::{
    AdsorbateKind, AdsorbateSite, CoordMoveMode, ElementGeometry, FragmentCategory, FragmentKind,
    PERIODIC_PICKER_ROWS, Preset, SmartSelectKind, SolventKind,
};
use super::viewport::{RenderStyle, Tool, Viewport};
use super::{
    Action, BuildPalette, CellField, INSPECTOR_SCROLL_ID, InputField, InspectorPage, Studio,
    ViewDirection,
};
use crate::app::mlip::State as MlipState;
use crate::app::workspace::{control, error_text, muted_text, panel, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{
    Space, button, canvas, column, container, mouse_area, row, scrollable, sensor, slider, stack,
    text, text_input, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d::Look;
use reshiki::qc_input::Job as QcJob;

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

fn build_page(studio: &Studio) -> Element<'_, Action> {
    let mut col = column![].spacing(10);

    // 0. Unified Build Fragment card: Element Fragment (hybridization) | Functional Group (substituents).
    let palette_track = segmented_pair_fill(
        (
            "Element",
            studio.build_palette == BuildPalette::Element,
            Action::SetBuildPalette(BuildPalette::Element),
        ),
        (
            "Functional Group",
            studio.build_palette == BuildPalette::FunctionalGroup,
            Action::SetBuildPalette(BuildPalette::FunctionalGroup),
        ),
    );
    let mut build_card = column![palette_track].spacing(7);
    match studio.build_palette {
        BuildPalette::Element => {
            let geom_options = ElementGeometry::options_for(&studio.active_element);
            let geom_track = container(
                row(geom_options.iter().copied().map(|g| {
                    let active = studio.active_geometry == g;
                    let btn = button(text(g.short_label()).size(11).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([4, 4])
                        .style(segment(active))
                        .on_press(Action::SetElementGeometry(g));
                    studio_hint(btn, g.full_label(), tooltip::Position::Top)
                }))
                .spacing(2),
            )
            .width(Length::Fill)
            .padding(2)
            .style(segment_track);
            let free_preview = studio
                .active_geometry
                .fragment_preview(&studio.active_element, false);
            let attach_preview = studio
                .active_geometry
                .fragment_preview(&studio.active_element, true);
            build_card = build_card
                .push(
                    row![
                        text(format!(
                            "{} · {free_preview} / {attach_preview}",
                            studio.active_element
                        ))
                        .size(12.5)
                        .font(Font {
                            weight: iced::font::Weight::Semibold,
                            ..Font::with_name(reshiki::style::ui_font_family())
                        }),
                        Space::new().width(Length::Fill),
                        button(text("Add valence (+H)").size(10.5))
                            .padding([3, 7])
                            .style(control(studio.tool == Tool::AddValence))
                            .on_press(Action::SetTool(Tool::AddValence)),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(geom_track)
                .push(
                    text("Click H to substitute, click atom to attach (Alt+click replaces), or click empty space.")
                        .size(10.5)
                        .style(muted_text),
                );
        }
        BuildPalette::FunctionalGroup => {
            let cat_track = container(
                row(FragmentCategory::ALL.into_iter().map(|cat| {
                    button(text(cat.label()).size(10.5).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([3, 4])
                        .style(segment(studio.fragment_category == cat))
                        .on_press(Action::SelectFragmentCategory(cat))
                        .into()
                }))
                .spacing(2),
            )
            .width(Length::Fill)
            .padding(2)
            .style(segment_track);
            let mut tray = column![].spacing(2);
            for chunk in FragmentKind::for_category(studio.fragment_category).chunks(3) {
                let mut r = row![].spacing(2);
                for &kind in chunk {
                    let active = studio.active_fragment == kind;
                    let btn = button(text(kind.label()).size(11.5).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([5, 4])
                        .style(segment(active))
                        .on_press(Action::SelectFragmentKind(kind));
                    r = r.push(studio_hint(btn, kind.full_label(), tooltip::Position::Top));
                }
                tray = tray.push(r);
            }
            build_card = build_card
                .push(cat_track)
                .push(
                    text(studio.active_fragment.full_label())
                        .size(12)
                        .font(Font {
                            weight: iced::font::Weight::Semibold,
                            ..Font::with_name(reshiki::style::ui_font_family())
                        }),
                )
                .push(
                    container(tray)
                        .width(Length::Fill)
                        .padding(3)
                        .style(segment_track),
                );
            if studio.selection.len() == 1
                && let Some(&idx) = studio.selection.first()
                && let Some(atom) = studio.structure.atoms.get(idx)
            {
                let can_attach = studio.structure.can_attach_fragment_to(idx);
                let action_label = if !can_attach {
                    format!("{} #{} saturated (no free valence)", atom.element, idx + 1)
                } else if atom.element == "H" {
                    format!(
                        "Replace H #{} with {}",
                        idx + 1,
                        studio.active_fragment.label()
                    )
                } else {
                    format!(
                        "Attach {} to {} #{}",
                        studio.active_fragment.label(),
                        atom.element,
                        idx + 1
                    )
                };
                build_card = build_card.push(
                    button(text(action_label).size(11.5).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(secondary)
                        .on_press_maybe(
                            can_attach.then_some(Action::AttachActiveFragmentToSelected),
                        ),
                );
            }
            build_card = build_card.push(
                text("Click any H to substitute, click a heavy atom to attach, or click empty space to place.")
                    .size(10.5)
                    .style(muted_text),
            );
        }
    }
    let mut build_fragment_section = Some(section_card("Build Fragment", build_card.into()));
    let prioritize_coord_editor = studio.selection.len() >= 2 || studio.tool == Tool::Measure;
    if !prioritize_coord_editor && let Some(sec) = build_fragment_section.take() {
        col = col.push(sec);
    }

    // 1. Selection & Internal Coordinates card (GaussView-style Bond / Angle / Dihedral editor).
    let mut sel_col = column![].spacing(8);
    if studio.selection.is_empty() {
        sel_col = sel_col.push(
            text("Shift+click (or use Measure tool) to pick 2 atoms for bond length, 3 for angle, or 4 for dihedral.")
                .size(11.5)
                .style(muted_text),
        );
    } else if studio.selection.len() == 1
        && let Some(&idx) = studio.selection.first()
        && let Some(atom) = studio.structure.atoms.get(idx)
    {
        let status_badge = container(
            text(if atom.frozen { "Frozen" } else { "Free" })
                .size(10.5)
                .wrapping(text::Wrapping::None),
        )
        .padding([2, 8])
        .style(if atom.frozen {
            blue_pill_surface
        } else {
            neutral_pill_surface
        });

        sel_col = sel_col.push(
            row![
                text(format!("{} #{}", atom.element, idx + 1))
                    .size(13)
                    .font(Font {
                        weight: iced::font::Weight::Semibold,
                        ..Font::with_name(reshiki::style::ui_font_family())
                    }),
                Space::new().width(Length::Fill),
                status_badge,
            ]
            .align_y(Alignment::Center),
        );
        if let Some(cn) = studio.structure.atom_coordination_summary(idx) {
            sel_col = sel_col.push(text(cn).size(10.5).style(muted_text));
        }

        // Directly editable Cartesian XYZ inputs (Å)
        sel_col = sel_col.push(
            row![
                coord_input("X (Å)", &studio.atom_coord_inputs[0], |v| {
                    Action::SetAtomCoord(0, v)
                }),
                coord_input("Y (Å)", &studio.atom_coord_inputs[1], |v| {
                    Action::SetAtomCoord(1, v)
                }),
                coord_input("Z (Å)", &studio.atom_coord_inputs[2], |v| {
                    Action::SetAtomCoord(2, v)
                }),
                column![
                    text(" ").size(10),
                    button(text("Set").size(11.5).center())
                        .padding([5, 10])
                        .style(secondary)
                        .on_press(Action::ApplyAtomCoords),
                ]
                .spacing(3),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        );
        if let Some(cell) = &studio.structure.cell
            && let Some(f) = cell.fractional(atom.xyz)
        {
            sel_col = sel_col.push(
                text(format!("Frac: ({:.4}, {:.4}, {:.4})", f[0], f[1], f[2]))
                    .size(11)
                    .font(Font::MONOSPACE)
                    .style(muted_text),
            );
        }

        // 6×2 element tray using unified segment controls.
        sel_col = sel_col.push(text("Substitute element").size(10.5).style(muted_text));
        let mut el_tray = column![].spacing(2);
        for row_syms in [
            ["C", "N", "O", "H", "S", "P"].as_slice(),
            ["F", "Cl", "Si", "Ti", "Fe", "Pt"].as_slice(),
        ] {
            let mut r = row![].spacing(2);
            for &sym in row_syms {
                r = r.push(
                    button(text(sym).size(11.5).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([4, 2])
                        .style(segment(atom.element == sym))
                        .on_press(Action::SubstituteSelected(sym.into())),
                );
            }
            el_tray = el_tray.push(r);
        }
        sel_col = sel_col.push(
            container(el_tray)
                .width(Length::Fill)
                .padding(3)
                .style(segment_track),
        );

        // Unified segmented nudge-step selector and borderless axis nudge bar.
        let step = studio.nudge_step;
        let step_track = container(
            row([0.10_f64, 0.25_f64, 0.50_f64].into_iter().map(|s| {
                let active = (step - s).abs() < 0.01;
                button(text(format!("{s:.2} Å")).size(10.5).center())
                    .padding([3, 7])
                    .style(segment(active))
                    .on_press(Action::SetNudgeStep(s))
                    .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track);

        sel_col = sel_col.push(
            row![
                text("Nudge step").size(10.5).style(muted_text),
                Space::new().width(Length::Fill),
                step_track,
            ]
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            container(
                row![
                    nudge_btn("−x", [-step, 0.0, 0.0]),
                    nudge_btn("+x", [step, 0.0, 0.0]),
                    nudge_btn("−y", [0.0, -step, 0.0]),
                    nudge_btn("+y", [0.0, step, 0.0]),
                    nudge_btn("−z", [0.0, 0.0, -step]),
                    nudge_btn("+z", [0.0, 0.0, step]),
                ]
                .spacing(2),
            )
            .width(Length::Fill)
            .padding(2)
            .style(segment_track),
        );

        // Per-atom formal charge, magnetic moment (VASP MAGMOM), isotope (Gaussian Iso=), & chiral inversion.
        let q = atom.charge;
        let q_capsule = container(
            row![
                button(text("−").size(11).center())
                    .width(22)
                    .padding([3, 0])
                    .style(control(false))
                    .on_press_maybe((q > -4).then_some(Action::SetAtomCharge(q - 1))),
                text(if q == 0 { "0".into() } else { format!("{q:+}") })
                    .size(11)
                    .font(Font::MONOSPACE)
                    .width(24)
                    .center(),
                button(text("+").size(11).center())
                    .width(22)
                    .padding([3, 0])
                    .style(control(false))
                    .on_press_maybe((q < 4).then_some(Action::SetAtomCharge(q + 1))),
            ]
            .align_y(Alignment::Center),
        )
        .padding([1, 2])
        .style(stepper_capsule);
        sel_col = sel_col.push(
            row![
                column![text("Charge").size(10).style(muted_text), q_capsule].spacing(3),
                labeled_input(
                    "Spin (μB)",
                    &studio.atom_magmom_input,
                    Action::SetAtomMagmomInput
                ),
                labeled_input(
                    "Isotope",
                    &studio.atom_isotope_input,
                    Action::SetAtomIsotopeInput
                ),
                column![
                    text(" ").size(10),
                    button(text("Set").size(11))
                        .padding([5, 8])
                        .style(secondary)
                        .on_press(Action::ApplyAtomProperties),
                ]
                .spacing(3),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        );
        if studio.structure.is_tetrahedral_stereocenter(idx) {
            sel_col = sel_col.push(
                button(
                    text("Invert stereocenter (R/S)")
                        .size(11.5)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::InvertStereocenter),
            );
        }
    } else if studio.selection.len() == 2
        && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
        && let Some(dist) = studio.structure.measure_distance(a, b)
    {
        let el_a = studio
            .structure
            .atoms
            .get(a)
            .map_or("?", |x| x.element.as_str());
        let el_b = studio
            .structure
            .atoms
            .get(b)
            .map_or("?", |x| x.element.as_str());
        sel_col = sel_col.push(
            row![
                text(format!("Bond {el_a} #{} – {el_b} #{}", a + 1, b + 1)).size(12),
                Space::new().width(Length::Fill),
                text(format!("{dist:.3} Å")).size(12).font(Font::MONOSPACE),
                studio_hint(
                    button(text("Swap").size(10))
                        .padding([2, 6])
                        .style(control(false))
                        .on_press(Action::ReverseSelection),
                    "Reverse atom pick order",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(
                0.70_f32..=4.50_f32,
                (dist as f32).clamp(0.70, 4.50),
                Action::SlideBondLength,
            )
            .step(0.01_f32)
            .on_release(Action::EndSliderDrag),
        );
        let bond_order_bar = container(
            row![
                button(text("1").size(11).center())
                    .width(26)
                    .padding([4, 0])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(1)),
                button(text("2").size(11).center())
                    .width(26)
                    .padding([4, 0])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(2)),
                button(text("3").size(11).center())
                    .width(26)
                    .padding([4, 0])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(3)),
                button(text("×").size(11).center())
                    .width(26)
                    .padding([4, 0])
                    .style(control(false))
                    .on_press(Action::RemoveSelectedBond),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(segment_track);

        sel_col = sel_col.push(
            row![
                text_input("Å", &studio.bond_length_input)
                    .on_input(Action::BondLengthInput)
                    .on_submit(Action::ApplyBondLength)
                    .style(crate::appearance::input_style)
                    .width(78)
                    .size(12)
                    .padding(5),
                button(text("Set Å").size(11.5))
                    .padding([5, 10])
                    .style(primary)
                    .on_press(Action::ApplyBondLength),
                Space::new().width(Length::Fill),
                bond_order_bar,
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(coord_end_controls(
            studio,
            format!("{el_a} #{}", a + 1),
            format!("{el_b} #{}", b + 1),
        ));
    } else if studio.selection.len() == 3
        && let (Some(&a), Some(&b), Some(&c)) = (
            studio.selection.first(),
            studio.selection.get(1),
            studio.selection.get(2),
        )
        && let Some(ang) = studio.structure.measure_angle_deg(a, b, c)
    {
        let el_a = studio
            .structure
            .atoms
            .get(a)
            .map_or("?", |x| x.element.as_str());
        let el_c = studio
            .structure
            .atoms
            .get(c)
            .map_or("?", |x| x.element.as_str());
        sel_col = sel_col.push(
            row![
                text(format!("Angle #{}–#{}–#{}", a + 1, b + 1, c + 1)).size(12),
                Space::new().width(Length::Fill),
                text(format!("{ang:.1}°")).size(12).font(Font::MONOSPACE),
                studio_hint(
                    button(text("Swap").size(10))
                        .padding([2, 6])
                        .style(control(false))
                        .on_press(Action::ReverseSelection),
                    "Reverse atom pick order",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(
                15.0_f32..=179.5_f32,
                (ang as f32).clamp(15.0, 179.5),
                Action::SlideBondAngle,
            )
            .step(0.5_f32)
            .on_release(Action::EndSliderDrag),
        );
        sel_col = sel_col.push(
            row![
                text_input("deg", &studio.bond_angle_input)
                    .on_input(Action::BondAngleInput)
                    .on_submit(Action::ApplyBondAngle)
                    .style(crate::appearance::input_style)
                    .width(84)
                    .size(12)
                    .padding(5),
                button(text("Set °").size(11.5))
                    .padding([5, 10])
                    .style(primary)
                    .on_press(Action::ApplyBondAngle),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(coord_end_controls(
            studio,
            format!("{el_a} #{}", a + 1),
            format!("{el_c} #{}", c + 1),
        ));
    } else if studio.selection.len() == 4
        && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
            studio.selection.first(),
            studio.selection.get(1),
            studio.selection.get(2),
            studio.selection.get(3),
        )
        && let Some(dih) = studio.structure.measure_dihedral_deg(a, b, c, d)
    {
        let el_a = studio
            .structure
            .atoms
            .get(a)
            .map_or("?", |x| x.element.as_str());
        let el_d = studio
            .structure
            .atoms
            .get(d)
            .map_or("?", |x| x.element.as_str());
        let el_b = studio
            .structure
            .atoms
            .get(b)
            .map_or("?", |x| x.element.as_str());
        let el_c = studio
            .structure
            .atoms
            .get(c)
            .map_or("?", |x| x.element.as_str());
        sel_col = sel_col.push(
            row![
                text(format!(
                    "Dihedral {el_a}#{}–{el_b}#{}–{el_c}#{}–{el_d}#{}",
                    a + 1,
                    b + 1,
                    c + 1,
                    d + 1
                ))
                .size(11.5),
                Space::new().width(Length::Fill),
                text(format!("{dih:+.1}°")).size(12).font(Font::MONOSPACE),
                studio_hint(
                    button(text("Swap").size(10))
                        .padding([2, 6])
                        .style(control(false))
                        .on_press(Action::ReverseSelection),
                    "Reverse atom pick order",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(
                -180.0_f32..=180.0_f32,
                (dih as f32).clamp(-180.0, 180.0),
                Action::SlideDihedral,
            )
            .step(1.0_f32)
            .on_release(Action::EndSliderDrag),
        );
        sel_col = sel_col.push(
            row![
                text_input("deg", &studio.dihedral_input)
                    .on_input(Action::DihedralInput)
                    .on_submit(Action::ApplyDihedral)
                    .style(crate::appearance::input_style)
                    .width(84)
                    .size(12)
                    .padding(5),
                button(text("Set °").size(11.5))
                    .padding([5, 10])
                    .style(primary)
                    .on_press(Action::ApplyDihedral),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(coord_end_controls(
            studio,
            format!("{el_a} #{}", a + 1),
            format!("{el_d} #{}", d + 1),
        ));
    }

    if (2..=4).contains(&studio.selection.len()) {
        let relax_active = studio.relax_after_edit;
        let relax_now_btn = if studio.clean_running {
            button(text("Cancel").size(11).width(Length::Fill).center())
                .width(Length::Fill)
                .padding([5, 6])
                .style(destructive_button)
                .on_press(Action::CancelClean)
        } else {
            button(text("Relax now").size(11).width(Length::Fill).center())
                .width(Length::Fill)
                .padding([5, 6])
                .style(secondary)
                .on_press(Action::RelaxNow)
        };
        sel_col = sel_col.push(
            row![
                studio_hint(
                    button(
                        text(if relax_active {
                            "Relax after edit: On"
                        } else {
                            "Relax after edit"
                        })
                        .size(11)
                        .width(Length::Fill)
                        .center(),
                    )
                    .width(Length::Fill)
                    .padding([5, 6])
                    .style(move |theme, status| {
                        if relax_active {
                            control(true)(theme, status)
                        } else {
                            secondary(theme, status)
                        }
                    })
                    .on_press(Action::ToggleRelaxAfterEdit),
                    "After editing, relax surrounding atoms while holding this coordinate, frozen coordinates and frozen atoms",
                    tooltip::Position::Top,
                ),
                studio_hint(
                    relax_now_btn,
                    "Relax now while holding this coordinate, frozen coordinates and frozen atoms",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(5),
        );

        let is_coord_frozen = studio
            .structure
            .constraints
            .iter()
            .any(|c| c.atoms == studio.selection && c.scan.is_none());
        let (coord_kind, unit) = match studio.selection.len() {
            2 => ("bond", "Å"),
            3 => ("angle", "°"),
            _ => ("dihedral", "°"),
        };
        let freeze_lbl = if is_coord_frozen {
            format!("Unfreeze {coord_kind}")
        } else {
            format!("Freeze {coord_kind}")
        };
        sel_col = sel_col.push(
            row![
                column![
                    text("Constraint").size(10).style(muted_text),
                    button(text(freeze_lbl).size(11))
                        .padding([5, 8])
                        .style(move |theme, status| {
                            if is_coord_frozen {
                                control(true)(theme, status)
                            } else {
                                secondary(theme, status)
                            }
                        })
                        .on_press(Action::ToggleInternalFreeze),
                ]
                .spacing(3),
                column![
                    text("Steps").size(10).style(muted_text),
                    text_input("10", &studio.scan_steps_input)
                        .on_input(Action::SetScanStepsInput)
                        .style(crate::appearance::input_style)
                        .width(44)
                        .size(11)
                        .padding(4),
                ]
                .spacing(3),
                column![
                    text(format!("Step ({unit})")).size(10).style(muted_text),
                    text_input(unit, &studio.scan_step_size_input)
                        .on_input(Action::SetScanStepSizeInput)
                        .style(crate::appearance::input_style)
                        .width(54)
                        .size(11)
                        .padding(4),
                ]
                .spacing(3),
                column![
                    text(" ").size(10),
                    button(text("Add scan").size(11).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([5, 6])
                        .style(secondary)
                        .on_press(Action::AddInternalScan),
                ]
                .width(Length::Fill)
                .spacing(3),
            ]
            .spacing(4)
            .align_y(Alignment::End),
        );
    }

    if !studio.structure.constraints.is_empty() {
        let mut crow = column![
            text("Active QC constraints / scans")
                .size(10)
                .style(muted_text)
        ]
        .spacing(3);
        for (ci, c) in studio.structure.constraints.iter().enumerate() {
            let tag = match c.atoms.len() {
                2 => "B",
                3 => "A",
                4 => "D",
                _ => "?",
            };
            let ids: Vec<String> = c.atoms.iter().map(|i| (i + 1).to_string()).collect();
            let desc = match c.scan {
                Some((n, step)) => format!("{tag} {} · Scan {n} × {step:+.3}", ids.join("–")),
                None => format!("{tag} {} · Frozen", ids.join("–")),
            };
            let constraint_row = row![
                text(desc)
                    .size(10.5)
                    .font(Font::MONOSPACE)
                    .width(Length::Fill),
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            #[cfg(not(target_arch = "wasm32"))]
            let constraint_row = if c.scan.is_some() {
                constraint_row.push(run_scan_button(
                    ci,
                    "Run scan".into(),
                    studio.compute_running,
                ))
            } else {
                constraint_row
            };
            crow = crow.push(
                constraint_row.push(
                    button(text("×").size(11))
                        .padding([1, 6])
                        .style(control(false))
                        .on_press(Action::RemoveInternalConstraint(ci)),
                ),
            );
        }
        sel_col = sel_col.push(
            container(crow)
                .width(Length::Fill)
                .padding([5, 7])
                .style(notice_surface),
        );
    }

    if studio.selection.len() >= 2 {
        sel_col = sel_col.push(
            row![
                text("Rotate ±15°").size(10.5).style(muted_text),
                Space::new().width(Length::Fill),
                container(
                    row![
                        rot_btn("−x", [1.0, 0.0, 0.0], -15.0),
                        rot_btn("+x", [1.0, 0.0, 0.0], 15.0),
                        rot_btn("−y", [0.0, 1.0, 0.0], -15.0),
                        rot_btn("+y", [0.0, 1.0, 0.0], 15.0),
                        rot_btn("−z", [0.0, 0.0, 1.0], -15.0),
                        rot_btn("+z", [0.0, 0.0, 1.0], 15.0),
                    ]
                    .spacing(2),
                )
                .padding(2)
                .style(segment_track),
            ]
            .align_y(Alignment::Center),
        );
    }

    if !studio.selection.is_empty() {
        let smart_btn = |kind: SmartSelectKind| {
            button(text(kind.label()).size(10.5).width(Length::Fill).center())
                .width(Length::Fill)
                .padding([4, 3])
                .style(secondary)
                .on_press(Action::SmartSelect(kind))
        };
        let mut smart_block = column![
            text("Smart select").size(10).style(muted_text),
            row![
                smart_btn(SmartSelectKind::Group),
                if studio.structure.has_metals() {
                    smart_btn(SmartSelectKind::Ligand)
                } else {
                    smart_btn(SmartSelectKind::Ring)
                },
                smart_btn(SmartSelectKind::Molecule),
                smart_btn(SmartSelectKind::SameElement),
            ]
            .spacing(4),
        ]
        .spacing(4);
        if studio.structure.is_slab() {
            smart_block = smart_block.push(
                row![
                    smart_btn(SmartSelectKind::Layer),
                    smart_btn(SmartSelectKind::LayersBelow),
                    smart_btn(SmartSelectKind::Adsorbate),
                ]
                .spacing(4),
            );
        }
        smart_block = smart_block.push(
            row![
                smart_btn(SmartSelectKind::Grow),
                smart_btn(SmartSelectKind::Shrink),
                smart_btn(SmartSelectKind::Invert),
            ]
            .spacing(4),
        );
        sel_col = sel_col.push(smart_block);

        let any_unfrozen = studio
            .selection
            .iter()
            .any(|&i| studio.structure.atoms.get(i).is_some_and(|a| !a.frozen));
        let freeze_atom_lbl = if studio.selection.len() == 1 {
            if any_unfrozen {
                "Freeze atom"
            } else {
                "Unfreeze atom"
            }
        } else if any_unfrozen {
            "Freeze atoms"
        } else {
            "Unfreeze"
        };
        sel_col = sel_col.push(
            row![
                button(
                    text(freeze_atom_lbl)
                        .size(11.5)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([6, 4])
                .style(secondary)
                .on_press(Action::ToggleFreezeSelected),
                button(text("Duplicate").size(11.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([6, 4])
                    .style(secondary)
                    .on_press(Action::DuplicateSelected),
                button(text("Deselect").size(11.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([6, 4])
                    .style(secondary)
                    .on_press(Action::ClearSelection),
                button(text("Delete").size(11.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([6, 4])
                    .style(destructive_button)
                    .on_press(Action::DeleteSelected),
            ]
            .spacing(4),
        );
    }
    let sel_title = if studio.selection.len() >= 2 {
        "Selection & Internal Coordinates"
    } else {
        "Selection"
    };
    col = col.push(section_card(sel_title, sel_col.into()));
    if let Some(sec) = build_fragment_section.take() {
        col = col.push(sec);
    }

    // 2. Uniform 3×2 Structure Actions grid (inapplicable actions cleanly disabled on empty/periodic).
    let has_atoms = !studio.structure.atoms.is_empty();
    let can_sym = studio.structure.cell.is_none() && studio.structure.atoms.len() > 1;
    let sym_label = if can_sym {
        format!("Symmetrize ({})", studio.structure.detect_point_group(0.25))
    } else {
        "Symmetrize".into()
    };
    let clean_btn = if studio.clean_running {
        studio_hint(
            button(text("Cancel clean").size(11.5).width(Length::Fill).center())
                .width(Length::Fill)
                .padding([6, 4])
                .style(destructive_button)
                .on_press(Action::CancelClean),
            "Cancel running MLIP/FF geometry cleanup",
            tooltip::Position::Top,
        )
    } else {
        studio_hint(
            button(text("Clean").size(11.5).width(Length::Fill).center())
                .width(Length::Fill)
                .padding([6, 4])
                .style(secondary)
                .on_press_maybe(has_atoms.then_some(Action::QuickCleanGeometry)),
            "Clean geometry with the best available engine while preserving frozen atoms and internal coordinates",
            tooltip::Position::Top,
        )
    };
    let row1 = row![
        clean_btn,
        button(text("+H").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::AddHydrogens)),
        button(text("−H").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::RemoveHydrogens)),
    ]
    .spacing(5);
    let row2 = row![
        button(text("Auto-bond").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::DetectBonds)),
        button(text("Center").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::CenterStructure)),
        button(text(sym_label).size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press_maybe(can_sym.then_some(Action::SymmetrizeStructure)),
    ]
    .spacing(5);
    col = col.push(section_card(
        "Structure Actions",
        column![row1, row2].spacing(5).into(),
    ));

    // 4. Inline Atoms Table inside the single inspector scroll container.
    let has_cell = studio.structure.cell.is_some();
    let frac_mode = studio.atom_table_fractional && has_cell;
    let mut table_controls = row![
        text_input("Filter element or #…", &studio.atom_filter)
            .on_input(Action::SetAtomFilter)
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5)
            .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if has_cell {
        table_controls = table_controls.push(segmented_pair(
            ("Å", !frac_mode, Action::SetAtomTableFractional(false)),
            ("Frac", frac_mode, Action::SetAtomTableFractional(true)),
            86.0,
        ));
    }

    let hdr_labels = if frac_mode {
        ("u", "v", "w")
    } else {
        ("X (Å)", "Y (Å)", "Z (Å)")
    };
    let table_header = row![
        text("#").size(10).style(muted_text).width(24),
        text("El").size(10).style(muted_text).width(26),
        text(hdr_labels.0).size(10).style(muted_text).width(62),
        text(hdr_labels.1).size(10).style(muted_text).width(62),
        text(hdr_labels.2).size(10).style(muted_text).width(62),
        text("Fix").size(10).style(muted_text).width(24),
    ]
    .spacing(4);

    let filter = studio.atom_filter.trim().to_ascii_lowercase();
    let matching: Vec<(usize, &super::structure::Atom3)> = studio
        .structure
        .atoms
        .iter()
        .enumerate()
        .filter(|(idx, atom)| {
            if filter.is_empty() {
                return true;
            }
            let idx_str = (idx + 1).to_string();
            atom.element.to_ascii_lowercase().contains(&filter) || idx_str.contains(&filter)
        })
        .collect();
    let total_matching = matching.len();
    let limit = if studio.show_all_atoms || !filter.is_empty() {
        total_matching
    } else {
        8.min(total_matching)
    };

    let mut rows = column![].spacing(2);
    for &(idx, atom) in matching.iter().take(limit) {
        let coords = if frac_mode
            && let Some(cell) = &studio.structure.cell
            && let Some(f) = cell.fractional(atom.xyz)
        {
            f
        } else {
            atom.xyz
        };
        let z0 = |v: f64| if v.abs() < 0.005 { 0.0 } else { v };
        let selected = studio.selection.contains(&idx);
        rows = rows.push(
            button(
                row![
                    text((idx + 1).to_string())
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .width(24),
                    text(&atom.element)
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .width(26),
                    text(format!("{:6.2}", z0(coords[0])))
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(62),
                    text(format!("{:6.2}", z0(coords[1])))
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(62),
                    text(format!("{:6.2}", z0(coords[2])))
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(62),
                    text(if atom.frozen { "F" } else { "·" })
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .width(24),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding([3, 4])
            .style(control(selected))
            .on_press(Action::SelectAtomFromList(idx)),
        );
    }

    let mut atom_card = column![table_controls, table_header, rows].spacing(6);
    if filter.is_empty() && total_matching > 8 {
        atom_card = atom_card.push(
            button(
                text(if studio.show_all_atoms {
                    "Show fewer atoms".to_owned()
                } else {
                    format!("Show all {total_matching} atoms")
                })
                .size(11.5)
                .width(Length::Fill)
                .center(),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(control(false))
            .on_press(Action::ToggleShowAllAtoms),
        );
    }
    if !studio.structure.atoms.is_empty() {
        col = col.push(section_card("Atoms Table", atom_card.into()));
    }

    col.into()
}

/// GaussView-style endpoint movement controls (`Fixed | Group | Atom`) for Bond / Angle / Dihedral editing.
fn coord_end_controls<'a>(
    studio: &'a Studio,
    end1_label: String,
    end2_label: String,
) -> Element<'a, Action> {
    let mode_row = |label: String,
                    active: CoordMoveMode,
                    on_pick: fn(CoordMoveMode) -> Action|
     -> Element<'a, Action> {
        let track = container(
            row(CoordMoveMode::ALL.into_iter().map(|m| {
                let tip = match m {
                    CoordMoveMode::Fixed => "Keep this end fixed in space",
                    CoordMoveMode::Group => "Move this atom together with its attached substituent",
                    CoordMoveMode::Atom => "Move only this single atom",
                };
                let btn = button(text(m.label()).size(10.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([3, 4])
                    .style(segment(active == m))
                    .on_press(on_pick(m));
                studio_hint(btn, tip, tooltip::Position::Top)
            }))
            .spacing(2),
        )
        .width(Length::Fill)
        .padding(2)
        .style(segment_track);
        row![
            text(label)
                .size(10.5)
                .font(Font::MONOSPACE)
                .style(muted_text)
                .width(64),
            track,
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    };

    column![
        mode_row(end1_label, studio.coord_end1_mode, Action::SetCoordEnd1Mode),
        mode_row(end2_label, studio.coord_end2_mode, Action::SetCoordEnd2Mode),
    ]
    .spacing(4)
    .into()
}

fn cell_page(studio: &Studio) -> Element<'_, Action> {
    let mut col = column![].spacing(10);

    if let Some(cell) = &studio.structure.cell {
        let density = if studio.structure.is_slab() {
            "— (slab)".into()
        } else {
            studio
                .structure
                .density_g_cm3()
                .map_or_else(|| "—".into(), |d| format!("{d:.2} g/cm³"))
        };
        let sg = studio.structure.space_group.as_deref().unwrap_or("P1");
        let sys = studio.structure.crystal_system().unwrap_or("Triclinic");
        let sym_text = if sg == sys || sg.contains("slab") || sg == "Interface" {
            format!("{sg} · {sys}")
        } else {
            format!("{sg} ({sys})")
        };

        let stat_strip = container(
            row![
                stat_cell("System", sym_text),
                stat_cell("Volume", format!("{:.1} Å³", cell.volume())),
                stat_cell("Density", density),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding([7, 9])
        .style(notice_surface);

        let lattice_card = column![
            row![
                labeled_input("a (Å)", &studio.cell_inputs[0], |v| {
                    Action::CellField(CellField::A, v)
                }),
                labeled_input("b (Å)", &studio.cell_inputs[1], |v| {
                    Action::CellField(CellField::B, v)
                }),
                labeled_input("c (Å)", &studio.cell_inputs[2], |v| {
                    Action::CellField(CellField::C, v)
                }),
            ]
            .spacing(6),
            row![
                labeled_input("α (°)", &studio.cell_inputs[3], |v| {
                    Action::CellField(CellField::Alpha, v)
                }),
                labeled_input("β (°)", &studio.cell_inputs[4], |v| {
                    Action::CellField(CellField::Beta, v)
                }),
                labeled_input("γ (°)", &studio.cell_inputs[5], |v| {
                    Action::CellField(CellField::Gamma, v)
                }),
            ]
            .spacing(6),
            row![
                button(text("Apply cell").size(12).width(Length::Fill).center(),)
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::ApplyCellParameters),
                studio_hint(
                    button(text("Reduce").size(12))
                        .padding([6, 9])
                        .style(secondary)
                        .on_press(Action::ReduceCellMinkowski),
                    "Minkowski lattice reduction (det = +1) and wrap atoms into reduced cell",
                    tooltip::Position::Top,
                ),
                button(text("Cell").size(12))
                    .padding([6, 9])
                    .style(control(studio.show_cell))
                    .on_press(Action::ToggleShowCell),
            ]
            .spacing(5),
            stat_strip,
        ]
        .spacing(8);
        col = col.push(section_card("Unit Cell Lattice", lattice_card.into()));

        let rep = studio.repeat;
        let factor = usize::from(rep[0]) * usize::from(rep[1]) * usize::from(rep[2]);
        let baked_atoms = studio.structure.atoms.len().saturating_mul(factor);
        let supercell_card = column![
            row![
                repeat_stepper("na", 0, rep[0]),
                repeat_stepper("nb", 1, rep[1]),
                repeat_stepper("nc", 2, rep[2]),
            ]
            .spacing(8),
            row![
                text("Ghost copy opacity").size(11).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{:.0}%", studio.copy_opacity * 100.0)).size(11),
            ],
            slider(
                0.05_f32..=0.80_f32,
                studio.copy_opacity,
                Action::SetCopyOpacity
            )
            .step(0.01_f32)
            .on_release(Action::EndSliderDrag),
            text(format!(
                "Preview: {}×{}×{} ({baked_atoms} atoms when baked)",
                rep[0], rep[1], rep[2]
            ))
            .size(11)
            .style(muted_text),
            row![
                button(text("Reset 1×1×1").size(12))
                    .padding([6, 10])
                    .style(secondary)
                    .on_press_maybe((rep != [1, 1, 1]).then_some(Action::ResetRepeat)),
                button(text("Bake supercell").size(12).width(Length::Fill).center(),)
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(primary)
                    .on_press_maybe((factor > 1).then_some(Action::BakeSupercell)),
            ]
            .spacing(6),
        ]
        .spacing(8);
        col = col.push(section_card("Supercell Builder", supercell_card.into()));

        // Distinct crystallographic Miller presets: cubic uses (211) instead of duplicate (001).
        let is_slab = studio.structure.is_slab();
        let cur_hkl = (
            studio.miller_inputs[0].trim().parse::<i32>().ok(),
            studio.miller_inputs[1].trim().parse::<i32>().ok(),
            studio.miller_inputs[2].trim().parse::<i32>().ok(),
        );
        let presets_hkl = if studio.structure.is_cubic() {
            [
                ("(100)", 1, 0, 0),
                ("(110)", 1, 1, 0),
                ("(111)", 1, 1, 1),
                ("(211)", 2, 1, 1),
            ]
        } else {
            [
                ("(100)", 1, 0, 0),
                ("(110)", 1, 1, 0),
                ("(111)", 1, 1, 1),
                ("(001)", 0, 0, 1),
            ]
        };
        let miller_track = container(
            row(presets_hkl.into_iter().map(|(lbl, h, k, l)| {
                let active = !is_slab && cur_hkl == (Some(h), Some(k), Some(l));
                button(text(lbl).size(11).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(segment(active))
                    .on_press_maybe((!is_slab).then_some(Action::SetMillerPreset(h, k, l)))
                    .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track);

        let slab_subtitle = if is_slab {
            "Already a slab — cleave from a bulk crystal".to_owned()
        } else if let (Some(h), Some(k), Some(l)) = cur_hkl
            && let Some(d_hkl) = studio.structure.miller_d_spacing(h, k, l)
        {
            let layers = studio
                .slab_layers_input
                .trim()
                .parse::<u8>()
                .unwrap_or(3)
                .clamp(1, 12);
            format!(
                "Miller plane (h k l) · d = {d_hkl:.2} Å · slab {:.1} Å",
                d_hkl * f64::from(layers)
            )
        } else {
            "Miller plane (h k l)".to_owned()
        };

        let miller_inputs_row: Element<'_, Action> = if is_slab {
            row![labeled_input(
                "Vac Å",
                &studio.vacuum_input,
                Action::SetVacuumInput
            ),]
            .spacing(5)
            .into()
        } else {
            row![
                labeled_input("h", &studio.miller_inputs[0], |v| Action::SetMiller(0, v)),
                labeled_input("k", &studio.miller_inputs[1], |v| Action::SetMiller(1, v)),
                labeled_input("l", &studio.miller_inputs[2], |v| Action::SetMiller(2, v)),
                labeled_input(
                    "Layers (d)",
                    &studio.slab_layers_input,
                    Action::SetSlabLayers
                ),
                labeled_input("Vac Å", &studio.vacuum_input, Action::SetVacuumInput),
            ]
            .spacing(5)
            .into()
        };
        let slab_card = column![
            text(slab_subtitle).size(10.5).style(muted_text),
            miller_track,
            miller_inputs_row,
            row![
                button(
                    text("Cleave (hkl) slab")
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(secondary)
                .on_press_maybe((!is_slab).then_some(Action::CleaveMillerSlab)),
                button(text("Plane").size(12))
                    .padding([6, 8])
                    .style({
                        let plane_active = studio.show_miller_preview && !is_slab;
                        move |theme, status| {
                            if plane_active {
                                control(true)(theme, status)
                            } else {
                                secondary(theme, status)
                            }
                        }
                    })
                    .on_press_maybe((!is_slab).then_some(Action::ToggleMillerPreview)),
                button(text("Vacuum").size(12))
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::AddVacuumSlab),
                button(text("Wrap").size(12))
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::WrapToCell),
            ]
            .spacing(5),
        ]
        .spacing(8);
        col = col.push(section_card("Surface Slab & Wrapping", slab_card.into()));

        if is_slab {
            let site_track = container(
                row(AdsorbateSite::ALL.into_iter().map(|s| {
                    button(text(s.label()).size(11).width(Length::Fill).center())
                        .width(Length::Fill)
                        .padding([4, 4])
                        .style(segment(studio.adsorbate_site == s))
                        .on_press(Action::SetAdsorbateSite(s))
                        .into()
                }))
                .spacing(2),
            )
            .width(Length::Fill)
            .padding(2)
            .style(segment_track);
            let ads_card = column![
                site_track,
                row![
                    column![
                        text("Adsorbate").size(10.5).style(muted_text),
                        crate::appearance::pick_list(
                            AdsorbateKind::ALL.as_slice(),
                            Some(studio.adsorbate_kind),
                            Action::SetAdsorbateKind,
                        )
                        .width(Length::Fill)
                        .text_size(11.5),
                    ]
                    .spacing(3)
                    .width(Length::FillPortion(2)),
                    labeled_input(
                        "Height (Å)",
                        &studio.adsorbate_height_input,
                        Action::SetAdsorbateHeight
                    ),
                    labeled_input(
                        "Tilt (°)",
                        &studio.adsorbate_tilt_input,
                        Action::SetAdsorbateTilt
                    ),
                ]
                .spacing(5)
                .align_y(Alignment::End),
                row![
                    button(
                        text(format!(
                            "Place {} ({})",
                            studio.adsorbate_kind.label(),
                            studio.adsorbate_site.label()
                        ))
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                    )
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::PlaceAdsorbate),
                    studio_hint(
                        button(
                            text(if studio.show_adsorption_sites {
                                "Sites: On"
                            } else {
                                "Show sites"
                            })
                            .size(11.5)
                            .wrapping(text::Wrapping::None),
                        )
                        .padding([6, 9])
                        .style(move |theme, status| {
                            if studio.show_adsorption_sites {
                                control(true)(theme, status)
                            } else {
                                secondary(theme, status)
                            }
                        })
                        .on_press(Action::ToggleAdsorptionSites),
                        "Enumerate Top / Bridge / Hollow sites on the 3D surface; click any free marker to place adsorbate",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(5),
            ]
            .spacing(7);
            col = col.push(section_card("Surface Adsorbate Placer", ads_card.into()));

            const INTERFACE_PRESETS: [Preset; 5] = [
                Preset::TiO2Rutile,
                Preset::Silicon,
                Preset::NaCl,
                Preset::CsPbI3Perovskite,
                Preset::Pt111Slab,
            ];
            let iface_preview = studio
                .structure
                .preview_interface_with(studio.interface_top_preset);
            let iface_match_note = match &iface_preview {
                Some(m) => text(format!(
                    "Match: {}×{} / {}×{} · {:.2}% strain · {} atoms (bottom substrate frozen)",
                    m.bottom_repeat[0],
                    m.bottom_repeat[1],
                    m.top_repeat[0],
                    m.top_repeat[1],
                    m.strain_percent,
                    m.atom_count
                ))
                .size(10.5)
                .style(muted_text),
                None => text("No supercell match within 8% strain for this pair.")
                    .size(10.5)
                    .style(error_text),
            };
            let iface_card = column![
                row![
                    column![
                        text("Top layer").size(10.5).style(muted_text),
                        crate::appearance::pick_list(
                            INTERFACE_PRESETS.as_slice(),
                            Some(studio.interface_top_preset),
                            Action::SetInterfaceTopPreset,
                        )
                        .width(Length::Fill)
                        .text_size(11.5),
                    ]
                    .spacing(3)
                    .width(Length::FillPortion(3)),
                    labeled_input(
                        "Gap (Å)",
                        &studio.interface_gap_input,
                        Action::SetInterfaceGap,
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::End),
                iface_match_note,
                button(
                    text("Stack strain-matched interface")
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(secondary)
                .on_press_maybe(
                    iface_preview
                        .is_some()
                        .then_some(Action::BuildInterfaceSlab)
                ),
            ]
            .spacing(7);
            col = col.push(section_card("Heterojunction Interface", iface_card.into()));
        }

        // Materials Studio-style Defects, Substitutional Doping & Solvation Box Packer.
        let defects_card = column![
            row![
                labeled_input("From", &studio.dope_from_input, Action::SetDopeFrom),
                labeled_input("To", &studio.dope_to_input, Action::SetDopeTo),
                labeled_input("Count", &studio.dope_count_input, Action::SetDopeCount),
                column![
                    text(" ").size(10),
                    button(text("Dope").size(11.5))
                        .padding([5, 9])
                        .style(secondary)
                        .on_press(Action::ApplyDoping),
                ]
                .spacing(3),
                column![
                    text(" ").size(10),
                    button(text("Vacancy").size(11.5))
                        .padding([5, 8])
                        .style(secondary)
                        .on_press(Action::CreateVacancy),
                ]
                .spacing(3),
            ]
            .spacing(5)
            .align_y(Alignment::End),
            row![
                labeled_input(
                    "Interstitial",
                    &studio.interstitial_element_input,
                    Action::SetInterstitialElement
                ),
                column![
                    text(" ").size(10),
                    button(text("Insert in void").size(11.5))
                        .padding([5, 10])
                        .style(secondary)
                        .on_press(Action::InsertInterstitial),
                ]
                .spacing(3),
            ]
            .spacing(6)
            .align_y(Alignment::End),
            row![
                column![
                    text("Solvent").size(10.5).style(muted_text),
                    crate::appearance::pick_list(
                        SolventKind::ALL.as_slice(),
                        Some(studio.solvent_kind),
                        Action::SetSolventKind,
                    )
                    .width(Length::Fill)
                    .text_size(11.5),
                ]
                .spacing(3)
                .width(Length::FillPortion(2)),
                labeled_input(
                    "Molecules",
                    &studio.solvent_count_input,
                    Action::SetSolventCount
                ),
                column![
                    text(" ").size(10),
                    button(text("Pack box").size(11.5))
                        .padding([5, 10])
                        .style(secondary)
                        .on_press(Action::PackSolvent),
                ]
                .spacing(3),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        ]
        .spacing(8);
        col = col.push(section_card(
            "Defects, Doping & Solvation",
            defects_card.into(),
        ));
    } else {
        let empty = column![
            text("This structure is currently non-periodic (molecular).").size(11.5),
            text("Enable a periodic unit cell box around this molecule, or pick a crystal preset from the top bar.")
                .size(11)
                .style(muted_text),
            button(
                text("Enable periodic unit cell")
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(primary)
            .on_press(Action::SetPeriodic(true)),
        ]
        .spacing(8);
        col = col.push(section_card("Periodic Boundary Conditions", empty.into()));
    }

    col.into()
}

#[cfg(not(target_arch = "wasm32"))]
fn run_scan_button(index: usize, label: String, running: bool) -> Element<'static, Action> {
    button(text(label).size(11))
        .padding([4, 8])
        .style(secondary)
        .on_press_maybe((!running).then_some(Action::RunScan(index)))
        .into()
}

fn vibrational_modes<'a>(studio: &Studio, result: &'a ComputeResult) -> Element<'a, Action> {
    let playable = result
        .modes
        .get(studio.active_mode)
        .is_some_and(|mode| !mode.displacements.is_empty());
    let mut modes = column![].spacing(2);
    for (i, mode) in result.modes.iter().enumerate() {
        let imaginary = mode.freq_cm1 < -10.0;
        let frequency = format!(
            "{:>8.1} cm⁻¹{}",
            mode.freq_cm1,
            if imaginary { " · Imaginary" } else { "" }
        );
        let intensity = mode
            .ir_intensity_km_mol
            .map_or_else(|| "—".into(), |v| format!("{v:.1} km/mol"));
        let entry = row![
            text((i + 1).to_string())
                .width(28)
                .size(11)
                .style(muted_text),
            text(frequency)
                .width(Length::Fill)
                .size(11)
                .style(if imaginary { error_text } else { muted_text }),
            text(intensity).size(11),
        ]
        .align_y(Alignment::Center);
        modes = modes.push(
            button(entry)
                .padding([4, 7])
                .width(Length::Fill)
                .style(control(studio.active_mode == i))
                .on_press(Action::SelectMode(i)),
        );
    }
    let mut content = column![
        row![
            button(
                text(if studio.mode_animating {
                    "Pause"
                } else {
                    "Play"
                })
                .size(11)
            )
            .padding([4, 10])
            .style(primary)
            .on_press_maybe(playable.then_some(Action::ToggleModeAnimation)),
            text("Amplitude").size(11).style(muted_text),
            slider(0.0..=2.0, studio.mode_amplitude, Action::SetModeAmplitude).step(0.05_f32),
            text(format!("{:.2} Å", studio.mode_amplitude)).size(11),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
        scrollable(modes)
            .height((result.modes.len() as f32 * 25.0).min(120.0))
            .style(slim_scrollbar),
    ]
    .spacing(5);
    for (label, value) in [
        ("Zero-point energy", result.zpe_ev),
        ("Enthalpy correction", result.enthalpy_correction_ev),
        ("Gibbs correction", result.gibbs_correction_ev),
    ] {
        if let Some(ev) = value {
            content = content.push(row![
                text(label).size(11).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{ev:.3} eV")).size(11),
            ]);
        }
    }
    content.into()
}

fn compute_page<'a>(
    studio: &'a Studio,
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] mlip: &'a MlipState,
) -> Element<'a, Action> {
    let cfg = &studio.compute;
    let is_periodic = studio.structure.cell.is_some();
    let unavailable = cfg.unavailability_for_structure(&studio.structure, false);
    let local_unavailable = cfg.unavailability_for_structure(&studio.structure, true);

    let mut col = column![].spacing(10);

    let family_track = container(
        row(BackendFamily::ALL.into_iter().map(|fam| {
            button(
                text(fam.label())
                    .size(11.5)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 4])
            .style(segment(cfg.family == fam))
            .on_press(Action::SetBackendFamily(fam))
            .into()
        }))
        .spacing(2),
    )
    .padding(3)
    .style(segment_track);

    // Model and Device pickers on one row.
    let engine_picker: Element<'_, Action> = match cfg.family {
        BackendFamily::Mlip => column![
            row![
                text(if is_periodic {
                    "Periodic MLIP (PBC)"
                } else {
                    "Molecular MLIP"
                })
                .size(10.5)
                .style(muted_text)
                .width(Length::FillPortion(3)),
                text("Device")
                    .size(10.5)
                    .style(muted_text)
                    .width(Length::FillPortion(1)),
            ]
            .spacing(6),
            row![
                crate::appearance::pick_list(
                    MlipModel::options_for(is_periodic),
                    Some(cfg.mlip_model),
                    Action::SetMlipModel,
                )
                .width(Length::FillPortion(3))
                .text_size(12),
                crate::appearance::pick_list(
                    Device::ALL.as_slice(),
                    Some(cfg.device),
                    Action::SetDevice,
                )
                .width(Length::FillPortion(1))
                .text_size(12),
            ]
            .spacing(6),
        ]
        .spacing(3)
        .into(),
        BackendFamily::ForceField => segmented_pair_fill(
            (
                ForceFieldKind::Mmff94s.label(),
                cfg.force_field == ForceFieldKind::Mmff94s,
                Action::SetForceField(ForceFieldKind::Mmff94s),
            ),
            (
                ForceFieldKind::Uff.label(),
                cfg.force_field == ForceFieldKind::Uff,
                Action::SetForceField(ForceFieldKind::Uff),
            ),
        ),
        BackendFamily::Xtb => segmented_pair_fill(
            (
                XtbMethod::Gfn2Xtb.label(),
                cfg.xtb_method == XtbMethod::Gfn2Xtb,
                Action::SetXtbMethod(XtbMethod::Gfn2Xtb),
            ),
            (
                XtbMethod::GfnFf.label(),
                cfg.xtb_method == XtbMethod::GfnFf,
                Action::SetXtbMethod(XtbMethod::GfnFf),
            ),
        ),
    };

    let task_section = column![
        text("Task").size(10.5).style(muted_text),
        container(
            row([
                (ComputeTask::SinglePoint, "Single"),
                (ComputeTask::GeometryOpt, "Opt"),
                (ComputeTask::CellOpt, "Cell"),
                (ComputeTask::MolecularDynamics, "MD"),
                (ComputeTask::Frequencies, "Freq"),
            ]
            .into_iter()
            .map(|(t, short)| {
                button(
                    text(short)
                        .size(11.5)
                        .width(Length::Fill)
                        .center()
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .padding([5, 4])
                .style(segment(cfg.task == t))
                .on_press(Action::SetComputeTask(t))
                .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track),
    ]
    .spacing(3);

    let native_ready = cfg.native_engine_ready(is_periodic);
    let uses_native_preset = cfg.task == ComputeTask::GeometryOpt
        && (has_frozen_internal(&studio.structure)
            || (native_ready && matches!(cfg.family, BackendFamily::Mlip | BackendFamily::Xtb)));

    let mut engine_card = column![family_track, engine_picker, task_section].spacing(7);
    match cfg.task {
        ComputeTask::SinglePoint => {}
        ComputeTask::Frequencies => {
            engine_card = engine_card.push(labeled_input(
                "T (K)",
                &cfg.temp_k_input,
                Action::SetTempInput,
            ));
        }
        ComputeTask::MolecularDynamics => {
            engine_card = engine_card.push(
                row![
                    labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
                    labeled_input("T (K)", &cfg.temp_k_input, Action::SetTempInput),
                ]
                .spacing(6),
            );
        }
        ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
            let params_row = if uses_native_preset {
                let tol_ctrl = column![
                    text("Tolerance (|Fα|)").size(10.5).style(muted_text),
                    segmented_pair_fill(
                        ("Normal", !cfg.native_tight, Action::SetNativeTight(false)),
                        ("Tight", cfg.native_tight, Action::SetNativeTight(true)),
                    ),
                ]
                .spacing(3)
                .width(Length::FillPortion(3));
                row![
                    tol_ctrl,
                    container(labeled_input(
                        "Max steps",
                        &cfg.steps_input,
                        Action::SetStepsInput
                    ))
                    .width(Length::FillPortion(2)),
                ]
                .spacing(6)
                .align_y(Alignment::End)
            } else {
                row![
                    labeled_input("Fmax (eV/Å)", &cfg.fmax_input, Action::SetFmaxInput),
                    labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
                ]
                .spacing(6)
            };
            engine_card = engine_card.push(params_row);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let missing_checkpoint = cfg.family == BackendFamily::Mlip
        && cfg.mlip_model.is_native_mlip()
        && cfg.mlip_model.installed_checkpoint().is_none();
    #[cfg(target_arch = "wasm32")]
    let missing_checkpoint = false;
    #[cfg(not(target_arch = "wasm32"))]
    if missing_checkpoint
        && let Some(entry) = cfg
            .mlip_model
            .catalog_id()
            .and_then(reshiki_mlip::find_catalog)
    {
        if let Some(download) = &mlip.download {
            let description = if download.id == entry.id {
                let total = download.total.max(1);
                let percent = (100.0 * download.received as f64 / total as f64).min(100.0);
                format!("Downloading {} · {percent:.0}%", entry.short_label)
            } else {
                "Another model download is in progress.".into()
            };
            engine_card = engine_card.push(text(description).size(11).style(muted_text));
        } else {
            engine_card = engine_card.push(
                button(
                    text(format!(
                        "Download {} ({} MB)",
                        entry.short_label,
                        entry.size_mb()
                    ))
                    .size(12),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(primary)
                .on_press(Action::DownloadMlip(entry.id.into())),
            );
            if let Some(error) = &mlip.error {
                engine_card = engine_card.push(text(error).size(11).style(error_text));
            }
        }
    }

    if let Some(note) = cfg.native_engine_status(is_periodic)
        && unavailable.is_none()
    {
        engine_card = engine_card.push(
            container(text(note).size(10.5).style(muted_text))
                .width(Length::Fill)
                .padding([5, 8])
                .style(notice_surface),
        );
    }
    if let Some(reason) = unavailable.filter(|reason| *reason != "Model weights required.") {
        engine_card = engine_card.push(text(reason).size(11).style(error_text));
    }
    if cfg.task == ComputeTask::Frequencies
        && unavailable.is_none()
        && studio.structure.frozen_count() > 0
    {
        engine_card = engine_card.push(
            text("Frozen atoms stay fixed during relaxation. If forces remain on them, thermochemistry is withheld. Unfreeze them to relax the whole molecule.")
                .size(11)
                .style(muted_text),
        );
    }
    let has_unapplied_traj = studio
        .compute_result
        .as_ref()
        .is_some_and(|r| r.frames.len() > 1 && r.applied_frame != Some(r.active_frame));
    let worker_ready = cfg.worker_is_available();
    if studio.compute_running {
        engine_card = engine_card.push(
            row![
                button(
                    text(if studio.compute_is_scan {
                        "Running relaxed scan…"
                    } else if native_ready {
                        "Running native engine…"
                    } else if studio.compute_is_worker {
                        "Running worker…"
                    } else {
                        "Running local preview…"
                    })
                    .size(12)
                    .width(Length::Fill)
                    .center(),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(secondary),
                button(text("Cancel").size(12))
                    .padding([7, 12])
                    .style(destructive_button)
                    .on_press(Action::CancelCompute),
            ]
            .spacing(6),
        );
    } else if native_ready {
        let engine_lbl = cfg.target_engine_label(&studio.structure);
        engine_card = engine_card.push(
            button(
                text(format!("Run {engine_lbl} · {}", cfg.task.label()))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(primary)
            .on_press_maybe(unavailable.is_none().then_some(Action::RunCompute)),
        );
    } else if worker_ready {
        engine_card = engine_card.push(
            row![
                button(
                    text(format!(
                        "Run {} · {}",
                        cfg.mlip_model.label(),
                        cfg.task.label()
                    ))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(if has_unapplied_traj {
                    secondary
                } else {
                    primary
                })
                .on_press_maybe(unavailable.is_none().then_some(Action::RunCompute)),
                button(text("Local preview").size(11.5))
                    .padding([7, 9])
                    .style(secondary)
                    .on_press_maybe(
                        local_unavailable
                            .is_none()
                            .then_some(Action::RunLocalPreview)
                    ),
            ]
            .spacing(6),
        );
    } else if !missing_checkpoint && cfg.task != ComputeTask::Frequencies {
        engine_card = engine_card.push(
            button(
                text(format!("Run local preview · {}", cfg.task.label()))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(if has_unapplied_traj {
                secondary
            } else {
                primary
            })
            .on_press_maybe(
                local_unavailable
                    .is_none()
                    .then_some(Action::RunLocalPreview),
            ),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (i, constraint) in studio.structure.constraints.iter().enumerate() {
        if let Some((steps, increment)) = constraint.scan {
            let kind = match constraint.atoms.len() {
                2 => "bond",
                3 => "angle",
                _ => "dihedral",
            };
            let unit = if constraint.atoms.len() == 2 {
                "Å"
            } else {
                "°"
            };
            let atoms = constraint
                .atoms
                .iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join("–");
            let inc_str = if unit == "°" {
                format!("{increment:+.1}°")
            } else {
                format!("{increment:+.2} {unit}")
            };
            engine_card = engine_card.push(run_scan_button(
                i,
                format!("Run scan · {kind} {atoms} · {steps} × {inc_str}"),
                studio.compute_running,
            ));
        }
    }
    col = col.push(section_card("Potential & Task", engine_card.into()));

    if let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
    {
        let max_frame = res.frames.len().saturating_sub(1);
        let final_criterion = res.final_frame().and_then(|f| res.frame_criterion(f));
        let crit_label = if res.uses_projected_force() {
            "max |Fα|"
        } else {
            "Fmax"
        };
        let is_scan = frame.scan_value.is_some();
        let imag_count = res.modes.iter().filter(|m| m.freq_cm1 < -25.0).count();
        let freq_non_stationary = res.non_stationary_frequencies();
        let (banner_title, banner_detail) = if is_scan {
            let title = if res.converged {
                format!("Relaxed PES · {} points", res.frames.len())
            } else {
                format!(
                    "Relaxed PES · {} points · step limit reached",
                    res.frames.len()
                )
            };
            (title, res.executed_backend.clone())
        } else {
            match res.task {
                ComputeTask::Frequencies => {
                    let title = if freq_non_stationary {
                        format!("Local curvature · {} modes", res.modes.len())
                    } else if imag_count > 0 {
                        format!(
                            "Freq / IR · {} modes ({imag_count} imaginary)",
                            res.modes.len()
                        )
                    } else {
                        format!("Freq / IR · {} modes", res.modes.len())
                    };
                    let relaxation = if res.converged {
                        "Relaxation converged"
                    } else {
                        "Relaxation reached the step limit"
                    };
                    let warning = if !freq_non_stationary {
                        ""
                    } else if final_criterion.is_some() {
                        " · Residual forces exceed the full-molecule limit. Thermochemistry withheld."
                    } else {
                        " · Final forces unavailable. Thermochemistry withheld."
                    };
                    let detail = format!("{} · {relaxation}{warning}", res.executed_backend);
                    (title, detail)
                }
                ComputeTask::SinglePoint => (
                    "Single-point completed".to_owned(),
                    match final_criterion {
                        Some(fm) => format!("{} · {crit_label} {fm:.3} eV/Å", res.executed_backend),
                        None => res.executed_backend.clone(),
                    },
                ),
                ComputeTask::MolecularDynamics => {
                    let time_part = res
                        .final_frame()
                        .and_then(|f| f.time_fs)
                        .map(|t| format!(" · {t:.1} fs"))
                        .unwrap_or_default();
                    (
                        format!("Trajectory · {max_frame} steps{time_part}"),
                        res.executed_backend.clone(),
                    )
                }
                ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
                    let fmax_part = match final_criterion {
                        Some(fm) => {
                            let cmp_op = if fm <= res.force_target() { "≤" } else { ">" };
                            format!(
                                " · {crit_label} {fm:.3} {cmp_op} {:.3} eV/Å",
                                res.force_target()
                            )
                        }
                        None => String::new(),
                    };
                    let stress_part = match (
                        res.final_frame().and_then(|f| f.stress_max_gpa),
                        res.smax_target_gpa,
                    ) {
                        (Some(sm), Some(t)) => {
                            let cmp_op = if sm <= t { "≤" } else { ">" };
                            format!(" · σmax {sm:.2} {cmp_op} {t:.2} GPa")
                        }
                        _ => String::new(),
                    };
                    if res.converged {
                        (
                            format!("Converged · {max_frame} steps"),
                            format!("{}{fmax_part}{stress_part}", res.executed_backend),
                        )
                    } else {
                        (
                            format!("Not converged · {max_frame} steps"),
                            format!("{}{fmax_part}{stress_part}", res.executed_backend),
                        )
                    }
                }
            }
        };
        let banner_style = if res.converged && !freq_non_stationary && imag_count == 0 {
            notice_surface
        } else {
            amber_notice_surface
        };
        let frame_tag = if res.active_frame < max_frame {
            format!("frame {}", res.active_frame)
        } else {
            "final".into()
        };
        let fmax_row_label = if res.uses_projected_force() {
            format!("Projected max |Fα| ({frame_tag})")
        } else {
            format!("Max force ({frame_tag})")
        };
        let fmax_display = match res.frame_criterion(frame) {
            Some(fm) => format!("{fm:.3} eV/Å"),
            None => "—".into(),
        };

        let mut res_col = column![
            container(
                column![
                    text(banner_title).size(11.5).font(Font {
                        weight: iced::font::Weight::Semibold,
                        ..Font::with_name(reshiki::style::ui_font_family())
                    }),
                    text(banner_detail).size(10.5).style(muted_text),
                ]
                .spacing(2),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(banner_style),
            row![
                text(format!("ΔE ({frame_tag})"))
                    .size(11.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{:+.3} eV", frame.delta_e_ev))
                    .size(12)
                    .font(Font::MONOSPACE),
            ],
            row![
                text(fmax_row_label).size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(fmax_display).size(12).font(Font::MONOSPACE),
            ],
        ]
        .spacing(5);

        if res.frames.len() >= 2
            && res.active_frame > 0
            && let Some(first) = res.frames.first()
            && let Some(aligned) = reshiki::materials3d::kabsch_align(&frame.coords, &first.coords)
        {
            res_col = res_col.push(row![
                text("RMSD vs start").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!(
                    "{:.3} Å (max {:.2} Å)",
                    aligned.rmsd_ang, aligned.max_deviation_ang
                ))
                .size(11.5)
                .font(Font::MONOSPACE),
            ]);
        }

        if let (Some(value), Some(unit)) = (frame.scan_value, frame.scan_unit.as_deref()) {
            let coord_val = if unit == "°" {
                format!("{value:.1}°")
            } else {
                format!("{value:.2} {unit}")
            };
            let status_tag = if frame.point_converged == Some(false) {
                " (step limit)"
            } else {
                ""
            };
            res_col = res_col.push(row![
                text("Scan coordinate").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{coord_val}{status_tag}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }
        if let Some(p) = frame.pressure_gpa {
            res_col = res_col.push(row![
                text("Pressure").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{p:+.2} GPa")).size(12).font(Font::MONOSPACE),
            ]);
        }
        if let Some(sm) = frame.stress_max_gpa {
            let target_suffix = res
                .smax_target_gpa
                .map(|t| format!(" (≤ {t:.2})"))
                .unwrap_or_default();
            res_col = res_col.push(row![
                text("Max stress (σmax)").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{sm:.2} GPa{target_suffix}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }
        if let Some(t_k) = frame.temperature_k {
            let time_suffix = frame
                .time_fs
                .map(|t| format!(" · {t:.1} fs"))
                .unwrap_or_default();
            res_col = res_col.push(row![
                text(format!("Temperature ({frame_tag})"))
                    .size(11.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{t_k:.0} K{time_suffix}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }

        if res.task != ComputeTask::Frequencies || max_frame > 0 {
            res_col = res_col.push(
                canvas(ConvergenceChart { result: res })
                    .width(Length::Fill)
                    .height(106),
            );
        }
        if !res.modes.is_empty() {
            res_col = res_col.push(vibrational_modes(studio, res));
        }

        let has_forces = !frame.forces.is_empty();
        let forces_active = cfg.show_force_vectors && has_forces;
        if max_frame > 0 {
            let is_applied = res.applied_frame == Some(res.active_frame);
            let scrubber = row![
                button(text("‹").size(15).center())
                    .width(26)
                    .height(24)
                    .padding([1, 0])
                    .style(secondary)
                    .on_press_maybe(
                        (res.active_frame > 0)
                            .then(|| Action::ScrubTrajectory(res.active_frame - 1)),
                    ),
                slider(0.0_f32..=(max_frame as f32), res.active_frame as f32, |v| {
                    Action::ScrubTrajectory(v.round() as usize)
                },)
                .step(1.0_f32),
                button(text("›").size(15).center())
                    .width(26)
                    .height(24)
                    .padding([1, 0])
                    .style(secondary)
                    .on_press_maybe(
                        (res.active_frame < max_frame)
                            .then(|| Action::ScrubTrajectory(res.active_frame + 1)),
                    ),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            let mut action_row = row![
                text(format!("Frame {} / {}", res.active_frame, max_frame))
                    .size(11)
                    .font(Font::MONOSPACE),
                Space::new().width(Length::Fill),
                button(text("Forces").size(11))
                    .padding([4, 8])
                    .style(move |theme, status| {
                        if forces_active {
                            control(true)(theme, status)
                        } else {
                            secondary(theme, status)
                        }
                    })
                    .on_press_maybe(has_forces.then_some(Action::ToggleForceVectors)),
                button(
                    text(if is_applied { "Applied" } else { "Apply" })
                        .size(11)
                        .wrapping(text::Wrapping::None),
                )
                .padding([4, 10])
                .style(if is_applied { secondary } else { primary })
                .on_press_maybe((!is_applied).then_some(Action::ApplyTrajectoryFrame)),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            let has_frozen = studio.structure.atoms.iter().any(|a| a.frozen);
            if !is_periodic && !has_frozen && res.active_frame > 0 {
                action_row = action_row.push(studio_hint(
                    button(text("Align").size(11).wrapping(text::Wrapping::None))
                        .padding([4, 8])
                        .style(secondary)
                        .on_press(Action::AlignFrameToStart),
                    "Kabsch-align this frame and forces onto starting orientation",
                    tooltip::Position::Top,
                ));
            }
            if studio.pre_apply_structure.is_some() {
                action_row = action_row.push(
                    button(text("Revert").size(11).wrapping(text::Wrapping::None))
                        .padding([4, 8])
                        .style(secondary)
                        .on_press(Action::RevertTrajectory),
                );
            }
            res_col = res_col.push(action_row);
            res_col = res_col.push(scrubber);
        } else if has_forces {
            res_col = res_col.push(
                row![
                    text("Force vectors").size(11).style(muted_text),
                    Space::new().width(Length::Fill),
                    button(
                        text(if forces_active {
                            "Hide forces"
                        } else {
                            "Show forces"
                        })
                        .size(11)
                    )
                    .padding([4, 10])
                    .style(move |theme, status| {
                        if forces_active {
                            control(true)(theme, status)
                        } else {
                            secondary(theme, status)
                        }
                    })
                    .on_press(Action::ToggleForceVectors),
                ]
                .align_y(Alignment::Center),
            );
        }

        col = col.push(section_card("Calculation Results", res_col.into()));
    }

    if cfg.family == BackendFamily::Mlip && !cfg.mlip_model.is_native_mlip() {
        let mut proto = column![
            row![
                text("Worker stdio (reshiki.mlip.v1)")
                    .size(10.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(&cfg.worker_status).size(10).style(muted_text),
            ]
            .align_y(Alignment::Center),
            row![
                text_input("worker command", &cfg.worker_cmd)
                    .on_input(Action::SetWorkerCmd)
                    .style(crate::appearance::input_style)
                    .size(11)
                    .padding(5)
                    .width(Length::Fill),
                button(text("Test").size(11.5))
                    .padding([5, 9])
                    .style(secondary)
                    .on_press(Action::TestMlipWorker),
                button(text("Copy").size(11.5))
                    .padding([5, 9])
                    .style(secondary)
                    .on_press(Action::CopyWorkerCmd),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            button(
                text(if cfg.show_protocol {
                    "Hide JSONL request payload"
                } else {
                    "Inspect JSONL request payload"
                })
                .size(11.5)
                .width(Length::Fill)
                .center(),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(secondary)
            .on_press(Action::ToggleProtocolPreview),
        ]
        .spacing(6);
        if cfg.show_protocol {
            let payload = mlip_protocol_preview(&studio.structure, cfg);
            proto = proto.push(
                container(
                    scrollable(
                        text(payload)
                            .size(9.8)
                            .font(Font::MONOSPACE)
                            .wrapping(text::Wrapping::None),
                    )
                    .direction(scrollable::Direction::Both {
                        vertical: scrollable::Scrollbar::new().width(6).scroller_width(4),
                        horizontal: scrollable::Scrollbar::new().width(6).scroller_width(4),
                    })
                    .style(slim_scrollbar)
                    .width(Length::Fill)
                    .height(144),
                )
                .width(Length::Fill)
                .padding(7)
                .style(code_surface),
            );
        }
        col = col.push(section_card("MLIP Worker Protocol", proto.into()));
    }

    col.into()
}

fn input_page(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    let is_periodic = studio.structure.cell.is_some();
    let mut col = column![].spacing(10);

    let mol_track = container(
        row(InputFormat::MOLECULAR.into_iter().map(|fmt| {
            button(
                text(fmt.label())
                    .size(11)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 2])
            .style(segment(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

    let per_track = container(
        row(InputFormat::PERIODIC_AND_MLIP.into_iter().map(|fmt| {
            button(
                text(fmt.label())
                    .size(11)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 2])
            .style(segment(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

    // Keep format groups in a fixed order for muscle memory; mark the matching group.
    let mol_hdr = if is_periodic {
        "Molecular QC (cluster)"
    } else {
        "Molecular QC · recommended"
    };
    let per_hdr = if is_periodic {
        "Periodic DFT & MLIP · recommended"
    } else {
        "Periodic DFT & MLIP"
    };
    let mut cfg_col = column![
        text(mol_hdr).size(10.5).style(muted_text),
        mol_track,
        text(per_hdr).size(10.5).style(muted_text),
        per_track,
    ]
    .spacing(4);

    if let Some(res) = &studio.compute_result
        && res.applied_frame.is_none()
        && res.frames.len() > 1
    {
        cfg_col = cfg_col.push(
            container(
                row![
                    text(format!(
                        "Exporting unoptimized geometry (frame {} ready)",
                        res.active_frame
                    ))
                    .size(10.5)
                    .style(muted_text)
                    .width(Length::Fill),
                    button(text("Apply").size(10.5))
                        .padding([3, 9])
                        .style(primary)
                        .on_press(Action::ApplyTrajectoryFrame),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 7])
            .style(notice_surface),
        );
    } else {
        let geom_src = match studio.compute_result.as_ref().and_then(|r| r.applied_frame) {
            Some(k) => format!("Geometry source: Working structure (applied frame {k})"),
            None => "Geometry source: Working structure".into(),
        };
        cfg_col = cfg_col.push(text(geom_src).size(10.5).style(muted_text));
    }

    if is_periodic && inp.format.is_molecular_qc() {
        cfg_col = cfg_col.push(
            container(
                row![
                    text("Periodic cell active — molecular QC exports cluster coordinates only.")
                        .size(10.5)
                        .style(error_text)
                        .width(Length::Fill),
                    button(text("Use VASP").size(10.5))
                        .padding([4, 8])
                        .style(secondary)
                        .on_press(Action::SetInputFormat(InputFormat::Vasp)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([5, 7])
            .style(notice_surface),
        );
    }

    match inp.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess => {
            let job_track = container(
                row(
                    [QcJob::SinglePoint, QcJob::Optimize, QcJob::OptFreq].map(|job| {
                        button(
                            text(job.label())
                                .size(10.5)
                                .center()
                                .wrapping(text::Wrapping::None),
                        )
                        .width(Length::Fill)
                        .padding([4, 2])
                        .style(segment(inp.qc_job == job))
                        .on_press(Action::SetQcJob(job))
                        .into()
                    }),
                )
                .spacing(2),
            )
            .padding(2)
            .style(segment_track);
            cfg_col = cfg_col.push(job_track);
            cfg_col = cfg_col.push(
                row![
                    labeled_input("Method", &inp.method, |v| {
                        Action::InputField(InputField::Method, v)
                    }),
                    labeled_input("Basis", &inp.basis, |v| {
                        Action::InputField(InputField::Basis, v)
                    }),
                ]
                .spacing(6),
            );
            cfg_col = cfg_col.push(
                row![
                    labeled_input("Charge", &inp.charge, |v| {
                        Action::InputField(InputField::Charge, v)
                    }),
                    labeled_input("Multiplicity", &inp.multiplicity, |v| {
                        Action::InputField(InputField::Multiplicity, v)
                    }),
                ]
                .spacing(6),
            );
            if let Some(warn) = inp.parity_warning(&studio.structure) {
                cfg_col = cfg_col.push(text(warn).size(10.5).style(error_text));
            }
        }
        InputFormat::Vasp | InputFormat::QuantumEspresso => {
            cfg_col = cfg_col.push(
                row![
                    labeled_input("ENCUT (eV)", &inp.encut_ev, |v| {
                        Action::InputField(InputField::Encut, v)
                    }),
                    labeled_input("k-spacing (Å⁻¹)", &inp.kspacing, |v| {
                        Action::InputField(InputField::Kspacing, v)
                    }),
                ]
                .spacing(6),
            );
            for warn in inp.numeric_warnings() {
                cfg_col = cfg_col.push(text(warn).size(10.5).style(error_text));
            }
            cfg_col = cfg_col.push(segmented_pair_fill(
                (
                    "Fractional (Direct)",
                    inp.direct_coords,
                    Action::SetDirectCoords(true),
                ),
                (
                    "Cartesian (Å)",
                    !inp.direct_coords,
                    Action::SetDirectCoords(false),
                ),
            ));
        }
        InputFormat::AseMlip => {
            cfg_col = cfg_col.push(
                button(text("Switch to extXYZ").size(11))
                    .padding([5, 8])
                    .style(secondary)
                    .on_press(Action::SetInputFormat(InputFormat::ExtXyz)),
            );
        }
        InputFormat::Xyz | InputFormat::ExtXyz => {}
    }

    let frozen_n = studio.structure.frozen_count();
    if frozen_n > 0 && inp.format.supports_constraints() {
        cfg_col = cfg_col.push(
            text(format!(
                "{frozen_n} frozen {} included as constraints.",
                if frozen_n == 1 { "atom" } else { "atoms" }
            ))
            .size(10.5)
            .style(muted_text),
        );
    }
    if inp.format == InputFormat::Gaussian
        && inp.qc_job == QcJob::OptFreq
        && !studio.structure.constraints.is_empty()
    {
        cfg_col = cfg_col.push(
            text("Freq omitted while ModRedundant constraints are active.")
                .size(10.5)
                .style(muted_text),
        );
    }

    col = col.push(section_card("Calculation Input", cfg_col.into()));

    match generate_files(&studio.structure, inp, &studio.compute) {
        Ok(files) => {
            let active_idx = inp.active_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
            for warning in files.iter().flat_map(|file| &file.warnings) {
                prev_col = prev_col.push(text(warning.clone()).size(10.5).style(muted_text));
            }
            if files.len() > 1 {
                let file_track = container(
                    row(files.iter().enumerate().map(|(i, f)| {
                        button(
                            text(f.name.clone())
                                .size(11)
                                .center()
                                .wrapping(text::Wrapping::None),
                        )
                        .width(Length::Fill)
                        .padding([4, 4])
                        .style(segment(i == active_idx))
                        .on_press(Action::SelectInputFile(i))
                        .into()
                    }))
                    .spacing(2),
                )
                .padding(2)
                .style(segment_track);
                prev_col = prev_col.push(file_track);
            }
            if let Some(active) = files.get(active_idx) {
                let code_lines = column(active.text.lines().enumerate().map(|(i, line)| {
                    row![
                        text(format!("{:>2}│", i + 1))
                            .size(9.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text)
                            .width(24),
                        text(if line.is_empty() {
                            " ".to_owned()
                        } else {
                            line.to_owned()
                        })
                        .size(9.8)
                        .font(Font::MONOSPACE)
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .width(Length::Fill),
                    ]
                    .spacing(3)
                    .into()
                }))
                .spacing(1)
                .width(Length::Fill);
                prev_col = prev_col.push(
                    container(
                        scrollable(code_lines)
                            .direction(scrollable::Direction::Vertical(
                                scrollable::Scrollbar::new().width(6).scroller_width(4),
                            ))
                            .style(slim_scrollbar)
                            .width(Length::Fill)
                            .height(204),
                    )
                    .width(Length::Fill)
                    .padding([7, 6])
                    .style(code_surface),
                );

                if inp.format == InputFormat::Vasp {
                    let order = vasp_potcar_order(&studio.structure);
                    let slab_note = if studio.structure.is_slab() {
                        " · Slab k_c = 1"
                    } else {
                        ""
                    };
                    prev_col = prev_col.push(
                        text(format!("POTCAR order: {order}{slab_note}"))
                            .size(10.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text),
                    );
                }

                let mut btn_row = row![
                    button(
                        text(format!("Copy {}", active.name))
                            .size(12)
                            .width(Length::Fill)
                            .center(),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(secondary)
                    .on_press(Action::CopyActiveInput),
                ]
                .spacing(6);
                if files.len() > 1 {
                    btn_row = btn_row.push(
                        button(
                            text(format!("Save bundle ({})", files.len()))
                                .size(12)
                                .width(Length::Fill)
                                .center(),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(primary)
                        .on_press(Action::SaveInputBundle),
                    );
                } else {
                    btn_row = btn_row.push(
                        button(text("Save file…").size(12).width(Length::Fill).center())
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(primary)
                            .on_press(Action::SaveActiveInput),
                    );
                }
                prev_col = prev_col.push(btn_row);
            }
            col = col.push(section_card("Preview & Export", prev_col.into()));
        }
        Err(err) => {
            col = col.push(section_card(
                "Preview & Export",
                text(err).size(11.5).style(error_text).into(),
            ));
        }
    }

    col.into()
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

fn coord_input<'a>(
    label: &'static str,
    value: &'a str,
    on_input: impl Fn(String) -> Action + 'a,
) -> Element<'a, Action> {
    column![
        text(label).size(10).style(muted_text),
        text_input("", value)
            .on_input(on_input)
            .on_submit(Action::ApplyAtomCoords)
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

fn stat_cell(label: &'static str, value: String) -> Element<'static, Action> {
    column![
        text(label).size(9.5).style(muted_text),
        text(value)
            .size(11.5)
            .font(Font::MONOSPACE)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(2)
    .width(Length::Fill)
    .into()
}

fn repeat_stepper(label: &'static str, axis: usize, value: u8) -> Element<'static, Action> {
    let capsule = container(
        row![
            button(text("−").size(12).center())
                .width(24)
                .padding([4, 0])
                .style(control(false))
                .on_press_maybe(
                    (value > 1).then_some(Action::SetRepeat(axis, value.saturating_sub(1))),
                ),
            text(value.to_string())
                .size(12)
                .font(Font::MONOSPACE)
                .width(Length::Fill)
                .center(),
            button(text("+").size(12).center())
                .width(24)
                .padding([4, 0])
                .style(control(false))
                .on_press_maybe(
                    (value < 4).then_some(Action::SetRepeat(axis, value.saturating_add(1))),
                ),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([1, 2])
    .style(stepper_capsule);

    column![text(label).size(10.5).style(muted_text).center(), capsule,]
        .spacing(3)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .into()
}

fn nudge_btn(label: &'static str, delta: [f64; 3]) -> Element<'static, Action> {
    button(text(label).size(11).width(Length::Fill).center())
        .width(Length::Fill)
        .padding([4, 2])
        .style(control(false))
        .on_press(Action::NudgeSelected(delta))
        .into()
}

fn rot_btn(label: &'static str, axis: [f64; 3], deg: f64) -> Element<'static, Action> {
    button(text(label).size(10.5).center())
        .padding([3, 5])
        .style(control(false))
        .on_press(Action::RotateSelected(axis, deg))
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

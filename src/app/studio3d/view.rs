//! Native ReShiki-styled 3D Studio workspace (`view(&Studio) -> Element<Action>`).
//! Built exclusively on ReShiki's own design primitives (`appearance::primary`,
//! `appearance::secondary`, `appearance::outline`, `workspace::control`,
//! `workspace::segment_track`, `workspace::segment`) — calm, zero box-soup,
//! completely decoupled from `App`.
use super::compute::{
    BackendFamily, ComputeTask, ConvergenceChart, Device, ForceFieldKind, MlipModel, XtbMethod,
    mlip_protocol_preview,
};
use super::icons::{StudioGlyph, StudioIcon};
use super::input::{InputFormat, generate_files, vasp_potcar_order};
use super::structure::{FragmentKind, PERIODIC_PICKER_ROWS, Preset};
use super::viewport::{RenderStyle, Tool, Viewport};
use super::{
    Action, CellField, INSPECTOR_SCROLL_ID, InputField, InspectorPage, Studio, ViewDirection,
};
use crate::app::workspace::{control, error_text, muted_text, panel, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{
    Space, button, canvas, column, container, row, scrollable, sensor, slider, stack, text,
    text_input, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::qc_input::Job as QcJob;

/// Matches ReShiki's calm 2D left-rail 3-column element grid.
const RAIL_ATOM_ROWS: [[&str; 3]; 3] = [["H", "C", "N"], ["O", "S", "P"], ["F", "Cl", "Br"]];

pub(super) fn view(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
    inspector_open: bool,
) -> Element<'_, Action> {
    let ctx_bar = context_bar(studio);
    let left_rail = tool_rail(studio);
    let center = viewport_area(studio, canvas_theme, color_theme);
    let status = status_bar(studio, canvas_theme, color_theme);

    let mut body = row![left_rail, center]
        .height(Length::Fill)
        .width(Length::Fill);
    if inspector_open {
        body = body.push(inspector_panel(studio));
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
        let label = format!(
            "Preview #{}: ΔE {:+.2} eV · {:.3} eV/Å",
            res.active_frame, frame.delta_e_ev, frame.fmax_ev_a
        );
        let badge_style = if res.converged {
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
    let send_btn: Element<'_, Action> = if linked {
        button(text(send_label).size(12).wrapping(text::Wrapping::None))
            .padding([6, 10])
            .style(secondary)
            .on_press(Action::SendTo2d)
            .into()
    } else {
        button(text(send_label).size(12).wrapping(text::Wrapping::None))
            .padding([6, 10])
            .style(control(false))
            .on_press(Action::SendTo2d)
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

fn viewport_area(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    // Read-only trajectory preview on Compute; all other pages display the committed working structure.
    let preview_frame = (studio.page == InspectorPage::Compute)
        .then(|| {
            studio
                .compute_result
                .as_ref()
                .and_then(|r| r.current_frame())
        })
        .flatten();
    let preview_coords = preview_frame.map(|f| f.coords.as_slice());
    let preview_cell = preview_frame.and_then(|f| f.cell);
    let force_vectors = (studio.page == InspectorPage::Compute
        && studio.compute.show_force_vectors)
        .then(|| preview_frame.map(|f| f.forces.as_slice()))
        .flatten();

    let vp: Element<'_, Action> = Element::from(
        canvas(Viewport {
            structure: &studio.structure,
            preview_coords,
            preview_cell,
            camera: studio.camera,
            selection: &studio.selection,
            hover: studio.hover,
            bond_anchor: studio.bond_anchor,
            tool: studio.tool,
            render_style: studio.render_style,
            label_mode: studio.label_mode,
            repeat: studio.repeat,
            copy_opacity: studio.copy_opacity,
            show_cell: studio.show_cell,
            show_hydrogens: studio.show_hydrogens,
            show_polyhedra: studio.show_polyhedra && studio.structure.has_polyhedra(),
            force_vectors,
            figure_preview: studio
                .figure_look
                .then_some(studio.figure_image.as_ref())
                .flatten(),
            canvas_theme,
            color_theme,
        })
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .map(Action::Viewport);

    let tracked_vp = sensor(vp)
        .on_show(Action::ViewportSize)
        .on_resize(Action::ViewportSize);

    // Top-left structure summary badge with Unicode formula and periodic bond count.
    let n_atoms = studio.structure.atoms.len();
    let n_bonds = studio.structure.total_bond_count();
    let frozen_n = studio.structure.frozen_count();
    let mut subtitle_parts: Vec<String> = vec![
        format!("{n_atoms} {}", if n_atoms == 1 { "atom" } else { "atoms" }),
        format!("{n_bonds} {}", if n_bonds == 1 { "bond" } else { "bonds" }),
    ];
    if let Some(sg) = &studio.structure.space_group {
        subtitle_parts.push(sg.clone());
    }
    if let Some(cell) = &studio.structure.cell {
        if !(frozen_n > 0 && studio.repeat != [1, 1, 1]) {
            subtitle_parts.push(format!("V = {:.1} Å³", cell.volume()));
        }
        if studio.repeat != [1, 1, 1] {
            subtitle_parts.push(format!(
                "{}×{}×{}",
                studio.repeat[0], studio.repeat[1], studio.repeat[2]
            ));
        }
    }

    let mut hud_left_row = row![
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
    .align_y(Alignment::Center);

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

    let hud_left = container(hud_left_row).padding([6, 11]).style(hud_card);

    // Top-right display bar: segmented style track and borderless toggles.
    let style_track = container(
        row(RenderStyle::ALL.into_iter().map(|s| {
            let active = !studio.figure_look && studio.render_style == s;
            button(text(s.label()).size(11).wrapping(text::Wrapping::None))
                .padding([4, 7])
                .style(segment(active))
                .on_press(Action::SetRenderStyle(s))
                .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

    let mut hud_right_row = row![style_track, v_divider()]
        .spacing(3)
        .align_y(Alignment::Center);
    if studio.structure.has_polyhedra() {
        hud_right_row = hud_right_row.push(studio_hint(
            button(text("Poly").size(11).wrapping(text::Wrapping::None))
                .padding([4, 7])
                .style(control(studio.show_polyhedra))
                .on_press(Action::TogglePolyhedra),
            "Toggle coordination polyhedra",
            tooltip::Position::Bottom,
        ));
    }
    hud_right_row = hud_right_row
        .push(studio_hint(
            button(text("Figure").size(11).wrapping(text::Wrapping::None))
                .padding([4, 7])
                .style(control(studio.figure_look))
                .on_press(Action::ToggleFigureLook),
            "Toggle ReShiki publication figure preview",
            tooltip::Position::Bottom,
        ))
        .push(studio_hint(
            button(
                text(format!("Labels: {}", studio.label_mode.label()))
                    .size(11)
                    .wrapping(text::Wrapping::None),
            )
            .padding([4, 7])
            .style(control(false))
            .on_press(Action::CycleLabelMode),
            "Cycle atom labels (Off / Hetero / All / #Idx)",
            tooltip::Position::Bottom,
        ));
    let has_hydrogens = studio.structure.atoms.iter().any(|a| a.element == "H");
    if has_hydrogens {
        hud_right_row = hud_right_row.push(studio_hint(
            button(text("H").size(11).wrapping(text::Wrapping::None))
                .padding([4, 7])
                .style(control(studio.show_hydrogens))
                .on_press(Action::ToggleHydrogens),
            "Toggle hydrogen atoms",
            tooltip::Position::Bottom,
        ));
    }

    let hud_right = container(hud_right_row).padding([4, 6]).style(hud_card);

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

    stack![tracked_vp, overlay_col]
        .width(Length::Fill)
        .height(Length::Fill)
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

fn inspector_panel(studio: &Studio) -> Element<'_, Action> {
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
        InspectorPage::Compute => compute_page(studio),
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

    // 1. Selection card using sunken trays.
    let mut sel_col = column![].spacing(8);
    if studio.selection.is_empty() {
        sel_col = sel_col.push(
            text("Click 1 atom to inspect/edit XYZ, 2 for bond length, 3 for angle, or 4 for dihedral torsion.")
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
    } else if studio.selection.len() == 2
        && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
        && let Some(dist) = studio.structure.measure_distance(a, b)
    {
        sel_col = sel_col.push(
            row![
                text(format!("Distance #{}–#{}", a + 1, b + 1)).size(12),
                Space::new().width(Length::Fill),
                text(format!("{dist:.3} Å")).size(12).font(Font::MONOSPACE),
            ]
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(0.75_f32..=3.80_f32, dist as f32, Action::SlideBondLength)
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
                    .style(secondary)
                    .on_press(Action::ApplyBondLength),
                Space::new().width(Length::Fill),
                bond_order_bar,
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
    } else if studio.selection.len() == 3
        && let (Some(&a), Some(&b), Some(&c)) = (
            studio.selection.first(),
            studio.selection.get(1),
            studio.selection.get(2),
        )
        && let Some(ang) = studio.structure.measure_angle_deg(a, b, c)
    {
        sel_col = sel_col.push(
            row![
                text(format!("Angle #{}–#{}–#{}", a + 1, b + 1, c + 1)).size(12),
                Space::new().width(Length::Fill),
                text(format!("{ang:.1}°")).size(12).font(Font::MONOSPACE),
            ]
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(45.0_f32..=179.0_f32, ang as f32, Action::SlideBondAngle)
                .step(0.5_f32)
                .on_release(Action::EndSliderDrag),
        );
    } else if studio.selection.len() >= 4
        && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
            studio.selection.first(),
            studio.selection.get(1),
            studio.selection.get(2),
            studio.selection.get(3),
        )
        && let Some(dih) = studio.structure.measure_dihedral_deg(a, b, c, d)
    {
        sel_col = sel_col.push(
            row![
                text(format!(
                    "Dihedral #{}–#{}–#{}–#{}",
                    a + 1,
                    b + 1,
                    c + 1,
                    d + 1
                ))
                .size(11.5),
                Space::new().width(Length::Fill),
                text(format!("{dih:+.1}°")).size(12).font(Font::MONOSPACE),
            ]
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            slider(-180.0_f32..=180.0_f32, dih as f32, Action::SlideDihedral)
                .step(1.0_f32)
                .on_release(Action::EndSliderDrag),
        );
    }

    if !studio.selection.is_empty() {
        let any_unfrozen = studio
            .selection
            .iter()
            .any(|&i| studio.structure.atoms.get(i).is_some_and(|a| !a.frozen));
        sel_col = sel_col.push(
            row![
                button(
                    text(if any_unfrozen { "Freeze" } else { "Unfreeze" })
                        .size(11.5)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(secondary)
                .on_press(Action::ToggleFreezeSelected),
                button(text("Deselect").size(11.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::ClearSelection),
                button(text("Delete").size(11.5).width(Length::Fill).center())
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(destructive_button)
                    .on_press(Action::DeleteSelected),
            ]
            .spacing(6),
        );
    }
    let sel_title = if studio.selection.len() >= 2 {
        "Selection & Internal Coordinates"
    } else {
        "Selection"
    };
    col = col.push(section_card(sel_title, sel_col.into()));

    // 2. Collapsible 3D Fragments & Ligands matching ReShiki's +/- inspector cards.
    let frag_header = button(
        row![
            text("3D Fragments & Ligands")
                .size(12)
                .font(Font {
                    weight: iced::font::Weight::Semibold,
                    ..Font::with_name(reshiki::style::ui_font_family())
                })
                .style(muted_text),
            Space::new().width(Length::Fill),
            text(if studio.fragments_expanded {
                "−"
            } else {
                "+"
            })
            .size(13)
            .style(muted_text),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([2, 0])
    .style(control(false))
    .on_press(Action::ToggleFragmentsExpanded);

    let mut frag_card_col = column![frag_header].spacing(6);
    if studio.fragments_expanded {
        let can_attach = studio
            .selection
            .first()
            .is_none_or(|&idx| studio.structure.can_attach_fragment_to(idx));
        let hint_msg = if can_attach {
            "Attach to selected atom (replaces H) or activate Fragment tool:"
        } else {
            "Selected atom is valence-saturated (pick a C/N/H site to attach):"
        };
        frag_card_col = frag_card_col.push(text(hint_msg).size(10.5).style(muted_text));
        let mut tray = column![].spacing(2);
        for chunk in FragmentKind::ALL.chunks(3) {
            let mut r = row![].spacing(2);
            for &kind in chunk {
                let active = studio.tool == Tool::Fragment && studio.active_fragment == kind;
                r = r.push(
                    button(text(kind.label()).size(11.5).center())
                        .width(Length::Fill)
                        .padding([5, 4])
                        .style(control(active))
                        .on_press_maybe(can_attach.then_some(Action::AttachOrSelectFragment(kind))),
                );
            }
            tray = tray.push(r);
        }
        frag_card_col = frag_card_col.push(
            container(tray)
                .width(Length::Fill)
                .padding(3)
                .style(segment_track),
        );
    }
    col = col.push(
        container(frag_card_col)
            .width(Length::Fill)
            .padding(11)
            .style(card_surface),
    );

    // 3. Compact single-row Structure Actions so Atoms Table rows remain visible.
    let actions = row![
        button(text("+H").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press(Action::AddHydrogens),
        button(text("−H").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press(Action::RemoveHydrogens),
        button(text("Auto-bond").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press(Action::DetectBonds),
        button(text("Center").size(11.5).width(Length::Fill).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary)
            .on_press(Action::CenterStructure),
    ]
    .spacing(5);
    col = col.push(section_card("Structure Actions", actions.into()));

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
                    text(format!("{:6.2}", coords[0]))
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(62),
                    text(format!("{:6.2}", coords[1]))
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(62),
                    text(format!("{:6.2}", coords[2]))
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
    col = col.push(section_card("Atoms Table", atom_card.into()));

    col.into()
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

        let stat_strip = container(
            row![
                stat_cell("Symmetry", sg.to_owned()),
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
                button(
                    text("Apply cell parameters")
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(secondary)
                .on_press(Action::ApplyCellParameters),
                button(text("Cell box").size(12))
                    .padding([6, 10])
                    .style(control(studio.show_cell))
                    .on_press(Action::ToggleShowCell),
            ]
            .spacing(6),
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
                0.15_f32..=0.80_f32,
                studio.copy_opacity,
                Action::SetCopyOpacity
            )
            .step(0.05_f32)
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

        let slab_card = column![
            text(slab_subtitle).size(10.5).style(muted_text),
            miller_track,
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
            .spacing(5),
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
                button(text("Add vacuum").size(12))
                    .padding([6, 10])
                    .style(secondary)
                    .on_press(Action::AddVacuumSlab),
                button(text("Wrap").size(12))
                    .padding([6, 10])
                    .style(secondary)
                    .on_press(Action::WrapToCell),
            ]
            .spacing(6),
        ]
        .spacing(8);
        col = col.push(section_card("Surface Slab & Wrapping", slab_card.into()));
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

fn compute_page(studio: &Studio) -> Element<'_, Action> {
    let cfg = &studio.compute;
    let is_periodic = studio.structure.cell.is_some();
    let unavailable = cfg.unavailability_reason(is_periodic, false);
    let local_unavailable = cfg.unavailability_reason(is_periodic, true);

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
                text("Model")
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
                    MlipModel::ALL.as_slice(),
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

    // Clearly labeled 4-segment Task selector
    let task_section = column![
        text("Task").size(10.5).style(muted_text),
        container(
            row([
                (ComputeTask::SinglePoint, "Single"),
                (ComputeTask::GeometryOpt, "Opt"),
                (ComputeTask::CellOpt, "Cell"),
                (ComputeTask::MolecularDynamics, "MD"),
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

    let mut params_row = row![
        labeled_input("Fmax (eV/Å)", &cfg.fmax_input, Action::SetFmaxInput),
        labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
    ]
    .spacing(6);
    if cfg.task == ComputeTask::MolecularDynamics {
        params_row = params_row.push(labeled_input(
            "T (K)",
            &cfg.temp_k_input,
            Action::SetTempInput,
        ));
    }

    let mut engine_card = column![family_track, engine_picker, task_section, params_row].spacing(7);
    if let Some(reason) = unavailable {
        engine_card = engine_card.push(text(reason).size(11).style(error_text));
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
                    text(if studio.compute_is_worker {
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
    } else {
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
            .on_press_maybe(local_unavailable.is_none().then_some(Action::RunCompute)),
        );
    }
    col = col.push(section_card("Potential & Task", engine_card.into()));

    if let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
    {
        let max_frame = res.frames.len().saturating_sub(1);
        let final_fmax = res.final_frame().map_or(frame.fmax_ev_a, |f| f.fmax_ev_a);
        let cmp_op = if final_fmax <= res.fmax_target {
            "≤"
        } else {
            ">"
        };
        let (banner_title, banner_detail) = match res.task {
            ComputeTask::SinglePoint => (
                "Single-point completed".to_owned(),
                format!("{} · Fmax {final_fmax:.3} eV/Å", res.executed_backend),
            ),
            ComputeTask::MolecularDynamics => (
                format!("Trajectory · {max_frame} steps"),
                format!("{} · final Fmax {final_fmax:.3} eV/Å", res.executed_backend),
            ),
            ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
                if res.converged {
                    (
                        format!("Converged · {max_frame} steps"),
                        format!(
                            "{} · final Fmax {final_fmax:.3} {cmp_op} {:.2} eV/Å",
                            res.executed_backend, res.fmax_target
                        ),
                    )
                } else {
                    (
                        format!("Not converged · {max_frame} steps"),
                        format!(
                            "{} · final Fmax {final_fmax:.3} {cmp_op} {:.2} eV/Å",
                            res.executed_backend, res.fmax_target
                        ),
                    )
                }
            }
        };
        let banner_style = if res.converged {
            notice_surface
        } else {
            amber_notice_surface
        };
        let frame_tag = if res.active_frame < max_frame {
            format!("frame {}", res.active_frame)
        } else {
            "final".into()
        };

        let mut res_col = column![
            container(
                column![
                    text(banner_title).size(11.5).font(Font {
                        weight: iced::font::Weight::Semibold,
                        ..Font::with_name(reshiki::style::ui_font_family())
                    }),
                    text(banner_detail).size(10.5).style(muted_text),
                    text(format!(
                        "Target worker config: {} · {}",
                        res.target_engine,
                        res.task.label()
                    ))
                    .size(10.0)
                    .style(muted_text),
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
                text(format!("Max force ({frame_tag})"))
                    .size(11.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{:.3} eV/Å", frame.fmax_ev_a))
                    .size(12)
                    .font(Font::MONOSPACE),
            ],
        ]
        .spacing(5);

        if let Some(p) = frame.pressure_gpa {
            res_col = res_col.push(row![
                text("Stress / P").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{p:+.2} GPa")).size(12).font(Font::MONOSPACE),
            ]);
        }

        let chart: Element<'_, Action> = Element::from(
            canvas(ConvergenceChart { result: res })
                .width(Length::Fill)
                .height(132),
        );
        res_col = res_col.push(chart);

        if max_frame > 0 {
            let scrubber = row![
                button(text("◂").size(12))
                    .padding([4, 7])
                    .style(control(false))
                    .on_press_maybe(
                        (res.active_frame > 0)
                            .then(|| Action::ScrubTrajectory(res.active_frame - 1)),
                    ),
                slider(0.0_f32..=(max_frame as f32), res.active_frame as f32, |v| {
                    Action::ScrubTrajectory(v.round() as usize)
                },)
                .step(1.0_f32),
                button(text("▸").size(12))
                    .padding([4, 7])
                    .style(control(false))
                    .on_press_maybe(
                        (res.active_frame < max_frame)
                            .then(|| Action::ScrubTrajectory(res.active_frame + 1)),
                    ),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            res_col = res_col.push(
                row![
                    text(format!("Frame {} / {}", res.active_frame, max_frame))
                        .size(11)
                        .font(Font::MONOSPACE),
                    Space::new().width(Length::Fill),
                    button(text("Forces").size(11))
                        .padding([4, 8])
                        .style(control(cfg.show_force_vectors))
                        .on_press(Action::ToggleForceVectors),
                ]
                .align_y(Alignment::Center),
            );
            res_col = res_col.push(scrubber);

            let is_applied = res.applied_frame == Some(res.active_frame);
            let can_revert = res.active_frame > 0 || studio.pre_apply_structure.is_some();
            res_col = res_col.push(
                row![
                    button(
                        text(if is_applied {
                            format!("Applied frame {}", res.active_frame)
                        } else {
                            format!("Apply frame {} to structure", res.active_frame)
                        })
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(if is_applied { secondary } else { primary })
                    .on_press_maybe((!is_applied).then_some(Action::ApplyTrajectoryFrame)),
                    button(text("Revert").size(12))
                        .padding([6, 10])
                        .style(secondary)
                        .on_press_maybe(can_revert.then_some(Action::RevertTrajectory)),
                ]
                .spacing(6),
            );
        }

        col = col.push(section_card("Calculation Results", res_col.into()));
    }

    if cfg.family == BackendFamily::Mlip {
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

    let geom_src = match studio.compute_result.as_ref().and_then(|r| r.applied_frame) {
        Some(k) => format!("Geometry source: Working structure (applied frame {k})"),
        None => "Geometry source: Working structure".into(),
    };
    cfg_col = cfg_col.push(text(geom_src).size(10.5).style(muted_text));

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
                text(format!(
                    "Synced to Compute: {} · {} · {}",
                    studio.compute.mlip_model.short_id(),
                    studio.compute.task.label(),
                    studio.compute.device.label()
                ))
                .size(11)
                .style(muted_text),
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

    col = col.push(section_card("Calculation Input", cfg_col.into()));

    match generate_files(&studio.structure, inp, &studio.compute) {
        Ok(files) => {
            let active_idx = inp.active_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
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
                let numbered: String = active
                    .text
                    .lines()
                    .enumerate()
                    .map(|(i, line)| format!("{:>2}│{line}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n");
                prev_col = prev_col.push(
                    container(
                        scrollable(
                            text(numbered)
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
                        .height(228),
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
        text(format!(
            "Orbit: drag · Pan: {} drag · Zoom: scroll",
            crate::app::shortcuts::keys(iced::keyboard::Modifiers::SHIFT, "")
        ))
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
                    (value < 5).then_some(Action::SetRepeat(axis, value.saturating_add(1))),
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

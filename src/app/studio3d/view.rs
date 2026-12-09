//! Standalone ReShiki 3D Studio UI (`view(&Studio) -> Element<Action>`).
//! Intentionally decoupled from `App` so a future native pop-out window
//! (`iced::daemon`) can host the exact same view unchanged.
use super::compute::{
    BackendFamily, ComputeTask, Device, ForceFieldKind, MlipModel, XtbMethod, mlip_protocol_preview,
};
use super::input::{InputFormat, generate_files};
use super::structure::Preset;
use super::viewport::{LabelMode, RenderStyle, Tool, Viewport};
use super::{Action, CellField, InputField, InspectorPage, Studio, ViewDirection};
use crate::app::workspace::{control, error_text, muted_text, panel};
use iced::widget::{
    Space, button, canvas, column, container, row, scrollable, slider, stack, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Theme};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::qc_input::Job as QcJob;

const QUICK_ELEMENTS: [&str; 10] = ["C", "N", "O", "H", "S", "P", "Cl", "F", "Si", "Pt"];

pub(super) fn view(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    let header = header_bar(studio);
    let left_rail = tool_rail(studio);
    let center = viewport_area(studio, canvas_theme, color_theme);
    let right_inspector = inspector_panel(studio);
    let status = status_bar(studio);

    let body = row![left_rail, center, right_inspector]
        .height(Length::Fill)
        .width(Length::Fill);

    column![header, body, status]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn header_bar(studio: &Studio) -> Element<'_, Action> {
    let is_periodic = studio.structure.cell.is_some();
    let mode_btn = |label: &'static str, periodic: bool| {
        let active = is_periodic == periodic;
        button(text(label).size(12))
            .padding([5, 10])
            .style(control(active))
            .on_press(Action::SetPeriodic(periodic))
    };

    let preset_picker = crate::appearance::pick_list(
        Preset::ALL.as_slice(),
        studio.active_preset,
        Action::LoadPreset,
    )
    .placeholder("Load preset…")
    .width(164)
    .text_size(11.5);

    let energy_badge: Element<'_, Action> = if let Some(res) = &studio.compute_result {
        container(
            text(format!(
                "{:.2} eV · {:.3} eV/Å",
                res.energy_ev, res.fmax_ev_a
            ))
            .size(11)
            .wrapping(text::Wrapping::None),
        )
        .padding([4, 8])
        .style(pill_surface)
        .into()
    } else {
        Space::new().width(0).into()
    };

    let apply_label = if studio.origin_stale {
        "Insert as new"
    } else if studio.origin.model.is_some() || !studio.origin.atoms.is_empty() {
        "Apply to drawing"
    } else {
        "Insert to drawing"
    };

    let short_name: String = if studio.structure.name.chars().count() > 18 {
        let head: String = studio.structure.name.chars().take(17).collect();
        format!("{head}…")
    } else {
        studio.structure.name.clone()
    };

    let bar = row![
        button(text("‹ Drawing").size(12).wrapping(text::Wrapping::None))
            .padding([5, 8])
            .style(control(false))
            .on_press(Action::Cancel),
        text("ReShiki 3D")
            .size(14.5)
            .wrapping(text::Wrapping::None)
            .font(Font {
                weight: iced::font::Weight::Semibold,
                ..Font::with_name(reshiki::style::ui_font_family())
            }),
        text(format!("· {short_name}"))
            .size(12)
            .wrapping(text::Wrapping::None)
            .style(muted_text),
        v_divider(),
        row![mode_btn("Molecule", false), mode_btn("Periodic", true)].spacing(3),
        v_divider(),
        preset_picker,
        button(text("Import…").size(11.5).wrapping(text::Wrapping::None))
            .padding([5, 8])
            .style(control(false))
            .on_press(Action::ImportFile),
        v_divider(),
        button(text("Undo").size(11.5).wrapping(text::Wrapping::None))
            .padding([5, 7])
            .style(control(false))
            .on_press_maybe((!studio.undo_stack.is_empty()).then_some(Action::Undo)),
        button(text("Redo").size(11.5).wrapping(text::Wrapping::None))
            .padding([5, 7])
            .style(control(false))
            .on_press_maybe((!studio.redo_stack.is_empty()).then_some(Action::Redo)),
        Space::new().width(Length::Fill),
        energy_badge,
        button(text("Cancel").size(11.5).wrapping(text::Wrapping::None))
            .padding([6, 10])
            .style(control(false))
            .on_press(Action::Cancel),
        button(text(apply_label).size(12).wrapping(text::Wrapping::None))
            .padding([6, 12])
            .style(primary_button)
            .on_press(Action::Apply),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .padding([8, 14])
        .style(panel)
        .into()
}

fn tool_rail(studio: &Studio) -> Element<'_, Action> {
    let mut rail = column![].spacing(5).align_x(Alignment::Center);
    rail = rail.push(text("TOOLS").size(9.5).style(muted_text));
    for tool in Tool::ALL {
        let active = studio.tool == tool;
        rail = rail.push(
            button(
                column![
                    text(tool.badge()).size(11.5).center(),
                    text(tool.label()).size(9.5).center(),
                ]
                .spacing(1)
                .align_x(Alignment::Center),
            )
            .width(50)
            .padding([5, 2])
            .style(control(active))
            .on_press(Action::SetTool(tool)),
        );
    }

    rail = rail.push(Space::new().height(6));
    rail = rail.push(text("ATOM").size(9.5).style(muted_text));
    // Two-column compact element strip
    let mut i = 0usize;
    while i < QUICK_ELEMENTS.len() {
        let mut r = row![].spacing(3);
        for sym in QUICK_ELEMENTS.iter().skip(i).take(2) {
            let active = studio.active_element == *sym;
            r = r.push(
                button(text(*sym).size(11).center())
                    .width(24)
                    .padding([4, 0])
                    .style(control(active))
                    .on_press(Action::SetActiveElement((*sym).to_owned())),
            );
        }
        rail = rail.push(r);
        i += 2;
    }

    rail = rail.push(Space::new().height(8));
    rail = rail.push(text("QUICK").size(9.5).style(muted_text));
    rail = rail.push(
        button(text("+H").size(11).center())
            .width(50)
            .padding([5, 2])
            .style(control(false))
            .on_press(Action::AddHydrogens),
    );
    rail = rail.push(
        button(text("Bonds").size(10.5).center())
            .width(50)
            .padding([5, 2])
            .style(control(false))
            .on_press(Action::DetectBonds),
    );
    rail = rail.push(
        button(text("Fig").size(11).center())
            .width(50)
            .padding([5, 2])
            .style(control(studio.figure_look))
            .on_press(Action::ToggleFigureLook),
    );

    container(scrollable(rail).height(Length::Fill))
        .width(64)
        .height(Length::Fill)
        .padding([10, 6])
        .style(panel)
        .into()
}

fn viewport_area(
    studio: &Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    let vp: Element<'_, Action> = Element::from(
        canvas(Viewport {
            structure: &studio.structure,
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

    // Top-left HUD pill
    let periodic_summary = if let Some(cell) = &studio.structure.cell {
        let rep = if studio.repeat != [1, 1, 1] {
            format!(
                " · preview {}×{}×{}",
                studio.repeat[0], studio.repeat[1], studio.repeat[2]
            )
        } else {
            String::new()
        };
        format!(" · Periodic V={:.1} Å³{rep}", cell.volume())
    } else {
        " · Molecular".into()
    };
    let hud_left = container(
        column![
            text(format!(
                "{} · {} atoms · {} bonds{}",
                studio.structure.formula(),
                studio.structure.atoms.len(),
                studio.structure.bonds.len(),
                periodic_summary
            ))
            .size(12),
            text(if studio.figure_look {
                "ReShiki Figure Look (resvg vector preview) · Click Fig to return to interactive 3D"
            } else {
                studio.tool.hint()
            })
            .size(10.5)
            .style(muted_text),
        ]
        .spacing(2),
    )
    .padding([7, 11])
    .style(hud_card);

    // Top-right render style & display strip
    let style_buttons = row(RenderStyle::ALL.into_iter().map(|s| {
        let active = !studio.figure_look && studio.render_style == s;
        button(text(s.label()).size(11))
            .padding([4, 7])
            .style(control(active))
            .on_press(Action::SetRenderStyle(s))
            .into()
    }))
    .spacing(3);

    let figure_btn = button(text("Figure look").size(11))
        .padding([4, 8])
        .style(control(studio.figure_look))
        .on_press(Action::ToggleFigureLook);

    let hud_right = container(
        column![
            row![style_buttons, figure_btn].spacing(4),
            row![
                text("Labels").size(10.5).style(muted_text),
                row(LabelMode::ALL.into_iter().map(|mode| {
                    button(text(mode.label()).size(10.5))
                        .padding([3, 6])
                        .style(control(studio.label_mode == mode))
                        .on_press(Action::SetLabelMode(mode))
                        .into()
                }))
                .spacing(2),
                button(
                    text(if studio.show_hydrogens {
                        "H: On"
                    } else {
                        "H: Off"
                    })
                    .size(10.5)
                )
                .padding([3, 6])
                .style(control(studio.show_hydrogens))
                .on_press(Action::ToggleHydrogens),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(5)
        .align_x(Alignment::End),
    )
    .padding([6, 9])
    .style(hud_card);

    // Bottom-right crystallographic / axis view bar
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
    let cam_bar = container(
        row![
            row(view_dirs.iter().map(|&(lbl, dir)| {
                button(text(lbl).size(11))
                    .padding([4, 8])
                    .style(control(false))
                    .on_press(Action::LookAlong(dir))
                    .into()
            }))
            .spacing(3),
            button(text("Fit").size(11))
                .padding([4, 9])
                .style(control(false))
                .on_press(Action::FitCamera),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([5, 8])
    .style(hud_card);

    let overlay = column![
        row![hud_left, Space::new().width(Length::Fill), hud_right].align_y(Alignment::Start),
        Space::new().height(Length::Fill),
        row![Space::new().width(Length::Fill), cam_bar].align_y(Alignment::End),
    ]
    .padding(12)
    .width(Length::Fill)
    .height(Length::Fill);

    stack![vp, overlay]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn inspector_panel(studio: &Studio) -> Element<'_, Action> {
    let tabs = row(InspectorPage::ALL.into_iter().map(|page| {
        let active = studio.page == page;
        button(text(page.label()).size(12).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(control(active))
            .on_press(Action::SelectPage(page))
            .into()
    }))
    .spacing(4);

    let body: Element<'_, Action> = match studio.page {
        InspectorPage::Build => build_page(studio),
        InspectorPage::Cell => cell_page(studio),
        InspectorPage::Compute => compute_page(studio),
        InspectorPage::Input => input_page(studio),
    };

    let content = column![
        tabs,
        scrollable(container(body).padding([6, 2]).width(Length::Fill)).height(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Fill);

    container(content)
        .width(344)
        .height(Length::Fill)
        .padding([10, 12])
        .style(panel)
        .into()
}

fn build_page(studio: &Studio) -> Element<'_, Action> {
    let mut col = column![].spacing(12);

    // Selection card
    let mut sel_col = column![].spacing(6);
    if studio.selection.is_empty() {
        sel_col = sel_col.push(
            text("Click atoms in the 3D viewport to inspect coordinates, substitute elements, or edit bond lengths.")
                .size(11.5)
                .style(muted_text),
        );
    } else if studio.selection.len() == 1
        && let Some(&idx) = studio.selection.first()
        && let Some(atom) = studio.structure.atoms.get(idx)
    {
        sel_col = sel_col.push(
            text(format!(
                "Atom #{} · {} (charge {:+})",
                idx + 1,
                atom.element,
                atom.charge
            ))
            .size(12.5),
        );
        sel_col = sel_col.push(
            text(format!(
                "Cartesian: ({:.3}, {:.3}, {:.3}) Å",
                atom.xyz[0], atom.xyz[1], atom.xyz[2]
            ))
            .size(11.5)
            .font(Font::MONOSPACE),
        );
        if let Some(cell) = &studio.structure.cell
            && let Some(f) = cell.fractional(atom.xyz)
        {
            sel_col = sel_col.push(
                text(format!(
                    "Fractional: ({:.4}, {:.4}, {:.4})",
                    f[0], f[1], f[2]
                ))
                .size(11.5)
                .font(Font::MONOSPACE)
                .style(muted_text),
            );
        }
        sel_col = sel_col.push(text("Substitute element").size(11).style(muted_text));
        let mut sub_row1 = row![].spacing(4);
        for sym in ["C", "N", "O", "H", "S", "P"] {
            sub_row1 = sub_row1.push(
                button(text(sym).size(11).center())
                    .width(Length::Fill)
                    .padding([4, 2])
                    .style(control(atom.element == sym))
                    .on_press(Action::SubstituteSelected(sym.into())),
            );
        }
        let mut sub_row2 = row![].spacing(4);
        for sym in ["F", "Cl", "Si", "Ti", "Fe", "Pt"] {
            sub_row2 = sub_row2.push(
                button(text(sym).size(11).center())
                    .width(Length::Fill)
                    .padding([4, 2])
                    .style(control(atom.element == sym))
                    .on_press(Action::SubstituteSelected(sym.into())),
            );
        }
        sel_col = sel_col.push(sub_row1).push(sub_row2);
        sel_col = sel_col.push(text("Nudge ±0.25 Å").size(11).style(muted_text));
        sel_col = sel_col.push(
            row![
                nudge_btn("-x", [-0.25, 0.0, 0.0]),
                nudge_btn("+x", [0.25, 0.0, 0.0]),
                nudge_btn("-y", [0.0, -0.25, 0.0]),
                nudge_btn("+y", [0.0, 0.25, 0.0]),
                nudge_btn("-z", [0.0, 0.0, -0.25]),
                nudge_btn("+z", [0.0, 0.0, 0.25]),
            ]
            .spacing(3),
        );
    } else if studio.selection.len() == 2
        && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
        && let Some(dist) = studio.structure.measure_distance(a, b)
    {
        sel_col = sel_col.push(
            text(format!(
                "Pair #{}–#{} · Distance = {:.4} Å",
                a + 1,
                b + 1,
                dist
            ))
            .size(12.5),
        );
        sel_col = sel_col.push(
            row![
                text_input("Å", &studio.bond_length_input)
                    .on_input(Action::BondLengthInput)
                    .on_submit(Action::ApplyBondLength)
                    .style(crate::appearance::input_style)
                    .width(84)
                    .size(12)
                    .padding(5),
                button(text("Set length (Å)").size(11.5))
                    .padding([5, 9])
                    .style(control(false))
                    .on_press(Action::ApplyBondLength),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        sel_col = sel_col.push(
            row![
                button(text("Single").size(11))
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(1)),
                button(text("Double").size(11))
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(2)),
                button(text("Triple").size(11))
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(control(false))
                    .on_press(Action::SetSelectedBond(3)),
                button(text("Unbond").size(11))
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(control(false))
                    .on_press(Action::RemoveSelectedBond),
            ]
            .spacing(4),
        );
    } else {
        sel_col =
            sel_col.push(text(format!("{} atoms selected", studio.selection.len())).size(12.5));
        if let Some(readout) = studio.geometry_readout() {
            sel_col = sel_col.push(text(readout).size(11.5).font(Font::MONOSPACE));
        }
    }
    if !studio.selection.is_empty() {
        sel_col = sel_col.push(
            row![
                button(text("Delete selected").size(11.5))
                    .padding([5, 9])
                    .style(control(false))
                    .on_press(Action::DeleteSelected),
                button(text("Clear selection").size(11.5))
                    .padding([5, 9])
                    .style(control(false))
                    .on_press(Action::ClearSelection),
            ]
            .spacing(6),
        );
    }
    col = col.push(section_card("Selection & Geometry", sel_col.into()));

    // Structure actions
    let actions = column![
        row![
            button(text("Add H").size(11.5))
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(false))
                .on_press(Action::AddHydrogens),
            button(text("Remove H").size(11.5))
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(false))
                .on_press(Action::RemoveHydrogens),
        ]
        .spacing(6),
        row![
            button(text("Auto-detect bonds").size(11.5))
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(false))
                .on_press(Action::DetectBonds),
            button(text("Center").size(11.5))
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(false))
                .on_press(Action::CenterStructure),
        ]
        .spacing(6),
        button(text("Import CIF / POSCAR / XYZ / PDB…").size(11.5))
            .width(Length::Fill)
            .padding([6, 8])
            .style(control(false))
            .on_press(Action::ImportFile),
    ]
    .spacing(6);
    col = col.push(section_card("Structure Actions", actions.into()));

    // Built-in molecules & crystals gallery
    let mut presets = column![text("Molecules").size(11).style(muted_text)].spacing(4);
    for pair in Preset::MOLECULES.chunks(2) {
        let mut r = row![].spacing(4);
        for &p in pair {
            let active = studio.active_preset == Some(p);
            r = r.push(
                button(text(p.label()).size(11))
                    .width(Length::Fill)
                    .padding([5, 6])
                    .style(control(active))
                    .on_press(Action::LoadPreset(p)),
            );
        }
        presets = presets.push(r);
    }
    presets = presets.push(Space::new().height(4));
    presets = presets.push(text("Periodic Crystals & Slabs").size(11).style(muted_text));
    for p in Preset::CRYSTALS {
        let active = studio.active_preset == Some(p);
        presets = presets.push(
            button(text(p.label()).size(11.5))
                .width(Length::Fill)
                .padding([5, 8])
                .style(control(active))
                .on_press(Action::LoadPreset(p)),
        );
    }
    col = col.push(section_card("Starter Library", presets.into()));

    // Compact clickable atom list (first 30)
    let mut atom_list = column![].spacing(2);
    for (idx, atom) in studio.structure.atoms.iter().take(30).enumerate() {
        let selected = studio.selection.contains(&idx);
        atom_list = atom_list.push(
            button(
                row![
                    text(format!("{:>2} {:<2}", idx + 1, atom.element))
                        .size(11)
                        .font(Font::MONOSPACE)
                        .width(46),
                    text(format!(
                        "{:6.2} {:6.2} {:6.2}",
                        atom.xyz[0], atom.xyz[1], atom.xyz[2]
                    ))
                    .size(10.5)
                    .font(Font::MONOSPACE)
                    .style(muted_text),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding([3, 6])
            .style(control(selected))
            .on_press(Action::SelectAtomFromList(idx)),
        );
    }
    if studio.structure.atoms.len() > 30 {
        atom_list = atom_list.push(
            text(format!(
                "… and {} more atoms",
                studio.structure.atoms.len() - 30
            ))
            .size(10.5)
            .style(muted_text),
        );
    }
    col = col.push(section_card("Atoms (Å)", atom_list.into()));

    col.into()
}

fn cell_page(studio: &Studio) -> Element<'_, Action> {
    let mut col = column![].spacing(12);
    let periodic = studio.structure.cell.is_some();

    let mode_card = column![
        row![
            button(text("Molecular").size(12).center())
                .width(Length::Fill)
                .padding([6, 8])
                .style(control(!periodic))
                .on_press(Action::SetPeriodic(false)),
            button(text("Periodic Cell").size(12).center())
                .width(Length::Fill)
                .padding([6, 8])
                .style(control(periodic))
                .on_press(Action::SetPeriodic(true)),
        ]
        .spacing(6),
        text(if periodic {
            "Periodic boundary conditions enabled. Edit lattice parameters, preview/bake supercells, or add vacuum slabs."
        } else {
            "Switch to Periodic Cell to place this molecule in a unit cell box, or load a crystal preset."
        })
        .size(11)
        .style(muted_text),
    ]
    .spacing(8);
    col = col.push(section_card("Boundary Conditions", mode_card.into()));

    if let Some(cell) = &studio.structure.cell {
        let density = studio
            .structure
            .density_g_cm3()
            .map_or_else(|| "—".into(), |d| format!("{d:.3} g/cm³"));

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
                button(text("Apply cell parameters").size(11.5))
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(control(false))
                    .on_press(Action::ApplyCellParameters),
                button(
                    text(if studio.show_cell {
                        "Box: On"
                    } else {
                        "Box: Off"
                    })
                    .size(11.5)
                )
                .padding([6, 8])
                .style(control(studio.show_cell))
                .on_press(Action::ToggleShowCell),
            ]
            .spacing(6),
            text(format!(
                "Volume: {:.2} Å³ · Density: {density}",
                cell.volume()
            ))
            .size(11.5)
            .font(Font::MONOSPACE)
            .style(muted_text),
        ]
        .spacing(8);
        col = col.push(section_card("Unit Cell Lattice", lattice_card.into()));

        // Supercell Builder
        let rep = studio.repeat;
        let factor = usize::from(rep[0]) * usize::from(rep[1]) * usize::from(rep[2]);
        let baked_atoms = studio.structure.atoms.len().saturating_mul(factor);
        let supercell_card = column![
            row![
                repeat_stepper("na", 0, rep[0]),
                repeat_stepper("nb", 1, rep[1]),
                repeat_stepper("nc", 2, rep[2]),
            ]
            .spacing(6),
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
            .step(0.05_f32),
            text(format!(
                "Preview: {}×{}×{} ({baked_atoms} total atoms when baked)",
                rep[0], rep[1], rep[2]
            ))
            .size(11)
            .style(muted_text),
            row![
                button(text("Reset 1×1×1").size(11.5))
                    .padding([6, 8])
                    .style(control(false))
                    .on_press_maybe((rep != [1, 1, 1]).then_some(Action::ResetRepeat)),
                button(text("Bake supercell").size(11.5))
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(primary_button)
                    .on_press_maybe((factor > 1).then_some(Action::BakeSupercell)),
            ]
            .spacing(6),
        ]
        .spacing(8);
        col = col.push(section_card("Supercell Builder", supercell_card.into()));

        // Vacuum Slab Builder
        let slab_card = column![
            row![
                text("Axis").size(11.5).style(muted_text),
                row([(0usize, "a"), (1, "b"), (2, "c")].map(|(axis, lbl)| {
                    button(text(lbl).size(11.5).center())
                        .width(34)
                        .padding([4, 4])
                        .style(control(studio.vacuum_axis == axis))
                        .on_press(Action::SetVacuumAxis(axis))
                        .into()
                }))
                .spacing(4),
                Space::new().width(Length::Fill),
                text("Å").size(11).style(muted_text),
                text_input("12.0", &studio.vacuum_input)
                    .on_input(Action::SetVacuumInput)
                    .style(crate::appearance::input_style)
                    .width(64)
                    .size(12)
                    .padding(5),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                button(text("Add vacuum slab").size(11.5))
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(control(false))
                    .on_press(Action::AddVacuumSlab),
                button(text("Wrap to cell").size(11.5))
                    .padding([6, 8])
                    .style(control(false))
                    .on_press(Action::WrapToCell),
            ]
            .spacing(6),
        ]
        .spacing(8);
        col = col.push(section_card("Surface Slab & Wrapping", slab_card.into()));
    } else {
        // Offer quick crystal starters right here too
        let mut quick =
            column![text("Quick periodic templates").size(11).style(muted_text)].spacing(4);
        for p in Preset::CRYSTALS {
            quick = quick.push(
                button(text(p.label()).size(11.5))
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(control(false))
                    .on_press(Action::LoadPreset(p)),
            );
        }
        col = col.push(section_card("Crystal Starters", quick.into()));
    }

    col.into()
}

fn compute_page(studio: &Studio) -> Element<'_, Action> {
    let cfg = &studio.compute;
    let is_periodic = studio.structure.cell.is_some();
    let unavailable = cfg.unavailability_reason(is_periodic);

    let mut col = column![].spacing(12);

    // Backend family selector
    let family_row = row(BackendFamily::ALL.into_iter().map(|fam| {
        button(text(fam.label()).size(11.5).center())
            .width(Length::Fill)
            .padding([6, 4])
            .style(control(cfg.family == fam))
            .on_press(Action::SetBackendFamily(fam))
            .into()
    }))
    .spacing(4);

    let engine_picker: Element<'_, Action> = match cfg.family {
        BackendFamily::Mlip => column![
            text("MLIP Architecture").size(11).style(muted_text),
            crate::appearance::pick_list(
                MlipModel::ALL.as_slice(),
                Some(cfg.mlip_model),
                Action::SetMlipModel,
            )
            .width(Length::Fill)
            .text_size(12),
            text("Accelerator").size(11).style(muted_text),
            row(Device::ALL.into_iter().map(|d| {
                button(text(d.label()).size(11).center())
                    .width(Length::Fill)
                    .padding([4, 4])
                    .style(control(cfg.device == d))
                    .on_press(Action::SetDevice(d))
                    .into()
            }))
            .spacing(4),
        ]
        .spacing(6)
        .into(),
        BackendFamily::ForceField => row(ForceFieldKind::ALL.into_iter().map(|ff| {
            button(text(ff.label()).size(11.5).center())
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(cfg.force_field == ff))
                .on_press(Action::SetForceField(ff))
                .into()
        }))
        .spacing(6)
        .into(),
        BackendFamily::Xtb => row(XtbMethod::ALL.into_iter().map(|m| {
            button(text(m.label()).size(11.5).center())
                .width(Length::Fill)
                .padding([5, 6])
                .style(control(cfg.xtb_method == m))
                .on_press(Action::SetXtbMethod(m))
                .into()
        }))
        .spacing(6)
        .into(),
    };

    let task_grid = column![
        text("Calculation Task").size(11).style(muted_text),
        row(
            [ComputeTask::SinglePoint, ComputeTask::GeometryOpt].map(|t| {
                button(text(t.label()).size(11.5).center())
                    .width(Length::Fill)
                    .padding([5, 6])
                    .style(control(cfg.task == t))
                    .on_press(Action::SetComputeTask(t))
                    .into()
            })
        )
        .spacing(4),
        row(
            [ComputeTask::CellOpt, ComputeTask::MolecularDynamics].map(|t| {
                button(text(t.label()).size(11.5).center())
                    .width(Length::Fill)
                    .padding([5, 6])
                    .style(control(cfg.task == t))
                    .on_press(Action::SetComputeTask(t))
                    .into()
            })
        )
        .spacing(4),
    ]
    .spacing(4);

    let params_row = row![
        labeled_input("Fmax (eV/Å)", &cfg.fmax_input, Action::SetFmaxInput),
        labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
        labeled_input("T (K)", &cfg.temp_k_input, Action::SetTempInput),
    ]
    .spacing(6);

    let mut engine_card = column![family_row, engine_picker, task_grid, params_row].spacing(10);
    if let Some(reason) = unavailable {
        engine_card = engine_card.push(text(reason).size(11).style(error_text));
    }
    engine_card = engine_card.push(
        button(
            text(format!("Run {} · {}", cfg.task.label(), cfg.family.label()))
                .size(12.5)
                .center(),
        )
        .width(Length::Fill)
        .padding([8, 12])
        .style(primary_button)
        .on_press_maybe(unavailable.is_none().then_some(Action::RunCompute)),
    );
    col = col.push(section_card("Potential & Task", engine_card.into()));

    // Results card
    if let Some(res) = &studio.compute_result {
        let mut res_col = column![
            text(format!("{} · {}", res.engine_label, res.task.label())).size(11.5),
            row![
                text("Energy").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{:.4} eV", res.energy_ev))
                    .size(12)
                    .font(Font::MONOSPACE),
            ],
            row![
                text("Max force").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{:.4} eV/Å", res.fmax_ev_a))
                    .size(12)
                    .font(Font::MONOSPACE),
            ],
        ]
        .spacing(4);
        if let Some(p) = res.pressure_gpa {
            res_col = res_col.push(row![
                text("Stress / P").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{p:+.2} GPa")).size(12).font(Font::MONOSPACE),
            ]);
        }
        res_col = res_col.push(
            text(format!(
                "Steps: {} · {}",
                res.steps.len().saturating_sub(1),
                if res.converged {
                    "Converged"
                } else {
                    "Stopped at max steps"
                }
            ))
            .size(11)
            .style(muted_text),
        );
        // Compact convergence table (first, middle, last steps)
        if res.steps.len() > 1 {
            let mut trace = String::new();
            let step_stride = (res.steps.len() / 6).max(1);
            for (idx, pt) in res.steps.iter().enumerate() {
                if idx == 0 || idx + 1 == res.steps.len() || idx % step_stride == 0 {
                    trace.push_str(&format!(
                        "#{:>2}  E={:>8.3} eV  Fmax={:.4}\n",
                        pt.step, pt.energy_ev, pt.fmax_ev_a
                    ));
                }
            }
            res_col = res_col.push(
                container(
                    text(trace.trim_end().to_owned())
                        .size(10.5)
                        .font(Font::MONOSPACE),
                )
                .width(Length::Fill)
                .padding(6)
                .style(code_surface),
            );
        }
        res_col = res_col.push(text(&res.note).size(10.5).style(muted_text));
        col = col.push(section_card("Calculation Results", res_col.into()));
    }

    // MLIP Worker Protocol Integration Seam
    if cfg.family == BackendFamily::Mlip {
        let mut proto = column![
            text("Worker stdio command (reshiki.mlip.v1 JSONL)")
                .size(11)
                .style(muted_text),
            text_input("worker command", &cfg.worker_cmd)
                .on_input(Action::SetWorkerCmd)
                .style(crate::appearance::input_style)
                .size(11.5)
                .padding(5),
            button(
                text(if cfg.show_protocol {
                    "Hide JSONL request payload"
                } else {
                    "Inspect JSONL request payload"
                })
                .size(11),
            )
            .padding([4, 8])
            .style(control(cfg.show_protocol))
            .on_press(Action::ToggleProtocolPreview),
        ]
        .spacing(6);
        if cfg.show_protocol {
            let payload = mlip_protocol_preview(&studio.structure, cfg);
            proto = proto.push(
                container(text(payload).size(10).font(Font::MONOSPACE))
                    .width(Length::Fill)
                    .padding(7)
                    .style(code_surface),
            );
        }
        col = col.push(section_card("MLIP Backend Protocol", proto.into()));
    }

    col.into()
}

fn input_page(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    let mut col = column![].spacing(10);

    let mol_row = row(InputFormat::MOLECULAR.into_iter().map(|fmt| {
        button(text(fmt.label()).size(11).center())
            .width(Length::Fill)
            .padding([5, 3])
            .style(control(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
    }))
    .spacing(3);

    let per_row = row(InputFormat::PERIODIC_AND_MLIP.into_iter().map(|fmt| {
        button(text(fmt.label()).size(10.5).center())
            .width(Length::Fill)
            .padding([5, 2])
            .style(control(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
    }))
    .spacing(3);

    let mut cfg_col = column![
        text("Molecular QC").size(10.5).style(muted_text),
        mol_row,
        text("Periodic DFT & MLIP").size(10.5).style(muted_text),
        per_row,
    ]
    .spacing(5);

    match inp.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess => {
            cfg_col = cfg_col.push(
                row(
                    [QcJob::SinglePoint, QcJob::Optimize, QcJob::OptFreq].map(|job| {
                        button(text(job.label()).size(10.5).center())
                            .width(Length::Fill)
                            .padding([4, 3])
                            .style(control(inp.qc_job == job))
                            .on_press(Action::SetQcJob(job))
                            .into()
                    }),
                )
                .spacing(3),
            );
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
                    labeled_input("Mult", &inp.multiplicity, |v| {
                        Action::InputField(InputField::Multiplicity, v)
                    }),
                ]
                .spacing(6),
            );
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
            cfg_col = cfg_col.push(
                row![
                    button(text("Fractional (Direct)").size(11).center())
                        .width(Length::Fill)
                        .padding([4, 6])
                        .style(control(inp.direct_coords))
                        .on_press(Action::SetDirectCoords(true)),
                    button(text("Cartesian (Å)").size(11).center())
                        .width(Length::Fill)
                        .padding([4, 6])
                        .style(control(!inp.direct_coords))
                        .on_press(Action::SetDirectCoords(false)),
                ]
                .spacing(4),
            );
        }
        InputFormat::AseMlip => {
            cfg_col = cfg_col.push(
                text(format!(
                    "Synced to Compute tab: {} · {} · device {}",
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

    col = col.push(section_card("Calculation Input", cfg_col.into()));

    // Generated preview + file switcher + Copy / Save
    match generate_files(&studio.structure, inp, &studio.compute) {
        Ok(files) => {
            let active_idx = inp.active_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(6);
            if files.len() > 1 {
                prev_col = prev_col.push(
                    row(files.iter().enumerate().map(|(i, f)| {
                        button(text(f.name.clone()).size(11))
                            .padding([4, 8])
                            .style(control(i == active_idx))
                            .on_press(Action::SelectInputFile(i))
                            .into()
                    }))
                    .spacing(4),
                );
            }
            if let Some(active) = files.get(active_idx) {
                prev_col = prev_col.push(
                    container(
                        scrollable(
                            text(active.text.clone())
                                .size(10.0)
                                .font(Font::MONOSPACE)
                                .wrapping(text::Wrapping::None),
                        )
                        .direction(scrollable::Direction::Both {
                            vertical: scrollable::Scrollbar::default(),
                            horizontal: scrollable::Scrollbar::default(),
                        })
                        .height(240),
                    )
                    .width(Length::Fill)
                    .padding(8)
                    .style(code_surface),
                );
                prev_col = prev_col.push(
                    row![
                        button(text(format!("Copy {}", active.name)).size(11.5))
                            .width(Length::Fill)
                            .padding([6, 8])
                            .style(control(false))
                            .on_press(Action::CopyActiveInput),
                        button(text("Save file…").size(11.5))
                            .width(Length::Fill)
                            .padding([6, 8])
                            .style(primary_button)
                            .on_press(Action::SaveActiveInput),
                    ]
                    .spacing(6),
                );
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

fn status_bar(studio: &Studio) -> Element<'_, Action> {
    let geom = studio
        .geometry_readout()
        .unwrap_or_else(|| "Orbit: drag · Pan: right-drag · Zoom: scroll".into());

    let bar = row![
        text(&studio.status).size(11.5),
        Space::new().width(Length::Fill),
        text(geom)
            .size(11.5)
            .font(Font::MONOSPACE)
            .style(muted_text),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .padding([6, 14])
        .style(panel)
        .into()
}

fn section_card<'a>(title: &'static str, content: Element<'a, Action>) -> Element<'a, Action> {
    container(
        column![
            text(title)
                .size(11.5)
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
    .padding(10)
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
            .size(12)
            .padding(5),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

fn repeat_stepper(label: &'static str, axis: usize, value: u8) -> Element<'static, Action> {
    column![
        text(label).size(10.5).style(muted_text).center(),
        row![
            button(text("−").size(12).center())
                .width(24)
                .padding([3, 0])
                .style(control(false))
                .on_press_maybe(
                    (value > 1).then_some(Action::SetRepeat(axis, value.saturating_sub(1)))
                ),
            text(value.to_string()).size(12.5).width(22).center(),
            button(text("+").size(12).center())
                .width(24)
                .padding([3, 0])
                .style(control(false))
                .on_press_maybe(
                    (value < 5).then_some(Action::SetRepeat(axis, value.saturating_add(1)))
                ),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    ]
    .spacing(3)
    .align_x(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn nudge_btn(label: &'static str, delta: [f64; 3]) -> Element<'static, Action> {
    button(text(label).size(10.5).center())
        .width(Length::Fill)
        .padding([4, 2])
        .style(control(false))
        .on_press(Action::NudgeSelected(delta))
        .into()
}

fn v_divider() -> Element<'static, Action> {
    container(Space::new().width(1).height(20))
        .style(|theme: &Theme| container::Style {
            background: Some(
                if crate::appearance::is_dark(theme) {
                    Color::from_rgb8(50, 58, 66)
                } else {
                    Color::from_rgb8(212, 218, 224)
                }
                .into(),
            ),
            ..Default::default()
        })
        .into()
}

fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let dark = crate::appearance::is_dark(theme);
    let disabled = matches!(status, button::Status::Disabled);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let bg = if disabled {
        if dark {
            Color::from_rgb8(42, 49, 56)
        } else {
            Color::from_rgb8(204, 212, 218)
        }
    } else if dark {
        if hovered {
            Color::from_rgb8(96, 208, 178)
        } else {
            Color::from_rgb8(64, 178, 148)
        }
    } else if hovered {
        Color::from_rgb8(13, 108, 92)
    } else {
        Color::from_rgb8(17, 126, 108)
    };
    button::Style {
        background: Some(bg.into()),
        text_color: if disabled {
            Color::from_rgb8(130, 140, 150)
        } else if dark {
            Color::from_rgb8(14, 22, 20)
        } else {
            Color::WHITE
        },
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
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
                Color::from_rgb8(248, 250, 252)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(46, 53, 62)
            } else {
                Color::from_rgb8(218, 224, 230)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

fn hud_card(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgba(0.10, 0.12, 0.15, 0.88)
            } else {
                Color::from_rgba(0.99, 0.995, 1.0, 0.90)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgba(0.32, 0.38, 0.44, 0.7)
            } else {
                Color::from_rgba(0.75, 0.80, 0.85, 0.85)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

fn pill_surface(theme: &Theme) -> container::Style {
    let dark = crate::appearance::is_dark(theme);
    container::Style {
        background: Some(
            if dark {
                Color::from_rgb8(26, 54, 48)
            } else {
                Color::from_rgb8(224, 242, 236)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(70, 170, 144)
            } else {
                Color::from_rgb8(120, 190, 172)
            },
            width: 1.0,
            radius: 12.0.into(),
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
                Color::from_rgb8(241, 244, 247)
            }
            .into(),
        ),
        border: Border {
            color: if dark {
                Color::from_rgb8(42, 48, 56)
            } else {
                Color::from_rgb8(210, 216, 222)
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

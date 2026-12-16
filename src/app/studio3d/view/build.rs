//! Build inspector for fragments, selections, internal coordinates and atom editing.
mod geometries;
mod templates;

use super::super::polymer::{MonomerKind, PolymerArchitecture, PolymerTacticity};
use super::super::structure::{CoordMoveMode, ElementGeometry, FragmentCategory, SmartSelectKind};
use super::super::viewport::Tool;
use super::super::{Action, BuildPalette, Studio};
#[cfg(not(target_arch = "wasm32"))]
use super::run_scan_button;
use super::{
    blue_pill_surface, destructive_button, full_button, labeled_input, neutral_pill_surface,
    notice_surface, section_card, section_card_lazy, segmented_pair, segmented_pair_fill, semibold,
    stepper_capsule, studio_hint, tab_row, toggle_button,
};
use crate::app::workspace::{control, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{
    Space, button, checkbox, column, container, row, slider, text, text_input, tooltip,
};
use iced::{Alignment, Element, Font, Length};

pub(super) fn build_page<'a>(
    studio: &'a Studio,
    clipboard: Option<&'a super::GroupClipboard>,
) -> Element<'a, Action> {
    let mut col = column![].spacing(10);
    if let Some(copy) = clipboard {
        let clear = reshiki::accessibility::button(
            "studio3d-clear-copied-group",
            "Clear copied group",
            text("Clear").size(11),
        )
        .padding([3, 8])
        .style(secondary)
        .on_press(Action::ClearCopiedGroup);
        let mut card = column![
            row![
                super::super::viewport::group_thumbnail(copy.group.clone()),
                column![
                    text("Copied group").font(semibold()).size(12.5),
                    text(copy.formula.as_str()).size(12.5)
                ]
                .spacing(3)
                .width(Length::Fill),
                clear,
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        ]
        .spacing(7);
        if studio.structure.cell.is_some() {
            card = card.push(
                text("Open a molecular structure to use this group.")
                    .size(11)
                    .style(muted_text),
            );
        } else if !matches!(studio.tool, Tool::Select | Tool::Measure)
            || studio.dragging_snapshot.is_some()
        {
            card = card.push(
                reshiki::accessibility::button(
                    "studio3d-pick-group-target",
                    "Select an H or methyl to replace",
                    text("Select an H or CH₃ to replace")
                        .size(11.5)
                        .center()
                        .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 7])
                .style(secondary)
                .on_press(Action::SetTool(Tool::Select)),
            );
        } else if let &[target] = studio.selection.as_slice() {
            match copy.preview(studio, target) {
                Ok(plan) => {
                    let what = if plan.removed.len() > 1 { "CH₃" } else { "H" };
                    let title = format!("Replace {what} #{} with {}", target + 1, copy.formula);
                    card = card.push(
                        text("Dotted circles mark the atoms to replace. Use Fit to see the whole group.")
                            .size(11)
                            .style(muted_text),
                    );
                    card = card.push(
                        reshiki::accessibility::button(
                            "studio3d-attach-copied-group",
                            title.clone(),
                            text(title).size(11.5).center().width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 8])
                        .style(primary)
                        .on_press(Action::AttachCopiedGroup {
                            owner: studio.image_owner,
                            target,
                            group: copy.group.clone(),
                        }),
                    );
                }
                Err(reason) => {
                    let hint = if studio
                        .structure
                        .atoms
                        .get(target)
                        .is_some_and(|a| a.copy_edit().is_some())
                    {
                        "Select another terminal H or CH₃ to reuse this group.".to_owned()
                    } else {
                        reason
                    };
                    card = card.push(text(hint).size(11).style(muted_text));
                }
            }
        } else {
            card = card.push(text("Select an H or terminal CH₃ in this or another Studio tab to preview the replacement.").size(11).style(muted_text));
        }
        col = col.push(
            container(card)
                .width(Length::Fill)
                .padding(10)
                .style(notice_surface),
        );
    }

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
            let table_id = "studio3d-build-table";
            let expanded = studio.periodic_picker_opener.is_some();
            let geom_options = ElementGeometry::options_for(&studio.active_element);
            const QUICK_METALS: [&str; 10] =
                ["Fe", "Co", "Ni", "Cu", "Ru", "Rh", "Pd", "Ir", "Pt", "Au"];
            let mut metal_rows = column![].spacing(3);
            for chunk in QUICK_METALS.chunks(5) {
                let mut r = row![].spacing(3);
                for &sym in chunk {
                    let active = studio.active_element == sym;
                    r = r.push(
                        full_button(sym, 11.0, [3, 4])
                            .style(control(active))
                            .on_press(Action::SetActiveElement(sym.to_owned())),
                    );
                }
                metal_rows = metal_rows.push(r);
            }
            let element = &studio.active_element;
            let formula = if studio.active_geometry == ElementGeometry::Bare {
                format!("{element} · {}", super::element_name(element))
            } else {
                let free = studio.active_geometry.fragment_preview(element, false);
                let attached = studio.active_geometry.fragment_preview(element, true);
                format!("{element} · {free} / {attached}")
            };
            build_card = build_card
                .push(
                    row![
                        text(formula)
                        .size(12.5)
                        .font(semibold()),
                        Space::new().width(Length::Fill),
                        button(text("Add valence (+H)").size(10.5))
                            .padding([3, 7])
                            .style(control(studio.tool == Tool::AddValence))
                            .on_press(Action::SetTool(Tool::AddValence)),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(
                    text(studio.active_geometry.full_label())
                        .size(10.5)
                        .style(muted_text),
                )
                .push(geometries::picker(
                    &studio.active_element,
                    studio.active_geometry,
                    geom_options,
                ))
                .push(
                    row![
                        text("Common metals").size(10.5).style(muted_text),
                        Space::new().width(Length::Fill),
                        reshiki::accessibility::button(
                            table_id,
                            "Periodic table, all 118 elements",
                            text("Periodic table…").size(10.5),
                        )
                            .expanded(expanded)
                            .padding([2, 6])
                            .style(control(expanded))
                            .on_press(Action::SetPeriodicPicker((!expanded).then_some(table_id))),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(metal_rows)
                .push(
                    text("Click H to substitute, click atom to attach (Alt+click replaces), or click empty space.")
                        .size(10.5)
                        .style(muted_text),
                );
        }
        BuildPalette::FunctionalGroup => {
            let cat_track = container(
                row(FragmentCategory::ALL.into_iter().map(|cat| {
                    let selected = studio.fragment_category == cat;
                    reshiki::accessibility::button(
                        format!("studio3d-category-{cat:?}"),
                        cat.label(),
                        text(cat.label()).size(10.5).width(Length::Fill).center(),
                    )
                    .checked(selected)
                    .width(Length::Fill)
                    .padding([3, 4])
                    .style(segment(selected))
                    .on_press(Action::SelectFragmentCategory(cat))
                    .into()
                }))
                .spacing(2),
            )
            .width(Length::Fill)
            .padding(2)
            .style(segment_track);
            build_card = build_card.push(cat_track).push(templates::picker(
                studio.fragment_category,
                studio.active_fragment,
                studio.fragment_attach_site,
            ));
            if let &[idx] = studio.selection.as_slice()
                && let Some(atom) = studio.structure.atoms.get(idx)
            {
                let analysis = studio.atom_analysis(idx);
                let error = analysis.attachment_error;
                let action_label = if let Some(reason) = error {
                    reason.to_string()
                } else {
                    studio.active_fragment.target_label_at(
                        idx,
                        &atom.element,
                        atom.element == "H" || analysis.replaces_methyl,
                        studio.fragment_attach_site,
                    )
                };
                build_card = build_card.push(
                    reshiki::accessibility::button(
                        "studio3d-attach-fragment",
                        action_label.clone(),
                        text(action_label).size(11.5).width(Length::Fill).center(),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(secondary)
                    .on_press_maybe(
                        error
                            .is_none()
                            .then_some(Action::AttachActiveFragmentToSelected),
                    ),
                );
            }
            if let Some(site_card) =
                templates::attach_site_picker(studio.active_fragment, studio.fragment_attach_site)
            {
                build_card = build_card.push(site_card);
            }
            build_card = build_card.push(
                text(format!(
                    "{} Alt-click to place freely. Alt + scroll adjusts depth.",
                    studio
                        .active_fragment
                        .placement_hint_at(studio.fragment_attach_site)
                ))
                .size(10.5)
                .style(muted_text),
            );
        }
    }
    let mut build_fragment_section =
        Some(section_card(studio, "Build Fragment", build_card.into()));
    let prioritize_coord_editor = studio.selection.len() >= 2 || studio.tool == Tool::Measure;
    if !prioritize_coord_editor && let Some(sec) = build_fragment_section.take() {
        col = col.push(sec);
    }

    // 1. Selection & Internal Coordinates card (GaussView-style Bond / Angle / Dihedral editor).
    let element = |i: usize| {
        studio
            .structure
            .atoms
            .get(i)
            .map_or("?", |a| a.element.as_str())
    };
    let mut sel_col = column![].spacing(8);
    if let Some((_, bond)) = studio.selected_dative_bond() {
        let checked = bond.order == reshiki::bonds::DATIVE;
        let label = format!(
            "Dative · {} #{} → {} #{}",
            element(bond.a),
            bond.a + 1,
            element(bond.b),
            bond.b + 1
        );
        let toggle = Action::SetSelectedBond(if checked { 1 } else { reshiki::bonds::DATIVE });
        let click = toggle.clone();
        sel_col = sel_col.push(
            reshiki::accessibility::button(
                "studio3d-dative",
                label.clone(),
                checkbox(checked)
                    .label(label)
                    .size(14)
                    .text_size(12)
                    .on_toggle(move |_| click.clone()),
            )
            .checked(checked)
            .on_press(toggle)
            .padding(0)
            .style(|theme: &iced::Theme, _| button::Style {
                text_color: theme.palette().text,
                ..Default::default()
            }),
        );
    }
    if let &[a, b] = studio.selection.as_slice()
        && matches!(studio.tool, Tool::Select | Tool::Measure)
        && studio.structure.cell.is_none()
        && studio
            .structure
            .bonds
            .iter()
            .any(|bond| bond.order == 1 && bond.connects(a, b))
    {
        match studio.selected_group() {
            Ok(group) => {
                let label = format!("Copy group from {} #{}", element(b), b + 1);
                let copy = reshiki::accessibility::button(
                    "studio3d-copy-group",
                    label.clone(),
                    text(label).size(11.5).center().width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(secondary)
                .on_press(Action::CopyGroup);
                let hint = text(format!(
                    "{} #{} stays behind. Swap to copy the other side.",
                    element(a),
                    a + 1
                ))
                .size(11.)
                .style(muted_text);
                sel_col = sel_col.push(
                    row![
                        super::super::viewport::group_thumbnail(group),
                        column![copy, hint].spacing(5).width(Length::Fill),
                    ]
                    .align_y(Alignment::Center)
                    .spacing(10),
                );
            }
            Err(reason) => {
                sel_col = sel_col.push(text(reason).size(11).style(muted_text));
            }
        }
    }
    if studio.selection.is_empty() {
        sel_col = sel_col.push(
            text("Shift-click a second atom to edit a bond or copy a group. Select 3 atoms for an angle or 4 for a dihedral.")
                .size(11.5)
                .style(muted_text),
        );
    } else if let &[idx] = studio.selection.as_slice()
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
                    .font(semibold()),
                Space::new().width(Length::Fill),
                status_badge,
            ]
            .align_y(Alignment::Center),
        );
        let analysis = studio.atom_analysis(idx);
        if let Some(cn) = &analysis.coordination {
            let summary = if studio.dragging_snapshot.is_some() {
                "Coordination updates on release".to_owned()
            } else {
                cn.clone()
            };
            sel_col = sel_col.push(text(summary).size(10.5).style(muted_text));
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
                    full_button(sym, 11.5, [4, 2])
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
        if analysis.stereocenter {
            sel_col = sel_col.push(
                full_button("Invert stereocenter (R/S)", 11.5, [5, 8])
                    .style(secondary)
                    .on_press(Action::InvertStereocenter),
            );
        }
    } else if let &[a, b] = studio.selection.as_slice()
        && let Some(dist) = studio.structure.measure_distance(a, b)
    {
        let el_a = element(a);
        let el_b = element(b);
        sel_col = sel_col.push(
            coord_header(
                text(format!("Bond {el_a} #{} – {el_b} #{}", a + 1, b + 1)).size(12),
                format!("{dist:.3} Å"),
            )
            .spacing(5),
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
            row([
                ("1", Action::SetSelectedBond(1)),
                ("2", Action::SetSelectedBond(2)),
                ("3", Action::SetSelectedBond(3)),
                ("×", Action::RemoveSelectedBond),
            ]
            .map(|(label, action)| {
                button(text(label).size(11).center())
                    .width(26)
                    .padding([4, 0])
                    .style(control(false))
                    .on_press(action)
                    .into()
            }))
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
    } else if let &[a, b, c] = studio.selection.as_slice()
        && let Some(ang) = studio.structure.measure_angle_deg(a, b, c)
    {
        let el_a = element(a);
        let el_c = element(c);
        sel_col = sel_col.push(
            coord_header(
                text(format!("Angle #{}–#{}–#{}", a + 1, b + 1, c + 1)).size(12),
                format!("{ang:.1}°"),
            )
            .spacing(5),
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
        sel_col = sel_col.push(angle_input(
            &studio.bond_angle_input,
            Action::BondAngleInput,
            Action::ApplyBondAngle,
        ));
        sel_col = sel_col.push(coord_end_controls(
            studio,
            format!("{el_a} #{}", a + 1),
            format!("{el_c} #{}", c + 1),
        ));
    } else if let &[a, b, c, d] = studio.selection.as_slice()
        && let Some(dih) = studio.structure.measure_dihedral_deg(a, b, c, d)
    {
        let el_a = element(a);
        let el_d = element(d);
        let el_b = element(b);
        let el_c = element(c);
        sel_col = sel_col.push(
            coord_header(
                text(format!(
                    "Dihedral {el_a}#{}–{el_b}#{}–{el_c}#{}–{el_d}#{}",
                    a + 1,
                    b + 1,
                    c + 1,
                    d + 1
                ))
                .size(11.5),
                format!("{dih:+.1}°"),
            )
            .spacing(4),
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
        sel_col = sel_col.push(angle_input(
            &studio.dihedral_input,
            Action::DihedralInput,
            Action::ApplyDihedral,
        ));
        sel_col = sel_col.push(coord_end_controls(
            studio,
            format!("{el_a} #{}", a + 1),
            format!("{el_d} #{}", d + 1),
        ));
    }

    if (2..=4).contains(&studio.selection.len()) {
        let relax_unavailable = studio.clean_unavailable(true);
        let relax_active = studio.relax_after_edit;
        let relax_now_btn = if studio.clean_job.running() {
            full_button("Cancel", 11.0, [5, 6])
                .style(destructive_button)
                .on_press(Action::CancelClean)
        } else {
            full_button("Relax now", 11.0, [5, 6])
                .style(secondary)
                .on_press_maybe(relax_unavailable.is_none().then_some(Action::RelaxNow))
        };
        sel_col = sel_col.push(
            row![
                studio_hint(
                    full_button(if relax_active {
                            "Relax after edit: On"
                        } else {
                            "Relax after edit"
                        }, 11.0, [5, 6])
                    .style(toggle_button(relax_active))
                    .on_press_maybe(relax_unavailable.is_none().then_some(Action::ToggleRelaxAfterEdit)),
                    relax_unavailable.unwrap_or("After editing, relax surrounding atoms while holding this coordinate, frozen coordinates and frozen atoms"),
                    tooltip::Position::Top,
                ),
                studio_hint(
                    relax_now_btn,
                    if studio.clean_job.running() {
                        "Cancel geometry cleanup"
                    } else {
                        relax_unavailable.unwrap_or("Relax now while holding this coordinate, frozen coordinates and frozen atoms")
                    },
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
                        .style(toggle_button(is_coord_frozen))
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
                    full_button("Add scan", 11.0, [5, 6])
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
                    studio.compute_job.running(),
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
            full_button(kind.label(), 10.5, [4, 3])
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
        if studio.analysis().is_slab {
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
                full_button(freeze_atom_lbl, 11.5, [6, 4])
                    .style(secondary)
                    .on_press(Action::ToggleFreezeSelected),
                full_button("Duplicate", 11.5, [6, 4])
                    .style(secondary)
                    .on_press(Action::DuplicateSelected),
                full_button("Deselect", 11.5, [6, 4])
                    .style(secondary)
                    .on_press(Action::ClearSelection),
                full_button("Delete", 11.5, [6, 4])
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
    col = col.push(section_card(studio, sel_title, sel_col.into()));
    if let Some(sec) = build_fragment_section.take() {
        col = col.push(sec);
    }

    // 2. Uniform 3×2 Structure Actions grid (inapplicable actions cleanly disabled on empty/periodic).
    let has_atoms = !studio.structure.atoms.is_empty();
    let analysis = studio.analysis();
    let can_sym = analysis.point_group.is_some();
    let sym_label = if studio.dragging_snapshot.is_none()
        && let Some(group) = &analysis.point_group
    {
        format!("Symmetrize ({group})")
    } else {
        "Symmetrize".into()
    };
    let clean_btn = if studio.clean_job.running() {
        studio_hint(
            full_button("Cancel clean", 11.5, [6, 4])
                .style(destructive_button)
                .on_press(Action::CancelClean),
            "Cancel geometry cleanup",
            tooltip::Position::Top,
        )
    } else {
        let unavailable = studio.clean_unavailable(false);
        studio_hint(
            full_button("Clean", 11.5, [6, 4])
                .style(secondary)
                .on_press_maybe((has_atoms && unavailable.is_none()).then_some(Action::QuickCleanGeometry)),
            unavailable.unwrap_or(if cfg!(target_arch = "wasm32") {
                "Clean with Local Preview while preserving frozen atoms"
            } else {
                "Clean geometry with the best available engine while preserving frozen atoms and internal coordinates"
            }),
            tooltip::Position::Top,
        )
    };
    let row1 = row![
        clean_btn,
        full_button("+H", 11.5, [6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::AddHydrogens)),
        full_button("−H", 11.5, [6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::RemoveHydrogens)),
    ]
    .spacing(5);
    let row2 = row![
        full_button("Auto-bond", 11.5, [6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::DetectBonds)),
        full_button("Center", 11.5, [6, 4])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::CenterStructure)),
        full_button(sym_label, 11.5, [6, 4])
            .style(secondary)
            .on_press_maybe(can_sym.then_some(Action::SymmetrizeStructure)),
    ]
    .spacing(5);
    col = col.push(section_card(
        studio,
        "Structure Actions",
        column![row1, row2].spacing(5).into(),
    ));

    col = col.push(section_card(
        studio,
        "Polymer Builder",
        polymer_builder_card(studio),
    ));
    if has_atoms {
        col = col.push(section_card_lazy(studio, "Atoms Table", || {
            atom_table(studio)
        }));
    }
    col.into()
}

fn polymer_builder_card(studio: &Studio) -> Element<'_, Action> {
    let arch_track = tab_row(
        PolymerArchitecture::ALL.map(|a| {
            (
                a.label(),
                studio.polymer_arch == a,
                Action::SetPolymerArch(a),
            )
        }),
        11.0,
        [4, 4],
    )
    .padding(2);

    let tac_track = tab_row(
        PolymerTacticity::ALL.map(|t| {
            (
                t.label(),
                studio.polymer_tacticity == t,
                Action::SetPolymerTacticity(t),
            )
        }),
        11.0,
        [4, 4],
    )
    .padding(2);

    let mut card = column![
        text("Architecture").size(10.5).style(muted_text),
        arch_track,
        row![
            column![
                text("Monomer A").size(10.5).style(muted_text),
                crate::appearance::pick_list(
                    MonomerKind::ALL.as_slice(),
                    Some(studio.polymer_monomer_a),
                    Action::SetPolymerMonomerA,
                )
                .width(Length::Fill)
                .text_size(11.5),
            ]
            .spacing(2)
            .width(Length::Fill),
            container(labeled_input(
                "Units (n)",
                &studio.polymer_degree_input,
                Action::SetPolymerDegree
            ))
            .width(68),
        ]
        .spacing(6)
        .align_y(Alignment::End),
    ]
    .spacing(6);

    if studio.polymer_arch != PolymerArchitecture::Homo {
        card = card.push(
            column![
                text("Monomer B").size(10.5).style(muted_text),
                crate::appearance::pick_list(
                    MonomerKind::ALL.as_slice(),
                    Some(studio.polymer_monomer_b),
                    Action::SetPolymerMonomerB,
                )
                .width(Length::Fill)
                .text_size(11.5),
            ]
            .spacing(2),
        );
    }

    card =
        card.push(column![text("Tacticity").size(10.5).style(muted_text), tac_track,].spacing(2));
    card = card.push(
        full_button("Build polymer chain", 12.0, [6, 10])
            .style(primary)
            .on_press(Action::BuildPolymerChain),
    );
    card.into()
}

fn atom_table(studio: &Studio) -> Element<'_, Action> {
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
    let element_width = if studio.analysis().has_isotopes {
        36
    } else {
        26
    };
    let table_header = row![
        text("#").size(10).style(muted_text).width(24),
        text("El").size(10).style(muted_text).width(element_width),
        text(hdr_labels.0).size(10).style(muted_text).width(62),
        text(hdr_labels.1).size(10).style(muted_text).width(62),
        text(hdr_labels.2).size(10).style(muted_text).width(62),
        text("Fix").size(10).style(muted_text).width(24),
    ]
    .spacing(4);

    let filter = studio.atom_filter.trim().to_ascii_lowercase();
    let atoms = &studio.structure.atoms;
    let limit = if studio.show_all_atoms || !filter.is_empty() {
        atoms.len()
    } else {
        8
    };

    let mut rows = column![].spacing(2);
    for (idx, atom) in atoms.iter().enumerate().take(limit) {
        if !filter.is_empty()
            && !atom.element.to_ascii_lowercase().contains(&filter)
            && !(idx + 1).to_string().contains(&filter)
        {
            continue;
        }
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
                    text(atom.display_symbol())
                        .size(10.5)
                        .font(Font::MONOSPACE)
                        .width(element_width),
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
    if filter.is_empty() && atoms.len() > 8 {
        atom_card = atom_card.push(
            full_button(
                if studio.show_all_atoms {
                    "Show fewer atoms".to_owned()
                } else {
                    format!("Show all {} atoms", atoms.len())
                },
                11.5,
                [5, 8],
            )
            .style(control(false))
            .on_press(Action::ToggleShowAllAtoms),
        );
    }
    atom_card.into()
}

fn coord_header<'a>(title: iced::widget::Text<'a>, value: String) -> iced::widget::Row<'a, Action> {
    row![
        title,
        Space::new().width(Length::Fill),
        text(value).size(12).font(Font::MONOSPACE),
        studio_hint(
            reshiki::accessibility::button(
                "studio3d-reverse-copy",
                "Reverse atom order",
                text("Swap").size(10)
            )
            .padding([2, 6])
            .style(control(false))
            .on_press(Action::ReverseSelection),
            "Reverse atom pick order",
            tooltip::Position::Top,
        ),
    ]
    .align_y(Alignment::Center)
}

fn angle_input(value: &str, on_input: fn(String) -> Action, apply: Action) -> Element<'_, Action> {
    row![
        text_input("deg", value)
            .on_input(on_input)
            .on_submit(apply.clone())
            .style(crate::appearance::input_style)
            .width(84)
            .size(12)
            .padding(5),
        button(text("Set °").size(11.5))
            .padding([5, 10])
            .style(primary)
            .on_press(apply),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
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
                let btn = full_button(m.label(), 10.5, [3, 4])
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

fn nudge_btn(label: &'static str, delta: [f64; 3]) -> Element<'static, Action> {
    full_button(label, 11.0, [4, 2])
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

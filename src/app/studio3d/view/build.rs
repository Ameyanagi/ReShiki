//! Build inspector for fragments, selections, internal coordinates and atom editing.
use super::super::structure::{
    Atom3, CoordMoveMode, ElementGeometry, FragmentCategory, FragmentKind, SmartSelectKind,
};
use super::super::viewport::Tool;
use super::super::{Action, BuildPalette, Studio};
#[cfg(not(target_arch = "wasm32"))]
use super::run_scan_button;
use super::{
    blue_pill_surface, destructive_button, labeled_input, neutral_pill_surface, notice_surface,
    section_card, segmented_pair, segmented_pair_fill, stepper_capsule, studio_hint,
};
use crate::app::workspace::{control, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{Space, button, column, container, row, slider, text, text_input, tooltip};
use iced::{Alignment, Element, Font, Length};

pub(super) fn build_page(studio: &Studio) -> Element<'_, Action> {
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
                let error = studio
                    .structure
                    .fragment_attachment_error(idx, studio.active_fragment);
                let action_label = if let Some(reason) = error {
                    reason.to_string()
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
                            error
                                .is_none()
                                .then_some(Action::AttachActiveFragmentToSelected),
                        ),
                );
            }
            build_card = build_card.push(
                text(studio.active_fragment.placement_hint())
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
        format!(
            "Symmetrize ({})",
            studio
                .structure
                .detect_point_group(super::super::SYMMETRY_TOLERANCE_ANG)
        )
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
    let element_width = if studio.structure.atoms.iter().any(|a| a.isotope.is_some()) {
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
    let matching: Vec<(usize, &Atom3)> = studio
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

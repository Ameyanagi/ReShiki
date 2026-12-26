//! Cell inspector for lattice parameters, periodic structures and surface preparation.
mod particles;

use super::super::structure::{AdsorbateKind, AdsorbateSite, Preset, SolventKind};
use super::super::{Action, CellField, Studio};
use super::{
    full_button, labeled_input, notice_surface, section_card, stepper_capsule, studio_hint,
    toggle_button,
};
use crate::app::workspace::{control, error_text, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{Space, column, container, row, slider, text, tooltip};
use iced::{Alignment, Element, Font, Length};
use reshiki::accessibility::{button, select, static_text};

pub(super) fn cell_page(studio: &Studio) -> Element<'_, Action> {
    let builder = super::section_card_lazy(studio, super::super::particles::SECTION, || {
        particles::builder(
            &studio.particle,
            studio.image_owner,
            studio.periodic_picker_opener,
        )
    });
    let scope = studio.viewport_scope();
    let mut col =
        column![builder.map(move |input| Action::CellInput(scope, Box::new(input)))].spacing(10);

    if let Some(cell) = &studio.structure.cell {
        let slab_vacuum = studio.analysis().slab_vacuum;
        let is_slab = slab_vacuum.is_some();
        let density = if is_slab {
            "— (slab)".into()
        } else {
            studio
                .structure
                .density_g_cm3()
                .map_or_else(|| "—".into(), |d| format!("{d:.2} g/cm³"))
        };
        let sg = studio.structure.space_group.as_deref().unwrap_or("P1");
        let sys = studio.structure.crystal_system().unwrap_or("Triclinic");
        let sym_text = if sg == sys {
            sg.to_owned()
        } else {
            format!("{sg}\n{sys}")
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
                full_button("Apply cell", 12.0, [6, 8])
                    .style(secondary)
                    .on_press(Action::ApplyCellParameters),
                studio_hint(
                    button(
                        "studio3d-cell-reduce",
                        "Reduce lattice and wrap atoms",
                        text("Reduce").size(12)
                    )
                    .padding([6, 9])
                    .style(secondary)
                    .on_press(Action::ReduceCellMinkowski),
                    "Minkowski lattice reduction (det = +1) and wrap atoms into reduced cell",
                    tooltip::Position::Top,
                ),
                button(
                    "studio3d-cell-cell",
                    "Show unit cell",
                    text("Cell").size(12)
                )
                .padding([6, 9])
                .checked(studio.show_cell)
                .style(control(studio.show_cell))
                .on_press(Action::ToggleShowCell),
            ]
            .spacing(5),
            stat_strip,
        ]
        .spacing(8);
        let lattice = section_card(studio, "Unit Cell Lattice", lattice_card.into());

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
            select(
                "studio3d-cell-opacity",
                "Ghost copy opacity, percent",
                (5_u8..=80).collect(),
                format!("{:.0}", studio.copy_opacity * 100.),
                |percent| Action::SetCopyOpacity(f32::from(percent) / 100.),
                slider(
                    0.05_f32..=0.80_f32,
                    studio.copy_opacity,
                    Action::SetCopyOpacity
                )
                .step(0.01_f32)
                .on_release(Action::EndSliderDrag),
            ),
            text(format!(
                "Preview: {}×{}×{} ({baked_atoms} atoms when baked)",
                rep[0], rep[1], rep[2]
            ))
            .size(11)
            .style(muted_text),
            row![
                button(
                    "studio3d-cell-reset",
                    "Reset supercell to 1×1×1",
                    text("Reset 1×1×1").size(12)
                )
                .padding([6, 10])
                .style(secondary)
                .on_press_maybe((rep != [1, 1, 1]).then_some(Action::ResetRepeat)),
                full_button("Bake supercell", 12.0, [6, 10])
                    .style(primary)
                    .on_press_maybe((factor > 1).then_some(Action::BakeSupercell)),
            ]
            .spacing(6),
        ]
        .spacing(8);
        let supercell = section_card(studio, "Supercell Builder", supercell_card.into());

        let slab_card: Element<'_, Action> = if let Some((vacuum, bottom)) = slab_vacuum {
            let scope = studio.viewport_scope();
            slab_controls(studio, vacuum, bottom)
                .map(move |input| Action::CellInput(scope, Box::new(input)))
        } else {
            // Distinct crystallographic Miller presets: cubic uses (211) instead of duplicate (001).
            let cur_hkl = studio.miller_indices();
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
                    let active = cur_hkl == Some((h, k, l));
                    full_button(lbl, 11.0, [4, 4])
                        .checked(active)
                        .style(segment(active))
                        .on_press(Action::SetMillerPreset(h, k, l))
                        .into()
                }))
                .spacing(2),
            )
            .padding(2)
            .style(segment_track);

            let slab_subtitle = if let Some((h, k, l)) = cur_hkl
                && let Some(layers) = studio.slab_layers()
                && let Some(d_hkl) = studio.structure.miller_d_spacing(h, k, l)
            {
                format!(
                    "Miller plane (h k l) · d = {d_hkl:.2} Å · slab {:.1} Å",
                    d_hkl * f64::from(layers)
                )
            } else {
                "Miller plane (h k l)".to_owned()
            };

            let miller_inputs_row = row![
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
            .spacing(5);
            column![
                text(slab_subtitle).size(10.5).style(muted_text),
                miller_track,
                miller_inputs_row,
                row![
                    full_button("Cleave (hkl) slab", 12.0, [6, 10])
                        .style(secondary)
                        .on_press(Action::CleaveMillerSlab),
                    button(
                        "studio3d-cell-plane",
                        "Show Miller plane",
                        text("Plane").size(12)
                    )
                    .padding([6, 8])
                    .checked(studio.show_miller_preview)
                    .style(toggle_button(studio.show_miller_preview))
                    .on_press(Action::ToggleMillerPreview),
                    button(
                        "studio3d-cell-vacuum",
                        "Add vacuum to slab",
                        text("Vacuum").size(12)
                    )
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::AddVacuumSlab),
                    button(
                        "studio3d-cell-wrap",
                        "Wrap atoms to cell",
                        text("Wrap").size(12)
                    )
                    .padding([6, 8])
                    .style(secondary)
                    .on_press(Action::WrapToCell),
                ]
                .spacing(5),
            ]
            .spacing(8)
            .into()
        };
        let surface = section_card(studio, "Surface Slab & Wrapping", slab_card);
        // A slab's positioning controls should fit above the fold even with
        // both lattice editors expanded. Keep the bulk crystal order intact.
        col = col.extend(if is_slab {
            [surface, lattice, supercell]
        } else {
            [lattice, supercell, surface]
        });

        if is_slab {
            let site_track = container(
                row(AdsorbateSite::ALL.into_iter().map(|s| {
                    full_button(s.label(), 11.0, [4, 4])
                        .checked(studio.adsorbate_site == s)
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
                        select(
                            "studio3d-cell-adsorbate",
                            "Adsorbate",
                            AdsorbateKind::ALL.to_vec(),
                            studio.adsorbate_kind.to_string(),
                            Action::SetAdsorbateKind,
                            crate::appearance::pick_list(
                                AdsorbateKind::ALL.as_slice(),
                                Some(studio.adsorbate_kind),
                                Action::SetAdsorbateKind,
                            )
                            .width(Length::Fill)
                            .text_size(11.5),
                        ),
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
                    full_button(format!(
                            "Place {} ({})",
                            studio.adsorbate_kind.label(),
                            studio.adsorbate_site.label()
                        ), 12.0, [6, 8])
                    .style(secondary)
                    .on_press(Action::PlaceAdsorbate),
                    studio_hint(
                        button("studio3d-cell-sites", "Show adsorption sites",
                            text(if studio.show_adsorption_sites {
                                "Sites: On"
                            } else {
                                "Show sites"
                            })
                            .size(11.5)
                            .wrapping(text::Wrapping::None),
                        )
                        .padding([6, 9])
                        .checked(studio.show_adsorption_sites).style(toggle_button(studio.show_adsorption_sites))
                        .on_press(Action::ToggleAdsorptionSites),
                        "Show top, bridge and hollow sites. Use Select to click a free marker and place the adsorbate.",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(5),
            ]
            .spacing(7);
            if studio.pending_cluster.is_none() {
                col = col.push(section_card(
                    studio,
                    "Surface Adsorbate Placer",
                    ads_card.into(),
                ));
            }

            const INTERFACE_PRESETS: [Preset; 5] = [
                Preset::TiO2Rutile,
                Preset::Silicon,
                Preset::NaCl,
                Preset::CsPbI3Perovskite,
                Preset::Pt111Slab,
            ];
            let iface_preview = studio.interface_preview();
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
                        select(
                            "studio3d-cell-interface_top_preset",
                            "Top layer",
                            INTERFACE_PRESETS.to_vec(),
                            studio.interface_top_preset.to_string(),
                            Action::SetInterfaceTopPreset,
                            crate::appearance::pick_list(
                                INTERFACE_PRESETS.as_slice(),
                                Some(studio.interface_top_preset),
                                Action::SetInterfaceTopPreset,
                            )
                            .width(Length::Fill)
                            .text_size(11.5)
                        ),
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
                full_button("Stack strain-matched interface", 12.0, [6, 10])
                    .style(secondary)
                    .on_press_maybe(
                        iface_preview
                            .is_some()
                            .then_some(Action::BuildInterfaceSlab)
                    ),
            ]
            .spacing(7);
            col = col.push(section_card(
                studio,
                "Heterojunction Interface",
                iface_card.into(),
            ));
        }

        // Materials Studio-style Defects, Substitutional Doping & Solvation Box Packer.
        let defects_card = column![
            row![
                labeled_input("From", &studio.dope_from_input, Action::SetDopeFrom),
                labeled_input("To", &studio.dope_to_input, Action::SetDopeTo),
                labeled_input("Count", &studio.dope_count_input, Action::SetDopeCount),
                column![
                    text(" ").size(10),
                    button(
                        "studio3d-cell-dope",
                        "Dope selected element",
                        text("Dope").size(11.5)
                    )
                    .padding([5, 9])
                    .style(secondary)
                    .on_press(Action::ApplyDoping),
                ]
                .spacing(3),
                column![
                    text(" ").size(10),
                    button(
                        "studio3d-cell-vacancy",
                        "Create vacancy",
                        text("Vacancy").size(11.5)
                    )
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
                    button(
                        "studio3d-cell-void",
                        "Insert in void",
                        text("Insert in void").size(11.5)
                    )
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
                    select(
                        "studio3d-cell-solvent_kind",
                        "Solvent",
                        SolventKind::ALL.to_vec(),
                        studio.solvent_kind.to_string(),
                        Action::SetSolventKind,
                        crate::appearance::pick_list(
                            SolventKind::ALL.as_slice(),
                            Some(studio.solvent_kind),
                            Action::SetSolventKind,
                        )
                        .width(Length::Fill)
                        .text_size(11.5)
                    ),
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
                    button(
                        "studio3d-cell-pack",
                        "Pack solvent box",
                        text("Pack box").size(11.5)
                    )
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
            studio,
            "Defects, Doping & Solvation",
            defects_card.into(),
        ));

        let transforms_card = column![
            text("Bravais & Lattice Transforms")
                .size(10.5)
                .style(muted_text),
            row![
                full_button("Primitive", 11.0, [5, 6])
                    .style(secondary)
                    .on_press(Action::ConvertToPrimitiveCell),
                full_button("Conventional", 11.0, [5, 6])
                    .style(secondary)
                    .on_press(Action::ConvertToConventionalCell),
                full_button("Hex → Ortho", 11.0, [5, 6])
                    .style(secondary)
                    .on_press(Action::HexagonalToOrthorhombic),
            ]
            .spacing(5),
            text("Homogeneous Strain & Shear (%)")
                .size(10.5)
                .style(muted_text),
            row![
                labeled_input("εa %", &studio.strain_inputs[0], |v| {
                    Action::SetStrainField(0, v)
                }),
                labeled_input("εb %", &studio.strain_inputs[1], |v| {
                    Action::SetStrainField(1, v)
                }),
                labeled_input("εc %", &studio.strain_inputs[2], |v| {
                    Action::SetStrainField(2, v)
                }),
                labeled_input("γab %", &studio.strain_inputs[3], |v| {
                    Action::SetStrainField(3, v)
                }),
            ]
            .spacing(5),
            full_button("Apply cell strain", 11.5, [5, 8])
                .style(secondary)
                .on_press(Action::ApplyCellStrain),
            text("PBC Cleanup & Spherical QM Shell")
                .size(10.5)
                .style(muted_text),
            row![
                button(
                    "studio3d-cell-wrap-pbc",
                    "Wrap atoms using periodic boundaries",
                    text("Wrap PBC").size(11.0)
                )
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::WrapToCell),
                container(labeled_input(
                    "Tol (Å)",
                    &studio.dedupe_tol_input,
                    Action::SetDedupeTol
                ))
                .width(64),
                full_button("Deduplicate", 11.0, [5, 8])
                    .style(secondary)
                    .on_press(Action::RemoveDuplicateAtoms),
            ]
            .spacing(5)
            .align_y(Alignment::End),
            row![
                container(labeled_input(
                    "Shell R (Å)",
                    &studio.shell_radius_input,
                    Action::SetShellRadius
                ))
                .width(74),
                button(
                    "studio3d-cell-whole-molecules",
                    "Include whole molecules in shell",
                    text("Whole mols").size(10.5)
                )
                .padding([5, 8])
                .checked(studio.shell_whole_molecules)
                .style(control(studio.shell_whole_molecules))
                .on_press(Action::ToggleShellWholeMolecules),
                full_button("Extract shell", 11.0, [5, 8])
                    .style(primary)
                    .on_press(Action::ExtractSphericalShell),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        ]
        .spacing(7);
        col = col.push(section_card(
            studio,
            "Cell Transforms & Cleanup",
            transforms_card.into(),
        ));
    } else {
        let empty = column![
            text("This structure is currently non-periodic (molecular).").size(11.5),
            text("Enable a periodic unit cell box around this molecule, or pick a crystal preset from the top bar.")
                .size(11)
                .style(muted_text),
            full_button("Enable periodic unit cell", 12.0, [7, 10])
            .style(primary)
            .on_press(Action::SetPeriodic(true)),
        ]
        .spacing(8);
        col = col.push(section_card(
            studio,
            "Periodic Boundary Conditions",
            empty.into(),
        ));
    }

    col.into()
}

fn slab_controls(studio: &Studio, vacuum: f64, bottom: Option<f64>) -> Element<'_, Action> {
    use super::super::{SlabPosition, Structure, ViewDirection};

    use reshiki::accessibility::{button, text_input};
    let field = |id: &'static str,
                 label: &'static str,
                 hint: &'static str,
                 value: &str,
                 action: fn(String) -> Action| {
        column![
            text(label).size(10.5).style(muted_text),
            text_input(id, label, hint, value)
                .owner(studio.image_owner)
                .on_input(action)
                .style(crate::appearance::input_style)
                .size(11.5)
                .padding(5),
        ]
        .spacing(3)
        .width(Length::Fill)
    };
    let side = button(
        "studio3d-slab-side",
        "Side view, surface normal up",
        text("Side view").size(11.5),
    )
    .owner(studio.image_owner)
    .padding([5, 7])
    .style(secondary)
    .on_press(Action::LookAlong(ViewDirection::SlabSide));
    if vacuum <= 0. {
        return column![
            text(Structure::SPLIT_ADSORBATE)
                .size(11.5)
                .style(error_text),
            side,
        ]
        .spacing(7)
        .into();
    }
    let clearance = match bottom {
        Some(below) => format!(
            "Below {:.3} Å  ·  Above {:.3} Å",
            below.max(0.),
            vacuum - below
        ),
        None => format!("{vacuum:.3} Å free · Position to bring the slab inside the cell."),
    };
    let custom = studio
        .custom_slab_gap()
        .and_then(|gap| Structure::checked_slab_gap(vacuum, gap));
    let mut controls = column![
        text(clearance).size(11.5),
        row![
            button(
                "studio3d-slab-bottom",
                "Align slab to the bottom of the cell",
                text("Align bottom").size(11.5).width(Length::Fill).center()
            )
            .owner(studio.image_owner)
            .width(Length::Fill)
            .padding([5, 4])
            .style(secondary)
            .on_press(Action::PositionSlab(SlabPosition::Bottom)),
            button(
                "studio3d-slab-center",
                "Center slab in the cell",
                text("Center").size(11.5)
            )
            .owner(studio.image_owner)
            .padding([5, 7])
            .style(secondary)
            .on_press(Action::PositionSlab(SlabPosition::Center)),
            side,
        ]
        .spacing(5),
        row![
            field(
                "studio3d-slab-gap",
                "Bottom gap (Å)",
                "0 at bottom",
                &studio.slab_bottom_input,
                Action::SetSlabBottomInput
            ),
            button(
                "studio3d-slab-set-gap",
                "Set the gap below the slab",
                text("Set gap").size(11.5)
            )
            .owner(studio.image_owner)
            .padding([5, 8])
            .style(secondary)
            .on_press_maybe(
                custom
                    .is_ok()
                    .then_some(Action::PositionSlab(SlabPosition::Custom))
            ),
        ]
        .spacing(5)
        .align_y(Alignment::End),
    ]
    .spacing(7);
    if !studio.slab_bottom_input.trim().is_empty()
        && let Err(error) = custom
    {
        controls = controls.push(text(error).size(10.5).style(error_text));
    }
    controls
        .push(
            row![
                field(
                    "studio3d-slab-extra",
                    "Extra vacuum (Å)",
                    "",
                    &studio.vacuum_input,
                    Action::SetVacuumInput
                ),
                button(
                    "studio3d-slab-add-vacuum",
                    "Add vacuum and center the slab",
                    text("Add & center").size(11.5)
                )
                .owner(studio.image_owner)
                .padding([5, 7])
                .style(secondary)
                .on_press_maybe(studio.vacuum_thickness().map(|_| Action::AddVacuumSlab)),
                button(
                    "studio3d-slab-wrap",
                    "Wrap atoms into the cell",
                    text("Wrap").size(11.5)
                )
                .owner(studio.image_owner)
                .padding([5, 7])
                .style(secondary)
                .on_press(Action::WrapToCell),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        )
        .into()
}

fn stat_cell(label: &'static str, value: String) -> Element<'static, Action> {
    static_text(
        format!("studio3d-cell-stat-{label}"),
        format!("{label} {value}"),
        column![
            text(label).size(9.5).style(muted_text),
            text(value)
                .size(11.5)
                .font(Font::MONOSPACE)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
}

fn repeat_stepper(label: &'static str, axis: usize, value: u8) -> Element<'static, Action> {
    let capsule = container(
        row![
            button(
                format!("studio3d-repeat-{axis}-Decrease"),
                format!("Decrease {label} repeats, currently {value}"),
                text("−").size(12).center()
            )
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
            button(
                format!("studio3d-repeat-{axis}-Increase"),
                format!("Increase {label} repeats, currently {value}"),
                text("+").size(12).center()
            )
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

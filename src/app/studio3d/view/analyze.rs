//! Analyze inspector page: molecular/steric descriptors (vdW volume/area, ovality,
//! Rg, Sterimol L/B1/B5, Cavallo %V_bur), Kabsch structure overlay & RMSD,
//! trajectory/MD analysis plots (Geometry, RDF/CN, MSD, H-Bonds), and animated export.

use super::super::analyze::{
    GeometrySeries, HBondSeries, MsdSeries, RdfSeries, TrajectoryPlotMode, default_buried_center,
    rdf_pair_options,
};
use super::super::{Action, Studio};
use super::{amber_notice_surface, full_button, notice_surface, section_card, semibold, tab_row};
use crate::app::workspace::{control, error_text, muted_text};
use crate::appearance::{primary, secondary};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::widget::{Space, button, canvas as canvas_widget, column, container, row, slider, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme};

pub(super) fn analyze_page(studio: &Studio) -> Element<'_, Action> {
    let mut col = column![].spacing(10);

    col = col.push(section_card(
        studio,
        "Molecular & Steric Descriptors",
        descriptors_card(studio),
    ));

    col = col.push(section_card(
        studio,
        "Structure Overlay & RMSD",
        overlay_card(studio),
    ));

    col = col.push(section_card(
        studio,
        "Trajectory & MD Analysis",
        trajectory_card(studio),
    ));

    col.into()
}

fn pill_toggle<'a>(label: &'a str, active: bool, action: Action) -> Element<'a, Action> {
    button(text(label).size(10.5))
        .padding([4, 9])
        .style(control(active))
        .on_press(action)
        .into()
}

fn stat_cell(label: &'static str, value: String) -> Element<'static, Action> {
    column![
        text(label).size(10.0).style(muted_text),
        text(value).size(12.0).font(semibold()),
    ]
    .spacing(1)
    .width(Length::Fill)
    .into()
}

fn descriptors_card(studio: &Studio) -> Element<'_, Action> {
    let Some(desc) = studio.molecular_descriptors() else {
        return text("Add or load a structure to inspect descriptors.")
            .size(11.5)
            .style(muted_text)
            .into();
    };

    let shape_strip = container(
        column![
            row![
                stat_cell("Formula", desc.formula.clone()),
                stat_cell("Mass", format!("{:.2} u", desc.molecular_mass_amu)),
                stat_cell("Ovality", format!("{:.3}", desc.ovality)),
            ]
            .spacing(8),
            row![
                stat_cell("vdW Vol", format!("{:.1} Å³", desc.vdw_volume_a3)),
                stat_cell("vdW Area", format!("{:.1} Å²", desc.vdw_area_a2)),
                stat_cell(
                    "Rg / Aspect",
                    format!(
                        "{:.2} Å · {:.2}",
                        desc.radius_of_gyration_a, desc.aspect_ratio
                    )
                ),
            ]
            .spacing(8),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding([8, 10])
    .style(notice_surface);

    // --- Sterimol L, B1, B5 ---
    let active_pair = studio.effective_sterimol_pair();
    let sterimol_res = active_pair.and_then(|(a, b)| studio.sterimol_result(a, b));
    let can_pick_sel = studio.selection.len() >= 2;

    let mut sterimol_col = column![
        row![
            text("Sterimol (L, B1, B5)").size(11.5).font(semibold()),
            Space::new().width(Length::Fill),
            pill_toggle(
                "3D axes",
                studio.show_sterimol_axes,
                Action::ToggleSterimolAxes,
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(6),
    ]
    .spacing(6);

    if let Some(st) = sterimol_res {
        let axis_note = if st.cyclic_fallback {
            format!(
                "{} → {} ({} atoms, ring fallback)",
                st.base_label, st.anchor_label, st.substituent_count
            )
        } else {
            format!(
                "{} → {} ({} substituent atoms)",
                st.base_label, st.anchor_label, st.substituent_count
            )
        };
        sterimol_col = sterimol_col.push(
            row![
                text(axis_note).size(10.5).style(muted_text),
                Space::new().width(Length::Fill),
                button(text("Swap").size(10.5))
                    .padding([3, 8])
                    .style(secondary)
                    .on_press(Action::SwapSterimolAxis),
            ]
            .align_y(Alignment::Center),
        );
        sterimol_col = sterimol_col.push(
            container(
                row![
                    stat_cell("L (length)", format!("{:.2} Å", st.l_ang)),
                    stat_cell("B1 (min W)", format!("{:.2} Å", st.b1_ang)),
                    stat_cell("B5 (max W)", format!("{:.2} Å", st.b5_ang)),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding([7, 9])
            .style(notice_surface),
        );
    } else {
        sterimol_col = sterimol_col.push(
            text(
                "Select 2 atoms (base → substituent anchor) to compute Verloop Sterimol L, B1, B5.",
            )
            .size(11.0)
            .style(muted_text),
        );
    }
    if can_pick_sel {
        sterimol_col = sterimol_col.push(
            button(text("Pin selected pair as Sterimol axis").size(11.0))
                .padding([5, 10])
                .style(secondary)
                .on_press(Action::SetSterimolFromSelection),
        );
    }

    // --- Buried Volume (%V_bur) ---
    let center_idx = studio
        .buried_center_atom
        .filter(|&i| i < studio.structure.atoms.len())
        .or_else(|| default_buried_center(&studio.structure, &studio.selection));
    let vbur_res = center_idx.and_then(|c| studio.buried_volume_result(c));

    let mut vbur_col = column![
        row![
            text("Buried Volume (%Vbur)").size(11.5).font(semibold()),
            Space::new().width(Length::Fill),
            pill_toggle(
                "Include H",
                studio.buried_include_h,
                Action::ToggleBuriedIncludeH,
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(6),
        row![
            text(format!("Sphere R = {:.1} Å", studio.buried_radius_a))
                .size(10.5)
                .style(muted_text),
            Space::new().width(Length::Fill),
            button(text("Use selected atom").size(10.5))
                .padding([3, 8])
                .style(secondary)
                .on_press_maybe(
                    studio
                        .selection
                        .first()
                        .copied()
                        .map(Action::SetBuriedCenterAtom)
                ),
        ]
        .align_y(Alignment::Center),
        slider(
            2.0_f64..=6.0_f64,
            studio.buried_radius_a,
            Action::SetBuriedRadius
        )
        .step(0.1),
    ]
    .spacing(5);

    if let Some(vb) = vbur_res {
        vbur_col = vbur_col.push(
            container(
                column![
                    row![
                        stat_cell("Center", vb.center_label.clone()),
                        stat_cell("%Vbur", format!("{:.1}%", vb.percent_buried)),
                        stat_cell("%Vfree", format!("{:.1}%", vb.percent_free)),
                    ]
                    .spacing(8),
                    row![
                        stat_cell("NW", format!("{:.1}%", vb.quadrants[0])),
                        stat_cell("NE", format!("{:.1}%", vb.quadrants[1])),
                        stat_cell("SW", format!("{:.1}%", vb.quadrants[2])),
                        stat_cell("SE", format!("{:.1}%", vb.quadrants[3])),
                    ]
                    .spacing(6),
                ]
                .spacing(5),
            )
            .width(Length::Fill)
            .padding([7, 9])
            .style(notice_surface),
        );
    }

    column![shape_strip, sterimol_col, vbur_col]
        .spacing(10)
        .into()
}

fn overlay_card(studio: &Studio) -> Element<'_, Action> {
    let has_atoms = !studio.structure.atoms.is_empty();
    let has_frames = studio
        .compute_result
        .as_ref()
        .is_some_and(|r| !r.frames.is_empty());

    let reference = studio.first_frame_label();
    let controls_top = row![
        full_button("Snapshot", 11.5, [5, 8])
            .style(secondary)
            .on_press_maybe(has_atoms.then_some(Action::SnapshotReferenceOverlay)),
        full_button("Load file…", 11.5, [5, 8])
            .style(secondary)
            .on_press(Action::ImportReferenceOverlay),
        full_button(reference, 11.5, [5, 8])
            .style(secondary)
            .on_press_maybe(has_frames.then_some(Action::SetReferenceFromFrame0)),
    ]
    .spacing(5);

    let mut col = column![controls_top].spacing(7);

    let periodic = studio.structure.cell.is_some();
    let Some(ref_ov) = studio.reference_overlay.as_ref() else {
        let comparison = if periodic {
            "measure site shifts under periodic boundaries"
        } else {
            "Kabsch-align and measure RMSD"
        };
        col = col.push(
            text(format!("Capture a snapshot, load a comparison structure, or pick {reference} to {comparison}."))
                .size(11.0)
                .style(muted_text),
        );
        return col.into();
    };

    let name = format!("Reference · {}", ref_ov.label);
    col = col.push(
        row![
            reshiki::accessibility::static_text(
                "studio3d-overlay-name",
                name.clone(),
                text(name)
                    .size(11.0)
                    .font(semibold())
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ),
            reshiki::accessibility::button(
                "studio3d-overlay-clear",
                "Clear reference overlay",
                text("Clear").size(10.5),
            )
            .owner(studio.image_owner)
            .padding([3, 8])
            .style(secondary)
            .on_press(Action::ClearReferenceOverlay),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );

    let mut toggles = row![pill_toggle(
        "Show ghost",
        studio.show_reference_overlay,
        Action::ToggleShowReferenceOverlay,
    )]
    .spacing(6);
    if !periodic {
        toggles = toggles.push(pill_toggle(
            "Heavy atoms",
            studio.overlay_heavy_only,
            Action::ToggleOverlayHeavyOnly,
        ));
    }
    let hint = "Save excludes this reference.";
    col = col.push(
        toggles
            .push(reshiki::accessibility::static_text(
                "studio3d-overlay-save-scope",
                hint,
                text(hint).size(10.5).width(Length::Fill).style(muted_text),
            ))
            .align_y(Alignment::Center),
    );

    if let Some(aligned_res) = studio.overlay_alignment_result() {
        match aligned_res {
            Ok(aligned) => {
                let heavy_str = aligned
                    .heavy_rmsd_ang
                    .map_or_else(|| "—".into(), |v| format!("{v:.3} Å"));
                let max_str = match &aligned.max_dev_atom {
                    Some((_, label)) => format!("{:.3} Å ({label})", aligned.max_dev_ang),
                    None => format!("{:.3} Å", aligned.max_dev_ang),
                };
                col = col.push(
                    container(
                        column![
                            row![
                                stat_cell(
                                    if periodic {
                                        "Heavy RMS shift"
                                    } else {
                                        "Heavy RMSD"
                                    },
                                    heavy_str
                                ),
                                stat_cell("All-atom", format!("{:.3} Å", aligned.all_rmsd_ang)),
                            ]
                            .spacing(8),
                            row![
                                stat_cell("Max dev", max_str),
                                stat_cell(
                                    if periodic { "Matched" } else { "Aligned" },
                                    format!(
                                        "{}/{} atoms",
                                        aligned.fit_atoms, aligned.matched_atoms
                                    )
                                ),
                            ]
                            .spacing(8),
                        ]
                        .spacing(5),
                    )
                    .width(Length::Fill)
                    .padding([7, 9])
                    .style(notice_surface),
                );
                if periodic {
                    col = col.push(
                        text("RMS shift (PBC) uses the nearest reference sites in the current cell. Uniform cell strain is excluded.")
                            .size(10.5)
                            .style(muted_text),
                    );
                } else {
                    col = col.push(
                        full_button("Apply aligned pose", 12.0, [6, 10])
                            .style(primary)
                            .on_press(Action::ApplyOverlayAlignment),
                    );
                }
            }
            Err(msg) => {
                col = col.push(
                    container(text(msg).size(11.0).style(error_text))
                        .width(Length::Fill)
                        .padding([7, 9])
                        .style(amber_notice_surface),
                );
            }
        }
    }

    col.into()
}

fn series_axis(images: bool, count: usize) -> String {
    if images {
        format!("Images 1..{count}")
    } else {
        format!("Frames 1..{count}")
    }
}

fn trajectory_card(studio: &Studio) -> Element<'_, Action> {
    let images = studio.showing_neb_images();
    let frames = studio
        .compute_result
        .as_ref()
        .map(|r| r.frames.as_slice())
        .unwrap_or(&[]);
    let active_frame = studio.compute_result.as_ref().map_or(0, |r| r.active_frame);

    let mode_tabs = tab_row(
        TrajectoryPlotMode::ALL.map(|m| {
            (
                m.label(),
                studio.trajectory_plot_mode == m,
                Action::SetTrajectoryPlotMode(m),
            )
        }),
        11.0,
        [4, 4],
    )
    .padding(2);

    let mut col = column![mode_tabs].spacing(8);

    match studio.trajectory_plot_mode {
        TrajectoryPlotMode::Geometry => {
            if let Some(series) = studio.geometry_series() {
                col = col.push(
                    canvas_widget(GeometryChart {
                        series: (*series).clone(),
                        images,
                        active_frame,
                    })
                    .width(Length::Fill)
                    .height(136),
                );
                col = col.push(
                    container(
                        row![
                            stat_cell("Min", format!("{:.3} {}", series.min, series.unit)),
                            stat_cell(
                                "Mean ± σ",
                                format!(
                                    "{:.2} ± {:.2} {}",
                                    series.mean, series.std_dev, series.unit
                                )
                            ),
                            stat_cell("Max", format!("{:.3} {}", series.max, series.unit)),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding([6, 9])
                    .style(notice_surface),
                );
            } else {
                col = col.push(
                    text(if frames.is_empty() {
                        "Run an optimization, scan, or MD job and select 2–4 atoms to plot distance, angle, or dihedral vs. frame."
                    } else if images {
                        "Select 2–4 atoms to plot distance, angle, or dihedral across images."
                    } else {
                        "Select 2 atoms (distance), 3 atoms (angle), or 4 atoms (dihedral) in the viewport to plot across frames."
                    })
                    .size(11.0)
                    .style(muted_text),
                );
            }
        }
        TrajectoryPlotMode::Rdf => {
            let pairs = rdf_pair_options(&studio.structure);
            let selected_pair = if pairs.contains(&studio.rdf_pair) {
                studio.rdf_pair.clone()
            } else {
                "All–All".to_owned()
            };
            col = col.push(
                row![
                    text("Pair").size(11.0).style(muted_text),
                    crate::appearance::pick_list(
                        pairs,
                        Some(selected_pair.clone()),
                        Action::SetRdfPair,
                    )
                    .width(Length::Fill)
                    .text_size(11.5),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            );
            if let Some(rdf) = studio.rdf_series(&selected_pair) {
                col = col.push(
                    canvas_widget(RdfChart {
                        series: (*rdf).clone(),
                    })
                    .width(Length::Fill)
                    .height(142),
                );
                let peak_str = rdf
                    .first_peak_r
                    .map_or_else(|| "—".into(), |r| format!("{r:.2} Å"));
                col = col.push(
                    container(
                        row![
                            stat_cell("1st peak", peak_str),
                            stat_cell("CN (r ≤ 3 Å)", format!("{:.2}", rdf.coord_at_3a)),
                            stat_cell(
                                if images { "Images" } else { "Frames" },
                                format!("{}", frames.len().max(1))
                            ),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding([6, 9])
                    .style(notice_surface),
                );
            } else {
                col = col.push(
                    text("Add atoms to compute radial distribution g(r) and cumulative coordination number.")
                        .size(11.0)
                        .style(muted_text),
                );
            }
        }
        TrajectoryPlotMode::Msd => {
            if let Some(msd) = studio.msd_series() {
                col = col.push(
                    canvas_widget(MsdChart {
                        series: (*msd).clone(),
                        images,
                        active_frame,
                    })
                    .width(Length::Fill)
                    .height(138),
                );
                let diff_str = msd.diffusion_1e5_cm2_s.map_or_else(
                    || "— (MD time needed)".into(),
                    |d| format!("{d:.2} × 10⁻⁵ cm²/s"),
                );
                col = col.push(
                    container(
                        row![
                            stat_cell("Max MSD", format!("{:.3} Å²", msd.max_msd_a2)),
                            stat_cell("Diffusion D", diff_str),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding([6, 9])
                    .style(notice_surface),
                );
            } else {
                col = col.push(
                    text("Run an MD or multi-frame calculation (≥ 2 frames) to plot Mean Squared Displacement and self-diffusion.")
                        .size(11.0)
                        .style(muted_text),
                );
            }
        }
        TrajectoryPlotMode::HBonds => {
            if let Some(hb) = studio.hbond_series() {
                if hb.counts.len() >= 2 {
                    col = col.push(
                        canvas_widget(HBondChart {
                            series: (*hb).clone(),
                            images,
                            active_frame,
                        })
                        .width(Length::Fill)
                        .height(126),
                    );
                }
                col = col.push(
                    container(
                        row![
                            stat_cell(
                                if images {
                                    "Active image"
                                } else {
                                    "Active frame"
                                },
                                format!("{}", hb.active_pairs.len())
                            ),
                            stat_cell("Mean", format!("{:.2}", hb.mean)),
                            stat_cell("Max", format!("{}", hb.max)),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding([6, 9])
                    .style(notice_surface),
                );
                if hb.active_pairs.is_empty() {
                    col = col.push(
                        text("No D–H···A hydrogen bonds detected (D, A in {N, O, F}, d(D···A) ≤ 3.5 Å, angle ≥ 120°).")
                            .size(10.5)
                            .style(muted_text),
                    );
                } else {
                    let mut list = column![].spacing(2);
                    for &(d, h, a, da, ang) in hb.active_pairs.iter().take(6) {
                        let sym = |i: usize| {
                            studio.structure.atoms.get(i).map_or_else(
                                || format!("#{}", i + 1),
                                |at| format!("{}{}", at.display_symbol(), i + 1),
                            )
                        };
                        list = list.push(
                            text(format!(
                                "{}–{}···{}   {da:.2} Å · {ang:.0}°",
                                sym(d),
                                sym(h),
                                sym(a)
                            ))
                            .size(10.5)
                            .style(muted_text),
                        );
                    }
                    col = col.push(list);
                }
            }
        }
    }

    // Animated GIF / PNG sequence export row.
    let has_atoms = !studio.structure.atoms.is_empty();
    let export_caption = if studio.active_mode_for_export().is_some() {
        "Export active vibration:"
    } else if frames.len() >= 2 {
        "Export trajectory animation:"
    } else {
        "Export 360° turntable:"
    };
    col = col.push(
        column![
            text(export_caption).size(10.5).style(muted_text),
            row![
                full_button("Export GIF…", 11.5, [6, 8])
                    .style(secondary)
                    .on_press_maybe(has_atoms.then_some(Action::ExportAnimationGif)),
                full_button("PNG sequence…", 11.5, [6, 8])
                    .style(secondary)
                    .on_press_maybe(has_atoms.then_some(Action::ExportAnimationPngs)),
            ]
            .spacing(6),
        ]
        .spacing(4),
    );

    col.into()
}

// ---------------------------------------------------------------------------
// Native Vector Chart Programs (matching ConvergenceChart styling)
// ---------------------------------------------------------------------------

fn chart_palette(theme: &Theme) -> (Color, Color, Color, Color, Color) {
    let dark = crate::appearance::is_dark(theme);
    let palette = theme.palette();
    let bg = if dark {
        Color::from_rgb8(17, 20, 25)
    } else {
        Color::from_rgb8(245, 247, 250)
    };
    let grid = if dark {
        Color::from_rgba(1.0, 1.0, 1.0, 0.08)
    } else {
        Color::from_rgba(0.10, 0.14, 0.20, 0.09)
    };
    (
        bg,
        grid,
        palette.primary,
        palette.warning,
        crate::appearance::muted(theme),
    )
}

struct SingleSeriesMeta<'a> {
    legend: &'a str,
    values: &'a [f64],
    unit: &'a str,
    active_frame: Option<usize>,
    x_label: &'a str,
}

fn draw_single_series_chart(
    renderer: &Renderer,
    theme: &Theme,
    bounds: Rectangle,
    meta: SingleSeriesMeta<'_>,
) -> Vec<Geometry> {
    let SingleSeriesMeta {
        legend,
        values,
        unit,
        active_frame,
        x_label,
    } = meta;
    let mut frame = Frame::new(renderer, bounds.size());
    let (bg, grid, teal, amber, muted) = chart_palette(theme);
    frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);

    let pad_l = 44.0_f32;
    let pad_r = 12.0_f32;
    let pad_t = 20.0_f32;
    let pad_b = 18.0_f32;
    let pw = (bounds.width - pad_l - pad_r).max(20.0);
    let ph = (bounds.height - pad_t - pad_b).max(20.0);

    frame.fill_text(Text {
        content: format!("● {legend}"),
        position: Point::new(8.0, 4.0),
        color: teal,
        size: iced::Pixels(10.0),
        ..Text::default()
    });

    for g in 0..=2 {
        let y = pad_t + ph * (g as f32 / 2.0);
        frame.stroke(
            &Path::line(Point::new(pad_l, y), Point::new(pad_l + pw, y)),
            Stroke::default().with_width(1.0).with_color(grid),
        );
    }

    if values.is_empty() {
        return vec![frame.into_geometry()];
    }

    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (hi - lo).max(1e-4);
    let y_top = hi + span * 0.05;
    let y_bot = (lo - span * 0.05).min(y_top - 1e-4);
    let y_span = (y_top - y_bot).max(1e-4);

    frame.fill_text(Text {
        content: format!("{y_top:.2}{unit}"),
        position: Point::new(pad_l - 4.0, pad_t - 4.0),
        color: muted,
        size: iced::Pixels(9.0),
        align_x: iced::widget::text::Alignment::Right,
        ..Text::default()
    });
    frame.fill_text(Text {
        content: format!("{y_bot:.2}{unit}"),
        position: Point::new(pad_l - 4.0, pad_t + ph - 6.0),
        color: muted,
        size: iced::Pixels(9.0),
        align_x: iced::widget::text::Alignment::Right,
        ..Text::default()
    });
    frame.fill_text(Text {
        content: x_label.to_owned(),
        position: Point::new(pad_l + pw, bounds.height - 13.0),
        color: muted,
        size: iced::Pixels(9.0),
        align_x: iced::widget::text::Alignment::Right,
        ..Text::default()
    });

    let n_max = values.len().saturating_sub(1).max(1) as f32;
    let pt = |i: usize, v: f64| -> Point {
        let x = pad_l + pw * ((i as f32) / n_max);
        let t = ((v - y_bot) / y_span).clamp(0.0, 1.0) as f32;
        Point::new(x, pad_t + ph * (1.0 - t))
    };

    let path = Path::new(|b| {
        for (i, &v) in values.iter().enumerate() {
            let p = pt(i, v);
            if i == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
    });
    frame.stroke(&path, Stroke::default().with_width(1.8).with_color(teal));

    if let Some(af) = active_frame
        && let Some(&val) = values.get(af)
    {
        let p = pt(af, val);
        frame.stroke(
            &Path::line(Point::new(p.x, pad_t), Point::new(p.x, pad_t + ph)),
            Stroke::default()
                .with_width(1.0)
                .with_color(Color { a: 0.45, ..amber }),
        );
        frame.fill(&Path::circle(p, 3.4), amber);
    }

    vec![frame.into_geometry()]
}

struct GeometryChart {
    images: bool,
    series: GeometrySeries,
    active_frame: usize,
}

impl<Message> canvas::Program<Message> for GeometryChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let x_label = series_axis(self.images, self.series.values.len());
        draw_single_series_chart(
            renderer,
            theme,
            bounds,
            SingleSeriesMeta {
                legend: &self.series.title,
                values: &self.series.values,
                unit: self.series.unit,
                active_frame: Some(self.active_frame),
                x_label: &x_label,
            },
        )
    }
}

struct MsdChart {
    images: bool,
    series: MsdSeries,
    active_frame: usize,
}

impl<Message> canvas::Program<Message> for MsdChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let max_x = self.series.x_values.last().copied().unwrap_or(0.0);
        let x_label = if self.images {
            series_axis(true, self.series.msd_a2.len())
        } else {
            format!("0..{max_x:.0} {}", self.series.x_unit)
        };
        draw_single_series_chart(
            renderer,
            theme,
            bounds,
            SingleSeriesMeta {
                legend: "MSD (Å²)",
                values: &self.series.msd_a2,
                unit: "",
                active_frame: Some(self.active_frame),
                x_label: &x_label,
            },
        )
    }
}

struct HBondChart {
    images: bool,
    series: HBondSeries,
    active_frame: usize,
}

impl<Message> canvas::Program<Message> for HBondChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let vals: Vec<f64> = self.series.counts.iter().map(|&c| c as f64).collect();
        let x_label = series_axis(self.images, vals.len());
        draw_single_series_chart(
            renderer,
            theme,
            bounds,
            SingleSeriesMeta {
                legend: "H-bonds",
                values: &vals,
                unit: "",
                active_frame: Some(self.active_frame),
                x_label: &x_label,
            },
        )
    }
}

struct RdfChart {
    series: RdfSeries,
}

impl<Message> canvas::Program<Message> for RdfChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (bg, grid, teal, amber, muted) = chart_palette(theme);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);

        let pad_l = 36.0_f32;
        let pad_r = 34.0_f32;
        let pad_t = 26.0_f32;
        let pad_b = 18.0_f32;
        let pw = (bounds.width - pad_l - pad_r).max(20.0);
        let ph = (bounds.height - pad_t - pad_b).max(20.0);

        frame.fill_text(Text {
            content: format!("● g(r) {}", self.series.pair_label),
            position: Point::new(8.0, 4.0),
            color: teal,
            size: iced::Pixels(10.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: "● CN n(r)".into(),
            position: Point::new(bounds.width - 8.0, 4.0),
            color: amber,
            size: iced::Pixels(10.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        for g in 0..=2 {
            let y = pad_t + ph * (g as f32 / 2.0);
            frame.stroke(
                &Path::line(Point::new(pad_l, y), Point::new(pad_l + pw, y)),
                Stroke::default().with_width(1.0).with_color(grid),
            );
        }

        let r_max = self.series.r_ang.last().copied().unwrap_or(8.0).max(1.0);
        let g_max = self.series.g_r.iter().copied().fold(1.5_f64, f64::max);
        let cn_max = self
            .series
            .coord_num
            .iter()
            .copied()
            .fold(1.0_f64, f64::max);

        frame.fill_text(Text {
            content: format!("{g_max:.1}"),
            position: Point::new(pad_l - 4.0, pad_t - 4.0),
            color: teal,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("{cn_max:.1}"),
            position: Point::new(pad_l + pw + 4.0, pad_t - 4.0),
            color: amber,
            size: iced::Pixels(9.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("r = 0..{r_max:.0} Å"),
            position: Point::new(pad_l + pw, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        let g_path = Path::new(|b| {
            for (i, (&r, &g)) in self.series.r_ang.iter().zip(&self.series.g_r).enumerate() {
                let x = pad_l + pw * ((r / r_max).clamp(0.0, 1.0) as f32);
                let y = pad_t + ph * (1.0 - (g / g_max).clamp(0.0, 1.0) as f32);
                let p = Point::new(x, y);
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
        });
        frame.stroke(&g_path, Stroke::default().with_width(1.7).with_color(teal));

        let cn_path = Path::new(|b| {
            for (i, (&r, &cn)) in self
                .series
                .r_ang
                .iter()
                .zip(&self.series.coord_num)
                .enumerate()
            {
                let x = pad_l + pw * ((r / r_max).clamp(0.0, 1.0) as f32);
                let y = pad_t + ph * (1.0 - (cn / cn_max).clamp(0.0, 1.0) as f32);
                let p = Point::new(x, y);
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
        });
        frame.stroke(
            &cn_path,
            Stroke::default().with_width(1.5).with_color(amber),
        );

        vec![frame.into_geometry()]
    }
}

#[test]
fn analyze_axes_number_neb_images_and_trajectory_frames_from_one() {
    assert_eq!(series_axis(true, 9), "Images 1..9");
    assert_eq!(series_axis(false, 9), "Frames 1..9");
}

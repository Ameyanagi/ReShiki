//! Native ReShiki-styled 3D Studio workspace (`view(&Studio) -> Element<Action>`).
//! Built exclusively on ReShiki's own design primitives (`appearance::primary`,
//! `appearance::secondary`, `appearance::outline`, `workspace::control`,
//! `workspace::segment_track`, `workspace::segment`) — calm, zero box-soup,
//! completely decoupled from `App`.
mod analyze;
mod build;
mod cache;
mod cell;
mod clusters;
mod compute;
#[cfg(test)]
mod hud_tests;
mod input;
mod inspector;

use super::icons::{StudioGlyph, StudioIcon};
use super::structure::{Preset, SmartSelectKind};
use super::viewport::{RenderStyle, Tool, Viewport, ViewportEvent};
use super::{
    Action, BuriedPick, INSPECTOR_SCROLL_ID, InspectorPage, Studio, TolmanMode, ViewDirection,
};
use crate::app::workspace::{
    SEGMENT_MARGIN, control, disclosure, error_text, inspector_tabs, muted_text, panel, segment,
    segment_track,
};
use crate::appearance::secondary;
use analyze::analyze_page;
use build::build_page;
pub(in crate::app) use cache::GroupClipboard;
pub(super) use cache::ViewCache;
use cell::cell_page;
use compute::compute_page;
use iced::widget::{
    Space, button, canvas, column, container, mouse_area, responsive, row, scrollable, sensor,
    stack, text, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Padding, Shadow, Theme, Vector};
use input::input_page;
use reshiki::accessibility::{self, button as accessible_button};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d::Look;

/// Read-only, app-wide settings shared across Studio tabs.
#[derive(Clone, Copy, Default)]
pub(super) struct ModelControls<'a> {
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) download: Option<&'a crate::app::mlip::ActiveDownload>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) error: Option<&'a str>,
    pub(super) pet_disabled: bool,
}

/// Matches ReShiki's calm 2D left-rail 3-column element grid.
const RAIL_ATOM_ROWS: [[&str; 3]; 3] = [["H", "C", "N"], ["O", "S", "P"], ["F", "Cl", "Br"]];

pub(super) fn group_preview(
    studio: &Studio,
    inspector_width: f32,
    clipboard: Option<&GroupClipboard>,
) -> Option<super::viewport::GroupPreview> {
    let clipboard = clipboard?;
    let &[index] = studio.selection.as_slice() else {
        return None;
    };
    if inspector_width <= 0.
        || studio.pending_cluster.is_some()
        || studio.page != InspectorPage::Build
        || !matches!(studio.tool, Tool::Select | Tool::Measure)
        || studio.dragging_snapshot.is_some()
    {
        return None;
    }
    Some((
        clipboard.group.clone(),
        clipboard.preview(studio, index).ok()?,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn view<'a>(
    studio: &'a Studio,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
    inspector_width: f32,
    linked: bool,
    destination: Option<String>,
    mlip: ModelControls<'a>,
    clipboard: Option<&'a GroupClipboard>,
    copied_atoms: Option<usize>,
    saved_templates: &'a [reshiki::qc_input::Template],
    neb_sources: Vec<super::NebSource>,
) -> Element<'a, Action> {
    if let Some(browser) = &studio.phase {
        let owner = studio.image_owner;
        return super::phase::view(browser).map(move |a| Action::Phase(owner, a));
    }
    let ctx_bar = context_bar(studio, linked, destination);
    let left_rail = container(responsive(move |size| {
        tool_rail(studio, size.height < 640.)
    }))
    .width(68)
    .height(Length::Fill);
    let preview = group_preview(studio, inspector_width, clipboard);
    let scope = studio.viewport_scope();
    let center = viewport_area(studio, preview, canvas_theme, color_theme).map(move |a| match a {
        // The picker floats over the viewport, outside its inspector's input guard.
        Action::PickPeriodicElement(..) | Action::SetPeriodicPicker(None) => {
            Action::CellInput(scope, Box::new(a))
        }
        _ => a,
    });
    let status = status_bar(studio, canvas_theme, color_theme);

    let mut body = row![left_rail, center]
        .height(Length::Fill)
        .width(Length::Fill);
    if inspector_width > 0. {
        body = body.push(inspector_panel(
            studio,
            mlip,
            inspector_width,
            clipboard,
            copied_atoms,
            saved_templates,
            neb_sources,
        ));
    }

    column![ctx_bar, body, status]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Calm single-row context bar matching ReShiki's 2D context bar:
/// borderless ghost actions separated by vertical hairlines, and at most one primary CTA.
fn context_bar(studio: &Studio, linked: bool, destination: Option<String>) -> Element<'_, Action> {
    let is_periodic = studio.structure.cell.is_some();
    let mode_track = segmented_pair(
        ("Molecule", !is_periodic, Action::SetPeriodic(false)),
        ("Periodic", is_periodic, Action::SetPeriodic(true)),
        156.0,
    );

    let preset_picker = starter_picker(studio.active_preset);

    let energy_badge: Element<'_, Action> = if studio.live_md().is_none()
        && !studio.show_working
        && studio.minimum_pose().is_none()
        && studio.geometry_gesture_start().is_none()
        && (studio.page == InspectorPage::Compute || studio.frame_matches_working())
        && let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
    {
        let engine = if res.is_local_preview() {
            "Preview"
        } else {
            res.executed_backend
                .split(" · ")
                .next()
                .unwrap_or(&res.executed_backend)
        };
        let label = if studio.mode_preview()
            && studio
                .neb_summary
                .as_ref()
                .is_some_and(|path| path.mode_saddle.is_some())
            && let Some(mode) = res.modes.get(studio.active_mode)
        {
            // A refined saddle need not have the climbing image's energy.
            format!("TS vibration · {:.1} cm⁻¹", mode.freq_cm1)
        } else if let Some(neb) = studio
            .neb_summary
            .as_ref()
            .filter(|n| n.energies_kcal.is_empty())
        {
            let kind = if neb.is_idpp_only { "IDPP" } else { "2D TS" };
            format!(
                "{kind} · Image {} of {} · Geometry only",
                res.active_frame + 1,
                res.frames.len()
            )
        } else if let Some(energy) = res.single_point_energy() {
            if res.is_local_preview() {
                format!("Preview strain · {energy}")
            } else {
                format!("{engine} · E {energy}")
            }
        } else {
            let number = res.active_frame + 1;
            let engine_short = format!("{engine} #{number}");
            let energy = studio.neb_summary.as_ref().map_or_else(
                || frame.energy_change_label(2),
                |neb| neb.energy_label(res.active_frame, 2),
            );
            match res.frame_criterion(frame) {
                Some(fm) if res.uses_projected_force() => {
                    format!("{engine_short}: ΔE {energy} · |Fα| {fm:.3} eV/Å")
                }
                Some(fm) => format!("{engine_short}: ΔE {energy} · {fm:.3} eV/Å"),
                None => format!("{engine_short}: ΔE {energy}"),
            }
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

    let (send_id, send_label) = if linked {
        ("studio3d-update-2d-model", "Update 2D model")
    } else if studio.origin.is_some() && destination.is_some() {
        ("studio3d-send-to-2d", "Send 2D copy")
    } else {
        ("studio3d-send-to-2d", "Send to 2D")
    };

    // Consistent calm context bar: Send to 2D & Export input… stay uniform ghost controls
    // Keep Export input styled consistently across tabs.
    let has_atoms = !studio.structure.atoms.is_empty();
    let send_hint = match destination {
        Some(name) if !linked && studio.origin.is_some() => {
            format!("Source changed · Send a separate copy to {name}")
        }
        Some(name) => format!("{send_label} · {name}"),
        None => "Send to a new drawing".into(),
    };
    let send_btn = accessible_button(
        send_id,
        send_hint.clone(),
        text(send_label).size(12).wrapping(text::Wrapping::None),
    )
    .padding([6, 10])
    .on_press_maybe(has_atoms.then_some(Action::SendTo2d));
    let send_btn = if linked {
        send_btn.style(secondary)
    } else {
        send_btn.style(control(false))
    };

    // Share the badge's horizontal space so both actions still fit on
    // a compact window while a calculation result is visible.
    let (notices, send_btn) = if let Some(reminder) = studio.structure.transfer_reminder() {
        let notice = container(text(reminder).size(11))
            .padding([4, 8])
            .style(amber_notice_surface);
        let notices: Element<'_, Action> = column![energy_badge, notice]
            .spacing(2)
            .align_x(Alignment::End)
            .into();
        (notices, send_btn.value(reminder))
    } else {
        (energy_badge, send_btn)
    };

    let export_btn: Element<'_, Action> = accessible_button(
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
        accessible_button(
            "studio3d-import",
            "Import structure or ternary search JSON",
            text("Import…").size(12).wrapping(text::Wrapping::None)
        )
        .padding([6, 10])
        .style(control(false))
        .on_press(Action::ImportFile),
        Space::new().width(Length::Fill),
        notices,
        studio_hint(send_btn, send_hint, tooltip::Position::Bottom),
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

// The Input and Analyze pages always use the working geometry, even if
// Compute is previewing a different result.
fn working_geometry(studio: &Studio, page: &str, description: &str) -> Element<'static, Action> {
    let geometry = if let Some(res) = &studio.compute_result
        && let Some(k) = res.applied_frame
    {
        format!("Working structure (applied {})", res.frame_label(k))
    } else {
        description.to_owned()
    };
    let mut row = row![accessibility::static_text(
        format!("studio3d-{page}-geometry"),
        geometry.clone(),
        text(geometry)
            .size(10.5)
            .style(muted_text)
            .width(Length::Fill)
    )]
    .spacing(6)
    .align_y(Alignment::Center);
    if let Some(res) = &studio.compute_result
        && !studio.frame_matches_working()
    {
        let label = format!("Apply {}", res.frame_label(res.active_frame));
        row = row.push(
            accessible_button(
                format!("studio3d-{page}-apply"),
                label.clone(),
                text(label).size(10.5),
            )
            .owner(studio.image_owner)
            .padding([3, 9])
            .style(crate::appearance::primary)
            .on_press_maybe((!studio.compute_job.running()).then(|| {
                Action::CellInput(
                    studio.viewport_scope(),
                    Box::new(Action::ApplyTrajectoryFrame),
                )
            })),
        );
    }
    container(row)
        .width(Length::Fill)
        .padding([5, 7])
        .style(notice_surface)
        .into()
}

fn starter_picker(preset: Option<Preset>) -> Element<'static, Action> {
    accessibility::select(
        "studio3d-starter",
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
fn tool_rail(studio: &Studio, compact: bool) -> Element<'_, Action> {
    let mut rail = column![]
        .spacing(if compact { 2 } else { 4 })
        .align_x(Alignment::Center);
    for tool in Tool::ALL {
        let active = studio.tool == tool;
        let glyph = canvas(StudioGlyph {
            icon: tool.icon(),
            active,
        })
        .width(20)
        .height(20);
        let btn = accessible_button(format!("studio3d-tool-{tool:?}"), tool.label(), glyph)
            .checked(active)
            .width(38)
            .padding([if compact { 3 } else { 7 }, 9])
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
                accessible_button(
                    format!("studio3d-rail-element-{sym}"),
                    format!("Place {}", element_name(sym)),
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
            accessible_button(
                "studio3d-rail-element-custom",
                format!("Place {}", element_name(&studio.active_element)),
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
    let table_id = "studio3d-periodic-table";
    let expanded = studio.periodic_picker_opener == Some(table_id);
    let pt_btn = accessible_button(
        table_id,
        "Periodic table",
        column![
            canvas(StudioGlyph {
                icon: StudioIcon::PeriodicTable,
                active: expanded,
            })
            .width(16)
            .height(16),
            text("Table").size(9.5).style(muted_text),
        ]
        .spacing(2)
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .expanded(expanded)
    .width(56)
    .height(38)
    .padding([4, 2])
    .style(control(expanded))
    .on_press(Action::SetPeriodicPicker((!expanded).then_some(table_id)));
    let table = studio_hint(
        pt_btn,
        "Periodic table · All 118 elements",
        tooltip::Position::Right,
    );

    let help_btn = accessible_button(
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
        table,
        help_btn,
    ]
    .spacing(6)
    .align_x(Alignment::Center)
    .width(Length::Fill)
    .height(Length::Fill);

    container(rail_col)
        .width(Length::Fill)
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
    // Compute previews a trajectory frame. Analyze can preview ligand
    // torsions without changing the working structure or its descriptors.
    let tolman_cone = studio.visible_tolman();
    let minimum = tolman_cone
        .as_ref()
        .is_some_and(|cone| cone.pose().is_some());
    let live_md = studio.live_md();
    let preview =
        (studio.page == InspectorPage::Compute && !studio.show_working && live_md.is_none())
            .then(|| studio.preview_frame(studio.mode_preview()))
            .flatten();
    let preview_frame = preview.map(|(_, frame)| frame);
    let mode = studio.mode_displacement();
    let preview_coords = preview_frame
        .map(|frame| frame.coords.as_slice())
        .or_else(|| live_md.map(|md| md.coords.as_ref()));
    let preview_cell = preview_frame.and_then(|f| f.cell);
    let force_vectors = (studio.page == InspectorPage::Compute
        && studio.compute.show_force_vectors)
        .then(|| preview_frame.map(|f| f.forces.as_slice()))
        .flatten();

    let preview_frame_id = preview
        .map(|(id, _)| id)
        .or_else(|| live_md.map(|md| md.step));
    let analysis = studio.analysis();
    let dragging = studio.geometry_gesture_start().is_some();
    let miller_preview = (studio.page == InspectorPage::Cell
        && studio.show_miller_preview
        && studio.structure.cell.is_some()
        && !analysis.is_slab)
        .then(|| studio.miller_indices())
        .flatten();
    let pending_cluster = studio
        .pending_cluster
        .as_ref()
        .filter(|_| !dragging && matches!(studio.page, InspectorPage::Build | InspectorPage::Cell));
    let adsorbate_preview = (!dragging
        && studio.page == InspectorPage::Cell
        && analysis.is_slab
        && pending_cluster.is_none())
    .then(|| studio.adsorbate_preview())
    .flatten();
    let adsorption_sites = if let Some(pending) = pending_cluster {
        pending.sites.clone()
    } else if !dragging
        && !minimum
        && studio.pending_cluster.is_none()
        && studio.show_adsorption_sites
        && analysis.is_slab
        && preview_coords.is_none()
    {
        studio.adsorption_markers().unwrap_or_default()
    } else {
        Default::default()
    };
    // Read-only previews use the same starting image indices as Apply.
    let structure = preview_frame
        .and(studio.pre_apply_structure.as_ref())
        .unwrap_or(&studio.structure);
    let polyhedra = if dragging
        || minimum
        || live_md.is_some()
        || !studio.show_polyhedra
        || analysis.polyhedra.is_empty()
    {
        Default::default()
    } else if let (Some(id), Some(coords)) = (preview_frame_id, preview_coords) {
        studio.frame_polyhedra(id, structure, coords, preview_cell)
    } else {
        analysis.polyhedra.clone()
    };
    Viewport {
        plain_canvas: studio.plain_canvas(),
        structure,
        measurement_structure: if studio.selection.len() >= 2 {
            studio.displayed_structure()
        } else {
            structure
        },
        state_id: studio.state_id,
        image_owner: studio.image_owner,
        scope: studio.viewport_scope(),
        placement_depth: &studio.placement_depth,
        compute_result_rev: studio.compute_result_rev,
        #[cfg(not(target_arch = "wasm32"))]
        orbital: if minimum || live_md.is_some() {
            None
        } else {
            studio.visible_orbital()
        },
        preview_frame_id,
        live_md: live_md.is_some(),
        preview_coords,
        animating: studio.page == InspectorPage::Compute && studio.mode_animating,
        mode_index: studio.active_mode,
        mode_displacement: mode,
        preview_cell,
        camera: studio.camera,
        interaction_frame: studio.interaction_frame.filter(|_| {
            !minimum && preview_coords.is_none() && mode.is_none() && !studio.mode_animating
        }),
        selection: &studio.selection,
        hover: studio.hover,
        bond_anchor: studio.bond_anchor,
        // While picking, a click identifies a site and a drag orbits. Keep
        // the user's editing tool intact for when the picker closes.
        tool: if studio.buried_pick.is_some() {
            Tool::Measure
        } else {
            studio.tool
        },
        active_element: &studio.active_element,
        active_geometry: studio.active_geometry,
        active_fragment: studio.active_fragment,
        fragment_attach_site: studio.fragment_attach_site,
        render_style: studio.render_style,
        look: studio.look,
        label_mode: studio.label_mode,
        repeat: studio.repeat,
        copy_opacity: studio.copy_opacity,
        show_cell: studio.show_cell,
        show_hydrogens: studio.show_hydrogens,
        show_bond_orders: studio.show_bond_orders,
        polyhedra,
        clashes: if dragging || minimum || live_md.is_some() {
            Default::default()
        } else {
            analysis.clashes.clone()
        },
        adsorption_sites,
        pending_cluster,
        miller_preview,
        adsorbate_preview,
        copied_group: None,
        suppress_placement_ghost: pending_cluster.is_some()
            || studio.context_menu.is_some()
            || studio.page != InspectorPage::Build,
        force_vectors,
        reference_overlay: if minimum
            || live_md.is_some()
            || mode.is_some()
            || studio.mode_animating
        {
            None
        } else if preview_coords.is_some() {
            studio.conformer_overlay().and_then(Result::ok)
        } else {
            studio.active_reference_overlay()
        },
        picking_buried: studio.buried_pick.is_some(),
        buried_include_h: studio.buried_include_h,
        buried_contributors: if studio.page == InspectorPage::Analyze && !dragging {
            studio.active_contributors()
        } else {
            None
        },
        tolman_cone,
        solid_angle: if studio.page == InspectorPage::Analyze
            && !minimum
            && studio.solid_angle_mode
            && studio.show_solid_shadow
            && !dragging
            && mode.is_none()
            && !studio.mode_animating
        {
            studio.solid_angle_result().ok()
        } else {
            None
        },
        buried_volume: if studio.page == InspectorPage::Analyze
            && !minimum
            && !studio.solid_angle_mode
            && studio.show_buried_volume
            && !dragging
            && mode.is_none()
            && !studio.mode_animating
        {
            studio.buried_volume_result()
        } else {
            None
        },
        sterimol_overlay: if !minimum
            && preview_coords.is_none()
            && mode.is_none()
            && !studio.mode_animating
        {
            studio.active_sterimol_overlay()
        } else {
            None
        },
        canvas_theme,
        color_theme,
    }
}

fn viewport_area(
    studio: &Studio,
    copied_group: Option<super::viewport::GroupPreview>,
    canvas_theme: CanvasTheme,
    color_theme: ColorTheme,
) -> Element<'_, Action> {
    // Give measurements and placement guides a separate renderer layer.
    use crate::canvas::layered::canvas;
    let vp: Element<'_, Action> = Element::from(
        canvas(Viewport {
            copied_group,
            ..viewport(studio, canvas_theme, color_theme)
        })
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .map(|event| Action::ViewportInput(studio.viewport_scope(), event));

    let resized = |size| Action::ViewportSize(studio.image_owner, size);
    let tracked_vp = sensor(vp)
        .key(studio.image_owner)
        .on_show(resized)
        .on_resize(resized);

    let mut layers = stack![tracked_vp, viewport_controls(studio)]
        .width(Length::Fill)
        .height(Length::Fill);

    if studio.periodic_picker_opener.is_some() {
        // A click in a gap or outside the picker must never place an atom.
        layers = layers
            .push(
                mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                    .on_press(Action::SetPeriodicPicker(None)),
            )
            .push(
                container(iced::widget::opaque(periodic_table_popover(
                    studio,
                    color_theme,
                )))
                .padding(12)
                .center(Length::Fill),
            );
    } else if let Some(menu) = studio.context_menu {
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
    } else if studio.minimum_pose().is_some() {
        let target = "Save and Send to 2D use the working structure.";
        container(
            row![
                accessibility::status(
                    "studio3d-minimum-preview",
                    "Minimum cone preview",
                    text("Minimum cone preview").size(12).font(semibold()),
                ),
                accessibility::static_text(
                    "studio3d-minimum-target",
                    target,
                    text(target).size(11).style(muted_text),
                ),
                accessible_button(
                    "studio3d-minimum-return",
                    "Return to current geometry",
                    text("Current geometry").size(11.5),
                )
                .owner(studio.image_owner)
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::SetTolmanMode(TolmanMode::Current)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .wrap(),
        )
        .width(Length::Fill)
        .padding([5, 12])
        .style(panel)
        .into()
    } else if studio.page == InspectorPage::Compute
        && let Some(result) = &studio.compute_result
        && (result.frames.len() > 1
            || studio.previewing()
            || studio.show_working
            || result.applied_frame.is_some())
    {
        let label = if studio.mode_preview() {
            format!("Vibration preview · Mode {}", studio.active_mode + 1)
        } else if studio.show_working {
            "Working structure".to_string()
        } else {
            result.frame_status()
        };
        let mut bar = row![].align_y(Alignment::Center).spacing(8);
        // The results section can be below the fold or collapsed. Keep the
        // step controls beside the canvas and fixed as the counter changes.
        if result.frames.len() > 1 && !studio.show_working && !studio.mode_preview() {
            let unit = if result.task == super::compute::ComputeTask::Neb {
                "image"
            } else {
                "frame"
            };
            let step = |key, direction, glyph: &'static str, target: Option<usize>| {
                compute::result_button(
                    studio,
                    key,
                    format!("{direction} {unit}"),
                    text(glyph).size(16).center(),
                    target.map(Action::ScrubTrajectory),
                )
                .value(result.frame_position())
                .width(28)
                .height(24)
                .padding([1, 0])
                .style(secondary)
            };
            bar = bar.push(
                row![
                    step(
                        "previous",
                        "Previous",
                        "‹",
                        result.active_frame.checked_sub(1)
                    ),
                    step(
                        "next",
                        "Next",
                        "›",
                        (result.active_frame + 1 < result.frames.len())
                            .then_some(result.active_frame + 1)
                    ),
                ]
                .spacing(3),
            );
        }
        bar = bar.push(accessibility::status(
            "studio3d-frame-status",
            label.clone(),
            text(label).size(12).font(semibold()),
        ));
        if studio.previewing() {
            bar = bar.push(accessibility::static_text(
                "studio3d-working-target",
                "Save and Send to 2D use the working structure.",
                text("Save and Send to 2D use the working structure.")
                    .size(11)
                    .style(muted_text),
            ));
            if !studio.mode_preview() {
                let label = if result.task == super::compute::ComputeTask::Neb {
                    "Apply this image"
                } else {
                    "Apply this frame"
                };
                bar = bar.push(
                    compute::result_button(
                        studio,
                        "banner-apply",
                        label,
                        text(label).size(11.5),
                        (!studio.compute_job.running()).then_some(Action::ApplyTrajectoryFrame),
                    )
                    .padding([5, 8])
                    .style(crate::appearance::primary),
                );
            }
            bar = bar.push(
                compute::result_button(
                    studio,
                    "return",
                    "Return to working structure",
                    text("Return to working structure").size(11.5),
                    Some(Action::ReturnToWorkingStructure),
                )
                .padding([5, 8])
                .style(secondary),
            );
        } else if studio.show_working {
            let label = format!("Preview {}", result.frame_label(result.active_frame));
            bar = bar.push(
                compute::result_button(
                    studio,
                    "preview",
                    label.clone(),
                    text(label).size(11.5),
                    Some(Action::ScrubTrajectory(result.active_frame)),
                )
                .padding([5, 8])
                .style(secondary),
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

// Lay out against the canvas's actual allocation, even before a resize notification.
fn viewport_controls(studio: &Studio) -> Element<'_, Action> {
    if studio.plain_canvas() {
        return Space::new().into();
    }
    responsive(move |size| viewport_hud(studio, size.width)).into()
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
        if let Some(group) = &analysis.point_group
            && studio.show_working_symmetry()
        {
            subtitle_parts.push(group.clone());
        }
    } else {
        if let Some(sg) = &studio.structure.space_group
            && studio.show_working_symmetry()
        {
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

    let subtitle = format!("· {}", subtitle_parts.join(" · "));
    let mut hud_left_row = if n_atoms == 0 {
        row![
            text(studio.title_name())
                .size(12)
                .font(semibold())
                .wrapping(text::Wrapping::WordOrGlyph),
            text("· Empty").size(11.5).style(muted_text),
        ]
    } else {
        row![
            text(analysis.formula.clone())
                .size(12.5)
                .font(semibold())
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
    }
    .spacing(6)
    .align_y(Alignment::Center);

    if n_atoms > 0 && !is_periodic {
        hud_left_row = hud_left_row.push(text(subtitle.clone()).size(11.5).style(muted_text));
    }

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

    if let Some(kind) = studio.buried_pick {
        let hint = match kind {
            BuriedPick::Ligand => "Pick a ligand atom · Esc to finish",
            BuriedPick::Atom => "Pick atoms · Esc to finish",
        };
        hud_left_row = hud_left_row
            .push(v_divider())
            .push(text(hint).size(11).font(semibold()));
    } else if matches!(studio.tool, Tool::Select | Tool::BoxSelect | Tool::Lasso) {
        let sel_mode = container(
            row([
                ("Rotate", Tool::Select),
                ("Box", Tool::BoxSelect),
                ("Lasso", Tool::Lasso),
            ]
            .map(|(label, tool)| {
                accessible_button(
                    format!("studio3d-selection-{tool:?}"),
                    match tool {
                        Tool::BoxSelect => "Box selection",
                        Tool::Lasso => "Lasso selection",
                        _ => "Rotate and select",
                    },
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
            text(if studio.fragment_attach_site.is_some() {
                format!(
                    "Placing: {} ({})",
                    studio.active_fragment.full_label(),
                    studio
                        .active_fragment
                        .active_site_label(studio.fragment_attach_site)
                )
            } else {
                format!("Placing: {}", studio.active_fragment.full_label())
            })
            .size(11)
            .style(muted_text),
        );
    } else if studio.tool == Tool::Measure {
        hud_left_row = hud_left_row.push(v_divider()).push(
            text("Click or enter 2–4 atom numbers to measure")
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
            accessible_button(
                "studio3d-select-clash",
                format!("Select first clashing pair, {clash_lbl}"),
                text(clash_lbl).size(10.5).style(error_text),
            )
            .padding([2, 6])
            .style(control(false))
            .on_press(Action::SelectClashPair(ca, cb)),
        );
    }

    // Imported space-group names can be longer than the viewport. Lay out
    // the controls first and fit the periodic description in the remaining
    // space. The tooltip retains the full name even on compact canvases.
    let summary: Element<'_, Action> = if is_periodic && n_atoms > 0 {
        hud_left_row
            .push(
                responsive(move |size| {
                    let short = crate::app::tabs::elide(&subtitle, size.width);
                    let elided = short != subtitle;
                    let label = text(short)
                        .size(11.5)
                        .wrapping(text::Wrapping::None)
                        .style(muted_text);
                    if elided {
                        studio_hint(label, &subtitle, tooltip::Position::Bottom)
                    } else {
                        label.into()
                    }
                })
                .width(Length::Shrink)
                .height(Length::Shrink),
            )
            .into()
    } else {
        hud_left_row.wrap().into()
    };
    let hud_left = container(summary).padding([5, 9]).style(hud_card);

    // Top-right display bar: segmented style track and ReShiki-native look/label toggles.
    let style_track = container(
        row(RenderStyle::ALL.into_iter().map(|s| {
            let active = studio.render_style == s;
            accessible_button(
                format!("studio3d-style-{s:?}"),
                format!("{} style", s.label()),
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
            accessible_button(
                "studio3d-polyhedra",
                "Show coordination polyhedra",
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
            accessible_button(
                "studio3d-look",
                "Glossy shading",
                text(look_label).size(11).wrapping(text::Wrapping::None),
            )
            .checked(studio.look == Look::Glossy)
            .value(look_label)
            .padding([3, 6])
            .style(control(studio.look == Look::Glossy))
            .on_press(Action::ToggleLook),
            "Switch ReShiki 3D shading look (Flat / Glossy)",
            tooltip::Position::Bottom,
        ))
        .push(studio_hint(
            accessible_button(
                "studio3d-labels",
                "Cycle atom labels",
                text(format!("Labels: {}", studio.label_mode.label()))
                    .size(11)
                    .wrapping(text::Wrapping::None),
            )
            .value(match studio.label_mode {
                super::LabelMode::None => "Off",
                super::LabelMode::Heteroatoms => "Heteroatoms",
                super::LabelMode::Elements => "All elements",
                super::LabelMode::Indices => "Atom indices",
            })
            .padding([3, 6])
            .style(control(false))
            .on_press(Action::CycleLabelMode),
            "Cycle atom labels (Off / Hetero / All / #Idx)",
            tooltip::Position::Bottom,
        ));
    if studio.render_style != RenderStyle::SpaceFilling
        && studio
            .structure
            .bonds
            .iter()
            .any(|b| matches!(b.order, 2 | 3 | 4 | 7))
    {
        hud_right_row = hud_right_row.push(studio_hint(
            accessible_button("studio3d-bond-orders", "Show bond orders", text("Orders").size(11).wrapping(text::Wrapping::None)).checked(studio.show_bond_orders)
                .padding([3, 6])
                .style(control(studio.show_bond_orders))
                .on_press(Action::ToggleBondOrders),
            "Show multiple bonds as GaussView-style parallel cylinders (off = uniform single sticks)",
            tooltip::Position::Bottom,
        ));
    }
    if analysis.has_hydrogens {
        hud_right_row = hud_right_row.push(studio_hint(
            accessible_button(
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
    let top: Element<'_, Action> = if width < super::viewport::STACK_HUD_BELOW {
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
                accessible_button(
                    format!("studio3d-view-{dir:?}"),
                    match dir {
                        ViewDirection::Iso => "Restore default 3D view".to_owned(),
                        ViewDirection::AStar => "View along reciprocal a axis".to_owned(),
                        _ => format!("View along {lbl} axis"),
                    },
                    text(lbl).size(11.5).wrapping(text::Wrapping::None),
                )
                .padding([4, 8])
                .style(control(false))
                .on_press(Action::LookAlong(dir))
                .into()
            }))
            .spacing(2),
            v_divider(),
            accessible_button(
                "studio3d-projection",
                "Orthographic projection",
                text(proj_label).size(11.5).wrapping(text::Wrapping::None),
            )
            .checked(studio.camera.is_ortho())
            .value(if studio.camera.is_ortho() {
                "Orthographic"
            } else {
                "Perspective"
            })
            .padding([4, 8])
            .style(control(studio.camera.is_ortho()))
            .on_press(Action::TogglePerspective),
            accessible_button(
                "studio3d-fit",
                "Fit structure to view",
                text("Fit").size(11.5).wrapping(text::Wrapping::None),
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
    overlay_col = overlay_col.push(Space::new().height(Length::Fill));
    if studio.pending_cluster.is_none() {
        if n_atoms == 0 && matches!(studio.tool, Tool::Atom | Tool::Fragment) {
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
                    accessible_button("studio3d-place-origin", label.clone(), text(label).size(12))
                        .padding([6, 12])
                        .style(crate::appearance::primary)
                        .on_press(Action::ViewportInput(
                            studio.viewport_scope(),
                            ViewportEvent::ClickEmpty {
                                world: [0.; 3],
                                snap_anchor: None,
                                additive: false,
                            },
                        )),
                )
                .center_x(Length::Fill),
            );
        } else if n_atoms > 0 && (studio.tool == Tool::Measure || studio.buried_pick.is_some()) {
            // Leave room for the lower-left axis triad, also on narrow canvases.
            overlay_col = overlay_col.push(
                container(measurement_picker(studio))
                    .center_x(Length::Fill)
                    .padding(iced::Padding::default().bottom(if width < 520. { 42. } else { 0. })),
            );
        }
    }

    overlay_col =
        overlay_col.push(row![Space::new().width(Length::Fill), cam_bar].align_y(Alignment::End));

    overlay_col.into()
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
    let last = if studio.buried_pick.is_some() {
        accessible_button(
            "studio3d-buried-finish",
            "Finish picking atoms for steric analysis",
            text("Done").size(11.5),
        )
        .on_press(Action::PickBuried(None))
    } else {
        accessible_button(
            "studio3d-measure-clear",
            "Clear measurement",
            text("Clear").size(11.5),
        )
        .on_press_maybe((!studio.selection.is_empty()).then_some(Action::ClearSelection))
    };
    container(
        row![
            text(format!("Atom # (1–{})", atoms.len())).size(11.5),
            accessibility::text_input(
                "studio3d-measure-number",
                format!("Atom number, 1 to {}", atoms.len()),
                "Number",
                &studio.measurement_atom
            )
            .owner(studio.image_owner)
            .on_input(Action::SetMeasurementAtom)
            .on_submit_maybe(action.clone())
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5)
            .width(82),
            accessible_button(
                "studio3d-measure-pick",
                label.clone(),
                text(label).size(11.5)
            )
            .padding([5, 8])
            .style(secondary)
            .on_press_maybe(action),
            last.padding([5, 8]).style(control(false)),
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
    let minimum = studio.minimum_pose().is_some();
    let previewing = minimum || studio.previewing();
    if minimum {
        items = items.push(context_menu_item(
            "Current geometry",
            false,
            Action::SetTolmanMode(TolmanMode::Current),
        ));
        items = items.push(h_divider(menu_w - 16.0));
    } else if previewing {
        if !studio.mode_preview() && !studio.compute_job.running() {
            let label = if studio.showing_neb_images() {
                "Apply this image"
            } else {
                "Apply this frame"
            };
            items = items.push(context_menu_item(
                label,
                false,
                Action::ApplyTrajectoryFrame,
            ));
        }
        items = items.push(context_menu_item(
            "Return to working structure",
            false,
            Action::ReturnToWorkingStructure,
        ));
        items = items.push(h_divider(menu_w - 16.0));
    }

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
            if minimum {
                "Copy preview XYZ"
            } else {
                "Copy XYZ"
            },
            false,
            Action::CopySelectedXyz,
        ));
        if !previewing {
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
        }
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
                if minimum {
                    "Copy preview XYZ"
                } else {
                    "Copy XYZ"
                },
                false,
                Action::CopySelectedXyz,
            ));
            if !previewing {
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
            }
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
    accessible_button(format!("studio3d-menu-{action:?}"), label, txt)
        .width(Length::Fill)
        .padding([5, 10])
        .style(control(false))
        .on_press(action)
        .into()
}

fn element_name(symbol: &str) -> &str {
    // The naming library reads an XML dictionary. Resolve each element at most once.
    static NAMES: [std::sync::OnceLock<String>; reshiki::chemistry::ELEMENTS.len()] =
        [const { std::sync::OnceLock::new() }; reshiki::chemistry::ELEMENTS.len()];
    let Some(slot) = super::structure::lookup_atomic_number(symbol)
        .and_then(|number| NAMES.get(usize::from(number)))
    else {
        return symbol;
    };
    slot.get_or_init(|| reshiki::naming::element_name(symbol).unwrap_or_else(|| symbol.to_owned()))
}

fn periodic_table_popover(studio: &Studio, colors: ColorTheme) -> Element<'_, Action> {
    let current = studio.picker_symbol();
    let title = if studio.periodic_picker_opener == Some(super::particles::TABLE_ID) {
        "Nanoparticle element"
    } else {
        "Periodic table"
    };
    let mut grid = column![
        row![
            text(title).size(14).font(semibold()),
            text("118 elements").size(11).style(muted_text),
            Space::new().width(Length::Fill),
            accessible_button(
                "studio3d-close-table",
                "Close periodic table",
                text("×").size(16)
            )
            .padding([1, 6])
            .style(control(false))
            .on_press(Action::SetPeriodicPicker(None)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(2);

    for (i, symbols) in crate::app::palettes::PERIODIC_TABLE.iter().enumerate() {
        if i == 7 {
            grid = grid.push(Space::new().height(6));
        }
        let mut line = row![].spacing(2);
        for symbol in symbols.split_whitespace() {
            let Some(number) = super::structure::lookup_atomic_number(symbol) else {
                line = line.push(Space::new().width(Length::Fill));
                continue;
            };
            let selected = current == Some(symbol);
            let label = column![
                text(number.to_string()).size(9),
                text(symbol).size(13).font(semibold()),
            ]
            .align_x(Alignment::Center)
            .width(Length::Fill);
            let name = element_name(symbol);
            let swatch = crate::app::workspace::element_swatch_control(selected, move |mode| {
                colors.element_swatch(symbol, mode)
            });
            let tile = accessible_button(
                super::periodic_element_id(symbol),
                format!("{name}, {symbol}, atomic number {number}"),
                label,
            )
            .owner(studio.image_owner)
            .checked(selected)
            .width(Length::Fill)
            .height(31)
            .padding([1, 0])
            .style(move |theme, status| {
                let mut style = swatch(theme, status);
                if style.background.is_none() {
                    style.background = Some(crate::appearance::panel_colors(theme).raised.into());
                }
                style
            })
            .on_press(Action::PickPeriodicElement(
                studio.periodic_picker_visit,
                symbol.to_owned(),
            ));
            line = line.push(studio_hint(
                tile,
                format!("{name} · {number}"),
                if i == 0 {
                    tooltip::Position::Bottom
                } else {
                    tooltip::Position::Top
                },
            ));
        }
        grid = grid.push(line);
    }

    container(grid)
        .width(Length::Fill)
        .max_width(650)
        .padding(10)
        .style(|theme| container::Style {
            background: Some(crate::appearance::panel_colors(theme).card.into()),
            ..hud_card(theme)
        })
        .into()
}

fn inspector_panel<'a>(
    studio: &'a Studio,
    mlip: ModelControls<'a>,
    width: f32,
    clipboard: Option<&'a GroupClipboard>,
    copied_atoms: Option<usize>,
    saved_templates: &'a [reshiki::qc_input::Template],
    neb_sources: Vec<super::NebSource>,
) -> Element<'a, Action> {
    let tabs = inspector_tabs(InspectorPage::ALL.map(|page| {
        (
            format!("studio3d-tab-{page:?}"),
            page.label(),
            studio.page == page,
            Action::SelectPage(page),
        )
    }));

    let atom_clipboard = || clusters::controls(studio, copied_atoms);
    let body: Element<'_, Action> = match studio.page {
        InspectorPage::Build => build_page(studio, clipboard, atom_clipboard()),
        InspectorPage::Cell => column![atom_clipboard(), cell_page(studio)]
            .spacing(10)
            .into(),
        InspectorPage::Compute if studio.choosing_neb_source() => {
            compute::neb_source_picker(studio, neb_sources)
        }
        InspectorPage::Compute => compute_page(studio, mlip),
        InspectorPage::Analyze => analyze_page(studio),
        InspectorPage::Input => input_page(studio, saved_templates),
    };
    let content = column![
        container(tabs).padding([6., SEGMENT_MARGIN]),
        scrollable(container(body).padding([8, 16]).width(Length::Fill))
            .id(INSPECTOR_SCROLL_ID)
            .height(Length::Fill),
    ];

    inspector::for_tab(
        studio.viewport_scope(),
        container(content)
            .width(width)
            .height(Length::Fill)
            .style(panel)
            .into(),
    )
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
        accessible_button(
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
fn run_scan_button(index: usize, label: String, studio: &Studio) -> Element<'static, Action> {
    let unavailable = studio.compute.scan_unavailability(studio.engine_input());
    let btn = accessible_button(
        format!("studio3d-run-scan-{index}"),
        label.clone(),
        text(label).size(11),
    )
    .padding([4, 8])
    .style(secondary)
    .on_press_maybe(
        (!studio.compute_job.running() && unavailable.is_none()).then_some(Action::RunScan(index)),
    );
    match unavailable {
        Some(reason) => studio_hint(btn, reason, tooltip::Position::Top),
        None => btn.into(),
    }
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

pub(super) fn semibold() -> Font {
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
    accessible_button(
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
            accessible_button(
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
    segmented_with_reasons(
        [left, right].map(|(label, selected, action)| (label, selected, action, None)),
        width,
    )
}

fn segmented_with_reasons<'a, const N: usize>(
    options: [(&'static str, bool, Action, Option<&'static str>); N],
    width: impl Into<Length>,
) -> Element<'a, Action> {
    container(
        row(options.map(|(label, selected, action, reason)| {
            let button = reshiki::accessibility::button(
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
            .on_press_maybe(reason.is_none().then_some(action));
            match reason {
                Some(reason) => studio_hint(button, reason, tooltip::Position::Top),
                None => button.into(),
            }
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod overlay_tests;

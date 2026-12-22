//! What `reshiki --cli path-orbitals` reports for a path whose orbitals are computed:
//! the Path tab's plot in one of its views, as JSON and as the figure its Export makes.
use super::{Plot, figure, localized, symmetry};
use crate::qcdata::walsh::{CrossingKind, IboStatus, OrbitalLabel, symmetry::Verdict};
use crate::qcdata::{HARTREE_TO_EV, IrcPath};
use serde_json::{Value, json};
use std::sync::Arc;

/// The Path tab's views: Energy, Symmetry, and Symmetry with the correlation diagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Energy,
    Symmetry,
    Wh,
}

impl View {
    pub fn key(self) -> &'static str {
        match self {
            Self::Energy => "energy",
            Self::Symmetry => "symmetry",
            Self::Wh => "wh",
        }
    }
}

/// The plot the Path tab shows in `view`, and why it has no mirror labels when the
/// view asks for them. The Symmetry and WH views label the path as the Symmetry view
/// does: on the mirrors through its forming bonds at the saddle.
pub fn plot(path: &IrcPath, forming: &[[usize; 2]], view: View) -> Option<(Plot, Option<String>)> {
    plot_with_cancel(path, forming, view, || false)
}

fn plot_with_cancel(
    path: &IrcPath,
    forming: &[[usize; 2]],
    view: View,
    canceled: impl Fn() -> bool,
) -> Option<(Plot, Option<String>)> {
    let mut plot = Plot::new(path)?;
    if view == View::Energy {
        return Some((plot, None));
    }
    let diagram = &plot.diagram;
    let labels = symmetry::reacting_mirrors(path, diagram, forming)
        .map_err(str::to_owned)
        .and_then(|mirrors| {
            diagram
                .label_path(path, &mirrors, forming, canceled)
                .map_err(|e| e.to_string())
        });
    let off = match labels {
        Ok(labels) => {
            plot.mirrors = symmetry::named_mirrors(&labels.mirrors, forming);
            plot.path_labels = Some(Arc::new(labels));
            None
        }
        Err(reason) => Some(reason),
    };
    Some((plot, off))
}

/// The view `path-orbitals` reports: `requested`, or `wh` as the Path tab opens a
/// labelled path. A path without labels falls back from `wh` to `energy`; the reason
/// comes back with it.
pub fn resolve(
    path: &IrcPath,
    forming: &[[usize; 2]],
    requested: Option<View>,
) -> Option<(Plot, Option<String>, View)> {
    resolve_with_cancel(path, forming, requested, || false)
}

/// Also stop an agent's symmetry calculation if its request ends while
/// labelling cached orbitals. Cancellation must not select a fallback plot.
pub fn resolve_with_cancel(
    path: &IrcPath,
    forming: &[[usize; 2]],
    requested: Option<View>,
    canceled: impl Fn() -> bool,
) -> Option<(Plot, Option<String>, View)> {
    let view = requested.unwrap_or(View::Wh);
    let result = plot_with_cancel(path, forming, view, &canceled)?;
    if canceled() {
        return None;
    }
    match result {
        (plot, None) => Some((plot, None, view)),
        (plot, off) if view == View::Symmetry => Some((plot, off, view)),
        (_, off) => Some((
            self::plot(path, forming, View::Energy)?.0,
            off,
            View::Energy,
        )),
    }
}

/// The Path tab's SVG export with outlined text.
#[cfg(not(target_arch = "wasm32"))]
pub async fn svg(plot: &Plot, shown: figure::Shown) -> Result<Vec<u8>, String> {
    export(plot, shown, "svg-office").await
}

/// The same diagram as the SVG, rasterized at the default 1200 dpi.
#[cfg(not(target_arch = "wasm32"))]
pub async fn png(plot: &Plot, shown: figure::Shown) -> Result<Vec<u8>, String> {
    export(plot, shown, "png").await
}

/// Use the default drawing style, canvas background and editable picture payload.
#[cfg(not(target_arch = "wasm32"))]
async fn export(
    plot: &Plot,
    shown: figure::Shown,
    format: &'static str,
) -> Result<Vec<u8>, String> {
    use crate::export::{Background, FILE_PIXELS, publication};
    let doc = figure::standalone(&crate::document::Document::default(), plot, shown);
    let engine = crate::engine::LocalEngine::in_process();
    publication(
        &engine,
        doc,
        format,
        false,
        true,
        Background::Canvas,
        1200,
        FILE_PIXELS,
    )
    .await
    .map(|figure| figure.bytes)
}

/// What the view shows: the WH view draws the correlation diagram; `light` promotes
/// one electron where the view shows a configuration.
pub fn shown(view: View, light: bool) -> figure::Shown {
    figure::Shown {
        light: lit(view, light),
        correlation: view == View::Wh,
        ..Default::default()
    }
}

/// Whether `--light` applies: only the WH view draws a promoted configuration.
pub fn lit(view: View, light: bool) -> bool {
    light && view == View::Wh
}

/// The path, its frames, tracks, crossings, labels, verdict and localized orbitals,
/// with phase-aligned coefficients when asked.
pub fn json(
    plot: &Plot,
    path: &IrcPath,
    (forming, breaking): (&[[usize; 2]], &[[usize; 2]]),
    (view, light, off): (View, bool, Option<&str>),
    coefficients: bool,
) -> Value {
    let light = lit(view, light);
    let d = &plot.diagram;
    let ev = |hartree: f64| hartree * HARTREE_TO_EV;
    let one_based = |pairs: &[[usize; 2]]| -> Vec<[usize; 2]> {
        pairs.iter().map(|&[a, b]| [a + 1, b + 1]).collect()
    };
    let frames: Vec<Value> = d
        .frames
        .iter()
        .enumerate()
        .map(|(k, f)| {
            let spins: &[&str] = if f.channels.len() == 2 {
                &["alpha", "beta"]
            } else {
                &["restricted"]
            };
            let mut frame = json!({
                "sample": k,
                "path_index": f.path_index,
                "coordinate": f.coordinate,
                "energy_hartree": path.trajectory.energies_hartree.get(f.path_index),
                "homo": plot.homo(k),
                "lumo": plot.lumo(k),
                "channels": f.channels.iter().zip(spins).map(|(s, spin)| json!({
                    "spin": spin,
                    "energies_ev": s.energies_hartree.iter().map(|&e| ev(e)).collect::<Vec<_>>(),
                    "occupations": s.occupations.iter().enumerate()
                        .map(|(i, &q)| q + s.shared_beta.get(i).copied().unwrap_or(0.))
                        .collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            });
            if let Some(map) = frame.as_object_mut() {
                map.insert("ibo_weights".into(), ibo_weights(d, path, k));
            }
            if coefficients && let Some(map) = frame.as_object_mut() {
                map.insert("basis".into(), json!(f.basis));
                map.insert(
                    "coefficients".into(),
                    d.tracks
                        .iter()
                        .enumerate()
                        .filter_map(|(id, t)| {
                            Some((id.to_string(), json!(d.point(t, k)?.coefficients?)))
                        })
                        .collect::<serde_json::Map<_, _>>()
                        .into(),
                );
            }
            frame
        })
        .collect();
    let mut ranked: Vec<_> = d
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(id, t)| Some((id, t.character.as_ref()?.score_hartree)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let rank = |id: usize| ranked.iter().position(|&(t, _)| t == id).map(|r| r + 1);
    let character = |label: &Option<OrbitalLabel>| label.as_ref().map(|l| json!(l));
    let tracks: Vec<Value> = d
        .tracks
        .iter()
        .enumerate()
        .map(|(id, t)| {
            let shown = t.channel == 0;
            let energies: Vec<_> = (0..plot.samples())
                .map(|k| d.point(t, k).map(|p| ev(p.energy_hartree)))
                .collect();
            let occupations: Vec<_> = (0..plot.samples())
                .map(|k| d.point(t, k).map(|p| p.occupation))
                .collect();
            json!({
                "id": id,
                "channel": t.channel,
                "name": shown.then(|| plot.spin_label(plot.track_name(id))),
                "summary": shown.then(|| plot.describe(id, light)),
                "rank": rank(id),
                "score_hartree": t.character.as_ref().map(|c| c.score_hartree),
                "reacting_weight": t.character.as_ref().map(|c| c.reacting_weight),
                "energy_span_hartree": t.character.as_ref().map(|c| c.energy_span_hartree),
                "start": shown.then(|| plot.frontier_name(0, plot.level(t, 0))),
                "end": shown.then(|| plot.frontier_name(plot.samples() - 1, plot.level(t, plot.samples() - 1))),
                "levels": t.levels,
                "energies_ev": energies,
                "occupations": occupations,
                "overlaps": t.steps,
                "character": t.character.as_ref().map(|c| json!(c)),
                "start_character": character(&t.start_character),
                "end_character": character(&t.end_character),
                "labels": (shown && !plot.mirrors.is_empty())
                    .then(|| (0..plot.samples()).map(|k| plot.label(id, k)).collect::<Vec<_>>()),
            })
        })
        .collect();
    let crossings: Vec<Value> = d
        .crossings
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({
                "tracks": c.tracks,
                "channel": c.channel,
                "sample": c.sample,
                "path_index": c.frame_index,
                "coordinate": d.frames.get(c.sample).map(|f| f.coordinate),
                "kind": match c.kind {
                    CrossingKind::AvoidedCandidate => "avoided_candidate",
                    CrossingKind::UnresolvedExchange => "unresolved_exchange",
                    CrossingKind::Degenerate => "degenerate",
                },
                "gap_ev": ev(c.gap_hartree),
                "circled": plot.crossings().any(|j| j == i),
                "text": (c.channel == 0).then(|| plot.crossing_text(i)),
            })
        })
        .collect();
    let correlation = (view == View::Wh)
        .then(|| plot.correlation(light))
        .flatten();
    let symmetry = json!({
        "status": if plot.path_labels.is_some() { "labelled" } else if off.is_some() { "unavailable" } else { "not_requested" },
        "reason": off,
        "mirrors": plot.mirrors.iter().map(|&(index, name)| json!({"index": index, "name": name})).collect::<Vec<_>>(),
        "legend": plot.legend().map(|(labels, meaning)| json!({"labels": labels, "meaning": meaning})),
        "note": plot.path_labels.as_ref().and_then(|_| plot.symmetry_note(plot.default_range())),
        "crossings": plot.symmetry_crossings().iter().map(|r| json!({
            "samples": [r.step.saturating_sub(1), r.step],
            "coordinate": r.x,
            "energy_ev": r.energy,
            "resolved": r.resolved,
        })).collect::<Vec<_>>(),
        "correlation": correlation.as_ref().map(|c| json!({
            "verdict": verdict(&c.verdict),
            "text": plot.correlation_text(c, light),
            "summary": super::correlation::describe(plot, c, light),
            "columns": c.columns(plot),
            "samples": [c.range.start(), c.range.end()],
            "rigid": c.rigid,
            "levels": c.levels.iter().map(|l| json!({
                "track": l.track,
                "reactant_ev": l.reactant,
                "product_ev": l.product,
                "label": l.label,
                "product_label": l.product_label,
                "electrons": l.electrons,
            })).collect::<Vec<_>>(),
        })),
    });
    let names = names(&path.trajectory.numbers);
    let ibos = json!({
        "status": match d.ibo_status() {
            IboStatus::Complete => "complete",
            IboStatus::Unavailable => "unavailable",
            IboStatus::NotRun => "not_run",
        },
        "warning": d.ibo_warning.as_deref().map(localized::plain),
        "listed": localized::listed(d),
        "tracks": d.ibos.iter().enumerate().map(|(rank, t)| json!({
            "rank": rank + 1,
            "label": localized::label(t, &names),
            "spin": t.spin,
            "transferred_electrons": t.transferred_charge,
            "transfer_path_indices": t.transfer_frames,
            "population_change": localized::population_change(d, rank)
                .into_iter().map(|(_, change)| change).collect::<Vec<_>>(),
            "populations": t.charges.chunks_exact(path.trajectory.numbers.len().max(1))
                .collect::<Vec<_>>(),
            "arrow": d.curly_arrow(rank).map(|(from, to)| json!({
                "from": localized::named(from, &names),
                "to": localized::named(to, &names),
            })),
            "changes": t.changes.iter().map(|c| json!({
                "path_index": c.frame,
                "kind": c.character.kind,
                "atoms": c.character.atoms.iter().map(|a| a + 1).collect::<Vec<_>>(),
                "name": localized::named(&c.character, &names),
            })).collect::<Vec<_>>(),
            "coefficients": coefficients.then(|| (0..plot.samples())
                .map(|k| d.ibo_point(rank, k).and_then(|p| p.coefficients))
                .collect::<Vec<_>>()),
        })).collect::<Vec<_>>(),
    });
    json!({
        "schema_version": 1,
        "view": view.key(),
        "light": light,
        "path": {
            "samples": plot.samples(),
            "ts_sample": plot.ts,
            "ends": plot.ends,
            "coordinate_units": "sqrt(amu)*bohr",
            "span": [plot.span.0, plot.span.1],
            "atoms": path.trajectory.numbers.len(),
            "forming": one_based(forming),
            "breaking": one_based(breaking),
            "unrestricted": plot.unrestricted(),
        },
        "frames": frames,
        "tracks": tracks,
        "crossings": crossings,
        "symmetry": symmetry,
        "ibos": ibos,
    })
}

/// Each occupied canonical track at `sample` as a mix of the localized tracks:
/// squared overlaps keyed by IBO rank, as the localization's metric gives them,
/// and their sum as is. `unavailable` without coefficients, as in light saves,
/// and `not_run` for a path that kept them but was never localized.
fn ibo_weights(d: &crate::qcdata::walsh::WalshDiagram, path: &IrcPath, sample: usize) -> Value {
    let frame = d.frames.get(sample);
    let xyz = frame
        .and_then(|f| path.orbital_frame(f.path_index))
        .map(|f| f.positions_angstrom);
    let rows = match xyz.map(|xyz| d.ibo_makeup(sample, &xyz)) {
        Some(Ok(Some(rows))) => rows,
        Some(Err(error)) => {
            return json!({"status": "unavailable", "reason": localized::plain(&error.to_string())});
        }
        _ if d.ibo_status() == IboStatus::NotRun && frame.is_some_and(|f| f.basis.is_some()) => {
            return json!({"status": "not_run"});
        }
        _ => return json!({"status": "unavailable"}),
    };
    let round = |w: f64| (w * 1e6).round() / 1e6;
    json!({
        "status": "complete",
        "rows": rows.iter().map(|r| json!({
            "track": r.track,
            "spin": r.spin,
            "sum": round(r.weights.iter().sum()),
            // Ranks as `ibos.tracks` numbers them; weights below 0.001 are left out.
            "weights": (r.weights.iter().enumerate())
                .filter(|&(_, &w)| w >= 1e-3)
                .map(|(rank, &w)| ((rank + 1).to_string(), json!(round(w))))
                .collect::<serde_json::Map<_, _>>(),
        })).collect::<Vec<_>>(),
    })
}

/// Atoms named by element and XYZ number, "C1", as the drawing's map numbers name them.
pub fn names(numbers: &[u8]) -> Vec<localized::Name> {
    numbers
        .iter()
        .zip(1..)
        .map(|(&z, number)| localized::Name {
            symbol: crate::chemistry::ELEMENTS
                .get(usize::from(z))
                .map_or("?", |e| e.symbol),
            number,
            drawn: true,
        })
        .collect()
}

fn verdict(verdict: &Verdict) -> Value {
    match verdict {
        Verdict::Forbidden {
            occupations,
            occupied_track,
            virtual_track,
            occupied_label,
            virtual_label,
            product_character,
            ..
        } => json!({
            "kind": "forbidden",
            "occupations": occupations,
            "occupied_track": occupied_track,
            "virtual_track": virtual_track,
            "occupied_label": occupied_label,
            "virtual_label": virtual_label,
            "product_character": product_character,
        }),
        Verdict::Allowed {
            all_occupied_stay_occupied,
            smallest_gap_ev,
            ..
        } => json!({
            "kind": "allowed",
            "all_occupied_stay_occupied": all_occupied_stay_occupied,
            "smallest_gap_ev": smallest_gap_ev,
        }),
        Verdict::Unknown { reason } => json!({"kind": "unknown", "reason": reason}),
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[tokio::test]
async fn png_and_svg_embed_the_same_path_figure() {
    use crate::qcdata::walsh::{OrbitalFrame, Spectrum, WalshDiagram};

    let frames = [-1., 0., 1.]
        .into_iter()
        .enumerate()
        .map(|(path_index, coordinate)| OrbitalFrame {
            path_index,
            coordinate,
            basis: None,
            channels: vec![Spectrum {
                energies_hartree: vec![-0.25 + 0.02 * coordinate, 0.1 - 0.03 * coordinate],
                occupations: vec![2., 0.],
                shared_beta: vec![],
                coefficients: vec![],
            }],
        })
        .collect();
    let plot = Plot {
        diagram: Arc::new(WalshDiagram::new(frames)),
        ts: 1,
        span: (-1., 1.),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    let view = shown(View::Energy, false);
    let vector = svg(&plot, view).await.unwrap();
    let raster = png(&plot, view).await.unwrap();
    let reader = ::png::Decoder::new(raster.as_slice()).read_info().unwrap();
    assert_eq!(reader.info().pixel_dims.unwrap().xppu, 47_244); // 1200 dpi
    let drawing = crate::payload::read(&raster).unwrap().unwrap();
    assert!(!drawing.graphics.is_empty() && !drawing.annotations.is_empty());
    assert_eq!(drawing, crate::payload::read(&vector).unwrap().unwrap());
}

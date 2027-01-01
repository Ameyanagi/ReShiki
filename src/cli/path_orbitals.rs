//! `path-orbitals`: the Path tab's "Orbitals along the path" for a saved drawing or `ts --out-dir`.
use super::{args::PathOrbitals, host::CliError, io::read_input};
use crate::document::Document;
use crate::path_orbitals::irc::Sidecar;
use crate::path_orbitals::{
    arrows, localized,
    report::{self, View},
    saved,
};
use crate::qcdata::walsh::IboStatus;
use std::{fs::File, io::Write, path::Path};

fn read(dir: &Path) -> Result<Sidecar, String> {
    let file = dir.join("irc-path.json");
    let text = std::fs::read(&file).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "{} has no irc-path.json; rerun `reshiki --cli ts --out-dir` with this version",
                dir.display()
            )
        } else {
            format!("cannot read {}: {error}", file.display())
        }
    })?;
    Sidecar::read(&text).map_err(|error| format!("{}: {error}", file.display()))
}

pub(super) async fn run(
    command: PathOrbitals,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let outputs = [
        ("--json", command.json.as_deref()),
        ("--svg", command.svg.as_deref()),
        ("--png", command.png.as_deref()),
        ("--place-arrows", command.place_arrows.as_deref()),
    ];
    if let Some(path) = outputs
        .iter()
        .filter_map(|(_, path)| *path)
        .find(|path| std::fs::symlink_metadata(path).is_ok())
    {
        // Outputs are created before the worker, so an interrupted run can leave one empty.
        return Err(CliError::Failed(format!(
            "{} already exists; if it is an empty file left by an interrupted run, delete it",
            path.display()
        )));
    }
    // Let create_new detect aliases according to the destination file system.
    // Canonicalization is only for naming the two flags in the diagnostic.
    let mut created: Vec<(&str, &Path)> = Vec::new();
    let mut files = [None, None, None, None];
    for ((flag, path), slot) in outputs.into_iter().zip(&mut files) {
        let Some(path) = path else { continue };
        match File::create_new(path) {
            Ok(file) => {
                *slot = Some(file);
                created.push((flag, path));
            }
            Err(error) => {
                let message = if error.kind() == std::io::ErrorKind::AlreadyExists
                    && let Some((other, _)) = created.iter().find(|(_, prior)| {
                        created.len() == 1
                            || prior.canonicalize().is_ok_and(|file| {
                                path.canonicalize().is_ok_and(|target| target == file)
                            })
                    }) {
                    format!("{other} and {flag} both name {}", path.display())
                } else {
                    format!("cannot write {}: {error}", path.display())
                };
                remove(&created);
                return Err(CliError::Failed(message));
            }
        }
    }
    let result = compute(&command, files, out, err).await;
    if result.is_err() {
        remove(&created);
    }
    result
}

/// Removes the outputs a failed run created.
fn remove(created: &[(&str, &Path)]) {
    for (_, path) in created {
        std::fs::remove_file(path).ok();
    }
}

async fn compute(
    command: &PathOrbitals,
    [json, svg, png, arrows_file]: [Option<File>; 4],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let warn = |err: &mut dyn Write, message: &str| {
        let _ = writeln!(err, "reshiki: warning: {message}");
    };
    let mut drawing = None;
    let (mut path, settings, forming, breaking) = if command.from.is_dir() {
        if command.result.is_some() || command.place_arrows.is_some() {
            return Err(CliError::Failed(
                "--result and --place-arrows require .rsk input".into(),
            ));
        }
        let source = read(&command.from).map_err(CliError::Failed)?;
        if !source.verified {
            warn(
                err,
                &format!(
                    "{} is an unverified transition-state candidate",
                    command.from.display()
                ),
            );
        }
        let zero_based = |pairs: Vec<[usize; 2]>| -> Vec<[usize; 2]> {
            pairs.into_iter().map(|[i, j]| [i - 1, j - 1]).collect()
        };
        (
            source.path,
            source.settings,
            zero_based(source.form),
            zero_based(source.break_),
        )
    } else {
        let bytes = read_input(Some(&command.from), crate::qcread::MAX_FILE_BYTES)
            .map_err(CliError::Failed)?;
        let doc = Document::from_native_file(&bytes).map_err(CliError::Failed)?;
        let selected = saved::select(&doc, command.result).map_err(CliError::Failed)?;
        for message in &selected.warnings {
            warn(err, message);
        }
        let data = (
            selected.path.clone(),
            selected.settings.clone(),
            selected.search.forming_bonds.clone(),
            selected.search.breaking_bonds.clone(),
        );
        if command.place_arrows.is_some() {
            let stored = selected.stored;
            let drawn = arrows::preflight(&doc, &stored.result, stored.attachment)
                .map_err(CliError::Failed)?;
            let cache = (selected.path.orbitals.clone(), stored.keep_full);
            drawing = Some((drawn, cache, doc, crate::document::View::read(&bytes)));
        }
        data
    };
    if let Some(message) = path.orbitals.warning() {
        warn(err, &message);
    }
    let cached = path.orbitals.get();
    if let Some(diagram) = cached.as_deref() {
        if drawing.is_some()
            && diagram.ibo_status() == IboStatus::Unavailable
            && let Some(warning) = &diagram.ibo_warning
        {
            return Err(CliError::Failed(localized::plain(warning)));
        }
        if !path.has_frames() && path.orbital_geometries.is_empty() {
            let needs_frames = matches!(command.view, Some(View::Symmetry | View::Wh))
                || (command.coefficients && !diagram.has_coefficients())
                || (drawing.is_some() && diagram.ibo_status() == IboStatus::NotRun);
            if needs_frames {
                return Err(CliError::Failed(
                    "missing IRC frames, save the search with Keep full results enabled".into(),
                ));
            }
        }
    }
    let _ = writeln!(
        err,
        "Path orbitals at {} sampled frames",
        path.orbital_sample_indices().len()
    );
    // An energy figure or just the arrows can use saved populations directly.
    // JSON also reports orbital overlaps, which require a basis when available.
    let use_tracks = !command.coefficients
        && json.is_none()
        && (command.view == Some(View::Energy)
            || (drawing.is_some() && command.view.is_none() && svg.is_none() && png.is_none()))
        && cached.is_some_and(|d| d.ibo_status() != IboStatus::NotRun);
    if !use_tracks {
        saved::compute(
            &mut path,
            &settings,
            &forming,
            &breaking,
            &Default::default(),
            |_, _| {},
        )
        .map_err(CliError::Failed)?;
    }
    let failed = || CliError::Failed("the path's orbitals cannot be plotted".into());
    let (plot, off, view) = report::resolve(&path, &forming, command.view).ok_or_else(failed)?;
    if command.view == Some(View::Wh) && view != View::Wh {
        let _ = writeln!(
            err,
            "reshiki: this path has no wh view; showing the {} view",
            view.key()
        );
    }
    // Only the WH view draws a promoted configuration, so --light changes nothing else.
    let light = report::lit(view, command.light);
    if command.light && !light {
        let _ = writeln!(
            err,
            "reshiki: --light applies only to the wh view; showing the {} view as computed",
            view.key()
        );
    }
    if let (Some(file), Some(name), Some((drawn, (cache, keep_full), mut doc, camera))) =
        (arrows_file, &command.place_arrows, drawing)
    {
        let names = arrows::atom_names(&doc, &path.trajectory.numbers, &drawn);
        let placed = arrows::place_on(&mut doc, &drawn, &plot.diagram, &names);
        for message in &placed.skipped {
            warn(err, message);
        }
        if placed.placed.is_empty() {
            return Err(CliError::Failed(
                plot.diagram
                    .ibo_warning
                    .as_deref()
                    .map(localized::plain)
                    .unwrap_or_else(|| {
                        "No localized orbital changes could be drawn on the reactants".into()
                    }),
            ));
        }
        // Sampling detaches the working path from the selected result.
        // Save its diagram with the drawing's usual full or light policy.
        cache.publish(if keep_full {
            plot.diagram.clone()
        } else {
            std::sync::Arc::new(plot.diagram.light())
        });
        doc.validate().map_err(CliError::Failed)?;
        write(
            file,
            name,
            &doc.file_json_with_view(camera).map_err(CliError::Failed)?,
        )?;
        let _ = writeln!(
            err,
            "Placed {} electron-flow arrows in {}",
            placed.placed.len(),
            name.display()
        );
    }
    if let Some((file, name)) = json.zip(command.json.as_ref()) {
        let mut text = report::json(
            &plot,
            &path,
            (&forming, &breaking),
            (view, light, off.as_deref()),
            command.coefficients,
        )
        .to_string();
        text.push('\n');
        write(file, name, text.as_bytes())?;
    }
    let shown = report::shown(view, light);
    if let Some((file, name)) = svg.zip(command.svg.as_ref()) {
        let svg = report::svg(&plot, shown).await.map_err(CliError::Failed)?;
        write(file, name, &svg)?;
    }
    if let Some((file, name)) = png.zip(command.png.as_ref()) {
        let png = report::png(&plot, shown).await.map_err(CliError::Failed)?;
        write(file, name, &png)?;
    }
    write_summary(
        &plot,
        &path.trajectory.numbers,
        view,
        light,
        off.as_deref(),
        out,
    )
    .map_err(CliError::Stdout)
}

/// Fills an output created before the computation.
fn write(mut file: File, path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| CliError::Failed(format!("cannot write {}: {error}", path.display())))
}

/// What the Path tab lists: the view and verdict, the top-ranked tracks, the circled
/// crossings and the top localized orbitals.
fn write_summary(
    plot: &crate::path_orbitals::Plot,
    numbers: &[u8],
    view: View,
    light: bool,
    off: Option<&str>,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let d = &plot.diagram;
    writeln!(
        out,
        "Path orbitals · {} frames · {} at frame {} · {} view",
        plot.samples(),
        plot.reference_label(),
        plot.ts + 1,
        view.key()
    )?;
    if let Some((_, meaning)) = plot.legend() {
        writeln!(out, "Symmetry      {meaning}")?;
    } else if let Some(reason) = off {
        writeln!(out, "Symmetry      {reason}")?;
    }
    if let Some(c) = (view == View::Wh)
        .then(|| plot.correlation(light))
        .flatten()
    {
        writeln!(out, "Verdict       {}", plot.correlation_text(&c, light))?;
    }
    let mut ranked: Vec<_> = plot
        .tracks()
        .filter_map(|(id, t)| Some((id, t.character.as_ref()?.score_hartree)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, &(id, _)) in ranked.iter().take(5).enumerate() {
        let head = if i == 0 { "Tracks" } else { "" };
        writeln!(out, "{head:<14}{}. {}", i + 1, plot.describe(id, light))?;
    }
    // The labelled views circle the filled–empty crossings of different symmetry.
    let circled: Vec<String> =
        if plot.path_labels.is_some() {
            plot.symmetry_crossings()
            .iter()
            .map(|r| {
                let coarse = if r.resolved { "" } else { " (path too coarse to resolve)" };
                format!(
                    "Filled–empty, different symmetry · {:.2} eV between frames {} and {}{coarse}",
                    r.energy,
                    r.step,
                    r.step + 1
                )
            })
            .collect()
        } else {
            plot.crossings().map(|c| plot.crossing_text(c)).collect()
        };
    for (i, text) in circled.iter().take(5).enumerate() {
        let head = if i == 0 { "Crossings" } else { "" };
        writeln!(out, "{head:<14}{text}")?;
    }
    if circled.len() > 5 {
        writeln!(
            out,
            "{:<14}and {} more; --json lists them all",
            "",
            circled.len() - 5
        )?;
    }
    let names = report::names(numbers);
    for (i, t) in d.ibos.iter().take(localized::listed(d)).enumerate() {
        let head = if i == 0 { "Localized" } else { "" };
        writeln!(out, "{head:<14}{}. {}", i + 1, localized::label(t, &names))?;
    }
    if let Some(warning) = &d.ibo_warning {
        writeln!(out, "Localized     {}", localized::plain(warning))?;
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn png_aliases_and_failed_path_reads_leave_no_new_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("data.json");
    let svg = dir.path().join("plot.svg");
    let png = dir.path().join("plot.png");
    let command = |png: &Path| PathOrbitals {
        from: dir.path().to_path_buf(),
        result: None,
        place_arrows: None,
        json: Some(json.clone()),
        svg: Some(svg.clone()),
        png: Some(png.to_path_buf()),
        view: None,
        light: false,
        coefficients: false,
    };
    for (flag, target) in [("--json", &json), ("--svg", &svg)] {
        let alias = dir.path().join(".").join(target.file_name().unwrap());
        let result = run(command(&alias), &mut Vec::new(), &mut Vec::new()).await;
        assert!(matches!(result, Err(CliError::Failed(message))
            if message == format!("{flag} and --png both name {}", alias.display())));
        assert!(!json.exists() && !svg.exists());
    }
    let result = run(command(&png), &mut Vec::new(), &mut Vec::new()).await;
    assert!(
        matches!(result, Err(CliError::Failed(message)) if message.contains("has no irc-path.json"))
    );
    assert!(!json.exists() && !svg.exists() && !png.exists());

    std::fs::write(&png, b"existing").unwrap();
    let result = run(command(&png), &mut Vec::new(), &mut Vec::new()).await;
    assert!(matches!(result, Err(CliError::Failed(message)) if message.contains("already exists")));
    assert_eq!(std::fs::read(&png).unwrap(), b"existing");
    assert!(!json.exists() && !svg.exists());
}

#[cfg(test)]
mod saved_drawing_tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    const CLAISEN: &[u8] =
        include_bytes!("../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk");
    const IRC: &str = "/science/results/0/result/run/transition_state/irc";

    fn command(dir: &Path) -> PathOrbitals {
        PathOrbitals {
            from: dir.join("path.rsk"),
            result: None,
            place_arrows: Some(dir.join("arrows.rsk")),
            json: None,
            svg: None,
            png: None,
            view: None,
            light: false,
            coefficients: false,
        }
    }

    #[tokio::test]
    async fn legacy_light_save_supports_energy_and_arrows_but_not_recalculation() {
        let dir = tempfile::tempdir().unwrap();
        let mut drawing: Value = serde_json::from_slice(CLAISEN).unwrap();
        let irc = drawing.pointer_mut(IRC).unwrap();
        irc.as_object_mut().unwrap().remove("orbital_geometries");
        let mut request = command(dir.path());
        fs::write(&request.from, serde_json::to_vec(&drawing).unwrap()).unwrap();
        request.view = Some(View::Energy);
        request.json = Some(dir.path().join("report.json"));
        run(request, &mut Vec::new(), &mut Vec::new())
            .await
            .unwrap();
        let report: Value =
            serde_json::from_slice(&fs::read(dir.path().join("report.json")).unwrap()).unwrap();
        assert_eq!(report["view"], "energy");
        assert_eq!(report["frames"][0]["ibo_weights"]["status"], "unavailable");
        assert_eq!(report["ibos"]["status"], "complete");
        let placed =
            Document::from_native_file(&fs::read(dir.path().join("arrows.rsk")).unwrap()).unwrap();
        assert_eq!(
            placed
                .arrows
                .iter()
                .filter(|a| a.start_anchor.is_some())
                .count(),
            3
        );
        let path = saved::select(&placed, None).unwrap().path;
        assert!(path.orbital_geometries.is_empty());
        assert!(!path.orbitals.get().unwrap().has_coefficients());

        for view in [View::Energy, View::Wh, View::Symmetry] {
            let mut request = command(dir.path());
            request.place_arrows = None;
            request.view = Some(view);
            request.coefficients = view == View::Energy;
            let target = dir.path().join("needs-frames.json");
            request.json = Some(target.clone());
            let error = run(request, &mut Vec::new(), &mut Vec::new())
                .await
                .unwrap_err();
            assert!(
                matches!(error, CliError::Failed(message) if message.contains("missing IRC frames"))
            );
            assert!(!target.exists());
        }
    }

    #[tokio::test]
    async fn placement_reports_unavailable_localization_and_checks_the_reactant_before_sampling() {
        let dir = tempfile::tempdir().unwrap();
        let mut drawing: Value = serde_json::from_slice(CLAISEN).unwrap();
        let orbitals = &mut drawing.pointer_mut(IRC).unwrap()["orbitals"];
        orbitals["ibos"] = json!([]);
        orbitals["ibo_warning"] = json!("IBOs unavailable: fractional occupations at frame 0");
        for expected in [
            "Localized orbitals unavailable: fractional occupations at frame 1",
            "Arrows need a path that starts at the reactant",
        ] {
            let request = command(dir.path());
            fs::write(&request.from, serde_json::to_vec(&drawing).unwrap()).unwrap();
            let mut err = Vec::new();
            let error = run(request, &mut Vec::new(), &mut err).await.unwrap_err();
            assert!(
                matches!(error, CliError::Failed(ref message) if message == expected),
                "{error:?}"
            );
            assert!(!String::from_utf8(err).unwrap().contains("sampled frames"));
            assert!(!dir.path().join("arrows.rsk").exists());
            let path = drawing.pointer_mut(IRC).unwrap();
            path["reached"][0] = json!("other");
            path.as_object_mut().unwrap().remove("orbitals");
        }
    }
}

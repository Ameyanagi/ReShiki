//! `path-orbitals`: the Path tab's "Orbitals along the path" for a `ts --out-dir`.
use super::{args::PathOrbitals, host::CliError};
use crate::path_orbitals::irc::Sidecar;
use crate::path_orbitals::{
    localized,
    report::{self, View},
};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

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
    let paths: Vec<PathBuf> = [&command.json, &command.svg]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    if let Some(path) = paths
        .iter()
        .find(|path| std::fs::symlink_metadata(path).is_ok())
    {
        // Outputs are created before the worker, so an interrupted run can leave one empty.
        return Err(CliError::Failed(format!(
            "{} already exists; if it is an empty file left by an interrupted run, delete it",
            path.display()
        )));
    }
    // Both outputs are created before the worker starts, so the file system decides
    // whether --json and --svg name one file: the second then finds the first.
    let mut files = Vec::new();
    for path in &paths {
        match File::create_new(path) {
            Ok(file) => files.push(file),
            Err(error) => {
                remove(paths.iter().take(files.len()));
                return Err(CliError::Failed(
                    if error.kind() == std::io::ErrorKind::AlreadyExists && !files.is_empty() {
                        format!("--json and --svg both name {}", path.display())
                    } else {
                        format!("cannot write {}: {error}", path.display())
                    },
                ));
            }
        }
    }
    let mut files = files.into_iter();
    let (json, svg) = (
        command.json.as_ref().and_then(|_| files.next()),
        command.svg.as_ref().and_then(|_| files.next()),
    );
    let result = compute(command, (json, svg), out, err).await;
    if result.is_err() {
        remove(&paths);
    }
    result
}

/// Removes the outputs a failed run created.
fn remove<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) {
    for path in paths {
        std::fs::remove_file(path).ok();
    }
}

async fn compute(
    command: PathOrbitals,
    (json, svg): (Option<File>, Option<File>),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let source = read(&command.from).map_err(CliError::Failed)?;
    if !source.verified {
        let _ = writeln!(
            err,
            "reshiki: warning: {} is an unverified transition-state candidate",
            command.from.display()
        );
    }
    let zero_based = |pairs: &[[usize; 2]]| -> Vec<[usize; 2]> {
        pairs.iter().map(|&[i, j]| [i - 1, j - 1]).collect()
    };
    let (forming, breaking) = (zero_based(&source.form), zero_based(&source.break_));
    let path = source.path;
    let executable = std::env::current_exe().map_err(|error| {
        CliError::Failed(format!("cannot locate the xTB worker executable: {error}"))
    })?;
    let _ = writeln!(
        err,
        "Computing orbitals at {} path frames",
        path.orbital_sample_indices().len()
    );
    let diagram = reshiki_xtb_jobs::walsh::calculate(
        &executable,
        &path,
        &source.settings,
        &forming,
        &breaking,
        &Default::default(),
        |_, _| {},
    )
    .map_err(CliError::Failed)?;
    path.orbitals.publish(Arc::new(diagram));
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
    if let Some((file, name)) = svg.zip(command.svg.as_ref()) {
        let svg = report::svg(&plot, report::shown(view, light))
            .await
            .map_err(CliError::Failed)?;
        write(file, name, &svg)?;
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

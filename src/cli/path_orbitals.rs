//! `path-orbitals`: the Path tab's "Orbitals along the path" for a `ts --out-dir`.
use super::{args::PathOrbitals, host::CliError, io};
use crate::path_orbitals::{
    localized,
    report::{self, View},
};
use crate::qcdata::{IrcPath, XtbSettings};
use std::{io::Write, path::Path, sync::Arc};

/// `irc-path.json` as `ts --out-dir` writes it (schema_version 1).
#[derive(serde::Deserialize)]
struct Source {
    schema_version: u32,
    verified: bool,
    settings: XtbSettings,
    form: Vec<[usize; 2]>,
    #[serde(rename = "break")]
    break_: Vec<[usize; 2]>,
    path: IrcPath,
}

fn read(dir: &Path) -> Result<Source, String> {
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
    let source: Source = serde_json::from_slice(&text)
        .map_err(|error| format!("{} is not a ts irc-path.json: {error}", file.display()))?;
    if source.schema_version != 1 {
        return Err(format!(
            "{} has schema_version {}; this version reads 1",
            file.display(),
            source.schema_version
        ));
    }
    source
        .path
        .validate()
        .map_err(|error| format!("{}: {error}", file.display()))?;
    let atoms = source.path.trajectory.numbers.len();
    if let Some([i, j]) = source
        .form
        .iter()
        .chain(&source.break_)
        .find(|pair| pair.iter().any(|&a| a == 0 || a > atoms))
    {
        return Err(format!(
            "{}: bond {i}-{j} names no atom of the path",
            file.display()
        ));
    }
    Ok(source)
}

pub(super) async fn run(
    command: PathOrbitals,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    for path in [&command.json, &command.svg].into_iter().flatten() {
        if std::fs::symlink_metadata(path).is_ok() {
            return Err(CliError::Failed(format!(
                "{} already exists",
                path.display()
            )));
        }
    }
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
    let (plot, off, view) = match command.view {
        Some(view) => {
            let (plot, off) = report::plot(&path, &forming, view).ok_or_else(failed)?;
            (plot, off, view)
        }
        // As the Path tab opens a labelled path: on its correlation diagram.
        None => match report::plot(&path, &forming, View::Wh).ok_or_else(failed)? {
            (plot, None) => (plot, None, View::Wh),
            (_, off) => {
                let (plot, _) = report::plot(&path, &forming, View::Energy).ok_or_else(failed)?;
                (plot, off, View::Energy)
            }
        },
    };
    if let Some(file) = &command.json {
        let mut text = report::json(
            &plot,
            &path,
            (&forming, &breaking),
            (view, command.light, off.as_deref()),
            command.coefficients,
        )
        .to_string();
        text.push('\n');
        io::write_output(file, text.as_bytes(), false).map_err(CliError::Failed)?;
    }
    if let Some(file) = &command.svg {
        use crate::export::{Background, FILE_PIXELS, publication};
        let doc = report::document(
            &plot,
            report::shown(view, command.light),
            "path-orbitals".into(),
        );
        // The app's default figure export: outlined text, the editable drawing inside.
        let engine = crate::engine::LocalEngine::in_process();
        let svg = publication(
            &engine,
            doc,
            "svg-office",
            false,
            true,
            Background::Canvas,
            1200,
            FILE_PIXELS,
        )
        .await
        .map_err(CliError::Failed)?;
        io::write_output(file, &svg.bytes, false).map_err(CliError::Failed)?;
    }
    write_summary(
        &plot,
        &path.trajectory.numbers,
        view,
        command.light,
        off.as_deref(),
        out,
    )
    .map_err(CliError::Stdout)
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
    let circled: Vec<_> = plot.crossings().collect();
    for (i, &c) in circled.iter().take(5).enumerate() {
        let head = if i == 0 { "Crossings" } else { "" };
        writeln!(out, "{head:<14}{}", plot.crossing_text(c))?;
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
        writeln!(
            out,
            "{head:<14}{}. {}",
            i + 1,
            plot.spin_label(localized::label(t, &names))
        )?;
    }
    if let Some(warning) = &d.ibo_warning {
        writeln!(out, "Localized     {}", localized::plain(warning))?;
    }
    Ok(())
}

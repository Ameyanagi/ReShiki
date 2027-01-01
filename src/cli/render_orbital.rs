//! Render one stored or freshly calculated orbital to SVG or PNG.
use super::{
    args::{Calc, OrbitalInput, RenderOrbital},
    host::CliError,
    io,
};
use crate::qcdata::Spin;
use reshiki_io::{
    export,
    orbital_scene::{Listed, Pick, Problem, Scene, Shown, keeps_rows},
};
use reshiki_model::document::Document;
use std::{io::Write, path::Path};

#[derive(serde::Serialize)]
struct Receipt {
    file: String,
    orbital: String,
    spin: Option<Spin>,
    energy_ev: Option<f64>,
    iso: f32,
    recomputed: bool,
    near_degenerate: bool,
}

pub(super) fn run(
    command: RenderOrbital,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    // Refused before any work, as the other commands do.
    if !command.force && std::fs::symlink_metadata(&command.output).is_ok() {
        return Err(CliError::Failed(format!(
            "{} exists; pass --force to replace",
            command.output.display()
        )));
    }
    if let Some(parent) = command.output.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        return Err(CliError::Failed(format!(
            "{} is not a directory",
            parent.display()
        )));
    }
    let (mut doc, result, near_degenerate) = match command.input {
        OrbitalInput::Native { file, result } => (native(&file)?, result, false),
        OrbitalInput::Xyz(calc) => {
            let (doc, near_degenerate) = calculate(*calc, err)?;
            (doc, Some(0), near_degenerate)
        }
    };
    let mut scene = open(&doc, result).map_err(problem)?;
    let result = scene.info().result;
    let (row, mut listed) = find(&scene, &command.shown)?;
    // A light save keeps only the rows of placed orbitals: the app recomputes the rest.
    let recomputed = !listed.available;
    if recomputed {
        recompute(&mut doc, result, row, err)?;
        scene = Scene::open(&doc, Some(result)).map_err(problem)?;
        listed = find(&scene, &command.shown)?.1;
    }
    scene
        .show(std::slice::from_ref(&command.shown))
        .map_err(problem)?;
    let svg = scene.render(&command.view).map_err(problem)?;
    let bytes = match command.png_size {
        Some(size) => png(svg, size).map_err(CliError::Failed)?,
        None => svg.into_bytes(),
    };
    io::write_output(&command.output, &bytes, command.force).map_err(CliError::Failed)?;
    let record = serde_json::to_string(&Receipt {
        file: command.output.display().to_string(),
        orbital: match listed.orbital {
            Pick::Name(name) => name,
            Pick::Index(index) => (index + 1).to_string(),
            Pick::Localized { .. } => listed.label,
        },
        spin: listed.spin,
        energy_ev: listed.energy_ev,
        iso: command.shown.iso,
        recomputed,
        near_degenerate,
    })
    .map_err(|error| CliError::Failed(error.to_string()))?;
    writeln!(out, "{record}").map_err(CliError::Stdout)
}

/// Result `result`, or by default the scene's pick: the first result with
/// coefficient rows. Only when no result keeps rows does it take the first
/// canonical one, to be recomputed.
pub(super) fn open(doc: &Document, result: Option<usize>) -> Result<Scene, Problem> {
    let results = &doc.science.results;
    match Scene::open(doc, result) {
        Err(error)
            if result.is_none()
                && !results.iter().any(|stored| keeps_rows(doc, &stored.result)) =>
        {
            match results
                .iter()
                .position(|stored| stored.result.orbitals.is_some())
            {
                Some(first) => Scene::open(doc, Some(first)),
                None => Err(error),
            }
        }
        scene => scene,
    }
}

/// The scene's entry for the orbital `shown` picks, and its row in its spin column.
fn find(scene: &Scene, shown: &Shown) -> Result<(u32, Listed), CliError> {
    let spin = shown.spin.unwrap_or(Spin::Alpha);
    let orbitals = scene.info().orbitals;
    if spin == Spin::Beta && orbitals.iter().all(|item| item.spin != Some(Spin::Beta)) {
        return Err(CliError::Failed(
            "this result has no separate beta orbitals".into(),
        ));
    }
    let mut column = orbitals
        .into_iter()
        .filter(|item| item.spin.unwrap_or(Spin::Alpha) == spin)
        .enumerate();
    match &shown.orbital {
        Pick::Index(index) => column.nth(*index),
        pick => column.find(|(_, item)| &item.orbital == pick),
    }
    .map(|(row, item)| (row as u32, item))
    .ok_or_else(|| CliError::Failed("this result has no such orbital".into()))
}

/// Bounded like a quantum-chemistry output: a full save keeps every
/// coefficient row, past the 16 MiB text budget of other `.rsk` imports.
fn native(file: &Path) -> Result<Document, CliError> {
    let bytes =
        io::read_input(Some(file), reshiki_io::qcread::MAX_FILE_BYTES).map_err(CliError::Failed)?;
    Document::from_native_file(&bytes)
        .map_err(|error| CliError::Failed(format!("cannot open {}: {error}", file.display())))
}

/// A light save drops a reaction path's coefficients, placed orbitals included.
const PATH_KEEPS_NO_ROWS: &str = "this file keeps no coefficients for that orbital of the reaction path; save it from ReShiki with Keep full results";

/// Recomputes row `row` of result `index` with the app's own recompute.
#[cfg(feature = "xtb")]
fn recompute(
    doc: &mut Document,
    index: usize,
    row: u32,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let gone = || CliError::Failed(format!("this file has no calculation result {index}"));
    let stored = doc.science.results.get(index).ok_or_else(gone)?;
    if stored.result.orbitals.is_none() {
        return Err(CliError::Failed(PATH_KEEPS_NO_ROWS.into()));
    }
    let frame = doc
        .science
        .frame(&stored.result.frame)
        .ok_or_else(|| CliError::Failed("the result's geometry is missing".into()))?;
    reshiki_xtb_jobs::orbitals::method(&stored.result).map_err(CliError::Failed)?;
    let _ = writeln!(
        err,
        "reshiki: this file keeps no coefficients for that orbital; recomputing them with xTB"
    );
    let orbitals = reshiki_xtb_jobs::orbitals::recompute(
        &stored.result,
        frame,
        vec![row],
        &reshiki_xtb_worker::client::Cancel::default(),
    )
    .map_err(CliError::Failed)?;
    let stored = doc.science.results.get_mut(index).ok_or_else(gone)?;
    std::sync::Arc::make_mut(&mut stored.result).orbitals = Some(orbitals);
    Ok(())
}

#[cfg(not(feature = "xtb"))]
fn recompute(doc: &mut Document, index: usize, _: u32, _: &mut dyn Write) -> Result<(), CliError> {
    if doc
        .science
        .results
        .get(index)
        .is_some_and(|stored| stored.result.orbitals.is_none())
    {
        return Err(CliError::Failed(PATH_KEEPS_NO_ROWS.into()));
    }
    Err(CliError::Failed(
        "this file keeps no coefficients for that orbital and xTB is not included in this build. \
         If full ReShiki can show the orbital, select it there and choose Appearance → Pin to model, \
         or place it on the drawing. Then save the .rsk"
            .into(),
    ))
}

/// The calculated document, and whether the worker found it near-degenerate.
#[cfg(feature = "xtb")]
fn calculate(mut command: Calc, err: &mut dyn Write) -> Result<(Document, bool), CliError> {
    use crate::qcdata::{Frame, Task};
    use reshiki_model::science::Stored;
    use std::sync::Arc;

    if let Some(solvent) = &mut command.solvent {
        solvent.correction =
            reshiki_xtb_jobs::method::solvent_correction(command.method.xtb_method());
    }
    let (computed, hello, geometry) = super::calc::compute(&command, err)?;
    if computed.near_degenerate {
        let _ = writeln!(err, "{}", super::calc::NEAR_DEGENERATE);
    }
    let engine = hello
        .engine
        .as_ref()
        .ok_or_else(|| CliError::Failed("the xTB worker returned no engine information".into()))?;
    let frame = Frame {
        numbers: geometry.numbers,
        positions_angstrom: geometry.positions,
        isotopes: vec![],
        masses_amu: vec![],
        charge: computed.settings.charge,
        multiplicity: computed.settings.uhf + 1,
        drawing_atoms: vec![],
    };
    let result = computed
        .to_calc_result(&frame, Task::Energy, engine, None)
        .map_err(|error| CliError::Failed(error.to_string()))?;
    let mut doc = Document::default();
    doc.science.frames.push(Arc::new(frame));
    doc.science
        .results
        .push(Stored::new(0, true, Arc::new(result)));
    Ok((doc, computed.near_degenerate))
}

#[cfg(not(feature = "xtb"))]
fn calculate(_: Calc, _: &mut dyn Write) -> Result<(Document, bool), CliError> {
    Err(CliError::Failed(
        "xTB is not included in this build; rendering from an XYZ file requires xTB".into(),
    ))
}

fn png(svg: String, size: u32) -> Result<Vec<u8>, String> {
    use resvg::tiny_skia::{Pixmap, Transform};

    let tree = export::parse_svg(svg)?;
    let scale = size as f32 / tree.size().width();
    let mut pixels = Pixmap::new(size, size).ok_or("could not create orbital image")?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    pixels.encode_png().map_err(|error| error.to_string())
}

fn problem(error: Problem) -> CliError {
    match error {
        Problem::Invalid(message) => CliError::Usage(message),
        Problem::Failed(message) => CliError::Failed(message),
    }
}

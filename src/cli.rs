#![deny(clippy::print_stdout, clippy::print_stderr)]
//! `reshiki --cli`: experimental command-line access to the agent tools.
//!
//! Drawing commands run on an in-process `HeadlessHost` through
//! `ToolHost::call`, the operation layer `reshiki --mcp` serves, so both
//! share the same import, analyze, render, compose and export semantics.
//! `calc`, `ts`, `path-orbitals` and `render-orbital` can call the isolated xTB worker.
//! `calc` prints the raw worker result. `calculate` prints the tool's compact summary.
//!
//! # Output contract
//!
//! - stdout carries only the primary output: the converted, rendered or
//!   composed file, a JSON result, or exactly one receipt
//!   JSON line when `--receipt` is given with `-o FILE`. With `-o FILE` and
//!   no `--receipt`, stdout stays empty except for `conformers`, `render-orbital`, `scheme` and `ts --rsk`. Every JSON line carries
//!   `"experimental": true` except `schema proposal`, which prints the raw
//!   JSON Schema, `calc`, which prints the worker calculation result, and
//!   `render-orbital`, which prints the rendered orbital's details.
//!   Plain-text output carries no banner.
//! - Warnings go to stderr as `reshiki: warning: {message}`, an operation
//!   error as `reshiki: error[{code}]: {message}` with the operation error
//!   code, any other error as `reshiki: error: {message}` and usage errors
//!   as `reshiki: {message}`. `export-input` warnings use `warning: {message}`.
//! - An operation, input or file error exits [`FAILURE`] (1), a usage error
//!   [`USAGE`] (2), and a failed write to stdout [`FAILURE`].
//!
//! Paths on the command line are read and written with the user's own
//! authority (no folder grants, no extension allowlist). Commands that offer
//! `--force` require it to replace existing files. `export-input --out` replaces
//! its output. Release builds on Windows are GUI
//! programs without a console, so their output must be redirected.

mod analyze;
mod args;
mod calc;
#[cfg(feature = "xtb")]
mod calculate;
mod commands;
mod compose;
#[cfg(feature = "xtb")]
mod conformers;
mod convert;
#[cfg(any(feature = "xtb", feature = "mlip"))]
mod crystal_search;
#[cfg(feature = "xtb")]
mod cube;
mod export_input;
mod host;
mod io;
mod mcp_usage;
#[cfg(feature = "xtb")]
mod movie;
#[cfg(feature = "xtb")]
mod movie_input;
mod name;
#[cfg(feature = "xtb")]
mod path_orbitals;
mod pieces;
mod predict_nmr;
mod reactions;
mod read_output;
mod reference;
mod render;
mod render_orbital;
#[cfg(feature = "xtb")]
mod scheme;
mod simulate;
#[cfg(not(feature = "desktop-lite"))]
mod skill;
#[cfg(any(feature = "xtb", feature = "mlip", test))]
mod ts;
#[cfg(feature = "xtb")]
mod ts_rsk;
#[path = "cli/ts/solvent.rs"]
mod ts_solvent;

pub use mcp_usage::{MCP_USAGE, heap};
pub use reference::{agent_reference, canonical_agent_reference};

use args::Command;
use host::{CliError, Session, labelled};
use reshiki_agent::{
    ops::documents::{EXPORT_FORMATS, IMPORT_FORMATS},
    stability::{DATA_NOT_INSTRUCTIONS, GUIDE_URL, NOTICE},
};
use serde_json::{Map, json};
use std::{
    ffi::OsString,
    io::{IsTerminal, Write},
};

pub const SUCCESS: i32 = 0;
pub const FAILURE: i32 = 1;
pub const USAGE: i32 = 2;

const PROGRAM: &str = if cfg!(feature = "desktop-lite") {
    "reshiki-lite"
} else {
    "reshiki"
};

const WARNING_PREFIX: &str = "reshiki: warning: ";
const ERROR_PREFIX: &str = "reshiki: error: ";
const USAGE_PREFIX: &str = "reshiki: ";

/// A command line [`parse`] accepted, for [`run`].
pub struct Parsed(Command);

impl Parsed {
    /// Whether the command may need an in-process PET activation workspace.
    pub fn uses_pet(&self) -> bool {
        cfg!(any(feature = "xtb", feature = "mlip"))
            && match &self.0 {
                Command::Simulate(job) => job.model == "pet-oam-l",
                Command::CrystalSearch(job) => {
                    job.model == "pet-oam-l" || job.also_model == Some("pet-oam-l")
                }
                _ => false,
            }
    }
}

/// Parses the tokens after `--cli` before anything is read or run. A usage
/// error, including a missing command, is written to `err` and returned as
/// [`USAGE`].
pub fn parse(args: &[OsString], err: &mut dyn Write) -> Result<Parsed, i32> {
    let Some((name, rest)) = args.split_first() else {
        let _ = err.write_all(help(None).as_bytes());
        return Err(USAGE);
    };
    args::parse(name, rest).map(Parsed).map_err(|message| {
        let _ = writeln!(err, "{USAGE_PREFIX}{message}");
        USAGE
    })
}

/// Runs a parsed command against the process's stdout and stderr.
///
/// Each write locks its stream only while it writes, so no lock is held
/// while the operation runs.
pub async fn run(command: Parsed) -> i32 {
    let terminal = std::io::stdout().is_terminal();
    execute(
        Ok(command),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
        terminal,
    )
    .await
}

/// Parses and runs one command and flushes both writers before returning.
/// `out` is never a terminal, so pdf and png may go to it.
///
/// A write or flush error on `out` returns [`FAILURE`] after one best-effort
/// line on `err`.
pub async fn run_with(args: Vec<OsString>, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let parsed = parse(&args, err);
    execute(parsed, out, err, false).await
}

async fn execute(
    parsed: Result<Parsed, i32>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: bool,
) -> i32 {
    let result = match parsed {
        Ok(Parsed(command)) => run_command(command, out, err, terminal).await,
        Err(code) => Ok(code),
    };
    let flushed = out.flush();
    let code = match result.and_then(|code| flushed.map(|()| code)) {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(err, "reshiki: could not write output: {error}");
            FAILURE
        }
    };
    let _ = err.flush();
    code
}

/// Runs one parsed command; only writes to `out` are `Err`.
async fn run_command(
    command: Command,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: bool,
) -> std::io::Result<i32> {
    let result = match command {
        Command::Help { topic, json: false } => out
            .write_all(help(topic).as_bytes())
            .map_err(CliError::Stdout),
        Command::Help { topic, json: true } => {
            writeln!(out, "{}", labelled(commands::catalog_json(topic))).map_err(CliError::Stdout)
        }
        Command::Tools => {
            let value = Map::from_iter([
                ("notice".into(), json!(NOTICE)),
                ("data_not_instructions".into(), json!(DATA_NOT_INSTRUCTIONS)),
                ("guide_url".into(), json!(GUIDE_URL)),
                ("tools".into(), reshiki_agent::ops::catalog::catalog_json()),
            ]);
            writeln!(out, "{}", labelled(value)).map_err(CliError::Stdout)
        }
        Command::Schema(args::Schema::Proposal) => {
            writeln!(out, "{}", reshiki_agent::schema()).map_err(CliError::Stdout)
        }
        Command::Schema(args::Schema::Mechanism) => {
            writeln!(out, "{}", reshiki_agent::ops::schema::mechanism_proposal())
                .map_err(CliError::Stdout)
        }
        #[cfg(not(feature = "desktop-lite"))]
        Command::Skill(skill) => skill::run(skill, out),
        Command::Info => info(out, err).await,
        Command::Version => version(out).map_err(CliError::Stdout),
        #[cfg(any(feature = "xtb", feature = "mlip"))]
        Command::DownloadModel => download_model(out).await,
        Command::Simulate(command) => simulate::run(command, out, err),
        Command::CrystalSearch(command) => {
            #[cfg(any(feature = "xtb", feature = "mlip"))]
            {
                crystal_search::run(command, out, err)
            }
            #[cfg(not(any(feature = "xtb", feature = "mlip")))]
            {
                let _ = command;
                Err(CliError::Failed(
                    "crystal-search requires a build with MLIP support".into(),
                ))
            }
        }
        Command::Calc(command) => {
            #[cfg(feature = "xtb")]
            {
                calc::run(command, out, err)
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::Conformers(command) => {
            #[cfg(feature = "xtb")]
            {
                conformers::run(command, out, err).await
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::Ts(command) => {
            #[cfg(any(feature = "xtb", feature = "mlip"))]
            {
                match ts::run(command, out, err) {
                    Ok(verified) => return Ok(if verified { SUCCESS } else { FAILURE }),
                    Err(error) => Err(error),
                }
            }
            #[cfg(not(any(feature = "xtb", feature = "mlip")))]
            {
                let _ = command;
                let _ = writeln!(
                    err,
                    "reshiki: TS calculations are not included in this build"
                );
                return Ok(FAILURE);
            }
        }
        #[cfg(feature = "xtb")]
        Command::TsMovie(command) => movie::run(command, err).map_err(CliError::Failed),
        #[cfg(not(feature = "xtb"))]
        Command::TsMovie(_) => {
            let _ = writeln!(err, "reshiki: xTB is not included in this build");
            return Ok(FAILURE);
        }
        Command::TsRsk(command) => {
            #[cfg(feature = "xtb")]
            {
                match ts_rsk::run(command, out, err).await {
                    Ok(verified) => return Ok(if verified { SUCCESS } else { FAILURE }),
                    Err(error) => Err(error),
                }
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::Scheme(command) => {
            #[cfg(feature = "xtb")]
            {
                match scheme::run(command, out, err).await {
                    Ok(complete) => return Ok(if complete { SUCCESS } else { FAILURE }),
                    Err(error) => Err(error),
                }
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::PathOrbitals(command) => {
            #[cfg(feature = "xtb")]
            {
                path_orbitals::run(command, out, err).await
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::Calculate(command) => {
            #[cfg(feature = "xtb")]
            {
                calculate::run(command, out, err).await
            }
            #[cfg(not(feature = "xtb"))]
            {
                let _ = command;
                let _ = writeln!(err, "reshiki: xTB is not included in this build");
                return Ok(FAILURE);
            }
        }
        Command::ReadOutput(command) => read_output::run(command, out, err).await,
        Command::Reactions {
            file,
            format,
            output,
            force,
        } => reactions::run(&file, format, output.as_deref(), force, out),
        Command::Convert(convert) => convert::run(convert, out, err, terminal).await,
        Command::Render(render) => render::run(render, out, err, terminal).await,
        Command::RenderOrbital(command) => render_orbital::run(command, out, err),
        Command::Compose(compose) => compose::run(compose, out, err, terminal).await,
        Command::Analyze(input) => analyze::run(input, out, err).await,
        Command::PredictNmr(command) => predict_nmr::run(command, out, err).await,
        Command::ExportInput(command) => export_input::run(command, out, err),
        Command::Name(name) => name::run(name, out, err).await,
        Command::PiecesCheck(files) => pieces::check(&files, out),
        Command::PiecesRender(render) => pieces::render(render, out, err, terminal).await,
    };
    match result {
        Ok(()) => Ok(SUCCESS),
        Err(CliError::Stdout(error)) => Err(error),
        Err(CliError::Usage(message)) => {
            let _ = writeln!(err, "{USAGE_PREFIX}{message}");
            Ok(USAGE)
        }
        Err(CliError::Tool { code, message }) => {
            let _ = writeln!(err, "reshiki: error[{code}]: {message}");
            Ok(FAILURE)
        }
        Err(CliError::Failed(message)) => {
            let _ = writeln!(err, "{ERROR_PREFIX}{message}");
            Ok(FAILURE)
        }
    }
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
async fn download_model(out: &mut dyn Write) -> Result<(), CliError> {
    use crate::mlip_download::{PET, PET_OVERRIDE_WARNING, install_pet, pet_override};

    // The synchronous installer owns its own network runtime.
    let path = tokio::task::spawn_blocking(install_pet)
        .await
        .map_err(|error| CliError::Failed(format!("Model download task failed: {error}")))?
        .map_err(CliError::Failed)?;
    let mut receipt = Map::from_iter([
        ("model".into(), json!(PET.id)),
        ("path".into(), json!(path.to_string_lossy())),
        ("weights_sha256".into(), json!(PET.sha256)),
        ("bytes".into(), json!(PET.size_bytes)),
        ("license".into(), json!(PET.license)),
    ]);
    if pet_override().is_some() {
        receipt.insert("warning".into(), json!(PET_OVERRIDE_WARNING));
    }
    writeln!(out, "{}", labelled(receipt)).map_err(CliError::Stdout)
}

fn version(out: &mut dyn Write) -> std::io::Result<()> {
    writeln!(out, "{PROGRAM} {}", crate::updates::CURRENT_VERSION)?;
    #[cfg(feature = "xtb")]
    {
        use reshiki_xtb_worker::{AXTB_LICENSE, AXTB_REV, AXTB_SOURCE, AXTB_VERSION};
        writeln!(
            out,
            "xTB: included (axtb {AXTB_VERSION}, {AXTB_LICENSE}, source {AXTB_SOURCE}/tree/{AXTB_REV})"
        )
    }
    #[cfg(not(feature = "xtb"))]
    writeln!(out, "xTB: not included in this build")
}

/// The help text for `topic`, or the overview, after the [`NOTICE`] line.
fn help(topic: Option<&'static commands::CommandSpec>) -> String {
    let body = match topic {
        None => commands::overview(),
        Some(spec) => (spec.body)(),
    };
    format!("{NOTICE}\n{}", edition_help(&body))
}

/// The shared help examples use Full's executable. Adapt only help text,
/// never command arguments, filenames or other user input.
fn edition_help(text: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(feature = "desktop-lite") {
        text.replace("reshiki --cli", "reshiki-lite --cli")
            .replace("reshiki --mcp", "full ReShiki's --mcp")
            .into()
    } else {
        text.into()
    }
}

/// `{info value, cli: {input_formats, output_formats}, experimental, api}`.
async fn info(out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    let mut session = Session::new();
    let mut value = session.call("info", json!({}), err).await?.value;
    let mut formats = Map::new();
    formats.insert("input_formats".into(), json!(input_formats()));
    formats.insert("output_formats".into(), json!(output_formats()));
    if cfg!(all(
        feature = "xtb",
        any(target_os = "macos", windows, target_os = "linux")
    )) {
        formats.insert(
            "path_animation".into(),
            json!({"video": "mp4", "codec": "H.264", "posters": "png"}),
        );
    }
    value.insert("cli".into(), formats.into());
    writeln!(out, "{}", labelled(value)).map_err(CliError::Stdout)
}

/// The CLI's molecular input format for an extension, ignoring ASCII case.
/// The argument parser first rejects known crystal paths using the app's
/// complete file-format mapping. Other unrecognized extensions use SMILES.
pub fn input_format(extension: &str) -> &'static str {
    crate::compatibility::structure_format(extension).unwrap_or("smiles")
}

/// The `--from` values: the import tool's `format` enum.
pub(crate) fn input_formats() -> &'static [&'static str] {
    IMPORT_FORMATS
}

/// The CLI also writes the native drawing that MCP saves through file_save.
pub(crate) fn output_formats() -> Vec<&'static str> {
    [EXPORT_FORMATS, &["rsk"]].concat()
}

/// The render `--to` values: the render tool's `format` enum.
pub(crate) fn render_formats() -> &'static [&'static str] {
    reshiki_agent::ops::render::FORMATS
}

#[cfg(test)]
mod tests;

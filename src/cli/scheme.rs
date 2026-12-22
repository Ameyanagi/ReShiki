//! Calculate the selected scheme on a copy, preserving the drawing's saved view.
use super::{
    args::Scheme,
    host::{CliError, labelled},
    io,
};
use crate::{
    document::{Document, View},
    reaction_profile::run::{Options, calculate_scheme},
};
use reshiki_xtb_worker::client::Cancel;
use std::io::Write;

pub(super) async fn run(
    command: Scheme,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, CliError> {
    if !command.force && command.output.symlink_metadata().is_ok() {
        return Err(CliError::Usage(format!(
            "{} exists; pass --force to replace",
            command.output.display()
        )));
    }
    let (sender, mut diagnostics) = tokio::sync::mpsc::unbounded_channel();
    let work = crate::task::spawn_blocking(move || {
        let bytes = io::read_input(Some(&command.input), crate::pictures::MAX_BYTES)?;
        let original = Document::from_native_file(&bytes)?;
        let mut options = Options::from_document(&original);
        if let Some(method) = command.level.method {
            options.level.method = method;
        }
        if let Some(solvent) = command.level.solvent {
            options.level.solvent = solvent;
        }
        options.arrows = command.arrows;
        options.unit = command.level.unit;
        options.barriers = !command.energies_only;
        options.free_energy = command.free_energy;
        options.images = command.images;
        options.threads = command.threads;
        options.accept_proposed = command.accept_proposed;
        let result = calculate_scheme(&original, &options, &Cancel::default(), |message| {
            let _ = sender.send(message);
        })?;
        let saved = result.document.file_json_with_view(View::read(&bytes))?;
        io::write_output(&command.output, &saved, command.force)?;
        Ok::<_, String>((result.summary, result.complete))
    });
    while let Some(message) = diagnostics.recv().await {
        let _ = writeln!(err, "{message}");
    }
    let (summary, complete) = work
        .await
        .map_err(|error| CliError::Failed(error.to_string()))?
        .map_err(CliError::Failed)?;
    if let serde_json::Value::Object(fields) = summary {
        writeln!(out, "{}", labelled(fields)).map_err(CliError::Stdout)?;
    }
    Ok(complete)
}

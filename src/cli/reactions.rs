//! Read recorded reaction steps before normal editing can drop source IDs.
use super::{
    host::{CliError, labelled},
    io,
};
use crate::notebook::{self, Format};
use reshiki_agent::ops::budget::Budgets;
use std::{io::Write, path::Path};

pub(super) fn run(
    file: &Path,
    format: Format,
    output: Option<&Path>,
    force: bool,
    out: &mut dyn Write,
) -> Result<(), CliError> {
    let input = match format {
        Format::Rsk => "reshiki",
        Format::Cdx => "cdx",
        Format::Cdxml => "cdxml",
    };
    let bytes = io::read_input(Some(file), io::limit(input, &Budgets::default()))
        .map_err(CliError::Failed)?;
    let notebook = match format {
        Format::Rsk => notebook::read_rsk(&bytes),
        Format::Cdx | Format::Cdxml => notebook::read_chem_draw(&bytes, format),
    }
    .map_err(CliError::Failed)?;
    let serde_json::Value::Object(fields) =
        serde_json::to_value(notebook).map_err(|e| CliError::Failed(e.to_string()))?
    else {
        return Err(CliError::Failed("Expected a reaction notebook".into()));
    };
    let mut json = labelled(fields).to_string();
    json.push('\n');
    if let Some(path) = output {
        io::write_output(path, json.as_bytes(), force).map_err(CliError::Failed)
    } else {
        out.write_all(json.as_bytes()).map_err(CliError::Stdout)
    }
}

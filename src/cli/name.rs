//! `reshiki --cli name`: import, generate locally, then verify reconstruction.
use super::{
    args::Name,
    host::{CliError, Session, labelled},
};
use crate::naming;
use serde_json::{Map, Value, json};
use std::io::Write;

pub(crate) async fn run(
    name: Name,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let json = name.json || name.locants;
    let result = write_name(name, out, err).await;
    if json {
        let detail = match &result {
            Err(CliError::Tool { code, message }) => Some((code.as_str(), message)),
            Err(CliError::Failed(message)) => Some(("failed", message)),
            _ => None,
        };
        if let Some((code, message)) = detail {
            let error =
                Map::from_iter([("error".into(), json!({ "code": code, "message": message }))]);
            writeln!(out, "{}", labelled(error)).map_err(CliError::Stdout)?;
        }
    }
    result
}

async fn write_name(name: Name, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    let mut session = Session::new();
    let (text, format) = session.text(name.input)?;
    // Import cleanup can drop stereo classes that naming rejects, such as
    // allene stereo, so the raw SMILES (before any title) is checked first.
    if format == "smiles" || format == "auto" && crate::engine::text_format(&text) == "smiles" {
        let smiles = text.split_whitespace().next().unwrap_or_default();
        naming::canonical_smiles(smiles).map_err(CliError::Failed)?;
    }
    let mut imported = session
        .call("import", json!({"format": format, "text": text}), err)
        .await?
        .value;
    let handle = imported
        .get("value")
        .and_then(|value| value.get("document"))
        .cloned()
        .unwrap_or_default();
    let document = session.document(handle)?;
    let identity = naming::document_identity(&document).map_err(CliError::Failed)?;
    let record = naming::generate_name_with_options(
        &identity,
        name.isotope_style,
        naming::Cancel::default(),
    )
    .await
    .map_err(|error| CliError::Failed(error.to_string()))?;
    if name.json || name.locants {
        // The value of the MCP name tool, so both report a name the same way.
        let named = naming::named(&record).map_err(CliError::Failed)?;
        let Ok(Value::Object(mut value)) = serde_json::to_value(named) else {
            return Err(CliError::Failed(
                "internal error: name is not an object".into(),
            ));
        };
        if name.locants {
            let locants = record
                .locants
                .as_ref()
                .map(|locants| locants.for_document(&document))
                .unwrap_or_default();
            value.insert(
                "locants".into(),
                json!(
                    document
                        .atoms
                        .iter()
                        .map(|atom| locants.get(&atom.id))
                        .collect::<Vec<_>>()
                ),
            );
        }
        // The import's warnings, validation and versions, as analyze reports
        // its own.
        let mut field = |name: &str| (name.to_owned(), imported.remove(name).unwrap_or_default());
        let result = Map::from_iter([
            ("value".into(), Value::Object(value)),
            field("warnings"),
            field("validation"),
            field("versions"),
        ]);
        writeln!(out, "{}", labelled(result)).map_err(CliError::Stdout)
    } else {
        writeln!(out, "{}", record.title).map_err(CliError::Stdout)
    }
}

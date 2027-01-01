//! `reshiki --cli render`: import, then render a preview through the ops
//! tools.
use super::{
    args::{Preview, Render},
    convert::{emit, refuse_binary},
    host::{CliError, Session},
};
use serde_json::{Value, json};
use std::io::Write;

/// Renders as `render` says. `terminal` tells whether stdout is one.
///
/// png is the render tool's image; svg text is outlined unless live text
/// is requested. Either goes to `out` or to the -o file.
pub(crate) async fn run(
    render: Render,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: bool,
) -> Result<(), CliError> {
    let Render {
        editable,
        input,
        preview,
    } = render;
    refuse_binary(&preview.format, &preview.output, terminal)?;
    let mut session = Session::new().with_editable_pictures(editable);
    let document = session.import(input, err).await?;
    write(&mut session, document, preview, out, err).await
}

/// Renders a session document and writes the image to its destination.
pub(crate) async fn write(
    session: &mut Session,
    document: Value,
    preview: Preview,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let Preview {
        format,
        svg_text,
        output,
        width,
        height,
        force,
    } = preview;
    let arguments = json!({
        "document": document,
        "format": format,
        "svg_text": svg_text,
        "max_width": width,
        "max_height": height,
        "ids": null,
    });
    let result = session.call("render", arguments, err).await?;
    let bytes = if format == "png" {
        result.images.into_iter().next().map(|image| image.bytes)
    } else {
        result.files.into_iter().next().map(|file| file.bytes)
    };
    let Some(bytes) = bytes else {
        return Err(CliError::Failed(
            "internal error: render returned no image".into(),
        ));
    };
    emit(&bytes, &output, force, out)
}

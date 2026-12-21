//! Render the review pairs at a fixed 14.4 pt median bond length, 300 dpi.
//! Run as a reshiki-io example from the repository root.
use anyhow::Result;
use reshiki_io::{
    cleanup::{Layout, Options, Orientation},
    engine::{LocalEngine, Request, native_cleanup},
    export::{Background, clipboard_figure_with_drawing},
};
use reshiki_model::document::Document;
use std::{fs, path::Path};

fn clean(doc: &Document, layout: Layout) -> Result<Document> {
    let mut req = Request::molecule("clean", doc.clone());
    let mut options = Options {
        layout,
        style_bond_length: true,
        ..Default::default()
    };
    options.set_orientation(Orientation::Free);
    req.cleanup = Some(options);
    Ok(native_cleanup::prepare(&req)?.document)
}

#[tokio::main]
async fn main() -> Result<()> {
    let out = Path::new("artifacts/layout-pairs");
    fs::create_dir_all(out)?;
    let engine = LocalEngine::in_process();
    let input = std::env::args_os()
        .nth(1)
        .unwrap_or_else(|| "review/coordgen/cases.tsv".into());
    for line in fs::read_to_string(input)?.lines() {
        let Some((id, smiles)) = line.split_once('\t') else {
            anyhow::bail!("Expected ID and SMILES");
        };
        let response = engine
            .request(Request::import_smiles(smiles))
            .await
            .map_err(anyhow::Error::msg)?;
        let doc = response
            .document
            .ok_or_else(|| anyhow::anyhow!("Missing drawing for {id}"))?;
        let auto = clean(&doc, Layout::Automatic)?;
        for (key, layout) in [("native", Layout::Native), ("coordgen", Layout::CoordGen)] {
            let drawing = clean(&doc, layout)?;
            if auto == drawing {
                println!("{id}\t{layout:?}");
            }
            let bytes = clipboard_figure_with_drawing(
                &drawing,
                "png",
                Background::Color([255; 3]),
                300,
                None,
            )
            .map_err(anyhow::Error::msg)?
            .bytes;
            fs::write(out.join(format!("{id}-{key}.png")), bytes)?;
        }
    }
    Ok(())
}

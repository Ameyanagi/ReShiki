//! Stage chosen files for review without touching the editor or the saved library.
use crate::app::{
    files::{self, Picked},
    import::name,
};
use reshiki::{
    compatibility::file_format,
    document::Document,
    engine::LocalEngine,
    exchange, formats,
    task::spawn_blocking,
    template_library::{Library, MAX_BYTES, MAX_NAME_CHARS},
    templates::Anchor,
};
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Batch {
    pub library: Library,
    /// Indices in `library.templates` whose name or collection can be edited on import.
    pub drawings: Range<usize>,
    pub warnings: Vec<String>,
}

pub(super) async fn pick(engine: LocalEngine) -> Result<Option<Box<Batch>>, String> {
    let extensions = ["reshiki-templates", "rsk", "cdx", "cdxml"];
    let files = files::pick(
        "Import templates",
        Some(("Template collections and drawings", &extensions)),
        true,
        |path| match file_format(path) {
            Some("cdx" | "cdxml") => exchange::LIMIT as u64,
            Some("reshiki") => u64::MAX,
            _ => MAX_BYTES as u64,
        },
    )
    .await?;
    if files.is_empty() {
        return Ok(None);
    }
    load(&engine, files).await.map(Box::new).map(Some)
}

async fn load(engine: &LocalEngine, files: Vec<Picked>) -> Result<Batch, String> {
    let mut library = Library::default();
    let mut drawings = Vec::new();
    let mut warnings = Vec::new();
    for Picked { path, contents, .. } in files {
        let filename = name(&path);
        let failed = |reason: String| format!("Could not import {filename}: {reason}");
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("reshiki-templates"))
        {
            let incoming = spawn_blocking(move || Library::from_bytes(&contents))
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(failed)?;
            library.merge(incoming).map_err(failed)?;
            continue;
        }
        let document = match file_format(&path) {
            Some("reshiki") => spawn_blocking(move || Document::from_native_file(&contents))
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(failed)?,
            Some(format @ ("cdx" | "cdxml")) => {
                if contents.len() > exchange::LIMIT {
                    return Err(failed("File exceeds 16 MB".into()));
                }
                let (drawing, notices) = formats::read_with_warnings(contents, format, engine)
                    .await
                    .map_err(failed)?;
                warnings.extend(
                    notices
                        .into_iter()
                        .map(|notice| format!("{filename}: {notice}")),
                );
                drawing
            }
            _ => {
                return Err(failed(
                    "Choose a .reshiki-templates, .rsk, .cdx or .cdxml file".into(),
                ));
            }
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let title: String = stem.trim().chars().take(MAX_NAME_CHARS).collect();
        // Validate each drawing independently so a large batch doesn't clone all
        // preceding drawings on every add. The final merge deduplicates after edits.
        let mut entry = Library::default();
        entry
            .add(&title, "My templates", document, Anchor::Auto)
            .map_err(failed)?;
        drawings.extend(entry.templates);
    }
    let first = library.templates.len();
    library.templates.extend(drawings);
    library.validate()?;
    Ok(Batch {
        drawings: first..library.templates.len(),
        library,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(path: &str, bytes: &[u8]) -> Picked {
        Picked {
            path: path.into(),
            contents: bytes.to_vec(),
            #[cfg(target_arch = "wasm32")]
            handle: None,
        }
    }

    const NATIVE: &[u8] = include_bytes!("../../../tests/fixtures/esterification-scheme.rsk");
    const CHAIN: &[u8] = include_bytes!(
        "../../../tests/fixtures/chemdraw-import-corpus/supported/001-molecule-chain.cdx"
    );

    #[tokio::test]
    async fn mixed_import_keeps_collection_details_and_stages_drawings_last() -> Result<(), String>
    {
        let mut fragment = Document::default();
        let oxygen = fragment.add_atom("O", Default::default());
        let mut collection = Library::default();
        collection.add("Oxygen", "Atoms", fragment, Anchor::Atom(oxygen))?;
        collection
            .favorites
            .push(collection.templates[0].id.clone());
        let pages = include_bytes!(
            "../../../tests/fixtures/chemdraw-import-corpus/supported/106-freshmix-seeded-mixed-002.cdxml"
        );
        let batch = load(
            &LocalEngine::in_process(),
            vec![
                picked("Reaction.RSK", NATIVE),
                picked("Atoms.reshiki-templates", &collection.to_bytes()?),
                picked("Alcohol.CDX", CHAIN),
                picked("My sheet.cdxml", pages),
            ],
        )
        .await?;
        assert_eq!(batch.drawings, 1..4);
        assert_eq!(batch.library.templates[0], collection.templates[0]);
        assert_eq!(batch.library.favorites, collection.favorites);
        let drawings = &batch.library.templates[batch.drawings];
        assert_eq!(
            drawings.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["Reaction", "Alcohol", "My sheet"]
        );
        assert!(
            drawings
                .iter()
                .all(|t| t.group == "My templates" && t.anchor == Anchor::Auto)
        );
        assert_eq!(
            drawings[0].document.atoms,
            Document::from_native_file(NATIVE)?.atoms
        );
        assert_eq!(drawings[1].document.atoms.len(), 6);
        assert!(
            batch.warnings.iter().any(
                |notice| notice.contains("My sheet.cdxml") && notice.contains("ChemDraw pages")
            )
        );
        Ok(())
    }

    #[tokio::test]
    async fn reimport_after_reload_merges_unchanged_drawings_once() -> Result<(), String> {
        let engine = LocalEngine::in_process();
        let inputs = vec![picked("Reaction.rsk", NATIVE), picked("Chain.cdx", CHAIN)];
        let mut library = Library::default();
        assert_eq!(
            library.merge(load(&engine, inputs.clone()).await?.library)?,
            2
        );
        let mut reopened = Library::from_bytes(&library.to_bytes()?)?;
        assert_eq!(reopened.merge(load(&engine, inputs).await?.library)?, 0);
        assert_eq!(reopened, library);
        Ok(())
    }

    #[tokio::test]
    async fn a_bad_file_rejects_the_whole_batch_and_names_the_input() {
        let engine = LocalEngine::in_process();
        let bad_cdx = include_bytes!("../../../tests/fixtures/agent-api/malformed/truncated.cdx");
        for bad in [
            picked("broken.cdx", bad_cdx),
            picked("bad.rsk", b"{}"),
            picked("corrupt.reshiki-templates", b"{}"),
            picked("wrong.mol", NATIVE),
        ] {
            let file = name(&bad.path);
            let error = load(&engine, vec![picked("Reaction.rsk", NATIVE), bad])
                .await
                .unwrap_err();
            assert!(error.contains(&file), "{error}");
        }
    }
}

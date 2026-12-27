//! Snapshot-based printing. Native UI runs away from the editor event loop;
//! document data remains owned by the editor.
use crate::{
    document::{Document, Point},
    style::DEFAULT as STYLE,
};
use serde::Deserialize;
#[cfg(not(any(windows, target_arch = "wasm32")))]
use serde::Serialize;
use std::{collections::HashSet, sync::Arc};
#[cfg(not(any(windows, target_arch = "wasm32")))]
use std::{io::Write, path::PathBuf, process::Stdio};
#[cfg(not(any(windows, target_arch = "wasm32")))]
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Document,
    Selection,
}
#[derive(Debug, Clone)]
pub struct Prepared {
    pub pdf: Arc<Vec<u8>>,
    pub title: String,
    #[cfg(windows)]
    pub native: Arc<Vec<u8>>,
}
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Outcome {
    pub completed: bool,
}
#[cfg(not(any(windows, target_arch = "wasm32")))]
#[derive(Serialize)]
struct Request<'a> {
    path: &'a std::path::Path,
    title: &'a str,
}

pub fn available() -> bool {
    cfg!(any(target_os = "macos", windows, target_arch = "wasm32"))
}

/// A non-mutating snapshot; an unpaged drawing uses a centered A4 sheet.
/// Selection printing uses one sheet with the document's paper and margins.
pub fn snapshot(doc: &Document, ids: &[u64], scope: Scope) -> Result<Document, String> {
    snapshot_from(std::borrow::Cow::Borrowed(doc), ids, scope)
}

/// Use the editor's owned copy directly when preparing a whole document in a worker.
pub fn snapshot_from(
    source: std::borrow::Cow<'_, Document>,
    ids: &[u64],
    scope: Scope,
) -> Result<Document, String> {
    let doc = source.as_ref();
    doc.validate()?;
    let selection = scope == Scope::Selection;
    if selection {
        let available: HashSet<_> = doc.object_ids().collect();
        if ids.is_empty() || ids.iter().any(|id| !available.contains(id)) {
            return Err("Select drawing objects to print.".into());
        }
    }
    let mut result = if selection {
        let mut part = crate::editing::selection(doc, ids);
        // Removing unselected molecules invalidates computed labels for editing.
        // A print snapshot must retain the visible hydrogens and stereo labels.
        crate::atom_labels::copy_computed(&mut part, doc);
        // Only selected indicators need the original drawing's collision layout.
        if crate::atom_labels::has_indicator_candidates(&part) {
            for indicator in crate::atom_labels::indicators(doc) {
                if let Some(anchor) = indicator.owner.anchor(&part) {
                    indicator.owner.set_offset(
                        &mut part,
                        Some(Point::new(
                            indicator.center.x - anchor.x,
                            indicator.center.y - anchor.y,
                        )),
                    );
                }
            }
        }
        part
    } else {
        source.into_owned()
    };
    if result.object_ids().next().is_none() {
        return Err("There is nothing to print.".into());
    }
    if selection || result.page_layout.is_none() {
        let mut layout = result.page_layout.clone().unwrap_or_default();
        layout.columns = 1;
        layout.rows = 1;
        let (lo, hi) = crate::scene::selection_bounds(&result, &result.all_ids())
            .ok_or("There is nothing to print.")?;
        layout.origin = Point::new(
            (lo.x + hi.x
                - STYLE.world(layout.width_pt + layout.margins.left - layout.margins.right))
                / 2.,
            (lo.y + hi.y
                - STYLE.world(layout.height_pt + layout.margins.top - layout.margins.bottom))
                / 2.,
        );
        if layout.overflow(&result) > 0 {
            return Err(if selection {
                "The selection exceeds one sheet. Choose a larger paper size, or print the document pages."
            } else {
                "The drawing exceeds one A4 sheet. Use Page setup to choose a larger paper size or a page grid."
            }.into());
        }
        result.page_layout = Some(layout);
    }
    result.require_version(crate::document::EDITOR_BASELINE);
    result.validate()?;
    Ok(result)
}
pub fn prepare(doc: Document, title: String) -> Result<Prepared, String> {
    let pdf = crate::export::pages_pdf(&doc, crate::export::Background::Canvas)?;
    Ok(Prepared {
        #[cfg(windows)]
        native: Arc::new(crate::native_windows::print_snapshot(&doc)?),
        pdf: checked(pdf)?,
        title: sanitized(title),
    })
}
/// [`prepare`] for the browser editor: the page PDF renders in the export worker.
#[cfg(target_arch = "wasm32")]
pub async fn prepare_browser(
    engine: &crate::engine::LocalEngine,
    doc: Document,
    title: String,
) -> Result<Prepared, String> {
    let pdf = crate::browser_render::publication(
        engine,
        doc,
        "pdf",
        true,
        false,
        crate::export::Background::Canvas,
        STYLE.png_dpi,
        crate::export::FILE_PIXELS,
    )
    .await?
    .bytes;
    Ok(Prepared {
        pdf: checked(pdf)?,
        title: sanitized(title),
    })
}
fn checked(pdf: Vec<u8>) -> Result<Arc<Vec<u8>>, String> {
    if pdf.len() > 128 * 1024 * 1024 {
        return Err("The print snapshot exceeds 128 MB. Print a smaller selection.".into());
    }
    Ok(Arc::new(pdf))
}
fn sanitized(title: String) -> String {
    title
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}
#[cfg(not(any(windows, target_arch = "wasm32")))]
fn helper() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Could not locate the application: {e}"))
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
async fn drain_errors(mut input: impl tokio::io::AsyncRead + Unpin) -> Result<Vec<u8>, String> {
    let result = crate::native_process::capture(&mut input, 8192).await?;
    tokio::io::copy(&mut input, &mut tokio::io::sink())
        .await
        .map_err(|e| e.to_string())?;
    Ok(result)
}
#[cfg(target_arch = "wasm32")]
mod browser;
/// Hands the PDF to the browser's print dialog. `completed` means the handoff;
/// browsers do not report whether the person printed or cancelled.
#[cfg(target_arch = "wasm32")]
pub use browser::{close_dialog, show_dialog};

/// The editor's Windows dialog consumes only the vector snapshot. Keep the
/// PDF in the cross-platform `prepare` API for callers that use both formats.
#[cfg(windows)]
pub mod windows {
    use super::{Arc, Document, Outcome, sanitized};

    #[derive(Debug, Clone)]
    pub struct Prepared {
        pub native: Arc<Vec<u8>>,
        pub title: String,
    }

    pub fn prepare(doc: Document, title: String) -> Result<Prepared, String> {
        Ok(Prepared {
            native: Arc::new(crate::native_windows::print_snapshot(&doc)?),
            title: sanitized(title),
        })
    }

    pub async fn show_dialog(job: Prepared) -> Result<Outcome, String> {
        let completed =
            tokio::task::spawn_blocking(move || reshiki_windows::print(&job.native, &job.title))
                .await
                .map_err(|e| e.to_string())??;
        Ok(Outcome { completed })
    }
}

#[cfg(windows)]
pub async fn show_dialog(job: Prepared) -> Result<Outcome, String> {
    windows::show_dialog(windows::Prepared {
        native: job.native,
        title: job.title,
    })
    .await
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
pub async fn show_dialog(job: Prepared) -> Result<Outcome, String> {
    if !available() {
        return Err("Native printing is available on Windows and macOS. Export a page PDF to print on this system.".into());
    }
    let helper = helper()?;
    let mut file = tempfile::Builder::new()
        .prefix("reshiki-print-")
        .suffix(".pdf")
        .tempfile()
        .map_err(|e| e.to_string())?;
    file.write_all(&job.pdf).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    let request = serde_json::to_vec(&Request {
        path: file.path(),
        title: &job.title,
    })
    .map_err(|e| e.to_string())?;
    let mut command = Command::new(helper);
    command.arg(crate::workers::PRINT_WORKER);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Could not open the print dialog: {e}"))?;
    let input = child.stdin.take().ok_or("Print input is unavailable")?;
    let output = child.stdout.take().ok_or("Print output is unavailable")?;
    let errors = child
        .stderr
        .take()
        .ok_or("Print error output is unavailable")?;
    let write = crate::native_process::write(input, &request);
    let read = async {
        let bytes = crate::native_process::capture(output, 65537).await?;
        if bytes.len() > 65536 {
            return Err("Invalid print response".to_string());
        }
        Ok(bytes)
    };
    let wait = async { child.wait().await.map_err(|e| e.to_string()) };
    let (_, bytes, errors, status) = tokio::try_join!(write, read, drain_errors(errors), wait)?;
    if !status.success() {
        let message = String::from_utf8_lossy(&errors).trim().to_owned();
        return Err(if message.is_empty() {
            "The print dialog could not complete.".into()
        } else {
            message.chars().take(500).collect()
        });
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid print response".into())
}

#[cfg(all(test, not(windows)))]
mod transport_tests;

#[cfg(test)]
mod passive_tests {
    use super::*;
    use crate::pages::Layout;

    #[test]
    fn selected_print_snapshot_preserves_linked_geometry() {
        let mut source: Document = serde_json::from_slice(include_bytes!(
            "../tests/fixtures/passive-drawing-geometry/unsettled-native.rsk"
        ))
        .unwrap();
        source.page_layout = Some(Layout {
            width_pt: 1800.,
            height_pt: 1200.,
            ..Layout::default()
        });
        let printed = snapshot(&source, &[1, 2, 10, 11, 12, 30], Scope::Selection).unwrap();
        assert_eq!(printed.arrows, source.arrows);
        assert_eq!(printed.annotations, source.annotations);
        assert_eq!(printed.graphics, source.graphics);
        assert_eq!(printed.atoms[0].label_h, source.atoms[0].label_h);
        assert_eq!(printed.arrow_labels, source.arrow_labels);
        assert_eq!(printed.property_captions, source.property_captions);
    }
}

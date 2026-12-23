//! Editor chemistry work runs outside the page. The headless API and worker
//! itself use the in-process engine, so they never start nested workers.
use super::{LocalEngine, Request, Response};
use crate::{document::Document, editing::AnalysisFragment};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Only the fields used by these operations cross this boundary. In particular
/// a prepared molecule cannot be reconstructed by serializing its drawing.
#[derive(Serialize, Deserialize)]
enum Job<'a> {
    Import {
        format: Cow<'a, str>,
        text: Cow<'a, str>,
        options: Option<crate::chemistry::document::DrawingOptions>,
    },
    Drawing {
        operation: Cow<'a, str>,
        document: Cow<'a, Document>,
        selected: Option<Cow<'a, [u64]>>,
        cleanup: Option<crate::cleanup::Options>,
        format: Option<Cow<'a, str>>,
        text: Option<Cow<'a, str>>,
    },
    Properties {
        document: Cow<'a, Document>,
        uncapped_h: Cow<'a, [(usize, u32)]>,
    },
}

impl<'a> Job<'a> {
    fn request(request: &'a Request) -> Option<Self> {
        match request.operation.as_str() {
            "import" if request.prepared.is_none() => Some(Self::Import {
                format: Cow::Borrowed(request.format.as_deref().unwrap_or("smiles")),
                text: Cow::Borrowed(request.text.as_deref()?),
                options: request.drawing_options,
            }),
            op if request.is_drawing_operation() => Some(Self::Drawing {
                operation: Cow::Borrowed(op),
                document: Cow::Borrowed(request.document.as_ref()?),
                selected: request.selected_ids.as_deref().map(Cow::Borrowed),
                cleanup: request.cleanup,
                format: request.format.as_deref().map(Cow::Borrowed),
                text: request.text.as_deref().map(Cow::Borrowed),
            }),
            _ => None,
        }
    }

    fn properties(fragment: &'a AnalysisFragment) -> Self {
        Self::Properties {
            document: Cow::Borrowed(&fragment.document),
            uncapped_h: Cow::Borrowed(&fragment.uncapped_h),
        }
    }
}

#[cfg(target_arch = "wasm32")]
async fn dispatch<T: serde::de::DeserializeOwned>(
    job: Job<'_>,
    cancel: Option<&reshiki_browser_worker::Cancel>,
) -> Option<Result<T, String>> {
    use reshiki_browser_worker::{self as worker, Failure};
    if !worker::available() {
        return None;
    }
    let bytes = match serde_json::to_vec(&job) {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(error.to_string())),
    };
    let timeout = reshiki_process_heap::policy::Capabilities::detect()
        .resolve()
        .analysis_timeout();
    let cancel = cancel.cloned().unwrap_or_default();
    Some(
        match worker::exchange_send_with_cancel("chemistry", &bytes, cancel, timeout).await {
            Ok(reply) => serde_json::from_slice(&reply)
                .unwrap_or_else(|e| Err(format!("Invalid chemistry reply: {e}"))),
            Err(Failure::Unavailable(_)) => return None,
            Err(Failure::Failed(reason)) => Err(reason),
            Err(Failure::Cancelled) => Err("Chemistry calculation cancelled".into()),
        },
    )
}

#[cfg(target_arch = "wasm32")]
pub(super) async fn execute(
    request: &Request,
    cancel: Option<&reshiki_browser_worker::Cancel>,
) -> Option<Result<Response, String>> {
    dispatch(Job::request(request)?, cancel).await
}

#[cfg(target_arch = "wasm32")]
pub(super) async fn properties(
    fragment: &AnalysisFragment,
) -> Option<Result<super::PropertyAnalysis, String>> {
    dispatch(Job::properties(fragment), None).await
}

/// Return chemistry errors in-band, so a refused drawing leaves the worker
/// available. Traps and malformed envelopes still discard that worker.
pub async fn respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let engine = LocalEngine::in_process();
    let job: Job<'_> =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid chemistry request: {e}"))?;
    let request = match job {
        Job::Import {
            format,
            text,
            options,
        } => {
            let mut request = Request::import(&format, &text);
            request.drawing_options = options;
            request
        }
        Job::Drawing {
            operation,
            document,
            selected,
            cleanup,
            format,
            text,
        } => {
            let mut request = Request::molecule(&operation, document.into_owned());
            request.selected_ids = selected.map(Cow::into_owned);
            request.cleanup = cleanup;
            request.format = format.map(Cow::into_owned);
            request.text = text.map(Cow::into_owned);
            request
        }
        Job::Properties {
            document,
            uncapped_h,
        } => {
            let fragment = AnalysisFragment {
                document: document.into_owned(),
                uncapped_h: uncapped_h.into_owned(),
            };
            return serde_json::to_vec(&engine.analyze_properties(fragment).await)
                .map_err(|e| e.to_string());
        }
    };
    serde_json::to_vec(&engine.request(request).await).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(request: &Request) -> Result<Response, String> {
        let bytes = serde_json::to_vec(&Job::request(request).unwrap()).unwrap();
        serde_json::from_slice(&respond(&bytes).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn importing_cleaning_and_analysis_use_the_same_chemistry_as_desktop() {
        let input = Request::import_smiles("CCO");
        let imported = run(&input).await.unwrap();
        let doc = imported.document.unwrap();
        assert_eq!(doc.atoms.len(), 3);
        for operation in ["analyze", "clean"] {
            let mut request = Request::molecule(operation, doc.clone());
            if operation == "clean" {
                request.cleanup = Some(crate::cleanup::Options {
                    keep_orientation: false,
                    ..Default::default()
                });
            }
            let expected = LocalEngine::in_process()
                .request(request.clone())
                .await
                .unwrap();
            assert_eq!(
                serde_json::to_value(run(&request).await.unwrap()).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
        }
        assert!(Job::request(&Request::molecule("export", doc)).is_none());
        assert!(run(&Request::import_smiles("C1")).await.is_err());
        assert!(respond(b"{}").await.is_err());
    }

    #[tokio::test]
    async fn drawn_properties_keep_the_original_hydrogen_counts_and_diagnostic() {
        let mut doc = Document::default();
        let carbon = doc.add_atom("C", Default::default());
        for i in 1..=5 {
            let f = doc.add_atom("F", crate::document::Point::new(i as f32 * 24., 0.));
            doc.add_bond(carbon, f, 1, "plain");
        }
        let fragment = AnalysisFragment {
            document: doc,
            uncapped_h: vec![(0, 0)],
        };
        let bytes = serde_json::to_vec(&Job::properties(&fragment)).unwrap();
        let received: Result<crate::engine::PropertyAnalysis, String> =
            serde_json::from_slice(&respond(&bytes).await.unwrap()).unwrap();
        let crate::engine::PropertyAnalysis::Drawn(props) = received.unwrap() else {
            panic!("Expected drawn-only composition")
        };
        assert_eq!(props.formula, "CF5");
        assert!(!props.reason.is_empty());
    }
}

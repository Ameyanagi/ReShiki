//! The browser and Lite builds cannot install full desktop releases.
use super::Release;
use std::{path::PathBuf, sync::Arc};

#[derive(Debug)]
pub struct Prepared;
#[derive(Debug, Clone)]
pub struct Progress(pub String);

const UNAVAILABLE: &str = if cfg!(target_arch = "wasm32") {
    "The browser editor updates with the page that hosts it."
} else {
    "ReShiki Lite does not install full desktop releases."
};

pub async fn prepare(
    _release: Release,
    _progress: tokio::sync::mpsc::Sender<Progress>,
) -> Result<Arc<Prepared>, String> {
    Err(UNAVAILABLE.into())
}

pub async fn handoff(_prepared: Arc<Prepared>, _drawings: Vec<PathBuf>) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

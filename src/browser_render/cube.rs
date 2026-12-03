//! Transports cube meshes between the browser editor and its Web Worker.

use crate::models3d::surface::{mesh::Mesh, volume::Build};
use std::sync::Arc;

const JOB: &str = "cube";
const MAX_REQUEST: usize = 128 * 1024 * 1024;

pub async fn meshes(build: Build, atoms: usize) -> Result<Arc<[Mesh; 2]>, String> {
    use crate::browser_worker::{self, Failure};
    let request = serde_json::to_vec(&(build, atoms)).map_err(|e| e.to_string())?;
    let reply = browser_worker::exchange(
        JOB,
        &request,
        &Default::default(),
        web_time::Duration::from_secs(60),
    )
    .await
    .map_err(|error| match error {
        Failure::Unavailable(detail) | Failure::Failed(detail) => detail,
        Failure::Cancelled => "Cube meshing canceled".into(),
    })?;
    serde_json::from_slice(&reply).map_err(|e| format!("Could not read the cube mesh: {e}"))
}

pub fn respond(request: &[u8]) -> Result<Vec<u8>, String> {
    if request.len() > MAX_REQUEST {
        return Err("Cube meshing request exceeds 128 MB".into());
    }
    let (build, atoms): (Build, usize) =
        serde_json::from_slice(request).map_err(|e| e.to_string())?;
    let meshes = build.meshes(atoms)?;
    serde_json::to_vec(&meshes).map_err(|e| e.to_string())
}

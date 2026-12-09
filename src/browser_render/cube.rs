//! Transports cube meshes between the browser editor and its Web Worker.

use crate::{
    browser_worker,
    models3d::surface::{
        mesh::Mesh,
        volume::{Build, ComputedEsp, Field},
    },
    qcdata::{Frame, Orbitals},
};
use std::sync::{Arc, atomic::AtomicBool};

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

pub async fn esp_fields(
    frame: &Frame,
    orbitals: &Orbitals,
    recipe: &ComputedEsp,
    cancel: &browser_worker::Cancel,
) -> Result<[Arc<Field>; 2], String> {
    use browser_worker::Failure;
    let request = serde_json::to_vec(&(frame, orbitals, recipe)).map_err(|e| e.to_string())?;
    let reply =
        browser_worker::exchange("esp", &request, cancel, web_time::Duration::from_secs(180))
            .await
            .map_err(|error| match error {
                Failure::Unavailable(detail) | Failure::Failed(detail) => detail,
                Failure::Cancelled => "ESP rebuild canceled".into(),
            })?;
    serde_json::from_slice(&reply).map_err(|e| format!("Could not read the ESP fields: {e}"))
}

pub fn respond_esp(request: &[u8]) -> Result<Vec<u8>, String> {
    if request.len() > MAX_REQUEST {
        return Err("ESP rebuild request exceeds 128 MB".into());
    }
    let (frame, orbitals, recipe): (Frame, Orbitals, ComputedEsp) =
        serde_json::from_slice(request).map_err(|e| e.to_string())?;
    let (fields, _) = recipe
        .sample(&frame, &orbitals, &AtomicBool::default(), &|_| {})?
        .ok_or("The saved ESP grid is too large")?;
    serde_json::to_vec(&fields).map_err(|e| e.to_string())
}

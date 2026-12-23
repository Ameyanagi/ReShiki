//! Geometry requests share one protocol between the native process and browser worker.
use super::{client, wire};
use std::io::{self, Read, Write};
fn operation() -> Result<reshiki_geometry::Response, String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(wire::MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let request: wire::Request = wire::decode(&bytes, wire::MAX_REQUEST_BYTES)?;
    io::stderr().flush().map_err(|e| e.to_string())?;
    solve_bounded(request)
}

fn solve_bounded(request: wire::Request) -> Result<reshiki_geometry::Response, String> {
    if request.heap_bytes == 0 || request.heap_bytes > client::MAX_HEAP_BYTES {
        return Err("Invalid geometry heap budget".into());
    }
    reshiki_process_heap::begin(request.heap_bytes);
    solve(request)
}
fn solve(request: wire::Request) -> Result<reshiki_geometry::Response, String> {
    let capacity = resolved_capacity(request.heap_bytes, request.capacity)?;
    request.operation.validate_capacity(capacity)?;
    let response =
        reshiki_geometry::solve_with_heap_budget(&request.operation, request.heap_bytes)?;
    if response.coordinates.len() > capacity.coordinates {
        return Err("Geometry result exceeds its machine-budget coordinate capacity".into());
    }
    Ok(response)
}
fn resolved_capacity(
    heap_bytes: usize,
    requested: Option<reshiki_geometry::Capacity>,
) -> Result<reshiki_geometry::Capacity, String> {
    let memory_capacity = reshiki_geometry::Capacity::for_heap(heap_bytes);
    let capacity = requested.unwrap_or_else(|| {
        let legacy = reshiki_geometry::Capacity::default();
        reshiki_geometry::Capacity {
            atoms: legacy.atoms.min(memory_capacity.atoms),
            bonds: legacy.bonds.min(memory_capacity.bonds),
            coordinates: legacy.coordinates.min(memory_capacity.coordinates),
        }
    });
    capacity.validate()?;
    if capacity.atoms > memory_capacity.atoms
        || capacity.bonds > memory_capacity.bonds
        || capacity.coordinates > memory_capacity.coordinates
    {
        return Err("Geometry capacity exceeds its heap-budget envelope".into());
    }
    Ok(capacity)
}

/// Answer one framed request in-process for browsers and framing tests.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) fn respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    reply(wire::decode(bytes, wire::MAX_REQUEST_BYTES).and_then(solve))
}

/// Run only in the separate worker. Never arm the page's allocator.
#[cfg(all(target_arch = "wasm32", feature = "browser"))]
pub fn browser_respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let response = reply(wire::decode(bytes, wire::MAX_REQUEST_BYTES).and_then(solve_bounded));
    reshiki_process_heap::begin(0);
    response
}

#[cfg(any(target_arch = "wasm32", test))]
fn reply(result: Result<reshiki_geometry::Response, String>) -> Result<Vec<u8>, String> {
    wire::encode(
        &wire::Response {
            version: reshiki_geometry::RDKIT_VERSION.into(),
            result,
        },
        wire::MAX_RESPONSE_BYTES,
    )
}

/// Enter before initializing the GUI or async runtime. The executable must
/// install the same bounded Rust allocator as the existing InChI worker.
pub fn run() {
    let result = std::thread::Builder::new()
        .name("geometry-operation".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(operation)
        .map_err(|e| format!("Could not start geometry operation: {e}"))
        .and_then(|thread| {
            thread
                .join()
                .map_err(|_| "Geometry operation panicked".to_owned())?
        });
    let response = wire::Response {
        version: reshiki_geometry::RDKIT_VERSION.into(),
        result,
    };
    match wire::encode(&response, wire::MAX_RESPONSE_BYTES) {
        Ok(bytes) => {
            if io::stdout().write_all(&bytes).is_err() {
                std::process::exit(1);
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests;

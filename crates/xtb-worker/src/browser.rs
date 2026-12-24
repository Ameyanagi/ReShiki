//! The browser's xTB Web Worker answers the desktop worker's wire protocol.
//!
//! The editor's Web Worker module (`reshiki-web-worker`) calls [`respond`] with
//! one whole request frame — the JSON `Request` a client would otherwise send
//! to the worker process through a pipe — and gets the frames the desktop
//! worker would write back: the JSON `Response` and the chunk frames its
//! arrays follow as. One `Open` keeps its `Session` for the worker's lifetime,
//! as the desktop worker does, so geometry optimizations restart warm.
//!
//! The heap budget comes per request, as everywhere else: `Open` says it, and
//! a compute that would need more than it stops, instead of taking the page
//! down.

#[cfg(feature = "engine")]
use crate::engine::hello;
use crate::protocol::{self, Request, RequestOp};

/// The heap budget the browser worker begins for this job. GFN2-xTB for the
/// protocol's atom limit fits in 256 MiB with the engine's own buffers.
pub const HEAP_BYTES: usize = 256 * 1024 * 1024;

/// The serialized frames answering one serialized request, or the error to
/// report instead. The request is one JSON frame as [`protocol::read_frame`]
/// reads; the response is the JSON frame of the `Response` followed by one
/// chunk frame per array, exactly as the worker process writes them.
pub fn respond(request: &[u8]) -> Result<Vec<u8>, String> {
    if request.len() > protocol::MAX_FRAME_BYTES {
        return Err("xTB request exceeds its wire limit".into());
    }
    let request: Request = serde_json::from_slice(request).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    match request.op {
        RequestOp::Hello {} => {
            #[cfg(feature = "engine")]
            let hello = hello();
            #[cfg(all(not(feature = "engine"), feature = "mlip"))]
            let hello = crate::mlip_engine::hello_only_mlip();
            #[cfg(not(any(feature = "engine", feature = "mlip")))]
            let hello = crate::protocol::Hello {
                protocol: crate::protocol::VERSION,
                engine: None,
                methods: vec![],
                max_atoms: crate::protocol::MAX_ATOMS,
                max_hessian_atoms: crate::protocol::MAX_HESSIAN_ATOMS,
            };
            out.extend(frame_ok(request.id, &hello)?);
        }
        RequestOp::Open(_) => {
            // The prototype answers Hello/Close and reports the rest; the
            // session lifecycle needs the web worker's state, coming next.
            return Err("the browser xTB job is a prototype: Open is not wired yet".into());
        }
        RequestOp::Compute(_) => {
            return Err("the browser xTB job is a prototype; computes are not wired yet".into());
        }
        RequestOp::Close {} => {
            out.extend(frame_ok(request.id, &protocol::Closed {})?);
        }
    }
    Ok(out)
}

fn frame_ok<T: serde::Serialize>(id: u64, ok: &T) -> Result<Vec<u8>, String> {
    protocol::encode_frame(&protocol::Response {
        id,
        result: protocol::Outcome::Ok { ok },
    })
    .map_err(|e| e.to_string())
}

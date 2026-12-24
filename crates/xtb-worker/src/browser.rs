//! The browser's xTB Web Worker answers the desktop worker's wire protocol.
//!
//! The editor's Web Worker module (`reshiki-web-worker`) calls [`respond`] with
//! one whole request frame — the framed `Request` a client would otherwise send
//! to the worker process through a pipe — and gets the frames the desktop
//! worker would write back: the JSON `Response` and the chunk frames its
//! arrays follow as. This prototype answers only `Hello` and `Close`; `Open`
//! and `Compute` return errors, and persistent sessions (one `Open` held per
//! worker, warm restarts) are future work.
//!
//! The browser worker starts each request with the fixed [`HEAP_BYTES`]
//! budget. Caller-chosen budgets are future work.

#[cfg(feature = "engine")]
use crate::engine::hello;
use crate::protocol::{self, Request, RequestOp};
use std::io::Cursor;

/// The heap budget the browser worker begins for this job. GFN2-xTB for the
/// protocol's atom limit fits in 256 MiB with the engine's own buffers.
pub const HEAP_BYTES: usize = 256 * 1024 * 1024;

/// The serialized frames answering one serialized request, or the error to
/// report instead. The request must be exactly one JSON frame as
/// [`protocol::encode_frame`] writes it; the response is the JSON frame of the
/// `Response` followed by one chunk frame per array, exactly as the worker
/// process writes them.
pub fn respond(request: &[u8]) -> Result<Vec<u8>, String> {
    if request.len() > protocol::HEADER_LEN + protocol::MAX_FRAME_BYTES {
        return Err("xTB request exceeds its wire limit".into());
    }
    let mut reader = Cursor::new(request);
    let request: Request = match protocol::read_frame(&mut reader).map_err(|e| e.to_string())? {
        Some(request) => request,
        None => return Err("xTB request is empty".into()),
    };
    if protocol::read_frame::<Request>(&mut reader)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("expected exactly one xTB request frame".into());
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{FrameKind, Outcome, Response, decode_header, read_frame};

    fn frame(op: RequestOp) -> Vec<u8> {
        protocol::encode_frame(&Request { id: 7, op }).unwrap()
    }

    #[test]
    fn hello_answers_a_framed_request() {
        let out = respond(&frame(RequestOp::Hello {})).expect("framed Hello");
        let header: &[u8; protocol::HEADER_LEN] = out[..protocol::HEADER_LEN].try_into().unwrap();
        let (kind, size) = decode_header(header).unwrap();
        assert_eq!(kind, FrameKind::Json);
        assert_eq!(size, out.len() - protocol::HEADER_LEN);
        let mut reader = Cursor::new(&out[..]);
        let response: Response<protocol::Hello> = read_frame(&mut reader).unwrap().unwrap();
        assert_eq!(response.id, 7);
        match response.result {
            Outcome::Ok { ok } => assert_eq!(ok.protocol, protocol::VERSION),
            Outcome::Error { error } => panic!("unexpected error: {}", error.message),
        }
        assert!(
            read_frame::<protocol::Hello>(&mut reader)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn close_answers_a_framed_request() {
        let out = respond(&frame(RequestOp::Close {})).expect("framed Close");
        let response: Response<protocol::Closed> =
            read_frame(&mut Cursor::new(&out[..])).unwrap().unwrap();
        assert_eq!(response.id, 7);
        assert!(matches!(response.result, Outcome::Ok { .. }));
    }

    #[test]
    fn rejects_bad_request_framing() {
        let good = frame(RequestOp::Close {});
        let bare = serde_json::to_vec(&Request {
            id: 7,
            op: RequestOp::Close {},
        })
        .unwrap();
        assert!(respond(&bare).unwrap_err().contains("magic"));
        assert!(respond(&[]).unwrap_err().contains("empty"));
        let mut two = good.clone();
        two.extend(&good);
        assert!(respond(&two).unwrap_err().contains("exactly one"));
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert!(respond(&bad_magic).unwrap_err().contains("magic"));
        assert!(respond(&good[..good.len() - 1]).is_err());
    }
}

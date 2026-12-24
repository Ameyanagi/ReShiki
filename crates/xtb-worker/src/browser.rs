//! One Web Worker owns one desktop protocol session. A message carries a
//! complete request and its reply includes any following binary array frames.

use crate::{
    protocol,
    worker::{Worker, protocol_error},
};

pub const MAX_ATOMS: usize = 128;
pub const MAX_HESSIAN_ATOMS: usize = 40;
pub const HEAP_BYTES: usize = 256 * 1024 * 1024;

#[cfg(all(target_arch = "wasm32", feature = "engine"))]
pub use crate::engine::hello;

/// In-process access for the shared optimizer inside the calculation worker.
#[cfg(all(target_arch = "wasm32", feature = "engine"))]
pub struct Session(crate::engine::Session);

#[cfg(all(target_arch = "wasm32", feature = "engine"))]
impl Session {
    pub fn open(open: protocol::Open) -> Result<(Self, protocol::Opened), protocol::ResponseError> {
        if open.method == protocol::Method::Mlip {
            return Err(protocol::ResponseError::new(
                protocol::ErrorKind::Unavailable,
                "ML Potential is unavailable in the browser",
            ));
        }
        let heap = open.heap_budget()?;
        let (session, opened) = crate::engine::Session::open(open, heap)?;
        Ok((Self(session), opened))
    }

    pub fn compute(
        &mut self,
        request: &protocol::Compute,
    ) -> Result<protocol::Computed, protocol::ResponseError> {
        self.0.compute(request.clone())
    }
}

#[derive(Default)]
pub struct FramedWorker {
    worker: Worker,
    closed: bool,
}

impl FramedWorker {
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Protocol failures have the desktop error envelope and terminate the
    /// session. A call on an already retired worker is a transport error.
    pub fn exchange(&mut self, mut frame: &[u8]) -> Result<Vec<u8>, String> {
        if self.closed {
            return Err("The xTB worker has closed".into());
        }
        let mut reply = Vec::new();
        let message = match protocol::read_frame(&mut frame) {
            Ok(Some(request)) if frame.is_empty() => {
                let exit = self.worker.dispatch(request, &mut reply);
                self.closed = exit.is_some();
                if exit == Some(1) {
                    return Err("Could not encode the xTB worker response".into());
                }
                return Ok(reply);
            }
            Ok(_) => "Expected one xTB request frame".to_owned(),
            Err(error) => error.to_string(),
        };
        self.closed = true;
        protocol_error(&mut reply, 0, message).map_err(|e| e.to_string())?;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ErrorKind, HEADER_LEN, MAX_FRAME_BYTES, Outcome, Request, RequestOp, Response};

    fn hello(id: u64) -> Vec<u8> {
        protocol::encode_frame(&Request {
            id,
            op: RequestOp::Hello {},
        })
        .unwrap()
    }

    fn rejected(worker: &mut FramedWorker, bytes: &[u8]) {
        let reply = worker.exchange(bytes).unwrap();
        let response: Response<protocol::Closed> =
            protocol::read_frame(&mut &reply[..]).unwrap().unwrap();
        assert_eq!(response.id, 0);
        assert!(
            matches!(response.result, Outcome::Error {error} if error.kind == ErrorKind::Protocol)
        );
        assert!(worker.exchange(&hello(9)).is_err());
    }

    #[test]
    fn same_frames_as_the_stream_worker_and_ids_persist_across_messages() {
        let mut browser = FramedWorker::default();
        let mut desktop = Vec::new();
        let requests = [hello(1), hello(3)];
        assert_eq!(
            Worker::default().serve_io(&mut &requests.concat()[..], &mut desktop),
            0
        );
        let replies: Vec<_> = requests
            .iter()
            .flat_map(|msg| browser.exchange(msg).unwrap())
            .collect();
        assert_eq!(replies, desktop);
        rejected(&mut browser, &hello(3));
        rejected(&mut FramedWorker::default(), &hello(0));
    }

    #[test]
    fn body_limit_excludes_header_and_invalid_messages_close_the_worker() {
        let mut frame = hello(1);
        frame.resize(HEADER_LEN + MAX_FRAME_BYTES, b' ');
        frame[12..16].copy_from_slice(&(MAX_FRAME_BYTES as u32).to_le_bytes());
        let reply = FramedWorker::default().exchange(&frame).unwrap();
        let response: Response<protocol::Hello> =
            protocol::read_frame(&mut &reply[..]).unwrap().unwrap();
        assert!(matches!(response.result, Outcome::Ok { .. }));
        frame[12..16].copy_from_slice(&((MAX_FRAME_BYTES + 1) as u32).to_le_bytes());
        rejected(&mut FramedWorker::default(), &frame);
        for input in [
            vec![],
            hello(1)[..15].to_vec(),
            [hello(1), hello(2)].concat(),
        ] {
            rejected(&mut FramedWorker::default(), &input);
        }
    }

    #[test]
    #[cfg(feature = "engine")]
    fn close_is_terminal() {
        let mut worker = FramedWorker::default();
        let close = protocol::encode_frame(&Request {
            id: 1,
            op: RequestOp::Close {},
        })
        .unwrap();
        assert!(worker.exchange(&close).is_ok());
        assert!(worker.exchange(&hello(2)).is_err());
    }
}

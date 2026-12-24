//! Request dispatch and error responses for the xTB worker.

use crate::protocol::{
    self, Closed, ErrorKind, Outcome, Request, RequestOp, Response, ResponseError,
};
use serde::Serialize;
use std::io::{self, Read, Write};

const MAX_ERROR_MESSAGE_BYTES: usize = 1024;

/// Run the worker on stdin and stdout, returning the worker's exit code.
pub fn serve() -> i32 {
    let mut worker = Worker::default();
    #[cfg(all(unix, feature = "engine"))]
    {
        worker.lapack_error = clear_lapack_overrides();
    }
    worker.serve_io(&mut io::stdin().lock(), &mut io::stdout().lock())
}

#[cfg(all(unix, feature = "engine"))]
fn clear_lapack_overrides() -> Option<String> {
    use std::{env, os::unix::process::CommandExt, process::Command};

    if env::var_os("AXTB_LAPACK").is_none() && env::var_os("AXTB_LAPACK_BLAS").is_none() {
        return None;
    }
    // exec only returns on failure. Inherited pipes and resource limits carry
    // over to the new image of the worker.
    let error = match env::current_exe() {
        Ok(executable) => Command::new(executable)
            .args(env::args_os().skip(1))
            .env_remove("AXTB_LAPACK")
            .env_remove("AXTB_LAPACK_BLAS")
            .exec(),
        Err(error) => error,
    };
    Some(format!(
        "could not restart the xTB worker without AXTB_LAPACK and AXTB_LAPACK_BLAS: {error}"
    ))
}

#[cfg(any(feature = "engine", feature = "mlip"))]
enum ActiveSession {
    #[cfg(feature = "engine")]
    Xtb(Box<crate::engine::Session>),
    #[cfg(feature = "mlip")]
    Mlip(Box<crate::mlip_engine::MlipSession>),
}

#[derive(Default)]
pub(crate) struct Worker {
    last_id: u64,
    #[cfg(all(unix, feature = "engine"))]
    lapack_error: Option<String>,
    #[cfg(any(feature = "engine", feature = "mlip"))]
    opened: bool,
    /// Set once the first open was an ML Potential: later MLIP opens replace the
    /// molecule and reuse the loaded model.
    #[cfg(any(feature = "engine", feature = "mlip"))]
    mlip_reopen: bool,
    #[cfg(any(feature = "engine", feature = "mlip"))]
    session: Option<ActiveSession>,
}

impl Worker {
    pub(crate) fn serve_io(&mut self, reader: &mut impl Read, writer: &mut impl Write) -> i32 {
        loop {
            let request: Request = match protocol::read_frame(reader) {
                Ok(Some(request)) => request,
                Ok(None) => return 0,
                Err(error) => {
                    let _ = protocol_error(writer, 0, error.to_string());
                    return 2;
                }
            };
            if let Some(exit) = self.dispatch(request, writer) {
                return exit;
            }
        }
    }

    /// Both transports retain the sequence across requests. A status ends the session.
    pub(super) fn dispatch(&mut self, request: Request, writer: &mut impl Write) -> Option<i32> {
        if request.id <= self.last_id {
            let _ = protocol_error(writer, 0, "request ids must be positive and increasing");
            return Some(2);
        }
        self.last_id = request.id;
        match self.respond(request, writer) {
            Ok(true) => Some(0),
            Ok(false) => None,
            Err(_) => Some(1),
        }
    }

    #[cfg(any(feature = "engine", feature = "mlip"))]
    fn respond(
        &mut self,
        request: Request,
        writer: &mut impl Write,
    ) -> Result<bool, protocol::FrameError> {
        let id = request.id;
        match request.op {
            RequestOp::Hello {} => {
                #[cfg(feature = "engine")]
                let hello = crate::engine::hello();
                #[cfg(all(not(feature = "engine"), feature = "mlip"))]
                let hello = crate::mlip_engine::hello_only_mlip();
                respond(writer, id, Ok(hello))?;
            }
            RequestOp::Open(open) => {
                let result = (|| {
                    let is_mlip = open.method == protocol::Method::Mlip;
                    if std::mem::replace(&mut self.opened, true) {
                        if !(is_mlip && self.mlip_reopen) {
                            return Err(ResponseError::new(
                                ErrorKind::State,
                                "open is allowed once per worker",
                            ));
                        }
                    } else {
                        self.mlip_reopen = is_mlip;
                    }
                    let heap_bytes = open.heap_budget()?;
                    if is_mlip {
                        #[cfg(feature = "mlip")]
                        {
                            // Retire the previous molecule first; its model is reused
                            // when the new open asks for the same checkpoint and device.
                            let previous = match self.session.take() {
                                Some(ActiveSession::Mlip(session)) => Some(*session),
                                _ => None,
                            };
                            let (session, opened) =
                                crate::mlip_engine::MlipSession::open(open, heap_bytes, previous)?;
                            self.session = Some(ActiveSession::Mlip(Box::new(session)));
                            return Ok(opened);
                        }
                        #[cfg(not(feature = "mlip"))]
                        {
                            return Err(ResponseError::new(
                                ErrorKind::Unavailable,
                                "ML Potential support is not included in this build",
                            ));
                        }
                    }
                    #[cfg(feature = "engine")]
                    {
                        #[cfg(unix)]
                        if let Some(message) = &self.lapack_error {
                            return Err(ResponseError::new(ErrorKind::Unavailable, message));
                        }
                        let (session, opened) = crate::engine::Session::open(open, heap_bytes)?;
                        self.session = Some(ActiveSession::Xtb(Box::new(session)));
                        Ok(opened)
                    }
                    #[cfg(not(feature = "engine"))]
                    {
                        Err(ResponseError::new(
                            ErrorKind::Unavailable,
                            "xTB is not included in this build",
                        ))
                    }
                })();
                respond(writer, id, result)?;
            }
            RequestOp::Compute(compute) => {
                let result = (|| {
                    let session = self.session.as_mut().ok_or_else(|| {
                        ResponseError::new(ErrorKind::State, "compute requires an open session")
                    })?;
                    match session {
                        #[cfg(feature = "engine")]
                        ActiveSession::Xtb(s) => s.compute(compute),
                        #[cfg(feature = "mlip")]
                        ActiveSession::Mlip(s) => s.compute(compute),
                    }
                })();
                match result {
                    Ok(computed) => {
                        respond(writer, id, Ok(&computed))?;
                        for array in &computed.arrays {
                            protocol::write_array(writer, computed.array_values(array.name))?;
                        }
                        writer.flush()?;
                    }
                    Err(error) => respond::<Closed>(writer, id, Err(error))?,
                }
            }
            RequestOp::Close {} => {
                respond(writer, id, Ok(Closed {}))?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[cfg(not(any(feature = "engine", feature = "mlip")))]
    fn respond(
        &mut self,
        request: Request,
        writer: &mut impl Write,
    ) -> Result<bool, protocol::FrameError> {
        if let RequestOp::Hello {} = request.op {
            respond(
                writer,
                request.id,
                Ok(protocol::Hello {
                    protocol: protocol::VERSION,
                    engine: None,
                    methods: vec![],
                    max_atoms: protocol::MAX_ATOMS,
                    max_hessian_atoms: protocol::MAX_HESSIAN_ATOMS,
                }),
            )?;
        } else {
            respond::<Closed>(
                writer,
                request.id,
                Err(ResponseError::new(
                    ErrorKind::Unavailable,
                    "xTB is not included in this build",
                )),
            )?;
        }
        Ok(false)
    }
}

pub(super) fn protocol_error(
    writer: &mut impl Write,
    id: u64,
    message: impl Into<String>,
) -> Result<(), protocol::FrameError> {
    respond::<Closed>(
        writer,
        id,
        Err(ResponseError::new(ErrorKind::Protocol, message)),
    )
}

fn respond<T: Serialize>(
    writer: &mut impl Write,
    id: u64,
    result: Result<T, ResponseError>,
) -> Result<(), protocol::FrameError> {
    let frame = match result {
        Ok(ok) => protocol::encode_frame(&Response {
            id,
            result: Outcome::Ok { ok },
        }),
        Err(mut error) => {
            let kind = error.kind;
            error
                .message
                .truncate(error.message.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES));
            let encode = |error| {
                protocol::encode_frame(&Response::<Closed> {
                    id,
                    result: Outcome::Error { error },
                })
            };
            match encode(error) {
                Err(protocol::FrameError::Length) => encode(ResponseError::new(
                    kind,
                    "worker error message exceeds frame limit",
                )),
                result => result,
            }
        }
    }?;
    writer.write_all(&frame)?;
    writer.flush()?;
    Ok(())
}

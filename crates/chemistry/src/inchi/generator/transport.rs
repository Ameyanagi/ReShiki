use super::{Error, MAX_REQUEST_BYTES, Output, Status};
use crate::inchi::{
    groups,
    kernel::{self, Molecule},
    output, validation, wire,
};

pub(super) fn encode(input: &Molecule, heap_bytes: usize) -> Result<Vec<u8>, Error> {
    input
        .validate()
        .map_err(|_| Error::Input("Invalid molecular graph, annotations or coordinates"))?;
    let request = wire::RequestPayload {
        heap_bytes,
        operation: wire::OperationPayload::Generate(input),
    };
    wire::encode(&request, MAX_REQUEST_BYTES).map_err(|_| Error::Limit("request"))
}

pub(super) fn encode_import(
    inchi: &str,
    heap_bytes: usize,
    options: output::Options,
) -> Result<Vec<u8>, Error> {
    if inchi.len() > super::MAX_INCHI_BYTES {
        return Err(Error::Limit("InChI text"));
    }
    wire::encode(
        &wire::Request {
            heap_bytes,
            operation: wire::Operation::Read {
                inchi: inchi.into(),
                options,
            },
        },
        MAX_REQUEST_BYTES,
    )
    .map_err(|_| Error::Limit("request"))
}

fn reply(bytes: &[u8]) -> Result<wire::Reply, Error> {
    let response: wire::Response = wire::decode(bytes, super::MAX_RESPONSE_BYTES)
        .map_err(|_| Error::Protocol("Invalid response frame"))?;
    if response.version != kernel::VERSION {
        return Err(Error::Version(response.version));
    }
    response.result.map_err(Error::Rejected)
}
fn strings(values: &[&str]) -> Result<(), Error> {
    if values.iter().any(|v| v.len() > super::MAX_INCHI_BYTES) {
        return Err(Error::Limit("response string"));
    }
    Ok(())
}
pub(super) fn decode(bytes: &[u8], input: &Molecule) -> Result<Output, Error> {
    let wire::Reply::Generated(result) = reply(bytes)? else {
        return Err(Error::Protocol("Expected generation response"));
    };
    strings(&[
        &result.inchi,
        &result.message,
        &result.log,
        &result.auxiliary,
    ])?;
    if !result.inchi.is_empty() {
        match groups::for_state(&input.state).map_err(Error::Input)? {
            Some(group)
                if groups::layer(&result.inchi) != Ok(Some((group.kind, group.atoms.len()))) =>
            {
                return Err(Error::Protocol(
                    "Expected a matching relative or racemic InChI",
                ));
            }
            None if !result.inchi.starts_with("InChI=1S/") => {
                return Err(Error::Protocol("Expected a standard InChI"));
            }
            _ => {}
        }
    }
    let status = Status::from_code(
        i16::try_from(result.status).map_err(|_| Error::Protocol("Invalid status"))?,
    )?;
    if !status.is_success() && !result.inchi.is_empty() {
        return Err(Error::Protocol(
            "Helper returned an identifier with a failure status",
        ));
    }
    Ok(Output {
        status,
        inchi: result.inchi,
        message: result.message,
        log: result.log,
        auxiliary: result.auxiliary,
        diagnostics: result.diagnostics,
    })
}
pub(super) fn decode_import(bytes: &[u8], inchi: &str) -> Result<kernel::Imported, Error> {
    let wire::Reply::Imported(result) = reply(bytes)? else {
        return Err(Error::Protocol("Expected import response"));
    };
    Status::from_code(
        i16::try_from(result.status).map_err(|_| Error::Protocol("Invalid status"))?,
    )?;
    strings(&[&result.message, &result.log])?;
    if let Some(state) = &result.state {
        validation::molecule(state, None)
            .map_err(|_| Error::Protocol("Invalid imported molecule"))?;
        if result.unspecified_bonds.len() != state.graph.bonds.len() {
            return Err(Error::Protocol("Invalid imported bond identities"));
        }
        // Older protocol-3 development helpers report the same InChI version
        // but discard /s2 and /s3. Never publish that result as absolute.
        let expected = groups::input_layer(inchi).map_err(Error::Input)?;
        let actual = groups::for_state(state)
            .map_err(Error::Protocol)?
            .map(|group| (group.kind, group.atoms.len()));
        if actual != expected {
            return Err(Error::Protocol(
                "InChI helper returned a different stereo group. Rebuild the helper",
            ));
        }
    } else if !result.unspecified_bonds.is_empty() {
        return Err(Error::Protocol("Bond identities without a molecule"));
    }
    Ok(*result)
}

#[cfg(test)]
mod tests;

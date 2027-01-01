//! One bounded, cancellable InChI operation using the pure Rust Cargo dependency.
use super::{generator, kernel, wire};
use std::io::{self, Read, Write};

fn operation() -> Result<wire::Reply, String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(generator::MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    // Initialize standard I/O before any allocator failure may report to it.
    io::stderr().flush().map_err(|e| e.to_string())?;
    perform(&bytes, reshiki_process_heap::begin)
}
fn perform(bytes: &[u8], begin: impl FnOnce(usize)) -> Result<wire::Reply, String> {
    let request: wire::Request = wire::decode(bytes, generator::MAX_REQUEST_BYTES)?;
    request.validate_with_budget(begin)?;
    match request.operation {
        wire::Operation::Generate(molecule) => {
            kernel::generate(&molecule).map(wire::Reply::Generated)
        }
        wire::Operation::Read { inchi, options } => kernel::read(&inchi, options)
            .map(Box::new)
            .map(wire::Reply::Imported),
    }
}
fn reply(result: Result<wire::Reply, String>) -> Result<Vec<u8>, String> {
    let response = wire::Response {
        version: kernel::VERSION.into(),
        result,
    };
    wire::encode(&response, generator::MAX_RESPONSE_BYTES)
}

/// Inline embeddings own the allocator and cancellation policy.
pub(super) fn respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    respond_with_budget(bytes, |_| {})
}

/// Handle one job in an isolated worker with a BoundedHeap allocator.
/// This function must never arm the editor's own allocator.
#[cfg(all(target_arch = "wasm32", feature = "browser"))]
pub fn browser_respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    respond_with_budget(bytes, reshiki_process_heap::begin)
}

fn respond_with_budget(bytes: &[u8], begin: impl Fn(usize)) -> Result<Vec<u8>, String> {
    let response = reply(perform(bytes, &begin));
    // A warm worker may receive a different limit next time. Leave frame
    // parsing byte-bounded, as it is for the first job and the desktop helper.
    begin(0);
    response
}

/// Handle one framed request, then terminate the worker process.
/// The caller must install `reshiki_process_heap::BoundedHeap` as its allocator.
pub fn run() {
    // The kernel recursively processes large molecular graphs. Windows' main
    // thread stack is too small for the supported large-MOL corpus in debug
    // builds. Give both executable entry points the same explicit stack while
    // retaining the process-wide heap budget and parent-enforced deadline.
    let result = std::thread::Builder::new()
        .name("inchi-operation".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(operation)
        .map_err(|e| format!("Could not start InChI operation: {e}"))
        .and_then(|thread| {
            thread
                .join()
                .map_err(|_| "InChI operation panicked".to_owned())?
        });
    match reply(result) {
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
mod tests {
    use super::*;
    use crate::inchi::output;
    use std::cell::RefCell;

    #[test]
    fn browser_jobs_apply_each_frames_budget_and_keep_the_wire_protocol() {
        let budgets = RefCell::new(Vec::new());
        let set_budget = |bytes| budgets.borrow_mut().push(bytes);
        let run = |operation, heap_bytes| {
            let frame = wire::encode(
                &wire::Request {
                    heap_bytes,
                    operation,
                },
                generator::MAX_REQUEST_BYTES,
            )
            .unwrap();
            let reply = respond_with_budget(&frame, set_budget).unwrap();
            let response: wire::Response =
                wire::decode(&reply, generator::MAX_RESPONSE_BYTES).unwrap();
            assert_eq!(response.version, kernel::VERSION);
            response.result.unwrap()
        };
        let state = crate::smiles::prepare("CO").unwrap().state;
        let input = kernel::Molecule::prepare(&state, None).unwrap();
        let wire::Reply::Generated(result) = run(
            wire::Operation::Generate(Box::new(input)),
            generator::DEFAULT_HEAP_BYTES,
        ) else {
            panic!("Expected generated InChI")
        };
        assert_eq!(result.inchi, "InChI=1S/CH4O/c1-2/h2H,1H3");
        let wire::Reply::Imported(result) = run(
            wire::Operation::Read {
                inchi: result.inchi,
                options: output::Options {
                    sanitize: true,
                    remove_hydrogens: true,
                },
            },
            generator::MAX_HEAP_BYTES,
        ) else {
            panic!("Expected imported structure")
        };
        assert_eq!(result.state.unwrap().graph.atoms.len(), 2);
        assert_eq!(
            *budgets.borrow(),
            [
                generator::DEFAULT_HEAP_BYTES,
                0,
                generator::MAX_HEAP_BYTES,
                0
            ]
        );
    }

    #[test]
    fn invalid_frames_cannot_set_a_worker_budget() {
        let budgets = RefCell::new(Vec::new());
        let reject = |bytes: &[u8]| {
            let reply =
                respond_with_budget(bytes, |bytes| budgets.borrow_mut().push(bytes)).unwrap();
            let response: wire::Response =
                wire::decode(&reply, generator::MAX_RESPONSE_BYTES).unwrap();
            response.result.unwrap_err()
        };
        assert!(reject(b"bad frame").contains("protocol"));
        for heap_bytes in [0, generator::MAX_HEAP_BYTES + 1] {
            let operation = wire::Operation::Read {
                inchi: "InChI=1S/CH4/h1H4".into(),
                options: output::Options::default(),
            };
            let frame = wire::encode(
                &wire::Request {
                    heap_bytes,
                    operation,
                },
                generator::MAX_REQUEST_BYTES,
            )
            .unwrap();
            assert_eq!(reject(&frame), "Invalid helper heap budget");
        }
        assert_eq!(*budgets.borrow(), [0, 0, 0]);
    }
}

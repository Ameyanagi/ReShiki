#![deny(clippy::print_stdout, clippy::print_stderr)]
//! The `reshiki --mcp --attach` bridge to the open ReShiki window.
//!
//! It finds the one running window, proves it holds the window's key, then
//! relays MCP bytes between stdio and the window without parsing them.
use crate::attach::{
    PROTOCOL, Stream,
    endpoint::{self, Record},
    proof,
};
use reshiki::cli::{FAILURE, SUCCESS, USAGE};
use std::{
    io::{self, Read, Write},
    path::Path,
    process, thread,
};

/// Why the bridge stops before any MCP byte, and its exit status.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    pub(crate) code: i32,
    pub(crate) message: String,
}

pub(crate) const NOT_OPEN: &str = "ReShiki is not open, or agent access is off. In ReShiki, \
     turn on Allow agent connections under Settings > Agents, then reconnect the MCP server.";

fn stop(code: i32, message: impl Into<String>) -> Stop {
    Stop {
        code,
        message: message.into(),
    }
}

/// Connects, or exits with one line on stderr.
pub(crate) fn attach(instance: Option<&str>) -> ! {
    let stream = endpoint::folder()
        .map_err(|_| stop(FAILURE, NOT_OPEN))
        .and_then(|folder| connect(&folder, instance));
    match stream {
        Ok(stream) => relay(stream),
        Err(Stop { code, message }) => {
            let _ = writeln!(io::stderr(), "reshiki --mcp --attach: {message}");
            process::exit(code)
        }
    }
}

/// The window `instance` names, or the only one running.
pub(crate) fn choose(records: Vec<Record>, instance: Option<&str>) -> Result<Record, Stop> {
    let overlap =
        |record: &Record| record.protocol[0] <= PROTOCOL[1] && PROTOCOL[0] <= record.protocol[1];
    if let Some(instance) = instance {
        let record = records
            .into_iter()
            .find(|record| record.instance == instance)
            .ok_or_else(|| stop(FAILURE, format!("No running ReShiki window is {instance}")))?;
        return if overlap(&record) {
            Ok(record)
        } else {
            Err(mismatch(&record))
        };
    }
    match records.as_slice() {
        [] => Err(stop(FAILURE, NOT_OPEN)),
        [record] if overlap(record) => Ok(record.clone()),
        [record] => Err(mismatch(record)),
        several => {
            let list: Vec<_> = several
                .iter()
                .map(|record| {
                    format!(
                        "  {}  {} (process {})",
                        record.instance, record.title, record.pid
                    )
                })
                .collect();
            Err(stop(
                USAGE,
                format!(
                    "Several ReShiki windows are open. Add --instance <id> to the MCP \
                     server's arguments, with one of:\n{}",
                    list.join("\n")
                ),
            ))
        }
    }
}

fn mismatch(record: &Record) -> Stop {
    stop(
        FAILURE,
        format!(
            "ReShiki {} speaks attach protocol {}–{}, and this bridge speaks {}–{}. Use the \
             reshiki of the same installation.",
            record.build, record.protocol[0], record.protocol[1], PROTOCOL[0], PROTOCOL[1]
        ),
    )
}

/// Finds the window in `folder`, checks that it runs as this user and proves
/// the key both ways.
pub(crate) fn connect(folder: &Path, instance: Option<&str>) -> Result<Stream, Stop> {
    let records = endpoint::live(folder).map_err(|_| stop(FAILURE, NOT_OPEN))?;
    let record = choose(records, instance)?;
    let key = endpoint::key(folder, &record.instance).map_err(|_| stop(FAILURE, NOT_OPEN))?;
    #[cfg(unix)]
    let stream = Stream::connect(endpoint::socket(folder, &record.instance))
        .map_err(|_| stop(FAILURE, NOT_OPEN))?;
    #[cfg(unix)]
    endpoint::check_peer(&stream)
        .map_err(|_| stop(FAILURE, "The ReShiki window belongs to another user"))?;
    #[cfg(windows)]
    let stream = {
        let id = u64::from_str_radix(&record.instance, 16).map_err(|_| stop(FAILURE, NOT_OPEN))?;
        reshiki_windows::desktop::attach::connect(id, record.pid).map_err(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                stop(
                    FAILURE,
                    "Could not verify the ReShiki window for this Windows sign-in",
                )
            } else {
                stop(FAILURE, NOT_OPEN)
            }
        })?
    };
    proof::connect(&stream, &record.instance, &key).map_err(|message| stop(FAILURE, message))?;
    Ok(stream)
}

/// The bridge is the only writer after the admission handshake.
pub(crate) fn input(stream: &Stream) -> impl Write + '_ {
    #[cfg(unix)]
    return stream;
    #[cfg(windows)]
    return crate::attach::pipe::Writer(stream);
}

pub(crate) fn finish_input(stream: &Stream) -> io::Result<()> {
    #[cfg(unix)]
    return stream.shutdown(std::net::Shutdown::Write);
    #[cfg(windows)]
    return crate::attach::pipe::finish(stream);
}

/// Copies stdin to the window and the window to stdout until either ends.
/// Exits 1 when the setup fails or the window's output ends in the middle
/// of a reply, which the agent would otherwise never learn it lost.
fn relay(stream: Stream) -> ! {
    let started = stream
        .try_clone()
        .and_then(|to_window| {
            thread::Builder::new()
                .name("reshiki-attach-in".into())
                .spawn(move || {
                    let _ = io::copy(&mut io::stdin().lock(), &mut input(&to_window));
                    // The agent's input ended: the window serves out and closes.
                    let _ = finish_input(&to_window);
                })
        })
        .map_err(|_| "Could not start relaying to the ReShiki window");
    let piped = started.and_then(|_| pipe(&stream, io::stdout().lock()));
    match piped {
        Ok(()) => process::exit(SUCCESS),
        Err(message) => {
            let _ = writeln!(io::stderr(), "reshiki --mcp --attach: {message}");
            process::exit(FAILURE)
        }
    }
}

/// Copies the window's output to `to` until it ends. An end in the middle of
/// a line is a reply cut short.
pub(crate) fn pipe(mut from: impl Read, mut to: impl Write) -> Result<(), &'static str> {
    let cut = "The ReShiki window closed in the middle of a reply";
    let mut buffer = [0u8; 64 << 10];
    let mut last = b'\n';
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(cut),
        };
        let chunk = buffer.get(..read).unwrap_or_default();
        to.write_all(chunk)
            .and_then(|()| to.flush())
            .map_err(|_| "The agent stopped reading its replies")?;
        last = chunk.last().copied().unwrap_or(last);
    }
    if last == b'\n' { Ok(()) } else { Err(cut) }
}

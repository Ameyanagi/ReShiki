//! The handshake in which each side proves it holds the window's key.
//!
//! It runs before any MCP byte, never sends the key, and ends with the
//! window saying whether it takes the connection.
//!
//! 1. The bridge sends `{"protocol":[min,max],"nc":<hex>}`.
//! 2. The window answers `{"instance","build","protocol","ns","mac"}`, with
//!    `mac = HMAC-SHA256(key, "srv" ‖ instance ‖ protocol ‖ nc ‖ ns)`.
//! 3. The bridge checks it and sends `{"mac"}` over `"cli"` instead.
//! 4. The window checks that and sends `{"ok"}`, or `{"ok":false,"message"}`
//!    when another agent is connected.
//!
//! Each side reads at most 4 KiB in all, within 2 seconds; any failure closes
//! the connection without saying why.
use super::{
    PROTOCOL,
    endpoint::{KEY_BYTES, hex, random},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

/// The most a side reads before the handshake ends.
const LIMIT: usize = 4096;
/// How long a side waits for the whole handshake.
pub(crate) const DEADLINE: Duration = Duration::from_secs(2);
/// HMAC-SHA256's block size.
const BLOCK: usize = 64;

#[derive(Serialize, Deserialize)]
struct Hello {
    protocol: [u32; 2],
    nc: String,
}

#[derive(Serialize, Deserialize)]
struct Server {
    instance: String,
    build: String,
    protocol: [u32; 2],
    ns: String,
    mac: String,
}

#[derive(Serialize, Deserialize)]
struct Client {
    mac: String,
}

#[derive(Serialize, Deserialize)]
struct Status {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "handshake refused")
}

fn hmac(key: &[u8; KEY_BYTES], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; BLOCK];
    block
        .iter_mut()
        .zip(key)
        .for_each(|(byte, key)| *byte = *key);
    let pad = |value: u8| block.map(|byte| byte ^ value);
    let mut inner = Sha256::new();
    inner.update(pad(0x36));
    for part in parts {
        // Length-prefixed, so no two transcripts share their bytes.
        inner.update((part.len() as u64).to_be_bytes());
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn mac(
    key: &[u8; KEY_BYTES],
    role: &str,
    instance: &str,
    protocol: [u32; 2],
    nc: &str,
    ns: &str,
) -> String {
    let protocol = format!("{}-{}", protocol[0], protocol[1]);
    hex(&hmac(
        key,
        &[
            role.as_bytes(),
            instance.as_bytes(),
            protocol.as_bytes(),
            nc.as_bytes(),
            ns.as_bytes(),
        ],
    ))
}

/// Compares in time that does not depend on where the values differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// Reads JSON lines within the handshake's byte and time budget, one byte at
/// a time, so nothing after the last line is taken from the stream.
struct Lines<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
    read: usize,
}

impl<'a> Lines<'a> {
    fn new(stream: &'a UnixStream) -> Self {
        Self {
            stream,
            deadline: Instant::now() + DEADLINE,
            read: 0,
        }
    }

    fn next<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        let mut line = Vec::new();
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.read >= LIMIT {
                return Err(refused());
            }
            // macOS refuses socket options once the other side has closed;
            // its last line is still there to read, and nothing blocks.
            let _ = self.stream.set_read_timeout(Some(left));
            let mut byte = 0u8;
            if (&*self.stream).read(std::slice::from_mut(&mut byte))? == 0 {
                return Err(refused());
            }
            self.read += 1;
            if byte == b'\n' {
                break;
            }
            line.push(byte);
        }
        serde_json::from_slice(&line).map_err(|_| refused())
    }
}

fn send(stream: &UnixStream, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    (&*stream).write_all(&line)
}

fn overlap(theirs: [u32; 2]) -> bool {
    theirs[0] <= PROTOCOL[1] && PROTOCOL[0] <= theirs[1]
}

/// The window's side, up to a verified bridge. The caller then sends
/// [`admit`]'s answer.
pub(crate) fn accept(stream: &UnixStream, instance: &str, key: &[u8; KEY_BYTES]) -> io::Result<()> {
    let mut lines = Lines::new(stream);
    let hello: Hello = lines.next()?;
    if !overlap(hello.protocol) {
        return Err(refused());
    }
    let ns = hex(&random::<32>()?);
    let server = mac(key, "srv", instance, PROTOCOL, &hello.nc, &ns);
    send(
        stream,
        &Server {
            instance: instance.to_owned(),
            build: reshiki::updates::CURRENT_VERSION.to_owned(),
            protocol: PROTOCOL,
            ns: ns.clone(),
            mac: server,
        },
    )?;
    let client: Client = lines.next()?;
    let expected = mac(key, "cli", instance, PROTOCOL, &hello.nc, &ns);
    if !same(&client.mac, &expected) {
        return Err(refused());
    }
    stream.set_read_timeout(None)
}

/// The window's last handshake line: whether it takes the connection.
pub(crate) fn admit(stream: &UnixStream, refusal: Option<&str>) -> io::Result<()> {
    send(
        stream,
        &Status {
            ok: refusal.is_none(),
            message: refusal.map(str::to_owned),
        },
    )
}

/// The bridge's side, up to the window's answer. An error says why in one
/// line, without any secret.
pub(crate) fn connect(
    stream: &UnixStream,
    instance: &str,
    key: &[u8; KEY_BYTES],
) -> Result<(), String> {
    let failed = |_| "ReShiki did not complete the attach handshake".to_owned();
    let nc = hex(&random::<32>().map_err(failed)?);
    send(
        stream,
        &Hello {
            protocol: PROTOCOL,
            nc: nc.clone(),
        },
    )
    .map_err(failed)?;
    let mut lines = Lines::new(stream);
    let server: Server = lines.next().map_err(failed)?;
    if server.instance != instance || !overlap(server.protocol) {
        return Err(format!(
            "ReShiki {} speaks attach protocol {}–{}; this one speaks {}–{}",
            server.build, server.protocol[0], server.protocol[1], PROTOCOL[0], PROTOCOL[1]
        ));
    }
    let expected = mac(key, "srv", instance, server.protocol, &nc, &server.ns);
    if !same(&server.mac, &expected) {
        return Err("The ReShiki window could not prove it holds its key".into());
    }
    let client = mac(key, "cli", instance, server.protocol, &nc, &server.ns);
    send(stream, &Client { mac: client }).map_err(failed)?;
    let status: Status = lines.next().map_err(failed)?;
    if !status.ok {
        return Err(status
            .message
            .unwrap_or_else(|| "ReShiki refused the connection".into()));
    }
    // Best effort, as in `Lines`: a closed socket never blocks.
    let _ = stream.set_read_timeout(None);
    Ok(())
}

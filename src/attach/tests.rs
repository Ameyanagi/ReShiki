use super::{
    endpoint::{self, Record, Window},
    proof,
};
use crate::launch::attach::{NOT_OPEN, choose, connect};
use std::{
    fs,
    io::Write,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// A temporary folder only this user can open, as the attach folder must be.
pub(crate) fn private_folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700)).unwrap();
    folder
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o777
}

fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// What a crash leaves: every file, and a lock nobody holds.
fn crashed(folder: &Path, instance: &str) {
    for extension in ["lock", "key", "sock", "json"] {
        fs::write(folder.join(format!("{instance}.{extension}")), b"left").unwrap();
    }
}

#[test]
fn a_window_publishes_user_only_files_and_removes_what_a_crash_left() {
    let folder = private_folder();
    crashed(folder.path(), "dead");
    // A lock a crash left before it had its name, one a window starting
    // right now holds, and one it has just created and not locked yet.
    let unnamed = fs::File::create(folder.path().join("unnamed.lock.partial")).unwrap();
    let minute_ago = std::time::SystemTime::now() - Duration::from_secs(60);
    unnamed.set_modified(minute_ago).unwrap();
    drop(unnamed);
    let starting = fs::File::create(folder.path().join("starting.lock.partial")).unwrap();
    starting.set_modified(minute_ago).unwrap();
    rustix::fs::flock(&starting, rustix::fs::FlockOperation::LockExclusive).unwrap();
    fs::write(folder.path().join("fresh.lock.partial"), b"").unwrap();
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let id = window.instance.clone();
    assert_eq!(
        files(folder.path()),
        [
            format!("{id}.json"),
            format!("{id}.key"),
            format!("{id}.lock"),
            format!("{id}.sock"),
            "fresh.lock.partial".into(),
            "starting.lock.partial".into(),
        ],
        "the crashed window's files are gone"
    );
    drop(starting);
    for partial in ["fresh", "starting"] {
        fs::remove_file(folder.path().join(format!("{partial}.lock.partial"))).unwrap();
    }
    assert_eq!(mode(folder.path()), 0o700);
    for extension in ["json", "key", "lock", "sock"] {
        assert_eq!(
            mode(&folder.path().join(format!("{id}.{extension}"))),
            0o600,
            "{extension}"
        );
    }
    let records = endpoint::live(folder.path()).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].instance, id);
    assert_eq!(records[0].pid, std::process::id());
    assert!(
        !fs::read_to_string(folder.path().join(format!("{id}.json")))
            .unwrap()
            .contains(&endpoint::hex(&window.key)),
        "the record holds no secret"
    );
    drop(window);
    assert!(files(folder.path()).is_empty());
}

#[test]
fn a_crashed_window_is_never_listed_and_the_bridge_says_reshiki_is_not_open() {
    let folder = private_folder();
    crashed(folder.path(), "dead");
    assert!(endpoint::live(folder.path()).unwrap().is_empty());
    let stop = connect(folder.path(), None).unwrap_err();
    assert_eq!(stop.message, NOT_OPEN);
}

#[test]
fn a_shared_folder_or_a_linked_key_is_refused() {
    let folder = private_folder();
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Window::open(folder.path(), "ReShiki").is_err());
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let key = folder.path().join(format!("{}.key", window.instance));
    assert_eq!(
        endpoint::key(folder.path(), &window.instance).unwrap(),
        window.key
    );
    let elsewhere = folder.path().join("elsewhere");
    fs::rename(&key, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &key).unwrap();
    assert!(endpoint::key(folder.path(), &window.instance).is_err());
    fs::remove_file(&key).unwrap();
    fs::rename(&elsewhere, &key).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(endpoint::key(folder.path(), &window.instance).is_err());
}

/// Serves one handshake with `key`, answering `refusal`.
fn handshake(window: &Window, refusal: Option<&'static str>) -> thread::JoinHandle<bool> {
    let listener = window.listener.try_clone().unwrap();
    let (instance, key) = (window.instance.clone(), window.key);
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        endpoint::check_peer(&stream).unwrap();
        let accepted = proof::accept(&stream, &instance, &key).is_ok();
        if accepted {
            proof::admit(&stream, refusal).unwrap();
        }
        accepted
    })
}

#[test]
fn both_sides_prove_the_key_and_a_wrong_one_is_refused() {
    let folder = private_folder();
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let served = handshake(&window, None);
    assert!(connect(folder.path(), None).is_ok());
    assert!(served.join().unwrap());

    // A client with another key never gets past the window's proof.
    let served = handshake(&window, None);
    let stream = UnixStream::connect(endpoint::socket(folder.path(), &window.instance)).unwrap();
    let wrong = [7; endpoint::KEY_BYTES];
    assert!(proof::connect(&stream, &window.instance, &wrong).is_err());
    assert!(!served.join().unwrap());

    let served = handshake(&window, Some("Another agent is connected"));
    let stop = connect(folder.path(), None).unwrap_err();
    assert_eq!(stop.message, "Another agent is connected");
    assert!(served.join().unwrap());
}

#[test]
fn a_silent_or_oversized_handshake_ends_within_the_deadline() {
    let folder = private_folder();
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let socket = endpoint::socket(folder.path(), &window.instance);
    let served = handshake(&window, None);
    let start = Instant::now();
    let silent = UnixStream::connect(&socket).unwrap();
    assert!(!served.join().unwrap());
    assert!(start.elapsed() < proof::DEADLINE + Duration::from_secs(1));
    drop(silent);

    // A complete, well-formed hello over 4 KiB is refused at the limit, not
    // at the deadline.
    let served = handshake(&window, None);
    let mut flood = UnixStream::connect(&socket).unwrap();
    let hello = format!(
        "{}\n",
        serde_json::json!({"protocol": [1, 1], "nc": "a".repeat(5000)})
    );
    let start = Instant::now();
    let _ = flood.write_all(hello.as_bytes());
    assert!(!served.join().unwrap());
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn the_window_refuses_a_client_whose_proof_is_wrong() {
    use std::io::{BufRead, BufReader};
    let folder = private_folder();
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let served = handshake(&window, None);
    let mut stream =
        UnixStream::connect(endpoint::socket(folder.path(), &window.instance)).unwrap();
    writeln!(
        stream,
        "{}",
        serde_json::json!({"protocol": [1, 1], "nc": "00".repeat(32)})
    )
    .unwrap();
    let mut server = String::new();
    BufReader::new(stream.try_clone().unwrap())
        .read_line(&mut server)
        .unwrap();
    assert!(server.contains("\"mac\""), "{server}");
    // Skip the client's own check of the window and answer with a bad proof.
    writeln!(stream, "{}", serde_json::json!({"mac": "00".repeat(32)})).unwrap();
    assert!(!served.join().unwrap(), "the window took a bad proof");
}

#[test]
fn shutdown_interrupts_handshakes_and_restart_publishes_a_fresh_endpoint() {
    use std::io::{BufRead, BufReader, Read};
    let folder = private_folder();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(4);
    let window = Window::open(folder.path(), "ReShiki").unwrap();
    let old = window.instance.clone();
    let key = window.key;
    let service = super::serve(window, sender.clone()).unwrap();
    let mut peer = UnixStream::connect(endpoint::socket(folder.path(), &old)).unwrap();
    peer.set_read_timeout(Some(proof::DEADLINE)).unwrap();
    writeln!(
        peer,
        "{}",
        serde_json::json!({"protocol":[1,1],"nc":"ab".repeat(32)})
    )
    .unwrap();
    let mut challenge = String::new();
    BufReader::new(&peer).read_line(&mut challenge).unwrap();
    assert!(challenge.contains("\"mac\""));
    drop(service);
    assert!(files(folder.path()).is_empty());
    assert_eq!(connect(folder.path(), None).unwrap_err().message, NOT_OPEN);
    assert_eq!(peer.read(&mut [0u8]).unwrap(), 0);
    assert!(receiver.try_recv().is_err());

    let next = Window::open(folder.path(), "ReShiki").unwrap();
    assert_ne!(next.instance, old);
    assert_ne!(next.key, key);
    let instance = next.instance.clone();
    let _next = super::serve(next, sender).unwrap();
    let stale = UnixStream::connect(endpoint::socket(folder.path(), &instance)).unwrap();
    assert!(proof::connect(&stale, &instance, &key).is_err());
    assert!(connect(folder.path(), Some(&old)).is_err());
    assert!(connect(folder.path(), Some(&instance)).is_ok());
}

fn record(instance: &str, protocol: [u32; 2]) -> Record {
    Record {
        instance: instance.into(),
        pid: 1,
        build: "0.0.0".into(),
        protocol,
        title: "ReShiki".into(),
    }
}

#[test]
fn the_bridge_picks_the_one_window_or_asks_for_an_instance() {
    let one = record("aa", [1, 1]);
    assert_eq!(choose(vec![one.clone()], None).unwrap(), one);
    assert_eq!(choose(Vec::new(), None).unwrap_err().message, NOT_OPEN);
    let several = choose(vec![one.clone(), record("bb", [1, 1])], None).unwrap_err();
    assert_eq!(several.code, reshiki::cli::USAGE);
    assert!(several.message.contains("--instance"));
    assert!(several.message.contains("aa") && several.message.contains("bb"));
    assert_eq!(
        choose(vec![one.clone(), record("bb", [1, 1])], Some("bb"))
            .unwrap()
            .instance,
        "bb"
    );
    assert!(
        choose(vec![record("cc", [2, 3])], None)
            .unwrap_err()
            .message
            .contains("protocol")
    );
}

#[test]
fn the_bridge_fails_when_the_window_closes_in_the_middle_of_a_reply() {
    use crate::launch::attach::pipe;
    for (sent, whole) in [
        (&b"{\"id\":1}\n"[..], true),
        (b"", true),
        (b"{\"id\":1}\n{\"id\":2,\"res", false),
    ] {
        let (mut window, bridge) = UnixStream::pair().unwrap();
        window.write_all(sent).unwrap();
        drop(window);
        let mut out = Vec::new();
        let piped = pipe(bridge, &mut out);
        assert_eq!(piped.is_ok(), whole, "{:?}", String::from_utf8_lossy(sent));
        assert_eq!(out, sent, "everything read is passed on");
    }
}

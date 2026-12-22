use super::{
    PROTOCOL, Stream,
    endpoint::{self, Record, Window},
    proof, serve,
};
use crate::launch::attach::{NOT_OPEN, choose, connect};
use reshiki_windows::desktop::{attach, records};
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokio::sync::mpsc;

pub(crate) struct Folder {
    _base: tempfile::TempDir,
    path: PathBuf,
}

impl Folder {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

pub(crate) fn private_folder() -> Folder {
    let base = tempfile::tempdir().unwrap();
    let path = base.path().join("private");
    endpoint::private(&path).unwrap();
    Folder { _base: base, path }
}

#[test]
fn windows_record_exists_only_while_the_window_holds_its_lock() {
    let dir = private_folder();
    let folder = dir.path();
    let window = Window::open(folder, "ReShiki").unwrap();
    let records = endpoint::live(folder).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].instance, window.instance);
    assert_eq!(endpoint::key(folder, &window.instance).unwrap(), window.key);
    drop(window);
    assert!(endpoint::live(folder).unwrap().is_empty());
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
}

#[test]
fn cleanup_takes_only_abandoned_records_and_old_unlocked_partial_locks() {
    let dir = private_folder();
    let folder = dir.path();
    let record = Record {
        instance: "dead000000000001".into(),
        pid: std::process::id(),
        build: reshiki::updates::CURRENT_VERSION.into(),
        protocol: PROTOCOL,
        title: "Closed".into(),
    };
    let file = |ext: &str| folder.join(format!("{}.{ext}", record.instance));
    let lock = records::create(&file("lock")).unwrap();
    lock.try_lock().unwrap();
    records::create(&file("key"))
        .unwrap()
        .write_all(&[7; endpoint::KEY_BYTES])
        .unwrap();
    serde_json::to_writer(records::create(&file("json")).unwrap(), &record).unwrap();
    drop(records::create(&file("json.partial")).unwrap());
    assert_eq!(
        endpoint::live(folder).unwrap(),
        std::slice::from_ref(&record)
    );
    drop(lock);
    assert!(endpoint::live(folder).unwrap().is_empty());
    assert_eq!(connect(folder, None).unwrap_err().message, NOT_OPEN);

    let abandoned = folder.join("dead000000000002.lock.partial");
    let held = folder.join("dead000000000003.lock.partial");
    let fresh = folder.join("dead000000000004.lock.partial");
    let old = SystemTime::now() - Duration::from_secs(60);
    for path in [&abandoned, &held] {
        records::create(path).unwrap().set_modified(old).unwrap();
    }
    let starting = records::open(&held).unwrap();
    starting.try_lock().unwrap();
    drop(records::create(&fresh).unwrap());
    let _window = Window::open(folder, "New").unwrap();
    for ext in ["lock", "key", "json", "json.partial"] {
        assert!(!file(ext).try_exists().unwrap(), "{ext}");
    }
    assert!(!abandoned.try_exists().unwrap());
    assert!(fresh.try_exists().unwrap());
    drop(starting);
    assert!(held.try_exists().unwrap());
    let _next = Window::open(folder, "Next").unwrap();
    assert!(!held.try_exists().unwrap());
}

#[test]
fn the_bridge_lists_both_windows_and_connects_to_the_selected_pipe() {
    let dir = private_folder();
    let folder = dir.path();
    let first = Window::open(folder, "First").unwrap();
    let second = Window::open(folder, "Second").unwrap();
    let selected = second.instance.clone();
    let (sender, _receiver) = mpsc::channel(4);
    let service = serve(second, sender).unwrap();
    let records = endpoint::live(folder).unwrap();
    assert_eq!(records.len(), 2);
    assert!(records[0].instance < records[1].instance);
    let stop = connect(folder, None).unwrap_err();
    assert_eq!(stop.code, reshiki::cli::USAGE);
    for text in ["--instance", &first.instance, "First", &selected, "Second"] {
        assert!(stop.message.contains(text), "{}", stop.message);
    }
    let _peer = connect(folder, Some(&selected)).unwrap();
    drop(service);
    let remaining = choose(endpoint::live(folder).unwrap(), None).unwrap();
    assert_eq!(remaining.instance, first.instance);
    assert!(connect(folder, Some(&selected)).is_err());
}

fn peer(instance: &str) -> Stream {
    let id = u64::from_str_radix(instance, 16).unwrap();
    let stream = attach::connect(id, std::process::id()).unwrap();
    stream.set_read_timeout(Some(proof::DEADLINE)).unwrap();
    stream
}

/// Stop after the window has replied, while it waits for the client's proof.
fn challenged(instance: &str) -> Stream {
    let mut stream = peer(instance);
    writeln!(
        stream,
        "{}",
        json!({"protocol": PROTOCOL, "nc": "ab".repeat(32)})
    )
    .unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    let challenge: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(challenge["instance"], instance);
    assert!(challenge["mac"].is_string());
    stream
}

fn closed_before_deadline(mut stream: Stream) {
    stream.set_read_timeout(Some(proof::DEADLINE / 2)).unwrap();
    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
}

#[test]
fn failed_or_aborted_handshakes_leave_the_window_available() {
    let dir = private_folder();
    let window = Window::open(dir.path(), "ReShiki").unwrap();
    let id = window.instance.clone();
    let mut wrong = window.key;
    wrong[0] ^= 1;
    let (sender, mut receiver) = mpsc::channel(4);
    let _service = serve(window, sender).unwrap();
    let error = proof::connect(&peer(&id), &id, &wrong).unwrap_err();
    assert!(error.contains("could not prove"), "{error}");

    let mut bad = challenged(&id);
    writeln!(bad, "{}", json!({"mac": "00".repeat(32)})).unwrap();
    closed_before_deadline(bad);
    drop(challenged(&id));

    // At 4096 bytes without a newline, even just the line terminator would
    // exceed the budget. The server must close without waiting for it.
    let mut flood = peer(&id);
    let hello = json!({"protocol": PROTOCOL, "nc": "ab".repeat(32)}).to_string();
    flood
        .write_all(format!("{hello:<4096}").as_bytes())
        .unwrap();
    closed_before_deadline(flood);
    assert!(receiver.try_recv().is_err());
    let _peer = connect(dir.path(), None).unwrap();
}

#[test]
fn shutdown_interrupts_a_pending_handshake_and_unpublishes_the_window() {
    let dir = private_folder();
    let window = Window::open(dir.path(), "ReShiki").unwrap();
    let id = window.instance.clone();
    let (sender, mut receiver) = mpsc::channel(4);
    let service = serve(window, sender).unwrap();
    let pending = challenged(&id);
    let (done, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(service);
        done.send(()).unwrap();
    });
    stopped.recv_timeout(proof::DEADLINE / 2).unwrap();
    closed_before_deadline(pending);
    assert!(receiver.try_recv().is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(connect(dir.path(), None).unwrap_err().message, NOT_OPEN);
}

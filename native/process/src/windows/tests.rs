use super::*;
#[test]
fn nonblocking_pipe_keeps_empty_connected_reads_open_between_chunks() {
    let (mut reader, writer) = pipe().unwrap();
    let mut writer = File::from(writer);
    let mut buffer = [0_u8; 128];
    assert_eq!(read(&mut reader, &mut [], false).unwrap(), 0);
    let mut written = 0;
    // SAFETY: the live synchronous client handle receives a zero-length
    // slice and a writable DWORD; no operation retains either pointer.
    unsafe {
        windows::Win32::Storage::FileSystem::WriteFile(
            HANDLE(writer.as_raw_handle()),
            Some(&[]),
            Some(&mut written),
            None,
        )
    }
    .unwrap();
    assert_eq!(written, 0);
    assert_eq!(
        read(&mut reader, &mut buffer, false).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let mut captured = Vec::new();
    for chunk in [b"{\"protocol\":1,".as_slice(), b"\"value\":\"delayed\"}"] {
        writer.write_all(chunk).unwrap();
        let count = read(&mut reader, &mut buffer, false).unwrap();
        captured.extend_from_slice(&buffer[..count]);
        assert_eq!(
            read(&mut reader, &mut buffer, false).unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "A live writer may produce another response chunk later"
        );
    }
    assert_eq!(captured, b"{\"protocol\":1,\"value\":\"delayed\"}");
    drop(writer);
    assert_eq!(read(&mut reader, &mut buffer, false).unwrap(), 0);
}

#[test]
fn windows_argument_quoting_preserves_spaces_quotes_and_trailing_slashes() {
    for (input, expected) in [
        ("", "\"\""),
        ("a b", "\"a b\""),
        ("a\"b", "\"a\\\"b\""),
        ("C:\\a b\\", "\"C:\\a b\\\\\""),
    ] {
        assert_eq!(
            String::from_utf16(&quoted(OsStr::new(input)).unwrap()).unwrap(),
            expected
        );
    }
}

// Keep duplicates of the worker's handles as an unrelated launcher could,
// without depending on two spawns racing or changing global inheritance.
#[test]
fn one_shot_exit_drains_buffered_output_while_another_writer_stays_open() {
    use crate::tests::{fixture, limits, wait_bounded};

    for persistent in [false, true] {
        let mut held = Vec::new();
        let mut child = spawn_with_pipes(&mut fixture("chunked"), limits(), persistent, || {
            let (reader, writer) = pipe()?;
            let mut flags = 0;
            // SAFETY: writer is owned and flags is writable for this call.
            unsafe {
                windows::Win32::Foundation::GetHandleInformation(handle(&writer), &mut flags)
            }
            .unwrap();
            assert_eq!(flags & HANDLE_FLAG_INHERIT.0, 0);
            held.push(writer.try_clone()?);
            Ok((reader, writer))
        })
        .unwrap();
        assert_eq!(child.write_input(b"12").unwrap(), 2);
        child.close_input();
        assert!(wait_bounded(&mut child).success());
        // Deliberately leave both streams unread until exit. Small reads
        // require several polls even though the process is already signaled.
        for errors in [false, true] {
            let mut captured = Vec::new();
            let mut buffer = [0; 7];
            loop {
                let result = if errors {
                    child.read_errors(&mut buffer)
                } else {
                    child.read_output(&mut buffer)
                };
                match result {
                    Ok(0) if !persistent => break,
                    Ok(0) => panic!("Persistent pipe closed with a live writer"),
                    Ok(count) => captured.extend_from_slice(&buffer[..count]),
                    Err(e) if persistent && e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => panic!("Could not drain worker output: {e}"),
                }
            }
            if errors {
                assert_eq!(captured, b"readyfirst-errorsecond-error");
            } else {
                assert!(captured.ends_with(b"first-outputsecond-output"));
            }
        }
        drop(held);
    }
}

/// Run alone with `cargo test -p reshiki-process --lib diagnose_response_pipe -- --ignored --nocapture`.
/// A second launch inside SetHandleInformation..drop(output_child) can inherit the writer
/// even though the worker's own STARTUPINFOEX lists only its three handles.
#[test]
#[ignore = "Windows #1706 diagnostic; deliberately exposes a writer to another launch"]
fn diagnose_response_pipe_inheritance() {
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };

    struct Reap(std::process::Child);
    impl Drop for Reap {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let executable = std::env::current_exe().unwrap();
    let spawn_sibling = || {
        // Match saved_by_cli's Command::output stdio but keep the PID so we
        // can release the suspected writer independently of the reader.
        Command::new(&executable)
            .args(["--exact", "tests::child_fixture"])
            .env("RESHIKI_PROCESS_TEST_CHILD", "sleep")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map(Reap)
            .unwrap()
    };

    for overlap in [false, true] {
        let (mut reader, writer) = pipe().unwrap();
        // SAFETY: intentionally expose this owned writer as in the launch window.
        unsafe {
            SetHandleInformation(handle(&writer), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
        }
        .unwrap();
        let sibling = overlap.then(spawn_sibling);
        // A small, known response fits in the pipe before we start reading.
        // Drop the temporary Command (including the parent's writer) here.
        let mut worker = Command::new(&executable)
            .args(["--list", "--exact", "tests::child_fixture"])
            .stdout(File::from(writer))
            .spawn()
            .map(Reap)
            .unwrap();
        let mut sibling = sibling.unwrap_or_else(spawn_sibling);
        let status = worker.0.wait().unwrap();
        let exit = Instant::now();
        eprintln!(
            "overlap={overlap} worker={} exited {status}, sibling={}",
            worker.0.id(),
            sibling.0.id()
        );

        let mut previous = exit;
        let mut response = Vec::new();
        let mut buffer = [0; 8192];
        let eof = loop {
            let now = Instant::now();
            // Probe physical EOF independently of one-shot completion.
            let result = read(&mut reader, &mut buffer, false);
            eprintln!(
                "since_exit={:?} poll_gap={:?} read={result:?}",
                now - exit,
                now - previous
            );
            previous = now;
            match result {
                Ok(0) => break true,
                Ok(count) => response.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if exit.elapsed() > Duration::from_secs(1) {
                        break false;
                    }
                }
                Err(error) => panic!("Reading response failed: {error}"),
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(sibling.0.try_wait().unwrap().is_none());
        assert_eq!(read(&mut reader, &mut buffer, true).unwrap(), 0);
        drop(sibling);
        eprintln!(
            "overlap={overlap} bytes={} eof_before_sibling_exit={eof}",
            response.len()
        );
        assert!(status.success());
        assert!(
            String::from_utf8(response)
                .unwrap()
                .contains("tests::child_fixture")
        );
        if !eof {
            assert_eq!(read(&mut reader, &mut buffer, false).unwrap(), 0);
            eprintln!("EOF after sibling exit at {:?}", exit.elapsed());
            assert!(overlap, "control lost EOF without an exposed writer");
        }
    }
}

use super::*;

fn args(tokens: &[&str]) -> Vec<OsString> {
    tokens.iter().map(OsString::from).collect()
}

#[test]
fn mcp_options_follow_the_grammar() {
    use McpUsageError::{Duplicate, InvalidLevel, MissingLevel, Unknown};
    let serve = |level| {
        Ok(McpRequest::Serve {
            level,
            read: Vec::new(),
            write: Vec::new(),
        })
    };
    for (tokens, expected) in [
        (&[][..], serve(Level::Warn)),
        (&["--log-level", "error"], serve(Level::Error)),
        (&["--log-level", "warn"], serve(Level::Warn)),
        (&["--log-level", "info"], serve(Level::Info)),
        (&["--log-level", "debug"], serve(Level::Debug)),
        (&["--help"], Ok(McpRequest::Help)),
        (&["-h"], Ok(McpRequest::Help)),
        (&["--log-level", "debug", "--help"], Ok(McpRequest::Help)),
        (&["--help", "--log-level", "info"], Ok(McpRequest::Help)),
        (&["--log-level"], Err(MissingLevel)),
        (&["--log-level", "loud"], Err(InvalidLevel("loud".into()))),
        (&["--log-level", "WARN"], Err(InvalidLevel("WARN".into()))),
        (&["--log-level", ""], Err(InvalidLevel(String::new()))),
        (
            &["--log-level=debug"],
            Err(Unknown("--log-level=debug".into())),
        ),
        (
            &["--log-level", "warn", "--log-level", "debug"],
            Err(Duplicate("--log-level")),
        ),
        (&["--help", "--help"], Err(Duplicate("--help"))),
        (&["-h", "--help"], Err(Duplicate("--help"))),
        (&["--bogus"], Err(Unknown("--bogus".into()))),
        (&["--help", "--bogus"], Err(Unknown("--bogus".into()))),
        (&["--cli"], Err(Unknown("--cli".into()))),
        (&["--mcp"], Err(Unknown("--mcp".into()))),
        (&["--open", "x"], Err(Unknown("--open".into()))),
        (&["debug"], Err(Unknown("debug".into()))),
    ] {
        assert_eq!(mcp_request(&args(tokens)), expected, "{tokens:?}");
    }
}

#[test]
fn grant_folders_repeat_and_keep_their_order() {
    use McpUsageError::{Duplicate, MissingFolder, MissingLevel, Unknown};
    let folders = |tokens: &[&str]| tokens.iter().map(PathBuf::from).collect::<Vec<_>>();
    let serve = |level, read: &[&str], write: &[&str]| {
        Ok(McpRequest::Serve {
            level,
            read: folders(read),
            write: folders(write),
        })
    };
    for (tokens, expected) in [
        (
            &["--allow-read", "/in"][..],
            serve(Level::Warn, &["/in"], &[]),
        ),
        (&["--allow-write", "out"], serve(Level::Warn, &[], &["out"])),
        (
            &[
                "--allow-read",
                "/a",
                "--allow-write",
                "/w",
                "--allow-read",
                "b",
                "--log-level",
                "debug",
                "--allow-read",
                "/a",
            ],
            serve(Level::Debug, &["/a", "b", "/a"], &["/w"]),
        ),
        // A folder is any token, even one that looks like an option.
        (
            &["--allow-read", "--log-level"],
            serve(Level::Warn, &["--log-level"], &[]),
        ),
        (&["--allow-read", "/in", "--help"], Ok(McpRequest::Help)),
        (&["--allow-read"], Err(MissingFolder("--allow-read"))),
        (&["--allow-write"], Err(MissingFolder("--allow-write"))),
        (&["--allow-read", ""], Err(MissingFolder("--allow-read"))),
        (
            &["--allow-write", "/w", "--allow-write", ""],
            Err(MissingFolder("--allow-write")),
        ),
        (&["--allow-read", "/in", "--log-level"], Err(MissingLevel)),
        (
            &["--help", "--allow-write", "/w", "--help"],
            Err(Duplicate("--help")),
        ),
        (
            &["--allow-read=/in"],
            Err(Unknown("--allow-read=/in".into())),
        ),
        (&["--allow-dir", "/in"], Err(Unknown("--allow-dir".into()))),
    ] {
        assert_eq!(mcp_request(&args(tokens)), expected, "{tokens:?}");
    }
}

#[test]
fn attach_takes_only_an_instance_and_no_folders() {
    use McpUsageError::{
        Attach, AttachOnly, Duplicate, InstanceWithoutAttach, InvalidInstance, MissingInstance,
    };
    let attach = |instance: Option<&str>| {
        if cfg!(any(windows, target_os = "macos", target_os = "linux")) {
            Ok(McpRequest::Attach {
                instance: instance.map(str::to_owned),
            })
        } else {
            Err(Attach)
        }
    };
    for (tokens, expected) in [
        (&["--attach"][..], attach(None)),
        (
            &["--attach", "--instance", "0a1b2c3d4e5f6071"],
            attach(Some("0a1b2c3d4e5f6071")),
        ),
        (
            &["--instance", "0a1b2c3d4e5f6071", "--attach"],
            attach(Some("0a1b2c3d4e5f6071")),
        ),
        (&["--help", "--attach"], Ok(McpRequest::Help)),
        (&["--attach", "--attach"], Err(Duplicate("--attach"))),
        (
            &["--attach", "--instance", "a", "--instance", "b"],
            Err(Duplicate("--instance")),
        ),
        (&["--attach", "--instance"], Err(MissingInstance)),
        (&["--attach", "--instance", ""], Err(MissingInstance)),
        (&["--attach", "--instance", "../key"], Err(InvalidInstance)),
        (&["--attach", "--instance", "ABCD"], Err(InvalidInstance)),
        (&["--instance", "ab"], Err(InstanceWithoutAttach)),
        (
            &["--allow-read", "/in", "--attach"],
            Err(AttachOnly("--allow-read")),
        ),
        (
            &["--attach", "--allow-write", "/out"],
            Err(AttachOnly("--allow-write")),
        ),
        (
            &["--log-level", "info", "--attach"],
            Err(AttachOnly("--log-level")),
        ),
    ] {
        assert_eq!(mcp_request(&args(tokens)), expected, "{tokens:?}");
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_folders_are_kept_as_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let folder = OsString::from_vec(b"/in\xff".to_vec());
    assert_eq!(
        mcp_request(&[OsString::from("--allow-read"), folder.clone()]),
        Ok(McpRequest::Serve {
            level: Level::Warn,
            read: vec![PathBuf::from(folder)],
            write: Vec::new(),
        })
    );
}

#[test]
fn the_banner_counts_folders_and_lists_them_only_at_debug() {
    let grants = GrantSummary {
        read: vec!["/in".into(), "/a \"b\"\nc".into()],
        write: vec!["/out".into()],
    };
    for level in [Level::Error, Level::Warn, Level::Info] {
        assert_eq!(
            banner("1.2.3", &grants, level),
            "1.2.3; granted folders: 2 read, 1 write",
            "{level:?}"
        );
    }
    assert_eq!(
        banner("1.2.3", &grants, Level::Debug),
        r#"1.2.3; granted folders: read ["/in", "/a \"b\"\nc"], write ["/out"]"#
    );
    let none = GrantSummary {
        read: Vec::new(),
        write: Vec::new(),
    };
    assert_eq!(
        banner("1.2.3", &none, Level::Warn),
        "1.2.3; granted folders: 0 read, 0 write"
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_mcp_tokens_are_usage_errors() {
    use std::os::unix::ffi::OsStringExt;
    let token = OsString::from_vec(b"debug\xff".to_vec());
    assert_eq!(
        mcp_request(&[OsString::from("--log-level"), token.clone()]),
        Err(McpUsageError::InvalidLevel("debug\u{fffd}".into()))
    );
    assert_eq!(
        mcp_request(&[token]),
        Err(McpUsageError::Unknown("debug\u{fffd}".into()))
    );
}

#[test]
fn mcp_usage_errors_name_the_problem() {
    assert_eq!(
        McpUsageError::Attach.to_string(),
        "reshiki --mcp --attach is not available on this platform yet"
    );
    assert_eq!(
        McpUsageError::AttachOnly("--allow-read").to_string(),
        "reshiki --mcp --attach takes only --instance; agents attached to the app never \
         read or write files, so remove --allow-read"
    );
    assert_eq!(
        McpUsageError::InvalidLevel("loud".into()).to_string(),
        "reshiki --mcp: unknown log level `loud`; expected one of error, warn, info or debug"
    );
    assert_eq!(
        McpUsageError::Duplicate("--log-level").to_string(),
        "reshiki --mcp: --log-level given more than once"
    );
    assert_eq!(
        McpUsageError::MissingFolder("--allow-write").to_string(),
        "reshiki --mcp: --allow-write needs a folder"
    );
    assert!(MCP_USAGE.starts_with("Experimental: "));
    assert!(MCP_USAGE.contains(
        "Usage: reshiki --mcp [--log-level <level>] [--allow-read <folder>]... \
         [--allow-write <folder>]...\n"
    ));
}

#[test]
fn mcp_exits_0_only_when_every_request_was_answered() {
    let log = Log::silent();
    for (reason, delivered, unanswered, code) in [
        (Quit::Eof, true, 0, 0),
        (Quit::Eof, true, 1, 1),
        (Quit::Eof, false, 0, 1),
        (Quit::Eof, false, 2, 1),
        (Quit::WriterFailed, true, 0, 1),
        (Quit::WriterFailed, false, 3, 1),
    ] {
        assert_eq!(
            exit_code(reason, delivered, unanswered, &log),
            code,
            "{reason:?} delivered={delivered} unanswered={unanswered}"
        );
    }
}

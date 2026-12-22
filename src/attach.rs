//! Opt-in live attachment through a private Unix socket or a Windows named
//! pipe. Each window publishes a record in a directory private to the user.
//! Both sides prove they hold the window's key before exchanging MCP bytes.
//!
//! A window holds `<instance>.lock` alongside its 32-byte `.key`, its
//! public metadata in `.json` and, on Unix, the local `.sock`. A set whose
//! lock is free after a crash is ignored and removed on the next startup.
#[cfg(windows)]
pub(crate) use reshiki_windows::desktop::attach::Stream;
#[cfg(unix)]
pub(crate) use std::os::unix::net::UnixStream as Stream;

pub(crate) mod endpoint;
mod listener;
#[cfg(any(windows, test))]
pub(crate) mod pipe;
pub(crate) mod proof;

#[cfg(not(test))]
pub(crate) use listener::start;
#[cfg(test)]
pub(crate) use listener::{ANOTHER_AGENT, Service, serve};
pub(crate) use listener::{enabled, shutdown};

/// The attach protocol versions this build speaks, lowest and highest.
pub(crate) const PROTOCOL: [u32; 2] = [1, 1];

/// Explicit opt-in at window startup.
#[cfg_attr(test, expect(dead_code, reason = "Tests serve a window of their own"))]
pub(crate) const ENABLE_VARIABLE: &str = "RESHIKI_ATTACH";

#[cfg(all(test, unix))]
pub(crate) mod tests;

#[cfg(all(test, windows))]
#[path = "attach/windows_tests.rs"]
pub(crate) mod tests;

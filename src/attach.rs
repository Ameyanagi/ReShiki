//! Live attach on macOS and Linux, through a private socket for each window.
//!
//! A bridge finds the socket through the window's record and is served only
//! after both sides prove they hold the window's key.
//!
//! Every file lives in one folder that only this user can open (mode 0700).
//! A window holds `<instance>.lock` for as long as it runs, beside
//! `<instance>.sock` (0600), `<instance>.key` (32 random bytes, 0600) and
//! `<instance>.json`, its record: process, build, protocol range and title,
//! never a secret. A set whose lock no process holds was left by a crash; the
//! next window to start removes it, and the bridge never connects to it.
pub(crate) mod endpoint;
mod listener;
pub(crate) mod proof;

#[cfg(not(test))]
pub(crate) use listener::start;
#[cfg(test)]
pub(crate) use listener::{ANOTHER_AGENT, serve};

/// The attach protocol versions this build speaks, lowest and highest.
pub(crate) const PROTOCOL: [u32; 2] = [1, 1];

/// Turns the listener on until Settings › Agents has its switch.
#[cfg_attr(test, expect(dead_code, reason = "Tests serve a window of their own"))]
pub(crate) const ENABLE_VARIABLE: &str = "RESHIKI_ATTACH";

#[cfg(test)]
pub(crate) mod tests;

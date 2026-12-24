//! The xTB protocol, client and engine-backed worker.
//!
//! Only the `engine` feature links the LGPL axtb fork \[Axtb\]. See `docs/xtb-licensing.md`;
//! the methods and their full references are in docs/references/xtb.md.

#[cfg(any(feature = "engine", test))]
mod ao;
/// The browser Web Worker's response face of the engine.
pub mod browser;
#[cfg(not(target_arch = "wasm32"))]
pub mod client;
#[cfg(feature = "engine")]
mod engine;
#[cfg(feature = "mlip")]
mod mlip_engine;
pub mod protocol;
mod worker;

pub use worker::serve;

pub const AXTB_REV: &str = "ffa88b667964563f594d531bed9cb5e2f69b3753";
pub const AXTB_SOURCE: &str = "https://github.com/Ameyanagi/axtb";
pub const AXTB_LICENSE: &str = "LGPL-3.0-or-later";
pub const INCLUDED: bool = cfg!(feature = "engine");
pub const MLIP_INCLUDED: bool = cfg!(feature = "mlip");

#[cfg(feature = "engine")]
pub const AXTB_VERSION: &str = engine::VERSION;

//! InChI strings and checked molecular input preparation.

pub mod generator;
pub mod groups;
pub mod helper;
pub mod input;
pub mod kernel;
pub mod key;
pub mod output;
mod validation;
pub mod wire;
pub mod worker;

#[cfg(test)]
mod tests;

/// Version of the reference implementation used for these operations.
pub const INCHI_VERSION: &str = kernel::VERSION;

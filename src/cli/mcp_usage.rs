//! Shared MCP help and heap limits for headless entry points.

use super::{FAILURE, SUCCESS, USAGE};
use heap::{DEFAULT_HEAP_MIB, HEAP_MIB, HEAP_VARIABLE};
use reshiki_agent::stability::{GUIDE_URL, NOTICE};
use reshiki_process_heap::RESOURCE_EXIT;
use std::sync::LazyLock;

/// The MCP command-line help, beginning with the agent API's experimental notice.
pub static MCP_USAGE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{NOTICE}\n{MCP_USAGE_BODY}\n\
Exit status:
  {SUCCESS:<2}  input ended and every reply was delivered
  {FAILURE:<2}  stdout failed or closed, a reply was not delivered, a request went
      unanswered, or the server could not start
  {USAGE:<2}  usage, grant or {HEAP_VARIABLE} error
  {RESOURCE_EXIT:<2}  the memory ceiling was reached

{environment}
agent-access.json grants folders too (in ReShiki's data folder; see the docs).

Documentation: {GUIDE_URL}
",
        environment = heap_environment_help(),
    )
});

const MCP_USAGE_BODY: &str = "\
Usage: reshiki --mcp [--log-level <level>] [--allow-read <folder>]... [--allow-write <folder>]...
       reshiki --mcp --attach [--instance <id>]

Serves the Model Context Protocol on stdin and stdout; it is meant to be
launched by an MCP client. Diagnostics go to stderr.

Options:
  --log-level <level>     error, warn (default), info or debug
  --allow-read <folder>   Let file_open read files in <folder>; repeatable
  --allow-write <folder>  Let file_save write files in <folder>; repeatable
  --attach                Connect to an open window on macOS, Windows or Linux.
                          Turn on Allow agent connections in Settings > Agents.
                          The window asks before it shares a drawing.
  --instance <id>         With --attach, the window to use when several are open
  -h, --help              Show this help
";

pub(super) const HEAP_MEANING: &str = "memory ceiling";
pub(super) const HEAP_UNIT: &str = "MiB";

/// The `Environment:` block of the `--cli` and `--mcp` help: what
/// [`HEAP_VARIABLE`](heap::HEAP_VARIABLE) sets.
pub(super) fn heap_environment_help() -> String {
    let indent = " ".repeat(HEAP_VARIABLE.len() + 4);
    format!(
        "\
Environment:
  {HEAP_VARIABLE}  {HEAP_MEANING} in {HEAP_UNIT}, {min}-{max}
{indent}(default {DEFAULT_HEAP_MIB}); an invalid value exits {USAGE}
",
        min = HEAP_MIB.start(),
        max = HEAP_MIB.end(),
    )
}

/// Heap ceiling settings shared by `--mcp` and `--cli`.
pub mod heap {
    use std::ops::RangeInclusive;

    /// The environment variable that sets the heap ceiling of `--mcp` and
    /// `--cli`.
    pub const HEAP_VARIABLE: &str = "RESHIKI_AGENT_HEAP_MB";
    /// Default for MCP and ordinary CLI commands. PET can use more headroom.
    pub const DEFAULT_HEAP_MIB: usize = 2048;
    pub const PET_MAX_AUTO_HEAP_MIB: usize = 8192;
    /// The ceilings [`HEAP_VARIABLE`] may set, in MiB.
    pub const HEAP_MIB: RangeInclusive<usize> = 256..=16384;
}

#[cfg(test)]
mod tests;

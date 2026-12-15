//! Command-line modes: the window by default, `apix mcp` for the MCP stdio server.
//!
//! Rune parses its own flags (`--scene`, `--snap`, …) from the same argv, so this module only
//! looks at the first argument and never consumes the rest.

/// What the process should do, decided from the first argument alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// No subcommand: start the window.
    Ui,
    /// `apix mcp`: speak MCP over stdio for an AI session.
    Mcp,
    /// `apix help` / `apix --help` / `apix -h`.
    Help,
    /// Anything else: let Rune try its own flags.
    Other,
}

pub fn mode(first: Option<&str>) -> Mode {
    match first {
        None => Mode::Ui,
        Some("mcp") => Mode::Mcp,
        Some("help" | "--help" | "-h") => Mode::Help,
        Some(_) => Mode::Other,
    }
}

pub const HELP: &str = "\
apix                 open the app
apix mcp             serve the MCP stdio server (reads APIX_WORKSPACE)
apix --scene <name>  render a named scene (Rune flags)
";

/// Runs `apix mcp` until stdin closes. The workspace comes from `APIX_WORKSPACE`, which the app
/// sets when it launches a session, so the CLI never needs a path argument.
pub fn run_mcp() -> i32 {
    let config = match apix_mcp::Config::from_env() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("apix mcp: {message}");
            return 2;
        }
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match apix_mcp::serve(stdin.lock(), stdout.lock(), &config) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("apix mcp: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_argument_picks_the_mode() {
        assert_eq!(mode(None), Mode::Ui);
        assert_eq!(mode(Some("mcp")), Mode::Mcp);
        assert_eq!(mode(Some("help")), Mode::Help);
        assert_eq!(mode(Some("--help")), Mode::Help);
        assert_eq!(mode(Some("-h")), Mode::Help);
        assert_eq!(mode(Some("--scene")), Mode::Other);
        assert_eq!(mode(Some("success")), Mode::Other);
    }

    #[test]
    fn only_an_exact_mcp_argument_starts_the_server() {
        assert_eq!(mode(Some("mcp2")), Mode::Other);
        assert_eq!(mode(Some("MCP")), Mode::Other);
    }
}

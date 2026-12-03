//! The variable that marks each language server the core daemon starts.
//!
//! The daemon starts every language server with this one variable beside the environment the
//! server inherits. Its value names the daemon (its pid and its instance's version) and a random
//! nonce made for that server alone. The daemon's record of the server holds the nonce. Before it
//! ends a server that a gone daemon left, it reads the variable back from the environment the
//! kernel keeps for that process. No process can add a variable to another process that already
//! runs, so a written record can only name a process that a Hylla daemon started with the mark.
//!
//! A server's own children inherit the variable, so a later end of a server's whole tree can find
//! them by it. Nothing reads it from this process's own environment.

/// The variable's name.
pub const LANGUAGE_SERVER_MARK_VAR: &str = "HYLLA_LANGUAGE_SERVER_MARK";

#[cfg(test)]
mod tests {
    use super::*;

    /// The name parses as a declared name, as every name this tree declares must; the env-guard
    /// scan does not see a name held in a constant.
    #[test]
    fn the_mark_is_a_name_the_parser_accepts() {
        crate::EnvVarName::parse("claude_code", LANGUAGE_SERVER_MARK_VAR.to_owned())
            .expect("a declared name");
    }
}

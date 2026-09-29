//! The file names no Hylla route may read into the graph or write through
//! GDD (DL-386 item 4, DL-405, DL-408): `.env`, every `*.env` and every
//! `.env.*` file may hold secrets, and once their bytes are a node they are in
//! every search, summary and export. `.env.example` is the one exception.
//!
//! One predicate, so ingest and every GDD write path cannot drift apart on
//! what the name is.

use camino::Utf8Path;

/// The file name barred from every ingest and every GDD write, and the
/// suffix that bars every other env file (`prod.env`).
pub const NEVER_INGESTED_NAME: &str = ".env";

/// The prefix that bars the per-environment files dotenv loaders read
/// (`.env.local`, `.env.production`).
const ENV_PREFIX: &str = ".env.";

/// The one env-named file that is read: a template carries the variable names
/// a project reads and none of their values (DL-386 item 4).
pub const ENV_TEMPLATE_NAME: &str = ".env.example";

/// `true` when `path`'s final component is an env file: `.env`, a name ending
/// in `.env`, or a name starting with `.env.` other than `.env.example`.
///
/// Case is ignored: on a case-insensitive filesystem (the macOS and Windows
/// defaults) `.ENV` is the same file a dotenv loader opens as `.env`, so an
/// exact match would let a write reach it by spelling alone. The template is
/// exempt only in its exact spelling, the one name the dotenv route reads, so
/// an exemption can never be wider than what is ingested. Only the final
/// component counts: a directory named `.env` holds no secrets of its own.
#[must_use]
pub fn is_never_ingested(path: &Utf8Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.as_bytes();
        let ends = |suffix: &str| {
            let suffix = suffix.as_bytes();
            name.len() >= suffix.len()
                && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        };
        let starts = |prefix: &str| {
            let prefix = prefix.as_bytes();
            name.len() >= prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix)
        };
        ends(NEVER_INGESTED_NAME) || (starts(ENV_PREFIX) && name != ENV_TEMPLATE_NAME.as_bytes())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_final_env_component_is_barred() {
        for path in [
            ".env",
            "app/.env",
            "/abs/repo/.env",
            ".ENV",
            "svc/.Env",
            "prod.env",
            "config/app.ENV",
            "svc/staging.Env",
            "a.b.env",
            ".env.local",
            "web/.env.production",
            ".env.development.local",
            ".ENV.LOCAL",
            "svc/.Env.Test",
            ".env.",
            ".env.example.local",
            ".env.example.env",
            ".ENV.EXAMPLE",
            ".env.Example",
        ] {
            assert!(is_never_ingested(Utf8Path::new(path)), "{path}");
        }
        for path in [
            ".env.example",
            "app/.env.example",
            ".env/config.toml",
            ".env.local/config.toml",
            "prod.env/config.toml",
            "env",
            "prodenv",
            ".envrc",
            ".environment",
            "prod.env.bak",
            "env.local",
            "",
        ] {
            assert!(!is_never_ingested(Utf8Path::new(path)), "{path}");
        }
    }
}

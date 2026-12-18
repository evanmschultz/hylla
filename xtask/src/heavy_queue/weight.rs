//! The weight of a run: how much of the machine it is expected to take, judged from its argv
//! alone, so the service can cap the sum of the live runs' weights (`max_weight` in
//! [`super::config`]). One unit is about one core of this Mac's twelve.
//!
//! | Weight | Runs |
//! |---|---|
//! | [`LIGHT`] 1 | `cargo fmt` (check mode is the only one admitted) |
//! | [`ONE_CRATE`] 2 | cargo build, check, clippy, doc, test or nextest run with exactly one `-p`; `vitest`, `knip` |
//! | [`FEW_CRATES`] 4 | the same with two or three `-p`; a `--manifest-path` (a Tauri crate); `playwright` |
//! | [`HEAVY`] 6 | `--workspace`; no `-p`; four or more `-p`; any `cargo xtask ci-job`; anything else |
//!
//! `-p` and `--package` both count, with the name after them or attached (`-pname`,
//! `--package=name`). A test filter does not lower the weight: every named crate is still
//! compiled. A lock folder the service did not take itself (a route-2 lock, or a slot a restart
//! left, even when that run's record names its argv) weighs [`FOREIGN`]: what runs under it is
//! not known. The service counts such folders only while a run of its own is live, since with
//! none live no end of its own would ever lift the hold.

/// Only format checks bypass builder admission.
pub const LIGHT: u32 = 1;
/// One crate's build or tests, one vitest folder or knip. Both Node tools need memory holds.
pub const ONE_CRATE: u32 = 2;
/// Two or three crates, a Tauri crate, or a Playwright suite.
pub const FEW_CRATES: u32 = 4;
/// The whole workspace, a ci-job, or a run not known.
pub const HEAVY: u32 = 6;
/// A live lock folder the service did not take itself.
pub const FOREIGN: u32 = HEAVY;

/// The weight cap a config that names none gets: one heavy run beside another, or beside three
/// one-crate runs, on this Mac's twelve cores.
pub const DEFAULT_MAX_WEIGHT: u32 = 12;
/// The lowest cap a config may set: the heaviest run can still start alone.
pub const MAX_WEIGHT_MIN: u32 = HEAVY;
/// The highest cap a config may set: eight heavy runs. At it the cap still holds what `max_runs`
/// may not: sixteen runs, the most `max_runs` admits, weigh up to 96.
pub const MAX_WEIGHT_MAX: u32 = 48;

// The heaviest run can start alone under every cap a config may set, the default among them.
const _: () = assert!(
    MAX_WEIGHT_MIN >= HEAVY
        && MAX_WEIGHT_MIN <= DEFAULT_MAX_WEIGHT
        && DEFAULT_MAX_WEIGHT <= MAX_WEIGHT_MAX
);

/// The cargo subcommands weighed by the crates they name, beside `nextest run`.
const CARGO_BUILDS: [&str; 5] = ["build", "check", "clippy", "doc", "test"];

/// The weight of a run of `argv`: its program word, then its arguments, as a request names them.
pub fn weight_of(argv: &[String]) -> u32 {
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["cargo", "fmt", ..] => LIGHT,
        ["vitest" | "knip", ..] => ONE_CRATE,
        ["playwright", ..] => FEW_CRATES,
        ["cargo", "nextest", "run", rest @ ..] => cargo_weight(rest),
        ["cargo", sub, rest @ ..] if CARGO_BUILDS.contains(sub) => cargo_weight(rest),
        _ => HEAVY,
    }
}

/// The weight of a cargo build or test by the crates its flags name, read up to `--`.
fn cargo_weight(args: &[&str]) -> u32 {
    let mut packages = 0;
    let mut manifest = false;
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match arg {
            "--" => break,
            "--workspace" => return HEAVY,
            "-p" | "--package" => {
                packages += 1;
                args.next();
            }
            "--manifest-path" => {
                manifest = true;
                args.next();
            }
            _ if arg.starts_with("--package=") => packages += 1,
            _ if arg.len() > 2 && arg.starts_with("-p") => packages += 1,
            _ if arg.starts_with("--manifest-path=") => manifest = true,
            _ => {}
        }
    }
    match packages {
        0 if manifest => FEW_CRATES,
        0 => HEAVY,
        1 if manifest => FEW_CRATES,
        1 => ONE_CRATE,
        2 | 3 => FEW_CRATES,
        _ => HEAVY,
    }
}

/// The weight the live runs hold: the weights of the runs this service admitted and still holds
/// (`own`), plus [`FOREIGN`] for each lock folder of the `counted` ones that none of those
/// holds.
pub fn live_weight(own: &[u32], counted: u32) -> u32 {
    let own_count = u32::try_from(own.len()).unwrap_or(u32::MAX);
    let foreign = counted.saturating_sub(own_count);
    own.iter()
        .sum::<u32>()
        .saturating_add(foreign.saturating_mul(FOREIGN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &str) -> Vec<String> {
        words.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn each_run_weighs_what_its_argv_names() {
        let cases = [
            ("fmt check", "cargo fmt --all -- --check", LIGHT),
            ("knip", "knip", ONE_CRATE),
            (
                "nextest, one crate",
                "cargo nextest run --locked -p a",
                ONE_CRATE,
            ),
            (
                "nextest, two crates",
                "cargo nextest run --locked -p a -p b",
                FEW_CRATES,
            ),
            (
                "nextest, four crates every way",
                "cargo nextest run --locked --package=a -p b --package c -p d",
                HEAVY,
            ),
            (
                "nextest, workspace",
                "cargo nextest run --locked --workspace",
                HEAVY,
            ),
            ("nextest, no crate", "cargo nextest run --locked", HEAVY),
            (
                "test, three crates",
                "cargo test --locked -p a -p b -p c",
                FEW_CRATES,
            ),
            (
                "clippy, one crate",
                "cargo clippy --locked -p a -- -D warnings",
                ONE_CRATE,
            ),
            (
                "clippy, a -p after -- is clippy's",
                "cargo clippy --locked -p a -- -p b -p c",
                ONE_CRATE,
            ),
            (
                "a Tauri crate",
                "cargo test --locked --manifest-path app/src-tauri/Cargo.toml",
                FEW_CRATES,
            ),
            (
                "a Tauri crate, inline",
                "cargo check --locked --manifest-path=app/src-tauri/Cargo.toml",
                FEW_CRATES,
            ),
            ("build, one crate", "cargo build --locked -p a", ONE_CRATE),
            (
                "one crate, attached",
                "cargo check --locked -pfoo",
                ONE_CRATE,
            ),
            (
                "two crates, attached",
                "cargo check --locked -pfoo -pbar",
                FEW_CRATES,
            ),
            (
                "doc, workspace and a crate",
                "cargo doc --locked -p a --workspace",
                HEAVY,
            ),
            (
                "a filter does not lower it",
                "cargo nextest run --locked -E test(x)",
                HEAVY,
            ),
            ("ci-job", "cargo xtask ci-job lint", HEAVY),
            ("vitest", "vitest app run src/x.test.ts", ONE_CRATE),
            ("playwright", "playwright test", FEW_CRATES),
            ("empty", "", HEAVY),
            ("unknown program", "make all", HEAVY),
            ("unknown cargo subcommand", "cargo run --locked -p a", HEAVY),
        ];
        for (case, words, want) in cases {
            assert_eq!(weight_of(&argv(words)), want, "{case}: {words}");
        }
    }

    #[test]
    fn the_live_weight_counts_each_lock_not_taken_here_as_foreign() {
        let cases: [(&str, &[u32], u32, u32); 6] = [
            ("nothing live", &[], 0, 0),
            ("own runs only", &[6, 2], 2, 8),
            ("a route-2 lock beside one run", &[2], 2, 2 + FOREIGN),
            ("a slot a restart left, no own run", &[], 1, FOREIGN),
            ("two foreign locks", &[1], 3, 1 + 2 * FOREIGN),
            ("a count below the own runs adds nothing", &[6, 6], 1, 12),
        ];
        for (case, own, counted, want) in cases {
            assert_eq!(live_weight(own, counted), want, "{case}");
        }
    }

    #[test]
    fn the_weights_are_one_two_four_and_six() {
        assert_eq!([LIGHT, ONE_CRATE, FEW_CRATES, HEAVY], [1, 2, 4, 6]);
    }
}

//! Fresh-install end-to-end proof: a fresh install writes only under
//! `app_data_dir`, because `hylla-config` is INV-010's sole path authority.
//!
//! Drives the REAL `hylla` binary three times — `config show`, `ingest`, and
//! `data migrate` — with an isolated `HOME` + explicit `HYLLA_DATA_DIR`
//! (both tempdirs), a `cwd` that is neither of those, and NO `--config`
//! file. Every path the CLI prints/creates is asserted to fall under the
//! resolved data root, and a recursive directory snapshot of `cwd` (and of
//! `HOME` outside the resolved data root) taken before/after each command is
//! asserted equal — a truly empty dir-diff, not just "the expected files
//! exist" — so any accidental cwd-relative or `$HOME`-relative write (the
//! exact class of bug §14.3 exists to kill: the legacy cwd-relative
//! `.hylla/db.sqlite3` default, Tauri's `open_in_memory()`) fails the test
//! loudly instead of silently passing because the *expected* files happened
//! to also be present.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// Runs the real `hylla` binary with `args`, the given `env` vars (on top of
/// a minimal inherited environment — no ambient `HYLLA_*`/`HOME` leaking
/// in), and `cwd`. Panics with full stdout/stderr on a non-zero exit so a
/// failure is immediately diagnosable.
fn run_hylla(cwd: &Path, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hylla"));
    cmd.current_dir(cwd).args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let output = cmd.output().expect("spawn hylla");
    assert!(
        output.status.success(),
        "`hylla {}` failed: stdout={} stderr={}",
        args.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Parses `--json` stdout into a [`Value`].
fn json_stdout(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not valid JSON: {}: {e}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

/// A recursive snapshot of every file/dir under `root`: path relative to
/// `root` (root itself excluded) mapped to its CONTENT, `None` for a
/// directory. Used as a before/after dir-diff: an empty diff means literally
/// nothing changed under `root` — no new file, no new (even empty) directory,
/// and no in-place rewrite of a file that was already there. Content is the
/// load-bearing half: an overwrite changes no directory listing, so a
/// name-only diff would call a clobbered pre-existing file untouched.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            let content = (!is_dir).then(|| {
                std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
            });
            out.insert(
                path.strip_prefix(root)
                    .expect("walked path is under root")
                    .to_path_buf(),
                content,
            );
            if is_dir {
                walk(&path, root, out);
            }
        }
    }
    walk(root, root, &mut out);
    out
}

/// Leaf-keyed (`section.key` → value) view of a flat declaration emitted by
/// [`hylla_test_support::embed_content_declaration`]. Keyed, never substring:
/// `connect_timeout_ms = 5000` contains `timeout_ms = `, so a substring test
/// cannot tell one leaf from another.
fn declared_leaves(declaration: &str) -> BTreeMap<String, String> {
    let mut section = String::new();
    let mut out = BTreeMap::new();
    for line in declaration.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_owned();
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("`key = value` expected, got {line:?}"));
        out.insert(
            format!("{section}.{}", key.trim()),
            value.trim().trim_matches('"').to_owned(),
        );
    }
    out
}

/// `HYLLA_MODELS__EMBED_CONTENT__MODEL` → `models.embed_content.model`; `None`
/// for a var that declares no nested leaf (`HOME`, `HYLLA_DATA_DIR`).
fn leaf_key(var: &str) -> Option<String> {
    let rest = var.strip_prefix("HYLLA_")?;
    rest.contains("__")
        .then(|| rest.to_lowercase().replace("__", "."))
}

/// `hylla config show`, `hylla ingest`, and `hylla data migrate` — driven
/// against an isolated fresh `HOME`/`HYLLA_DATA_DIR`, a `cwd` that is
/// neither — write ONLY under the resolved `HYLLA_DATA_DIR`; `cwd` and the
/// rest of `HOME` have a byte-for-byte-empty directory diff across the
/// whole run (except the legacy `.hylla/` fixture this test itself plants
/// for `data migrate` to consume, which must also stay unchanged — the
/// migration copies, it never moves).
#[test]
fn fresh_install_writes_only_under_data_dir_and_leaves_cwd_untouched() {
    let home = tempfile::tempdir().expect("home tempdir");
    let data_root = tempfile::tempdir().expect("data-dir tempdir");
    let data_dir = data_root.path().join("hylla-state");
    let workdir = tempfile::tempdir().expect("cwd tempdir");

    // Declared through the ENVIRONMENT, never a `--config` file: a fresh
    // install has none, and that absence is half of what this test proves.
    // Ingest DIALS the declared route, so it is bound live in this process and
    // echoes one vector per posted input; it writes nothing to disk, leaving
    // every dir-diff below untouched.
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );
    let embed_dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let embed_cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    // The language server's toolchain keeps its own state under CARGO_HOME
    // (cargo's global cache), which is the toolchain's, not Hylla's. Ambient,
    // it is decided by whichever cargo launched this test: a rustup proxy
    // injects the REAL `~/.cargo`, Homebrew's injects nothing and cargo falls
    // back to `$HOME/.cargo`. Declared here, outside HOME, cwd and the data
    // dir, so the HOME diff below judges Hylla alone and no run touches the
    // real cache.
    let toolchain_home = tempfile::tempdir().expect("toolchain home tempdir");
    // Same principle for rustup, which the server's `cargo` calls reach: unset,
    // it resolves `$HOME/.rustup` under the fake HOME. It must be the REAL one,
    // never a temp dir — an empty rustup home holds no toolchain, so a rustup
    // proxied `rust-analyzer` cannot start and ingest refuses.
    let rustup_home: PathBuf = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".rustup")))
        .expect("RUSTUP_HOME or HOME names the real rustup home");
    let env: Vec<(&str, &str)> = vec![
        ("HOME", home.path().to_str().expect("utf8 home tempdir")),
        (
            "CARGO_HOME",
            toolchain_home
                .path()
                .to_str()
                .expect("utf8 toolchain home tempdir"),
        ),
        (
            "RUSTUP_HOME",
            rustup_home.to_str().expect("utf8 rustup home"),
        ),
        (
            "HYLLA_DATA_DIR",
            data_dir.to_str().expect("utf8 data-dir tempdir"),
        ),
        (
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/text-embedding-fixture",
        ),
        ("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", &embed_dim),
        ("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", &embed_cap),
        ("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0"),
        ("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base"),
        ("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split"),
        ("HYLLA_PROVIDERS__FIXTURE__BASE_URL", &embed_base_url),
        ("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none"),
        ("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000"),
        ("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000"),
    ];

    // The env pairs above and the shared emitter must declare the SAME thing.
    // A fresh install has no `--config` file, so this test cannot consume the
    // emitter's TOML — it consumes its VALUES instead, keyed and total in both
    // directions, so a widened dimension, a swapped model or an added leaf on
    // the shared side fails here instead of drifting silently.
    assert_eq!(
        declared_leaves(&hylla_test_support::embed_content_declaration(
            &embed_base_url
        )),
        env.iter()
            .filter_map(|(k, v)| leaf_key(k).map(|key| (key, (*v).to_owned())))
            .collect::<BTreeMap<_, _>>(),
        "env-declared fixture has drifted from hylla_test_support::embed_content_declaration"
    );

    let home_before = snapshot(home.path());
    let cwd_before = snapshot(workdir.path());

    // --- Step 1: `config show --json` — read-only, must create nothing.
    let show = run_hylla(workdir.path(), &env, &["--json", "config", "show"]);
    let report = json_stdout(&show);
    assert_eq!(report["kind"], "Config");
    let root = report["root"].as_str().expect("root is a string");
    assert_eq!(
        root,
        data_dir.to_str().unwrap(),
        "explicit HYLLA_DATA_DIR is used verbatim as the root"
    );
    for key in ["corpus_db", "settings_db", "blobs"] {
        let p = report[key]
            .as_str()
            .unwrap_or_else(|| panic!("{key} is a string"));
        assert!(
            Path::new(p).starts_with(&data_dir),
            "{key} = {p} must be under the resolved data dir {}",
            data_dir.display()
        );
    }
    assert_eq!(
        snapshot(home.path()),
        home_before,
        "`config show` must not create anything under HOME"
    );
    assert_eq!(
        snapshot(workdir.path()),
        cwd_before,
        "`config show` must not create anything under cwd"
    );

    // --- Step 2: `ingest` a tiny real fixture repo — the on-disk-writing
    // step. Fixture lives under a throwaway dir OUTSIDE both HOME and cwd so
    // its presence can't mask a cwd/HOME write.
    let fixture_root = tempfile::tempdir().expect("fixture tempdir");
    let repo_dir = fixture_root.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("create fixture repo dir");
    hylla_test_support::fixtures::write_rust_crate(
        &repo_dir,
        "pub fn freshinstalltarget() -> u32 {\n    7\n}\n",
    );

    run_hylla(
        workdir.path(),
        &env,
        &[
            "--json",
            "ingest",
            "repo",
            repo_dir.to_str().unwrap(),
            // The tier this step always ran, now named. The subject here is
            // WHERE bytes land, so the narrowest tier that still writes a
            // corpus and blobs keeps the environment-only declaration above
            // sufficient.
            "--mode",
            "embeddings",
            "--artifact-id",
            "github.com/hylla-io/fresh-install-e2e-fixture",
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ],
    );

    // The corpus db now physically exists, exactly where `config show`
    // reported, and nowhere else.
    let corpus_db = data_dir.join("hylla.db");
    assert!(
        corpus_db.is_file(),
        "expected corpus db at {}",
        corpus_db.display()
    );
    assert_eq!(
        snapshot(home.path()),
        home_before,
        "`ingest` must not create anything under HOME outside HYLLA_DATA_DIR"
    );
    assert_eq!(
        snapshot(workdir.path()),
        cwd_before,
        "`ingest` must not create anything under cwd"
    );
    // Every entry newly created under data_root during ingest is under
    // data_dir specifically (data_root is data_dir's own parent tempdir, so
    // this also catches a sibling-of-data_dir write).
    let data_root_entries = snapshot(data_root.path());
    for entry in data_root_entries.keys() {
        assert!(
            entry.starts_with("hylla-state"),
            "unexpected path created outside HYLLA_DATA_DIR: {}",
            entry.display()
        );
    }

    // --- Step 3: `data migrate` — plant a legacy `./.hylla/db.sqlite3` +
    // blob in `workdir`, migrate it into HYLLA_DATA_DIR, and prove `workdir`
    // is byte-identical before/after (source left intact, nothing new).
    let legacy_dir = workdir.path().join(".hylla");
    std::fs::create_dir_all(legacy_dir.join("blobs")).expect("create legacy dirs");
    std::fs::write(legacy_dir.join("db.sqlite3"), b"legacy-corpus-payload")
        .expect("write legacy db");
    std::fs::write(legacy_dir.join("blobs").join("aaaa"), b"legacy-blob")
        .expect("write legacy blob");

    // Migration target must be empty for `data migrate` to proceed: point a
    // FRESH `HYLLA_DATA_DIR` at it (the ingest-populated one already has a
    // corpus db, which `data migrate` correctly refuses to clobber).
    let migrate_data_root = tempfile::tempdir().expect("migrate data-dir tempdir");
    let migrate_data_dir = migrate_data_root.path().join("migrated-state");
    let migrate_env: Vec<(&str, &str)> = vec![
        ("HOME", home.path().to_str().unwrap()),
        (
            "HYLLA_DATA_DIR",
            migrate_data_dir.to_str().expect("utf8 migrate data-dir"),
        ),
    ];

    let workdir_before_migrate = snapshot(workdir.path());
    let migrate = run_hylla(workdir.path(), &migrate_env, &["--json", "data", "migrate"]);
    let migrate_report = json_stdout(&migrate);
    assert_eq!(migrate_report["kind"], "Migrate");
    let migrated_to = migrate_report["corpus_db_to"]
        .as_str()
        .expect("corpus_db_to is a string");
    assert!(
        Path::new(migrated_to).starts_with(&migrate_data_dir),
        "migrated corpus db {migrated_to} must land under HYLLA_DATA_DIR {}",
        migrate_data_dir.display()
    );
    assert_eq!(
        std::fs::read(migrated_to).expect("read migrated corpus db"),
        b"legacy-corpus-payload"
    );
    assert_eq!(
        std::fs::read(migrate_data_dir.join("blobs").join("aaaa")).expect("read migrated blob"),
        b"legacy-blob"
    );

    // `workdir` (the legacy source) is byte-for-byte unchanged: migration
    // copies, never moves, and creates nothing new alongside the source.
    assert_eq!(
        snapshot(workdir.path()),
        workdir_before_migrate,
        "`data migrate` must leave cwd's directory listing unchanged (copy, not move; \
         and it must not scribble anything else into cwd)"
    );
    assert_eq!(
        std::fs::read(legacy_dir.join("db.sqlite3")).unwrap(),
        b"legacy-corpus-payload",
        "legacy source db must be byte-identical after migration"
    );
    assert_eq!(
        snapshot(home.path()),
        home_before,
        "`data migrate` must not create anything under HOME outside HYLLA_DATA_DIR"
    );
}

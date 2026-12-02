//! Source guard, not Rust name resolution. Walk every serve*.rs file and the
//! common/settings_rows helper trees. Reject the token sequence Command :: new
//! (, including qualified paths and whitespace/comments between tokens.
//!
//! Strings (normal/raw/byte), chars, line comments and nested block comments do
//! not count as code. Aliased or renamed Command imports, type aliases, macros
//! that assemble identifiers, Default, and factories outside these trees are
//! outside this grammar. Character skipping covers single-byte and escaped
//! characters, not unescaped multibyte chars; identifiers are ASCII only. It
//! does not prove data-flow or prevent later env edits. The sole constructor
//! file is checked separately by the poison regression.

use std::path::Path;

mod settings_rows;

#[test]
fn poison_is_inherited_only_by_the_probe_process() {
    let root = tempfile::tempdir().expect("poison sandbox");
    let forbidden = root.path().join("must-not-exist");
    let output = settings_rows::fixture_command(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "inspect_inherited_poison_without_opening_storage",
            "--nocapture",
        ])
        .env("FIXTURE_POISON_PROBE", "1")
        .env("HYLLA_DATA_DIR", &forbidden)
        .env("HYLLA_STORAGE__DB_PATH", forbidden.join("corpus.db"))
        .env("HYLLA_GDD__WAL_DIR", forbidden.join("wal"))
        .env("HYLLA_WORK__LIMITS__BODY_MAX_CHARS", "50000")
        .env("HYLLA_FUTURE_UNKNOWN_SETTING", "poison")
        .env("FIXTURE_DUMMY_CREDENTIAL", "not-a-secret")
        .output()
        .expect("run isolated inheritance probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.lines().any(|line| line == "running 1 test"));
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
    );
    assert!(
        !forbidden.exists(),
        "probe must never open poisoned storage"
    );
}

#[test]
fn inspect_inherited_poison_without_opening_storage() {
    if std::env::var_os("FIXTURE_POISON_PROBE").is_none() {
        return;
    }
    let executable = std::env::current_exe().expect("test binary");
    let mut command = settings_rows::fixture_command(&executable);
    assert_eq!(command.get_program(), executable.as_os_str());
    let inherited: Vec<_> = std::env::vars_os()
        .filter(|(key, _)| key.as_encoded_bytes().starts_with(b"HYLLA_"))
        .collect();
    assert_eq!(
        inherited.len(),
        5,
        "probe must receive every poison declaration"
    );
    for (key, _) in &inherited {
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == key && value.is_none()),
            "inherited Hylla key must be removed: {key:?}"
        );
    }
    for key in ["PATH", "FIXTURE_DUMMY_CREDENTIAL"] {
        assert!(
            std::env::var_os(key).is_some(),
            "positive inheritance control: {key}"
        );
        assert!(
            !command.get_envs().any(|(name, _)| name == key),
            "non-Hylla environment must remain inherited: {key}"
        );
    }
    command.env("HYLLA_WORK__LIMITS__BODY_MAX_CHARS", "123");
    assert!(
        command
            .get_envs()
            .any(|(key, value)| key == "HYLLA_WORK__LIMITS__BODY_MAX_CHARS"
                && value == Some(std::ffi::OsStr::new("123")))
    );
    let data = tempfile::tempdir().expect("explicit fixture root");
    let command = settings_rows::hylla(data.path());
    for (key, _) in &inherited {
        if key == "HYLLA_DATA_DIR" {
            continue;
        }
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == key && value.is_none()),
            "settings child must remove inherited declaration: {key:?}"
        );
    }
    assert!(
        command
            .get_envs()
            .any(|(key, value)| key == "HYLLA_DATA_DIR" && value == Some(data.path().as_os_str()))
    );
}

fn tokens(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            assert_eq!(depth, 0, "unclosed block comment");
        } else if (bytes[i] == b'r' || bytes[i..].starts_with(b"br")) && {
            let mut end = i + if bytes[i] == b'b' { 2 } else { 1 };
            while bytes.get(end) == Some(&b'#') {
                end += 1;
            }
            bytes.get(end) == Some(&b'"')
        } {
            i += if bytes[i] == b'b' { 2 } else { 1 };
            let hashes_start = i;
            while bytes.get(i) == Some(&b'#') {
                i += 1;
            }
            let hashes = i - hashes_start;
            i += 1;
            loop {
                assert!(i < bytes.len(), "unclosed raw string");
                if bytes[i] == b'"'
                    && bytes.get(i + 1..i + 1 + hashes)
                        == Some(&bytes[hashes_start..hashes_start + hashes])
                {
                    i += 1 + hashes;
                    break;
                }
                i += 1;
            }
        } else if bytes[i] == b'"'
            || (bytes[i] == b'\''
                && (bytes.get(i + 2) == Some(&b'\'') || bytes.get(i + 1) == Some(&b'\\')))
        {
            let quote = bytes[i];
            i += 1;
            loop {
                assert!(i < bytes.len(), "unclosed quoted literal");
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(source[start..i].to_owned());
        } else {
            if !bytes[i].is_ascii_whitespace() {
                out.push(char::from(bytes[i]).to_string());
            }
            i += 1;
        }
    }
    out
}

fn direct_constructors(source: &str) -> usize {
    tokens(source)
        .windows(5)
        .filter(|window| window == &["Command", ":", ":", "new", "("])
        .count()
}

fn check_tree(path: &Path, failures: &mut Vec<String>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("fixture directory") {
            check_tree(&entry.expect("fixture entry").path(), failures);
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        let source = std::fs::read_to_string(path).expect("fixture source");
        if path.ends_with("settings_rows/mod.rs") {
            assert_eq!(
                direct_constructors(&source),
                1,
                "one owning constructor only"
            );
            return;
        }
        if direct_constructors(&source) != 0 {
            failures.push(path.display().to_string());
        }
    }
}

#[test]
fn serve_children_use_the_shared_hermetic_command() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut failures = Vec::new();
    for dir in [root.clone(), root.join("it")] {
        for entry in std::fs::read_dir(&dir).expect("tests directory") {
            let path = entry.expect("test entry").path();
            let name = path.file_name().expect("file name").to_string_lossy();
            if name.starts_with("serve") || name == "common" || name == "settings_rows" {
                check_tree(&path, &mut failures);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "use settings_rows::fixture_command: {failures:?}"
    );
}

#[test]
fn recognizer_reads_code_not_quoted_examples() {
    for source in [
        "Command::new(binary)",
        "std :: process :: Command /* reason */ :: new\n (binary)",
        "::std::process::Command::new(binary)",
        "Command /* outer /* nested */ comment */ ::new(binary)",
    ] {
        assert_eq!(direct_constructors(source), 1, "{source}");
    }
    for source in [
        "// Command::new(binary)\nfixture_command(binary)",
        "/* Command::new(binary) */ fixture_command(binary)",
        "\"Command::new(binary)\"",
        "r###\"Command::new(binary)\"###",
        "br#\"Command::new(binary)\"#",
        "let example = br#\"quoted \"Command::new(binary)\" text\"#;",
        "let example = br###\"quoted \"Command::new(binary)\" text\"###;",
        "CommandFactory::new(binary)",
        "Command::newer(binary)",
        "Command::new_field",
        "let quote = '\"'; fixture_command(binary)",
    ] {
        assert_eq!(direct_constructors(source), 0, "{source}");
    }
    assert_eq!(direct_constructors("Command::new(a); Command::new(b)"), 2);
}

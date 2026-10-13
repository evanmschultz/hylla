//! `hylla settings import-toml` through the real binary: an old
//! `desktop-settings.toml` holding every setting it could hold moves into
//! settings.db exactly, the file is kept under a new name, a second run says it
//! is done, and every refusal names its keys and writes nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Output;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;
use serde_json::{Value, json};

mod settings_rows;

use settings_rows::hylla;

/// The fixture: one value for every key a retired file could hold.
const FIXTURE: &str = include_str!("fixtures/desktop-settings.retired.toml");

/// A secret where a name belongs. No refusal may repeat it.
const SECRET: &str = "sk-live-9f8e7d6c5b4a3f2e";

struct Root {
    _dir: tempfile::TempDir,
    data: PathBuf,
}

impl Root {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).expect("data dir");
        Self { _dir: dir, data }
    }

    fn file(&self) -> PathBuf {
        self.data.join("desktop-settings.toml")
    }

    fn imported(&self) -> PathBuf {
        self.data.join("desktop-settings.toml.imported")
    }

    /// The fixture with its paths under this root, then `extra`.
    fn write(&self, extra: &str) -> String {
        let text = format!(
            "{}{extra}",
            FIXTURE.replace("@ROOT@", self.data.to_str().expect("utf8"))
        );
        std::fs::write(self.file(), &text).expect("write the old file");
        text
    }

    fn import(&self, file: &Path) -> Output {
        hylla(&self.data)
            .args(["--json", "settings", "import-toml"])
            .arg(file)
            .output()
            .expect("run hylla settings import-toml")
    }

    fn settings_db(&self) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(self.data.join("settings.db")).expect("utf8")
    }

    /// Every row and its value; empty when no settings.db exists.
    async fn rows(&self) -> Vec<(String, Value)> {
        if !self.settings_db().is_file() {
            return Vec::new();
        }
        SettingsDb::open(&self.settings_db())
            .await
            .expect("open settings.db")
            .setting_list(None)
            .await
            .expect("list rows")
            .items
            .into_iter()
            .map(|e| (e.key, e.value))
            .collect()
    }
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not json ({e}): {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn placed(text: &str) -> hylla_config::RetiredDeclarations {
    hylla_config::place_retired_declarations(camino::Utf8Path::new("/fixture.toml"), text)
        .expect("the fixture is TOML")
}

/// The fixture covers every key a retired file can move: each field of each
/// registered setting, and each field of a model and of a provider row. A key
/// added to any of them later fails here until the fixture holds it too.
#[test]
fn the_fixture_holds_every_key_a_retired_file_could_hold() {
    let found = placed(FIXTURE);
    assert_eq!(found.unplaced, Vec::<String>::new());
    let held: BTreeSet<String> = found.moves.iter().flat_map(|m| m.keys.clone()).collect();
    let mut every: BTreeSet<String> = hylla_config::COMPONENTS
        .iter()
        .flat_map(|c| c.fields.iter().map(move |f| format!("{}.{f}", c.key)))
        .collect();
    every.extend(
        hylla_config::models::MODEL_ENTRY_LEAF_FIELDS
            .iter()
            .map(|f| format!("models.embed_content.{f}")),
    );
    every.extend(
        hylla_config::providers::PROVIDER_SETTING_FIELDS
            .iter()
            .map(|f| format!("providers.fixture.{f}")),
    );
    let missing: Vec<&String> = every.difference(&held).collect();
    assert!(missing.is_empty(), "the fixture lacks {missing:?}");
}

/// Every value lands in the row the launch refusal names, exactly as the file
/// declared it; the file is kept, renamed, byte for byte; and a second run,
/// on either name, says it is done and writes nothing.
#[tokio::test]
async fn every_value_moves_once_and_the_file_is_kept_renamed() {
    let root = Root::new();
    let text = root.write("");

    let out = root.import(&root.file());
    assert!(out.status.success(), "{}", said(&out));
    let report = json_of(&out);
    assert_eq!(report["action"], "imported", "{report}");
    let found = placed(&text);
    let rows = report["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), found.moves.len(), "{report}");

    let stored: std::collections::BTreeMap<String, Value> = root.rows().await.into_iter().collect();
    for moved in &found.moves {
        let row = stored
            .get(&moved.row)
            .unwrap_or_else(|| panic!("no {} row in settings.db", moved.row));
        for (field, value) in moved.value.as_object().expect("a row is an object") {
            assert_eq!(
                row.get(field),
                Some(value),
                "{}.{field} is not what the file declared: {row}",
                moved.row
            );
        }
        let reported = rows
            .iter()
            .find(|r| r["row"] == json!(moved.row))
            .unwrap_or_else(|| panic!("{} not reported: {report}", moved.row));
        assert_eq!(&reported["stored"], row, "{}", moved.row);
        assert_eq!(reported["keys"], json!(moved.keys), "{}", moved.row);
    }

    assert!(!root.file().exists(), "the old file is still in place");
    assert_eq!(
        std::fs::read_to_string(root.imported()).expect("the kept file"),
        text
    );

    let before = root.rows().await;
    for again in [root.file(), root.imported()] {
        let out = root.import(&again);
        assert!(out.status.success(), "{}", said(&out));
        let report = json_of(&out);
        assert_eq!(report["action"], "already_imported", "{report}");
        assert_eq!(
            report["imported"],
            json!(root.imported().to_str().expect("utf8")),
            "{report}"
        );
    }
    assert_eq!(root.rows().await, before, "a second run wrote");
    assert!(root.imported().is_file() && !root.file().exists());
}

/// Asserts `out` is the typed refusal naming exactly `keys`, and that nothing
/// was written: no settings.db minted, and the old file left in place.
async fn refused_naming(root: &Root, out: &Output, keys: &[&str]) -> Value {
    assert!(!out.status.success(), "must refuse: {}", said(out));
    let failure = json_of(out);
    assert_eq!(
        failure["error"]["type"], "settings_import_refused",
        "{failure}"
    );
    let named: BTreeSet<String> = failure["error"]["offenders"]
        .as_array()
        .expect("offenders")
        .iter()
        .flat_map(|o| {
            o["keys"]
                .as_array()
                .expect("keys")
                .iter()
                .map(|k| k.as_str().expect("key").to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    for key in keys {
        assert!(named.contains(*key), "{key} not named: {failure}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(key),
            "{key} not on stderr"
        );
    }
    assert!(
        root.rows().await.is_empty(),
        "a refused import wrote settings.db"
    );
    assert!(root.file().is_file() && !root.imported().exists());
    failure
}

/// A key no setting holds now refuses the whole import, every such key named
/// at once: the pairing keys an older build shipped live in Settings > Pairing.
#[tokio::test]
async fn a_key_no_setting_holds_refuses_the_whole_import_naming_each() {
    let root = Root::new();
    let extra = "log = \"debug\"\n[remote_terminal]\nreplay_ring_bytes = 262144\n";
    // A top-level key must come before every table, so the extra lines go first.
    let text = format!(
        "{extra}{}",
        FIXTURE.replace("@ROOT@", root.data.to_str().expect("utf8"))
    );
    std::fs::write(root.file(), text).expect("write");
    let out = root.import(&root.file());
    refused_naming(&root, &out, &["log", "remote_terminal.replay_ring_bytes"]).await;
}

/// A value its setting refuses stops the import, each one named with why,
/// even when they sit in different settings.
#[tokio::test]
async fn a_value_its_setting_refuses_stops_the_import_naming_each() {
    let root = Root::new();
    let text = FIXTURE
        .replace("@ROOT@", root.data.to_str().expect("utf8"))
        .replace("max_chars = 3000", "max_chars = 0")
        .replace(
            "reasoning_effort = \"low\"",
            "reasoning_effort = \"loudest\"",
        );
    std::fs::write(root.file(), text).expect("write");
    let out = root.import(&root.file());
    let failure = refused_naming(
        &root,
        &out,
        &[
            "ingest.split.max_chars",
            "models.embed_content.reasoning_effort",
        ],
    )
    .await;
    let rows: BTreeSet<&str> = failure["error"]["offenders"]
        .as_array()
        .expect("offenders")
        .iter()
        .filter_map(|o| o["row"].as_str())
        .collect();
    assert_eq!(
        rows,
        BTreeSet::from(["ingest.split", "models.embed_content"]),
        "{failure}"
    );
}

/// A secret where a name, a number or a word belongs, or under a key no
/// setting holds, is refused, and no refusal repeats it: each key is named,
/// never the value. Each reader that quotes what it refuses is reached: the
/// row's own type check, and a validator naming the bad token.
#[tokio::test]
async fn a_secret_in_the_file_is_refused_and_never_repeated() {
    let root = Root::new();
    let text = FIXTURE
        .replace("@ROOT@", root.data.to_str().expect("utf8"))
        .replace("timeout_ms = 30000", &format!("timeout_ms = \"{SECRET}\""))
        .replace(
            "reasoning_effort = \"low\"",
            &format!("reasoning_effort = \"{SECRET}\""),
        )
        .replace(
            "token_env_var = \"HYLLA_NTFY_TOKEN\"",
            &format!("token_env_var = \"HYLLA_NTFY_TOKEN\"\napi_key = \"{SECRET}\""),
        );
    std::fs::write(root.file(), text).expect("write");
    let out = root.import(&root.file());
    refused_naming(
        &root,
        &out,
        &[
            "providers.fixture.timeout_ms",
            "models.embed_content.reasoning_effort",
            "notify.api_key",
        ],
    )
    .await;
    assert!(
        !said(&out).contains(SECRET),
        "the secret was repeated: {}",
        said(&out)
    );
}

/// The file must be the one in the data folder this command writes to: one
/// from another app's folder is refused, naming the command for its own.
#[tokio::test]
async fn a_file_from_another_data_folder_is_refused_naming_its_own_command() {
    let root = Root::new();
    let other = Root::new();
    other.write("");
    let out = root.import(&other.file());
    assert!(!out.status.success(), "{}", said(&out));
    let text = said(&out);
    let folder = other
        .data
        .canonicalize()
        .expect("canonical")
        .to_str()
        .expect("utf8")
        .to_owned();
    assert!(
        text.contains(&format!(
            "HYLLA_DATA_DIR='{folder}' hylla settings import-toml"
        )),
        "{text}"
    );
    assert!(root.rows().await.is_empty() && other.rows().await.is_empty());
    assert!(other.file().is_file());
}

/// What a run cannot import, it names, and writes nothing: no file, a file
/// that is not TOML, or one whose `.imported` name is taken.
#[tokio::test]
async fn nothing_is_written_for_a_missing_file_bad_toml_or_a_taken_name() {
    let root = Root::new();
    let out = root.import(&root.file());
    assert!(
        !out.status.success() && said(&out).contains("there is no file at"),
        "{}",
        said(&out)
    );

    std::fs::write(root.file(), "[editor\nfont = ").expect("write");
    let out = root.import(&root.file());
    assert!(
        !out.status.success() && said(&out).contains("is not valid TOML"),
        "{}",
        said(&out)
    );

    root.write("");
    std::fs::write(root.imported(), "kept from before").expect("write");
    let out = root.import(&root.file());
    assert!(
        !out.status.success() && said(&out).contains("is already there"),
        "{}",
        said(&out)
    );
    assert_eq!(
        std::fs::read_to_string(root.imported()).expect("read"),
        "kept from before"
    );
    assert!(root.rows().await.is_empty() && root.file().is_file());
}

/// `--help` names both apps' folders, so the right one is changed.
#[test]
fn help_names_the_command_for_hylla_and_for_hylla_dev() {
    let root = Root::new();
    let out = hylla(&root.data)
        .args(["settings", "import-toml", "--help"])
        .output()
        .expect("run help");
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    for want in [
        "HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app\"",
        "HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app-dev\"",
        "desktop-settings.toml.imported",
    ] {
        assert!(text.contains(want), "{want:?} missing from:\n{text}");
    }
}

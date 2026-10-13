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

    /// Where a refusal puts the phone link the file's values make.
    fn proposal(&self) -> PathBuf {
        self.data.join("desktop-settings.phone_link.json")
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
/// at once, a `[remote_terminal]` key the phone link never held among them.
#[tokio::test]
async fn a_key_no_setting_holds_refuses_the_whole_import_naming_each() {
    let root = Root::new();
    let extra = "log = \"debug\"\n[remote_terminal]\nno_such_key = 1\n";
    // A top-level key must come before every table, so the extra lines go first.
    let text = format!(
        "{extra}{}",
        FIXTURE.replace("@ROOT@", root.data.to_str().expect("utf8"))
    );
    std::fs::write(root.file(), text).expect("write");
    let out = root.import(&root.file());
    let failure = refused_naming(&root, &out, &["log", "remote_terminal.no_such_key"]).await;
    for offender in failure["error"]["offenders"].as_array().expect("offenders") {
        assert_eq!(
            offender["reason"], "No setting holds this now. Delete its line.",
            "{failure}"
        );
    }
}

/// The old shipped `[remote_terminal]` table, every key the phone link holds
/// now, written as the old file wrote it (comma-separated strings where it
/// used them), each value taken from `link`; `bind` only when `link` is on.
fn remote_terminal_block(link: &Value) -> String {
    let mut text = String::from("[remote_terminal]\n");
    for (key, fields) in hylla_config::remote_terminal_fields() {
        let name = key.strip_prefix("remote_terminal.").expect("in the table");
        let value = link
            .pointer(fields[fields.len() - 1])
            .unwrap_or_else(|| panic!("{key}"));
        let line = match name {
            "bind" if link["enabled"] == json!(true) => format!("bind = {value}"),
            "bind" => continue,
            "origins" | "osc_selectors" => {
                let joined: Vec<String> = value
                    .as_array()
                    .expect("a list")
                    .iter()
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                    .collect();
                format!("{name} = {:?}", joined.join(","))
            }
            _ => format!("{name} = {value}"),
        };
        text.push_str(&line);
        text.push('\n');
    }
    text
}

fn shipped_link() -> Value {
    serde_json::to_value(hylla_settings::shipped_phone_link().expect("the seed parses"))
        .expect("json")
}

/// `settings.db` as the desktop app leaves it: the phone link seeded, and
/// `link` saved over it when one is given.
async fn app_settings_db(root: &Root, link: Option<&Value>) {
    let db = SettingsDb::open(&root.settings_db()).await.expect("open");
    db.seed_default_phone_link().await.expect("seed the link");
    if let Some(link) = link {
        db.phone_link_set(&serde_json::from_value(link.clone()).expect("a link"))
            .await
            .expect("save the link");
    }
    drop(db);
}

/// Every byte of `settings.db` and its sidecars, and every row.
async fn snapshot(root: &Root) -> (Vec<(String, Vec<u8>)>, Vec<(String, Value)>) {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(&root.data)
        .expect("the data dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("settings.db"))
        })
        .map(|p| {
            (
                p.display().to_string(),
                std::fs::read(&p).expect("read the store"),
            )
        })
        .collect();
    files.sort();
    (files, root.rows().await)
}

/// The full old `[remote_terminal]` table, holding what the phone link holds
/// now, imports beside every other setting: each such key is listed as
/// already there, and nothing is written for it. Whether `settings.db` has the
/// seeded link already, or none yet (a launch would seed the shipped one), or
/// a link turned on at the address the file's `bind` names.
#[tokio::test]
async fn the_old_phone_link_table_equal_to_the_link_in_use_imports_listing_each_key() {
    let mut on = shipped_link();
    on["enabled"] = json!(true);
    on["listen"] = json!("100.64.0.1:4960");
    for (seeded, saved) in [(false, None), (true, None), (true, Some(on))] {
        let root = Root::new();
        if seeded {
            app_settings_db(&root, saved.as_ref()).await;
        }
        let held = saved.clone().unwrap_or_else(shipped_link);
        let block = remote_terminal_block(&held);
        root.write(&format!("\n{block}"));
        let link_before = root
            .rows()
            .await
            .into_iter()
            .find(|(k, _)| k == "phone_link");

        let out = root.import(&root.file());
        assert!(out.status.success(), "seeded {seeded}: {}", said(&out));
        let report = json_of(&out);
        let already: BTreeSet<String> = report["already_in_phone_link"]
            .as_array()
            .expect("listed")
            .iter()
            .map(|k| k.as_str().expect("a key").to_owned())
            .collect();
        let every: BTreeSet<String> = hylla_config::remote_terminal_fields()
            .map(|(k, _)| k)
            .filter(|k| saved.is_some() || k != "remote_terminal.bind")
            .collect();
        let want = if saved.is_some() { 25 } else { 24 };
        assert_eq!((already.len(), &already), (want, &every), "{report}");
        assert!(
            report["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .all(|r| r["row"] != "phone_link"),
            "{report}"
        );
        assert_eq!(
            root.rows()
                .await
                .into_iter()
                .find(|(k, _)| k == "phone_link"),
            link_before,
            "the import wrote the phone link"
        );
        assert!(root.imported().is_file() && !root.file().exists());
    }
}

/// One value that differs from the phone link in use stops the import before
/// anything is written, even beside every other setting: it names the key,
/// both values, and the one command that keeps the file's. That command,
/// run as written, makes the next import go through.
#[tokio::test]
async fn one_phone_link_value_that_differs_refuses_naming_both_and_the_command() {
    let root = Root::new();
    let mut held = shipped_link();
    held["enabled"] = json!(true);
    held["listen"] = json!("100.64.0.1:4960");
    held["commands"] = json!(["pty_open", "fs_read_file"]);
    app_settings_db(&root, Some(&held)).await;
    // Other rows the import would write, already in the store.
    settings_rows::settings_set(&root.data, "ingest.split", "{\"max_chars\": 1234}");
    let before = snapshot(&root).await;

    let mut file = held.clone();
    file["tuning"]["typing_hold_ms"] = json!(401);
    // The same commands in another order are the same allowlist, and so is
    // one the desktop always allowed beside the list.
    file["commands"] = json!(["fs_read_file", "pty_open", "pty_write"]);
    root.write(&format!("\n{}", remote_terminal_block(&file)));

    let out = root.import(&root.file());
    assert!(!out.status.success(), "must refuse: {}", said(&out));
    let failure = json_of(&out);
    let offenders = failure["error"]["offenders"].as_array().expect("offenders");
    assert_eq!(offenders.len(), 1, "{failure}");
    assert_eq!(
        (&offenders[0]["keys"], &offenders[0]["row"]),
        (
            &json!(["remote_terminal.typing_hold_ms"]),
            &json!("phone_link")
        ),
        "{failure}"
    );
    let reason = offenders[0]["reason"].as_str().expect("reason");
    assert!(
        reason.contains("phone_link tuning.typing_hold_ms holds 400; the file says 401."),
        "{reason}"
    );
    let command = failure["error"]["phone_link_command"]
        .as_str()
        .expect("the command")
        .to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&command) && stderr.contains("remote_terminal.typing_hold_ms"),
        "{stderr}"
    );
    assert_eq!(snapshot(&root).await, before, "a refused import wrote");
    assert!(root.file().is_file() && !root.imported().exists());

    let mut kept = held.clone();
    kept["tuning"]["typing_hold_ms"] = json!(401);
    keep_the_files_link(&root, &failure, &kept).await;
}

/// Runs the refusal's short command as written, checks the row it stores is
/// `kept`, and that the import then goes through.
async fn keep_the_files_link(root: &Root, failure: &Value, kept: &Value) {
    let command = failure["error"]["phone_link_command"]
        .as_str()
        .expect("the command");
    let proposal = failure["error"]["phone_link_file"]
        .as_str()
        .expect("the file");
    assert_eq!(Path::new(proposal), root.proposal().as_path());
    // `HYLLA_DATA_DIR='<root>' hylla settings set phone_link --file '<path>'`.
    let words: Vec<&str> = command.split('\'').skip(1).step_by(2).collect();
    let [dir, path] = words[..] else {
        panic!("not two quoted words: {command}")
    };
    assert!(
        command.starts_with("HYLLA_DATA_DIR='")
            && command.contains("' hylla settings set phone_link --file '"),
        "{command}"
    );
    assert_eq!((Path::new(dir), path), (root.data.as_path(), proposal));
    let text = std::fs::read_to_string(path).expect("the proposed link");
    assert!(text.lines().count() > 10, "not laid out to read: {text}");
    assert_eq!(
        &serde_json::from_str::<Value>(&text).expect("json"),
        kept,
        "the file must change only the differing values"
    );
    let out = hylla(Path::new(dir))
        .args(["settings", "set", "phone_link", "--file", path])
        .output()
        .expect("run hylla settings set --file");
    assert!(out.status.success(), "{}", said(&out));

    let out = root.import(&root.file());
    assert!(out.status.success(), "{}", said(&out));
    let stored: std::collections::BTreeMap<String, Value> = root.rows().await.into_iter().collect();
    assert_eq!(&stored["phone_link"], kept);
}

/// The old template, as the desktop wrote it into every data folder.
const OLD_TEMPLATE: &str = include_str!("fixtures/desktop-settings.old-template.toml");

/// The old shipped template, never edited, imports whatever the link holds:
/// each key is listed as already in the link or as an old default not
/// carried over, nothing refuses, and the link is not written. With the
/// seeded link, with none yet, and with one the person has since edited.
#[tokio::test]
async fn the_untouched_old_template_imports_listing_each_key_and_refuses_nothing() {
    let mut edited = shipped_link();
    edited["enabled"] = json!(true);
    edited["listen"] = json!("100.64.0.1:4960");
    edited["tuning"]["typing_hold_ms"] = json!(250);
    edited["commands"] = json!(["fs_read_file"]);
    for (seeded, saved) in [(false, None), (true, None), (true, Some(edited))] {
        let root = Root::new();
        if seeded {
            app_settings_db(&root, saved.as_ref()).await;
        }
        std::fs::write(root.file(), OLD_TEMPLATE).expect("write");
        let link_before = root
            .rows()
            .await
            .into_iter()
            .find(|(k, _)| k == "phone_link");

        let out = root.import(&root.file());
        assert!(out.status.success(), "seeded {seeded}: {}", said(&out));
        let report = json_of(&out);
        let listed = |field: &str| -> BTreeSet<String> {
            report[field]
                .as_array()
                .expect("listed")
                .iter()
                .map(|k| k.as_str().expect("a key").to_owned())
                .collect()
        };
        let (already, old) = (
            listed("already_in_phone_link"),
            listed("old_default_not_carried"),
        );
        assert!(already.is_disjoint(&old), "{report}");
        let every: BTreeSet<String> = hylla_config::remote_terminal_fields()
            .map(|(k, _)| k)
            .filter(|k| k != "remote_terminal.bind")
            .collect();
        assert_eq!(&already | &old, every, "{report}");
        // The ones the current link holds otherwise are the old defaults.
        for key in [
            "remote_terminal.commands",
            "remote_terminal.replay_ring_bytes",
        ] {
            assert!(old.contains(key), "{key}: {report}");
        }
        assert_eq!(
            old.contains("remote_terminal.typing_hold_ms"),
            saved.is_some(),
            "{report}"
        );
        assert_eq!(
            root.rows()
                .await
                .into_iter()
                .find(|(k, _)| k == "phone_link"),
            link_before,
            "the import wrote the phone link"
        );
        assert!(!root.proposal().exists(), "a proposal for nothing");
        assert!(root.imported().is_file() && !root.file().exists());
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(!text.is_empty());
    }
}

/// The old template with one value and its command list changed by hand:
/// those two refuse, each in a few short lines, the long list summarized with
/// where the whole of it is; every untouched key stays quiet; the proposed
/// link is written beside the file; and the short command keeps it.
#[tokio::test]
async fn a_hand_changed_old_template_refuses_in_short_lines_with_a_json_file() {
    let root = Root::new();
    app_settings_db(&root, None).await;
    let text = OLD_TEMPLATE
        .replace("typing_hold_ms = 400", "typing_hold_ms = 500")
        .replace("\"git_push\", ", "");
    assert_ne!(text, OLD_TEMPLATE);
    std::fs::write(root.file(), &text).expect("write");

    let out = hylla(&root.data)
        .args(["settings", "import-toml"])
        .arg(root.file())
        .output()
        .expect("run");
    assert!(!out.status.success(), "must refuse: {}", said(&out));
    let printed = String::from_utf8_lossy(&out.stderr).into_owned();
    eprintln!("--- as printed ---\n{printed}--- end ---");
    // A path is as long as the folder it is in; every other word is short.
    // The command names two paths, so only its line gets the room for both.
    let path = root.proposal().as_os_str().len();
    for line in printed.lines() {
        let room = if line.contains(" hylla settings set ") {
            80 + 2 * path
        } else {
            120 + path
        };
        assert!(
            line.chars().count() <= room,
            "a line of {} chars:\n{printed}",
            line.chars().count()
        );
    }
    for want in [
        "remote_terminal.typing_hold_ms\n  phone_link tuning.typing_hold_ms holds 400; the file says 500.",
        "remote_terminal.commands\n  phone_link commands holds none; the file says 115 entries: pty_open, \
         pty_write, pty_resize, … (full list in desktop-settings.phone_link.json).",
        "2. Run this:\n     HYLLA_DATA_DIR=",
        "hylla settings set phone_link --file ",
    ] {
        assert!(printed.contains(want), "missing {want:?} in:\n{printed}");
    }
    assert!(!printed.contains("replay_ring_bytes"), "{printed}");

    let out = root.import(&root.file());
    let failure = json_of(&out);
    let keys: BTreeSet<&str> = failure["error"]["offenders"]
        .as_array()
        .expect("offenders")
        .iter()
        .flat_map(|o| o["keys"].as_array().expect("keys"))
        .map(|k| k.as_str().expect("key"))
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["remote_terminal.commands", "remote_terminal.typing_hold_ms"]),
        "{failure}"
    );
    let mut kept = shipped_link();
    kept["tuning"]["typing_hold_ms"] = json!(500);
    kept["commands"] =
        hylla_config::place_retired_declarations(camino::Utf8Path::new("/old.toml"), &text)
            .expect("toml")
            .phone_link
            .into_iter()
            .find(|m| m.key == "remote_terminal.commands")
            .and_then(|m| m.fields.ok())
            .expect("commands")[0]
            .1
            .clone();
    keep_the_files_link(&root, &failure, &kept).await;
}

/// A refused import leaves a `settings.db` that already exists exactly as it
/// was, byte for byte and row for row, whatever stopped it.
#[tokio::test]
async fn a_refused_import_leaves_an_existing_settings_db_byte_identical() {
    for (why, extra) in [
        ("a value a row refuses", "[ingest.split]\nmax_chars = 0\n"),
        ("a key no row holds", "[gone]\nx = 1\n"),
        (
            "a phone link value that differs",
            // Neither the link's value nor the old template's.
            "[remote_terminal]\nreplay_ring_bytes = 262145\n",
        ),
    ] {
        let root = Root::new();
        app_settings_db(&root, None).await;
        settings_rows::settings_set(&root.data, "explorer", "{\"protected_paths\": [\"~/K\"]}");
        let before = snapshot(&root).await;
        assert!(!before.0.is_empty() && !before.1.is_empty());
        let text = FIXTURE
            .replace("@ROOT@", root.data.to_str().expect("utf8"))
            .replace("[ingest.split]\nmax_chars = 3000\n", "");
        std::fs::write(root.file(), format!("{text}\n{extra}")).expect("write");

        let out = root.import(&root.file());
        assert!(!out.status.success(), "{why}: {}", said(&out));
        assert_eq!(
            json_of(&out)["error"]["type"],
            "settings_import_refused",
            "{why}"
        );
        assert_eq!(
            snapshot(&root).await,
            before,
            "{why}: a refused import wrote"
        );
        assert!(root.file().is_file() && !root.imported().exists(), "{why}");
    }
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

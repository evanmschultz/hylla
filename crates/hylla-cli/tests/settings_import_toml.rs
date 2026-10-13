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
        reason.contains(
            "phone_link tuning.typing_hold_ms holds 400.\n  The file says 401.\n  \
             To keep what phone_link holds, delete the typing_hold_ms line from the file."
        ),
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
/// `kept`, and that the import then goes through. Returns what `set` printed.
async fn keep_the_files_link(root: &Root, failure: &Value, kept: &Value) -> String {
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
    let printed = String::from_utf8_lossy(&out.stdout).into_owned();
    eprintln!("--- set, as printed ---\n{printed}--- end ---");
    short_set_success(&printed);

    let out = root.import(&root.file());
    assert!(out.status.success(), "{}", said(&out));
    let stored: std::collections::BTreeMap<String, Value> = root.rows().await.into_iter().collect();
    assert_eq!(&stored["phone_link"], kept);
    // Hylla's own file is gone once nothing will read it, and the report says so.
    assert!(!root.proposal().exists(), "the phone link file was left");
    assert_eq!(
        json_of(&out)["removed_phone_link_file"],
        json!(proposal),
        "{}",
        said(&out)
    );
    printed
}

/// `set phone_link` says what changed in a few short lines, one per group of
/// fields, never the whole row.
fn short_set_success(printed: &str) {
    let lines: Vec<&str> = printed.lines().collect();
    assert!(
        lines
            .first()
            .is_some_and(|l| l.starts_with("saved phone_link")),
        "{printed}"
    );
    assert!((1..=4).contains(&lines.len()), "{printed}");
    for line in &lines {
        assert!(
            line.chars().count() <= 100 && !line.contains('{') && !line.contains("null"),
            "{printed}"
        );
    }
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
        "remote_terminal.typing_hold_ms\n  phone_link tuning.typing_hold_ms holds 400.\n  \
         The file says 500.\n  \
         To keep what phone_link holds, delete the typing_hold_ms line from the file.",
        "remote_terminal.commands\n  \
         phone_link allows only the view and type commands.\n  \
         The file allows 108 commands beyond view and type: pty_open, pty_close, \
         pty_has_foreground_process, … (full list in desktop-settings.phone_link.json).\n  \
         To keep what phone_link holds, delete the commands list from the file.",
        "2. Run this:\n     HYLLA_DATA_DIR=",
        "hylla settings set phone_link --file ",
    ] {
        assert!(printed.contains(want), "missing {want:?} in:\n{printed}");
    }
    for never in ["replay_ring_bytes", "null", "none", "this line"] {
        assert!(!printed.contains(never), "{never:?} in:\n{printed}");
    }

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
    assert_eq!(
        kept["commands"],
        json!([]),
        "the seed allows only view and type"
    );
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
    let set = keep_the_files_link(&root, &failure, &kept).await;
    // 115 names, 7 of them ones the phone may always run.
    assert!(
        set.contains(
            "\n  commands: 108 commands beyond view and type \
             (was only the view and type commands)\n"
        ),
        "{set}"
    );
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

/// The one table of old shipped `[remote_terminal]` values Hylla compares with.
const OLD_TABLE: &str = include_str!("../../hylla-config/src/retired_remote_terminal.json");

/// Each version of `docs/examples/desktop-settings.toml` that carried
/// `[remote_terminal]`, 97dc23bec to 77a1153d7, as read from git: its
/// uncommented `bind`, written out here so the table cannot supply it, and
/// each other key's value as an index into [`OLD_TABLE`].
const TEMPLATE_VERSIONS: &str = include_str!("fixtures/remote_terminal_template_versions.json");

/// One shipped template's `[remote_terminal]` table, rebuilt.
struct TemplateVersion {
    commit: String,
    bind: Option<String>,
    /// The whole table as shipped, `bind` included.
    block: String,
    keys: BTreeSet<String>,
}

/// Every shipped template version, rebuilt; and the table holds exactly the
/// values some version used, no more.
fn template_versions() -> Vec<TemplateVersion> {
    let table: std::collections::BTreeMap<String, Vec<Value>> =
        serde_json::from_str(OLD_TABLE).expect("the table is JSON");
    let versions: Vec<Value> = serde_json::from_str(TEMPLATE_VERSIONS).expect("versions");
    let mut used = BTreeSet::new();
    let built: Vec<TemplateVersion> = versions
        .iter()
        .map(|v| {
            let mut block = String::from("[remote_terminal]\n");
            let mut keys = BTreeSet::new();
            let bind = v["bind"].as_str().map(str::to_owned);
            if let Some(bind) = &bind {
                block.push_str(&format!("bind = {bind:?}\n"));
                keys.insert("remote_terminal.bind".to_owned());
                if let Some(i) = table
                    .get("bind")
                    .and_then(|old| old.iter().position(|old| old == bind.as_str()))
                {
                    used.insert(("bind".to_owned(), i));
                }
            }
            for (key, index) in v["values"].as_object().expect("values") {
                let i = usize::try_from(index.as_u64().expect("an index")).expect("small");
                // JSON's strings, numbers and lists are TOML's too.
                block.push_str(&format!("{key} = {}\n", table[key][i]));
                keys.insert(format!("remote_terminal.{key}"));
                used.insert((key.clone(), i));
            }
            TemplateVersion {
                commit: v["commit"].as_str().expect("commit").to_owned(),
                bind,
                block,
                keys,
            }
        })
        .collect();
    let every: BTreeSet<(String, usize)> = table
        .iter()
        .flat_map(|(key, values)| (0..values.len()).map(move |i| (key.clone(), i)))
        .collect();
    assert_eq!(used, every, "the table holds a value no version shipped");
    assert_eq!(built.len(), 12);
    built
}

/// Every shipped template, never edited, `bind` included as ten of them
/// shipped it uncommented, imports untouched whatever the link holds: each key
/// is already in the link or an old default passed over, nothing refuses, the
/// link is not written, and the first line says why nothing was written.
#[tokio::test]
async fn every_shipped_template_version_imports_untouched() {
    let mut edited = shipped_link();
    edited["enabled"] = json!(true);
    edited["listen"] = json!("100.64.0.1:4960");
    edited["tuning"]["typing_hold_ms"] = json!(250);
    edited["commands"] = json!(["fs_read_file"]);
    for version in template_versions() {
        for saved in [None, Some(&edited)] {
            let root = Root::new();
            app_settings_db(&root, saved).await;
            std::fs::write(root.file(), &version.block).expect("write");
            let link_before = root
                .rows()
                .await
                .into_iter()
                .find(|(k, _)| k == "phone_link");

            let out = root.import(&root.file());
            let at = format!("{} (edited link: {})", version.commit, saved.is_some());
            assert!(out.status.success(), "{at}: {}", said(&out));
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
            assert!(already.is_disjoint(&old), "{at}: {report}");
            assert_eq!(&already | &old, version.keys, "{at}: {report}");
            if saved.is_some() && version.keys.contains("remote_terminal.commands") {
                assert!(old.contains("remote_terminal.commands"), "{at}: {report}");
            }
            // The shipped address is on nobody's network: never the link's.
            if version.bind.is_some() {
                assert!(old.contains("remote_terminal.bind"), "{at}: {report}");
            }
            assert_eq!(
                root.rows()
                    .await
                    .into_iter()
                    .find(|(k, _)| k == "phone_link"),
                link_before,
                "{at}: the import wrote the phone link"
            );
            assert!(!root.proposal().exists(), "{at}: a proposal for nothing");
        }
    }

    let first = &template_versions()[0];
    let root = Root::new();
    app_settings_db(&root, None).await;
    std::fs::write(root.file(), &first.block).expect("write");
    let out = hylla(&root.data)
        .args(["settings", "import-toml"])
        .arg(root.file())
        .output()
        .expect("run");
    assert!(out.status.success(), "{}", said(&out));
    let printed = String::from_utf8_lossy(&out.stdout).into_owned();
    eprintln!("--- as printed ---\n{printed}--- end ---");
    assert_eq!(
        printed.lines().next(),
        Some(
            format!(
                "Every phone link value in {} is already in Hylla or was an old default. \
                 Nothing was written to settings.db.",
                root.file().display()
            )
            .as_str()
        ),
        "{printed}"
    );
    assert!(
        printed.contains("Old default, not carried over")
            && printed.contains("remote_terminal.bind"),
        "{printed}"
    );
}

/// An uncommented `bind` at any address but the one the templates shipped is
/// the person's own: it turns the link on, so it refuses, naming the line as
/// the file wrote it and what it does, never the row's fields.
#[tokio::test]
async fn a_bind_in_the_file_refuses_naming_the_line_and_what_it_does() {
    let versions = template_versions();
    let with_bind: Vec<&TemplateVersion> = versions.iter().filter(|v| v.bind.is_some()).collect();
    assert_eq!(with_bind.len(), 10);
    for version in with_bind {
        let shipped = version.bind.as_deref().expect("bind");
        let bind = "192.168.1.21:4960";
        let root = Root::new();
        app_settings_db(&root, None).await;
        let text = version.block.replace(shipped, bind);
        assert_ne!(text, version.block);
        std::fs::write(root.file(), text).expect("write");
        let out = hylla(&root.data)
            .args(["settings", "import-toml"])
            .arg(root.file())
            .output()
            .expect("run");
        assert!(!out.status.success(), "{}: {}", version.commit, said(&out));
        let printed = String::from_utf8_lossy(&out.stderr).into_owned();
        let want = format!(
            "remote_terminal.bind\n  \
             The file says bind = {bind}. A bind turns the phone link on.\n  \
             phone_link is off now.\n  \
             To keep what phone_link holds, delete the bind line from the file."
        );
        assert!(printed.contains(&want), "{}: {printed}", version.commit);
        for never in ["enabled", "null", "listen holds"] {
            assert!(!printed.contains(never), "{never:?}: {printed}");
        }
        let failure = json_of(&root.import(&root.file()));
        let keys: Vec<&Value> = failure["error"]["offenders"]
            .as_array()
            .expect("offenders")
            .iter()
            .map(|o| &o["keys"])
            .collect();
        assert_eq!(keys, [&json!(["remote_terminal.bind"])], "{failure}");
    }
}

/// A refused run never overwrites a phone link file that differs from what it
/// would write: it keeps it, still gives the command that stores it, says it
/// may not match the old file, and how to get a new one. The command stores
/// the kept file as it is. Once that file is gone, the next refused run
/// writes one and offers the command.
#[tokio::test]
async fn a_refused_run_keeps_a_phone_link_file_it_did_not_write() {
    let root = Root::new();
    app_settings_db(&root, None).await;
    std::fs::write(root.file(), "[remote_terminal]\ntyping_hold_ms = 401\n").expect("write");
    // The person's own edit of an earlier proposal: a whole row, but not 401.
    let mut theirs = shipped_link();
    theirs["tuning"]["typing_hold_ms"] = json!(402);
    let mine = serde_json::to_string(&theirs).expect("json");
    std::fs::write(root.proposal(), &mine).expect("write");

    let out = hylla(&root.data)
        .args(["settings", "import-toml"])
        .arg(root.file())
        .output()
        .expect("run");
    assert!(!out.status.success(), "{}", said(&out));
    let printed = String::from_utf8_lossy(&out.stderr).into_owned();
    eprintln!("--- as printed ---\n{printed}--- end ---");
    let failure = json_of(&root.import(&root.file()));
    assert_eq!(
        std::fs::read_to_string(root.proposal()).expect("kept"),
        mine,
        "overwritten"
    );
    let proposal = root.proposal().to_str().expect("utf8").to_owned();
    assert_eq!(failure["error"]["phone_link_file_kept"], json!(proposal));
    assert_eq!(failure["error"]["phone_link_file"], json!(proposal));
    let command = failure["error"]["phone_link_command"]
        .as_str()
        .expect("the command, for the kept file too");
    for want in [
        "1. Check this phone link file. It was already there, so it was kept,\n     \
         not overwritten. It may not match the values in desktop-settings.toml:\n     ",
        proposal.as_str(),
        "2. Run this:\n     HYLLA_DATA_DIR=",
        command,
        "To get a new phone link file made from desktop-settings.toml, delete that one and run\n\
         this again.",
        // The kept file may not hold the old file's list, so no reason points at it.
        "The file says 401.",
    ] {
        assert!(printed.contains(want), "{want:?} missing: {printed}");
    }
    // The command stores the kept file as it is, and then 401 still differs.
    let words: Vec<&str> = command.split('\'').skip(1).step_by(2).collect();
    let out = hylla(Path::new(words[0]))
        .args(["settings", "set", "phone_link", "--file", words[1]])
        .output()
        .expect("run set");
    assert!(out.status.success(), "{}", said(&out));
    let stored: std::collections::BTreeMap<String, Value> = root.rows().await.into_iter().collect();
    assert_eq!(stored["phone_link"], theirs);

    std::fs::remove_file(root.proposal()).expect("delete");
    let failure = json_of(&root.import(&root.file()));
    assert!(
        failure["error"].get("phone_link_file_kept").is_none(),
        "{failure}"
    );
    let mut kept = shipped_link();
    kept["tuning"]["typing_hold_ms"] = json!(401);
    // The same file again is no reason to stop: it is what this run writes.
    let again = json_of(&root.import(&root.file()));
    assert_eq!(
        again["error"]["phone_link_file"],
        json!(proposal),
        "{again}"
    );
    keep_the_files_link(&root, &failure, &kept).await;
}

/// A successful import deletes the phone link file only when its bytes are
/// exactly what Hylla wrote. Any other is kept and named: one that is no
/// phone link, a whole phone link row that differs, the same row laid out
/// another way, and any file when the old one names no phone link value.
#[tokio::test]
async fn a_successful_import_keeps_a_phone_link_file_hylla_did_not_write() {
    let mut differs = shipped_link();
    differs["tuning"]["typing_hold_ms"] = json!(401);
    let compact = serde_json::to_string(&shipped_link()).expect("json");
    let cases = [
        (
            "no phone link",
            "typing_hold_ms = 400",
            "{\"mine\": true}\n".to_owned(),
        ),
        (
            "a row that differs",
            "typing_hold_ms = 400",
            format!(
                "{}\n",
                serde_json::to_string_pretty(&differs).expect("json")
            ),
        ),
        (
            "the same row, laid out another way",
            "typing_hold_ms = 400",
            compact.clone(),
        ),
        (
            "Hylla's bytes, but no phone link value in the old file",
            "",
            format!(
                "{}\n",
                serde_json::to_string_pretty(&shipped_link()).expect("json")
            ),
        ),
    ];
    for (why, line, mine) in cases {
        let root = Root::new();
        app_settings_db(&root, None).await;
        let text = if line.is_empty() {
            "[explorer]\nprotected_paths = [\"~/K\"]\n".to_owned()
        } else {
            format!("[remote_terminal]\n{line}\n")
        };
        std::fs::write(root.file(), text).expect("write");
        std::fs::write(root.proposal(), &mine).expect("write");
        let out = hylla(&root.data)
            .args(["settings", "import-toml"])
            .arg(root.file())
            .output()
            .expect("run");
        assert!(out.status.success(), "{why}: {}", said(&out));
        let printed = String::from_utf8_lossy(&out.stdout).into_owned();
        let proposal = root.proposal().to_str().expect("utf8").to_owned();
        assert!(
            printed.contains(&format!(
                "\nKept {proposal}.\nIt is not exactly what Hylla wrote, so it may be yours. \
                 Nothing reads it."
            )) && !printed.contains("Deleted"),
            "{why}: {printed}"
        );
        assert_eq!(
            std::fs::read_to_string(root.proposal()).expect("kept"),
            mine,
            "{why}"
        );
    }

    // The control: the bytes a refused run writes for the link in use go.
    let root = Root::new();
    app_settings_db(&root, None).await;
    std::fs::write(root.file(), "[remote_terminal]\ntyping_hold_ms = 400\n").expect("write");
    let hyllas = format!(
        "{}\n",
        serde_json::to_string_pretty(&shipped_link()).expect("json")
    );
    std::fs::write(root.proposal(), hyllas).expect("write");
    let out = root.import(&root.file());
    assert!(out.status.success(), "{}", said(&out));
    let report = json_of(&out);
    assert_eq!(
        report["removed_phone_link_file"],
        json!(root.proposal().to_str().expect("utf8")),
        "{report}"
    );
    assert!(report.get("kept_phone_link_file").is_none(), "{report}");
    assert!(!root.proposal().exists());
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

//! `hylla settings import-toml`: moves an old `desktop-settings.toml` into
//! `settings.db` once, so the launch it stops is cleared by one command.
//!
//! Every value is checked by the reader of the row it lands in before anything
//! is written, and every offender is named at once: a partial import would
//! leave some values in the file and some in the store, and the next launch
//! would still refuse. The rows land in one transaction, and only then is the
//! file renamed, never deleted, so what the operator wrote is kept.
//!
//! The `[remote_terminal]` values are the one exception to moving: the
//! `phone_link` row holds them now and is the pairing in use, so each is
//! compared with it. A value still equal to any shipped template's was never
//! chosen and is passed over; any other difference refuses rather than
//! overwrites.

use std::collections::BTreeSet;

use anyhow::{Context, bail};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{IMPORTED_SUFFIX, PhoneLinkMove, RowMove, place_retired_declarations};
use hylla_settings::{PHONE_LINK_KEY, PhoneLink, VIEW_AND_TYPE};
use serde::Serialize;
use serde_json::Value as Json;

use super::{SettingsReport, prepare, storage_key};
use crate::cmd::common;

/// `hylla settings import-toml --help`, after the arguments.
pub const HELP: &str = "\
Which app this changes:
  The data folder HYLLA_DATA_DIR names. Without it: Hylla's folder, or a
  debug build's own folder. Name it, so the right app changes.

For Hylla:
  HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app\" \\
    hylla settings import-toml \\
    \"$HOME/Library/Application Support/io.hylla.app/desktop-settings.toml\"

For a debug build:
  HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app-dev\" \\
    hylla settings import-toml \\
    \"$HOME/Library/Application Support/io.hylla.app-dev/desktop-settings.toml\"

What it does:
  1. Checks every value. A key no setting holds, or a value its setting
     refuses, stops the import. Each one is named, and settings.db is not
     changed.
     A [remote_terminal] value is compared with the phone link in use
     (Settings > Pairing) and never written over it.
     One still equal to any old shipped default is listed and passed over.
     Any other that differs stops the import. It names both values, writes
     the phone link the file's values make to desktop-settings.phone_link.json,
     records what it wrote in desktop-settings.phone_link.json.sha256, and
     gives the short command that keeps it.
     A phone link file that changed since Hylla wrote it is kept, never
     overwritten, and the command still names it.
  2. Writes every value into settings.db, all at once.
  3. Renames the file to desktop-settings.toml.imported. It is never deleted.
  4. Deletes the phone link file and its .sha256 record, if the file is still
     what Hylla last wrote. A phone link file that changed since Hylla wrote
     it is kept, and named. A .sha256 record with no file is deleted, and
     named.

Run it again and it says the file was already imported.";

/// One row an import wrote.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ImportedRow {
    /// The `settings.db` row key.
    pub row: String,
    /// Each key the file declared for this row.
    pub keys: Vec<String>,
    /// The row as stored.
    pub stored: Json,
}

/// One reason an import refused.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ImportOffender {
    /// The file's keys this is about.
    pub keys: Vec<String>,
    /// The row they were for; `None` when no row holds them.
    pub row: Option<String>,
    /// Why, with every string the file declared for the row left out.
    pub reason: String,
}

/// An import refused before anything was written, naming every offender.
#[derive(Debug, Clone, Serialize)]
pub struct ImportRefused {
    /// The old file.
    pub file: String,
    /// Every key that stops the import.
    pub offenders: Vec<ImportOffender>,
    /// A file beside the old one holding a whole `phone_link` row: the one
    /// this run wrote, with every differing `[remote_terminal]` value the file
    /// holds put in and the rest of the row kept, or one already there that
    /// [`Self::phone_link_file_kept`] names. `None` when no value differs, or
    /// when the row would refuse them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_link_file: Option<String>,
    /// The short command that stores [`Self::phone_link_file`] as the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_link_command: Option<String>,
    /// [`Self::phone_link_command`] split over short lines, as printed.
    #[serde(skip)]
    pub phone_link_command_lines: Vec<String>,
    /// [`Self::phone_link_file`] when it was already there and is not what
    /// Hylla last wrote. It is kept, never overwritten, so it may not hold the
    /// old file's values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_link_file_kept: Option<String>,
    /// Why [`Self::phone_link_file_kept`] was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_link_file_kept_because: Option<KeptBecause>,
}

/// Why a phone link file beside the old one was kept.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeptBecause {
    /// Its bytes are not the ones its `.sha256` record says Hylla wrote.
    ChangedSinceHyllaWroteIt,
    /// It has no `.sha256` record, so nothing says Hylla wrote it.
    NoRecordHyllaWroteIt,
}

impl KeptBecause {
    /// One short sentence saying why, which blames no one.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::ChangedSinceHyllaWroteIt => "It changed since Hylla wrote it.",
            Self::NoRecordHyllaWroteIt => "Hylla has no record of writing it.",
        }
    }
}

impl std::fmt::Display for ImportRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Nothing was imported from this file:\n  {}\
             \nFix each of these in it, then run the import again:",
            self.file
        )?;
        for offender in &self.offenders {
            write!(f, "\n\n{}\n  {}", offender.keys.join("\n"), offender.reason)?;
        }
        let Some(file) = &self.phone_link_file else {
            return Ok(());
        };
        if self.phone_link_command_lines.is_empty() {
            return Ok(());
        }
        let command = self.phone_link_command_lines.join("\n     ");
        let toml = Utf8Path::new(&self.file)
            .file_name()
            .unwrap_or("the old file");
        let check = match self.phone_link_file_kept_because {
            Some(why) => format!(
                "Check this phone link file. {}\
                 \n     It was kept, so it may not hold the values in {toml}:",
                why.sentence()
            ),
            None => "Check the phone link this file would make:".to_owned(),
        };
        write!(
            f,
            "\n\nTo keep the file's phone link values instead:\
             \n  1. {check}\
             \n     {file}\
             \n  2. Run this:\
             \n     {command}\
             \n  3. Run this import again."
        )?;
        if self.phone_link_file_kept_because.is_some() {
            write!(
                f,
                "\n\nTo get a new phone link file made from {toml},\
                 \ndelete that file and run the import again."
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ImportRefused {}

/// What no row holds: the file names a setting that is gone.
const NO_ROW: &str = "No setting holds this now. Delete its line.";

/// Runs `import-toml` on `file` against the data folder `env` names.
pub(super) async fn run(env: &common::HostEnv, file: &Utf8Path) -> anyhow::Result<SettingsReport> {
    if let Some(original) = file.as_str().strip_suffix(IMPORTED_SUFFIX)
        && file.is_file()
    {
        return Ok(SettingsReport::AlreadyImported {
            file: original.to_owned(),
            imported: file.to_string(),
        });
    }
    let imported = Utf8PathBuf::from(format!("{file}{IMPORTED_SUFFIX}"));
    if !file.exists() {
        if imported.is_file() {
            return Ok(SettingsReport::AlreadyImported {
                file: file.to_string(),
                imported: imported.to_string(),
            });
        }
        bail!("there is no file at {file}, and no {imported} from an earlier import");
    }
    let root = refuse_a_file_of_another_folder(env, file)?;
    if imported.exists() {
        bail!(
            "{imported} is already there from an earlier import. Move it away, then run this \
             again. Nothing was written."
        );
    }
    let text = std::fs::read_to_string(file).with_context(|| format!("read {file}"))?;
    let found = place_retired_declarations(file, &text)
        .with_context(|| format!("{file} is not valid TOML. Nothing was written."))?;

    let mut offenders: Vec<ImportOffender> = found
        .unplaced
        .iter()
        .map(|key| ImportOffender {
            keys: vec![key.clone()],
            row: None,
            reason: NO_ROW.to_owned(),
        })
        .collect();
    let mut rows = Vec::new();
    // Checked against what is stored now, read without creating or seeding
    // anything: a refused import leaves the data folder as it found it.
    let stored = common::settings_for_read(env).await?;
    for RowMove { row, keys, value } in found.moves {
        match prepare(&stored, &row, &value).await {
            Ok(checked) => rows.push((
                storage_key(&row)?,
                ImportedRow {
                    row,
                    keys,
                    stored: checked,
                },
            )),
            Err(e) => offenders.push(ImportOffender {
                reason: without_strings_of(&format!("{e:#}"), &value),
                keys,
                row: Some(row),
            }),
        }
    }
    let proposal = proposal_path(file);
    let phone_link = if found.phone_link.is_empty() {
        PhoneLinkCheck::default()
    } else {
        let now = stored.phone_link_as_launched().await.with_context(|| {
            format!(
                "read the `{PHONE_LINK_KEY}` row to compare the file's [remote_terminal] \
                 values with it. Nothing was written"
            )
        })?;
        check_phone_link(&found.phone_link, now.as_ref(), file, &proposal)?
    };
    drop(stored);
    offenders.extend(phone_link.offenders);
    if !offenders.is_empty() {
        let lines = [
            format!("HYLLA_DATA_DIR={}", hylla_settings::sh_quote(root.as_str())),
            format!("hylla settings set {PHONE_LINK_KEY}"),
            format!("--file {}", hylla_settings::sh_quote(proposal.as_str())),
        ];
        let offered = phone_link.proposal.is_some();
        let kept_because = match phone_link.proposal {
            Some(Proposal::Kept(why)) => Some(why),
            _ => None,
        };
        return Err(ImportRefused {
            file: file.to_string(),
            offenders,
            phone_link_command: offered.then(|| lines.join(" ")),
            phone_link_command_lines: if offered {
                // Shell continuations, so the split command pastes as one.
                vec![
                    format!("{} \\", lines[0]),
                    format!("  {} \\", lines[1]),
                    format!("  {}", lines[2]),
                ]
            } else {
                Vec::new()
            },
            phone_link_file_kept: kept_because.map(|_| proposal.to_string()),
            phone_link_file_kept_because: kept_because,
            phone_link_file: offered.then(|| proposal.to_string()),
        }
        .into());
    }

    if !rows.is_empty() {
        let db = common::open_settings_db(env).await?;
        let writes: Vec<(String, Json)> = rows
            .iter()
            .map(|(key, row)| (key.clone(), row.stored.clone()))
            .collect();
        db.setting_set_all(&writes)
            .await
            .context("write the imported settings; none was written")?;
    }
    std::fs::rename(file, &imported).with_context(|| {
        format!(
            "every value is now in settings.db, but {file} could not be renamed to {imported}. \
             Rename or delete it by hand"
        )
    })?;
    let left = remove_proposal(&proposal)?;
    Ok(SettingsReport::Imported {
        file: file.to_string(),
        renamed_to: imported.to_string(),
        rows: rows.into_iter().map(|(_, row)| row).collect(),
        already_in_phone_link: phone_link.already,
        old_default_not_carried: phone_link.old_default,
        removed_phone_link_file: (left == Left::Removed).then(|| proposal.to_string()),
        removed_record_of_no_file: (left == Left::RecordOfNoFile)
            .then(|| record_path(&proposal).to_string()),
        kept_phone_link_file: matches!(left, Left::Kept(_)).then(|| proposal.to_string()),
        kept_phone_link_file_because: match left {
            Left::Kept(why) => Some(why),
            _ => None,
        },
    })
}

/// Where a refusal puts the phone link the file's values make:
/// `desktop-settings.toml` gives `desktop-settings.phone_link.json`, beside it.
fn proposal_path(file: &Utf8Path) -> Utf8PathBuf {
    file.with_extension(format!("{PHONE_LINK_KEY}.json"))
}

/// Where the SHA-256 of the bytes Hylla last wrote to `proposal` is kept.
fn record_path(proposal: &Utf8Path) -> Utf8PathBuf {
    Utf8PathBuf::from(format!("{proposal}.sha256"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The phone link file beside the old one, read against its record.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    /// There is no phone link file.
    Absent,
    /// Its bytes are what Hylla last wrote.
    HyllaWroteIt,
    /// It is there, but is not what Hylla last wrote.
    Not(KeptBecause),
}

/// Reads the phone link file at `path` and its record. `then` finishes the
/// error, saying what was and was not done.
fn find_proposal(path: &Utf8Path, then: &str) -> anyhow::Result<Found> {
    let read = |at: &Utf8Path| match std::fs::read(at) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::Error::new(e).context(format!("read {at}. {then}"))),
    };
    let Some(there) = read(path)? else {
        return Ok(Found::Absent);
    };
    Ok(match read(&record_path(path))? {
        None => Found::Not(KeptBecause::NoRecordHyllaWroteIt),
        Some(record) if String::from_utf8_lossy(&record).trim() == sha256_hex(&there) => {
            Found::HyllaWroteIt
        }
        Some(_) => Found::Not(KeptBecause::ChangedSinceHyllaWroteIt),
    })
}

/// What a refused run did with the phone link file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proposal {
    /// It wrote the file, and its record beside it.
    Written,
    /// A file there was not what Hylla last wrote, so it was kept.
    Kept(KeptBecause),
}

/// Writes `text` to `path` and records its SHA-256 beside it, unless a file
/// already there is not what Hylla last wrote: that one is kept.
fn write_proposal(path: &Utf8Path, text: &str) -> anyhow::Result<Proposal> {
    if let Found::Not(why) = find_proposal(path, "Nothing was imported")? {
        return Ok(Proposal::Kept(why));
    }
    // The file first: a stop between the two leaves a record that does not
    // match, so the next run keeps the file rather than overwrite it.
    std::fs::write(path, text).with_context(|| {
        format!("write the phone link the file's values make to {path}. Nothing was imported")
    })?;
    let record = record_path(path);
    std::fs::write(&record, format!("{}\n", sha256_hex(text.as_bytes())))
        .with_context(|| format!("write {record}. Nothing was imported"))?;
    Ok(Proposal::Written)
}

/// What became of the phone link file once an import went through.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    /// There was none, and no record.
    Absent,
    /// There was none, but its record was there, and was deleted.
    RecordOfNoFile,
    /// It held what Hylla last wrote, and was deleted with its record.
    Removed,
    /// It was not what Hylla last wrote, so it was kept.
    Kept(KeptBecause),
}

/// Once an import went through, nothing reads the phone link file or its
/// record again. The file is deleted only when it is what Hylla last wrote;
/// any other may hold a change made since, so it is kept. The record goes
/// either way.
fn remove_proposal(path: &Utf8Path) -> anyhow::Result<Left> {
    let then = "Every value is now in settings.db; delete it by hand";
    let left = match find_proposal(path, then)? {
        Found::Absent => Left::Absent,
        Found::Not(why) => Left::Kept(why),
        Found::HyllaWroteIt => {
            std::fs::remove_file(path).with_context(|| format!("delete {path}. {then}"))?;
            Left::Removed
        }
    };
    let record = record_path(path);
    match std::fs::remove_file(&record) {
        // A record with no file beside it is said, never deleted unseen.
        Ok(()) if left == Left::Absent => Ok(Left::RecordOfNoFile),
        Ok(()) => Ok(left),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(left),
        Err(e) => Err(anyhow::Error::new(e).context(format!("delete {record}. {then}"))),
    }
}

/// What comparing the file's `[remote_terminal]` keys with `phone_link` found.
#[derive(Default)]
struct PhoneLinkCheck {
    /// Keys whose value `phone_link` already holds.
    already: Vec<String>,
    /// Keys still holding a shipped template's value: the person never
    /// chose it, so `phone_link` keeps its own.
    old_default: Vec<String>,
    /// Keys that stop the import.
    offenders: Vec<ImportOffender>,
    /// When a value differs and the row takes them all: what became of the
    /// proposal file holding the row that keeps the file's values.
    proposal: Option<Proposal>,
}

/// Compares each `[remote_terminal]` value with the phone link the next launch
/// runs with. The import never writes `phone_link`: that row is the pairing in
/// use. A value still equal to any shipped template's is no choice and is
/// passed over; any other that differs stops the import, naming both values,
/// and the row that keeps the file's is written to `proposal_file`, which the
/// reasons point at for a long list, unless a different file is already there.
fn check_phone_link(
    moves: &[PhoneLinkMove],
    now: Option<&PhoneLink>,
    toml_file: &Utf8Path,
    proposal_file: &Utf8Path,
) -> anyhow::Result<PhoneLinkCheck> {
    let now = now.map(serde_json::to_value).transpose()?;
    let mut check = PhoneLinkCheck::default();
    // With no row, the file's values go over what a fresh launch seeds.
    let mut kept = match &now {
        Some(now) => now.clone(),
        None => serde_json::to_value(hylla_settings::shipped_phone_link()?)?,
    };
    let held_at = |pointer: &str| now.as_ref().and_then(|now| now.pointer(pointer));
    // Per differing key: every field it sets, then the ones that differ.
    let mut differing: Vec<(&str, &[Field], Vec<&Field>)> = Vec::new();
    for PhoneLinkMove {
        key,
        fields,
        old_defaults,
    } in moves
    {
        let fields = match fields {
            Ok(fields) => fields,
            Err(why) => {
                check.offenders.push(ImportOffender {
                    keys: vec![key.clone()],
                    row: Some(PHONE_LINK_KEY.to_owned()),
                    reason: format!("The value {why}."),
                });
                continue;
            }
        };
        let changed: Vec<&(String, Json)> = fields
            .iter()
            .filter(|(pointer, file)| {
                held_at(pointer).is_none_or(|held| !same(pointer, held, file))
            })
            .collect();
        if changed.is_empty() {
            check.already.push(key.clone());
            continue;
        }
        if old_defaults.iter().any(|old| same_fields(old, fields)) {
            check.old_default.push(key.clone());
            continue;
        }
        for (pointer, file) in &changed {
            *kept
                .pointer_mut(pointer)
                .with_context(|| format!("`{PHONE_LINK_KEY}` has no field {pointer}"))? =
                file.clone();
        }
        differing.push((key, fields, changed));
    }
    if differing.is_empty() {
        return Ok(check);
    }
    let refused = serde_json::from_value::<PhoneLink>(kept.clone())
        .map_err(|e| vec![e.to_string()])
        .and_then(|link| {
            link.validate()
                .map_err(|all| all.iter().map(ToString::to_string).collect::<Vec<_>>())
        });
    if refused.is_ok() {
        let text = format!("{}\n", serde_json::to_string_pretty(&kept)?);
        check.proposal = Some(write_proposal(proposal_file, &text)?);
    }
    // By name only: both sit in one folder, and the refusal names its path.
    // The proposal file holds the whole list only when this run wrote it.
    let full_list = format!(
        "Full list in {}.",
        match check.proposal {
            Some(Proposal::Written) => proposal_file.file_name(),
            _ => toml_file.file_name(),
        }
        .unwrap_or("the file")
    );
    let held_list = format!("Full list: hylla settings get {PHONE_LINK_KEY}");
    for (key, fields, changed) in differing {
        let name = key.strip_prefix("remote_terminal.").unwrap_or(key);
        let mut lines = Vec::new();
        let listen = fields.iter().find(|(pointer, _)| pointer == LISTEN_FIELD);
        if let Some((_, listen)) = listen {
            // `bind` is one line in the file and two fields in the row: name
            // what the file says, and what it does, never the fields.
            lines.push(format!(
                "The file says {name} = {}. A bind turns the phone link on.",
                listen
                    .as_str()
                    .map_or_else(|| listen.to_string(), str::to_owned)
            ));
            lines.push(match (held_at(ENABLED_FIELD), held_at(LISTEN_FIELD)) {
                (Some(Json::Bool(true)), Some(Json::String(at))) => {
                    format!("{PHONE_LINK_KEY} is on now, listening on {at}.")
                }
                (Some(Json::Bool(true)), _) => format!("{PHONE_LINK_KEY} is on now."),
                _ => format!("{PHONE_LINK_KEY} is off now."),
            });
        } else {
            for (pointer, file) in changed {
                let held = held_at(pointer);
                let (row_says, file_says) = if pointer == COMMANDS_FIELD {
                    (format!("{PHONE_LINK_KEY} allows"), "The file allows")
                } else {
                    (
                        format!("{PHONE_LINK_KEY} {} holds", field_name(pointer)),
                        "The file says",
                    )
                };
                lines.extend(sentence(
                    &row_says,
                    show(pointer, held.unwrap_or(&Json::Null), &held_list),
                ));
                lines.extend(sentence(file_says, show(pointer, file, &full_list)));
            }
        }
        let what = if fields.iter().any(|(_, value)| value.is_array()) {
            "list"
        } else {
            "line"
        };
        lines.push(format!(
            "To keep what {PHONE_LINK_KEY} holds, delete the {name} {what} from the file."
        ));
        if let Err(why) = &refused {
            lines.push(format!("{PHONE_LINK_KEY} would refuse the file's values:"));
            lines.extend(why.iter().map(|why| format!("  {why}")));
        }
        check.offenders.push(ImportOffender {
            keys: vec![key.to_owned()],
            row: Some(PHONE_LINK_KEY.to_owned()),
            reason: lines.join("\n  "),
        });
    }
    Ok(check)
}

/// One row field, as a JSON pointer, with its value.
type Field = (String, Json);

/// The row field `commands` lands in.
const COMMANDS_FIELD: &str = "/commands";
/// The row fields `bind` lands in.
const ENABLED_FIELD: &str = "/enabled";
const LISTEN_FIELD: &str = "/listen";

/// Items a long list shows before it is summarized.
const LIST_SHOWN: usize = 3;
/// Characters a value may take on one line before a list is summarized.
const LINE_ROOM: usize = 60;

/// `start` completed by the first of `parts` as one sentence, then the rest
/// of `parts`, each its own line.
fn sentence(start: &str, parts: Vec<String>) -> Vec<String> {
    let mut parts = parts.into_iter();
    let mut lines = vec![format!(
        "{start} {}.",
        parts.next().unwrap_or_else(|| "nothing".to_owned())
    )];
    lines.extend(parts);
    lines
}

/// `value` of the row field `pointer` for a refusal, in plain words: the
/// phrase that completes "… holds" or "… allows", then, for a long list, a
/// line of its first few entries and a line saying where the rest is
/// (`full_list`); never kilobytes on one line, and never `null`.
fn show(pointer: &str, value: &Json, full_list: &str) -> Vec<String> {
    let text = value.to_string();
    match value {
        Json::Null => vec!["nothing".to_owned()],
        // Both the row and the file's names shape hold only strings here.
        Json::Array(items) if pointer == COMMANDS_FIELD => {
            let beyond = beyond_view_and_type(items.iter().filter_map(Json::as_str));
            let count = commands_count(beyond.len());
            if beyond.is_empty() {
                vec![count]
            } else if beyond.len() <= LIST_SHOWN {
                vec![format!("{count}: {}", beyond.join(", "))]
            } else {
                long_list(count, &beyond, full_list)
            }
        }
        Json::Array(items) if items.is_empty() => vec!["an empty list".to_owned()],
        Json::Array(items) if text.len() > LINE_ROOM => {
            let all: Vec<String> = items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map_or_else(|| item.to_string(), str::to_owned)
                })
                .collect();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            long_list(format!("{} entries", items.len()), &all, full_list)
        }
        _ => vec![text],
    }
}

/// A long list in three lines: its count, its first few, and where the rest is.
fn long_list(count: String, items: &[&str], full_list: &str) -> Vec<String> {
    let first = &items[..items.len().min(LIST_SHOWN)];
    vec![
        count,
        format!("First few: {}, …", first.join(", ")),
        full_list.to_owned(),
    ]
}

/// The names in `names` beyond [`VIEW_AND_TYPE`], which the phone may always
/// run whatever the list holds, each once, in order.
fn beyond_view_and_type<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut beyond: Vec<&str> = Vec::new();
    for name in names {
        if !VIEW_AND_TYPE.contains(&name) && !beyond.contains(&name) {
            beyond.push(name);
        }
    }
    beyond
}

/// `n` commands beyond view and type, in words.
fn commands_count(n: usize) -> String {
    match n {
        0 => "only the view and type commands".to_owned(),
        1 => "1 command beyond view and type".to_owned(),
        n => format!("{n} commands beyond view and type"),
    }
}

/// What a command list lets the phone do, in the fewest words, for a line
/// that must stay short: counted beyond [`VIEW_AND_TYPE`], since naming one
/// of those adds nothing.
pub(super) fn commands_allowed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    match beyond_view_and_type(names).len() {
        0 => "view and type only".to_owned(),
        n => format!("{n} beyond view and type"),
    }
}

/// Every field of `a` and `b` alike, as [`same`] reads them.
fn same_fields(a: &[(String, Json)], b: &[(String, Json)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|((pa, va), (pb, vb))| pa == pb && same(pa, va, vb))
}

/// Equal as the link reads them: an allowlist of names is a set, so order
/// and a repeat are not a difference; and `commands` is what the desktop
/// allowed, which always held [`VIEW_AND_TYPE`] beside the list, so naming
/// one of those, or not, is no difference either.
fn same(pointer: &str, held: &Json, file: &Json) -> bool {
    let names = |value: &Json| -> Option<BTreeSet<String>> {
        let mut set: BTreeSet<String> = value
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<_>>()?;
        if pointer == COMMANDS_FIELD {
            set.extend(VIEW_AND_TYPE.iter().map(|name| (*name).to_owned()));
        }
        Some(set)
    };
    match (names(held), names(file)) {
        (Some(a), Some(b)) => a == b,
        _ => held == file,
    }
}

/// `/tuning/origins` as `tuning.origins`.
fn field_name(pointer: &str) -> String {
    pointer.trim_start_matches('/').replace('/', ".")
}

/// Refuses a file outside the data folder this command writes to: the file
/// lives in the folder of the app that reads it, so one anywhere else would
/// put that app's settings into another app's store. Returns that data folder.
fn refuse_a_file_of_another_folder(
    env: &common::HostEnv,
    file: &Utf8Path,
) -> anyhow::Result<Utf8PathBuf> {
    let cascade = common::build_cascade(env)?;
    let dirs = hylla_config::resolve_data_dirs(&cascade, None)
        .context("resolve hylla data directories")?;
    let root = &dirs.root.path;
    let folder = file
        .canonicalize_utf8()
        .with_context(|| format!("find where {file} is"))?
        .parent()
        .map(Utf8Path::to_path_buf)
        .with_context(|| format!("{file} is in no folder"))?;
    if root
        .canonicalize_utf8()
        .is_ok_and(|resolved| resolved == folder)
    {
        return Ok(root.clone());
    }
    bail!(
        "{file} belongs to the data folder {folder}, but this command writes to {root}. \
         Nothing was written. Name the file's folder:\n  {}",
        hylla_settings::import_toml_command(&folder, file)
    )
}

/// `text` with every string `value` holds, quoted as an error quotes one,
/// replaced by `<value>`: a file may hold a secret where a name belongs, and
/// the refusal must not repeat it.
fn without_strings_of(text: &str, value: &Json) -> String {
    let mut strings = Vec::new();
    collect_strings(value, &mut strings);
    // Longest first, so a string inside another is never replaced in part.
    strings.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_owned();
    for s in strings.into_iter().filter(|s| !s.is_empty()) {
        let debug = format!("{s:?}");
        for quoted in [
            debug,
            format!("`{s}`"),
            format!("'{s}'"),
            format!("\"{s}\""),
        ] {
            let open = &quoted[..1];
            out = out.replace(&quoted, &format!("{open}<value>{open}"));
        }
    }
    out
}

fn collect_strings<'a>(value: &'a Json, out: &mut Vec<&'a str>) {
    match value {
        Json::String(s) => out.push(s),
        Json::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Json::Object(fields) => fields.values().for_each(|item| collect_strings(item, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// `commands` is compared as the desktop allowed it: the list plus what
    /// it always allowed. No other list gains those names.
    #[test]
    fn an_always_allowed_command_is_no_difference_and_only_in_commands() {
        assert!(
            hylla_config::remote_terminal_fields().any(|(key, fields)| key
                == "remote_terminal.commands"
                && fields == [COMMANDS_FIELD])
        );
        let always = VIEW_AND_TYPE[0];
        assert!(same(
            COMMANDS_FIELD,
            &json!(["a", "b"]),
            &json!(["b", always, "a", "a"])
        ));
        assert!(same(COMMANDS_FIELD, &json!([]), &json!(VIEW_AND_TYPE)));
        assert!(!same(COMMANDS_FIELD, &json!(["a"]), &json!(["a", "c"])));
        assert!(!same(
            "/tuning/origins",
            &json!(["a"]),
            &json!(["a", always])
        ));
        assert!(!same(
            "/tuning/record_buckets",
            &json!([64, 256]),
            &json!([256, 64])
        ));
    }

    /// A long list is three lines: the count, the first few, the pointer.
    #[test]
    fn a_long_list_is_shown_as_its_count_and_first_few() {
        let long: Vec<String> = (0..40).map(|n| format!("origin_{n}")).collect();
        assert_eq!(
            show("/tuning/origins", &json!(long), "Full list in x.json."),
            [
                "40 entries",
                "First few: origin_0, origin_1, origin_2, …",
                "Full list in x.json."
            ]
        );
        assert_eq!(show("/tuning/x", &json!([64, 256]), "-"), ["[64,256]"]);
        assert_eq!(show("/tuning/x", &json!(400), "-"), ["400"]);
        assert_eq!(
            sentence("The file says", show("/tuning/x", &json!(400), "-")),
            ["The file says 400."]
        );
    }

    /// No refusal prints `null`, and none calls an empty `commands` "none":
    /// the phone may always view and type.
    #[test]
    fn nothing_and_an_empty_command_list_are_said_in_plain_words() {
        assert_eq!(show(LISTEN_FIELD, &Json::Null, "-"), ["nothing"]);
        assert_eq!(
            show(COMMANDS_FIELD, &json!([]), "-"),
            ["only the view and type commands"]
        );
        assert_eq!(show("/tuning/origins", &json!([]), "-"), ["an empty list"]);
    }

    /// A command list is counted beyond what the phone may always run, so a
    /// list naming only those allows only those, and a repeat counts once.
    #[test]
    fn a_command_list_counts_only_the_commands_beyond_view_and_type() {
        let always = VIEW_AND_TYPE[0];
        assert_eq!(
            show(COMMANDS_FIELD, &json!(VIEW_AND_TYPE), "-"),
            ["only the view and type commands"]
        );
        assert_eq!(
            show(
                COMMANDS_FIELD,
                &json!([always, "git_push", "git_push"]),
                "-"
            ),
            ["1 command beyond view and type: git_push"]
        );
        let mut long: Vec<String> = VIEW_AND_TYPE.iter().map(|n| (*n).to_owned()).collect();
        long.extend((0..40).map(|n| format!("command_{n}")));
        assert_eq!(
            show(COMMANDS_FIELD, &json!(long), "Full list in x.json."),
            [
                "40 commands beyond view and type",
                "First few: command_0, command_1, command_2, …",
                "Full list in x.json."
            ]
        );
        assert_eq!(
            commands_allowed(long.iter().map(String::as_str)),
            "40 beyond view and type"
        );
        assert_eq!(
            commands_allowed(VIEW_AND_TYPE.iter().copied()),
            "view and type only"
        );
    }

    /// The record is the SHA-256 of the bytes, so a file is Hylla's only
    /// while its bytes are the ones recorded; one with no record is not.
    #[test]
    fn a_phone_link_file_is_hyllas_only_while_it_matches_its_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("p.json")).expect("utf8");
        assert_eq!(find_proposal(&path, "-").expect("read"), Found::Absent);
        assert_eq!(
            write_proposal(&path, "{}\n").expect("write"),
            Proposal::Written
        );
        assert_eq!(
            std::fs::read_to_string(record_path(&path)).expect("record"),
            // `printf '{}\n' | shasum -a 256`.
            "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356\n"
        );
        assert_eq!(
            find_proposal(&path, "-").expect("read"),
            Found::HyllaWroteIt
        );
        std::fs::write(&path, "{ }\n").expect("edit");
        assert_eq!(
            find_proposal(&path, "-").expect("read"),
            Found::Not(KeptBecause::ChangedSinceHyllaWroteIt)
        );
        std::fs::remove_file(record_path(&path)).expect("drop the record");
        assert_eq!(
            find_proposal(&path, "-").expect("read"),
            Found::Not(KeptBecause::NoRecordHyllaWroteIt)
        );
    }

    #[test]
    fn a_quoted_string_the_row_holds_never_reaches_the_reason() {
        let value = json!({"key_env_var": "sk-live-3f9a", "x": ["it's \"q\""]});
        let text = "bad `sk-live-3f9a`, string \"sk-live-3f9a\", 'sk-live-3f9a', \
                    string \"it's \\\"q\\\"\"";
        let got = without_strings_of(text, &value);
        assert_eq!(
            got,
            "bad `<value>`, string \"<value>\", '<value>', string \"<value>\""
        );
    }
}

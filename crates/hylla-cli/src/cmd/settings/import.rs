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
//! compared with it and a difference refuses rather than overwrites.

use anyhow::{Context, bail};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{IMPORTED_SUFFIX, PhoneLinkMove, RowMove, place_retired_declarations};
use hylla_settings::{PHONE_LINK_KEY, PhoneLink};
use serde::Serialize;
use serde_json::Value as Json;

use super::{SettingsReport, prepare, storage_key};
use crate::cmd::common;

/// `hylla settings import-toml --help`, after the arguments.
pub const HELP: &str = "\
Which app this changes:
  The data folder HYLLA_DATA_DIR names. Without it: Hylla's folder, or Hylla
  Dev's from a debug build. Name it, so the right app changes.

For Hylla:
  HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app\" \\
    hylla settings import-toml \\
    \"$HOME/Library/Application Support/io.hylla.app/desktop-settings.toml\"

For Hylla Dev:
  HYLLA_DATA_DIR=\"$HOME/Library/Application Support/io.hylla.app-dev\" \\
    hylla settings import-toml \\
    \"$HOME/Library/Application Support/io.hylla.app-dev/desktop-settings.toml\"

What it does:
  1. Checks every value. A key no setting holds, or a value its setting
     refuses, stops the import. Each one is named, and nothing is written.
     A [remote_terminal] value is compared with the phone link in use
     (Settings > Pairing) and never written over it: one that differs stops
     the import, naming both values and the command that keeps the file's.
  2. Writes every value into settings.db, all at once.
  3. Renames the file to desktop-settings.toml.imported. It is never deleted.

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
    /// The one command that puts every `[remote_terminal]` value the file
    /// holds, where it differs, into `phone_link`, keeping the rest of that
    /// row; `None` when none differs, or when the row would refuse them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_link_command: Option<String>,
}

impl std::fmt::Display for ImportRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Nothing was imported from {}.\nFix each of these in the file, then run this again:",
            self.file
        )?;
        for offender in &self.offenders {
            write!(f, "\n\n{}\n  {}", offender.keys.join("\n"), offender.reason)?;
        }
        if let Some(command) = &self.phone_link_command {
            write!(
                f,
                "\n\nTo keep the file's phone link values instead, run this, then run the \
                 import again:\n  {command}"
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
    let phone_link = if found.phone_link.is_empty() {
        PhoneLinkCheck::default()
    } else {
        let now = stored.phone_link_as_launched().await.with_context(|| {
            format!(
                "read the `{PHONE_LINK_KEY}` row to compare the file's [remote_terminal] \
                 values with it. Nothing was written"
            )
        })?;
        check_phone_link(&found.phone_link, now.as_ref(), &root)?
    };
    drop(stored);
    offenders.extend(phone_link.offenders);
    if !offenders.is_empty() {
        return Err(ImportRefused {
            file: file.to_string(),
            offenders,
            phone_link_command: phone_link.command,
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
    Ok(SettingsReport::Imported {
        file: file.to_string(),
        renamed_to: imported.to_string(),
        rows: rows.into_iter().map(|(_, row)| row).collect(),
        already_in_phone_link: phone_link.already,
    })
}

/// What comparing the file's `[remote_terminal]` keys with `phone_link` found.
#[derive(Default)]
struct PhoneLinkCheck {
    /// Keys whose value `phone_link` already holds.
    already: Vec<String>,
    /// Keys that stop the import.
    offenders: Vec<ImportOffender>,
    /// The command that keeps every differing value the file holds.
    command: Option<String>,
}

/// Compares each `[remote_terminal]` value with the phone link the next launch
/// runs with. The import never writes `phone_link`: that row is the pairing in
/// use, so a value the file holds that differs stops the import, naming both
/// values and the one command that keeps the file's.
fn check_phone_link(
    moves: &[PhoneLinkMove],
    now: Option<&PhoneLink>,
    root: &Utf8Path,
) -> anyhow::Result<PhoneLinkCheck> {
    let now = now.map(serde_json::to_value).transpose()?;
    let mut check = PhoneLinkCheck::default();
    // With no row, the file's values go over what a fresh launch seeds.
    let mut kept = match &now {
        Some(now) => now.clone(),
        None => serde_json::to_value(hylla_settings::shipped_phone_link()?)?,
    };
    let mut differing = Vec::new();
    for PhoneLinkMove { key, fields } in moves {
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
                now.as_ref()
                    .and_then(|now| now.pointer(pointer))
                    .is_none_or(|held| !same(held, file))
            })
            .collect();
        if changed.is_empty() {
            check.already.push(key.clone());
            continue;
        }
        let mut lines = Vec::new();
        for (pointer, file) in changed {
            let held = now
                .as_ref()
                .and_then(|now| now.pointer(pointer))
                .map_or_else(|| "nothing".to_owned(), Json::to_string);
            lines.push(format!(
                "{PHONE_LINK_KEY} {} holds {held}; the file says {file}.",
                field_name(pointer)
            ));
            *kept
                .pointer_mut(pointer)
                .with_context(|| format!("`{PHONE_LINK_KEY}` has no field {pointer}"))? =
                file.clone();
        }
        lines.push(format!(
            "To keep what {PHONE_LINK_KEY} holds, delete this line from the file."
        ));
        differing.push(ImportOffender {
            keys: vec![key.clone()],
            row: Some(PHONE_LINK_KEY.to_owned()),
            reason: lines.join("\n  "),
        });
    }
    if !differing.is_empty() {
        let refused = serde_json::from_value::<PhoneLink>(kept.clone())
            .map_err(|e| e.to_string())
            .and_then(|link| {
                link.validate().map_err(|all| {
                    all.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; ")
                })
            });
        match refused {
            Ok(()) => {
                check.command = Some(format!(
                    "HYLLA_DATA_DIR={} hylla settings set {PHONE_LINK_KEY} {}",
                    hylla_settings::sh_quote(root.as_str()),
                    hylla_settings::sh_quote(&kept.to_string())
                ));
            }
            Err(why) => {
                for offender in &mut differing {
                    offender.reason.push_str(&format!(
                        "\n  {PHONE_LINK_KEY} would refuse the file's values: {why}"
                    ));
                }
            }
        }
    }
    check.offenders.extend(differing);
    Ok(check)
}

/// Equal as the link reads them: an allowlist of names is a set, so order
/// and a repeat are not a difference.
fn same(held: &Json, file: &Json) -> bool {
    match (held, file) {
        (Json::Array(a), Json::Array(b)) if a.iter().chain(b).all(Json::is_string) => {
            let set = |items: &Vec<Json>| -> std::collections::BTreeSet<String> {
                items.iter().map(Json::to_string).collect()
            };
            set(a) == set(b)
        }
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

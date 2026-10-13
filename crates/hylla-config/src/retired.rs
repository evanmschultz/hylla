//! Where each value of a retired TOML settings file belongs now.
//!
//! Nothing reads such a file as configuration. A host that finds one still
//! declaring values refuses to start, and this sorts the values by the
//! `settings.db` row that holds each one, so the refusal can name every key and
//! the exact row it moves to.

use std::collections::BTreeMap;

use camino::Utf8Path;
use serde_json::{Map, Value as Json};
use toml::Value as Toml;

use crate::ConfigError;
use crate::components::component;
use crate::rows::{MODEL_ROW_PREFIX, PROVIDER_ROW_PREFIX};

/// The retired desktop settings file's name inside a data directory.
pub const RETIRED_SETTINGS_FILE: &str = "desktop-settings.toml";

/// What `hylla settings import-toml` appends to a file's name once every value
/// it held is in `settings.db`. Nothing reads a file under that name.
pub const IMPORTED_SUFFIX: &str = ".imported";

/// The values one row takes over from the retired file.
#[derive(Debug, Clone, PartialEq)]
pub struct RowMove {
    /// The `settings.db` row key.
    pub row: String,
    /// Each dotted key the file declared for this row, sorted.
    pub keys: Vec<String>,
    /// The row's JSON: one field per key, its value as the file declared it.
    pub value: Json,
}

/// Every value a retired file declares, sorted by where it goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RetiredDeclarations {
    /// One entry per row, in row-key order.
    pub moves: Vec<RowMove>,
    /// Each `[remote_terminal]` key, sorted: the phone link row holds these
    /// now, so each is compared with that row, never copied over it.
    pub phone_link: Vec<PhoneLinkMove>,
    /// Keys no row holds, sorted.
    pub unplaced: Vec<String>,
}

/// The `settings.db` row the retired `[remote_terminal]` table's values live
/// in now.
pub const PHONE_LINK_ROW: &str = "phone_link";

/// One `[remote_terminal]` key and what it says about the phone link row.
#[derive(Debug, Clone, PartialEq)]
pub struct PhoneLinkMove {
    /// The dotted key, `remote_terminal.<name>`.
    pub key: String,
    /// Each row field the key sets, as a JSON pointer, with the value the
    /// file meant in the row's own shape; or why the value fits no field,
    /// with the value left out.
    pub fields: Result<Vec<(String, Json)>, String>,
    /// The same fields as the last shipped template declared them; `None`
    /// where that template declared nothing (`bind`, commented out). A file
    /// value equal to this one is the template's, never the person's choice.
    pub old_default: Option<Vec<(String, Json)>>,
}

/// How a `[remote_terminal]` value was written.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// An `ip:port` string. Declaring it turned the link on.
    Address,
    /// Names: a list, or one comma-separated string.
    Names,
    /// Whole numbers: a list, or one comma-separated string.
    Numbers,
    /// One whole number.
    Number,
}

/// What the last shipped template declared for one key.
#[derive(Debug, Clone, Copy)]
enum Old {
    /// Commented out: any value the file holds is the person's own.
    Unset,
    Number(i64),
    /// As the template wrote it: one comma-separated string.
    Joined(&'static str),
    Names(&'static [&'static str]),
    Numbers(&'static [i64]),
}

impl Old {
    fn toml(self) -> Option<Toml> {
        match self {
            Self::Unset => None,
            Self::Number(n) => Some(Toml::Integer(n)),
            Self::Joined(s) => Some(Toml::String(s.to_owned())),
            Self::Names(names) => Some(Toml::Array(
                names
                    .iter()
                    .map(|n| Toml::String((*n).to_owned()))
                    .collect(),
            )),
            Self::Numbers(n) => Some(Toml::Array(n.iter().copied().map(Toml::Integer).collect())),
        }
    }
}

/// `commands` as the last shipped template declared it.
const OLD_COMMANDS: &[&str] = &[
    "pty_open",
    "pty_write",
    "pty_resize",
    "pty_close",
    "pty_has_foreground_process",
    "pty_has_foreground_job",
    "pty_shell_name",
    "pty_list_shells",
    "remote_sessions",
    "remote_pty_attach",
    "terminal_owner",
    "terminal_take",
    "list_subdirs",
    "fs_read_dir",
    "fs_read_file",
    "fs_write_file",
    "fs_stat",
    "fs_canonicalize",
    "fs_create_file",
    "fs_create_dir",
    "fs_rename",
    "fs_delete",
    "fs_copy",
    "fs_watch_add",
    "fs_watch_remove",
    "fs_search",
    "fs_list_files",
    "fs_grep",
    "fs_grep_interactive",
    "fs_glob",
    "git_resolve_repo",
    "git_panel_snapshot",
    "git_status",
    "git_diff",
    "git_diff_content",
    "git_stage",
    "git_unstage",
    "git_discard",
    "git_commit",
    "git_fetch",
    "git_pull_ff_only",
    "git_push",
    "git_log",
    "git_show_commit",
    "git_commit_files",
    "git_commit_file_diff",
    "git_remote_url",
    "git_list_branches",
    "git_checkout_branch",
    "theme_authority_snapshot",
    "theme_authority_mutate",
    "lsp_detect",
    "lsp_host_pid",
    "lsp_resolve_root",
    "lsp_spawn",
    "lsp_send",
    "lsp_kill",
    "shell_run_command",
    "shell_session_open",
    "shell_session_run",
    "shell_session_close",
    "shell_bg_spawn",
    "shell_bg_logs",
    "shell_bg_kill",
    "shell_bg_list",
    "wsl_list_distros",
    "wsl_default_distro",
    "wsl_home",
    "workspace_authorize",
    "workspace_current_dir",
    "get_launch_dir",
    "agent_enable_hooks",
    "agent_hooks_status",
    "history_suggest",
    "history_commands",
    "history_record",
    "history_list",
    "hylla_list_artifacts",
    "hylla_graph_view",
    "hylla_search",
    "hylla_node_detail",
    "hylla_graph_stats",
    "hylla_graph_head",
    "hylla_ingest_start",
    "hylla_enrichment_coverage",
    "hylla_card_answer",
    "hylla_trust_check",
    "hylla_trust_set",
    "hylla_trust_list",
    "hylla_harness_list",
    "hylla_harness_upsert",
    "hylla_harness_delete",
    "hylla_prompt_list",
    "hylla_prompt_upsert",
    "hylla_prompt_get",
    "hylla_prompt_delete",
    "hylla_group_create",
    "hylla_group_get",
    "hylla_group_list",
    "hylla_group_delete",
    "hylla_model_settings_list",
    "hylla_model_settings_upsert",
    "hylla_model_settings_delete",
    "hylla_provider_settings_list",
    "hylla_provider_settings_upsert",
    "hylla_provider_settings_delete",
    "hylla_workflow_events",
    "hylla_kanban_board",
    "hylla_workflow_upsert",
    "hylla_workflow_list",
    "hylla_workflow_get",
    "hylla_routes_set",
    "hylla_routes_list",
    "plugin:event|*",
    "plugin:notification|*",
    "plugin:opener|*",
];

/// Every key the retired `[remote_terminal]` table held, with the phone link
/// row fields it now lives in, and the value the last shipped template
/// (`docs/examples/desktop-settings.toml` at commit 77a1153d7) declared for it.
/// The row is the old table turned around: the desktop once built
/// `remote_terminal.<KEY>` from each of these fields.
///
/// WHY the template's values are kept: the desktop wrote that template into
/// every data folder unasked, so a value still equal to it was never the
/// person's choice and must not stop an import or overwrite the link in use.
const REMOTE_TERMINAL: &[(&str, Shape, &[&str], Old)] = &[
    ("bind", Shape::Address, &["/enabled", "/listen"], Old::Unset),
    (
        "commands",
        Shape::Names,
        &["/commands"],
        Old::Names(OLD_COMMANDS),
    ),
    (
        "origins",
        Shape::Names,
        &["/tuning/origins"],
        Old::Joined("tauri://localhost"),
    ),
    (
        "pairing_ttl_secs",
        Shape::Number,
        &["/tuning/pairing_ttl_secs"],
        Old::Number(86_400),
    ),
    (
        "device_ttl_secs",
        Shape::Number,
        &["/tuning/device_ttl_secs"],
        Old::Number(2_592_000),
    ),
    (
        "expiry_recheck_secs",
        Shape::Number,
        &["/tuning/expiry_recheck_secs"],
        Old::Number(60),
    ),
    (
        "replay_ring_bytes",
        Shape::Number,
        &["/tuning/replay_ring_bytes"],
        Old::Number(262_144),
    ),
    (
        "broadcast_chunks",
        Shape::Number,
        &["/tuning/broadcast_chunks"],
        Old::Number(256),
    ),
    (
        "osc_selectors",
        Shape::Numbers,
        &["/tuning/osc_selectors"],
        Old::Joined("0,2,8"),
    ),
    (
        "osc_max_bytes",
        Shape::Number,
        &["/tuning/osc_max_bytes"],
        Old::Number(4096),
    ),
    (
        "reply_hold_max",
        Shape::Number,
        &["/tuning/reply_hold_max"],
        Old::Number(64),
    ),
    (
        "typing_hold_ms",
        Shape::Number,
        &["/tuning/typing_hold_ms"],
        Old::Number(400),
    ),
    (
        "typing_wait_limit_ms",
        Shape::Number,
        &["/tuning/typing_wait_limit_ms"],
        Old::Number(10_000),
    ),
    (
        "typing_queue_max",
        Shape::Number,
        &["/tuning/typing_queue_max"],
        Old::Number(256),
    ),
    (
        "outbound_frames",
        Shape::Number,
        &["/tuning/outbound_frames"],
        Old::Number(1024),
    ),
    (
        "concurrent_calls",
        Shape::Number,
        &["/tuning/concurrent_calls"],
        Old::Number(16),
    ),
    (
        "pending_handshakes",
        Shape::Number,
        &["/tuning/pending_handshakes"],
        Old::Number(8),
    ),
    (
        "handshakes_per_source",
        Shape::Number,
        &["/tuning/handshakes_per_source"],
        Old::Number(30),
    ),
    (
        "handshake_window_secs",
        Shape::Number,
        &["/tuning/handshake_window_secs"],
        Old::Number(60),
    ),
    (
        "failed_auths_before_revoke",
        Shape::Number,
        &["/tuning/failed_auths_before_revoke"],
        Old::Number(3),
    ),
    (
        "record_buckets",
        Shape::Numbers,
        &["/tuning/record_buckets"],
        Old::Numbers(&[64, 256, 1024, 4096, 16384, 65519]),
    ),
    (
        "keystroke_tick_ms",
        Shape::Number,
        &["/tuning/keystroke_tick_ms"],
        Old::Number(20),
    ),
    (
        "keystroke_chaff_min_ms",
        Shape::Number,
        &["/tuning/keystroke_chaff_min_ms"],
        Old::Number(1024),
    ),
    (
        "keystroke_chaff_max_ms",
        Shape::Number,
        &["/tuning/keystroke_chaff_max_ms"],
        Old::Number(3072),
    ),
    (
        "keystroke_record_bytes",
        Shape::Number,
        &["/tuning/keystroke_record_bytes"],
        Old::Number(256),
    ),
];

const REMOTE_TERMINAL_TABLE: &str = "remote_terminal.";

/// Each retired `[remote_terminal]` key, with the phone link row fields it
/// sets, as JSON pointers.
pub fn remote_terminal_fields() -> impl Iterator<Item = (String, &'static [&'static str])> {
    REMOTE_TERMINAL
        .iter()
        .map(|(name, _, fields, _)| (format!("{REMOTE_TERMINAL_TABLE}{name}"), *fields))
}

/// The phone link move for `key`, when it is a `[remote_terminal]` key the
/// row holds.
fn phone_link_move(key: &str, value: &Toml) -> Option<PhoneLinkMove> {
    let name = key.strip_prefix(REMOTE_TERMINAL_TABLE)?;
    let (_, shape, pointers, old) = REMOTE_TERMINAL.iter().find(|(n, ..)| *n == name)?;
    // A template value that fits no field is never matched, so the file's
    // value is then compared as the person's own: it can only refuse more.
    let old_default = old
        .toml()
        .and_then(|old| in_row_shape(*shape, pointers, &old).ok());
    Some(PhoneLinkMove {
        key: key.to_owned(),
        fields: in_row_shape(*shape, pointers, value),
        old_default,
    })
}

/// `value` as the row fields `pointers` name, or why it fits none.
fn in_row_shape(
    shape: Shape,
    pointers: &[&str],
    value: &Toml,
) -> Result<Vec<(String, Json)>, String> {
    match shape {
        Shape::Address => match value {
            Toml::String(listen) => Ok(vec![
                (pointers[0].to_owned(), Json::Bool(true)),
                (
                    pointers[1].to_owned(),
                    Json::String(listen.trim().to_owned()),
                ),
            ]),
            _ => Err("needs an address and port in quotes, such as \"100.64.0.1:4960\"".to_owned()),
        },
        Shape::Names => names(value)
            .map(|names| vec![(pointers[0].to_owned(), Json::from(names))])
            .ok_or_else(|| "needs a list of names, or one comma-separated string".to_owned()),
        Shape::Numbers => numbers(value)
            .map(|n| vec![(pointers[0].to_owned(), Json::from(n))])
            .ok_or_else(|| {
                "needs a list of whole numbers, or one comma-separated string of them".to_owned()
            }),
        Shape::Number => match value {
            Toml::Integer(n) if *n >= 0 => Ok(vec![(pointers[0].to_owned(), Json::from(*n))]),
            _ => Err("needs a whole number, 0 or more".to_owned()),
        },
    }
}

/// A list of names, or one string of them split at commas, as the desktop
/// once split it.
fn names(value: &Toml) -> Option<Vec<String>> {
    match value {
        Toml::String(s) => Some(
            s.split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
        Toml::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

fn numbers(value: &Toml) -> Option<Vec<u64>> {
    match value {
        Toml::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|n| n.parse().ok())
            .collect(),
        Toml::Array(items) => items
            .iter()
            .map(|item| item.as_integer().and_then(|n| u64::try_from(n).ok()))
            .collect(),
        _ => None,
    }
}

/// Sorts every value `text` declares by the row that now holds it.
///
/// A key belongs to a row when it is `<component>.<field>` for a registered
/// component and one of its fields, or `models.<algo>.<field>` or
/// `providers.<id>.<field>`. The row refuses a wrong type when the command
/// runs, so no type is checked here. A `[remote_terminal]` key the phone link
/// row holds is put in the row's own shape instead, since it is compared with
/// that row rather than written.
///
/// # Errors
/// [`ConfigError::ParseToml`] naming `path` when `text` is not TOML.
pub fn place_retired_declarations(
    path: &Utf8Path,
    text: &str,
) -> Result<RetiredDeclarations, ConfigError> {
    let table: Toml = toml::from_str(text).map_err(|source| ConfigError::ParseToml {
        path: path.to_owned(),
        source,
    })?;
    let mut leaves = Vec::new();
    flatten(&mut leaves, "", table);

    let mut rows: BTreeMap<String, (Vec<String>, Map<String, Json>)> = BTreeMap::new();
    let mut phone_link = Vec::new();
    let mut unplaced = Vec::new();
    for (key, value) in leaves {
        if let Some(found) = phone_link_move(&key, &value) {
            phone_link.push(found);
            continue;
        }
        match row_of(&key) {
            Some((row, field)) => {
                let (keys, fields) = rows.entry(row).or_default();
                fields.insert(field, to_json(value));
                keys.push(key);
            }
            None => unplaced.push(key),
        }
    }
    unplaced.sort();
    phone_link.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(RetiredDeclarations {
        phone_link,
        moves: rows
            .into_iter()
            .map(|(row, (mut keys, fields))| RowMove {
                row,
                keys: {
                    keys.sort();
                    keys
                },
                value: Json::Object(fields),
            })
            .collect(),
        unplaced,
    })
}

/// The row and field holding `key`. A field name holds no dot, so the row is
/// everything before the last one: `storage.write.x` is `storage.write`'s.
fn row_of(key: &str) -> Option<(String, String)> {
    let (row, field) = key.rsplit_once('.')?;
    if component(row).is_some_and(|c| c.fields.contains(&field)) {
        return Some((row.to_owned(), field.to_owned()));
    }
    [MODEL_ROW_PREFIX, PROVIDER_ROW_PREFIX]
        .into_iter()
        .find_map(|prefix| {
            let (id, field) = key.strip_prefix(prefix)?.split_once('.')?;
            (!id.is_empty() && !field.is_empty() && !field.contains('.'))
                .then(|| (format!("{prefix}{id}"), field.to_owned()))
        })
}

/// Tables become dotted keys; every other value, a list included, is a leaf.
fn flatten(out: &mut Vec<(String, Toml)>, prefix: &str, value: Toml) {
    match value {
        Toml::Table(table) => {
            for (k, v) in table {
                let key = if prefix.is_empty() {
                    k
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(out, &key, v);
            }
        }
        leaf => out.push((prefix.to_owned(), leaf)),
    }
}

fn to_json(value: Toml) -> Json {
    match value {
        Toml::String(s) => Json::String(s),
        Toml::Integer(i) => Json::from(i),
        // JSON has no NaN or infinity. A string keeps the value visible and
        // the row refuses it by name; a null would delete the field.
        Toml::Float(f) => serde_json::Number::from_f64(f)
            .map_or_else(|| Json::String(f.to_string()), Json::Number),
        Toml::Boolean(b) => Json::Bool(b),
        Toml::Datetime(d) => Json::String(d.to_string()),
        Toml::Array(items) => Json::Array(items.into_iter().map(to_json).collect()),
        Toml::Table(table) => {
            Json::Object(table.into_iter().map(|(k, v)| (k, to_json(v))).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn place(text: &str) -> RetiredDeclarations {
        place_retired_declarations(Utf8Path::new("/d/x.toml"), text).expect(text)
    }

    #[test]
    fn each_value_is_named_under_the_row_that_holds_it() {
        let got = place(
            "log = \"debug\"\n\
             [explorer]\nprotected_paths = [\"~/A\"]\n\
             [storage.write]\nbusy_timeout_ms = 9\n\
             [storage]\ndb_path = \"/c.db\"\n\
             [models.embed_content]\nmodel = \"m\"\nembedding_dim = 8\n\
             [explorer.nested]\nx = 1\n",
        );
        assert_eq!(
            got,
            RetiredDeclarations {
                moves: vec![
                    RowMove {
                        row: "explorer".into(),
                        keys: vec!["explorer.protected_paths".into()],
                        value: json!({"protected_paths": ["~/A"]}),
                    },
                    RowMove {
                        row: "models.embed_content".into(),
                        keys: vec![
                            "models.embed_content.embedding_dim".into(),
                            "models.embed_content.model".into(),
                        ],
                        value: json!({"model": "m", "embedding_dim": 8}),
                    },
                    RowMove {
                        row: "storage".into(),
                        keys: vec!["storage.db_path".into()],
                        value: json!({"db_path": "/c.db"}),
                    },
                    RowMove {
                        row: "storage.write".into(),
                        keys: vec!["storage.write.busy_timeout_ms".into()],
                        value: json!({"busy_timeout_ms": 9}),
                    },
                ],
                phone_link: vec![],
                unplaced: vec!["explorer.nested.x".into(), "log".into()],
            }
        );
    }

    /// Every key the old shipped `[remote_terminal]` table held lands in the
    /// phone link row's shape; a key it never held, or one nested deeper, is
    /// not placed.
    #[test]
    fn each_remote_terminal_key_is_put_in_the_phone_link_rows_shape() {
        let got = place(
            "[remote_terminal]\nbind = \" 100.64.0.1:4960 \"\norigins = \"tauri://localhost, a://b\"\n\
             osc_selectors = \"0,2,8\"\nrecord_buckets = [64, 256]\ncommands = [\"pty_open\"]\n\
             typing_hold_ms = 400\nno_such_key = 1\n[remote_terminal.deeper]\nx = 1\n",
        );
        let fields: Vec<_> = got
            .phone_link
            .into_iter()
            .map(|m| (m.key, m.fields.expect("fits")))
            .collect();
        let one = |p: &str, v: Json| vec![(p.to_owned(), v)];
        assert_eq!(
            (fields, got.unplaced, got.moves),
            (
                vec![
                    (
                        "remote_terminal.bind".into(),
                        vec![
                            ("/enabled".into(), json!(true)),
                            ("/listen".into(), json!("100.64.0.1:4960")),
                        ]
                    ),
                    (
                        "remote_terminal.commands".into(),
                        one("/commands", json!(["pty_open"]))
                    ),
                    (
                        "remote_terminal.origins".into(),
                        one("/tuning/origins", json!(["tauri://localhost", "a://b"]))
                    ),
                    (
                        "remote_terminal.osc_selectors".into(),
                        one("/tuning/osc_selectors", json!([0, 2, 8]))
                    ),
                    (
                        "remote_terminal.record_buckets".into(),
                        one("/tuning/record_buckets", json!([64, 256]))
                    ),
                    (
                        "remote_terminal.typing_hold_ms".into(),
                        one("/tuning/typing_hold_ms", json!(400))
                    ),
                ],
                vec![
                    "remote_terminal.deeper.x".to_owned(),
                    "remote_terminal.no_such_key".to_owned()
                ],
                vec![],
            )
        );
    }

    /// Each key lands in exactly the row field it meant: every number in
    /// `/tuning/<its own name>`, the rest as listed. A key sent to a
    /// neighbour's field would compare against the wrong value.
    #[test]
    fn each_remote_terminal_key_maps_to_exactly_its_own_field() {
        let mut numbers = 0;
        let mut others = Vec::new();
        for (name, shape, pointers, _) in REMOTE_TERMINAL {
            if matches!(shape, Shape::Number) {
                numbers += 1;
                assert_eq!(*pointers, [format!("/tuning/{name}").as_str()], "{name}");
            } else {
                others.push((*name, pointers.to_vec()));
            }
        }
        assert_eq!(numbers, 20);
        assert_eq!(
            others,
            vec![
                ("bind", vec!["/enabled", "/listen"]),
                ("commands", vec!["/commands"]),
                ("origins", vec!["/tuning/origins"]),
                ("osc_selectors", vec!["/tuning/osc_selectors"]),
                ("record_buckets", vec!["/tuning/record_buckets"]),
            ]
        );
    }

    /// The last shipped template's own `[remote_terminal]` table: every key it
    /// declared carries that value as its old default, in the row's shape, and
    /// `bind`, which it left commented out, carries none.
    #[test]
    fn the_old_template_value_is_each_keys_old_default() {
        let template = format!(
            "[remote_terminal]\n{}\ncommands = {:?}\n",
            "origins = \"tauri://localhost\"\npairing_ttl_secs = 86400\n\
             device_ttl_secs = 2592000\nexpiry_recheck_secs = 60\nreplay_ring_bytes = 262144\n\
             broadcast_chunks = 256\nosc_selectors = \"0,2,8\"\nosc_max_bytes = 4096\n\
             reply_hold_max = 64\ntyping_hold_ms = 400\ntyping_wait_limit_ms = 10000\n\
             typing_queue_max = 256\noutbound_frames = 1024\nconcurrent_calls = 16\n\
             pending_handshakes = 8\nhandshakes_per_source = 30\nhandshake_window_secs = 60\n\
             failed_auths_before_revoke = 3\n\
             record_buckets = [64, 256, 1024, 4096, 16384, 65519]\nkeystroke_tick_ms = 20\n\
             keystroke_chaff_min_ms = 1024\nkeystroke_chaff_max_ms = 3072\n\
             keystroke_record_bytes = 256\nbind = \"100.64.0.1:4960\"",
            OLD_COMMANDS
        );
        let got = place(&template);
        assert_eq!(got.phone_link.len(), 25);
        assert_eq!(OLD_COMMANDS.len(), 116);
        for m in &got.phone_link {
            let fields = m.fields.as_ref().expect("fits");
            if m.key == "remote_terminal.bind" {
                assert_eq!(m.old_default, None);
            } else {
                assert_eq!(m.old_default.as_ref(), Some(fields), "{}", m.key);
            }
        }
    }

    /// A value no phone link field can hold is named by why, never by what
    /// it is: the file may hold a secret where a number belongs.
    #[test]
    fn a_remote_terminal_value_of_the_wrong_kind_is_refused_without_its_value() {
        let got = place(
            "[remote_terminal]\ntyping_hold_ms = \"sk-secret\"\nbind = 4960\nosc_selectors = \"0,x\"\n",
        );
        for m in &got.phone_link {
            let why = m.fields.as_ref().expect_err("refused");
            assert!(!why.contains("sk-secret") && !why.contains("0,x"), "{why}");
        }
        assert_eq!(got.phone_link.len(), 3);
    }

    #[test]
    fn a_field_the_row_lacks_is_not_placed() {
        let got = place("[explorer]\nprotected = []\n[providers.p]\na.b = 1\n");
        assert_eq!(
            (got.moves, got.unplaced),
            (
                vec![],
                vec![
                    "explorer.protected".to_owned(),
                    "providers.p.a.b".to_owned()
                ]
            )
        );
    }

    /// JSON has no NaN or infinity; each stays in the row as the text the file
    /// declared, so the command still carries it and the row refuses it by name.
    #[test]
    fn a_float_json_cannot_hold_is_kept_as_its_text() {
        let got = place("[models.embed_content]\nx = nan\ny = inf\nz = -inf\n");
        assert_eq!(
            got.moves,
            vec![RowMove {
                row: "models.embed_content".into(),
                keys: vec![
                    "models.embed_content.x".into(),
                    "models.embed_content.y".into(),
                    "models.embed_content.z".into(),
                ],
                value: json!({"x": "NaN", "y": "inf", "z": "-inf"}),
            }]
        );
    }

    #[test]
    fn text_that_is_not_toml_is_refused_naming_the_file() {
        let err = place_retired_declarations(Utf8Path::new("/d/x.toml"), "[editor\nfont = ")
            .expect_err("not toml");
        assert!(
            matches!(&err, ConfigError::ParseToml { path, .. } if path == "/d/x.toml"),
            "{err:?}"
        );
    }
}

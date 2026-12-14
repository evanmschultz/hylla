//! Hylla graph and settings commands over RPC.
//!
//! Each arm calls the desktop's own `#[tauri::command]` function with the
//! managed state, so a phone call and a webview call cannot answer
//! differently. Arguments are read by the camelCase key the webview sends,
//! under Tauri's own rules: an absent key is `None` for an optional argument
//! and a refusal naming the key otherwise.

use serde::de::{DeserializeOwned, Deserializer, Error as _, Visitor};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime, State};

use super::{Args, Reply, Table};
use crate::hylla::{self, HyllaState};
use crate::modules::workspace::WorkspaceRegistry;
use crate::{attachments, bell, settings_cmds, settings_groups, trust};

/// One named argument of one command, deserialized as Tauri's `CommandItem`
/// does, so the phone meets the webview's refusals word for word.
struct Item<'a> {
    cmd: &'static str,
    key: &'static str,
    args: &'a Args,
}

impl<'a> Item<'a> {
    fn json(&self) -> serde_json::Result<&'a Value> {
        match self.args {
            Args::Raw { .. } => Err(self.bytes_payload()),
            Args::Json(map) => map.get(self.key).ok_or_else(|| {
                serde_json::Error::custom(format!(
                    "command {} missing required key {}",
                    self.cmd, self.key
                ))
            }),
        }
    }

    fn bytes_payload(&self) -> serde_json::Error {
        serde_json::Error::custom(format!(
            "command {} expected a value for key {} but the IPC call used a bytes payload",
            self.cmd, self.key
        ))
    }
}

macro_rules! pass {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, Self::Error> {
            self.json()?.$method($($arg,)* visitor)
        }
    )*};
}

impl<'de> Deserializer<'de> for Item<'de> {
    type Error = serde_json::Error;

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.args {
            Args::Raw { .. } => Err(self.bytes_payload()),
            Args::Json(map) => match map.get(self.key) {
                Some(value) => value.deserialize_option(visitor),
                None => visitor.visit_none(),
            },
        }
    }

    pass! {
        deserialize_any(), deserialize_bool(), deserialize_i8(), deserialize_i16(),
        deserialize_i32(), deserialize_i64(), deserialize_u8(),
        deserialize_u16(), deserialize_u32(), deserialize_u64(),
        deserialize_f32(), deserialize_f64(), deserialize_char(), deserialize_str(),
        deserialize_string(), deserialize_bytes(), deserialize_byte_buf(),
        deserialize_unit(), deserialize_unit_struct(name: &'static str),
        deserialize_newtype_struct(name: &'static str), deserialize_seq(),
        deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize), deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
        deserialize_enum(name: &'static str, variants: &'static [&'static str]),
        deserialize_identifier(), deserialize_ignored_any(),
    }
}

fn arg<T: DeserializeOwned>(
    cmd: &'static str,
    key: &'static str,
    args: &Args,
) -> Result<T, String> {
    T::deserialize(Item { cmd, key, args })
        .map_err(|e| format!("invalid args `{key}` for command `{cmd}`: {e}"))
}

/// A string error arrives as itself; a structured one as its JSON text, the
/// one form a string-carrying ERR frame can hold without losing its fields.
fn error_text<E: Serialize>(err: E) -> String {
    match serde_json::to_value(&err) {
        Ok(Value::String(text)) => text,
        Ok(value) => value.to_string(),
        Err(e) => e.to_string(),
    }
}

fn answer<T: Serialize, E: Serialize>(got: Result<T, E>) -> Result<Reply, String> {
    let ok = got.map_err(error_text)?;
    as_webview_sees(&ok).map(Reply::Json)
}

/// Tauri hands the webview `serde_json::to_string` of the answer, and the frame
/// re-prints a `Value`, so the `Value` must print that exact text. Parsing the
/// text keeps an `f32` at its short form, which `to_value` would widen; for an
/// `f64` the parser, lacking `float_roundtrip`, can land a ULP off, where
/// `to_value` is exact. A mismatch in both is refused rather than sent altered.
fn as_webview_sees<T: Serialize>(ok: &T) -> Result<Value, String> {
    let text = serde_json::to_string(ok).map_err(|e| e.to_string())?;
    let prints = |value: &Value| serde_json::to_string(value).is_ok_and(|t| t == text);
    let parsed: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if prints(&parsed) {
        return Ok(parsed);
    }
    let direct = serde_json::to_value(ok).map_err(|e| e.to_string())?;
    if prints(&direct) {
        return Ok(direct);
    }
    Err("the answer's numbers do not survive the JSON frame exactly".to_owned())
}

/// A desktop that failed to build its graph backend refuses the launch, so a
/// missing state is a wiring defect; it is still an answer, never a panic.
fn managed<R: Runtime>(app: &AppHandle<R>) -> Result<State<'_, HyllaState>, String> {
    app.try_state::<HyllaState>()
        .ok_or_else(|| "the Hylla graph backend is not running on this desktop".to_owned())
}

/// `key`s are the webview's camelCase names, in the command's parameter order.
macro_rules! remote {
    ($table:expr, $app:expr, $($module:ident::$cmd:ident($($key:literal),*)),* $(,)?) => {$({
        let app = $app.clone();
        $table.add(stringify!($cmd), move |args: Args, _| {
            let app = app.clone();
            async move {
                // An argument-less command reads nothing from its args.
                let _ = &args;
                let state = managed(&app)?;
                answer(
                    $module::$cmd(state, $(arg(stringify!($cmd), $key, &args)?),*).await,
                )
            }
        });
    })*};
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    remote!(
        table,
        app,
        hylla::hylla_list_artifacts(),
        hylla::hylla_graph_view("query"),
        hylla::hylla_flow_view("query"),
        hylla::hylla_search("query"),
        hylla::hylla_node_detail("scope", "id"),
        hylla::hylla_graph_stats("scope"),
        hylla::hylla_graph_head("scope"),
        hylla::hylla_ingest_start("request"),
        hylla::hylla_ingest_choices(),
        hylla::hylla_ingest_type_default_set("request"),
        hylla::hylla_enrichment_coverage("artifact"),
        trust::hylla_trust_check("path"),
        trust::hylla_trust_set("path", "kind", "decision"),
        trust::hylla_trust_list("limit"),
        // The owner's answer about one linked file, by attachment id only:
        // the phone shows the same prompt the computer does. Listing and
        // removing decisions stay on the computer, where Settings shows them.
        attachments::hylla_attachment_trust_set("attachmentId", "decision"),
        // What the phone reads before it opens a linked file where every file
        // opens: the file's facts and the owner's answer, by attachment id.
        attachments::hylla_attachment_trust("attachmentId"),
        // What a linked file reads as by its pin, by attachment id only; its
        // bytes come in parts through `hylla_attachment_read`.
        attachments::hylla_link_read("attachmentId"),
        // The `[[` picker's pages and a card's link status: names and
        // facts only, never a file's bytes.
        attachments::hylla_link_candidates("request"),
        attachments::hylla_link_status("cardId"),
        settings_cmds::hylla_harness_list(),
        settings_cmds::hylla_harness_upsert("profile"),
        settings_cmds::hylla_harness_delete("name"),
        settings_cmds::hylla_prompt_list("promptGroup"),
        settings_cmds::hylla_prompt_upsert("promptGroup", "nodeType", "action", "template"),
        settings_cmds::hylla_prompt_get("promptGroup", "nodeType", "action"),
        settings_cmds::hylla_prompt_delete("promptGroup", "nodeType", "action"),
        settings_groups::hylla_group_create("name", "description"),
        settings_groups::hylla_group_get("name"),
        settings_groups::hylla_group_list(),
        settings_groups::hylla_group_delete("name"),
        settings_cmds::hylla_model_settings_list(),
        settings_cmds::hylla_model_settings_upsert("setting", "createOnly"),
        settings_cmds::hylla_model_settings_delete("algoId"),
        settings_cmds::hylla_concept_analogy_policy_get(),
        settings_cmds::hylla_concept_analogy_policy_set("policy", "expected"),
        settings_cmds::hylla_provider_settings_list(),
        settings_cmds::hylla_provider_settings_upsert("setting", "createOnly"),
        settings_cmds::hylla_provider_settings_delete("providerId"),
        settings_cmds::hylla_workflow_events("after", "runId", "limit"),
        settings_cmds::hylla_kanban_board(),
        settings_cmds::hylla_kanban_board_mark(),
        settings_cmds::hylla_kanban_card("cardId"),
        settings_cmds::hylla_kanban_card_graph("cardId"),
        settings_cmds::hylla_kanban_board_graph("includeArchived"),
        // The lazy board: the light list then only changes, the Archived lane
        // when it is opened, and how often to ask. Nothing heavier crosses.
        settings_cmds::hylla_kanban_board_since("request"),
        settings_cmds::hylla_kanban_archived("request"),
        settings_cmds::hylla_board_sync_settings(),
        // The declared columns alone, for the delivery policy's choices on
        // the phone: no board read rides on opening that section.
        settings_cmds::hylla_board_columns(),
        settings_cmds::hylla_board_search("request"),
        settings_cmds::hylla_board_search_retry(),
        settings_cmds::hylla_board_delivery_settings_get(),
        settings_cmds::hylla_board_delivery_settings_set("settings"),
        settings_cmds::hylla_card_delete("request"),
        settings_cmds::hylla_card_move("request"),
        settings_cmds::hylla_card_archive("request"),
        // The person's board control reaches the phone as it reaches the
        // desktop: the phone uses the board fully.
        settings_cmds::hylla_card_restore("request"),
        settings_cmds::hylla_card_pin("request"),
        settings_cmds::hylla_card_style("request"),
        settings_cmds::hylla_card_reparent("request"),
        settings_cmds::hylla_card_history("cardId"),
        settings_cmds::hylla_board_column("request"),
        settings_cmds::hylla_board_archived_lane("request"),
        settings_cmds::hylla_board_sub_cards("request"),
        settings_cmds::hylla_board_session_remove("request"),
        settings_cmds::hylla_board_tag("request"),
        // The person's drafts, so the phone and the iPad open what the Mac
        // or each other started.
        settings_cmds::hylla_draft_get("request"),
        settings_cmds::hylla_draft_save("request"),
        settings_cmds::hylla_draft_clear("request"),
        settings_cmds::hylla_workflow_upsert("definition"),
        settings_cmds::hylla_workflow_list(),
        settings_cmds::hylla_workflow_get("id"),
        settings_cmds::hylla_routes_set("route"),
        settings_cmds::hylla_routes_list(),
        settings_cmds::hylla_shipped_differences(),
        settings_cmds::hylla_shipped_reset("id"),
    );
    register_new_attachments(table, app);
    register_bell(table, app);
    // The one arm that answers raw bytes. It takes an attachment id and an
    // offset and nothing else, so the phone reaches only files a card already
    // points at, never a path of its own; and it shares the webview command's
    // lookup and checks. One answer on the link carries at most one frame, so
    // a file larger than that arrives as parts the phone asks for in turn.
    let app = app.clone();
    table.add(
        "hylla_attachment_read",
        move |args: Args, out: super::Outbound| {
            let app = app.clone();
            async move {
                const CMD: &str = "hylla_attachment_read";
                let state = managed(&app)?;
                let id: String = arg(CMD, "attachmentId", &args)?;
                let offset: u64 = arg(CMD, "offset", &args)?;
                // This read is already paged, so each page fits one answer
                // frame and is never held a second time as a split.
                crate::attachments::phone_attachment_part(&state, &id, offset, out.reply_room())
                    .await
                    .map(Reply::Raw)
            }
        },
    );
}

/// The bell's notices: the phone reads and changes the one list the desktop
/// keeps, and a change it makes tells every desktop window and phone, as the
/// webview's own commands do. Written out because the writes need the app to
/// tell, which `remote!` does not hand an arm.
fn register_bell<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    let preference_app = app.clone();
    table.add("hylla_notice_read_sync_get", move |_: Args, _| {
        let app = preference_app.clone();
        async move { answer(crate::notices::hylla_notice_read_sync_get(managed(&app)?).await) }
    });
    let preference_app = app.clone();
    table.add("hylla_notice_read_sync_set", move |args: Args, _| {
        let app = preference_app.clone();
        async move {
            let preference = arg("hylla_notice_read_sync_set", "preference", &args)?;
            answer(
                crate::notices::notice_read_sync_set_told(
                    &app,
                    managed(&app)?.settings(),
                    &preference,
                )
                .await,
            )
        }
    });
    let list_app = app.clone();
    table.add("hylla_bell_list", move |_: Args, _| {
        let app = list_app.clone();
        async move { answer(bell::list(managed(&app)?.work()).await) }
    });
    let add_app = app.clone();
    table.add("hylla_bell_add", move |args: Args, _| {
        let app = add_app.clone();
        async move {
            let notice = arg("hylla_bell_add", "notice", &args)?;
            answer(bell::add_told(&app, managed(&app)?.work(), notice).await)
        }
    });
    let read_app = app.clone();
    table.add("hylla_bell_read", move |args: Args, _| {
        let app = read_app.clone();
        async move {
            let ids: Vec<String> = arg("hylla_bell_read", "ids", &args)?;
            answer(bell::read_told(&app, managed(&app)?.work(), &ids).await)
        }
    });
    let clear_app = app.clone();
    table.add("hylla_bell_clear", move |args: Args, _| {
        let app = clear_app.clone();
        async move {
            let ids: Vec<String> = arg("hylla_bell_clear", "ids", &args)?;
            answer(bell::clear_told(&app, managed(&app)?.work(), &ids).await)
        }
    });
}

/// The desktop's open folders, which a new attachment's folder must be inside,
/// as its file commands require.
fn open_folders<R: Runtime>(app: &AppHandle<R>) -> Result<State<'_, WorkspaceRegistry>, String> {
    app.try_state::<WorkspaceRegistry>()
        .ok_or_else(|| "the desktop's folder registry is not running".to_owned())
}

/// The arms that name a place on the computer: where a new file goes,
/// choosing that place, the file's bytes in parts, and the files a card or an
/// answer links to. Each takes the desktop's open folders as well as its
/// graph state, so they are written out rather than made by `remote!`. Files
/// the phone adds go where the desktop's own go, through the same calls, so
/// the phone has no path the desktop lacks.
fn register_new_attachments<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    let attach_app = app.clone();
    table.add("hylla_card_attach", move |args: Args, _| {
        let app = attach_app.clone();
        async move {
            let request = arg("hylla_card_attach", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::hylla_card_attach(state, registry, request).await)
        }
    });
    let create_app = app.clone();
    table.add("hylla_card_create", move |args: Args, _| {
        let app = create_app.clone();
        async move {
            let request = arg("hylla_card_create", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::hylla_card_create(state, registry, request).await)
        }
    });
    let comment_app = app.clone();
    table.add("hylla_card_comment", move |args: Args, _| {
        let app = comment_app.clone();
        async move {
            let request = arg("hylla_card_comment", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::hylla_card_comment(state, registry, request).await)
        }
    });
    let answer_app = app.clone();
    table.add("hylla_card_answer", move |args: Args, _| {
        let app = answer_app.clone();
        async move {
            let request = arg("hylla_card_answer", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(hylla::hylla_card_answer(state, registry, request).await)
        }
    });
    // An edit's links name paths, checked against the open folders as the
    // files a comment links are.
    let edit_app = app.clone();
    table.add("hylla_card_edit", move |args: Args, _| {
        let app = edit_app.clone();
        async move {
            let request = arg("hylla_card_edit", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(settings_cmds::hylla_card_edit(state, registry, request).await)
        }
    });
    // A path the phone names, so it is checked against the open folders as
    // a file it attaches is.
    let probe_app = app.clone();
    table.add("hylla_link_probe", move |args: Args, _| {
        let app = probe_app.clone();
        async move {
            let request = arg("hylla_link_probe", "request", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::hylla_link_probe(state, registry, request).await)
        }
    });
    let place_app = app.clone();
    table.add("hylla_attachment_place", move |args: Args, _| {
        let app = place_app.clone();
        async move {
            const CMD: &str = "hylla_attachment_place";
            let dir: String = arg(CMD, "dir", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::attachment_place_impl(&state, &registry, &dir).await)
        }
    });
    let choose_app = app.clone();
    table.add("hylla_attachment_place_choose", move |args: Args, _| {
        let app = choose_app.clone();
        async move {
            const CMD: &str = "hylla_attachment_place_choose";
            let project: String = arg(CMD, "project", &args)?;
            let folder: Option<String> = arg(CMD, "folder", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(
                attachments::attachment_place_choose_impl(
                    &state,
                    &registry,
                    &project,
                    folder.as_deref(),
                )
                .await,
            )
        }
    });
    // The phone saves where the desktop does: it reads the project the
    // desktop has open, and a project it chooses opens on the desktop too.
    let open_app = app.clone();
    table.add("hylla_open_project", move |_args: Args, _| {
        let app = open_app.clone();
        async move {
            let state = managed(&app)?;
            let read = attachments::open_project_impl(&state).await;
            if let Ok((open, true)) = &read {
                attachments::announce_open_project(&app, open);
            }
            answer(read.map(|(open, _)| open))
        }
    });
    let open_set_app = app.clone();
    table.add("hylla_open_project_set", move |args: Args, _| {
        let app = open_set_app.clone();
        async move {
            const CMD: &str = "hylla_open_project_set";
            let dir: String = arg(CMD, "dir", &args)?;
            let chosen: Option<bool> = arg(CMD, "chosen", &args)?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            let set = attachments::open_project_set_impl(
                &state,
                &registry,
                &dir,
                chosen.unwrap_or(false),
            )
            .await;
            if let Ok((open, true)) = &set {
                attachments::announce_open_project(&app, open);
            }
            answer(set.map(|(open, _)| open))
        }
    });
    // Raw, as the webview's own call is: the part's bytes are the body, and
    // which file they belong to rides in a header. One frame carries one
    // part, so a photo larger than a frame arrives in several.
    let save_app = app.clone();
    table.add("hylla_attachment_save", move |args: Args, _| {
        let app = save_app.clone();
        async move {
            let Args::Raw { headers, body } = args else {
                return Err(
                    "command hylla_attachment_save expected a raw body with its part header"
                        .to_owned(),
                );
            };
            let part = headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(attachments::PART_HEADER))
                .map(|(_, value)| value.clone())
                .ok_or_else(|| {
                    format!(
                        "command hylla_attachment_save is missing its {} header",
                        attachments::PART_HEADER
                    )
                })?;
            let (state, registry) = (managed(&app)?, open_folders(&app)?);
            answer(attachments::attachment_save_impl(&state, &registry, &part, &body).await)
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use hylla_config::{Cascade, Layer};
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};
    use tauri::Manager;

    use super::super::frames::{DesktopFrame, PhoneFrame};
    use super::super::Table;
    use crate::hylla::{self, HyllaState};
    use crate::modules::remote::mock_app_handle;
    use crate::modules::remote::testing::{self, Served};
    use crate::modules::workspace::WorkspaceRegistry;
    use crate::{attachments, bell, settings_cmds, settings_groups, trust};

    type Ws = testing::Phone;

    const ORIGIN: &str = "tauri://localhost";

    /// This group's slice of the full-app list: every `hylla_*` entry.
    fn example_hylla_commands() -> BTreeSet<String> {
        hylla_settings::shipped_full_app_commands()
            .expect("the full-app list parses")
            .into_iter()
            .filter(|c| c.starts_with("hylla_"))
            .collect()
    }

    fn registered() -> BTreeSet<String> {
        let mut table = Table::default();
        super::register(&mut table, &mock_app_handle());
        table.arms.keys().map(|k| (*k).to_owned()).collect()
    }

    #[test]
    fn the_phone_can_read_and_change_the_read_sync_preference() {
        let arms = registered();
        for command in ["hylla_notice_read_sync_get", "hylla_notice_read_sync_set"] {
            assert!(
                arms.contains(command),
                "missing phone preference arm: {command}"
            );
        }
    }

    #[test]
    fn every_command_in_the_example_allowlist_has_a_dispatch_arm() {
        let example = example_hylla_commands();
        let arms = registered();
        assert!(!example.is_empty(), "the example lists no hylla_* command");
        assert_eq!(
            (
                example.difference(&arms).collect::<Vec<_>>(),
                arms.difference(&example).collect::<Vec<_>>(),
            ),
            (Vec::<&String>::new(), Vec::<&String>::new()),
            "(listed without an arm, armed without a listing)"
        );
    }

    /// Without the graph backend every arm answers with the refusal, not a panic.
    #[tokio::test]
    async fn an_arm_on_a_desktop_without_the_graph_backend_refuses_naming_it() {
        // The outbound queue takes a connection number from the shared counter.
        let _fresh = testing::fresh();
        let mut table = Table::default();
        super::register(&mut table, &mock_app_handle());
        let arm = table.arms.get("hylla_harness_list").expect("an arm");
        let (out, _queued) = super::super::Outbound::new(
            1,
            super::super::frames::shipped_max_frame(),
            super::super::tests::parts(),
            None,
        );
        let got = arm(super::super::Args::Json(serde_json::Map::new()), out).await;
        assert!(
            matches!(&got, Err(m) if m.contains("graph backend is not running")),
            "{:?}",
            got.map(|_| "answered")
        );
    }

    /// The text the webview would parse is the text the frame prints.
    #[test]
    fn an_answer_prints_as_tauri_prints_it() {
        let printed = |v: Value| serde_json::to_string(&v).expect("prints");
        assert_eq!(
            (
                super::as_webview_sees(&55.299_686_f32).map(printed),
                super::as_webview_sees(&(0.1_f64 + 0.2)).map(printed),
            ),
            (
                Ok("55.299686".to_owned()),
                Ok("0.30000000000000004".to_owned())
            ),
        );
    }

    fn declaration(commands: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", "262144"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", "67108864"),
                ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
                ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
                ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
                ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", commands),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    async fn phone(server: &Served) -> Ws {
        Ws::pair(server, super::super::PATH).await
    }

    type Answer = Result<Value, String>;

    struct Phone {
        ws: Ws,
        next_id: u32,
    }

    impl Phone {
        async fn send(&mut self, frame: impl FnOnce(u32) -> PhoneFrame) -> Result<Value, String> {
            self.next_id += 1;
            let id = self.next_id;
            let bytes = frame(id).encode().expect("the CALL encodes");
            self.ws.send(&bytes).await;
            let answer = tokio::time::timeout(Duration::from_secs(60), self.ws.recv())
                .await
                .expect("an answer in time");
            let Ok(b) = answer else {
                panic!("call {id}: not a binary answer: {answer:?}");
            };
            match DesktopFrame::decode(&b).expect("a desktop frame") {
                DesktopFrame::OkJson { id: got, value } if got == id => Ok(value),
                // Raw bytes compare as the byte list the direct call's bytes make.
                DesktopFrame::OkRaw { id: got, bytes } if got == id => Ok(json!(bytes)),
                DesktopFrame::Error { id: got, message } if got == id => Err(message),
                // Larger than one part: read it whole, as the phone's client does.
                DesktopFrame::OkSplit { id: got, split } if got == id => {
                    let mut body = Vec::new();
                    while (body.len() as u64) < split.total_bytes {
                        let part = self.part(split.token, body.len()).await?;
                        assert!(!part.is_empty(), "a part before the end is never empty");
                        body.extend_from_slice(&part);
                    }
                    Ok(match split.kind {
                        super::super::frames::SplitKind::Json => {
                            serde_json::from_slice(&body).expect("the held answer is JSON")
                        }
                        super::super::frames::SplitKind::Raw => json!(body),
                    })
                }
                other => panic!("call {id}: unexpected answer {other:?}"),
            }
        }

        /// One part of a held answer: always one frame, never itself split.
        async fn part(&mut self, token: u32, offset: usize) -> Result<Vec<u8>, String> {
            self.next_id += 1;
            let id = self.next_id;
            let frame = PhoneFrame::Call {
                id,
                cmd: "rpc_part".to_owned(),
                args: json!({"token": token, "offset": offset})
                    .as_object()
                    .cloned()
                    .expect("an object"),
            };
            self.ws.send(&frame.encode().expect("encodes")).await;
            let b = tokio::time::timeout(Duration::from_secs(60), self.ws.recv())
                .await
                .expect("a part in time")
                .expect("a binary part");
            match DesktopFrame::decode(&b).expect("a desktop frame") {
                DesktopFrame::OkRaw { id: got, bytes } if got == id => Ok(bytes),
                DesktopFrame::Error { id: got, message } if got == id => Err(message),
                other => panic!("part {id}: unexpected answer {other:?}"),
            }
        }

        async fn call(&mut self, cmd: &str, args: Value) -> Result<Value, String> {
            let Value::Object(args) = args else {
                panic!("args are a JSON object")
            };
            self.send(|id| PhoneFrame::Call {
                id,
                cmd: cmd.to_owned(),
                args,
            })
            .await
        }

        /// A call whose answer is raw bytes that fit one frame, kept as
        /// bytes: no JSON list of a large file's every byte is ever made.
        async fn bytes(&mut self, cmd: &str, args: Value) -> Result<Vec<u8>, String> {
            let Value::Object(args) = args else {
                panic!("args are a JSON object")
            };
            self.next_id += 1;
            let id = self.next_id;
            let frame = PhoneFrame::Call {
                id,
                cmd: cmd.to_owned(),
                args,
            };
            self.ws.send(&frame.encode().expect("encodes")).await;
            let b = tokio::time::timeout(Duration::from_secs(60), self.ws.recv())
                .await
                .expect("an answer in time")
                .expect("a binary answer");
            match DesktopFrame::decode(&b).expect("a desktop frame") {
                DesktopFrame::OkRaw { id: got, bytes } if got == id => Ok(bytes),
                DesktopFrame::Error { id: got, message } if got == id => Err(message),
                other => panic!("call {id}: not one frame of bytes: {other:?}"),
            }
        }

        async fn raw(&mut self, cmd: &str) -> Result<Value, String> {
            self.raw_with(cmd, Vec::new(), b"{}").await
        }

        async fn raw_with(
            &mut self,
            cmd: &str,
            headers: Vec<(String, String)>,
            body: &[u8],
        ) -> Result<Value, String> {
            self.send(|id| PhoneFrame::CallRaw {
                id,
                cmd: cmd.to_owned(),
                headers,
                body: body.to_vec(),
            })
            .await
        }

        /// One part of a new attachment, as the phone sends it.
        async fn save_part(&mut self, part: &Value, body: &[u8]) -> Result<Value, String> {
            self.raw_with(
                "hylla_attachment_save",
                vec![(crate::attachments::PART_HEADER.to_owned(), part.to_string())],
                body,
            )
            .await
        }
    }

    /// The direct answer passed through the same JSON text the frame carries.
    /// This decoder parses floats without `float_roundtrip`, so a score can
    /// land one ULP off the value it was printed from; the phone's
    /// `JSON.parse` does not, and equal text is what equal answers means here.
    fn wire<T: serde::Serialize>(ok: T) -> Value {
        let text = serde_json::to_string(&ok).expect("the answer serializes");
        serde_json::from_str(&text).expect("the answer parses")
    }

    /// What the desktop webview receives from the same command: the `Ok` value
    /// as serde renders it, and a string error as itself.
    fn seen<T: serde::Serialize>(got: Result<T, String>) -> Result<Value, String> {
        got.map(wire)
    }

    /// A structured error reaches the phone as its serialized JSON text.
    fn seen_typed<T: serde::Serialize, E: serde::Serialize>(
        got: Result<T, E>,
    ) -> Result<Value, String> {
        got.map(wire)
            .map_err(|e| serde_json::to_string(&e).expect("the error serializes"))
    }

    fn from<T: DeserializeOwned>(v: &Value) -> T {
        serde_json::from_value(v.clone()).expect("the test's own args deserialize")
    }

    fn fixture_repo(dir: &std::path::Path) -> String {
        std::fs::write(
            dir.join("lib.rs"),
            "fn alpha() -> i32 { beta() }\nfn beta() -> i32 { 1 }\nfn gamma() -> i32 { 2 }\n",
        )
        .expect("write the fixture");
        dir.to_str().expect("utf-8 fixture").to_owned()
    }

    /// A thresholds row of `models` entries whose ids are as long as real
    /// provider-prefixed model ids. Scores are exact in binary, so equal text
    /// is equal value through this test's float parser (see [`wire`]).
    fn thresholds_row(models: usize) -> Value {
        let thresholds: serde_json::Map<String, Value> = (0..models)
            .map(|i| {
                (
                    format!("openrouter/provider-{i:04}/text-embedding-3-large-2026-09-30-preview"),
                    json!({"embed": 0.375, "judge": 0.625}),
                )
            })
            .collect();
        json!({"thresholds": thresholds, "budget": 4_294_967_295_u32})
    }

    /// The thresholds row over the phone link's bounded frames, at
    /// the shipped bounds: a realistic row (a few dozen models) fits one
    /// answer part and comes back as stored; a row larger than one part, far
    /// past what anyone declares, still crosses whole in parts both ways.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_thresholds_row_crosses_the_phone_link_whole_at_realistic_and_larger_sizes() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let commands = example_hylla_commands()
            .into_iter()
            .collect::<Vec<_>>()
            .join(",");
        let server = testing::serve(&declaration(&commands), &handle)
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let accepted = p.call("rpc_split_accept", json!({})).await;
        let part_bytes = accepted
            .as_ref()
            .ok()
            .and_then(|v| v["part_bytes"].as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_else(|| panic!("the link splits answers: {accepted:?}"));
        let max_frame = super::super::frames::shipped_max_frame();

        // Each write names the row read before it, so a call carries two rows.
        let mut read = Value::Null;
        for (models, one_part) in [(48, true), (3_000, false)] {
            let row = thresholds_row(models);
            let size = serde_json::to_vec(&row).expect("prints").len();
            assert_eq!(
                size < part_bytes,
                one_part,
                "{models} models print {size} bytes against a {part_bytes}-byte part"
            );
            // The phone's call carries the row and the one it read whole, in
            // one frame.
            let args = json!({"policy": row, "expected": read});
            let call = PhoneFrame::Call {
                id: 0,
                cmd: "hylla_concept_analogy_policy_set".to_owned(),
                args: args.as_object().cloned().expect("object"),
            };
            let framed = call.encode_within(max_frame).expect("within the frame");
            assert!(
                framed.len() < max_frame,
                "{models} models: {}",
                framed.len()
            );

            let stored = p.call("hylla_concept_analogy_policy_set", args).await;
            assert_eq!(stored, Ok(row.clone()), "{models} models stored");
            read = row.clone();
            let read = p.call("hylla_concept_analogy_policy_get", json!({})).await;
            assert_eq!(read, Ok(row.clone()), "{models} models read back whole");
            let desk = seen(settings_cmds::hylla_concept_analogy_policy_get(st()).await);
            assert_eq!(desk, Ok(row), "the desktop reads the row the phone wrote");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn c_group_over_rpc_equals_the_direct_call() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let repo = fixture_repo(repo_dir.path());
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();

        let commands = example_hylla_commands()
            .into_iter()
            .collect::<Vec<_>>()
            .join(",");
        let server = testing::serve(&declaration(&commands), &handle)
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        // As the phone's client does first on every link: answers larger than
        // one part may now come split, and are read whole below.
        let accepted = p.call("rpc_split_accept", json!({})).await;
        assert!(
            matches!(&accepted, Ok(v) if v["part_bytes"] == 262_144),
            "{accepted:?}"
        );

        let mut pairs: Vec<(&str, Answer, Answer)> = Vec::new();
        let art_a = json!({"artifact_id": "github.com/hylla-io/phone-a", "branch": "main"});
        let art_b = json!({"artifact_id": "github.com/hylla-io/phone-b", "branch": "main"});
        let scope_a = json!({"Artifact": art_a});

        // Each section below is its own boxed future. One async body awaiting
        // every command inline holds a stack slot for each call's future in one
        // unoptimized frame, which outgrows a 2 MiB test thread on Linux.
        Box::pin(async {
            // Graph: the phone ingests A, the desktop ingests the same bytes as B.
            let ingest = |artifact: &Value| {
                json!({
                    "repo": repo,
                    "artifact": artifact,
                    "version": "0.0.1",
                    "artifact_type": "code",
                    "prompt_profile": "default",
                })
            };
            let mut r = p
                .call("hylla_ingest_start", json!({"request": ingest(&art_a)}))
                .await;
            let mut d = seen_typed(hylla::hylla_ingest_start(st(), from(&ingest(&art_b))).await);
            assert!(
                matches!(&r, Ok(v) if v["nodes_written"].as_u64() > Some(0)),
                "the phone's ingest wrote nothing: {r:?}"
            );
            // Each summary names the artifact its own call ingested, A or B:
            // check each, then compare the rest of the two answers.
            for (answer, artifact) in [(&mut r, &art_a), (&mut d, &art_b)] {
                let Ok(Value::Object(summary)) = answer else {
                    panic!("an ingest answers a summary: {answer:?}");
                };
                assert_eq!(summary.remove("artifact").as_ref(), Some(artifact));
            }
            pairs.push(("hylla_ingest_start", r, d));

            let r = p.call("hylla_ingest_choices", json!({})).await;
            let d = seen(hylla::hylla_ingest_choices(st()).await);
            pairs.push(("hylla_ingest_choices", r, d));

            let choice = json!({"artifact_type": "code", "prompt_set": "default"});
            let r = p
                .call(
                    "hylla_ingest_type_default_set",
                    json!({"request": choice.clone()}),
                )
                .await;
            let d = seen(hylla::hylla_ingest_type_default_set(st(), from(&choice)).await);
            pairs.push(("hylla_ingest_type_default_set", r, d));

            let r = p.call("hylla_list_artifacts", json!({})).await;
            let d = seen(hylla::hylla_list_artifacts(st()).await);
            pairs.push(("hylla_list_artifacts", r, d));

            // `true`, because this is the field the CONCEPT PANE rides and the phone
            // is the surface that silently lost it last time. The relay carries the
            // whole `query` opaquely, so a `false` here would leave the one flag the
            // pane depends on unexercised on the phone leg.
            let view = json!({"scope": scope_a, "kinds": [], "include_concept_groups": true});
            let r = p.call("hylla_graph_view", json!({"query": view})).await;
            let d = seen(hylla::hylla_graph_view(st(), from(&view)).await);
            let node_id = r.as_ref().expect("a graph view")["nodes"][0]["id"].clone();
            pairs.push(("hylla_graph_view", r, d));

            let flow = json!({"scope": scope_a, "request": {"focus": node_id, "hops_up": 2}});
            let r = p.call("hylla_flow_view", json!({"query": flow})).await;
            let d = seen(hylla::hylla_flow_view(st(), from(&flow)).await);
            assert!(
                matches!(&r, Ok(v) if v["focus"] == node_id && v["missing_focus"] == false),
                "{r:?}"
            );
            pairs.push(("hylla_flow_view", r, d));

            let r = p
                .call(
                    "hylla_node_detail",
                    json!({"scope": scope_a, "id": node_id}),
                )
                .await;
            let d = seen(hylla::hylla_node_detail(st(), from(&scope_a), from(&node_id)).await);
            pairs.push(("hylla_node_detail", r, d));

            let search = json!({
                "query": "alpha", "fields": [], "imports": null, "language": null, "kind": null,
                "scope": scope_a, "snapshot": null, "after": null
            });
            let r = p.call("hylla_search", json!({"query": search})).await;
            let d = seen(hylla::hylla_search(st(), from(&search)).await);
            pairs.push(("hylla_search", r, d));

            let r = p.call("hylla_graph_stats", json!({"scope": scope_a})).await;
            let d = seen(hylla::hylla_graph_stats(st(), Some(from(&scope_a))).await);
            pairs.push(("hylla_graph_stats", r, d));
            // An omitted optional key is `None`, as Tauri reads it.
            let r = p.call("hylla_graph_stats", json!({})).await;
            let d = seen(hylla::hylla_graph_stats(st(), None).await);
            pairs.push(("hylla_graph_stats(no scope)", r, d));

            let r = p.call("hylla_graph_head", json!({"scope": scope_a})).await;
            let d = seen(hylla::hylla_graph_head(st(), Some(from(&scope_a))).await);
            pairs.push(("hylla_graph_head", r, d));

            let r = p
                .call("hylla_enrichment_coverage", json!({"artifact": art_a}))
                .await;
            let d = seen(hylla::hylla_enrichment_coverage(st(), from(&art_a)).await);
            pairs.push(("hylla_enrichment_coverage", r, d));
        })
        .await;

        Box::pin(async {
            let answer = json!({
                "card_id": "hylla.work@main/card/no-such-card",
                "question_id": "hylla.work@main/question/q",
                "text": "yes",
                "to": ["orchestrator"]
            });
            let r = p
                .call("hylla_card_answer", json!({"request": answer}))
                .await;
            let d = seen(
                hylla::hylla_card_answer(st(), handle.state::<WorkspaceRegistry>(), from(&answer))
                    .await,
            );
            assert!(r.is_err(), "an unknown card is refused: {r:?}");
            pairs.push(("hylla_card_answer", r, d));

            let attachment = seed_attachment(st().work(), root.path()).await;
            // Not asked yet: both are refused, with the same facts.
            let r = p
                .call(
                    "hylla_attachment_read",
                    json!({"attachmentId": attachment.id.as_str(), "offset": 0}),
                )
                .await;
            let d = seen_typed(
                crate::attachments::attachment_part_desktop(
                    &st(),
                    attachment.id.as_str(),
                    0,
                    usize::MAX,
                )
                .await,
            );
            assert!(
                matches!(&r, Err(m) if m.contains("\"state\":\"unknown\"")),
                "an unasked file is refused with its facts: {r:?}"
            );
            pairs.push(("hylla_attachment_read(not asked)", r, d));
            let r = p
                .call(
                    "hylla_attachment_trust_set",
                    json!({"attachmentId": attachment.id.as_str(), "decision": "trusted"}),
                )
                .await;
            let d = seen_typed(
                attachments::hylla_attachment_trust_set(
                    st(),
                    attachment.id.as_str().to_owned(),
                    "trusted".into(),
                )
                .await,
            );
            assert!(
                matches!(&r, Ok(v) if v["state"] == "trusted"),
                "the owner's yes lands from the phone: {r:?}"
            );
            pairs.push(("hylla_attachment_trust_set", r, d));
            let r = p
                .call(
                    "hylla_attachment_trust",
                    json!({"attachmentId": attachment.id.as_str()}),
                )
                .await;
            let d = seen_typed(
                attachments::hylla_attachment_trust(st(), attachment.id.as_str().to_owned()).await,
            );
            assert!(
                matches!(&r, Ok(v) if v["state"] == "trusted" && v["path"].is_string()),
                "the phone reads the file's facts and the answer: {r:?}"
            );
            pairs.push(("hylla_attachment_trust", r, d));
            // A file attached, not linked, has no pin to read it by: both refuse
            // alike.
            let r = p
                .call(
                    "hylla_link_read",
                    json!({"attachmentId": attachment.id.as_str()}),
                )
                .await;
            let d = seen_typed(
                attachments::hylla_link_read(st(), attachment.id.as_str().to_owned()).await,
            );
            assert!(r.is_err(), "an attached file has no pin: {r:?}");
            pairs.push(("hylla_link_read", r, d));
            // The picker's page, a card's link status, and the line chooser's
            // facts answer the phone as they answer the desktop.
            let page = json!({"mode": "card", "query": "", "limit": 10});
            let r = p
                .call("hylla_link_candidates", json!({"request": page}))
                .await;
            let d = seen(attachments::hylla_link_candidates(st(), from(&page)).await);
            assert!(r.is_ok(), "{r:?}");
            pairs.push(("hylla_link_candidates", r, d));
            let card = "hylla.work@main/card/no-such-card";
            let r = p.call("hylla_link_status", json!({"cardId": card})).await;
            let d = seen(attachments::hylla_link_status(st(), card.to_owned()).await);
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_link_status", r, d));
            let probe = json!({"path": "/nowhere/open/notes.md"});
            let r = p.call("hylla_link_probe", json!({"request": probe})).await;
            let d = seen_typed(
                attachments::hylla_link_probe(
                    st(),
                    handle.state::<WorkspaceRegistry>(),
                    from(&probe),
                )
                .await,
            );
            assert!(r.is_err(), "no folder is open: {r:?}");
            pairs.push(("hylla_link_probe", r, d));
            let r = p
                .call(
                    "hylla_attachment_trust_set",
                    json!({"attachmentId": attachment.id.as_str(), "decision": "unknown"}),
                )
                .await;
            let d = seen_typed(
                attachments::hylla_attachment_trust_set(
                    st(),
                    attachment.id.as_str().to_owned(),
                    "unknown".into(),
                )
                .await,
            );
            assert!(r.is_err(), "only yes or no is an answer: {r:?}");
            pairs.push(("hylla_attachment_trust_set(not an answer)", r, d));
            // The yes is one trusted-folders row on the computer, the file's own
            // folder, and no per-file row; the phone has no
            // command that lists or removes a file's answer.
            let folders = st().settings().trust_list(None).await.expect("folders");
            assert_eq!(
                folders
                    .items
                    .iter()
                    .map(|row| (row.path.as_str(), row.decision))
                    .collect::<Vec<_>>(),
                [(
                    std::path::Path::new(attachment.attachment.as_ref().expect("file").path())
                        .parent()
                        .and_then(std::path::Path::to_str)
                        .expect("folder"),
                    hylla_settings::TrustDecision::Trusted
                )]
            );
            assert!(attachments::hylla_file_trust_list(st())
                .await
                .expect("list")
                .is_empty());
            for desktop_only in ["hylla_file_trust_list", "hylla_file_trust_revoke"] {
                assert!(
                    !registered().contains(desktop_only),
                    "{desktop_only} is on the phone's table"
                );
            }
            let r = p
                .call(
                    "hylla_attachment_read",
                    json!({"attachmentId": attachment.id.as_str(), "offset": 0}),
                )
                .await;
            let d = seen_typed(
                crate::attachments::attachment_part_desktop(
                    &st(),
                    attachment.id.as_str(),
                    0,
                    usize::MAX,
                )
                .await,
            );
            assert!(r.is_ok(), "the phone reads an attachment by id: {r:?}");
            pairs.push(("hylla_attachment_read", r, d));

            // Trust: each side writes its own path, then both read both.
            let w = root.path().join("w");
            let w_deep = w.join("deep");
            let (w, w_deep) = (
                w.to_str().expect("utf-8").to_owned(),
                w_deep.to_str().expect("utf-8").to_owned(),
            );
            let r = p
                .call(
                    "hylla_trust_set",
                    json!({"path": w, "kind": "dir", "decision": "trusted"}),
                )
                .await;
            let d = seen(
                trust::hylla_trust_set(st(), w_deep.clone(), "repo".into(), "denied".into()).await,
            );
            pairs.push(("hylla_trust_set", r, d));
            let r = p
                .call(
                    "hylla_trust_set",
                    json!({"path": w, "kind": "folder", "decision": "trusted"}),
                )
                .await;
            let d = seen(
                trust::hylla_trust_set(st(), w.clone(), "folder".into(), "trusted".into()).await,
            );
            pairs.push(("hylla_trust_set(bad kind)", r, d));
            for probe in [format!("{w}/x"), format!("{w_deep}/y")] {
                let r = p.call("hylla_trust_check", json!({"path": probe})).await;
                let d = seen(trust::hylla_trust_check(st(), probe).await);
                pairs.push(("hylla_trust_check", r, d));
            }
            let r = p.call("hylla_trust_list", json!({"limit": null})).await;
            let d = seen(trust::hylla_trust_list(st(), None).await);
            // Both sides' writes, beside the folder the attachment's yes trusted
            // above.
            assert_eq!(
                r.as_ref().map(|v| v["items"].as_array().map(Vec::len)),
                Ok(Some(3)),
                "both sides' trust writes landed"
            );
            pairs.push(("hylla_trust_list", r, d));
        })
        .await;

        Box::pin(async {
            // Harness profiles.
            let listed = p.call("hylla_harness_list", json!({})).await;
            let d = seen(settings_cmds::hylla_harness_list(st()).await);
            let seeded = listed.as_ref().expect("a harness list")[0].clone();
            pairs.push(("hylla_harness_list", listed, d));
            let profile = |name: &str| {
                let mut p = seeded.clone();
                p["name"] = json!(name);
                p
            };
            let r = p
                .call(
                    "hylla_harness_upsert",
                    json!({"profile": profile("phone-h")}),
                )
                .await;
            let d = seen(settings_cmds::hylla_harness_upsert(st(), from(&profile("desk-h"))).await);
            pairs.push(("hylla_harness_upsert", r, d));
            let r = p.call("hylla_harness_list", json!({})).await;
            let d = seen(settings_cmds::hylla_harness_list(st()).await);
            pairs.push(("hylla_harness_list(after)", r, d));

            // Agent routes bind a harness row by name.
            let route = |agent: &str| {
                json!({
                    "agent_type": agent, "kind": "claude-code", "profile_name": "phone-h",
                    "model": "claude-opus-5", "base_policy_ref": "default",
                    "upstream_command": "claude", "upstream_args": ["-p"],
                    "upstream_env_names": ["ANTHROPIC_API_KEY"], "deny_set_ref": null,
                    "effort": null
                })
            };
            let r = p
                .call("hylla_routes_set", json!({"route": route("phone-agent")}))
                .await;
            let d = seen(settings_cmds::hylla_routes_set(st(), from(&route("desk-agent"))).await);
            pairs.push(("hylla_routes_set", r, d));
            let r = p.call("hylla_routes_list", json!({})).await;
            let d = seen(settings_cmds::hylla_routes_list(st()).await);
            pairs.push(("hylla_routes_list", r, d));

            // Shipped defaults: the review, a reset, and a reset nothing ships for.
            let r = p.call("hylla_shipped_differences", json!({})).await;
            let d = seen(settings_cmds::hylla_shipped_differences(st()).await);
            pairs.push(("hylla_shipped_differences", r, d));
            let r = p
                .call("hylla_shipped_reset", json!({"id": "lsp_servers/rust"}))
                .await;
            let d = seen(settings_cmds::hylla_shipped_reset(st(), "lsp_servers/rust".into()).await);
            assert_eq!(r, Ok(Value::Null), "the phone's reset landed");
            pairs.push(("hylla_shipped_reset", r, d));
            let r = p
                .call("hylla_shipped_reset", json!({"id": "lsp_servers/zig"}))
                .await;
            let d = seen(settings_cmds::hylla_shipped_reset(st(), "lsp_servers/zig".into()).await);
            assert_eq!(
                r,
                Err("`lsp_servers/zig` has no shipped default to reset to; \
                 `hylla settings review` lists settings you can reset"
                    .to_owned()),
                "the phone reads the one plain sentence"
            );
            pairs.push(("hylla_shipped_reset(refused)", r, d));

            let r = p
                .call("hylla_harness_delete", json!({"name": "desk-h"}))
                .await;
            assert_eq!(r, Ok(json!(true)), "the phone removed the desktop's row");
            let r = p
                .call("hylla_harness_delete", json!({"name": "desk-h"}))
                .await;
            let d = seen(settings_cmds::hylla_harness_delete(st(), "desk-h".into()).await);
            pairs.push(("hylla_harness_delete", r, d));

            // Prompt groups: the typed refusal reaches the phone as its JSON.
            let r = p
                .call(
                    "hylla_group_create",
                    json!({"name": "rust-project", "description": "Rust prompts."}),
                )
                .await;
            let d = seen_typed(
                settings_groups::hylla_group_create(
                    st(),
                    "math-books".into(),
                    "Math prompts.".into(),
                )
                .await,
            );
            pairs.push(("hylla_group_create", r, d));
            let r = p.call("hylla_group_list", json!({})).await;
            let d = seen_typed(settings_groups::hylla_group_list(st()).await);
            pairs.push(("hylla_group_list", r, d));
            let r = p
                .call("hylla_group_get", json!({"name": "math-books"}))
                .await;
            let d = seen_typed(settings_groups::hylla_group_get(st(), "math-books".into()).await);
            pairs.push(("hylla_group_get", r, d));
            let r = p
                .call("hylla_group_get", json!({"name": "no-such-group"}))
                .await;
            let d =
                seen_typed(settings_groups::hylla_group_get(st(), "no-such-group".into()).await);
            assert!(
                matches!(&r, Err(m) if m.contains("\"kind\":\"not_found\"")),
                "{r:?}"
            );
            pairs.push(("hylla_group_get(missing)", r, d));

            // Prompts, keyed by camelCase argument names exactly as the webview sends them.
            let r = p
                .call(
                    "hylla_prompt_upsert",
                    json!({"promptGroup": "rust-project", "nodeType": "code.function",
                       "action": "summarize", "template": "phone ⟪HYLLA_DATA⟫"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_prompt_upsert(
                    st(),
                    "math-books".into(),
                    "code.function".into(),
                    "summarize".into(),
                    "desk ⟪HYLLA_DATA⟫".into(),
                )
                .await,
            );
            pairs.push(("hylla_prompt_upsert", r, d));
            let r = p
                .call(
                    "hylla_prompt_get",
                    json!({"promptGroup": "rust-project", "nodeType": "code.function",
                       "action": "summarize"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_prompt_get(
                    st(),
                    "rust-project".into(),
                    "code.function".into(),
                    "summarize".into(),
                )
                .await,
            );
            assert!(
                matches!(&r, Ok(v) if v["template"] == "phone ⟪HYLLA_DATA⟫"),
                "{r:?}"
            );
            pairs.push(("hylla_prompt_get", r, d));
            let r = p
                .call(
                    "hylla_prompt_get",
                    json!({"promptGroup": "rust-project", "nodeType": "code.nothing",
                       "action": "summarize"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_prompt_get(
                    st(),
                    "rust-project".into(),
                    "code.nothing".into(),
                    "summarize".into(),
                )
                .await,
            );
            pairs.push(("hylla_prompt_get(missing)", r, d));
            let r = p.call("hylla_prompt_list", json!({})).await;
            let d = seen(settings_cmds::hylla_prompt_list(st(), None).await);
            pairs.push(("hylla_prompt_list", r, d));
            let r = p
                .call(
                    "hylla_prompt_delete",
                    json!({"promptGroup": "math-books", "nodeType": "code.function",
                       "action": "summarize"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_prompt_delete(
                    st(),
                    "rust-project".into(),
                    "code.function".into(),
                    "summarize".into(),
                )
                .await,
            );
            pairs.push(("hylla_prompt_delete", r, d));
            let r = p
                .call("hylla_group_delete", json!({"name": "rust-project"}))
                .await;
            let d =
                seen_typed(settings_groups::hylla_group_delete(st(), "math-books".into()).await);
            pairs.push(("hylla_group_delete", r, d));

            // Model settings.
            let model = |algo: &str| {
                json!({"algo_id": algo, "setting": {
                    "model": "openrouter/z-ai/glm-5.3-flash", "reasoning_effort": "medium",
                }})
            };
            let r = p
                .call(
                    "hylla_model_settings_upsert",
                    json!({"setting": model("summary")}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_model_settings_upsert(st(), from(&model("concepts")), None)
                    .await,
            );
            pairs.push(("hylla_model_settings_upsert", r, d));
            let r = p
                .call(
                    "hylla_model_settings_upsert",
                    json!({"setting": model("summary"), "createOnly": true}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_model_settings_upsert(
                    st(),
                    from(&model("summary")),
                    Some(true),
                )
                .await,
            );
            assert!(r.is_err(), "create-only over an existing row: {r:?}");
            pairs.push(("hylla_model_settings_upsert(createOnly)", r, d));
            let r = p.call("hylla_model_settings_list", json!({})).await;
            let d = seen(settings_cmds::hylla_model_settings_list(st()).await);
            pairs.push(("hylla_model_settings_list", r, d));
            let r = p
                .call("hylla_model_settings_delete", json!({"algoId": "summary"}))
                .await;
            let d = seen(settings_cmds::hylla_model_settings_delete(st(), "concepts".into()).await);
            pairs.push(("hylla_model_settings_delete", r, d));
        })
        .await;

        let never = "hylla.work@main/card/no-such-card";
        Box::pin(async {
            // Concept link thresholds: one row, so both legs write the same row
            // and the phone reads back what the desktop reads. The phone's first
            // write names no row read; the desktop's names the row the phone
            // stored, so both land. A score outside 0 to 1, and a write built on
            // an older read, are refused in the same words on both, and the
            // second carries the field a panel branches on.
            let policy = json!({"thresholds": {"m": {"embed": 0.25, "judge": 0.75}}, "budget": 4});
            let r = p
                .call(
                    "hylla_concept_analogy_policy_set",
                    json!({"policy": policy, "expected": null}),
                )
                .await;
            let d = seen_typed(
                settings_cmds::hylla_concept_analogy_policy_set(
                    st(),
                    policy.clone(),
                    policy.clone(),
                )
                .await,
            );
            pairs.push(("hylla_concept_analogy_policy_set", r, d));
            let bad = json!({"thresholds": {"m": {"embed": 1.5, "judge": 0.75}}, "budget": 4});
            let r = p
                .call(
                    "hylla_concept_analogy_policy_set",
                    json!({"policy": bad, "expected": policy}),
                )
                .await;
            let d = seen_typed(
                settings_cmds::hylla_concept_analogy_policy_set(st(), bad.clone(), policy.clone())
                    .await,
            );
            assert!(r.is_err(), "an out-of-range threshold: {r:?}");
            pairs.push(("hylla_concept_analogy_policy_set(refused)", r, d));
            let r = p
                .call(
                    "hylla_concept_analogy_policy_set",
                    json!({"policy": policy, "expected": null}),
                )
                .await;
            let d = seen_typed(
                settings_cmds::hylla_concept_analogy_policy_set(st(), policy.clone(), Value::Null)
                    .await,
            );
            let changed: Value =
                serde_json::from_str(r.as_ref().expect_err("a stale read is refused"))
                    .expect("json");
            assert_eq!(changed["changed_elsewhere"], json!(true), "{changed}");
            pairs.push(("hylla_concept_analogy_policy_set(changed)", r, d));
            let r = p.call("hylla_concept_analogy_policy_get", json!({})).await;
            let d = seen(settings_cmds::hylla_concept_analogy_policy_get(st()).await);
            assert_eq!(r, Ok(policy), "the phone reads the stored row");
            pairs.push(("hylla_concept_analogy_policy_get", r, d));

            // Provider endpoints. The key field takes a variable NAME on both legs,
            // so the refusal below must read the same over the link as it does in
            // the shell — a link that answered differently would be a second
            // validation domain.
            let provider = |id: &str| {
                json!({"provider_id": id, "setting": {
                    "base_url": "https://openrouter.ai/api/v1",
                    "auth_mode": "api_key",
                    "key_env_var": "OPENROUTER_API_KEY",
                    "timeout_ms": 30000,
                    "connect_timeout_ms": 5000,
                }})
            };
            let r = p
                .call(
                    "hylla_provider_settings_upsert",
                    json!({"setting": provider("phone_router")}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_provider_settings_upsert(
                    st(),
                    from(&provider("desk_router")),
                    None,
                )
                .await,
            );
            pairs.push(("hylla_provider_settings_upsert", r, d));
            let r = p.call("hylla_provider_settings_list", json!({})).await;
            let d = seen(settings_cmds::hylla_provider_settings_list(st()).await);
            pairs.push(("hylla_provider_settings_list", r, d));
            let r = p
                .call(
                    "hylla_provider_settings_delete",
                    json!({"providerId": "phone_router"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_provider_settings_delete(st(), "desk_router".into()).await,
            );
            pairs.push(("hylla_provider_settings_delete", r, d));

            // Workflows, events and the board.
            let r = p
                .call("hylla_workflow_get", json!({"id": "plan-build-review"}))
                .await;
            let d = seen(settings_cmds::hylla_workflow_get(st(), "plan-build-review".into()).await);
            let shipped = r.clone().expect("the shipped workflow");
            pairs.push(("hylla_workflow_get", r, d));
            let copy = |id: &str| {
                let mut def = shipped.clone();
                def["id"] = json!(id);
                def
            };
            let r = p
                .call(
                    "hylla_workflow_upsert",
                    json!({"definition": copy("phone-flow")}),
                )
                .await;
            let d = seen(settings_cmds::hylla_workflow_upsert(st(), copy("desk-flow")).await);
            pairs.push(("hylla_workflow_upsert", r, d));
            let r = p.call("hylla_workflow_list", json!({})).await;
            let d = seen(settings_cmds::hylla_workflow_list(st()).await);
            assert!(
                matches!(&r, Ok(v) if ["phone-flow", "desk-flow"].iter().all(|id|
                v.as_array().is_some_and(|rows| rows.iter().any(|w| w["id"] == *id)))),
                "{r:?}"
            );
            pairs.push(("hylla_workflow_list", r, d));
            let r = p
                .call(
                    "hylla_workflow_events",
                    json!({"after": null, "runId": null, "limit": 5}),
                )
                .await;
            let d = seen(settings_cmds::hylla_workflow_events(st(), None, None, Some(5)).await);
            pairs.push(("hylla_workflow_events", r, d));
            let r = p.call("hylla_kanban_board", json!({})).await;
            let d = seen(settings_cmds::hylla_kanban_board(st()).await);
            pairs.push(("hylla_kanban_board", r, d));
            let r = p.call("hylla_kanban_board_mark", json!({})).await;
            let d = seen(settings_cmds::hylla_kanban_board_mark(st()).await);
            assert!(
                matches!(&r, Ok(v) if v["mark"].as_str().is_some_and(|m| !m.is_empty())),
                "{r:?}"
            );
            pairs.push(("hylla_kanban_board_mark", r, d));
            let r = p.call("hylla_kanban_card", json!({"cardId": never})).await;
            let d = seen(settings_cmds::hylla_kanban_card(st(), never.to_owned()).await);
            assert!(
                matches!(&r, Ok(v) if v["card"].is_null() && v["free_card"].is_null()),
                "a card not on the board reads empty: {r:?}"
            );
            pairs.push(("hylla_kanban_card", r, d));
            let r = p
                .call("hylla_kanban_card_graph", json!({"cardId": never}))
                .await;
            let d = seen(settings_cmds::hylla_kanban_card_graph(st(), never.to_owned()).await);
            assert!(
                matches!(&r, Ok(Value::Null)),
                "no card holds the id, so no graph: {r:?}"
            );
            pairs.push(("hylla_kanban_card_graph", r, d));
            let r = p
                .call(
                    "hylla_kanban_board_graph",
                    json!({"includeArchived": false}),
                )
                .await;
            let d = seen(settings_cmds::hylla_kanban_board_graph(st(), false).await);
            assert!(
                matches!(&r, Ok(v) if v["cards"].is_array() && v["left_out"]["archived"].is_u64()),
                "{r:?}"
            );
            pairs.push(("hylla_kanban_board_graph", r, d));
            // The lazy board's reads: the light list, the Archived lane on
            // opening, and how often to ask; the phone's answers are the desktop's.
            let whole = json!({"since": 0});
            let r = p
                .call("hylla_kanban_board_since", json!({"request": whole}))
                .await;
            let d = seen(settings_cmds::hylla_kanban_board_since(st(), from(&whole)).await);
            assert!(
                matches!(&r, Ok(v) if v["since"] == 0 && v["store_id"].is_string()),
                "{r:?}"
            );
            pairs.push(("hylla_kanban_board_since", r, d));
            let first = json!({});
            let r = p
                .call("hylla_kanban_archived", json!({"request": first}))
                .await;
            let d = seen(settings_cmds::hylla_kanban_archived(st(), from(&first)).await);
            pairs.push(("hylla_kanban_archived", r, d));
            let r = p.call("hylla_board_sync_settings", json!({})).await;
            let d = seen(settings_cmds::hylla_board_sync_settings(st()).await);
            pairs.push(("hylla_board_sync_settings", r, d));
            // The delivery policy's column choices: the phone reads the
            // desktop's declared columns, the board's own, with no card order.
            let r = p.call("hylla_board_columns", json!({})).await;
            let d = seen(settings_cmds::hylla_board_columns(st()).await);
            assert!(
                matches!(&r, Ok(v) if v.as_array().is_some_and(|cols| !cols.is_empty()
                    && cols.iter().all(|c| c["order"] == json!([])))),
                "{r:?}"
            );
            pairs.push(("hylla_board_columns", r, d));
            // The phone's board search is the desktop's: one command, one answer,
            // and the same refusal naming the setting while embeddings are off.
            let words = json!({"query": "name", "states": ["active"]});
            let r = p
                .call("hylla_board_search", json!({"request": words}))
                .await;
            let d = seen_typed(settings_cmds::hylla_board_search(st(), from(&words)).await);
            assert!(
                matches!(&r, Ok(v) if v["modes"] == json!(["keyword"])),
                "{r:?}"
            );
            pairs.push(("hylla_board_search", r, d));
            let meaning = json!({"query": "name", "mode": "vector"});
            let r = p
                .call("hylla_board_search", json!({"request": meaning}))
                .await;
            let d = seen_typed(settings_cmds::hylla_board_search(st(), from(&meaning)).await);
            // The refusal crosses the link as its JSON text, kind and words both.
            let refused: Value = serde_json::from_str(r.as_ref().expect_err("refused"))
                .expect("the refusal is its JSON text");
            assert_eq!(refused["refusal"], "embeddings_off", "{refused}");
            assert!(
                refused["error"]
                    .as_str()
                    .is_some_and(|m| m.contains("board.search")),
                "vector is refused naming the setting: {refused}"
            );
            pairs.push(("hylla_board_search(vector)", r, d));
            // "Try again" for meaning search reaches the desktop's runner from
            // the phone as from the desktop.
            let r = p.call("hylla_board_search_retry", json!({})).await;
            let d = seen(settings_cmds::hylla_board_search_retry(st()).await);
            assert!(r.is_ok(), "{r:?}");
            pairs.push(("hylla_board_search_retry", r, d));
            let delivery = json!({"skip_states":["archived"],"skip_columns":[]});
            let r = p
                .call(
                    "hylla_board_delivery_settings_set",
                    json!({"settings":delivery}),
                )
                .await;
            let d =
                seen(settings_cmds::hylla_board_delivery_settings_set(st(), from(&delivery)).await);
            assert!(r.is_ok(), "{r:?}");
            pairs.push(("hylla_board_delivery_settings_set", r, d));
            let r = p.call("hylla_board_delivery_settings_get", json!({})).await;
            let d = seen(settings_cmds::hylla_board_delivery_settings_get(st()).await);
            assert!(r.is_ok(), "{r:?}");
            pairs.push(("hylla_board_delivery_settings_get", r, d));
            let gone = json!({
                "card_id": "hylla.work@main/card/no-such-card",
                "card_version": "",
                "thread": [],
            });
            let r = p.call("hylla_card_delete", json!({"request": gone})).await;
            let d = seen(settings_cmds::hylla_card_delete(st(), from(&gone)).await);
            assert!(r.is_err(), "an unknown card is refused: {r:?}");
            pairs.push(("hylla_card_delete", r, d));
            let nowhere = json!({
                "card_id": "hylla.work@main/card/no-such-card",
                "card_version": "",
                "column": "todo",
            });
            let r = p.call("hylla_card_move", json!({"request": nowhere})).await;
            let d = seen(settings_cmds::hylla_card_move(st(), from(&nowhere)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("no-such-card") || m.contains("not a column")),
                "an unknown card or column is refused: {r:?}"
            );
            pairs.push(("hylla_card_move", r, d));
            let unknown = json!({
                "card_id": "hylla.work@main/card/no-such-card",
                "card_version": "",
            });
            let r = p
                .call("hylla_card_archive", json!({"request": unknown}))
                .await;
            let d = seen(settings_cmds::hylla_card_archive(st(), from(&unknown)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("no-such-card")),
                "an unknown card is refused: {r:?}"
            );
            pairs.push(("hylla_card_archive", r, d));
            // The person's board control answers the phone as it answers the
            // desktop, refusals included.
            let r = p
                .call("hylla_card_restore", json!({"request": unknown}))
                .await;
            let d = seen(settings_cmds::hylla_card_restore(st(), from(&unknown)).await);
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_restore", r, d));
            let pin = json!({
                "card_id": "hylla.work@main/card/no-such-card", "card_version": "", "pinned": true,
            });
            let r = p.call("hylla_card_pin", json!({"request": pin})).await;
            let d = seen(settings_cmds::hylla_card_pin(st(), from(&pin)).await);
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_pin", r, d));
            let edit = json!({
                "card_id": "hylla.work@main/card/no-such-card", "card_version": "", "title": "t",
            });
            let r = p.call("hylla_card_edit", json!({"request": edit})).await;
            let d = seen(
                settings_cmds::hylla_card_edit(
                    st(),
                    handle.state::<WorkspaceRegistry>(),
                    from(&edit),
                )
                .await,
            );
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_edit", r, d));
            let style = json!({
                "card_id": "hylla.work@main/card/no-such-card", "card_version": "", "kind": "note",
            });
            let r = p.call("hylla_card_style", json!({"request": style})).await;
            let d = seen(settings_cmds::hylla_card_style(st(), from(&style)).await);
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_style", r, d));
            let reparent = json!({
                "card_id": "hylla.work@main/card/no-such-card", "card_version": "",
                "parent_id": "hylla.work@main/card/no-such-parent",
            });
            let r = p
                .call("hylla_card_reparent", json!({"request": reparent}))
                .await;
            let d = seen(settings_cmds::hylla_card_reparent(st(), from(&reparent)).await);
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_reparent", r, d));
            let r = p
                .call(
                    "hylla_card_history",
                    json!({"cardId": "hylla.work@main/card/no-such-card"}),
                )
                .await;
            let d = seen(
                settings_cmds::hylla_card_history(st(), "hylla.work@main/card/no-such-card".into())
                    .await,
            );
            assert!(matches!(&r, Err(m) if m.contains("no-such-card")), "{r:?}");
            pairs.push(("hylla_card_history", r, d));
            let column = json!({"op": "rename", "name": "nowhere", "label": "x"});
            let r = p
                .call("hylla_board_column", json!({"request": column}))
                .await;
            let d = seen(settings_cmds::hylla_board_column(st(), from(&column)).await);
            assert!(matches!(&r, Err(m) if m.contains("nowhere")), "{r:?}");
            pairs.push(("hylla_board_column", r, d));
            let lane = json!({"shown": true});
            let r = p
                .call("hylla_board_archived_lane", json!({"request": lane}))
                .await;
            let d = seen(settings_cmds::hylla_board_archived_lane(st(), from(&lane)).await);
            assert_eq!(r, Ok(json!({"shown": true})));
            pairs.push(("hylla_board_archived_lane", r, d));
            let view = json!({"separate": true});
            let r = p
                .call("hylla_board_sub_cards", json!({"request": view}))
                .await;
            let d = seen(settings_cmds::hylla_board_sub_cards(st(), from(&view)).await);
            assert_eq!(r, Ok(json!({"separate": true})));
            pairs.push(("hylla_board_sub_cards", r, d));
            let session = json!({"name": "no-such-session"});
            let r = p
                .call("hylla_board_session_remove", json!({"request": session}))
                .await;
            let d = seen(settings_cmds::hylla_board_session_remove(st(), from(&session)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("no-such-session")),
                "{r:?}"
            );
            pairs.push(("hylla_board_session_remove", r, d));
            let tag = json!({"op": "remove_colour", "name": "no-such-colour"});
            let r = p.call("hylla_board_tag", json!({"request": tag})).await;
            let d = seen(settings_cmds::hylla_board_tag(st(), from(&tag)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("no-such-colour")),
                "{r:?}"
            );
            pairs.push(("hylla_board_tag", r, d));
            let none = json!({"card_id": "hylla.work@main/card/no-such-card"});
            let r = p.call("hylla_draft_get", json!({"request": none})).await;
            let d = seen(settings_cmds::hylla_draft_get(st(), from(&none)).await);
            assert_eq!(r, Ok(json!(null)));
            pairs.push(("hylla_draft_get", r, d));
            let save =
                json!({"card_id": "hylla.work@main/card/no-such-card", "text": "x", "to": []});
            let r = p.call("hylla_draft_save", json!({"request": save})).await;
            let d = seen(settings_cmds::hylla_draft_save(st(), from(&save)).await);
            // A card not on the board is an answer the page shows, never an
            // error a device retries.
            let refused = r.as_ref().expect("answered, not failed");
            assert_eq!(refused["outcome"], json!("refused"), "{refused}");
            assert_eq!(refused["kind"], json!("not_on_board"), "{refused}");
            assert!(
                refused["message"].as_str().is_some_and(|m| !m.is_empty()),
                "{refused}"
            );
            pairs.push(("hylla_draft_save", r, d));
            let clear =
                json!({"card_id": "hylla.work@main/card/no-such-card", "base": "no-such-version"});
            let r = p.call("hylla_draft_clear", json!({"request": clear})).await;
            let d = seen(settings_cmds::hylla_draft_clear(st(), from(&clear)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("no-such-version")),
                "{r:?}"
            );
            pairs.push(("hylla_draft_clear", r, d));
        })
        .await;

        Box::pin(async {
            // A new attachment's place, and its refusals, read the same on both.
            let open = || handle.state::<WorkspaceRegistry>();
            open().authorize(root.path()).expect("open the test folder");
            let (in_git, plain) = (root.path().join("in-git"), root.path().join("plain"));
            std::fs::create_dir_all(in_git.join(".git")).expect("repo");
            std::fs::create_dir_all(&plain).expect("plain");
            let (in_git, plain) = (
                std::fs::canonicalize(in_git)
                    .expect("real")
                    .display()
                    .to_string(),
                std::fs::canonicalize(plain)
                    .expect("real")
                    .display()
                    .to_string(),
            );
            let r = p
                .call("hylla_attachment_place", json!({"dir": in_git}))
                .await;
            let d = seen_typed(attachments::attachment_place_impl(&st(), &open(), &in_git).await);
            assert_eq!(
                r.as_ref().map(|v| v["folder"].clone()),
                Ok(json!(format!("{in_git}/.hylla/attachments")))
            );
            pairs.push(("hylla_attachment_place", r, d));
            let chosen = format!("{in_git}/.hylla/files");
            let r = p
                .call(
                    "hylla_attachment_place_choose",
                    json!({"project": in_git, "folder": chosen}),
                )
                .await;
            let d = seen_typed(
                attachments::attachment_place_choose_impl(&st(), &open(), &in_git, Some(&chosen))
                    .await,
            );
            assert_eq!(r.as_ref().map(|v| v["chosen"].clone()), Ok(json!(true)));
            pairs.push(("hylla_attachment_place_choose", r, d));
            // The project the phone saves into is the one the desktop has open.
            let r = p
                .call("hylla_open_project_set", json!({"dir": in_git}))
                .await;
            let d = seen_typed(
                attachments::open_project_set_impl(&st(), &open(), &in_git, false)
                    .await
                    .map(|(open, _)| open),
            );
            assert_eq!(r.as_ref().map(|v| v["project"].clone()), Ok(json!(in_git)));
            pairs.push(("hylla_open_project_set", r, d));
            let r = p.call("hylla_open_project", json!({})).await;
            let d = seen_typed(
                attachments::open_project_impl(&st())
                    .await
                    .map(|(open, _)| open),
            );
            pairs.push(("hylla_open_project", r, d));
            // A loose folder opens from the phone only when the person chose it.
            let r = p
                .call("hylla_open_project_set", json!({"dir": plain}))
                .await;
            assert!(
                matches!(&r, Err(m) if m.contains("project picker")),
                "a loose folder, not chosen: {r:?}"
            );
            let r = p
                .call(
                    "hylla_open_project_set",
                    json!({"dir": plain, "chosen": true}),
                )
                .await;
            assert_eq!(r.as_ref().map(|v| v["project"].clone()), Ok(json!(plain)));
            // A folder Hylla cannot write in is refused, chosen or not.
            {
                use std::os::unix::fs::PermissionsExt;
                let locked = root.path().join("locked");
                std::fs::create_dir_all(&locked).expect("locked");
                let locked = std::fs::canonicalize(locked).expect("real");
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555))
                    .expect("read-only");
                let r = p
                    .call(
                        "hylla_open_project_set",
                        json!({"dir": locked.display().to_string(), "chosen": true}),
                    )
                    .await;
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755))
                    .expect("writable again");
                assert!(
                    matches!(&r, Err(m) if m.contains("Hylla cannot write in that folder")),
                    "a read-only folder: {r:?}"
                );
            }
            p.call("hylla_open_project_set", json!({"dir": in_git}))
                .await
                .expect("back to the repository");
            let part =
                json!({"upload": "p-1", "dir": plain, "name": "a.png", "offset": 0, "total": 1});
            let r = p.save_part(&part, b"x").await;
            let d = seen_typed(
                attachments::attachment_save_impl(&st(), &open(), &part.to_string(), b"x").await,
            );
            assert!(
                matches!(&r, Err(m) if m.contains("choose_folder_for")),
                "no folder is chosen outside a repository: {r:?}"
            );
            pairs.push(("hylla_attachment_save", r, d));
            let attach = json!({"card_id": never, "paths": []});
            let r = p
                .call("hylla_card_attach", json!({"request": attach}))
                .await;
            let d = seen_typed(attachments::hylla_card_attach(st(), open(), from(&attach)).await);
            assert!(r.is_err(), "an unknown card is refused: {r:?}");
            pairs.push(("hylla_card_attach", r, d));
            let create =
                json!({"key": "k-parity", "title": " ", "column": "todo", "to": ["orchestrator"]});
            let r = p
                .call("hylla_card_create", json!({"request": create}))
                .await;
            let d = seen_typed(attachments::hylla_card_create(st(), open(), from(&create)).await);
            assert!(
                matches!(&r, Err(m) if m.contains("Give the card a title.")),
                "a blank title is refused: {r:?}"
            );
            pairs.push(("hylla_card_create", r, d));
            let comment = json!({
                "card_id": never, "key": "c-parity", "text": "hello", "to": ["orchestrator"],
            });
            let r = p
                .call("hylla_card_comment", json!({"request": comment}))
                .await;
            let d = seen_typed(attachments::hylla_card_comment(st(), open(), from(&comment)).await);
            assert!(r.is_err(), "an unknown card is refused: {r:?}");
            pairs.push(("hylla_card_comment", r, d));

            let original_read_sync = st()
                .settings()
                .notice_read_sync()
                .await
                .expect("preference");
            let r = p.call("hylla_notice_read_sync_get", json!({})).await;
            let d = seen(crate::notices::hylla_notice_read_sync_get(st()).await);
            pairs.push(("hylla_notice_read_sync_get", r, d));
            for sync in [false, true] {
                let r = p
                    .call(
                        "hylla_notice_read_sync_set",
                        json!({"preference": {"sync": sync}}),
                    )
                    .await;
                let d = seen(
                    crate::notices::notice_read_sync_set_told(
                        &handle,
                        st().settings(),
                        &hylla_settings::NoticeReadSync { sync },
                    )
                    .await,
                );
                assert!(r.is_ok(), "phone preference write: {r:?}");
                pairs.push(("hylla_notice_read_sync_set", r, d));
                assert_eq!(
                    st().settings().notice_read_sync().await.expect("saved"),
                    Some(hylla_settings::NoticeReadSync { sync })
                );
                assert_eq!(
                    p.call("hylla_notice_read_sync_get", json!({})).await,
                    Ok(json!({"preference": {"sync": sync}}))
                );
            }
            for preference in [
                json!({}),
                json!({"sync": "false"}),
                json!({"sync": false, "extra": true}),
            ] {
                assert!(p
                    .call(
                        "hylla_notice_read_sync_set",
                        json!({"preference": preference})
                    )
                    .await
                    .is_err());
                assert_eq!(
                    st().settings().notice_read_sync().await.expect("unchanged"),
                    Some(hylla_settings::NoticeReadSync { sync: true })
                );
            }
            if let Some(preference) = original_read_sync {
                st().settings()
                    .notice_read_sync_set(&preference)
                    .await
                    .expect("restore");
            }

            // The bell: each side keeps its own notice, and both read one list.
            let notice = |id: &str| {
                json!({
                    "id": id, "source": "terminal", "agent": "claude", "kind": "finished",
                    "tabId": 1, "leafId": 2, "session": null, "title": null,
                    "questionId": null, "origin": "page-parity", "read": false,
                })
            };
            // The id and the time are each notice's own; the rest is the answer.
            let shape = |got: Answer| {
                got.map(|mut v| {
                    v["id"] = Value::Null;
                    v["at"] = Value::Null;
                    v
                })
            };
            let (phone_id, desk_id) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
            let r = p
                .call(
                    "hylla_bell_add",
                    json!({"notice": notice(&phone_id.to_string())}),
                )
                .await;
            let d = seen(
                bell::add_told(&handle, st().work(), from(&notice(&desk_id.to_string()))).await,
            );
            pairs.push(("hylla_bell_add", shape(r), shape(d)));
            let r = p.call("hylla_bell_list", json!({})).await;
            let d = seen(bell::list(st().work()).await);
            assert!(
                matches!(&r, Ok(Value::Array(list)) if list.len() == 2),
                "the phone reads both notices: {r:?}"
            );
            pairs.push(("hylla_bell_list", r, d));
            let r = p
                .call("hylla_bell_read", json!({"ids": [phone_id.to_string()]}))
                .await;
            let d = seen(bell::read_told(&handle, st().work(), &[desk_id.to_string()]).await);
            pairs.push(("hylla_bell_read", r, d));
            let r = p
                .call("hylla_bell_clear", json!({"ids": [phone_id.to_string()]}))
                .await;
            let d = seen(bell::clear_told(&handle, st().work(), &[desk_id.to_string()]).await);
            assert_eq!(r, Ok(json!(1)), "the phone's clear took its notice");
            pairs.push(("hylla_bell_clear", r, d));
            let r = p.call("hylla_bell_clear", json!({"ids": ["n7"]})).await;
            let d = seen(bell::clear_told(&handle, st().work(), &["n7".to_owned()]).await);
            pairs.push(("hylla_bell_clear(not an id)", r, d));
        })
        .await;

        // Argument handling matches Tauri's own refusals.
        let r = p.call("hylla_search", json!({})).await;
        pairs.push((
            "hylla_search(missing key)",
            r,
            Err("invalid args `query` for command `hylla_search`: command hylla_search missing required key query".to_owned()),
        ));
        let r = p
            .call(
                "hylla_prompt_get",
                json!({"promptGroup": "rust-project", "node_type": "code.function", "action": "summarize"}),
            )
            .await;
        pairs.push((
            "hylla_prompt_get(snake_case key)",
            r,
            Err("invalid args `nodeType` for command `hylla_prompt_get`: command hylla_prompt_get missing required key nodeType".to_owned()),
        ));
        // No prompt command picks a component for the caller.
        let r = p
            .call(
                "hylla_prompt_upsert",
                json!({"nodeType": "code.function", "action": "summarize", "template": "x"}),
            )
            .await;
        pairs.push((
            "hylla_prompt_upsert(no group)",
            r,
            Err("invalid args `promptGroup` for command `hylla_prompt_upsert`: command hylla_prompt_upsert missing required key promptGroup".to_owned()),
        ));
        let r = p.raw("hylla_trust_check").await;
        pairs.push((
            "hylla_trust_check(bytes payload)",
            r,
            Err("invalid args `path` for command `hylla_trust_check`: command hylla_trust_check expected a value for key path but the IPC call used a bytes payload".to_owned()),
        ));

        let mismatched: Vec<String> = pairs
            .iter()
            .filter(|(_, r, d)| r != d)
            .map(|(name, r, d)| format!("{name}:\n  rpc    {r:?}\n  direct {d:?}"))
            .collect();
        let covered: BTreeSet<String> = pairs
            .iter()
            .map(|(name, _, _)| name.split('(').next().unwrap_or(name).to_owned())
            .collect();
        let uncovered: Vec<String> = example_hylla_commands()
            .difference(&covered)
            .cloned()
            .collect();
        assert_eq!(
            (mismatched, uncovered),
            (Vec::<String>::new(), Vec::<String>::new()),
            "(rpc answers differing from the direct call, commands never called)"
        );
    }

    /// A photo larger than one part crosses the link in parts, lands in the
    /// project's attachments folder on the computer as exactly the bytes the
    /// phone held, and attaches to a card by reference. A folder outside the
    /// ones open on the computer is refused, and so is a part out of order.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_sends_a_new_file_in_parts_into_the_projects_folder() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let repo = root.path().join("project");
        std::fs::create_dir_all(repo.join(".git")).expect("repo");
        std::fs::create_dir_all(repo.join("src")).expect("src");
        let repo = std::fs::canonicalize(repo).expect("real");
        handle
            .state::<WorkspaceRegistry>()
            .authorize(&repo)
            .expect("open the project");
        // The board card "shots" the photo is then attached to.
        seed_attachment(st().work(), root.path()).await;

        let server = testing::serve(
            &declaration("hylla_attachment_save,hylla_card_attach,hylla_kanban_board"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };

        let photo: Vec<u8> = b"\xFF\xD8\xFF"
            .iter()
            .copied()
            .chain((0..9000u32).map(|i| (i % 251) as u8))
            .collect();
        let total = photo.len();
        let dir = repo.join("src").display().to_string();
        let part = |offset: usize| {
            json!({"upload": "photo-1", "dir": dir, "name": "IMG_0001.jpg",
                   "offset": offset, "total": total})
        };
        let mut saved = Value::Null;
        for (i, chunk) in photo.chunks(4096).enumerate() {
            let got = p
                .save_part(&part(i * 4096), chunk)
                .await
                .expect("each part is taken");
            if got["state"] == "saved" {
                saved = got["saved"].clone();
            } else {
                assert_eq!(got["state"], "receiving", "{got}");
                assert!(
                    !repo.join(".hylla/attachments/IMG_0001.jpg").exists(),
                    "nothing is saved half way"
                );
            }
        }
        let path = repo.join(".hylla/attachments/IMG_0001.jpg");
        assert_eq!(saved["path"], json!(path.display().to_string()));
        assert_eq!(saved["media_type"], "image/jpeg");
        assert_eq!(std::fs::read(&path).expect("the saved photo"), photo);

        let shots = st()
            .work()
            .id_for(hylla_fe_api::WorkNodeKind::Card, "shots")
            .expect("the card's id");
        let attached = p
            .call(
                "hylla_card_attach",
                json!({"request": {"card_id": shots.as_str(), "paths": [saved["path"]]}}),
            )
            .await
            .expect("attached");
        assert_eq!(attached[0]["file_name"], "IMG_0001.jpg");
        assert_eq!(attached[0]["sha256"], saved["sha256"]);
        assert_eq!(attached[0]["author"], "developer");

        // A folder the computer has not opened is refused before a byte is kept.
        let outside = std::fs::canonicalize(elsewhere.path()).expect("real");
        std::fs::create_dir_all(outside.join(".git")).expect("another repo");
        let refused = p
            .save_part(
                &json!({"upload": "photo-2", "dir": outside.display().to_string(),
                        "name": "x.jpg", "offset": 0, "total": 1}),
                b"x",
            )
            .await
            .expect_err("outside the open folders");
        assert!(
            refused.contains("outside the folders open in Hylla"),
            "{refused}"
        );
        assert!(!outside.join(".hylla").exists());

        // A part that skips ahead is refused, and nothing is saved.
        p.save_part(&part(0), &photo[..4096]).await.expect("first");
        let skipped = p
            .save_part(&part(8192), &photo[8192..])
            .await
            .expect_err("a part was skipped");
        assert!(skipped.contains("did not arrive whole"), "{skipped}");
        assert!(!repo.join(".hylla/attachments/IMG_0001 (2).jpg").exists());
        assert_eq!(st().uploads().held(), 0);
    }

    /// A PNG in `dir/desktop` attached to a new board card in `work`.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nphone-attachment-3b7e91";

    async fn seed_attachment(
        work: &hylla_fe_api::WorkGraph,
        dir: &std::path::Path,
    ) -> hylla_fe_api::WorkNode {
        let desktop = dir.join("desktop");
        std::fs::create_dir_all(&desktop).expect("desktop dir");
        let png = desktop.join("shot.png");
        std::fs::write(&png, PNG).expect("png");
        let author = || hylla_fe_api::Author::new("orchestrator").expect("author");
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "shots".into(),
                    author: author(),
                    title: "Shots".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let policy = hylla_fe_api::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .expect("shipped limits")
                .max_bytes,
        );
        work.attach(
            &card.id,
            author(),
            hylla_fe_api::AttachmentFile::probe(&png, None, &policy).expect("probe"),
        )
        .await
        .expect("attach")
    }

    /// Every file under `dir` holding `needle`.
    fn holding(dir: &std::path::Path, needle: &[u8]) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).expect("read_dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if std::fs::read(&path)
                    .expect("read")
                    .windows(needle.len())
                    .any(|w| w == needle)
                {
                    found.push(path);
                }
            }
        }
        found
    }

    /// The phone reads an attached file's bytes by attachment id and by nothing
    /// else: a path, a card id and an unknown id are refused, a changed file
    /// is refused in plain words, and no copy of the bytes is ever written.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_reads_an_attachment_by_id_only_and_never_a_changed_file() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let attachment = seed_attachment(st().work(), root.path()).await;
        let path = attachment
            .attachment
            .as_ref()
            .expect("file")
            .path()
            .to_owned();

        let server = testing::serve(
            &declaration("hylla_attachment_read,hylla_attachment_trust_set"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let read = |id: &str| json!({"attachmentId": id, "offset": 0});
        let answer = |id: &str, decision: &str| json!({"attachmentId": id, "decision": decision});
        // The refusal's `trust` object, or a panic saying what came instead.
        let asked = |got: Result<Value, String>| -> Value {
            let text = got.expect_err("an untrusted file is never read");
            let refusal: Value = serde_json::from_str(&text)
                .unwrap_or_else(|_| panic!("the refusal is not structured: {text}"));
            assert!(refusal["error"].is_string(), "{refusal}");
            refusal["trust"].clone()
        };

        // Nobody was asked: the phone gets the prompt's facts and no bytes.
        let facts = asked(
            p.call("hylla_attachment_read", read(attachment.id.as_str()))
                .await,
        );
        assert_eq!(
            (
                &facts["state"],
                &facts["file_name"],
                &facts["attached_by"],
                &facts["card_title"],
                facts["path"].as_str(),
            ),
            (
                &json!("unknown"),
                &json!("shot.png"),
                &json!("orchestrator"),
                &json!("Shots"),
                Some(path.as_str()),
            )
        );
        // "Don't open", answered on the phone, is kept on the computer.
        let denied = p
            .call(
                "hylla_attachment_trust_set",
                answer(attachment.id.as_str(), "denied"),
            )
            .await
            .expect("the answer lands");
        assert_eq!(denied["state"], "denied");
        for _ in 0..2 {
            let again = asked(
                p.call("hylla_attachment_read", read(attachment.id.as_str()))
                    .await,
            );
            assert_eq!(again["state"], "denied");
        }
        assert_eq!(
            st().settings()
                .file_trust_check(path.as_str(), facts["sha256"].as_str().expect("hash"))
                .await
                .expect("check"),
            hylla_settings::FileTrust::Denied
        );
        // No answer can be given about anything but a linked file.
        for other in [path.as_str(), "hylla.work@main/card/shots"] {
            let refused = p
                .call("hylla_attachment_trust_set", answer(other, "trusted"))
                .await;
            assert!(
                matches!(&refused, Err(m) if m.contains("no longer on the board")),
                "{other}: {refused:?}"
            );
        }
        let trusted = p
            .call(
                "hylla_attachment_trust_set",
                answer(attachment.id.as_str(), "trusted"),
            )
            .await
            .expect("the answer lands");
        assert_eq!(trusted["state"], "trusted");

        let got = p
            .call("hylla_attachment_read", read(attachment.id.as_str()))
            .await
            .expect("bytes by id");
        assert_eq!(got, json!(PNG));

        let card = hylla_fe_api::parse_node_id("hylla.work@main/card/shots").expect("id");
        for other in [
            path.as_str(),
            card.as_str(),
            "hylla.work@main/attachment/nope",
        ] {
            let refused = p.call("hylla_attachment_read", read(other)).await;
            assert!(
                matches!(&refused, Err(m) if m == "This file is no longer on the board."),
                "{other}: {refused:?}"
            );
        }
        let by_path_key = p.call("hylla_attachment_read", json!({"path": path})).await;
        assert!(
            matches!(&by_path_key, Err(m) if m.contains("missing required key attachmentId")),
            "{by_path_key:?}"
        );

        let mut edited = PNG.to_vec();
        *edited.last_mut().expect("byte") ^= 1;
        std::fs::write(&path, &edited).expect("edit");
        let changed = p
            .call("hylla_attachment_read", read(attachment.id.as_str()))
            .await;
        assert!(
            matches!(&changed, Err(m) if m.contains("changed after it was attached")),
            "{changed:?}"
        );
        std::fs::remove_file(&path).expect("delete");
        let gone = p
            .call("hylla_attachment_read", read(attachment.id.as_str()))
            .await;
        assert!(
            matches!(&gone, Err(m) if m.contains("moved or deleted")),
            "{gone:?}"
        );

        // One byte more than an answer on the link carries arrives whole, in
        // two parts asked for in turn, each within one frame.
        let big = root.path().join("desktop").join("big.bin");
        let room = super::super::frames::max_raw_reply(super::super::frames::shipped_max_frame());
        let big_bytes: Vec<u8> = (0..room + 1)
            .map(|i| u8::try_from(i % 251).expect("fits"))
            .collect();
        std::fs::write(&big, &big_bytes).expect("big");
        let policy = hylla_fe_api::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .expect("limits")
                .max_bytes,
        );
        let big_node = st()
            .work()
            .attach(
                &card,
                hylla_fe_api::Author::new("orchestrator").expect("author"),
                hylla_fe_api::AttachmentFile::probe(&big, None, &policy).expect("probe"),
            )
            .await
            .expect("attach");
        p.call(
            "hylla_attachment_trust_set",
            answer(big_node.id.as_str(), "trusted"),
        )
        .await
        .expect("the owner trusts the larger file");
        let part = |offset: usize| json!({"attachmentId": big_node.id.as_str(), "offset": offset});
        let bytes_of =
            |v: Value| -> Vec<u8> { serde_json::from_value(v).expect("an answer of bytes") };
        let first = bytes_of(
            p.call("hylla_attachment_read", part(0))
                .await
                .expect("the first part"),
        );
        assert_eq!(first.len(), room);
        // The file changes between the parts: the second still comes from the
        // one verified read, so the two never mix versions.
        std::fs::write(&big, b"replaced").expect("replace");
        let second = bytes_of(
            p.call("hylla_attachment_read", part(first.len()))
                .await
                .expect("the second part"),
        );
        assert_eq!([first, second].concat(), big_bytes);
        assert_eq!(
            st().part_reads().held(),
            0,
            "the last part releases the read"
        );
        // Opened again, the file is read afresh and the change is refused.
        let reopened = p.call("hylla_attachment_read", part(0)).await;
        assert!(
            matches!(&reopened, Err(m) if m.contains("changed after it was attached")),
            "{reopened:?}"
        );
        std::fs::remove_file(&big).expect("remove");

        // The only file that ever held the bytes was the desktop's own, now gone.
        assert_eq!(
            holding(root.path(), &PNG[8..]),
            Vec::<std::path::PathBuf>::new()
        );
    }

    /// A linked file as large as the declared limit, pinned by its bytes,
    /// read on the phone: `hylla_link_read` asks first and then answers its
    /// facts in one frame; the bytes arrive in parts, each within one frame,
    /// and join into the pinned bytes; once the disk changes, the link says so
    /// in one frame and no other bytes are served.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_reads_a_linked_file_by_its_pin_within_the_frame_bound() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();

        let limit = hylla_settings::shipped_attachment_limits()
            .expect("limits")
            .max_bytes
            .get();
        let size = usize::try_from(limit).expect("fits");
        // Text lines of 64 bytes, so the file has lines to link.
        let pinned_bytes: Vec<u8> = (0..size)
            .map(|i| {
                if i % 64 == 63 {
                    b'\n'
                } else {
                    b'a' + u8::try_from(i % 26).expect("fits")
                }
            })
            .collect();
        // A project folder in no repository: the file is pinned where it
        // lies by its size and hash.
        let project = std::fs::canonicalize(root.path())
            .expect("canonical")
            .join("project");
        std::fs::create_dir(&project).expect("project");
        std::fs::write(project.join("big.txt"), &pinned_bytes).expect("big");

        let state = st();
        let work = state.work();
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "big".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    title: "Big".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let pinned = hylla_work::pin_file(
            work,
            state.settings(),
            project.to_str().expect("utf8"),
            project.join("big.txt").to_str().expect("utf8"),
            None,
            Some("main"),
        )
        .await
        .expect("pinned at the limit");
        let (_, added) = work
            .entry_with_links(
                hylla_fe_api::NewWorkNode {
                    kind: hylla_fe_api::WorkNodeKind::Comment,
                    key: "big-link".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    body: "[all of it](./ref/r1)".into(),
                    to: Vec::new(),
                },
                &card.id,
                Vec::new(),
                hylla_work::EntryMeta::default(),
                hylla_work::ItemLinks {
                    links: vec![hylla_work::NewLink {
                        key: "r1".into(),
                        target: hylla_work::NewLinkTarget::File {
                            pinned: Box::new(pinned),
                            lines: None,
                        },
                    }],
                    names: hylla_settings::BoardNames::default(),
                },
            )
            .await
            .expect("an agent's link");
        let id = added[0].id.as_str().to_owned();

        let server = testing::serve(
            &declaration("hylla_link_read,hylla_attachment_read,hylla_attachment_trust_set"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let room = super::super::frames::max_raw_reply(super::super::frames::shipped_max_frame());
        let by_id = json!({"attachmentId": id});

        // An agent linked it: the phone is asked first, and nothing was read.
        let asked = p
            .call("hylla_link_read", by_id.clone())
            .await
            .expect("facts");
        assert_eq!(asked["outcome"], "trust_required", "{asked}");
        assert_eq!(asked["trust"]["size"], json!(limit));
        p.call(
            "hylla_attachment_trust_set",
            json!({"attachmentId": id, "decision": "trusted"}),
        )
        .await
        .expect("the owner trusts it");

        let facts = p
            .call("hylla_link_read", by_id.clone())
            .await
            .expect("facts");
        assert_eq!(facts["outcome"], "pinned", "{facts}");
        assert_eq!(facts["changed"]["state"], "not_tracked", "{facts}");
        assert_eq!(facts["lines"], json!(size / 64));
        assert!(
            serde_json::to_vec(&facts).expect("json").len() <= room,
            "the facts fit one frame"
        );

        let mut joined = Vec::with_capacity(size);
        let mut parts = 0;
        while joined.len() < size {
            let part = p
                .bytes(
                    "hylla_attachment_read",
                    json!({"attachmentId": id, "offset": joined.len()}),
                )
                .await
                .expect("a part");
            assert!(!part.is_empty() && part.len() <= room, "{}", part.len());
            joined.extend_from_slice(&part);
            parts += 1;
        }
        assert!(parts > 1, "a file at the limit needs more than one frame");
        assert!(
            joined == pinned_bytes,
            "the parts join into the pinned bytes"
        );
        assert_eq!(
            st().part_reads().held(),
            0,
            "the last part releases the read"
        );

        // Changed on disk: the link says so, and no other bytes are served.
        std::fs::write(project.join("big.txt"), b"today\n").expect("edit on disk");
        let changed = p
            .call("hylla_link_read", by_id.clone())
            .await
            .expect("facts");
        assert_eq!(changed["outcome"], "content_changed", "{changed}");
        let refused = p
            .bytes(
                "hylla_attachment_read",
                json!({"attachmentId": id, "offset": 0}),
            )
            .await;
        assert!(
            matches!(&refused, Err(m) if m.contains("changed after it was attached")),
            "{refused:?}"
        );
    }

    /// The `[[` picker over the phone in a 5,000-file project: a page says
    /// "50 of 5000" and fits one frame; all 5,000 in one page still fit one
    /// frame, so no page the picker asks for outgrows the link; 3,000 paths
    /// as long as a file system allows do not, so a page stops at the frame
    /// and says where the rest starts. The line
    /// chooser's facts come over too, and a path outside the open folders is
    /// refused as an attached one is. A card's link status crosses as well.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_pages_the_link_picker_within_the_frame_bound() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let project = std::fs::canonicalize(root.path())
            .expect("real")
            .join("project");
        for i in 0..5000 {
            let dir = project.join(format!("src/module_{:03}", i / 50));
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join(format!("component_file_{i:04}.rs")), b"x\n").expect("file");
        }
        handle
            .state::<WorkspaceRegistry>()
            .authorize(&project)
            .expect("open the project");
        st().settings()
            .open_project_set(Some(project.to_str().expect("utf8")))
            .await
            .expect("open project");
        let secret = std::fs::canonicalize(elsewhere.path())
            .expect("real")
            .join("secret.txt");
        std::fs::write(&secret, b"secret\n").expect("secret");
        let card = st()
            .work()
            .create_card(
                hylla_fe_api::NewCard {
                    key: "pick".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    title: "Pick".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");

        let server = testing::serve(
            &declaration("hylla_link_candidates,hylla_link_probe,hylla_link_status"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let room = super::super::frames::max_raw_reply(super::super::frames::shipped_max_frame());
        let page = |limit: u32, cursor: Option<u64>| {
            json!({"request": {"mode": "file", "card_id": card.id.as_str(), "query": "src/",
                               "cursor": cursor, "limit": limit}})
        };

        let first = p
            .call("hylla_link_candidates", page(50, None))
            .await
            .expect("a page");
        assert_eq!(
            (
                first["items"].as_array().map(Vec::len),
                &first["total"],
                &first["next"]
            ),
            (Some(50), &json!(5000), &json!(50)),
            "showing 50 of 5000"
        );
        assert!(serde_json::to_vec(&first).expect("json").len() <= room);
        let all = p
            .call("hylla_link_candidates", page(5000, None))
            .await
            .expect("every file in one page");
        assert_eq!(all["items"].as_array().map(Vec::len), Some(5000));
        let size = serde_json::to_vec(&all).expect("json").len();
        assert!(size <= room, "{size} bytes against a frame room of {room}");

        // The worst case: paths as long as the file system allows, more of
        // them than one frame carries. The page stops at the frame and says
        // where the rest starts.
        let deep = project
            .join("deep")
            .join("d".repeat(200))
            .join("e".repeat(200))
            .join("f".repeat(200));
        std::fs::create_dir_all(&deep).expect("deep dirs");
        for i in 0..3000 {
            std::fs::write(deep.join(format!("{i:04}_{}.rs", "x".repeat(240))), b"x\n")
                .expect("long file");
        }
        let long = |cursor: Option<u64>| {
            json!({"request": {"mode": "file", "card_id": card.id.as_str(), "query": "xxxxxxxx",
                               "cursor": cursor, "limit": 5000}})
        };
        let first = p
            .call("hylla_link_candidates", long(None))
            .await
            .expect("a page of long paths");
        let held = first["items"].as_array().map_or(0, Vec::len);
        let size = serde_json::to_vec(&first).expect("json").len();
        assert!(size <= room, "{size} bytes against a frame room of {room}");
        assert!(held > 0 && held < 3000, "{held} of 3000 in one frame");
        assert_eq!(
            (&first["total"], &first["next"]),
            (&json!(3000), &json!(held)),
            "the page says how many match and where the rest starts"
        );
        let second = p
            .call(
                "hylla_link_candidates",
                long(Some(u64::try_from(held).expect("fits"))),
            )
            .await
            .expect("the next page");
        assert_eq!(second["start"], json!(held));

        let refused = p
            .call(
                "hylla_link_probe",
                json!({"request": {"path": secret.display().to_string()}}),
            )
            .await
            .expect_err("outside the open folders");
        assert!(
            refused.contains("That file is outside the folders open in Hylla."),
            "{refused}"
        );
        let inside = project.join("src/module_000/component_file_0000.rs");
        let facts = p
            .call(
                "hylla_link_probe",
                json!({"request": {"path": inside.display().to_string()}}),
            )
            .await
            .expect("facts");
        assert_eq!(
            (
                &facts["place"],
                &facts["lines"],
                &facts["uncommitted_edits"]
            ),
            (&json!("untracked"), &json!(1), &json!(false)),
            "{facts}"
        );

        let status = p
            .call("hylla_link_status", json!({"cardId": card.id.as_str()}))
            .await
            .expect("status");
        assert_eq!(status, json!({"files": []}));
    }

    /// Runs `git` with no config of the user's or the system's, so the
    /// commit is the same on every machine.
    fn git(dir: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@t.test",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A linked file as large as the declared limit, committed and pinned to
    /// its commit, read on the phone: its facts fit one frame and name the
    /// commit and branch; the bytes arrive in parts within the frame bound and
    /// join into the COMMITTED bytes, even with the file on disk changed,
    /// which is no change to the branch the link compares with.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_reads_a_commit_pinned_file_in_parts_within_the_frame_bound() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();

        let limit = hylla_settings::shipped_attachment_limits()
            .expect("limits")
            .max_bytes
            .get();
        let size = usize::try_from(limit).expect("fits");
        let committed: Vec<u8> = (0..size)
            .map(|i| {
                if i % 64 == 63 {
                    b'\n'
                } else {
                    b'A' + u8::try_from(i % 26).expect("fits")
                }
            })
            .collect();
        let project = std::fs::canonicalize(root.path())
            .expect("canonical")
            .join("repo");
        std::fs::create_dir(&project).expect("repo");
        git(&project, &["init", "-q", "-b", "main"]);
        std::fs::write(project.join("big.txt"), &committed).expect("big");
        git(&project, &["add", "big.txt"]);
        git(&project, &["commit", "-q", "-m", "big"]);

        let state = st();
        let work = state.work();
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "big-git".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    title: "Big".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let pinned = hylla_work::pin_file(
            work,
            state.settings(),
            project.to_str().expect("utf8"),
            project.join("big.txt").to_str().expect("utf8"),
            None,
            None,
        )
        .await
        .expect("pinned to the commit at the limit");
        assert_eq!(pinned.place, hylla_work::FilePlace::Committed);
        let (_, added) = work
            .entry_with_links(
                hylla_fe_api::NewWorkNode {
                    kind: hylla_fe_api::WorkNodeKind::Comment,
                    key: "big-git-link".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    body: "[all of it](./ref/r1)".into(),
                    to: Vec::new(),
                },
                &card.id,
                Vec::new(),
                hylla_work::EntryMeta::default(),
                hylla_work::ItemLinks {
                    links: vec![hylla_work::NewLink {
                        key: "r1".into(),
                        target: hylla_work::NewLinkTarget::File {
                            pinned: Box::new(pinned),
                            lines: None,
                        },
                    }],
                    names: hylla_settings::BoardNames::default(),
                },
            )
            .await
            .expect("an agent's link");
        let id = added[0].id.as_str().to_owned();

        let server = testing::serve(
            &declaration("hylla_link_read,hylla_attachment_read,hylla_attachment_trust_set"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let room = super::super::frames::max_raw_reply(super::super::frames::shipped_max_frame());
        let by_id = json!({"attachmentId": id});
        p.call(
            "hylla_attachment_trust_set",
            json!({"attachmentId": id, "decision": "trusted"}),
        )
        .await
        .expect("the owner trusts it");

        // Changed on disk after the link: the committed bytes are still the
        // ones served.
        std::fs::write(project.join("big.txt"), b"today\n").expect("edit on disk");
        let facts = p
            .call("hylla_link_read", by_id.clone())
            .await
            .expect("facts");
        assert_eq!(facts["outcome"], "pinned", "{facts}");
        assert_eq!(facts["branch"], "main", "{facts}");
        assert_eq!(facts["changed"]["state"], "unchanged", "{facts}");
        assert!(
            facts["commit"].as_str().is_some_and(|c| c.len() == 40),
            "{facts}"
        );
        assert_eq!(facts["lines"], json!(size / 64));
        assert!(
            serde_json::to_vec(&facts).expect("json").len() <= room,
            "the facts fit one frame"
        );

        let mut joined = Vec::with_capacity(size);
        let mut parts = 0;
        while joined.len() < size {
            let part = p
                .bytes(
                    "hylla_attachment_read",
                    json!({"attachmentId": id, "offset": joined.len()}),
                )
                .await
                .expect("a part");
            assert!(!part.is_empty() && part.len() <= room, "{}", part.len());
            joined.extend_from_slice(&part);
            parts += 1;
        }
        assert!(parts > 1, "a file at the limit needs more than one frame");
        assert!(
            joined == committed,
            "the parts join into the committed bytes, not today's file"
        );
        assert_eq!(
            st().part_reads().held(),
            0,
            "the last part releases the read"
        );
    }

    /// Every commit pin anywhere in a board read, as `(commit, branch)`.
    fn commit_pins(read: &Value, out: &mut Vec<(String, String)>) {
        match read {
            Value::Object(map) => {
                if let Some(pin) = map.get("pin").filter(|p| p["kind"] == "commit") {
                    out.push((
                        pin["commit"].as_str().unwrap_or_default().to_owned(),
                        pin["branch"].as_str().unwrap_or_default().to_owned(),
                    ));
                }
                for value in map.values() {
                    commit_pins(value, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    commit_pins(item, out);
                }
            }
            _ => {}
        }
    }

    /// The attachment pin, which every board read carries for each linked file: a
    /// card whose comments each link several committed files, at a working card's size and a
    /// long agent thread's, reaches the phone in the card read and the whole board equal to
    /// the desktop's own answer, with every pin, in parts past one part's size and inside the
    /// frame bound. Nothing is refused for its size and nothing is cut.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_card_of_pinned_file_links_reaches_the_phone_whole_with_every_pin() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();

        // A repository with source files at paths as deep as a real crate's, on a branch named
        // as a lane's is.
        let project = std::fs::canonicalize(root.path())
            .expect("canonical")
            .join("repo");
        let branch = "work/links-attachment-pins";
        std::fs::create_dir_all(project.join("crates/hylla-work/src")).expect("repo");
        git(&project, &["init", "-q", "-b", branch]);
        // Each comment links this many files of its own: a card holds one attachment per file
        // it links, however many comments link it, so only distinct files add pins.
        const FILES: usize = 5;
        // Comments on the card at each read: a working card's thread, then a long agent
        // thread of 120 reports, 600 distinct files in all.
        const STAGES: [usize; 2] = [40, 120];
        const POOL: usize = STAGES[1] * FILES;
        let paths: Vec<std::path::PathBuf> = (0..POOL)
            .map(|i| {
                project.join(format!(
                    "crates/hylla-work/src/attachment_pin_module_{i}.rs"
                ))
            })
            .collect();
        for (i, path) in paths.iter().enumerate() {
            std::fs::write(path, format!("fn line_{i}() -> u32 {{ 1 }}\n").repeat(400))
                .expect("source file");
        }
        git(&project, &["add", "."]);
        git(&project, &["commit", "-q", "-m", "sources"]);

        let state = st();
        let work = state.work();
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "pins".into(),
                    author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                    title: "Pinned links".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let server = testing::serve(
            &declaration("hylla_kanban_card,hylla_kanban_board"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let accepted = p.call("rpc_split_accept", json!({})).await;
        let part_bytes = accepted
            .as_ref()
            .ok()
            .and_then(|v| v["part_bytes"].as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_else(|| panic!("the link splits answers: {accepted:?}"));

        let bound = super::super::frames::shipped_max_frame();
        // A comment's text the length of an agent's report that cites its files.
        let text = |n: usize| {
            let refs: String = (0..FILES)
                .map(|f| format!("[file {f}](./ref/r{f}) "))
                .collect();
            format!(
                "Report {n}: {refs}{}",
                "the change and why it holds. ".repeat(20)
            )
        };
        let mut comments = 0usize;
        let mut sizes = Vec::new();
        // A working card's thread, then a long agent thread.
        for target in [STAGES[0], STAGES[1]] {
            let started = std::time::Instant::now();
            while comments < target {
                let mut links = Vec::with_capacity(FILES);
                for f in 0..FILES {
                    let file = hylla_work::pin_file(
                        work,
                        state.settings(),
                        project.to_str().expect("utf8"),
                        paths[comments * FILES + f].to_str().expect("utf8"),
                        None,
                        None,
                    )
                    .await
                    .expect("pinned to the commit");
                    assert_eq!(file.place, hylla_work::FilePlace::Committed);
                    let start = u32::try_from(1 + (comments + f) % 300).expect("fits");
                    links.push(hylla_work::NewLink {
                        key: format!("r{f}"),
                        target: hylla_work::NewLinkTarget::File {
                            pinned: Box::new(file),
                            lines: Some(
                                hylla_work::LineRange::new(start, start + 40).expect("lines"),
                            ),
                        },
                    });
                }
                work.entry_with_links(
                    hylla_fe_api::NewWorkNode {
                        kind: hylla_fe_api::WorkNodeKind::Comment,
                        key: format!("pins-{comments}"),
                        author: hylla_fe_api::Author::new("orchestrator").expect("author"),
                        body: text(comments),
                        to: Vec::new(),
                    },
                    &card.id,
                    Vec::new(),
                    hylla_work::EntryMeta::default(),
                    hylla_work::ItemLinks {
                        links,
                        names: hylla_settings::BoardNames::default(),
                    },
                )
                .await
                .expect("a comment linking every file");
                comments += 1;
            }
            let written = started.elapsed();
            let id = card.id.as_str().to_owned();
            let on_phone = p.call("hylla_kanban_card", json!({"cardId": id})).await;
            let on_desktop = seen(settings_cmds::hylla_kanban_card(st(), id.clone()).await);
            assert!(on_phone.is_ok(), "{comments} comments: {on_phone:?}");
            assert_eq!(
                on_phone, on_desktop,
                "{comments} comments: the card arrives as is"
            );
            let read = on_phone.expect("checked");
            let mut pins = Vec::new();
            commit_pins(&read, &mut pins);
            assert_eq!(
                pins.len(),
                comments * FILES,
                "{comments} comments: every linked file carries its pin"
            );
            assert!(
                pins.iter()
                    .all(|(commit, at)| commit.len() == 40 && at == branch),
                "every pin names its 40-digit commit and the branch: {:?}",
                pins.first()
            );
            let card_bytes = serde_json::to_vec(&read).expect("prints").len();
            // What the pins alone add: each `"pin":{...},` in the printed answer.
            let pin_bytes: usize = pins
                .iter()
                .map(|(commit, at)| {
                    let pin = json!({"kind": "commit", "commit": commit, "branch": at});
                    serde_json::to_vec(&pin).expect("prints").len() + r#""pin":,"#.len()
                })
                .sum();

            let whole = p.call("hylla_kanban_board", json!({})).await;
            let d = seen(settings_cmds::hylla_kanban_board(st()).await);
            assert!(whole.is_ok(), "{comments} comments: {whole:?}");
            assert_eq!(whole, d, "{comments} comments: the board arrives as is");
            let board_bytes = serde_json::to_vec(&whole.expect("checked"))
                .expect("prints")
                .len();
            sizes.push((
                comments,
                pins.len(),
                card_bytes,
                pin_bytes,
                board_bytes,
                written.as_secs(),
            ));
        }
        let (_, _, card_bytes, _, board_bytes, _) = *sizes.last().expect("sizes");
        // The long thread is past one part, so it crossed in parts, and far inside the frame
        // bound a phone that reads no parts can take whole.
        assert!(
            card_bytes > part_bytes && board_bytes > part_bytes,
            "the long thread crossed in parts: {sizes:?}"
        );
        assert!(
            card_bytes < bound && board_bytes < bound,
            "a long thread of pinned links fits one frame whole: {sizes:?}"
        );
        println!(
            "pinned-link card over the link (part {part_bytes} B, frame {bound} B; comments, \
             pins, card B, of it pins B, board B, write s): {sizes:?}"
        );
    }

    /// The phone answers a board card's question through the desktop's own
    /// command: the answer lands, names no run, and a second answer from the
    /// desktop meets the same refusal the phone would.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_answers_a_board_card_question() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let work = hylla::test_runner_work(root.path()).await;
        let (card, question) = hylla::seed_board_question(&work, "phone").await;

        let server = testing::serve(&declaration("hylla_card_answer"), &handle)
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };

        let request = |text: &str| json!({"card_id": card, "question_id": question, "text": text, "to": ["orchestrator"]});
        let r = p
            .call(
                "hylla_card_answer",
                json!({"request": request("from the phone")}),
            )
            .await
            .expect("the phone's answer is accepted");
        assert_eq!(
            (&r["run_id"], &r["step_key"], &r["run_status"]),
            (&Value::Null, &Value::Null, &Value::Null),
            "{r}"
        );
        let answer = work
            .node(
                &hylla_fe_api::parse_node_id(r["answer_id"].as_str().expect("answer id"))
                    .expect("answer id parses"),
            )
            .await
            .expect("the phone's answer is in the graph");
        assert_eq!(answer.body, "from the phone");

        let r = p
            .call("hylla_card_answer", json!({"request": request("again")}))
            .await;
        let d = seen(
            hylla::hylla_card_answer(
                handle.state::<HyllaState>(),
                handle.state::<WorkspaceRegistry>(),
                from(&request("again")),
            )
            .await,
        );
        assert!(
            matches!(&r, Err(m) if m.contains("already answered")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
    }

    /// The phone approves and denies an agent's settings request through the
    /// desktop's own command: an approval applies the change,
    /// a denial applies nothing and keeps the person's words, a written reply
    /// is refused, and the desktop's own command answers each alike.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_approves_and_denies_a_settings_request() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        let settings = state.settings().clone();
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let open = || handle.state::<WorkspaceRegistry>();
        let work = hylla::test_runner_work(root.path()).await;
        let (card, question) =
            hylla::seed_settings_request(&work, &settings, "probe.phone", json!(true)).await;
        let (deny_card, deny_question) =
            hylla::seed_settings_request(&work, &settings, "probe.denied", json!(1)).await;

        let server = testing::serve(
            &declaration("hylla_card_answer,hylla_kanban_board"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let request = |card: &str, question: &str, decision: Option<&str>, text: &str| {
            let mut r = json!({"card_id": card, "question_id": question, "text": text, "to": ["orchestrator"]});
            if let Some(decision) = decision {
                r["decision"] = json!(decision);
            }
            r
        };

        // Words alone never settle it, on either side.
        let written = request(&card, &question, None, "yes please");
        let r = p
            .call("hylla_card_answer", json!({"request": written}))
            .await;
        let d = seen(hylla::hylla_card_answer(st(), open(), from(&written)).await);
        assert!(
            matches!(&r, Err(m) if m.contains("choose Approve or Deny")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
        assert!(settings
            .setting_get("probe.phone")
            .await
            .expect("read")
            .is_none());

        let approve = request(&card, &question, Some("approve"), "");
        p.call("hylla_card_answer", json!({"request": approve}))
            .await
            .expect("the phone's approval is taken");
        assert_eq!(
            settings
                .setting_get("probe.phone")
                .await
                .expect("read")
                .map(|r| r.value),
            Some(json!(true)),
            "the phone's yes applied it"
        );
        // The call returns once settings.db holds the decision; the card's
        // row is the catch-up's, which the reads below are about.
        st().card_answer().caught_up().await;
        let again = seen(hylla::hylla_card_answer(st(), open(), from(&approve)).await);
        assert!(
            matches!(&again, Err(m) if m.contains("already answered")),
            "{again:?}"
        );
        // Decided, it waits on the person no more.
        let done = hylla_work::settings_request::decided_column(&settings)
            .await
            .expect("the board declares where decided work goes");
        let column_of = |card: String| {
            let work = &work;
            async move {
                work.node(&hylla_fe_api::parse_node_id(&card).expect("card id parses"))
                    .await
                    .expect("the card")
                    .column
            }
        };
        assert_eq!(
            column_of(card.clone()).await.as_deref(),
            Some(done.as_str()),
            "the phone's yes took the card out of Waiting on you"
        );

        let deny = request(&deny_card, &deny_question, Some("deny"), "Not today.");
        let r = p
            .call("hylla_card_answer", json!({"request": deny}))
            .await
            .expect("the phone's denial is taken");
        st().card_answer().caught_up().await;
        let answer = work
            .node(
                &hylla_fe_api::parse_node_id(r["answer_id"].as_str().expect("answer id"))
                    .expect("answer id parses"),
            )
            .await
            .expect("the denial is on the board");
        assert_eq!(
            answer.body,
            "Denied. Nothing was changed: Probe denied.\n\nNot today."
        );
        assert!(
            settings
                .setting_get("probe.denied")
                .await
                .expect("read")
                .is_none(),
            "a denial applies nothing"
        );
        assert_eq!(
            column_of(deny_card.clone()).await.as_deref(),
            Some(done.as_str()),
            "the phone's no took the card out of Waiting on you"
        );

        // Each decided card says what was decided, not the ask, read alike
        // on the phone and the desktop.
        let on_phone = p
            .call("hylla_kanban_board", json!({}))
            .await
            .expect("the phone reads the board");
        let on_desktop = seen(settings_cmds::hylla_kanban_board(st()).await)
            .expect("the desktop reads the board");
        assert_eq!(
            on_phone, on_desktop,
            "the phone reads what the desktop reads"
        );
        let body_of = |id: &str| {
            on_phone["free_cards"]
                .as_array()
                .and_then(|cards| cards.iter().find(|c| c["id"] == json!(id)))
                .map(|c| c["body"].clone())
        };
        assert_eq!(body_of(&card), Some(json!("Approved: 1 change applied.")));
        assert_eq!(body_of(&deny_card), Some(json!("Denied: nothing changed.")));
    }

    /// The board the phone reads grows past the link's frame bound and goes
    /// on growing: at every size both board reads arrive over the real link
    /// whole and equal to the desktop's own answer, split into parts once
    /// they pass the bound. None is refused for its size, and nothing is cut.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_board_growing_past_the_frame_bound_reaches_the_phone_whole() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let column = st()
            .settings()
            .vocab_column_list(None)
            .await
            .expect("columns")
            .items
            .into_iter()
            .next()
            .expect("a shipped column")
            .name;
        let cols = hylla_fe_api::DeclaredColumns::new([column.as_str()]).expect("columns");

        let server = testing::serve(
            &declaration("hylla_kanban_board,hylla_kanban_board_since"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let accepted = p.call("rpc_split_accept", json!({})).await;
        assert!(accepted.is_ok(), "{accepted:?}");

        let bound = super::super::frames::shipped_max_frame();
        // A card's text the size of a long card on the developer's board.
        let text: String = "words of a long card, ".repeat(400);
        let author = || hylla_fe_api::Author::new("orchestrator").expect("author");
        let mut made = 0usize;
        let mut sizes = Vec::new();
        let mut held: Option<Value> = None;
        // Below the bound, past it, and well past it.
        for target in [bound / 2, bound + bound / 4, 2 * bound + bound / 2] {
            loop {
                let light = serde_json::to_vec(
                    &settings_cmds::hylla_kanban_board_since(st(), from(&json!({"since": 0})))
                        .await
                        .expect("light list"),
                )
                .expect("prints")
                .len();
                if light > target {
                    break;
                }
                for _ in 0..50 {
                    st().work()
                        .create_card(
                            hylla_fe_api::NewCard {
                                key: format!("grow-{made}"),
                                author: author(),
                                title: format!("Card {made}"),
                                column: column.clone(),
                                body: text.clone(),
                                to: Vec::new(),
                            },
                            &cols,
                        )
                        .await
                        .expect("card");
                    made += 1;
                }
            }
            let whole = p.call("hylla_kanban_board", json!({})).await;
            let d = seen(settings_cmds::hylla_kanban_board(st()).await);
            assert!(whole.is_ok(), "{made} cards: {whole:?}");
            assert_eq!(whole, d, "{made} cards: the whole board arrives as is");
            let whole_bytes = serde_json::to_vec(&whole.expect("checked"))
                .expect("prints")
                .len();
            let light = p
                .call("hylla_kanban_board_since", json!({"request": {"since": 0}}))
                .await;
            let d = seen(
                settings_cmds::hylla_kanban_board_since(st(), from(&json!({"since": 0}))).await,
            );
            assert!(light.is_ok(), "{made} cards: {light:?}");
            assert_eq!(light, d, "{made} cards: the light list arrives as is");
            let changes = light.expect("checked");
            assert_eq!(
                changes["open_count"].as_u64(),
                u64::try_from(made).ok(),
                "every card is in the list"
            );
            // A reader that held the last size asks only for what changed,
            // and every card made since arrives, however many.
            if let Some(prior) = held.take() {
                let ask = json!({"since": prior["at"], "store_id": prior["store_id"], "held": prior["held"]});
                let delta = p
                    .call("hylla_kanban_board_since", json!({"request": ask}))
                    .await;
                let d = seen(settings_cmds::hylla_kanban_board_since(st(), from(&ask)).await);
                assert_eq!(delta, d, "{made} cards: the changes arrive as is");
                let delta = delta.expect("changes");
                assert_ne!(delta["since"], 0, "answered as changes, not whole");
            }
            let light_bytes = serde_json::to_vec(&changes).expect("prints").len();
            sizes.push((made, whole_bytes, light_bytes));
            held = Some(changes);
        }
        let (_, _, largest) = *sizes.last().expect("sizes");
        assert!(
            largest > 2 * bound,
            "the test reached past twice the bound: {sizes:?}"
        );
        println!("board sizes over the link (frame {bound} B): {sizes:?}");
    }

    /// A settings request whose changes, each with the words the person
    /// reads, run past the link's frame bound reaches the phone whole: every
    /// change, every name, nothing cut.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_settings_request_past_the_frame_bound_reaches_the_phone_whole() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let bound = super::super::frames::shipped_max_frame();
        // One declaration with many long fields, as a whole Pairing or route
        // table set at once is: every field a line of its own.
        let field = "a declared value of a realistic length, ".repeat(8);
        let fields = (bound * 2) / field.len() / 2 + 1;
        let value: serde_json::Map<String, Value> = (0..fields)
            .map(|i| (format!("field_{i:04}"), json!(field.clone())))
            .collect();
        let settings = st().settings().clone();
        let (card, _question) = hylla::seed_settings_request(
            st().work(),
            &settings,
            "probe.many",
            Value::Object(value),
        )
        .await;

        let server = testing::serve(&declaration("hylla_kanban_board"), &handle)
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let accepted = p.call("rpc_split_accept", json!({})).await;
        assert!(accepted.is_ok(), "{accepted:?}");
        let whole = p.call("hylla_kanban_board", json!({})).await;
        let d = seen(settings_cmds::hylla_kanban_board(st()).await);
        assert!(whole.is_ok(), "{whole:?}");
        assert_eq!(whole, d, "the request arrives as the desktop answers it");
        let board = whole.expect("checked");
        let bytes = serde_json::to_vec(&board).expect("prints").len();
        assert!(
            bytes > bound,
            "the read passed the bound: {bytes} of {bound}"
        );
        let request = board["free_cards"]
            .as_array()
            .and_then(|cards| cards.iter().find(|c| c["id"] == json!(card)))
            .map(|c| c["questions"][0]["settings_request"].clone())
            .expect("the request card");
        let changes = request["changes"].as_array().expect("changes");
        assert_eq!(changes.len(), fields, "every change arrives");
        assert!(
            changes.iter().all(|c| c["words"]["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("Probe many · "))
                && c["words"]["to"] == json!(field)),
            "every change carries its words, whole"
        );
    }

    /// A phone installed before `to` existed sends an answer, a comment and a
    /// card naming no one. Each is written, addressed as the desktop's own
    /// composer addresses it untouched, and the desktop's own command gives
    /// the same answer. An explicit empty pick is still refused alike on both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_older_phone_that_names_no_one_can_still_write() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        state
            .settings()
            .vocab_column_declare("todo", 1000)
            .await
            .expect("column");
        state
            .settings()
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["orchestrator".to_owned(), "planner".to_owned()],
            })
            .await
            .expect("recipients");
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let open = || handle.state::<WorkspaceRegistry>();
        let work = hylla::test_runner_work(root.path()).await;
        let (card, question) = hylla::seed_board_question(&work, "old-phone").await;
        let (desk_card, desk_question) = hylla::seed_board_question(&work, "old-desk").await;

        let server = testing::serve(
            &declaration("hylla_card_answer,hylla_card_comment,hylla_card_create"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let work = &work;
        let to_of = move |id: &Value| {
            let id = hylla_fe_api::parse_node_id(id.as_str().expect("an id")).expect("id parses");
            async move { work.node(&id).await.expect("written").to }
        };
        // Stored by the name each goes by now: the shipped alias makes
        // "orchestrator" mean "orch".
        let defaults = ["orch", "planner"];

        // An explicit empty pick is refused alike, before anything is written.
        let empty = json!({"card_id": card, "question_id": question, "text": "x", "to": []});
        let r = p.call("hylla_card_answer", json!({"request": empty})).await;
        let d = seen(hylla::hylla_card_answer(st(), open(), from(&empty)).await);
        assert!(
            matches!(&r, Err(m) if m.contains("Pick who gets this.")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
        let empty = json!({"key": "k-empty", "title": "T", "column": "todo", "to": []});
        let r = p.call("hylla_card_create", json!({"request": empty})).await;
        let d = seen_typed(attachments::hylla_card_create(st(), open(), from(&empty)).await);
        assert!(
            matches!(&r, Err(m) if m.contains("Pick who gets this.")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");

        let answer = |card: &str, question: &str| json!({"card_id": card, "question_id": question, "text": "from an old phone"});
        let r = p
            .call(
                "hylla_card_answer",
                json!({"request": answer(&card, &question)}),
            )
            .await
            .expect("the phone's answer naming no one is taken");
        assert_eq!(to_of(&r["answer_id"]).await, defaults);
        let d = hylla::hylla_card_answer(st(), open(), from(&answer(&desk_card, &desk_question)))
            .await
            .expect("the desktop takes it too");
        assert_eq!(
            to_of(&Value::String(d.answer_id)).await,
            defaults,
            "the phone and the desktop address it alike"
        );

        let create =
            |key: &str| json!({"key": key, "title": "From an old phone", "column": "todo"});
        let r = p
            .call("hylla_card_create", json!({"request": create("k-phone")}))
            .await
            .expect("the phone's card naming no one is written");
        assert_eq!(to_of(&r["card_id"]).await, defaults);
        let d = attachments::hylla_card_create(st(), open(), from(&create("k-desk")))
            .await
            .expect("the desktop writes it too");
        assert_eq!(to_of(&Value::String(d.card_id)).await, defaults);

        let comment = |key: &str| json!({"card_id": card, "key": key, "text": "still here"});
        let r = p
            .call("hylla_card_comment", json!({"request": comment("c-phone")}))
            .await
            .expect("the phone's comment naming no one is written");
        assert_eq!(to_of(&r["node_id"]).await, defaults);
        let d = attachments::hylla_card_comment(st(), open(), from(&comment("c-desk")))
            .await
            .expect("the desktop writes it too");
        assert_eq!(to_of(&Value::String(d.node_id)).await, defaults);
    }

    /// A key used again is refused with the node it saved. That refusal reaches
    /// the phone as the JSON text of the desktop's own, field for field: the
    /// phone is where a send loses its reply, and without the field its
    /// composer cannot tell the same words already saved from a real refusal.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_already_saved_refusal_reaches_the_phone_with_its_node() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        state
            .settings()
            .vocab_column_declare("todo", 1000)
            .await
            .expect("column");
        state
            .settings()
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["planner".to_owned()],
            })
            .await
            .expect("recipients");
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let open = || handle.state::<WorkspaceRegistry>();

        let server = testing::serve(
            &declaration("hylla_card_comment,hylla_card_create"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };

        let create = |title: &str| {
            json!({
                "key": "k-again", "title": title, "column": "todo", "to": ["planner"],
            })
        };
        let made = p
            .call(
                "hylla_card_create",
                json!({"request": create("From the phone")}),
            )
            .await
            .expect("the card is made");
        let comment = |text: &str| {
            json!({
                "card_id": made["card_id"], "key": "c-again", "text": text, "to": ["planner"],
            })
        };
        let said = p
            .call(
                "hylla_card_comment",
                json!({"request": comment("First words.")}),
            )
            .await
            .expect("the comment is written");

        let r = p
            .call(
                "hylla_card_comment",
                json!({"request": comment("New words.")}),
            )
            .await;
        let d = seen_typed(
            attachments::hylla_card_comment(st(), open(), from(&comment("New words."))).await,
        );
        let refusal: Value =
            serde_json::from_str(r.as_ref().expect_err("the key is used")).expect("json");
        assert_eq!(refusal["already_saved"], json!(true), "{refusal}");
        assert_eq!(refusal["node_id"], said["node_id"], "{refusal}");
        assert_eq!(r, d, "the phone and the desktop refuse alike");

        let r = p
            .call(
                "hylla_card_create",
                json!({"request": create("A new title")}),
            )
            .await;
        let d = seen_typed(
            attachments::hylla_card_create(st(), open(), from(&create("A new title"))).await,
        );
        let refusal: Value =
            serde_json::from_str(r.as_ref().expect_err("the key is used")).expect("json");
        assert_eq!(refusal["already_saved"], json!(true), "{refusal}");
        assert_eq!(refusal["node_id"], made["card_id"], "{refusal}");
        assert_eq!(r, d, "the phone and the desktop refuse alike");
    }

    /// A draft started with no one picked is saved, continued and sent from
    /// the phone as from the desktop, each through the desktop's own command:
    /// Save draft needs no recipient; a save over a change the other device
    /// made is refused and writes nothing; leaving Drafts while it names no
    /// one is refused, naming why; once someone is picked it goes to them and
    /// no default rides along. A card someone else made keeps its
    /// maker's words. Every refusal reads the same on both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_draft_for_no_one_is_saved_continued_and_sent_from_the_phone() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        state
            .settings()
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["orchestrator".to_owned(), "planner".to_owned()],
            })
            .await
            .expect("recipients");
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let open = || handle.state::<WorkspaceRegistry>();
        let work = hylla::test_runner_work(root.path()).await;
        let server = testing::serve(
            &declaration("hylla_card_create,hylla_card_edit,hylla_card_move"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let id_of = |id: &str| hylla_fe_api::parse_node_id(id).expect("id parses");

        // Save draft: no one picked, into Drafts, alike on both.
        let draft = |key: &str| json!({"key": key, "title": "An idea", "body": "first words", "column": "drafts", "to": []});
        let made = p
            .call("hylla_card_create", json!({"request": draft("d-phone")}))
            .await
            .expect("the phone saves a draft for no one");
        let desk = attachments::hylla_card_create(st(), open(), from(&draft("d-desk")))
            .await
            .expect("the desktop saves one too");
        for id in [made["card_id"].as_str().expect("id"), desk.card_id.as_str()] {
            let saved = work.node(&id_of(id)).await.expect("saved");
            assert!(
                saved.to.is_empty(),
                "a draft goes to no one: {:?}",
                saved.to
            );
            assert_eq!(saved.column.as_deref(), Some("drafts"));
        }

        // The phone continues the draft the desktop started.
        let card = desk.card_id.clone();
        let first = work
            .node(&id_of(&card))
            .await
            .expect("read")
            .uuid
            .to_string();
        let edit = |version: &str, title: &str| json!({"card_id": card, "card_version": version, "title": title, "body": "written further"});
        let after = p
            .call(
                "hylla_card_edit",
                json!({"request": edit(&first, "A sharper idea")}),
            )
            .await
            .expect("the phone edits the desktop's draft");
        let now = work.node(&id_of(&card)).await.expect("read");
        assert_eq!(now.title.as_deref(), Some("A sharper idea"));
        assert_eq!(now.body, "written further");
        assert_eq!(after["version"], json!(now.uuid.to_string()));

        // A save made over the phone's change is refused on both; the text
        // the phone saved stays.
        let r = p
            .call("hylla_card_edit", json!({"request": edit(&first, "Stale")}))
            .await;
        let d =
            seen(settings_cmds::hylla_card_edit(st(), open(), from(&edit(&first, "Stale"))).await);
        assert!(
            matches!(&r, Err(m) if m.contains("reload and try again")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
        let kept = work.node(&id_of(&card)).await.expect("read");
        assert_eq!(kept.title.as_deref(), Some("A sharper idea"));

        // Leaving Drafts while it names no one is refused, naming why.
        let version = kept.uuid.to_string();
        let out =
            |version: &str| json!({"card_id": card, "card_version": version, "column": "ready"});
        let r = p
            .call("hylla_card_move", json!({"request": out(&version)}))
            .await;
        let d = seen(settings_cmds::hylla_card_move(st(), from(&out(&version))).await);
        assert!(
            matches!(&r, Err(m) if m.contains("goes to no one yet, so it stays in Drafts")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
        let stayed = work.node(&id_of(&card)).await.expect("read");
        assert_eq!(stayed.column.as_deref(), Some("drafts"));
        assert_eq!(stayed.uuid.to_string(), version, "nothing was written");

        // Picked on the phone, it goes to that one alone.
        let pick = json!({"card_id": card, "card_version": version, "to": ["planner"]});
        let picked = p
            .call("hylla_card_edit", json!({"request": pick}))
            .await
            .expect("the phone picks who gets it");
        let version = picked["version"].as_str().expect("version").to_owned();
        let sent = p
            .call("hylla_card_move", json!({"request": out(&version)}))
            .await
            .expect("now it is sent");
        assert_eq!(sent["column"], json!("ready"));
        let head = work.head().await.expect("head");
        let line = head
            .sources_into(&id_of(&card), hylla_fe_api::WorkEdgeKind::On)
            .iter()
            .map(|id| head.node(id).expect("line"))
            .rfind(|n| n.change.is_some())
            .expect("the move's line");
        assert_eq!(line.to, ["planner"], "no default rides along");

        // A card someone else made keeps its maker's words, on both.
        let theirs = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "agents-own".to_owned(),
                    author: hylla_fe_api::Author::new("builder").expect("author"),
                    title: "Agent's card".to_owned(),
                    column: "ready".to_owned(),
                    body: "its words".to_owned(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("an agent's card");
        let rewrite = json!({
            "card_id": theirs.id.as_str(), "card_version": theirs.uuid.to_string(),
            "title": "Taken over",
        });
        let r = p.call("hylla_card_edit", json!({"request": rewrite})).await;
        let d = seen(settings_cmds::hylla_card_edit(st(), open(), from(&rewrite)).await);
        assert!(
            matches!(&r, Err(m) if m.contains("Only builder, who made this card, can change its title or text")),
            "{r:?}"
        );
        assert_eq!(r, d, "the phone and the desktop refuse alike");
        assert_eq!(
            work.node(&theirs.id).await.expect("read").title.as_deref(),
            Some("Agent's card")
        );

        // Who may edit is the author's to name: the person names none on an
        // agent's card, and the person's own cards name none at all; alike on
        // both, and nothing is written.
        for (on, version, words) in [
            (
                theirs.id.as_str().to_owned(),
                theirs.uuid.to_string(),
                "Only builder, who made this card, names who may edit it",
            ),
            (
                card.clone(),
                work.node(&id_of(&card))
                    .await
                    .expect("read")
                    .uuid
                    .to_string(),
                "Nobody but the person edits the person's own cards",
            ),
        ] {
            let naming = json!({"card_id": on, "card_version": version, "editors": ["librarian"]});
            let r = p.call("hylla_card_edit", json!({"request": naming})).await;
            let d = seen(settings_cmds::hylla_card_edit(st(), open(), from(&naming)).await);
            assert!(matches!(&r, Err(m) if m.contains(words)), "{r:?}");
            assert_eq!(r, d, "the phone and the desktop refuse alike");
            assert!(work
                .node(&id_of(&on))
                .await
                .expect("read")
                .editors
                .is_empty());
        }
    }

    /// A comment draft the desktop saved with no one picked opens on the
    /// phone, is written further there over the version it read, and a save
    /// over a version the other device replaced is answered stale with that
    /// text, alike on both; the phone then removes it once sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_comment_draft_opens_and_continues_on_the_phone() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let work = hylla::test_runner_work(root.path()).await;
        let server = testing::serve(
            &declaration("hylla_draft_get,hylla_draft_save,hylla_draft_clear"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "plan".to_owned(),
                    author: hylla_fe_api::Author::new("planner").expect("author"),
                    title: "Plan".to_owned(),
                    column: "ready".to_owned(),
                    body: "its words".to_owned(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("an agent's card");
        let target = json!({"card_id": card.id.as_str()});
        let save = |text: &str, base: Option<&str>| {
            let mut request = json!({"card_id": card.id.as_str(), "text": text, "to": []});
            if let Some(base) = base {
                request["base"] = json!(base);
            }
            request
        };

        // Started on the desktop for no one; the phone opens it.
        let made = settings_cmds::hylla_draft_save(st(), from(&save("Begun on the Mac", None)))
            .await
            .expect("the desktop saves");
        let hylla_fe_api::drafts::DraftSaveOutcome::Saved { draft: made } = made else {
            panic!("not saved: {made:?}");
        };
        let opened = p
            .call("hylla_draft_get", json!({"request": target}))
            .await
            .expect("the phone reads it");
        assert_eq!(opened["text"], json!("Begun on the Mac"));
        assert_eq!(opened["to"], json!([]));
        assert_eq!(opened["version"], json!(made.version));

        // Written further on the phone, over the version it read.
        let further = p
            .call(
                "hylla_draft_save",
                json!({"request": save("Finished on the phone", Some(&made.version))}),
            )
            .await
            .expect("the phone saves");
        assert_eq!(further["outcome"], json!("saved"));
        let version = further["draft"]["version"]
            .as_str()
            .expect("version")
            .to_owned();

        // A save over the version the phone replaced: stale, alike on both,
        // carrying the phone's text; nothing is written.
        let stale = save("The Mac's late words", Some(&made.version));
        let r = p
            .call("hylla_draft_save", json!({"request": stale}))
            .await
            .expect("answered");
        let d = settings_cmds::hylla_draft_save(st(), from(&stale))
            .await
            .expect("answered");
        assert_eq!(r["outcome"], json!("stale"));
        assert_eq!(r["current"]["text"], json!("Finished on the phone"));
        assert_eq!(r, serde_json::to_value(&d).expect("wire"), "alike on both");
        let kept = settings_cmds::hylla_draft_get(st(), from(&target))
            .await
            .expect("read")
            .expect("kept");
        assert_eq!(kept.text, "Finished on the phone");

        // Sent on the phone: its copy goes, and both read none.
        let cleared = p
            .call(
                "hylla_draft_clear",
                json!({"request": {"card_id": card.id.as_str(), "base": version}}),
            )
            .await
            .expect("the phone removes it");
        assert_eq!(cleared["outcome"], json!("cleared"));
        let r = p
            .call("hylla_draft_get", json!({"request": target}))
            .await
            .expect("read");
        assert_eq!(r, json!(null));
        assert!(settings_cmds::hylla_draft_get(st(), from(&target))
            .await
            .expect("read")
            .is_none());
    }

    /// A draft save on an archived card is answered `archived` with the words
    /// the person reads, alike on the phone and the desktop, and keeps
    /// nothing; once unarchived, the phone's save lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_draft_on_an_archived_card_is_refused_alike_on_the_phone() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let work = hylla::test_runner_work(root.path()).await;
        let server = testing::serve(
            &declaration("hylla_draft_get,hylla_draft_save,hylla_draft_clear"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "shelved".to_owned(),
                    author: hylla_fe_api::Author::new("planner").expect("author"),
                    title: "Shelved".to_owned(),
                    column: "ready".to_owned(),
                    body: "its words".to_owned(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("an agent's card");
        let archived = work
            .archive_card(
                &card,
                hylla_fe_api::Author::new("developer").expect("author"),
            )
            .await
            .expect("archived");
        let target = json!({"card_id": card.id.as_str()});
        let save = json!({"card_id": card.id.as_str(), "text": "Typed on the phone", "to": []});

        let r = p
            .call("hylla_draft_save", json!({"request": save}))
            .await
            .expect("answered");
        let d = settings_cmds::hylla_draft_save(st(), from(&save))
            .await
            .expect("answered");
        assert_eq!(
            r,
            json!({
                "outcome": "archived",
                "message": "This card is archived. Unarchive it to keep writing.",
            })
        );
        assert_eq!(r, serde_json::to_value(&d).expect("wire"), "alike on both");
        let r = p
            .call("hylla_draft_get", json!({"request": target}))
            .await
            .expect("read");
        assert_eq!(r, json!(null), "nothing kept");

        work.unarchive_card(
            &archived,
            hylla_fe_api::Author::new("developer").expect("author"),
        )
        .await
        .expect("unarchived");
        let r = p
            .call("hylla_draft_save", json!({"request": save}))
            .await
            .expect("answered");
        assert_eq!(r["outcome"], json!("saved"), "{r}");
    }

    /// A person's draft at three times the agent body limit, of escaped and
    /// four-byte text, crosses the phone link in parts and reads back whole,
    /// as does one character more: only the link's far larger frame cap binds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_persons_draft_far_over_the_body_limit_crosses_the_phone_link_whole() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let work = hylla::test_runner_work(root.path()).await;
        let server = testing::serve(
            &declaration("hylla_draft_get,hylla_draft_save,hylla_draft_clear"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let card = work
            .create_card(
                hylla_fe_api::NewCard {
                    key: "big".to_owned(),
                    author: hylla_fe_api::Author::new("planner").expect("author"),
                    title: "Big".to_owned(),
                    column: "ready".to_owned(),
                    body: "its words".to_owned(),
                    to: Vec::new(),
                },
                &hylla_fe_api::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("an agent's card");
        let text: String = "\"\\\u{1}\u{1F600}".repeat(15_000);
        assert_eq!(text.chars().count(), 60_000);
        let saved = p
            .call(
                "hylla_draft_save",
                json!({"request": {"card_id": card.id.as_str(), "text": text, "to": []}}),
            )
            .await
            .expect("the phone saves");
        assert_eq!(saved["outcome"], json!("saved"));
        let read = p
            .call(
                "hylla_draft_get",
                json!({"request": {"card_id": card.id.as_str()}}),
            )
            .await
            .expect("the phone reads it");
        assert_eq!(
            read["text"].as_str(),
            Some(text.as_str()),
            "read back whole"
        );

        let more = format!("{text}x");
        let version = saved["draft"]["version"].as_str().expect("version");
        let over = p
            .call(
                "hylla_draft_save",
                json!({"request": {"card_id": card.id.as_str(), "text": more, "to": [], "base": version}}),
            )
            .await;
        assert_eq!(over.expect("saved too")["outcome"], json!("saved"));
        let kept = p
            .call(
                "hylla_draft_get",
                json!({"request": {"card_id": card.id.as_str()}}),
            )
            .await
            .expect("read");
        assert_eq!(
            kept["text"].as_str(),
            Some(more.as_str()),
            "read back whole"
        );
    }

    /// Bytes no file in these tests holds by chance.
    const SECRET: &[u8] = b"outside-every-open-folder-5d0c2a";

    /// A file in its own temporary folder, which no test opens.
    fn secret_file() -> (tempfile::TempDir, String) {
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let secret = elsewhere.path().join("secret.txt");
        std::fs::write(&secret, SECRET).expect("secret");
        let secret = std::fs::canonicalize(secret).expect("real");
        (elsewhere, secret.display().to_string())
    }

    /// Every attachment id under `value` whose file is named `file_name`.
    fn attachment_ids(value: &Value, file_name: &str) -> Vec<String> {
        match value {
            Value::Object(map) => {
                let mut ids: Vec<String> = map
                    .values()
                    .flat_map(|v| attachment_ids(v, file_name))
                    .collect();
                if map.get("file_name").and_then(Value::as_str) == Some(file_name) {
                    ids.extend(
                        map.get("attachment_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    );
                }
                ids
            }
            Value::Array(items) => items
                .iter()
                .flat_map(|v| attachment_ids(v, file_name))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// What the phone gets back when it trusts and then reads each of `ids`:
    /// the bytes of the first that reads, or why none did.
    async fn read_back(p: &mut Phone, ids: &[String]) -> Result<Value, String> {
        let mut last = Err("nothing was attached to read".to_owned());
        for id in ids {
            let _trusted = p
                .call(
                    "hylla_attachment_trust_set",
                    json!({"attachmentId": id, "decision": "trusted"}),
                )
                .await;
            last = p
                .call(
                    "hylla_attachment_read",
                    json!({"attachmentId": id, "offset": 0}),
                )
                .await;
            if last.is_ok() {
                return last;
            }
        }
        last
    }

    /// The phone may name a path when it attaches a file to a card, so that
    /// path must sit inside a folder open on the computer, as a new file's
    /// folder must. A file elsewhere is refused, and so is a link inside an
    /// open folder that leads out of it; nothing is attached, and the phone
    /// cannot read the file back. A file inside the open folder still attaches.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_cannot_attach_a_file_outside_the_open_folders() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let (_elsewhere, secret) = secret_file();
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        seed_attachment(st().work(), root.path()).await;
        let shots = st()
            .work()
            .id_for(hylla_fe_api::WorkNodeKind::Card, "shots")
            .expect("the card's id")
            .as_str()
            .to_owned();

        let server = testing::serve(
            &declaration("hylla_card_attach,hylla_attachment_read,hylla_attachment_trust_set"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let attach = |path: &str| json!({"request": {"card_id": shots, "paths": [path]}});
        let on_card = || async {
            let card = settings_cmds::hylla_kanban_card(st(), shots.clone())
                .await
                .expect("the card reads");
            serde_json::to_value(card).expect("the card serializes")
        };

        // No folder is open on the computer.
        let attached = p.call("hylla_card_attach", attach(&secret)).await;
        let ids = attached
            .as_ref()
            .map(|v| attachment_ids(v, "secret.txt"))
            .unwrap_or_default();
        let read = read_back(&mut p, &ids).await;
        assert!(
            read.is_err(),
            "the phone read a file outside the open folders: {read:?}"
        );
        assert!(
            matches!(&attached, Err(m) if m.contains("outside the folders open in Hylla")),
            "{attached:?}"
        );
        assert_eq!(
            attachment_ids(&on_card().await, "secret.txt"),
            Vec::<String>::new()
        );

        // A folder is open, and a link in it leads to the file outside.
        let project = root.path().join("project");
        std::fs::create_dir_all(&project).expect("project");
        let project = std::fs::canonicalize(project).expect("real");
        handle
            .state::<WorkspaceRegistry>()
            .authorize(&project)
            .expect("open the project");
        let link = project.join("secret.txt");
        std::os::unix::fs::symlink(&secret, &link).expect("link");
        let through_link = p
            .call("hylla_card_attach", attach(&link.display().to_string()))
            .await;
        assert!(
            matches!(&through_link, Err(m) if m.contains("outside the folders open in Hylla")),
            "{through_link:?}"
        );
        assert_eq!(
            attachment_ids(&on_card().await, "secret.txt"),
            Vec::<String>::new()
        );

        // The positive control: a file inside the open folder attaches.
        let inside = project.join("inside.txt");
        std::fs::write(&inside, b"inside").expect("inside");
        let attached = p
            .call("hylla_card_attach", attach(&inside.display().to_string()))
            .await
            .expect("a file in an open folder attaches");
        assert_eq!(attached[0]["file_name"], "inside.txt");
    }

    /// An answer's files are paths the phone names too, so they meet the same
    /// rule: a file outside the open folders refuses the whole answer before
    /// it is written, and the phone cannot read the file back. An answer
    /// with no files needs no folder open.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_phone_cannot_send_an_answer_with_a_file_outside_the_open_folders() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let (_elsewhere, secret) = secret_file();
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        app.manage(WorkspaceRegistry::default());
        let handle = app.handle().clone();
        let st = || handle.state::<HyllaState>();
        let work = hylla::test_runner_work(root.path()).await;
        let (card, question) = hylla::seed_board_question(&work, "files").await;

        let server = testing::serve(
            &declaration("hylla_card_answer,hylla_attachment_read,hylla_attachment_trust_set"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let on_card = || async {
            let read = settings_cmds::hylla_kanban_card(st(), card.clone())
                .await
                .expect("the card reads");
            serde_json::to_value(read).expect("the card serializes")
        };

        let answered = p
            .call(
                "hylla_card_answer",
                json!({"request": {"card_id": card, "question_id": question,
                                   "text": "with a file", "attachments": [secret],
                                   "to": ["orchestrator"]}}),
            )
            .await;
        let read = read_back(&mut p, &attachment_ids(&on_card().await, "secret.txt")).await;
        assert!(
            read.is_err(),
            "the phone read a file outside the open folders: {read:?}"
        );
        assert!(
            matches!(&answered, Err(m) if m.contains("outside the folders open in Hylla")),
            "{answered:?}"
        );
        let answers = on_card().await;
        assert!(
            !answers.to_string().contains("with a file"),
            "a refused answer is not written: {answers}"
        );

        let plain = p
            .call(
                "hylla_card_answer",
                json!({"request": {"card_id": card, "question_id": question, "text": "no files",
                                   "to": ["orchestrator"]}}),
            )
            .await;
        assert!(
            plain.is_ok(),
            "an answer with no files needs no folder: {plain:?}"
        );
    }

    /// The fixed ids of the bell script, each later one greater, so the list's
    /// order (newest first, then by id) is one order however the clock ticks.
    fn bell_id(n: u8) -> String {
        format!("00000000-0000-4000-8000-0000000000{n:02x}")
    }

    /// A UTC time as the bell writes it, `YYYY-MM-DDTHH:MM:SS[.fraction]Z`.
    fn is_bell_time(at: &str) -> bool {
        let b = at.as_bytes();
        let digits = |range: std::ops::Range<usize>| {
            b.get(range)
                .is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        };
        let fraction = at.get(19..at.len().saturating_sub(1)).unwrap_or("");
        b.len() >= 20
            && digits(0..4)
            && digits(5..7)
            && digits(8..10)
            && digits(11..13)
            && digits(14..16)
            && digits(17..19)
            && (b[4], b[7], b[10], b[13], b[16]) == (b'-', b'-', b'T', b':', b':')
            && b.last() == Some(&b'Z')
            && (fraction.is_empty()
                || fraction
                    .strip_prefix('.')
                    .is_some_and(|f| !f.is_empty() && f.bytes().all(|d| d.is_ascii_digit())))
    }

    /// Every `at` in `answer` replaced by its rank, newest first, once each is
    /// checked to be a bell time and the list is checked newest first.
    fn without_times(label: &str, answer: Answer) -> Answer {
        let mask = |v: &mut Value, rank: usize| {
            let at = v["at"].as_str().expect("a notice has a time").to_owned();
            assert!(is_bell_time(&at), "{label}: {at:?}");
            v["at"] = json!(format!("rank {rank}"));
            at
        };
        answer.map(|mut value| {
            match &mut value {
                Value::Array(list) => {
                    let times: Vec<String> = list
                        .iter_mut()
                        .enumerate()
                        .map(|(rank, v)| mask(v, rank))
                        .collect();
                    assert!(
                        times.windows(2).all(|w| w[0] >= w[1]),
                        "{label}: newest first {times:?}"
                    );
                }
                Value::Object(_) => drop(mask(&mut value, 0)),
                _ => {}
            }
            value
        })
    }

    /// The phone's bell, over its own link, on a board file in `format`: one
    /// fixed script, each answer as the phone receives it.
    async fn bell_script_on(
        format: hylla_test_support::board_format::BoardFormat,
    ) -> Vec<(&'static str, Answer)> {
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state_in(root.path(), format).await;
        assert_eq!(state.work().format(), format);
        app.manage(state);
        let handle = app.handle().clone();
        let server = testing::serve(
            &declaration("hylla_bell_list,hylla_bell_add,hylla_bell_read,hylla_bell_clear"),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut p = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let waiting = json!({
            "id": bell_id(1), "source": "terminal", "agent": "claude", "kind": "attention",
            "tabId": 2, "leafId": 5, "session": 41, "title": null, "questionId": null,
            "origin": "page-wire", "read": false,
        });
        let asked = json!({
            "id": bell_id(2), "source": "terminal", "agent": "orchestrator", "kind": "question",
            "tabId": 0, "leafId": 0, "session": null, "title": "Which lane?",
            "questionId": "hylla.work@main/question/q1", "origin": "page-wire", "read": false,
        });
        let seen_already = json!({
            "id": bell_id(3), "source": "local", "agent": "codex", "kind": "finished",
            "tabId": 1, "leafId": 1, "session": null, "title": null, "questionId": null,
            "origin": null, "read": true,
        });
        let mut said = Vec::new();
        for (label, notice) in [
            ("add a terminal's notice", &waiting),
            ("add a question", &asked),
            ("add one already seen", &seen_already),
            ("add a key again", &waiting),
        ] {
            let got = p.call("hylla_bell_add", json!({ "notice": notice })).await;
            said.push((label, without_times(label, got)));
        }
        said.push((
            "list",
            without_times("list", p.call("hylla_bell_list", json!({})).await),
        ));
        said.push((
            "read",
            p.call(
                "hylla_bell_read",
                json!({"ids": [bell_id(1), bell_id(3), bell_id(9)]}),
            )
            .await,
        ));
        said.push((
            "clear",
            p.call("hylla_bell_clear", json!({"ids": [bell_id(2), bell_id(9)]}))
                .await,
        ));
        said.push((
            "clear a bad id",
            p.call("hylla_bell_clear", json!({"ids": ["n7"]})).await,
        ));
        said.push((
            "read a bad id",
            p.call("hylla_bell_read", json!({"ids": ["n8"]})).await,
        ));
        said.push((
            "list after",
            without_times("list after", p.call("hylla_bell_list", json!({})).await),
        ));
        said
    }

    /// What the phone gets from every bell call, its refusals' words included,
    /// is the same on a Legacy and a Compact board file, apart from the clock.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_bell_wire_is_the_same_on_both_formats() {
        let mut runs = Vec::new();
        for format in hylla_test_support::board_format::BOARD_FORMATS {
            let _fresh = testing::fresh();
            runs.push(bell_script_on(format).await);
        }
        let (legacy, compact) = (&runs[0], &runs[1]);
        assert!(
            matches!(&legacy[3].1, Err(m) if m.contains("already exists")),
            "a key again is refused: {:?}",
            legacy[3]
        );
        assert!(
            matches!(&legacy[4].1, Ok(Value::Array(list)) if list.len() == 3),
            "{:?}",
            legacy[4]
        );
        assert_eq!(legacy[5].1, Ok(json!(1)), "only the unread one is marked");
        assert_eq!(legacy[6].1, Ok(json!(1)));
        for (l, c) in legacy.iter().zip(compact) {
            assert_eq!(l, c, "the phone hears the same on both formats");
        }
        assert_eq!(legacy.len(), compact.len());
    }

    /// The read-sync preference lives in settings.db, so a Compact board file
    /// changes nothing about it: the phone reads, sets and reads it back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_read_sync_preference_round_trips_on_both_formats() {
        for format in hylla_test_support::board_format::BOARD_FORMATS {
            let _fresh = testing::fresh();
            let root = tempfile::tempdir().expect("tempdir");
            let app = tauri::test::mock_app();
            let (state, _storage) = hylla::test_state_in(root.path(), format).await;
            app.manage(state);
            let handle = app.handle().clone();
            let st = || handle.state::<HyllaState>();
            let server = testing::serve(
                &declaration("hylla_notice_read_sync_get,hylla_notice_read_sync_set"),
                &handle,
            )
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
            let mut p = Phone {
                ws: phone(&server).await,
                next_id: 0,
            };
            let first = p.call("hylla_notice_read_sync_get", json!({})).await;
            assert_eq!(
                first,
                seen(crate::notices::hylla_notice_read_sync_get(st()).await),
                "{format:?}"
            );
            for sync in [true, false] {
                let set = p
                    .call(
                        "hylla_notice_read_sync_set",
                        json!({"preference": {"sync": sync}}),
                    )
                    .await;
                assert!(set.is_ok(), "{format:?}: {set:?}");
                assert_eq!(
                    p.call("hylla_notice_read_sync_get", json!({})).await,
                    Ok(json!({"preference": {"sync": sync}})),
                    "{format:?}"
                );
            }
        }
    }
}

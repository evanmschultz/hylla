//! Filesystem commands over RPC. Arguments are read the way Tauri's IPC reads
//! them, so the phone's `invoke` resolves and rejects exactly as the desktop's.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::de::{DeserializeOwned, Deserializer, Error as _, Visitor};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime};

use super::{Args, Ending, Outbound, Reply, Table};
use crate::modules::fs::watch::{self, FsWatchState};
use crate::modules::fs::{file, grep, mutate, search, tree};
use crate::modules::workspace::WorkspaceRegistry;

/// Process-wide, so two servers in one process never mint the same label.
static NEXT_WATCH_LABEL: AtomicU64 = AtomicU64::new(0);

type LiveLabels = Vec<(Arc<Ending>, String)>;

/// One watch authority label per connection: a phone can then neither release
/// nor reuse a desktop window's leases or another phone's, and everything it
/// held goes when its connection does.
#[derive(Clone, Default)]
struct RemoteWatchers {
    /// Keyed by the connection's `Ending`, held until that connection's
    /// release has run, so the key cannot be reused by a later connection.
    live: Arc<Mutex<LiveLabels>>,
}

impl RemoteWatchers {
    fn label_for<R: Runtime>(&self, out: &Outbound, app: &AppHandle<R>) -> String {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, label)) = live
            .iter()
            .find(|(ending, _)| Arc::ptr_eq(ending, &out.ending))
        {
            return label.clone();
        }
        let label = format!(
            "remote-rpc-{}",
            NEXT_WATCH_LABEL.fetch_add(1, Ordering::Relaxed)
        );
        live.push((out.ending.clone(), label.clone()));
        let (watchers, out, app, dropped) = (self.clone(), out.clone(), app.clone(), label.clone());
        // The serve loop drops its receiver on every exit path, so this fires
        // exactly once per connection however it ended.
        tauri::async_runtime::spawn(async move {
            out.frames.closed().await;
            let released = blocking(move || {
                release_watches(&app, &dropped);
                Ok(())
            })
            .await;
            if let Err(e) = released {
                log::warn!("remote rpc: watch release did not run: {e}");
            }
            watchers
                .live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(ending, _)| !Arc::ptr_eq(ending, &out.ending));
        });
        label
    }
}

fn release_watches<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(state) = app.try_state::<FsWatchState>() else {
        return;
    };
    if let Err(e) = watch::release_authority(state.inner(), label) {
        log::warn!("remote rpc: {e}");
    }
}

/// A call still running when its connection closed would otherwise acquire
/// after the connection's release ran and hold that lease forever.
fn release_if_closed<R: Runtime>(out: &Outbound, app: &AppHandle<R>, label: &str) {
    if out.frames.is_closed() {
        release_watches(app, label);
    }
}

fn watch_state<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    cmd: &str,
) -> Result<tauri::State<'a, FsWatchState>, String> {
    app.try_state::<FsWatchState>()
        .ok_or_else(|| format!("{cmd}: FsWatchState is not managed"))
}

/// One named argument, looked up as Tauri's `CommandItem` does: an absent key
/// is `None` for an `Option` and a refusal for anything else.
struct Item<'a> {
    cmd: &'static str,
    key: &'static str,
    args: &'a Args,
}

impl<'a> Item<'a> {
    fn present(&self) -> Result<Option<&'a Value>, serde_json::Error> {
        match self.args {
            Args::Raw { .. } => Err(serde_json::Error::custom(format!(
                "command {} expected a value for key {} but the IPC call used a bytes payload",
                self.cmd, self.key
            ))),
            Args::Json(map) => Ok(map.get(self.key)),
        }
    }

    fn required(&self) -> Result<&'a Value, serde_json::Error> {
        self.present()?.ok_or_else(|| {
            serde_json::Error::custom(format!(
                "command {} missing required key {}",
                self.cmd, self.key
            ))
        })
    }
}

macro_rules! pass {
    ($($fn:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $fn<V: Visitor<'a>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, Self::Error> {
            self.required()?.$fn($($arg,)* visitor)
        }
    )*};
}

impl<'a> Deserializer<'a> for Item<'a> {
    type Error = serde_json::Error;

    pass!(
        deserialize_any(),
        deserialize_bool(),
        deserialize_i8(),
        deserialize_i16(),
        deserialize_i32(),
        deserialize_i64(),
        deserialize_u8(),
        deserialize_u16(),
        deserialize_u32(),
        deserialize_u64(),
        deserialize_f32(),
        deserialize_f64(),
        deserialize_char(),
        deserialize_str(),
        deserialize_string(),
        deserialize_bytes(),
        deserialize_byte_buf(),
        deserialize_unit(),
        deserialize_unit_struct(name: &'static str),
        deserialize_newtype_struct(name: &'static str),
        deserialize_seq(),
        deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize),
        deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
        deserialize_enum(name: &'static str, variants: &'static [&'static str]),
        deserialize_identifier(),
        deserialize_ignored_any(),
    );

    fn deserialize_option<V: Visitor<'a>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.present()? {
            Some(value) => value.deserialize_option(visitor),
            None => visitor.visit_none(),
        }
    }
}

/// `key` is the camelCase name the frontend sends, as Tauri renames it.
fn arg<T: DeserializeOwned>(
    cmd: &'static str,
    args: &Args,
    key: &'static str,
) -> Result<T, String> {
    T::deserialize(Item { cmd, key, args })
        .map_err(|e| format!("invalid args `{key}` for command `{cmd}`: {e}"))
}

fn reply<T: Serialize>(outcome: Result<T, String>) -> Result<Reply, String> {
    serde_json::to_value(outcome?)
        .map(Reply::Json)
        .map_err(|e| e.to_string())
}

/// Tauri runs a sync command off the async workers; blocking the socket's
/// worker instead would stall every other connection it serves.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    table.add("list_subdirs", |args, _| async move {
        const CMD: &str = "list_subdirs";
        let path = arg(CMD, &args, "path")?;
        let show_hidden = arg(CMD, &args, "showHidden")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || tree::list_subdirs(path, show_hidden, workspace)).await)
    });
    table.add("fs_read_dir", |args, _| async move {
        const CMD: &str = "fs_read_dir";
        let path = arg(CMD, &args, "path")?;
        let show_hidden = arg(CMD, &args, "showHidden")?;
        let git_decorations = arg(CMD, &args, "gitDecorations")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(
            blocking(move || tree::fs_read_dir(path, show_hidden, git_decorations, workspace))
                .await,
        )
    });
    table.add("fs_read_file", |args, _| async move {
        const CMD: &str = "fs_read_file";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        let force = arg(CMD, &args, "force")?;
        reply(file::fs_read_file(path, workspace, force).await)
    });
    let written = app.clone();
    table.add("fs_write_file", move |args, _| {
        let app = written.clone();
        async move {
            const CMD: &str = "fs_write_file";
            let path = arg(CMD, &args, "path")?;
            let content = arg(CMD, &args, "content")?;
            let workspace = arg(CMD, &args, "workspace")?;
            let source = arg(CMD, &args, "source")?;
            let require_existing = arg(CMD, &args, "requireExisting")?;
            let expected_version = arg(CMD, &args, "expectedVersion")?;
            reply(file::write_file_announced(
                &app,
                path,
                content,
                workspace,
                source,
                require_existing,
                expected_version,
            ))
        }
    });
    table.add("fs_stat", |args, _| async move {
        const CMD: &str = "fs_stat";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(file::fs_stat(path, workspace).await)
    });
    table.add("fs_canonicalize", |args, _| async move {
        const CMD: &str = "fs_canonicalize";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(file::fs_canonicalize(path, workspace).await)
    });
    table.add("fs_create_file", |args, _| async move {
        const CMD: &str = "fs_create_file";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || mutate::fs_create_file(path, workspace)).await)
    });
    table.add("fs_create_dir", |args, _| async move {
        const CMD: &str = "fs_create_dir";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || mutate::fs_create_dir(path, workspace)).await)
    });
    table.add("fs_rename", |args, _| async move {
        const CMD: &str = "fs_rename";
        let from = arg(CMD, &args, "from")?;
        let to = arg(CMD, &args, "to")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || mutate::fs_rename(from, to, workspace)).await)
    });
    table.add("fs_delete", |args, _| async move {
        const CMD: &str = "fs_delete";
        let path = arg(CMD, &args, "path")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || mutate::fs_delete(path, workspace)).await)
    });
    table.add("fs_copy", |args, _| async move {
        const CMD: &str = "fs_copy";
        let sources = arg(CMD, &args, "sources")?;
        let dest_dir = arg(CMD, &args, "destDir")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || mutate::fs_copy(sources, dest_dir, workspace)).await)
    });
    table.add("fs_search", |args, _| async move {
        const CMD: &str = "fs_search";
        let root = arg(CMD, &args, "root")?;
        let query = arg(CMD, &args, "query")?;
        let limit = arg(CMD, &args, "limit")?;
        let offset = arg(CMD, &args, "offset")?;
        let workspace = arg(CMD, &args, "workspace")?;
        let show_hidden = arg(CMD, &args, "showHidden")?;
        reply(
            blocking(move || search::fs_search(root, query, limit, offset, workspace, show_hidden))
                .await,
        )
    });
    table.add("fs_list_files", |args, _| async move {
        const CMD: &str = "fs_list_files";
        let root = arg(CMD, &args, "root")?;
        let limit = arg(CMD, &args, "limit")?;
        let max_depth = arg(CMD, &args, "maxDepth")?;
        let workspace = arg(CMD, &args, "workspace")?;
        let show_hidden = arg(CMD, &args, "showHidden")?;
        reply(
            blocking(move || search::fs_list_files(root, limit, max_depth, workspace, show_hidden))
                .await,
        )
    });
    table.add("fs_grep", |args, _| async move {
        const CMD: &str = "fs_grep";
        let pattern = arg(CMD, &args, "pattern")?;
        let root = arg(CMD, &args, "root")?;
        let glob = arg(CMD, &args, "glob")?;
        let case_insensitive = arg(CMD, &args, "caseInsensitive")?;
        let max_results = arg(CMD, &args, "maxResults")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(
            blocking(move || {
                grep::fs_grep(
                    pattern,
                    root,
                    glob,
                    case_insensitive,
                    max_results,
                    workspace,
                )
            })
            .await,
        )
    });
    let searching = app.clone();
    table.add("fs_grep_interactive", move |args, _| {
        let app = searching.clone();
        async move {
            const CMD: &str = "fs_grep_interactive";
            let pattern = arg(CMD, &args, "pattern")?;
            let root = arg(CMD, &args, "root")?;
            let max_results = arg(CMD, &args, "maxResults")?;
            let workspace = arg(CMD, &args, "workspace")?;
            reply(
                blocking(move || {
                    // One supersession counter for desktop and phone queries alike.
                    let state = app
                        .try_state::<grep::ContentSearchState>()
                        .ok_or("fs_grep_interactive: ContentSearchState is not managed")?;
                    grep::fs_grep_interactive(state, pattern, root, max_results, workspace)
                })
                .await,
            )
        }
    });
    table.add("fs_glob", |args, _| async move {
        const CMD: &str = "fs_glob";
        let pattern = arg(CMD, &args, "pattern")?;
        let root = arg(CMD, &args, "root")?;
        let max_results = arg(CMD, &args, "maxResults")?;
        let workspace = arg(CMD, &args, "workspace")?;
        reply(blocking(move || grep::fs_glob(pattern, root, max_results, workspace)).await)
    });
    let watchers = RemoteWatchers::default();
    let (adding, added) = (app.clone(), watchers.clone());
    table.add("fs_watch_add", move |args, out| {
        let (app, watchers) = (adding.clone(), added.clone());
        async move {
            const CMD: &str = "fs_watch_add";
            let paths = arg(CMD, &args, "paths")?;
            let owner = arg(CMD, &args, "owner")?;
            let lease_requests = arg(CMD, &args, "leaseRequests")?;
            let workspace = arg(CMD, &args, "workspace")?;
            let label = watchers.label_for(&out, &app);
            reply(
                blocking(move || {
                    let state = watch_state(&app, CMD)?;
                    let registry = app
                        .try_state::<WorkspaceRegistry>()
                        .ok_or("fs_watch_add: WorkspaceRegistry is not managed")?;
                    let outcome = watch::watch_add(
                        &label,
                        paths,
                        owner,
                        lease_requests,
                        workspace,
                        &app,
                        state.inner(),
                        registry.inner(),
                    );
                    release_if_closed(&out, &app, &label);
                    outcome
                })
                .await,
            )
        }
    });
    let removing = app.clone();
    table.add("fs_watch_remove", move |args, out| {
        let (app, watchers) = (removing.clone(), watchers.clone());
        async move {
            const CMD: &str = "fs_watch_remove";
            let paths = arg(CMD, &args, "paths")?;
            let owner = arg(CMD, &args, "owner")?;
            let lease_releases = arg(CMD, &args, "leaseReleases")?;
            let close_owner = arg(CMD, &args, "closeOwner")?;
            let workspace = arg(CMD, &args, "workspace")?;
            let label = watchers.label_for(&out, &app);
            reply(
                blocking(move || {
                    let state = watch_state(&app, CMD)?;
                    watch::watch_remove(
                        &label,
                        paths,
                        owner,
                        lease_releases,
                        close_owner,
                        workspace,
                        &app,
                        state.inner(),
                    )
                })
                .await,
            )
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use hylla_config::{Cascade, Layer};
    use serde::Serialize;
    use serde_json::{json, Map, Value};
    use tauri::Manager;

    use super::super::frames::{DesktopFrame, PhoneFrame};
    use super::super::{Allowlist, Table};
    use crate::modules::fs::watch::FsWatchState;
    use crate::modules::fs::{file, grep, mutate, search, tree, watch};
    use crate::modules::remote::testing::{self, Served};
    use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

    type Ws = testing::Phone;
    /// A labelled pair of answers: over RPC, then the direct call.
    type Case = (&'static str, Result<Value, String>, Result<Value, String>);

    const ORIGIN: &str = "tauri://localhost";

    const GROUP: [&str; 18] = [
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
        "fs_search",
        "fs_list_files",
        "fs_grep",
        "fs_grep_interactive",
        "fs_glob",
        "fs_watch_add",
        "fs_watch_remove",
    ];

    fn declaration() -> Cascade {
        let mut cascade = Cascade::new();
        let commands = GROUP.join(",");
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
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", commands.as_str()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    async fn phone(server: &Served) -> Ws {
        Ws::pair(server, super::super::PATH).await
    }

    /// The phone's view of one call: the value it resolves with, or the
    /// message it rejects with.
    async fn send(ws: &mut Ws, frame: PhoneFrame) -> Result<Value, String> {
        let id = match &frame {
            PhoneFrame::Call { id, .. } | PhoneFrame::CallRaw { id, .. } => *id,
        };
        ws.send(&frame.encode().expect("the CALL encodes")).await;
        let answer = tokio::time::timeout(Duration::from_secs(15), ws.recv()).await;
        let Ok(Ok(bytes)) = answer else {
            panic!("call {id}: no answer frame: {answer:?}");
        };
        match DesktopFrame::decode(&bytes).expect("a desktop frame") {
            DesktopFrame::OkJson { id: got, value } if got == id => Ok(value),
            DesktopFrame::Error { id: got, message } if got == id => Err(message),
            other => panic!("call {id}: unexpected answer {other:?}"),
        }
    }

    struct Phone {
        ws: Ws,
        next_id: u32,
    }

    impl Phone {
        async fn call(&mut self, cmd: &str, args: Value) -> Result<Value, String> {
            self.next_id += 1;
            let Value::Object(args) = args else {
                panic!("{cmd}: args must be an object");
            };
            send(
                &mut self.ws,
                PhoneFrame::Call {
                    id: self.next_id,
                    cmd: cmd.to_owned(),
                    args,
                },
            )
            .await
        }

        async fn call_raw(&mut self, cmd: &str) -> Result<Value, String> {
            self.next_id += 1;
            send(
                &mut self.ws,
                PhoneFrame::CallRaw {
                    id: self.next_id,
                    cmd: cmd.to_owned(),
                    headers: Vec::new(),
                    body: b"{}".to_vec(),
                },
            )
            .await
        }
    }

    fn direct<T: Serialize>(outcome: Result<T, String>) -> Result<Value, String> {
        outcome.map(|v| serde_json::to_value(v).expect("the direct answer serializes"))
    }

    /// The search walks are parallel, so `hits` arrive in no fixed order on
    /// either path; their membership is what must match.
    fn unordered(mut outcome: Result<Value, String>) -> Result<Value, String> {
        if let Ok(Value::Object(map)) = &mut outcome {
            if let Some(Value::Array(hits)) = map.get_mut("hits") {
                hits.sort_by_key(Value::to_string);
            }
        }
        outcome
    }

    fn local() -> Option<WorkspaceEnv> {
        Some(WorkspaceEnv::Local)
    }

    fn seed(root: &Path) {
        std::fs::create_dir_all(root.join("src/nested")).expect("seed dirs");
        std::fs::create_dir_all(root.join(".hidden")).expect("seed hidden dir");
        // A `.git` marker makes `gitDecorations` observable: blob.bin dims.
        std::fs::create_dir_all(root.join(".git")).expect("seed repo marker");
        std::fs::write(root.join(".gitignore"), "blob.bin\n").expect("seed");
        std::fs::write(root.join("README.md"), "# demo\nneedle in prose\n").expect("seed");
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() {\n    println!(\"Needle\");\n}\n",
        )
        .expect("seed");
        std::fs::write(root.join("src/nested/lib.rs"), "pub fn needle() {}\n").expect("seed");
        std::fs::write(root.join("blob.bin"), [0u8, 159, 146, 150, 0, 1]).expect("seed");
    }

    /// Relative path and content of every entry, so two roots compare by effect.
    fn snapshot(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
            for entry in std::fs::read_dir(dir).expect("readable") {
                let path = entry.expect("an entry").path();
                let rel = path
                    .strip_prefix(root)
                    .expect("under root")
                    .to_string_lossy()
                    .into_owned();
                if path.is_dir() {
                    out.push((rel, None));
                    walk(root, &path, out);
                } else {
                    out.push((rel, Some(std::fs::read(&path).expect("readable"))));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    /// Twin roots differ by path and a write's mtime; everything else must match.
    fn scrub(outcome: Result<Value, String>, root: &Path) -> Result<Value, String> {
        fn strip(value: Value) -> Value {
            match value {
                Value::Object(map) => Value::Object(
                    map.into_iter()
                        .filter(|(k, _)| k != "mtime")
                        .map(|(k, v)| (k, strip(v)))
                        .collect(),
                ),
                Value::Array(items) => Value::Array(items.into_iter().map(strip).collect()),
                other => other,
            }
        }
        let root = root.to_string_lossy();
        match outcome {
            Ok(value) => {
                let text = serde_json::to_string(&strip(value))
                    .expect("serializes")
                    .replace(root.as_ref(), "<ROOT>");
                Ok(serde_json::from_str(&text).expect("reparses"))
            }
            Err(message) => Err(message.replace(root.as_ref(), "<ROOT>")),
        }
    }

    fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = std::fs::canonicalize(dir.path()).expect("canonical");
        (dir, root)
    }

    fn s(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fs_over_rpc_equals_the_direct_call() {
        let _fresh = testing::fresh();
        crate::modules::fs::protected::install(Default::default());
        let app = tauri::test::mock_app();
        app.manage(grep::ContentSearchState::default());
        let handle = app.handle().clone();
        let server = testing::serve(&declaration(), &handle)
            .await
            .expect("the declaration starts")
            .expect("a declared bind yields a server");
        let mut phone = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let ws = json!({ "kind": "local" });

        let (_a, remote) = canonical_tempdir();
        let (_b, desk) = canonical_tempdir();
        let (_c, outside) = canonical_tempdir();
        seed(&remote);
        seed(&desk);
        std::fs::write(outside.join("dropped.txt"), "from the finder\n").expect("seed");
        let r = s(&remote);

        // Reads: one root, both paths, byte-equal answers.
        let mut reads: Vec<Case> = Vec::new();
        let state = || handle.state::<grep::ContentSearchState>();
        reads.push((
            "list_subdirs",
            phone
                .call(
                    "list_subdirs",
                    json!({ "path": r, "showHidden": true, "workspace": ws }),
                )
                .await,
            direct(tree::list_subdirs(r.clone(), true, local())),
        ));
        reads.push((
            "fs_read_dir",
            phone
                .call(
                    "fs_read_dir",
                    json!({ "path": r, "showHidden": false, "gitDecorations": true, "workspace": ws }),
                )
                .await,
            direct(tree::fs_read_dir(r.clone(), false, Some(true), local())),
        ));
        reads.push((
            "fs_read_file text",
            phone
                .call(
                    "fs_read_file",
                    json!({ "path": format!("{r}/src/main.rs"), "workspace": ws }),
                )
                .await,
            direct(file::fs_read_file(format!("{r}/src/main.rs"), local(), None).await),
        ));
        reads.push((
            "fs_read_file binary forced",
            phone
                .call(
                    "fs_read_file",
                    json!({ "path": format!("{r}/blob.bin"), "workspace": ws, "force": true }),
                )
                .await,
            direct(file::fs_read_file(format!("{r}/blob.bin"), local(), Some(true)).await),
        ));
        reads.push((
            "fs_read_file missing",
            phone
                .call(
                    "fs_read_file",
                    json!({ "path": format!("{r}/absent.txt"), "workspace": ws }),
                )
                .await,
            direct(file::fs_read_file(format!("{r}/absent.txt"), local(), None).await),
        ));
        reads.push((
            "fs_stat",
            phone
                .call(
                    "fs_stat",
                    json!({ "path": format!("{r}/src"), "workspace": ws }),
                )
                .await,
            direct(file::fs_stat(format!("{r}/src"), local()).await),
        ));
        reads.push((
            "fs_canonicalize",
            phone
                .call(
                    "fs_canonicalize",
                    json!({ "path": format!("{r}/src/../README.md"), "workspace": ws }),
                )
                .await,
            direct(file::fs_canonicalize(format!("{r}/src/../README.md"), local()).await),
        ));
        reads.push((
            "fs_search",
            phone
                .call(
                    "fs_search",
                    json!({ "root": r, "query": "lib", "limit": 200, "offset": 0, "showHidden": false, "workspace": ws }),
                )
                .await,
            direct(search::fs_search(r.clone(), "lib".into(), Some(200), Some(0), local(), Some(false))),
        ));
        reads.push((
            "fs_list_files",
            phone
                .call("fs_list_files", json!({ "root": r, "workspace": ws }))
                .await,
            direct(search::fs_list_files(r.clone(), None, None, local(), None)),
        ));
        reads.push((
            "fs_grep",
            phone
                .call(
                    "fs_grep",
                    json!({
                        "pattern": "needle", "root": r, "glob": ["*.rs"],
                        "caseInsensitive": true, "maxResults": 50, "workspace": ws
                    }),
                )
                .await,
            direct(grep::fs_grep(
                "needle".into(),
                r.clone(),
                Some(vec!["*.rs".into()]),
                Some(true),
                Some(50),
                local(),
            )),
        ));
        reads.push((
            "fs_grep_interactive",
            phone
                .call(
                    "fs_grep_interactive",
                    json!({ "pattern": "needle", "root": r, "maxResults": 200, "workspace": ws }),
                )
                .await,
            direct(grep::fs_grep_interactive(
                state(),
                "needle".into(),
                r.clone(),
                Some(200),
                local(),
            )),
        ));
        reads.push((
            "fs_glob",
            phone
                .call(
                    "fs_glob",
                    json!({ "pattern": "**/*.rs", "root": r, "maxResults": 10, "workspace": ws }),
                )
                .await,
            direct(grep::fs_glob(
                "**/*.rs".into(),
                r.clone(),
                Some(10),
                local(),
            )),
        ));
        reads.push((
            "fs_grep empty pattern",
            phone
                .call(
                    "fs_grep",
                    json!({ "pattern": "", "root": r, "workspace": ws }),
                )
                .await,
            direct(grep::fs_grep(
                String::new(),
                r.clone(),
                None,
                None,
                None,
                local(),
            )),
        ));
        // Tauri's own wording when the IPC layer cannot supply an argument.
        reads.push((
            "missing required key",
            phone.call("fs_read_dir", json!({ "path": r })).await,
            Err("invalid args `showHidden` for command `fs_read_dir`: command fs_read_dir missing required key showHidden".into()),
        ));
        reads.push((
            "bytes payload",
            phone.call_raw("fs_stat").await,
            Err("invalid args `path` for command `fs_stat`: command fs_stat expected a value for key path but the IPC call used a bytes payload".into()),
        ));

        // Writes: twin roots, one mutated over RPC and one directly, compared
        // by answer and by the tree each leaves behind.
        let mut writes: Vec<Case> = Vec::new();
        for (label, cmd, args) in [
            (
                "fs_create_file",
                "fs_create_file",
                json!({ "path": "{ROOT}/new.txt" }),
            ),
            (
                "fs_create_file exists",
                "fs_create_file",
                json!({ "path": "{ROOT}/new.txt" }),
            ),
            (
                "fs_create_dir",
                "fs_create_dir",
                json!({ "path": "{ROOT}/made/deep" }),
            ),
            (
                "fs_rename",
                "fs_rename",
                json!({ "from": "{ROOT}/src/nested/lib.rs", "to": "{ROOT}/made/lib.rs" }),
            ),
            (
                "fs_delete",
                "fs_delete",
                json!({ "path": "{ROOT}/src/nested" }),
            ),
            (
                "fs_copy",
                "fs_copy",
                json!({ "sources": [s(&outside.join("dropped.txt"))], "destDir": "{ROOT}/made" }),
            ),
            (
                "fs_write_file",
                "fs_write_file",
                json!({ "path": "{ROOT}/new.txt", "content": "saved ✓\n", "source": "editor", "requireExisting": true }),
            ),
        ] {
            let at = |root: &Path| -> Value {
                let text = serde_json::to_string(&args)
                    .expect("serializes")
                    .replace("{ROOT}", &s(root));
                let mut value: Map<String, Value> = serde_json::from_str(&text).expect("reparses");
                value.insert("workspace".into(), json!({ "kind": "local" }));
                Value::Object(value)
            };
            let over_rpc = phone.call(cmd, at(&remote)).await;
            let d = at(&desk);
            let arg = |k: &str| d.get(k).and_then(Value::as_str).map(str::to_owned);
            let on_desk = match cmd {
                "fs_create_file" => direct(mutate::fs_create_file(arg("path").unwrap(), local())),
                "fs_create_dir" => direct(mutate::fs_create_dir(arg("path").unwrap(), local())),
                "fs_rename" => direct(mutate::fs_rename(
                    arg("from").unwrap(),
                    arg("to").unwrap(),
                    local(),
                )),
                "fs_delete" => direct(mutate::fs_delete(arg("path").unwrap(), local())),
                "fs_copy" => direct(mutate::fs_copy(
                    vec![s(&outside.join("dropped.txt"))],
                    arg("destDir").unwrap(),
                    local(),
                )),
                "fs_write_file" => direct(file::write_file_announced(
                    &handle,
                    arg("path").unwrap(),
                    "saved ✓\n".into(),
                    local(),
                    Some("editor".into()),
                    Some(true),
                    None,
                )),
                other => unreachable!("{other}"),
            };
            writes.push((label, scrub(over_rpc, &remote), scrub(on_desk, &desk)));
        }

        let reads: Vec<_> = reads
            .into_iter()
            .map(|(label, rpc, desktop)| (label, unordered(rpc), unordered(desktop)))
            .collect();
        let mismatched: Vec<String> = reads
            .iter()
            .chain(writes.iter())
            .filter(|(_, rpc, desktop)| rpc != desktop)
            .map(|(label, rpc, desktop)| {
                format!("{label}:\n  rpc     {rpc:?}\n  direct  {desktop:?}")
            })
            .collect();
        let saved = writes.iter().any(|(label, rpc, _)| {
            *label == "fs_write_file" && matches!(rpc, Ok(v) if v["status"] == "saved")
        });
        let failed_everywhere = reads
            .iter()
            .filter(|(label, _, _)| {
                !label.contains("missing") && !label.contains("empty") && !label.contains("bytes")
            })
            .filter(|(_, rpc, _)| rpc.is_err())
            .map(|(label, _, _)| *label)
            .collect::<Vec<_>>();
        assert_eq!(
            (
                mismatched,
                saved,
                failed_everywhere,
                snapshot(&remote) == snapshot(&desk)
            ),
            (Vec::<String>::new(), true, Vec::<&str>::new(), true),
            "rpc tree {:?}\ndesk tree {:?}",
            snapshot(&remote),
            snapshot(&desk),
        );
    }

    fn lease(request: &str, lease: &str, path: &str) -> Value {
        json!({ "requestId": request, "leaseId": lease, "path": path })
    }

    fn statuses(answer: &Result<Value, String>) -> Vec<String> {
        answer
            .as_ref()
            .ok()
            .and_then(|v| v["outcomes"].as_array())
            .map(|outcomes| {
                outcomes
                    .iter()
                    .map(|o| o["status"].as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_else(|| vec![format!("{answer:?}")])
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn each_connection_holds_its_own_watch_leases_and_a_dropped_one_releases_them() {
        let _fresh = testing::fresh();
        const DESK_LEASE: &str = "10000000-0000-4000-8000-00000000000d";
        const LEASE_ONE: &str = "10000000-0000-4000-8000-000000000001";
        const LEASE_TWO: &str = "10000000-0000-4000-8000-000000000002";
        let app = tauri::test::mock_app();
        app.manage(FsWatchState::default());
        let registry = WorkspaceRegistry::default();
        let (_dir, root) = canonical_tempdir();
        registry.authorize(&root).expect("the temp dir authorizes");
        app.manage(registry);
        let handle = app.handle().clone();
        let server = testing::serve(&declaration(), &handle)
            .await
            .expect("the declaration starts")
            .expect("a declared bind yields a server");
        let mut one = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let mut two = Phone {
            ws: phone(&server).await,
            next_id: 0,
        };
        let r = s(&root);
        let owner = "explorer:one";

        let desk = watch::watch_add(
            "main",
            None,
            Some(owner.into()),
            serde_json::from_value(json!([lease(
                "00000000-0000-4000-8000-00000000000d",
                DESK_LEASE,
                &r
            )]))
            .expect("a lease request"),
            local(),
            &handle,
            handle.state::<FsWatchState>().inner(),
            handle.state::<WorkspaceRegistry>().inner(),
        );
        let acquire = |request: &str, lease_id: &str| json!({ "owner": owner, "leaseRequests": [lease(request, lease_id, &r)], "workspace": { "kind": "local" } });
        let release = |lease_id: &str| json!({ "owner": owner, "leaseReleases": [{ "leaseId": lease_id }], "workspace": { "kind": "local" } });
        let first = one
            .call(
                "fs_watch_add",
                acquire("00000000-0000-4000-8000-000000000001", LEASE_ONE),
            )
            .await;
        // The same request id on another connection is another authority's.
        let second = two
            .call(
                "fs_watch_add",
                acquire("00000000-0000-4000-8000-000000000001", LEASE_TWO),
            )
            .await;
        let foreign_phone = two.call("fs_watch_remove", release(LEASE_ONE)).await;
        let foreign_desk = two.call("fs_watch_remove", release(DESK_LEASE)).await;
        let holders = watch::held(&handle.state::<FsWatchState>());

        one.ws.close().await;
        let mut after = Vec::new();
        for _ in 0..500 {
            after = watch::held(&handle.state::<FsWatchState>());
            if after.len() < holders.len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let labels: Vec<&str> = holders.iter().map(|(label, _)| label.as_str()).collect();
        let remote_labels_distinct = labels.len() == 3
            && labels
                .iter()
                .filter(|l| l.starts_with("remote-rpc-"))
                .collect::<HashSet<_>>()
                .len()
                == 2;
        let after_leases: Vec<&str> = after.iter().map(|(_, lease)| lease.as_str()).collect();
        assert_eq!(
            (
                statuses(&direct(desk)),
                statuses(&first),
                statuses(&second),
                statuses(&foreign_phone),
                statuses(&foreign_desk),
                remote_labels_distinct,
                after_leases,
            ),
            (
                vec!["accepted".to_owned()],
                vec!["accepted".to_owned()],
                vec!["accepted".to_owned()],
                vec!["terminal".to_owned()],
                vec!["terminal".to_owned()],
                true,
                // Sorted by holder: "main" before "remote-rpc-*".
                vec![DESK_LEASE, LEASE_TWO],
            ),
            "holders before the drop {holders:?}"
        );
    }

    /// Per group, so each lane's guard names only its own missing arms.
    #[test]
    fn every_command_in_the_example_allowlist_has_a_dispatch_arm() {
        let allow = Allowlist::declared(&crate::phone_link::full_app_declaration())
            .expect("the full-app list is valid");
        let mut table = Table::default();
        super::register(&mut table, &crate::modules::remote::mock_app_handle());

        let mut missing: Vec<&str> = allow
            .exact
            .iter()
            .map(String::as_str)
            .filter(|cmd| *cmd == "list_subdirs" || cmd.starts_with("fs_"))
            .filter(|cmd| !table.arms.contains_key(cmd))
            .collect();
        missing.sort_unstable();
        let unlisted: Vec<&str> = GROUP
            .iter()
            .copied()
            .filter(|cmd| !allow.exact.contains(*cmd))
            .collect();
        assert_eq!(
            (missing, unlisted),
            (Vec::<&str>::new(), Vec::<&str>::new()),
            "(example commands in the files group without an arm, group commands absent from the example)"
        );
    }
}

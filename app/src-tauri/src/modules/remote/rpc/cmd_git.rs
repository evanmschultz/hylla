//! Git commands over RPC.

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};
use tauri::{AppHandle, Runtime};

use super::{Args, Reply, Table};
use crate::modules::git::commands as desktop;

/// Stands in for a key the phone left out: `Option` arguments read it as
/// `None` and every other type refuses it, as Tauri's `CommandItem` does.
struct Absent {
    cmd: &'static str,
    key: &'static str,
}

impl<'de> Deserializer<'de> for Absent {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom(format!(
            "command {} missing required key {}",
            self.cmd, self.key
        )))
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_none()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct newtype_struct seq tuple tuple_struct
        map struct enum identifier ignored_any
    }
}

/// One argument, keyed and refused exactly as the webview's `invoke` would be.
fn arg<T: DeserializeOwned>(
    cmd: &'static str,
    args: &Args,
    key: &'static str,
) -> Result<T, String> {
    let parsed = match args {
        Args::Json(map) => match map.get(key) {
            Some(value) => T::deserialize(value),
            None => T::deserialize(Absent { cmd, key }),
        },
        Args::Raw { .. } => Err(de::Error::custom(format!(
            "command {cmd} expected a value for key {key} but the IPC call used a bytes payload"
        ))),
    };
    parsed.map_err(|e| format!("invalid args `{key}` for command `{cmd}`: {e}"))
}

fn reply<T: serde::Serialize>(answer: Result<T, String>) -> Result<Reply, String> {
    serde_json::to_value(answer?)
        .map(Reply::Json)
        .map_err(|e| e.to_string())
}

/// Keys are the camelCase names Tauri derives from each parameter; the value
/// types come from the command's own signature.
macro_rules! remote {
    ($table:ident, $app:ident, $cmd:ident($($key:literal),*)) => {{
        let app = $app.clone();
        $table.add(stringify!($cmd), move |args, _| {
            let app = app.clone();
            async move {
                const CMD: &str = stringify!($cmd);
                reply(desktop::$cmd($(arg(CMD, &args, $key)?,)* app).await)
            }
        });
    }};
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    remote!(table, app, git_resolve_repo("cwd", "workspace"));
    remote!(table, app, git_panel_snapshot("cwd", "workspace"));
    remote!(table, app, git_status("repoRoot", "workspace"));
    remote!(
        table,
        app,
        git_diff("repoRoot", "path", "staged", "workspace")
    );
    remote!(
        table,
        app,
        git_diff_content("repoRoot", "path", "staged", "originalPath", "workspace")
    );
    remote!(table, app, git_stage("repoRoot", "paths", "workspace"));
    remote!(table, app, git_unstage("repoRoot", "paths", "workspace"));
    remote!(table, app, git_discard("repoRoot", "entries", "workspace"));
    remote!(table, app, git_commit("repoRoot", "message", "workspace"));
    remote!(table, app, git_fetch("repoRoot", "workspace"));
    remote!(table, app, git_pull_ff_only("repoRoot", "workspace"));
    remote!(table, app, git_push("repoRoot", "workspace"));
    remote!(
        table,
        app,
        git_log("repoRoot", "limit", "beforeSha", "workspace")
    );
    remote!(table, app, git_show_commit("repoRoot", "sha", "workspace"));
    remote!(table, app, git_commit_files("repoRoot", "sha", "workspace"));
    remote!(
        table,
        app,
        git_commit_file_diff("repoRoot", "sha", "path", "originalPath", "workspace")
    );
    remote!(table, app, git_remote_url("repoRoot", "name", "workspace"));
    remote!(table, app, git_list_branches("repoRoot", "workspace"));
    remote!(
        table,
        app,
        git_checkout_branch("repoRoot", "branch", "workspace")
    );
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;

    use hylla_config::{Cascade, Layer};
    use serde_json::{json, Value};
    use tauri::test::MockRuntime;
    use tauri::{AppHandle, Manager};

    use super::super::frames::{DesktopFrame, PhoneFrame};
    use super::super::{Allowlist, Table};
    use crate::modules::fs::to_canon;
    use crate::modules::git::commands as desktop;
    use crate::modules::git::types::DiscardEntry;
    use crate::modules::remote::mock_app_handle;
    use crate::modules::remote::testing::{self, Served};
    use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

    type Ws = testing::Phone;
    type Answer = Result<Value, String>;

    const ORIGIN: &str = "tauri://localhost";
    /// Commit ids hash their dates, so twin repos agree only under fixed ones.
    const DATE: &str = "2026-01-02T03:04:05+00:00";
    const COMMANDS: &str = "git_resolve_repo,git_panel_snapshot,git_status,git_diff,\
        git_diff_content,git_stage,git_unstage,git_discard,git_commit,git_fetch,\
        git_pull_ff_only,git_push,git_log,git_show_commit,git_commit_files,\
        git_commit_file_diff,git_remote_url,git_list_branches,git_checkout_branch";

    fn declaration() -> Cascade {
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
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", COMMANDS),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    async fn phone(server: &Served) -> Ws {
        Ws::pair(server, super::super::PATH).await
    }

    async fn call(ws: &mut Ws, id: u32, cmd: &str, args: Value) -> Result<Value, String> {
        let Value::Object(args) = args else {
            panic!("CALL args are an object")
        };
        let frame = PhoneFrame::Call {
            id,
            cmd: cmd.to_owned(),
            args,
        };
        ws.send(&frame.encode().expect("the CALL encodes")).await;
        match tokio::time::timeout(Duration::from_secs(30), ws.recv()).await {
            Ok(Ok(b)) => match DesktopFrame::decode(&b) {
                Ok(DesktopFrame::OkJson { id: got, value }) if got == id => Ok(value),
                Ok(DesktopFrame::Error { id: got, message }) if got == id => Err(message),
                other => panic!("{cmd}: unexpected answer {other:?}"),
            },
            other => panic!("{cmd}: no answer: {other:?}"),
        }
    }

    fn direct<T: serde::Serialize>(got: Result<T, String>) -> Result<Value, String> {
        got.map(|v| serde_json::to_value(v).expect("the direct answer serializes"))
    }

    fn git(cwd: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A clone with one pushed commit, an untracked-to-be file slot, and a
    /// second branch; identical bytes and dates in every twin.
    fn twin(root: &Path) -> String {
        let remote = root.join("remote.git");
        let work = root.join("work");
        std::fs::create_dir_all(&work).expect("work dir");
        git(root, &["init", "-q", "--bare", "remote.git"]);
        git(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        git(&work, &["init", "-q"]);
        git(&work, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        for (k, v) in [
            ("user.email", "phone@hylla.test"),
            ("user.name", "Phone Test"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&work, &["config", k, v]);
        }
        std::fs::write(work.join("a.txt"), "alpha\n").expect("a.txt");
        std::fs::write(work.join("b.txt"), "beta\n").expect("b.txt");
        git(&work, &["add", "a.txt", "b.txt"]);
        git(&work, &["commit", "-q", "-m", "seed"]);
        git(&work, &["remote", "add", "origin", &to_canon(&remote)]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        git(&work, &["branch", "feature"]);
        std::fs::write(work.join("a.txt"), "alpha\nedited\n").expect("edit a.txt");
        std::fs::write(work.join("c.txt"), "scratch\n").expect("c.txt");
        to_canon(&work)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn b_group_over_rpc_equals_the_direct_call() {
        let _fresh = testing::fresh();
        // Every git this process spawns, fixture and command alike, reads only
        // the twins' own config and stamps the same dates.
        for (k, v) in [
            ("GIT_AUTHOR_DATE", DATE),
            ("GIT_COMMITTER_DATE", DATE),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ] {
            std::env::set_var(k, v);
        }
        let tmp_rpc = tempfile::tempdir().expect("a temp dir");
        let tmp_direct = tempfile::tempdir().expect("a temp dir");
        let base_rpc = to_canon(std::fs::canonicalize(tmp_rpc.path()).expect("canonical"));
        let base_direct = to_canon(std::fs::canonicalize(tmp_direct.path()).expect("canonical"));
        let work_rpc = twin(Path::new(&base_rpc));
        let work_direct = twin(Path::new(&base_direct));

        let app = tauri::test::mock_app();
        let registry = WorkspaceRegistry::default();
        registry.authorize(&base_rpc).expect("authorize");
        registry.authorize(&base_direct).expect("authorize");
        app.manage(registry);
        let handle: AppHandle<MockRuntime> = app.handle().clone();
        let server = testing::serve(&declaration(), &handle)
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;

        let local = || Some(WorkspaceEnv::Local);
        let mut id = 0;
        let mut compared: Vec<(&str, Answer, Answer)> = Vec::new();
        let mut same = |cmd: &'static str, rpc: Result<Value, String>, direct| {
            // The twins differ only in where they live.
            let rpc = match rpc {
                Ok(v) => Ok(
                    serde_json::from_str(&v.to_string().replace(&base_rpc, &base_direct))
                        .expect("still JSON"),
                ),
                Err(e) => Err(e.replace(&base_rpc, &base_direct)),
            };
            compared.push((cmd, rpc, direct));
        };
        macro_rules! over_rpc {
            ($cmd:literal, $args:expr) => {{
                id += 1;
                call(&mut ws, id, $cmd, $args).await
            }};
        }
        let (w, d) = (work_rpc.as_str(), work_direct.clone());
        let lw = json!({"kind": "local"});

        let rpc = over_rpc!("git_resolve_repo", json!({"cwd": w, "workspace": lw}));
        same(
            "git_resolve_repo",
            rpc,
            direct(desktop::git_resolve_repo(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!("git_panel_snapshot", json!({"cwd": w}));
        same(
            "git_panel_snapshot",
            rpc,
            direct(desktop::git_panel_snapshot(d.clone(), None, handle.clone()).await),
        );
        let rpc = over_rpc!("git_status", json!({"repoRoot": w, "workspace": lw}));
        let status_before = rpc.clone();
        same(
            "git_status",
            rpc,
            direct(desktop::git_status(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_diff",
            json!({"repoRoot": w, "path": null, "staged": false, "workspace": lw})
        );
        same(
            "git_diff",
            rpc,
            direct(desktop::git_diff(d.clone(), None, false, local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_diff_content",
            json!({"repoRoot": w, "path": "a.txt", "staged": false, "originalPath": null, "workspace": lw})
        );
        same(
            "git_diff_content",
            rpc,
            direct(
                desktop::git_diff_content(
                    d.clone(),
                    "a.txt".into(),
                    false,
                    None,
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!(
            "git_stage",
            json!({"repoRoot": w, "paths": ["a.txt", "c.txt"], "workspace": lw})
        );
        same(
            "git_stage",
            rpc,
            direct(
                desktop::git_stage(
                    d.clone(),
                    vec!["a.txt".into(), "c.txt".into()],
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!(
            "git_diff",
            json!({"repoRoot": w, "path": "a.txt", "staged": true, "workspace": lw})
        );
        same(
            "git_diff staged",
            rpc,
            direct(
                desktop::git_diff(
                    d.clone(),
                    Some("a.txt".into()),
                    true,
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!(
            "git_unstage",
            json!({"repoRoot": w, "paths": ["c.txt"], "workspace": lw})
        );
        same(
            "git_unstage",
            rpc,
            direct(
                desktop::git_unstage(d.clone(), vec!["c.txt".into()], local(), handle.clone())
                    .await,
            ),
        );
        let rpc = over_rpc!(
            "git_discard",
            json!({"repoRoot": w, "entries": [{"path": "c.txt", "untracked": true}], "workspace": lw})
        );
        same(
            "git_discard",
            rpc,
            direct(
                desktop::git_discard(
                    d.clone(),
                    vec![DiscardEntry {
                        path: "c.txt".into(),
                        untracked: true,
                    }],
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!(
            "git_commit",
            json!({"repoRoot": w, "message": "edit a", "workspace": lw})
        );
        let committed = rpc.clone();
        same(
            "git_commit",
            rpc,
            direct(desktop::git_commit(d.clone(), "edit a".into(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!("git_push", json!({"repoRoot": w, "workspace": lw}));
        same(
            "git_push",
            rpc,
            direct(desktop::git_push(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!("git_fetch", json!({"repoRoot": w, "workspace": lw}));
        same(
            "git_fetch",
            rpc,
            direct(desktop::git_fetch(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!("git_pull_ff_only", json!({"repoRoot": w, "workspace": lw}));
        same(
            "git_pull_ff_only",
            rpc,
            direct(desktop::git_pull_ff_only(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_log",
            json!({"repoRoot": w, "limit": 10, "workspace": lw})
        );
        let head = rpc
            .as_ref()
            .ok()
            .and_then(|log| log[0]["sha"].as_str())
            .unwrap_or("no-head")
            .to_owned();
        let log = rpc.clone();
        same(
            "git_log",
            rpc,
            direct(desktop::git_log(d.clone(), Some(10), None, local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_log",
            json!({"repoRoot": w, "beforeSha": head, "workspace": lw})
        );
        same(
            "git_log before",
            rpc,
            direct(
                desktop::git_log(d.clone(), None, Some(head.clone()), local(), handle.clone())
                    .await,
            ),
        );
        let rpc = over_rpc!(
            "git_show_commit",
            json!({"repoRoot": w, "sha": head, "workspace": lw})
        );
        same(
            "git_show_commit",
            rpc,
            direct(
                desktop::git_show_commit(d.clone(), head.clone(), local(), handle.clone()).await,
            ),
        );
        let rpc = over_rpc!(
            "git_commit_files",
            json!({"repoRoot": w, "sha": head, "workspace": lw})
        );
        same(
            "git_commit_files",
            rpc,
            direct(
                desktop::git_commit_files(d.clone(), head.clone(), local(), handle.clone()).await,
            ),
        );
        let rpc = over_rpc!(
            "git_commit_file_diff",
            json!({"repoRoot": w, "sha": head, "path": "a.txt", "workspace": lw})
        );
        same(
            "git_commit_file_diff",
            rpc,
            direct(
                desktop::git_commit_file_diff(
                    d.clone(),
                    head.clone(),
                    "a.txt".into(),
                    None,
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!("git_remote_url", json!({"repoRoot": w, "workspace": lw}));
        let origin_url = rpc.clone();
        same(
            "git_remote_url",
            rpc,
            direct(desktop::git_remote_url(d.clone(), None, local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_remote_url",
            json!({"repoRoot": w, "name": "upstream", "workspace": lw})
        );
        same(
            "git_remote_url upstream",
            rpc,
            direct(
                desktop::git_remote_url(
                    d.clone(),
                    Some("upstream".into()),
                    local(),
                    handle.clone(),
                )
                .await,
            ),
        );
        let rpc = over_rpc!("git_list_branches", json!({"repoRoot": w, "workspace": lw}));
        same(
            "git_list_branches",
            rpc,
            direct(desktop::git_list_branches(d.clone(), local(), handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_checkout_branch",
            json!({"repoRoot": w, "branch": "feature", "workspace": lw})
        );
        same(
            "git_checkout_branch",
            rpc,
            direct(
                desktop::git_checkout_branch(d.clone(), "feature".into(), local(), handle.clone())
                    .await,
            ),
        );
        let rpc = over_rpc!("git_status", json!({"repoRoot": w}));
        let status_after = rpc.clone();
        same(
            "git_status after checkout",
            rpc,
            direct(desktop::git_status(d.clone(), None, handle.clone()).await),
        );
        let rpc = over_rpc!(
            "git_show_commit",
            json!({"repoRoot": w, "sha": "not-a-sha", "workspace": lw})
        );
        let refused = rpc.clone();
        same(
            "git_show_commit refused",
            rpc,
            direct(
                desktop::git_show_commit(d.clone(), "not-a-sha".into(), local(), handle.clone())
                    .await,
            ),
        );
        // Tauri's own refusal: `invalid args `{key}` for command `{cmd}`: {serde}`
        // (tauri 2.11.5 src/error.rs:59), `missing required key` from ipc/command.rs:100.
        let missing = over_rpc!("git_status", json!({"workspace": lw}));
        let mistyped = over_rpc!("git_stage", json!({"repoRoot": w, "paths": "a.txt"}));
        drop(ws);
        drop(server);

        let mismatched: Vec<String> = compared
            .iter()
            .filter(|(_, rpc, direct)| rpc != direct)
            .map(|(cmd, rpc, direct)| format!("{cmd}:\n  rpc    {rpc:?}\n  direct {direct:?}"))
            .collect();
        let changed = |s: &Result<Value, String>| {
            s.as_ref()
                .map(|v| v["changedFiles"].as_array().map_or(0, Vec::len))
                .unwrap_or(0)
        };
        assert_eq!(
            (
                mismatched.join("\n"),
                compared.len(),
                changed(&status_before),
                committed
                    .as_ref()
                    .map(|c| c["summary"].clone())
                    .unwrap_or_default(),
                log.as_ref()
                    .map(|l| l.as_array().map_or(0, Vec::len))
                    .unwrap_or(0),
                origin_url
                    .as_ref()
                    .map(|u| u.as_str().is_some_and(|u| u.ends_with("remote.git")))
                    .unwrap_or(false),
                status_after
                    .as_ref()
                    .map(|s| s["branch"].clone())
                    .unwrap_or_default(),
                refused.is_err(),
                missing,
                mistyped.map_err(|e| e.starts_with(
                    "invalid args `paths` for command `git_stage`: invalid type: string"
                )),
            ),
            (
                String::new(),
                24,
                2,
                json!("edit a"),
                2,
                true,
                json!("feature"),
                true,
                Err("invalid args `repoRoot` for command `git_status`: \
                     command git_status missing required key repoRoot"
                    .to_owned()),
                Err(true),
            ),
        );
    }

    /// Per group, so each lane's guard names only its own gaps.
    #[test]
    fn every_command_in_the_example_allowlist_has_a_dispatch_arm() {
        let allow = Allowlist::declared(&crate::phone_link::full_app_declaration())
            .expect("the full-app list is valid");
        let mut table = Table::default();
        super::register(&mut table, &mock_app_handle());

        let mut group: Vec<&str> = allow
            .exact
            .iter()
            .map(String::as_str)
            .filter(|cmd| cmd.starts_with("git_"))
            .collect();
        group.sort_unstable();
        let missing: Vec<&str> = group
            .iter()
            .copied()
            .filter(|cmd| !table.arms.contains_key(cmd))
            .collect();
        assert_eq!(
            (missing, group.len()),
            (Vec::<&str>::new(), 19),
            "git commands the example admits but no arm answers"
        );
    }
}

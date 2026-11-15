//! Commands outside the fs, git, hylla and pty-stream groups, over RPC:
//! workspace, history, theme authority, agent shell, WSL, agent hooks, LSP
//! probes, PTY queries, and Tauri's core path plugin.

use std::future::Future;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tauri::http::{HeaderMap, HeaderName, HeaderValue};
use tauri::ipc::{CallbackFn, InvokeBody, InvokeError, InvokeResponse, InvokeResponseBody};
use tauri::webview::InvokeRequest;
use tauri::{AppHandle, Manager, Runtime, State};

use super::{Args, Reply, Table};
use crate::modules::{agent, history, lsp, pty, shell, theme, workspace};

/// The window whose IPC runs forwarded plugin calls: its capabilities are the
/// ones the desktop UI itself holds.
const MAIN_WINDOW: &str = "main";

const PATH_COMMANDS: [&str; 8] = [
    "plugin:path|resolve_directory",
    "plugin:path|resolve",
    "plugin:path|normalize",
    "plugin:path|join",
    "plugin:path|dirname",
    "plugin:path|extname",
    "plugin:path|basename",
    "plugin:path|is_absolute",
];

/// One call's arguments, read the way Tauri's `CommandItem` reads them so a bad
/// call fails with the text the desktop itself would have produced.
struct Input {
    cmd: &'static str,
    args: Args,
}

impl Input {
    fn get<T: DeserializeOwned>(&self, key: &'static str) -> Result<T, String> {
        let cmd = self.cmd;
        let invalid = |e: String| format!("invalid args `{key}` for command `{cmd}`: {e}");
        match &self.args {
            Args::Raw { .. } => Err(invalid(format!(
                "command {cmd} expected a value for key {key} but the IPC call used a bytes payload"
            ))),
            Args::Json(map) => match map.get(key) {
                Some(value) => T::deserialize(value).map_err(|e| invalid(e.to_string())),
                // Tauri answers an absent key with `visit_none`, which only an
                // optional parameter accepts.
                None => T::deserialize(&Value::Null)
                    .map_err(|_| invalid(format!("command {cmd} missing required key {key}"))),
            },
        }
    }
}

/// Tauri panics on unmanaged state; a remote call answers ERR instead.
fn managed<T: Send + Sync + 'static, R: Runtime>(
    app: &AppHandle<R>,
) -> Result<State<'_, T>, String> {
    app.try_state::<T>().ok_or_else(|| {
        format!(
            "desktop state {} is not managed",
            std::any::type_name::<T>()
        )
    })
}

fn reply<T: Serialize>(value: T) -> Result<Reply, String> {
    serde_json::to_value(value)
        .map(Reply::Json)
        .map_err(|e| e.to_string())
}

/// Tauri gives a sync command a thread of its own; so does this, keeping a
/// slow one off the runtime that serves the socket.
async fn blocking<F>(work: F) -> Result<Reply, String>
where
    F: FnOnce() -> Result<Reply, String> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

fn arm<R, F, Fut>(table: &mut Table, app: &AppHandle<R>, cmd: &'static str, run: F)
where
    R: Runtime,
    F: Fn(AppHandle<R>, Input) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Reply, String>> + Send + 'static,
{
    let app = app.clone();
    table.add(cmd, move |args, _| run(app.clone(), Input { cmd, args }));
}

fn header_map(cmd: &str, headers: Vec<(String, String)>) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::try_from(name.as_str())
            .map_err(|e| format!("{cmd}: header {name:?}: {e}"))?;
        let value = HeaderValue::try_from(value.as_str())
            .map_err(|e| format!("{cmd}: header {name}: {e}"))?;
        map.append(name, value);
    }
    Ok(map)
}

/// Tauri keeps the path plugin's commands private, so the call goes through the
/// main window's own IPC: the plugin's code, argument parsing and ACL are the
/// ones a desktop invoke meets.
async fn forward<R: Runtime>(
    app: AppHandle<R>,
    cmd: &'static str,
    args: Args,
) -> Result<Reply, String> {
    let window = app.get_webview_window(MAIN_WINDOW).ok_or_else(|| {
        format!("{cmd} runs through the desktop's {MAIN_WINDOW:?} window, which is not open")
    })?;
    let url = window.url().map_err(|e| e.to_string())?;
    let (body, headers) = match args {
        Args::Json(map) => (InvokeBody::Json(Value::Object(map)), HeaderMap::new()),
        Args::Raw { headers, body } => (InvokeBody::Raw(body), header_map(cmd, headers)?),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let webview: &tauri::Webview<R> = window.as_ref();
    webview.clone().on_message(
        InvokeRequest {
            cmd: cmd.to_owned(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url,
            body,
            headers,
            invoke_key: app.invoke_key().to_owned(),
        },
        Box::new(move |_, _, response, _, _| {
            // The receiver is gone only when the phone's call already ended.
            let _ = tx.send(response);
        }),
    );
    let response = rx
        .await
        .map_err(|_| format!("{cmd}: the desktop IPC dropped the call unanswered"))?;
    match response {
        InvokeResponse::Ok(InvokeResponseBody::Json(json)) => serde_json::from_str(&json)
            .map(Reply::Json)
            .map_err(|e| e.to_string()),
        InvokeResponse::Ok(InvokeResponseBody::Raw(bytes)) => Ok(Reply::Raw(bytes)),
        InvokeResponse::Err(InvokeError(Value::String(message))) => Err(message),
        InvokeResponse::Err(InvokeError(other)) => Err(other.to_string()),
    }
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    arm(table, app, "workspace_authorize", |app, input| async move {
        let path = input.get("path")?;
        let env = input.get("workspace")?;
        workspace::workspace_authorize(path, env, managed(&app)?)
            .await
            .and_then(reply)
    });
    arm(table, app, "workspace_current_dir", |app, _| async move {
        workspace::workspace_current_dir(managed(&app)?)
            .await
            .and_then(reply)
    });
    arm(table, app, "get_launch_dir", |app, _| async move {
        reply(crate::get_launch_dir(managed(&app)?))
    });
    arm(table, app, "desktop_platform", |_, _| async move {
        reply(crate::desktop_platform())
    });
    arm(table, app, "desktop_name", |_, _| async move {
        reply(crate::desktop_name())
    });

    arm(table, app, "history_suggest", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            reply(history::history_suggest(state, input.get("line")?))
        })
    });
    arm(table, app, "history_commands", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            let prefix = input.get("prefix")?;
            let limit = input.get("limit")?;
            reply(history::history_commands(state, prefix, limit))
        })
    });
    arm(table, app, "history_list", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            let query = input.get("query")?;
            let limit = input.get("limit")?;
            reply(history::history_list(state, query, limit))
        })
    });
    arm(table, app, "history_record", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            history::history_record(state, input.get("command")?);
            reply(())
        })
    });

    arm(
        table,
        app,
        "theme_authority_snapshot",
        |app, _| async move {
            theme::theme_authority_snapshot(app.clone(), managed(&app)?)
                .await
                .and_then(reply)
        },
    );
    arm(
        table,
        app,
        "theme_authority_mutate",
        |app, input| async move {
            let state = managed(&app)?;
            let request = input.get("request")?;
            theme::theme_authority_mutate(app.clone(), state, request)
                .await
                .and_then(reply)
        },
    );

    arm(table, app, "shell_run_command", |app, input| async move {
        let command = input.get("command")?;
        let cwd = input.get("cwd")?;
        let timeout_secs = input.get("timeoutSecs")?;
        let env = input.get("workspace")?;
        shell::shell_run_command(command, cwd, timeout_secs, env, managed(&app)?)
            .await
            .and_then(reply)
    });
    arm(table, app, "shell_session_open", |app, input| {
        blocking(move || {
            let (state, registry) = (managed(&app)?, managed(&app)?);
            let cwd = input.get("cwd")?;
            let env = input.get("workspace")?;
            shell::shell_session_open(state, registry, cwd, env).and_then(reply)
        })
    });
    arm(table, app, "shell_session_run", |app, input| async move {
        let (state, registry) = (managed(&app)?, managed(&app)?);
        let id = input.get("id")?;
        let command = input.get("command")?;
        let cwd = input.get("cwd")?;
        let timeout_secs = input.get("timeoutSecs")?;
        let env = input.get("workspace")?;
        shell::shell_session_run(state, registry, id, command, cwd, timeout_secs, env)
            .await
            .and_then(reply)
    });
    arm(table, app, "shell_session_close", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            shell::shell_session_close(state, input.get("id")?).and_then(reply)
        })
    });
    arm(table, app, "shell_bg_spawn", |app, input| {
        blocking(move || {
            let (state, registry) = (managed(&app)?, managed(&app)?);
            let command = input.get("command")?;
            let cwd = input.get("cwd")?;
            let env = input.get("workspace")?;
            shell::shell_bg_spawn(state, registry, command, cwd, env).and_then(reply)
        })
    });
    arm(table, app, "shell_bg_logs", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            let handle = input.get("handle")?;
            let since_offset = input.get("sinceOffset")?;
            shell::shell_bg_logs(state, handle, since_offset).and_then(reply)
        })
    });
    arm(table, app, "shell_bg_kill", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            shell::shell_bg_kill(state, input.get("handle")?).and_then(reply)
        })
    });
    arm(table, app, "shell_bg_list", |app, _| {
        blocking(move || shell::shell_bg_list(managed(&app)?).and_then(reply))
    });

    arm(table, app, "wsl_list_distros", |_, _| async move {
        workspace::wsl_list_distros().await.and_then(reply)
    });
    arm(table, app, "wsl_default_distro", |_, _| async move {
        workspace::wsl_default_distro().await.and_then(reply)
    });
    arm(table, app, "wsl_home", |_, input| {
        blocking(move || workspace::wsl_home(input.get("distro")?).and_then(reply))
    });

    arm(table, app, "agent_enable_hooks", |_, input| {
        blocking(move || agent::agent_enable_hooks(input.get("agent")?).and_then(reply))
    });
    arm(table, app, "agent_hooks_status", |_, input| {
        blocking(move || reply(agent::agent_hooks_status(input.get("agent")?)))
    });

    arm(table, app, "lsp_detect", |_, input| async move {
        reply(lsp::lsp_detect(input.get("command")?).await)
    });
    arm(table, app, "lsp_host_pid", |_, _| async move {
        reply(lsp::lsp_host_pid())
    });
    arm(table, app, "lsp_resolve_root", |_, input| async move {
        let path = input.get("path")?;
        let markers = input.get("markers")?;
        reply(lsp::lsp_resolve_root(path, markers).await)
    });

    arm(table, app, "pty_has_foreground_process", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            pty::pty_has_foreground_process(state, input.get("id")?).and_then(reply)
        })
    });
    arm(table, app, "pty_has_foreground_job", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            pty::pty_has_foreground_job(state, input.get("id")?).and_then(reply)
        })
    });
    arm(table, app, "pty_cwd", |app, input| {
        blocking(move || {
            let state = managed(&app)?;
            pty::pty_cwd(state, input.get("id")?).and_then(reply)
        })
    });
    arm(table, app, "pty_shell_name", |_, _| {
        blocking(|| reply(pty::pty_shell_name()))
    });

    for cmd in PATH_COMMANDS {
        let app = app.clone();
        table.add(cmd, move |args, _| forward(app.clone(), cmd, args));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::time::Duration;

    use hylla_config::{Cascade, Layer};
    use serde_json::{json, Value};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::MockRuntime;
    use tauri::webview::InvokeRequest;
    use tauri::WebviewWindow;

    use super::super::frames::{DesktopFrame, PhoneFrame};
    use super::super::{Allowlist, Table};
    use crate::modules::remote::mock_app_handle;
    use crate::modules::remote::testing::{self, Served};
    use crate::modules::{agent, history, lsp, pty, shell, theme, workspace};

    type Ws = testing::Phone;
    type Outcome = Result<Value, String>;

    const ORIGIN: &str = "tauri://localhost";

    /// This group as the plan assigns it; the guard reads this list, never the
    /// arms, so a missing arm cannot hide by also being missing here.
    const GROUP: [&str; 39] = [
        "workspace_authorize",
        "workspace_current_dir",
        "get_launch_dir",
        "desktop_platform",
        "desktop_name",
        "history_suggest",
        "history_commands",
        "history_record",
        "history_list",
        "theme_authority_snapshot",
        "theme_authority_mutate",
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
        "agent_enable_hooks",
        "agent_hooks_status",
        "lsp_detect",
        "lsp_host_pid",
        "lsp_resolve_root",
        "pty_has_foreground_process",
        "pty_has_foreground_job",
        "pty_cwd",
        "pty_shell_name",
        "plugin:path|resolve_directory",
        "plugin:path|join",
        "plugin:path|normalize",
        "plugin:path|dirname",
        "plugin:path|basename",
        "plugin:path|extname",
        "plugin:path|is_absolute",
        "plugin:path|resolve",
    ];

    fn example_allowlist() -> Allowlist {
        Allowlist::declared(&crate::phone_link::full_app_declaration())
            .expect("the full-app list is valid")
    }

    #[test]
    fn every_command_in_the_example_allowlist_has_a_dispatch_arm() {
        let allow = example_allowlist();
        let mut table = Table::default();
        super::register(&mut table, &mock_app_handle());
        let admitted: Vec<&str> = GROUP.into_iter().filter(|c| allow.admits(c)).collect();
        let armless: Vec<&str> = admitted
            .iter()
            .copied()
            .filter(|c| !table.arms.contains_key(c))
            .collect();
        assert_eq!(
            (admitted.len(), armless),
            (31, Vec::<&str>::new()),
            "admitted: {admitted:?}"
        );
    }

    async fn phone(server: &Served) -> Ws {
        Ws::pair(server, super::super::PATH).await
    }

    /// The shipped phone link with an empty command list, served as settings
    /// would serve it: the phone lists the desktop's terminals and every
    /// command that would start a process is refused by name.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_empty_phone_command_list_starts_nothing_and_still_lists_the_desktops_terminals() {
        let _fresh = testing::fresh();
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port();
        let link = hylla_settings::PhoneLink {
            enabled: true,
            listen: Some(format!("127.0.0.1:{port}")),
            commands: Vec::new(),
            ..hylla_settings::shipped_phone_link().expect("the seed parses")
        };
        let declared = crate::phone_link::cascade(
            &link,
            camino::Utf8Path::from_path(dir.path()).expect("utf-8"),
        )
        .expect("a valid row");
        let server = testing::serve(&declared, &mock_app_handle())
            .await
            .expect("the server starts")
            .expect("the link is on");
        let mut ws = phone(&server).await;

        let mut answers = Vec::new();
        for (id, cmd) in (1..).zip([
            "pty_open",
            "shell_run_command",
            "shell_session_open",
            "shell_bg_spawn",
            "lsp_spawn",
            "fs_write_file",
            "git_commit",
            "remote_sessions",
        ]) {
            let frame = PhoneFrame::Call {
                id,
                cmd: cmd.to_owned(),
                args: serde_json::Map::new(),
            };
            let answer = match exchange(&mut ws, frame).await {
                Ok(_) => "answered".to_owned(),
                Err(m) if m.contains(&format!("\"{cmd}\" is not declared in")) => {
                    "refused".to_owned()
                }
                Err(other) => other,
            };
            answers.push((cmd, answer));
        }

        let refused = |cmd| (cmd, "refused".to_owned());
        assert_eq!(
            answers,
            [
                refused("pty_open"),
                refused("shell_run_command"),
                refused("shell_session_open"),
                refused("shell_bg_spawn"),
                refused("lsp_spawn"),
                refused("fs_write_file"),
                refused("git_commit"),
                ("remote_sessions", "answered".to_owned()),
            ]
        );
    }

    async fn exchange(ws: &mut Ws, frame: PhoneFrame) -> Outcome {
        let id = match &frame {
            PhoneFrame::Call { id, .. } | PhoneFrame::CallRaw { id, .. } => *id,
        };
        let bytes = frame.encode().expect("the CALL encodes");
        ws.send(&bytes).await;
        let answer = tokio::time::timeout(Duration::from_secs(30), ws.recv()).await;
        let Ok(Ok(b)) = answer else {
            return Err(format!("no answer frame: {answer:?}"));
        };
        match DesktopFrame::decode(&b) {
            Ok(DesktopFrame::OkJson { id: got, value }) if got == id => Ok(value),
            Ok(DesktopFrame::Error { id: got, message }) if got == id => Err(message),
            other => Err(format!("unexpected answer: {other:?}")),
        }
    }

    /// The same call through Tauri's own IPC: its argument parsing, the
    /// command, and its reply serialization.
    fn desktop(window: &WebviewWindow<MockRuntime>, cmd: &str, body: InvokeBody) -> Outcome {
        let response = tauri::test::get_ipc_response(
            window,
            InvokeRequest {
                cmd: cmd.to_owned(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: ORIGIN.parse().expect("the app origin"),
                body,
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_owned(),
            },
        );
        match response {
            Ok(body) => body.deserialize::<Value>().map_err(|e| e.to_string()),
            Err(Value::String(message)) => Err(message),
            Err(other) => Err(other.to_string()),
        }
    }

    struct Phone {
        rt: tokio::runtime::Runtime,
        ws: Ws,
        next_id: u32,
    }

    impl Phone {
        fn call(&mut self, cmd: &str, args: Value) -> Outcome {
            self.next_id += 1;
            let Value::Object(args) = args else {
                panic!("call args are an object");
            };
            let frame = PhoneFrame::Call {
                id: self.next_id,
                cmd: cmd.to_owned(),
                args,
            };
            self.rt.block_on(exchange(&mut self.ws, frame))
        }

        fn call_raw(&mut self, cmd: &str, body: &[u8]) -> Outcome {
            self.next_id += 1;
            let frame = PhoneFrame::CallRaw {
                id: self.next_id,
                cmd: cmd.to_owned(),
                headers: Vec::new(),
                body: body.to_vec(),
            };
            self.rt.block_on(exchange(&mut self.ws, frame))
        }
    }

    /// Process environment variables as a test found them, put back when it
    /// ends, panicking or not: the environment is process-wide, so a later
    /// test in the same process would spawn its shells in a home that this
    /// test's temp dir took with it.
    struct EnvBack(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl EnvBack {
        fn keep(names: &[&'static str]) -> Self {
            Self(names.iter().map(|n| (*n, std::env::var_os(n))).collect())
        }
    }

    impl Drop for EnvBack {
        fn drop(&mut self) {
            for (name, was) in &self.0 {
                match was {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    #[test]
    fn d_group_over_rpc_equals_the_direct_call() {
        let _fresh = testing::fresh();
        // Declared after the turn, so it drops first: the environment is back
        // before the next test can take the turn.
        let _env = EnvBack::keep(&["HOME", "HISTFILE", "XDG_DATA_HOME"]);
        let tmp = tempfile::tempdir().expect("a temp dir");
        let root = tmp.path().canonicalize().expect("the temp dir resolves");
        let home = root.join("home");
        let work = root.join("work");
        let src = work.join("src");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&src).expect("src");
        std::fs::write(work.join("Cargo.toml"), "[package]\n").expect("a marker");
        std::fs::write(src.join("main.rs"), "fn main() {}\n").expect("a source file");
        let histfile = home.join(".zsh_history");
        std::fs::write(
            &histfile,
            ": 1700000000:0;git status\n: 1700000001:0;git stash list\n: 1700000002:0;cargo build\n",
        )
        .expect("a history file");
        // HOME scopes history, agent hooks and the theme authority's app-data
        // dir to the temp tree. Set before this test starts a thread, since
        // the environment is process-wide; `_env` puts it back.
        std::env::set_var("HOME", &home);
        std::env::set_var("HISTFILE", &histfile);
        std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));

        let work_s = crate::modules::fs::to_canon(&work);
        let src_s = crate::modules::fs::to_canon(&src);
        let registry = workspace::WorkspaceRegistry::default();
        registry.authorize(&work).expect("work is authorized");
        // The desktop's `core:default` capability grants the main window the
        // path plugin; the mock context carries no capability files.
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        for cmd in GROUP.iter().filter(|c| c.starts_with("plugin:path|")) {
            context.runtime_authority_mut().__allow_command(
                (*cmd).to_owned(),
                tauri::utils::acl::ExecutionContext::Local,
            );
        }
        let app = tauri::test::mock_builder()
            .manage(registry)
            .manage(shell::ShellState::default())
            .manage(history::HistoryState::default())
            .manage(theme::ThemeAuthorityState::default())
            .manage(pty::PtyState::default())
            .manage(crate::LaunchDir(Mutex::new(Some(work_s.clone()))))
            .invoke_handler(tauri::generate_handler![
                workspace::workspace_authorize,
                workspace::workspace_current_dir,
                crate::get_launch_dir,
                crate::desktop_platform,
                crate::desktop_name,
                history::history_suggest,
                history::history_commands,
                history::history_record,
                history::history_list,
                theme::theme_authority_snapshot,
                theme::theme_authority_mutate,
                shell::shell_run_command,
                shell::shell_session_open,
                shell::shell_session_run,
                shell::shell_session_close,
                shell::shell_bg_spawn,
                shell::shell_bg_logs,
                shell::shell_bg_kill,
                shell::shell_bg_list,
                workspace::wsl_list_distros,
                workspace::wsl_default_distro,
                workspace::wsl_home,
                agent::agent_enable_hooks,
                agent::agent_hooks_status,
                lsp::lsp_detect,
                lsp::lsp_host_pid,
                lsp::lsp_resolve_root,
                pty::pty_has_foreground_process,
                pty::pty_has_foreground_job,
                pty::pty_cwd,
                pty::pty_shell_name,
            ])
            .build(context)
            .expect("the mock app builds");
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let direct = |cmd: &str, args: Value| desktop(&window, cmd, InvokeBody::Json(args));

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let mut declaration = Cascade::new();
        declaration.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN.to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES",
                    "65536".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400".to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS",
                    "10000".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100".to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS",
                    "2000".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256".to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES",
                    "4194304".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES",
                    "262144".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES",
                    "67108864".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS",
                    "60000".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8".to_owned()),
                ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8".to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE",
                    "64".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS",
                    "60".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE",
                    "3".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS",
                    "64,256,1024,65519".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1".to_owned()),
                (
                    "HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS",
                    "2".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS",
                    "5".to_owned(),
                ),
                (
                    "HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES",
                    "256".to_owned(),
                ),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", GROUP.join(",")),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v)),
        ));
        let server = rt
            .block_on(testing::serve(&declaration, app.handle()))
            .expect("the declaration starts")
            .expect("a declared bind yields a server");
        let ws = rt.block_on(phone(&server));
        let mut phone = Phone { rt, ws, next_id: 0 };

        // (label, over RPC, direct) for every pair that must be equal.
        let pairs: RefCell<Vec<(String, Outcome, Outcome)>> = RefCell::new(Vec::new());
        let same = |phone: &mut Phone, cmd: &str, args: Value| {
            let remote = phone.call(cmd, args.clone());
            let local = direct(cmd, args.clone());
            pairs
                .borrow_mut()
                .push((format!("{cmd} {args}"), remote, local));
        };

        same(
            &mut phone,
            "workspace_authorize",
            json!({"path": src_s, "workspace": null}),
        );
        same(
            &mut phone,
            "workspace_authorize",
            json!({"path": root.join("absent").to_string_lossy()}),
        );
        same(&mut phone, "workspace_authorize", json!({}));
        same(&mut phone, "workspace_current_dir", json!({}));

        same(&mut phone, "history_suggest", json!({"line": "git st"}));
        same(
            &mut phone,
            "history_commands",
            json!({"prefix": "git", "limit": 5}),
        );
        same(
            &mut phone,
            "history_list",
            json!({"query": "git", "limit": 10}),
        );
        same(&mut phone, "history_list", json!({"query": 7}));
        same(
            &mut phone,
            "history_record",
            json!({"command": "echo recorded"}),
        );
        same(
            &mut phone,
            "history_list",
            json!({"query": "echo recorded", "limit": null}),
        );

        same(&mut phone, "theme_authority_snapshot", json!({}));
        same(
            &mut phone,
            "theme_authority_mutate",
            json!({"request": {"requestId": "not-a-uuid", "expectedRevision": 0, "operation": {"kind": "repairIds"}}}),
        );
        let revision = direct("theme_authority_snapshot", json!({}))
            .ok()
            .and_then(|s| s.get("revision").cloned())
            .unwrap_or(Value::Null);
        let mutated = phone.call(
            "theme_authority_mutate",
            json!({"request": {"requestId": "6f1c1c7e-3a9b-4f7e-9d2a-0c1b2a3d4e5f", "expectedRevision": revision, "operation": {"kind": "repairIds"}}}),
        );
        same(&mut phone, "theme_authority_snapshot", json!({}));

        let run = json!({"command": "printf rpc; pwd", "cwd": work_s, "timeoutSecs": 10, "workspace": null});
        same(&mut phone, "shell_run_command", run.clone());
        same(
            &mut phone,
            "shell_run_command",
            json!({"command": "pwd", "cwd": root.to_string_lossy()}),
        );
        same(&mut phone, "shell_run_command", json!({}));
        let raw_remote = phone.call_raw("shell_run_command", b"pwd");
        let raw_local = desktop(
            &window,
            "shell_run_command",
            InvokeBody::Raw(b"pwd".to_vec()),
        );
        pairs
            .borrow_mut()
            .push(("shell_run_command raw".to_owned(), raw_remote, raw_local));

        let open = json!({"cwd": work_s, "workspace": null});
        let remote_session = phone.call("shell_session_open", open.clone());
        let local_session = direct("shell_session_open", open);
        let session_ids = (remote_session.clone(), local_session.clone());
        let in_session = |id: &Outcome| json!({"id": id.clone().unwrap_or(Value::Null), "command": "printf s; pwd", "cwd": null, "timeoutSecs": 10, "workspace": null});
        pairs.borrow_mut().push((
            "shell_session_run".to_owned(),
            phone.call("shell_session_run", in_session(&remote_session)),
            direct("shell_session_run", in_session(&local_session)),
        ));
        let close = |id: &Outcome| json!({"id": id.clone().unwrap_or(Value::Null)});
        pairs.borrow_mut().push((
            "shell_session_close".to_owned(),
            phone.call("shell_session_close", close(&remote_session)),
            direct("shell_session_close", close(&local_session)),
        ));
        same(&mut phone, "shell_session_run", in_session(&remote_session));

        let spawn = json!({"command": "printf bg-out", "cwd": work_s, "workspace": null});
        let remote_bg = phone.call("shell_bg_spawn", spawn.clone());
        let local_bg = direct("shell_bg_spawn", spawn);
        let bg_ids = (remote_bg.clone(), local_bg.clone());
        let handle = |id: &Outcome| id.clone().unwrap_or(Value::Null);
        for _ in 0..200 {
            let done = |h: &Outcome| {
                direct("shell_bg_logs", json!({"handle": handle(h)}))
                    .map(|l| l["exited"] == json!(true))
                    .unwrap_or(true)
            };
            if done(&remote_bg) && done(&local_bg) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        same(
            &mut phone,
            "shell_bg_logs",
            json!({"handle": handle(&remote_bg), "sinceOffset": 0}),
        );
        same(
            &mut phone,
            "shell_bg_logs",
            json!({"handle": handle(&local_bg), "sinceOffset": 3}),
        );
        same(&mut phone, "shell_bg_list", json!({}));
        same(
            &mut phone,
            "shell_bg_kill",
            json!({"handle": handle(&remote_bg)}),
        );
        same(&mut phone, "shell_bg_logs", json!({"handle": 9999}));

        same(&mut phone, "wsl_list_distros", json!({}));
        same(&mut phone, "wsl_default_distro", json!({}));
        same(&mut phone, "wsl_home", json!({"distro": "Ubuntu"}));

        same(&mut phone, "agent_hooks_status", json!({"agent": "claude"}));
        same(&mut phone, "agent_enable_hooks", json!({"agent": "claude"}));
        same(&mut phone, "agent_hooks_status", json!({"agent": "claude"}));
        same(
            &mut phone,
            "agent_enable_hooks",
            json!({"agent": "no-such-agent"}),
        );

        same(&mut phone, "lsp_detect", json!({"command": "sh"}));
        same(
            &mut phone,
            "lsp_detect",
            json!({"command": "no-such-binary-for-rpc"}),
        );
        same(&mut phone, "lsp_host_pid", json!({}));
        same(
            &mut phone,
            "lsp_resolve_root",
            json!({"path": src.join("main.rs").to_string_lossy(), "markers": ["Cargo.toml"]}),
        );

        same(
            &mut phone,
            "pty_has_foreground_process",
            json!({"id": 4242}),
        );
        same(&mut phone, "pty_has_foreground_job", json!({"id": 4242}));
        same(&mut phone, "pty_cwd", json!({"id": 4242}));
        same(&mut phone, "pty_shell_name", json!({}));
        same(&mut phone, "desktop_platform", json!({}));
        same(&mut phone, "desktop_name", json!({}));

        same(
            &mut phone,
            "plugin:path|resolve_directory",
            json!({"directory": 21}),
        );
        same(
            &mut phone,
            "plugin:path|resolve_directory",
            json!({"directory": 21, "path": "notes/a.md"}),
        );
        same(
            &mut phone,
            "plugin:path|join",
            json!({"paths": [work_s, "a", "../b"]}),
        );
        same(
            &mut phone,
            "plugin:path|normalize",
            json!({"path": "a/./b/../c/"}),
        );
        same(
            &mut phone,
            "plugin:path|dirname",
            json!({"path": src.join("main.rs").to_string_lossy()}),
        );
        same(&mut phone, "plugin:path|dirname", json!({"path": "/"}));
        same(
            &mut phone,
            "plugin:path|basename",
            json!({"path": "/x/main.rs", "ext": ".rs"}),
        );
        same(
            &mut phone,
            "plugin:path|extname",
            json!({"path": "main.rs"}),
        );
        same(&mut phone, "plugin:path|is_absolute", json!({"path": "/x"}));
        same(
            &mut phone,
            "plugin:path|resolve",
            json!({"paths": ["/x", "y", ".."]}),
        );

        // Drained on first read: the phone takes it, the desktop then sees none.
        let launch = (
            phone.call("get_launch_dir", json!({})),
            direct("get_launch_dir", json!({})),
        );

        let pairs = pairs.into_inner();
        let unequal: Vec<_> = pairs.iter().filter(|(_, r, l)| r != l).collect();
        let answered = pairs.iter().filter(|(_, r, _)| r.is_ok()).count();
        let path_ok = pairs
            .iter()
            .filter(|(label, r, _)| label.starts_with("plugin:path") && r.is_ok())
            .count();
        assert_eq!(
            (
                unequal.len(),
                answered >= 35,
                path_ok,
                session_ids
                    .0
                    .as_ref()
                    .ok()
                    .and_then(Value::as_u64)
                    .map(|a| a + 1),
                bg_ids
                    .0
                    .as_ref()
                    .ok()
                    .and_then(Value::as_u64)
                    .map(|a| a + 1),
                mutated
                    .as_ref()
                    .map(|m| m.get("snapshot").cloned())
                    .ok()
                    .flatten()
                    == direct("theme_authority_snapshot", json!({})).ok(),
                launch,
            ),
            (
                0,
                true,
                9,
                session_ids.1.as_ref().ok().and_then(Value::as_u64),
                bg_ids.1.as_ref().ok().and_then(Value::as_u64),
                true,
                (Ok(json!(work_s)), Ok(Value::Null)),
            ),
            "unequal: {unequal:#?}\nanswered {answered}\nmutated {mutated:?}\nall: {pairs:#?}"
        );
    }
}

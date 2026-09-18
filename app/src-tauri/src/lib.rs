pub mod hylla;
pub mod modules;
pub mod settings_cmds;
pub mod settings_groups;
pub mod trust;

use modules::{agent, fs, git, history, lsp, net, pty, remote, secrets, shell, theme, workspace};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
#[cfg(target_os = "macos")]
use tauri::{PhysicalPosition, WindowEvent};
use tauri_plugin_window_state::StateFlags;

/// Drained on first read so HMR / re-mounts can't replay the launch dir.
#[derive(Default)]
struct LaunchDir(Mutex<Option<String>>);

#[tauri::command]
fn get_launch_dir(state: State<'_, LaunchDir>) -> Option<String> {
    state.0.lock().expect("LaunchDir mutex poisoned").take()
}

fn parse_launch_dir() -> Option<String> {
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&arg) else {
            continue;
        };
        if !canon.is_dir() {
            continue;
        }
        return Some(crate::modules::fs::to_canon(&canon));
    }
    None
}

#[tauri::command]
async fn open_settings_window(app: tauri::AppHandle, tab: Option<String>) -> Result<(), String> {
    let url_path = match tab.as_deref() {
        Some(t) if !t.is_empty() => format!("settings.html?tab={}", t),
        _ => "settings.html".to_string(),
    };

    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.set_always_on_top(true);
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(t) = tab.as_deref().filter(|s| !s.is_empty()) {
            // emit() serializes via JSON — no string-escape footgun, unlike
            // eval() with format!(). Frontend listens via Tauri event API.
            let _ = window.emit("terax:settings-tab", t);
        }
        return Ok(());
    }

    let builder = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url_path.into()))
        .title("Settings")
        .inner_size(900.0, 700.0)
        .min_inner_size(820.0, 620.0)
        .resizable(true)
        .visible(false)
        // Keep settings above the main app window so it doesn't get hidden
        // when the user clicks back into the editor or terminal (#33).
        .always_on_top(true);

    // Tie lifecycle to the main window so settings minimizes/closes with it.
    // macOS: skip parent() — child + always_on_top leaves the settings webview
    // behind the main window except while the parent is being dragged (#33).
    #[cfg(not(target_os = "macos"))]
    let builder = if let Some(main) = app.get_webview_window("main") {
        builder.parent(&main).map_err(|e| e.to_string())?
    } else {
        builder
    };

    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    // On Linux/Windows we render our own titlebar, so drop native chrome
    // and make the window transparent.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let builder = builder.decorations(false).transparent(true);

    let window = builder.build().map_err(|e| e.to_string())?;

    // Some Linux compositors (GNOME/Mutter with CSD-by-default) ignore the
    // builder-time decorations flag — re-assert it after realize.
    #[cfg(target_os = "linux")]
    {
        let _ = window.set_decorations(false);
    }

    #[cfg(target_os = "macos")]
    if let Some(main) = app.get_webview_window("main") {
        if let (Ok(main_pos), Ok(main_size), Ok(settings_size)) = (
            main.outer_position(),
            main.outer_size(),
            window.outer_size(),
        ) {
            let x = main_pos.x
                + ((main_size.width as i32).saturating_sub(settings_size.width as i32)) / 2;
            let y = main_pos.y
                + ((main_size.height as i32).saturating_sub(settings_size.height as i32)) / 2;
            let _ = window.set_position(PhysicalPosition::new(x, y));
        } else {
            let _ = window.center();
        }
    }

    Ok(())
}

/// Beside the settings db, so the operator finds it where the rest of Hylla's
/// state lives.
const LOG_REFUSAL_FILE: &str = "log-refusal.txt";

/// Puts a log refusal somewhere a windowless launch can still read it.
///
/// `main.rs` sets `windows_subsystem = "windows"` and the release profile sets
/// `panic = "abort"`, so a bundled launch has no console and a panic leaves an
/// OS crash report instead of the operator's own typo. A native dialog is not
/// available: every dialog plugin needs an `AppHandle`, which exists only after
/// `Builder::run`, and this app carries no dialog plugin.
///
/// Returns the file written so the caller can name it on stderr.
fn deliver_log_refusal(rendered: &str, data_root: &Path) -> std::io::Result<PathBuf> {
    // A fresh install has no data root yet.
    std::fs::create_dir_all(data_root)?;
    let path = data_root.join(LOG_REFUSAL_FILE);
    std::fs::write(&path, rendered)?;
    Ok(path)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("__terax_notify") {
            if let (Some(agent), Some(event)) = (args.get(2), args.get(3)) {
                agent::emit_conout_marker(agent, event);
            }
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(b"{}");
            let _ = out.flush();
            std::process::exit(0);
        }
    }

    // `tauri_plugin_log` below is a `log` backend, not a `tracing` subscriber:
    // without this the graph backend's events reach `NoSubscriber` and vanish.
    // It keeps `log`; contesting it makes plugin setup fail and Tauri panic.
    // Not a panic: `panic = "abort"` under a windowless subsystem leaves the
    // operator a crash report and no text. The declaration is refused, never
    // replaced by a compiled filter.
    if let Err(refusal) = hylla_fe_api::init_logging(hylla_fe_api::LogBridge::Leave) {
        let rendered = refusal.to_string();
        // `resolve_data_dirs` reads only `data_dir` + `storage.db_path`, so the
        // env layer is the whole path authority this early — nothing else has
        // been opened yet.
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(hylla_config::Layer::from_env());
        let delivered = hylla_config::resolve_data_dirs(&cascade, None)
            .map_err(|why| why.to_string())
            .and_then(|dirs| {
                deliver_log_refusal(&rendered, dirs.root.path.as_std_path())
                    .map_err(|why| why.to_string())
            });
        match delivered {
            Ok(path) => eprintln!("{rendered}\nrefusal written to {}", path.display()),
            Err(why) => eprintln!("{rendered}\nno durable copy written: {why}"),
        }
        std::process::exit(1);
    }

    let cli_dir = parse_launch_dir();
    workspace::init_launch_cwd(cli_dir.as_deref());

    let builder = tauri::Builder::default();
    #[cfg(target_os = "linux")]
    let builder = builder.plugin(tauri_plugin_clipboard_manager::init());
    builder
        .plugin(tauri_plugin_process::init())
        // Skip restoring VISIBLE — frontend calls window.show() after first
        // paint so the user never sees a transparent window-shadow flash on
        // Windows/Linux.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(StateFlags::all() & !StateFlags::VISIBLE)
                .build(),
        )
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(tauri_plugin_log::log::LevelFilter::Info)
                // Its Trace records carry every WebSocket payload, including
                // the remote terminal's AUTH secret.
                .level_for("tungstenite", tauri_plugin_log::log::LevelFilter::Debug)
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .setup(|_app| {
            // macOS skips parent() for the settings window, so tie its lifecycle
            // to the main window here instead. Other platforms keep parent().
            #[cfg(target_os = "macos")]
            if let Some(main) = _app.get_webview_window("main") {
                let handle = _app.handle().clone();
                main.on_window_event(move |event| {
                    if matches!(
                        event,
                        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                    ) {
                        if let Some(settings) = handle.get_webview_window("settings") {
                            let _ = settings.close();
                        }
                    }
                });
            }
            // Env only: a declaration here is per-launch operator input, and an
            // undeclared bind leaves the server off with no socket.
            let mut remote_cascade = hylla_config::Cascade::new();
            remote_cascade.push(hylla_config::Layer::from_env());
            let remote_server = tauri::async_runtime::block_on(remote::start_if_declared(
                &remote_cascade,
                remote::RemoteAuth::generate()?,
            ))?;
            _app.manage(remote_server);
            Ok(())
        })
        .manage(pty::PtyState::default())
        .manage(shell::ShellState::default())
        .manage(secrets::SecretsState::default())
        .manage(fs::watch::FsWatchState::default())
        .manage(history::HistoryState::default())
        .manage(lsp::LspState::default())
        .manage(fs::grep::ContentSearchState::default())
        .manage(theme::ThemeAuthorityState::default())
        .manage({
            let registry = workspace::WorkspaceRegistry::default();
            workspace::bootstrap_registry(&registry);
            if let Some(ref launch_dir) = cli_dir {
                let _ = registry.authorize(launch_dir);
            }
            registry
        })
        .manage(LaunchDir(Mutex::new(cli_dir)))
        // Hylla graph backend: one real libsql-backed `FeApi`, built once,
        // alongside terax's own managed states. Additive — terax untouched.
        .manage(hylla::init_state())
        .invoke_handler(tauri::generate_handler![
            pty::pty_open,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_close,
            pty::pty_close_all,
            pty::pty_has_foreground_process,
            pty::pty_has_foreground_job,
            pty::pty_shell_name,
            pty::pty_list_shells,
            fs::tree::list_subdirs,
            fs::tree::fs_read_dir,
            fs::file::fs_read_file,
            fs::file::fs_write_file,
            fs::file::fs_stat,
            fs::file::fs_canonicalize,
            fs::mutate::fs_create_file,
            fs::mutate::fs_create_dir,
            fs::mutate::fs_rename,
            fs::mutate::fs_delete,
            fs::mutate::fs_copy,
            fs::watch::fs_watch_add,
            fs::watch::fs_watch_remove,
            theme::theme_authority_snapshot,
            theme::theme_authority_mutate,
            lsp::lsp_detect,
            lsp::lsp_host_pid,
            lsp::lsp_resolve_root,
            lsp::lsp_spawn,
            lsp::lsp_send,
            lsp::lsp_kill,
            fs::search::fs_search,
            fs::search::fs_list_files,
            fs::grep::fs_grep,
            fs::grep::fs_grep_interactive,
            fs::grep::fs_glob,
            git::commands::git_resolve_repo,
            git::commands::git_panel_snapshot,
            git::commands::git_status,
            git::commands::git_diff,
            git::commands::git_diff_content,
            git::commands::git_stage,
            git::commands::git_unstage,
            git::commands::git_discard,
            git::commands::git_commit,
            git::commands::git_fetch,
            git::commands::git_pull_ff_only,
            git::commands::git_push,
            git::commands::git_log,
            git::commands::git_show_commit,
            git::commands::git_commit_files,
            git::commands::git_commit_file_diff,
            git::commands::git_remote_url,
            git::commands::git_list_branches,
            git::commands::git_checkout_branch,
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
            workspace::workspace_authorize,
            workspace::workspace_current_dir,
            get_launch_dir,
            open_settings_window,
            agent::agent_enable_hooks,
            agent::agent_hooks_status,
            secrets::secrets_get,
            secrets::secrets_set,
            secrets::secrets_delete,
            secrets::secrets_get_all,
            net::lm_ping,
            net::ai_http_request,
            net::ai_http_stream,
            history::history_suggest,
            history::history_commands,
            history::history_record,
            history::history_list,
            hylla::hylla_list_artifacts,
            hylla::hylla_graph_view,
            hylla::hylla_search,
            hylla::hylla_node_detail,
            hylla::hylla_graph_stats,
            hylla::hylla_graph_head,
            hylla::hylla_ingest_start,
            hylla::hylla_enrichment_coverage,
            trust::hylla_trust_check,
            trust::hylla_trust_set,
            trust::hylla_trust_list,
            settings_cmds::hylla_harness_list,
            settings_cmds::hylla_harness_upsert,
            settings_cmds::hylla_harness_delete,
            settings_cmds::hylla_prompt_list,
            settings_cmds::hylla_prompt_upsert,
            settings_cmds::hylla_prompt_get,
            settings_cmds::hylla_prompt_delete,
            settings_groups::hylla_group_create,
            settings_groups::hylla_group_get,
            settings_groups::hylla_group_list,
            settings_groups::hylla_group_delete,
            settings_cmds::hylla_model_settings_list,
            settings_cmds::hylla_model_settings_upsert,
            settings_cmds::hylla_model_settings_delete,
            settings_cmds::hylla_workflow_events,
            settings_cmds::hylla_workflow_upsert,
            settings_cmds::hylla_workflow_list,
            settings_cmds::hylla_workflow_get,
            settings_cmds::hylla_routes_set,
            settings_cmds::hylla_routes_list,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Servers exit on stdin EOF, but destructors are not guaranteed
            // on process exit; kill explicitly.
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<lsp::LspState>() {
                    state.kill_all();
                }
            }
        });
}

#[cfg(test)]
mod log_refusal_tests {
    use super::*;

    /// `run` renders the refusal and exits; with no console the file is the only
    /// thing left to read, so it must carry the whole `Display` verbatim.
    #[test]
    fn a_refused_log_declaration_lands_in_the_data_root_verbatim() {
        let base = tempfile::tempdir().expect("a temp dir");
        let root = base.path().join("io.hylla.app-dev");
        // Real padding and a real newline: a writer that trims or re-renders
        // loses exactly the characters the operator cannot see.
        let rendered =
            "  RUST_LOG=\" hylla_llm::guard=offf ,\" is not a valid tracing filter:\nprobe  ";

        assert!(
            !root.exists(),
            "the data root already holds state, so a file found after the call could predate it"
        );

        let written = deliver_log_refusal(rendered, &root).expect("the refusal is written");

        assert_eq!(
            written,
            root.join("log-refusal.txt"),
            "the returned path is not the file written, so the stderr line names the wrong place"
        );
        assert_eq!(
            std::fs::read_to_string(&written).expect("the refusal file is readable"),
            rendered,
            "the file does not carry the refusal verbatim, so the operator cannot see what was refused"
        );
    }
}

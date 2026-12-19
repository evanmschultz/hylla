//! Delivery for the board watch, independent of the desktop and of every board server.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use hylla_config::login_shell::TerminalAnswer;
use hylla_config::{Cascade, DataDirs, EnvThenLoginShell, EnvVarName, Layer, NotifyConfig};
use hylla_notify::apns::{ApnsEndpoints, ApnsSender, ApnsVars};
use hylla_notify::{NotifyError, NotifyHeading, QuestionSummary};
use hylla_runtime::board_watch::BoardWatch;
use hylla_runtime::core_host::CoreRegistry;
use hylla_settings::{SettingsDb, SettingsError};

use crate::launch_ask::open_budget;

const INTERVAL: Duration = Duration::from_secs(120);

// A handover clears the environment, including SHELL. Ask the account's login shell,
// holding the daemon's fork lock only across each spawn, never while waiting for output.
struct ShellVars(&'static Mutex<()>);

impl ApnsVars for ShellVars {
    fn values(&self, names: [&EnvVarName; 3]) -> Result<[String; 3], NotifyError> {
        let account =
            hylla_config::account_from_passwd().map_err(|_| NotifyError::ApnsCredentialAbsent {
                var: names[0].as_str().to_owned(),
                looked_in: "the account (login shell unavailable)",
            })?;
        let shell = EnvThenLoginShell::shell(account.shell.into_string());
        let read = |name: &EnvVarName| match shell.ask_terminal(name, self.0) {
            TerminalAnswer::Value(value) => Ok(value),
            TerminalAnswer::Absent { looked_in } | TerminalAnswer::Unread { looked_in } => {
                Err(NotifyError::ApnsCredentialAbsent {
                    var: name.as_str().to_owned(),
                    looked_in,
                })
            }
        };
        let [team, key, path] = names;
        Ok([read(team)?, read(key)?, read(path)?])
    }
}

#[derive(Default)]
struct Schedule {
    last: Option<SystemTime>,
    watch: BoardWatch,
}

impl Schedule {
    fn defer_until(&mut self, now: SystemTime) -> Option<SystemTime> {
        if let Some(last) = self.last
            && let Ok(age) = now.duration_since(last)
            && age < INTERVAL
        {
            return last.checked_add(INTERVAL);
        }
        self.last = Some(now);
        None
    }
}

pub(super) fn register(
    registry: &mut CoreRegistry,
    dirs: DataDirs,
    fork: &'static Mutex<()>,
    log: impl Fn(&str) + Send + Sync + 'static,
) {
    let schedule = Arc::new(Mutex::new(Schedule::default()));
    let apns = ApnsSender::new(ApnsEndpoints::apple()).with_vars(Arc::new(ShellVars(fork)));
    let inputs = Arc::new((dirs, Instant::now(), apns, log));
    registry.on_tick("board-watch", move |now| {
        let schedule = Arc::clone(&schedule);
        let inputs = Arc::clone(&inputs);
        async move {
            let (dirs, origin, apns, log) = &*inputs;
            let state = || schedule.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(due) = state().defer_until(now) {
                return Ok::<_, SettingsError>(Some(due));
            }
            let next = now.checked_add(INTERVAL);
            let path = &dirs.settings_db.path;
            if !path.exists() {
                return Ok(next);
            }
            let settings = SettingsDb::open_existing_with_lock_budget(path, open_budget()).await?;
            let records = settings.living_terminals().await?;
            let names = settings.board_names().await?;
            let notice = state().watch.check(
                &records,
                &names,
                dirs.board_sessions().path.as_std_path(),
                origin,
            );
            if let Some(notice) = notice {
                let settings = &settings;
                report(
                    settings,
                    notice.text(),
                    notice.several(),
                    log,
                    |config, heading, push| async move {
                        hylla_notify::notify_push_via(apns, &config, Some(settings), heading, &push)
                            .await
                            .is_ok()
                    },
                )
                .await;
            }
            Ok(next)
        }
    });
}

async fn declared(
    settings: &SettingsDb,
) -> Result<NotifyConfig, Box<dyn std::error::Error + Send + Sync>> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(hylla_config::NOTIFY_DEFAULTS_TOML)?);
    if let Some(row) = settings.setting_get(hylla_config::NOTIFY_ROW).await? {
        cascade.push(hylla_config::component_layer([(row.key, row.value)])?);
    }
    Ok(hylla_config::resolve_notify_config(&cascade)?)
}

async fn report<F: Future<Output = bool>>(
    settings: &SettingsDb,
    text: String,
    several: bool,
    mut log: impl FnMut(&str),
    send: impl FnOnce(NotifyConfig, NotifyHeading, QuestionSummary) -> F,
) {
    log(&text);
    let config = match declared(settings).await {
        Ok(NotifyConfig::Disabled) => return,
        Ok(config) => config,
        Err(_) => return log("Board outage: could not read notification settings"),
    };
    // Apple reads the payload: NotifyHeading keeps it fixed. Only ntfy and the log get
    // names. There is no card or single terminal to open, so there is no tap link.
    let heading = if several {
        NotifyHeading::BoardsLost
    } else {
        NotifyHeading::BoardLost
    };
    let Ok(push) = QuestionSummary::new(text, None) else {
        return;
    };
    if !send(config, heading, push).await {
        log("Board outage: push delivery failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_sink_still_logs_the_outage() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let mut log = Vec::new();
        report(
            &settings,
            "ashoka2 has had no board for 10 minutes".into(),
            false,
            |line| log.push(line.to_owned()),
            |_, _, _| async { panic!("no sink") },
        )
        .await;
        assert_eq!(log, ["ashoka2 has had no board for 10 minutes"]);
    }

    #[tokio::test]
    async fn declared_sink_gets_the_named_message_and_no_tap_target() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .setting_set(
                hylla_config::NOTIFY_ROW,
                &serde_json::json!({
                    "enabled":true,"kind":"ntfy","url":"https://example.invalid/notices",
                    "timeout_ms":5000,"connect_timeout_ms":1000
                }),
            )
            .await
            .expect("declare");
        for (text, several, expected) in [
            (
                "curie has had no board for 10 minutes",
                false,
                NotifyHeading::BoardLost,
            ),
            (
                "2 agents have had no board for 10 minutes: ashoka2, curie",
                true,
                NotifyHeading::BoardsLost,
            ),
        ] {
            let mut delivered = None;
            let mut log = Vec::new();
            report(
                &settings,
                text.into(),
                several,
                |line| log.push(line.to_owned()),
                |_, heading, push| {
                    delivered = Some((heading, push));
                    std::future::ready(true)
                },
            )
            .await;
            assert_eq!(log, [text]);
            let (heading, push) = delivered.expect("outage");
            assert_eq!(heading, expected);
            assert_eq!(push.title(), text);
            assert_eq!(push.link(), None);
        }
    }

    #[tokio::test]
    async fn host_wakes_do_not_shorten_the_two_minute_interval_or_create_settings() {
        use hylla_runtime::core_host::TestHost;
        use std::time::UNIX_EPOCH;
        static FORK: Mutex<()> = Mutex::new(());
        let root = tempfile::tempdir().expect("root");
        let dirs = DataDirs::of_terminal_sessions_socket(&root.path().join("sessions.sock"))
            .expect("data root");
        let path = dirs.settings_db.path.clone();
        let mut registry = CoreRegistry::new();
        register(&mut registry, dirs, &FORK, |_| panic!("no outage"));
        let mut host = TestHost::new(registry);
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        for (now, wake) in [(0, 120), (60, 120), (119, 120), (120, 240), (90, 210)] {
            assert_eq!(host.tick(at(now)).await.earliest_wake(), Some(at(wake)));
        }
        assert!(!path.exists());
    }
}

//! Delivery for the board watch, independent of the desktop and of every board server.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use hylla_config::login_shell::account_variables;
use hylla_config::{Cascade, DataDirs, EnvVarName, Layer, NotifyConfig};
use hylla_notify::apns::{ApnsEndpoints, ApnsSender, ApnsVars};
use hylla_notify::{NotifyError, NotifyHeading, NotifyReceipt, QuestionSummary};
use hylla_runtime::board_watch::{BoardWatch, Delivery};
use hylla_runtime::core_host::CoreRegistry;
use hylla_settings::{SettingsDb, SettingsError};

use crate::launch_ask::{TERM, open_budget};

const INTERVAL: Duration = Duration::from_secs(120);

// A handover clears the environment, including SHELL. Ask the account's login shell,
// holding the daemon's fork lock only across the one spawn, never while waiting for output.
struct ShellVars(&'static Mutex<()>);

impl ApnsVars for ShellVars {
    fn values(&self, names: [&EnvVarName; 3]) -> Result<[String; 3], NotifyError> {
        let account =
            hylla_config::account_from_passwd().map_err(|_| NotifyError::ApnsCredentialAbsent {
                var: names[0].as_str().to_owned(),
                looked_in: "the account (login shell unavailable)",
            })?;
        let missing = |name: &EnvVarName, looked_in| NotifyError::ApnsCredentialAbsent {
            var: name.as_str().to_owned(),
            looked_in,
        };
        let [team, key, path] = account_variables(&account, TERM, names, self.0)
            .ok_or_else(|| missing(names[0], "the login shell (no answer)"))?;
        let required =
            |value: Option<String>, name| value.ok_or_else(|| missing(name, "the login shell"));
        Ok([
            required(team, names[0])?,
            required(key, names[1])?,
            required(path, names[2])?,
        ])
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
            let scan = state().watch.check(
                records.as_deref(),
                &names,
                dirs.board_sessions().path.as_std_path(),
                origin,
            );
            for line in scan.lines {
                log(&line);
            }
            if let Some(notice) = scan.notice {
                let settings = &settings;
                // Each host piece has its own worker task. Await this one attempt here so
                // no second look overlaps it. Nothing holds the scheduler or state lock.
                let delivery = report(
                    settings,
                    notice.text(),
                    notice.several(),
                    log,
                    |config, heading, push| async move {
                        hylla_notify::notify_push_via(apns, &config, Some(settings), heading, &push)
                            .await
                    },
                )
                .await;
                let stopped = state().watch.finish(notice, delivery);
                if let Some(line) = stopped {
                    log(&line);
                }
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

// Do not format NotifyError: nested errors can include device identifiers and paths.
// A partial Apple batch counts even when another declared sink also failed.
fn failure(error: &NotifyError) -> (bool, String) {
    use NotifyError as E;
    let kind = match error {
        E::Sinks {
            delivered,
            failures,
        } => {
            let mut accepted = !delivered.is_empty();
            let mut kinds = Vec::new();
            for error in failures {
                let (some, kind) = failure(error);
                accepted |= some;
                kinds.push(kind);
            }
            return (accepted, kinds.join(", "));
        }
        E::Phones { total, failures } => {
            let kinds = failures
                .iter()
                .map(|phone| failure(&phone.error).1)
                .collect::<Vec<_>>();
            return (failures.len() < *total, kinds.join(", "));
        }
        E::EmptyTitle | E::MultiLineTitle => "invalid message",
        E::Token(_) | E::ApnsCredential(_) | E::ApnsCredentialAbsent { .. } => {
            "credentials unavailable"
        }
        E::ApnsKey { .. } => "signing key",
        E::Header { .. } => "invalid header",
        E::Client(_) => "client setup",
        E::Timeout { .. } => "timeout",
        E::Transport(_) => "transport",
        E::Rejected { .. } | E::ApnsRejected { .. } => "refused",
        E::NoDeviceStore | E::DeviceStore(_) => "device store",
        E::NoApnsDevice => "no registered phone",
    };
    (false, kind.into())
}

async fn report<F: Future<Output = Result<NotifyReceipt, NotifyError>>>(
    settings: &SettingsDb,
    text: String,
    several: bool,
    mut log: impl FnMut(&str),
    send: impl FnOnce(NotifyConfig, NotifyHeading, QuestionSummary) -> F,
) -> Delivery {
    log(&text);
    let config = match declared(settings).await {
        Ok(NotifyConfig::Disabled) => return Delivery::Disabled,
        Ok(config) => config,
        Err(_) => {
            log("Board outage: could not read notification settings");
            return Delivery::Failed;
        }
    };
    // Apple reads the payload: NotifyHeading keeps it fixed. Only ntfy and the log get
    // names. There is no card or single terminal to open, so there is no tap link.
    let heading = if several {
        NotifyHeading::BoardsLost
    } else {
        NotifyHeading::BoardLost
    };
    let result = match QuestionSummary::new(text, None) {
        Ok(push) => send(config, heading, push).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(NotifyReceipt::Sent { .. }) => Delivery::Accepted,
        Ok(NotifyReceipt::Disabled) => Delivery::Disabled,
        Err(error) => {
            let (accepted, kind) = failure(&error);
            if accepted {
                log(&format!("Board outage: partial delivery ({kind})"));
                Delivery::Accepted
            } else {
                log(&format!("Board outage: push failed ({kind})"));
                Delivery::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delivery_logs_only_the_kind_and_counts_partial_success() {
        use hylla_notify::{PhoneFailure, SinkReceipt};
        let settings = with_sink().await;
        let phone = |total| NotifyError::Phones {
            total,
            failures: vec![PhoneFailure {
                device_id: "not-for-logs".into(),
                error: NotifyError::Transport("not-for-logs".into()),
                token_dropped: false,
            }],
        };
        for (error, expected, line) in [
            (
                NotifyError::Transport("not-for-logs".into()),
                Delivery::Failed,
                "Board outage: push failed (transport)",
            ),
            (
                phone(1),
                Delivery::Failed,
                "Board outage: push failed (transport)",
            ),
            (
                phone(2),
                Delivery::Accepted,
                "Board outage: partial delivery (transport)",
            ),
            (
                NotifyError::Sinks {
                    delivered: vec![SinkReceipt::Ntfy { status: 200 }],
                    failures: vec![NotifyError::NoApnsDevice],
                },
                Delivery::Accepted,
                "Board outage: partial delivery (no registered phone)",
            ),
            (
                NotifyError::Sinks {
                    delivered: vec![],
                    failures: vec![NotifyError::Rejected { status: 403 }, phone(2)],
                },
                Delivery::Accepted,
                "Board outage: partial delivery (refused, transport)",
            ),
        ] {
            let mut log = Vec::new();
            let outcome = report(
                &settings,
                "outage".into(),
                false,
                |line| log.push(line.to_owned()),
                |_, _, _| async move { Err(error) },
            )
            .await;
            assert_eq!(outcome, expected);
            assert_eq!(log, ["outage", line]);
        }
    }

    #[tokio::test]
    async fn no_sink_still_logs_the_outage() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let mut log = Vec::new();
        let outcome = report(
            &settings,
            "ashoka2 has had no board for 10 minutes".into(),
            false,
            |line| log.push(line.to_owned()),
            |_, _, _| async { panic!("no sink") },
        )
        .await;
        assert_eq!(outcome, Delivery::Disabled);
        assert_eq!(log, ["ashoka2 has had no board for 10 minutes"]);
    }

    async fn with_sink() -> SettingsDb {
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
        settings
    }

    #[tokio::test]
    async fn declared_sink_gets_the_named_message_and_no_tap_target() {
        let settings = with_sink().await;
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
            let outcome = report(
                &settings,
                text.into(),
                several,
                |line| log.push(line.to_owned()),
                |_, heading, push| {
                    delivered = Some((heading, push));
                    std::future::ready(Ok(NotifyReceipt::Sent {
                        sinks: vec![hylla_notify::SinkReceipt::Ntfy { status: 200 }],
                    }))
                },
            )
            .await;
            assert_eq!(outcome, Delivery::Accepted);
            assert_eq!(log, [text]);
            let (heading, push) = delivered.expect("outage");
            assert_eq!(heading, expected);
            assert_eq!(push.title(), text);
            assert_eq!(push.link(), None);
        }
    }
}

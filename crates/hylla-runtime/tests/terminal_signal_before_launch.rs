//! A hangup the caller's watch heard before a launch listened stops that launch. The test sends a
//! real hangup, so it runs in a process of its own.
#![cfg(unix)]

use std::time::Duration;

use hylla_config::{Cascade, DATA_DIR_VAR, Layer, resolve_data_dirs};
use hylla_runtime::{
    GateProgram, LaunchAsk, LaunchCalls, LaunchStep, LaunchWho, RecordState, StopSignal,
    TerminalSignals, launch_agent,
};
use hylla_settings::SettingsDb;

mod real_wait {
    use super::*;

    /// A hangup that reached the caller's first watch before the launch made its own streams stops
    /// the launch at its first question: no record, no short id given, and the hangup's exit status.
    ///
    /// The type does not exist, so a red run stops at `Line` before any spawn. Only the step and
    /// the exit status tell red from green.
    ///
    /// Red: in `TerminalSignals::heard`, return `None`. The launch then stops at `Line`.
    /// Red: in `launch_watched`, change `seen: heard_before(),` to `seen: None,`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hangup_heard_before_the_launch_listened_stops_it_with_nothing_saved() {
        let temp = tempfile::tempdir().expect("tempdir");
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            temp.path().to_str().expect("utf8").to_owned(),
        ))));
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");

        let mut kept = TerminalSignals::watch().expect("the kept streams");
        let mut probe = TerminalSignals::watch().expect("the probe streams");
        // SAFETY: raise sends the signal to this process only, and both watches have taken it in.
        let sent = unsafe { libc::raise(libc::SIGHUP) };
        assert_eq!(sent, 0, "the hangup was sent");
        let heard = tokio::time::timeout(Duration::from_secs(5), probe.next()).await;
        assert_eq!(
            heard.ok(),
            Some(StopSignal::Hangup),
            "the probe heard the hangup"
        );

        let ask = LaunchAsk {
            artifact_id: None,
            settings: settings.clone(),
            dirs,
            who: LaunchWho::Type {
                name: "no-such-type".to_owned(),
                start_folder: temp.path().to_path_buf(),
                agent_name: None,
            },
            prompt: None,
            extra: Vec::new(),
            home: Some(temp.path().join("home")),
            program: GateProgram::new("/fixture/hylla").expect("an absolute program"),
            search_path: None,
            call: hylla_settings::LaunchCall::default(),
        };
        let calls = LaunchCalls {
            starting: Box::new(|_| {}),
            stopping: Box::new(|_| {}),
            heard_before: Box::new(|| kept.heard()),
        };
        let err = launch_agent(ask, calls).await.expect_err("hung up");
        assert_eq!(err.step, LaunchStep::Signals, "{err}");
        assert_eq!(err.record, RecordState::NoneSaved, "{err}");
        assert_eq!(err.exit_status(), 129, "{err}");
        let given = settings.agent_short_ids_given().await.expect("ids");
        assert!(given.is_empty(), "no short id was given");
    }
}

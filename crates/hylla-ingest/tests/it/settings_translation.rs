//! Declared settings cross the shared translation boundary without choosing new values.

use hylla_ingest::settings_translation::{server_candidate, session_bounds};

#[test]
fn candidate_and_bounds_preserve_independent_declarations() {
    let candidate = hylla_settings::LspCandidate {
        install_hint: Some("install-custom-server".into()),
        experimental_capabilities: Some(serde_json::json!({"customStatus": true})),
        private_home: true,
        ready_failures: vec![hylla_settings::LspReadyFailure {
            method: "custom/failure".into(),
            when: serde_json::json!({"failed": true}),
            message_pointer: Some("/reason".into()),
        }],
        workspace: Some(hylla_settings::LspWorkspace {
            linked_dirs: vec!["dependencies".into()],
            projects: Some(hylla_settings::LspProjects {
                locate: vec!["locate-project".into()],
                option: "/projects".into(),
            }),
            build_dir: Some("/build".into()),
            restart_on: vec!["project.toml".into()],
        }),
        send_process_id: false,
        initialization_options: Some(serde_json::json!({"custom": true})),
        missing_executable_patterns: vec![hylla_settings::LspMissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }],
        ready_signals: vec![hylla_settings::LspReadySignal {
            method: "custom/status".into(),
            when: serde_json::json!({"loaded": true}),
            mode: hylla_settings::LspReadyMode::Once,
        }],
        query_bounds: Some(hylla_settings::LspQueryBounds {
            call_timeout_ms: 123,
            query_deadline_ms: 456,
            ready_deadline_ms: Some(789),
            why: None,
        }),
        ..hylla_settings::LspCandidate::new("custom-server", vec!["--stdio".into()])
    };
    let translated = server_candidate(&candidate);
    assert_eq!(translated.command, "custom-server");
    assert_eq!(translated.args, ["--stdio"]);
    assert!(!translated.send_process_id);
    assert_eq!(
        translated.initialization_options,
        candidate.initialization_options
    );
    assert_eq!(
        translated.ready_signals[0].mode,
        hylla_ingest::ReadyMode::Once
    );
    assert_eq!(translated.missing_executable_patterns[0].prefix, "needed [");
    let own = translated.query_bounds.unwrap();
    assert_eq!(own.call_timeout.as_millis(), 123);
    assert_eq!(
        own.ready_deadline,
        Some(std::time::Duration::from_millis(789))
    );
    assert_eq!(
        translated.install_hint.as_deref(),
        Some("install-custom-server")
    );
    assert_eq!(
        translated.experimental_capabilities,
        candidate.experimental_capabilities
    );
    assert!(translated.private_home);
    assert_eq!(translated.ready_signals[0].method, "custom/status");
    assert_eq!(
        translated.ready_signals[0].when,
        serde_json::json!({"loaded": true})
    );
    assert_eq!(
        translated.ready_failures,
        vec![hylla_ingest::ReadyFailure {
            method: "custom/failure".into(),
            when: serde_json::json!({"failed": true}),
            message_pointer: Some("/reason".into()),
            mode: hylla_ingest::ReadyMode::Latest,
        }]
    );
    assert_eq!(
        translated.missing_executable_patterns[0].suffix,
        "] missing"
    );
    assert_eq!(translated.linked_dirs, ["dependencies"]);
    let projects = translated.projects.expect("projects");
    assert_eq!(projects.locate, ["locate-project"]);
    assert_eq!(projects.option, "/projects");
    assert_eq!(translated.build_dir.as_deref(), Some("/build"));
    assert_eq!(translated.restart_on, ["project.toml"]);
    assert_eq!(
        translated.query_bounds.unwrap().query_deadline.as_millis(),
        456
    );
    let bounds = hylla_settings::LspSessionBounds {
        initialize_timeout_ms: 101,
        call_timeout_ms: 202,
        rename_deadline_ms: 303,
        rename_retry_ms: 404,
        query_deadline_ms: 505,
        query_retry_ms: 606,
        ready_deadline_ms: 707,
        ready_retry_ms: 808,
        shutdown_timeout_ms: 909,
        exit_deadline_ms: 1010,
        exit_poll_ms: 1111,
    };
    let translated = session_bounds(&bounds);
    assert_eq!(
        [
            translated.initialize_timeout,
            translated.call_timeout,
            translated.rename_deadline,
            translated.rename_retry,
            translated.query_deadline,
            translated.query_retry,
            translated.ready_deadline,
            translated.ready_retry,
            translated.shutdown_timeout,
            translated.exit_deadline,
            translated.exit_poll
        ]
        .map(|value| value.as_millis()),
        [101, 202, 303, 404, 505, 606, 707, 808, 909, 1010, 1111],
    );
}

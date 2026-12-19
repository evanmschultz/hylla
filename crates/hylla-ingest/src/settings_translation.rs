//! Pure translation keeps every host on the same declared session configuration.

use crate::{
    MissingExecutablePattern, ProjectDiscovery, QueryBounds, ReadyFailure, ReadyMode, ReadySignal,
    ServerCandidate, SessionBounds,
};

/// Exhaustive mappings make new declaration fields a compile-time obligation.
pub fn server_candidate(declared: &hylla_settings::LspCandidate) -> ServerCandidate {
    let hylla_settings::LspCandidate {
        command,
        args,
        install_hint,
        initialization_options,
        send_process_id,
        experimental_capabilities,
        ready_signals,
        ready_failures,
        missing_executable_patterns,
        private_home,
        workspace,
        query_bounds,
    } = declared;
    ServerCandidate {
        #[cfg(any(test, feature = "test-doubles"))]
        peer: None,
        command: command.clone(),
        args: args.clone(),
        install_hint: install_hint.clone(),
        initialization_options: initialization_options.clone(),
        send_process_id: *send_process_id,
        experimental_capabilities: experimental_capabilities.clone(),
        ready_signals: ready_signals
            .iter()
            .map(|s| ReadySignal {
                method: s.method.clone(),
                when: s.when.clone(),
                mode: match s.mode {
                    hylla_settings::LspReadyMode::Latest => ReadyMode::Latest,
                    hylla_settings::LspReadyMode::Once => ReadyMode::Once,
                },
            })
            .collect(),
        ready_failures: ready_failures
            .iter()
            .map(|f| ReadyFailure {
                method: f.method.clone(),
                when: f.when.clone(),
                message_pointer: f.message_pointer.clone(),
                // Failure declarations describe state, not an event latch.
                mode: ReadyMode::Latest,
            })
            .collect(),
        missing_executable_patterns: missing_executable_patterns
            .iter()
            .map(|p| MissingExecutablePattern {
                prefix: p.prefix.clone(),
                suffix: p.suffix.clone(),
            })
            .collect(),
        private_home: *private_home,
        linked_dirs: workspace
            .as_ref()
            .map(|w| w.linked_dirs.clone())
            .unwrap_or_default(),
        projects: workspace
            .as_ref()
            .and_then(|w| w.projects.as_ref())
            .map(|p| ProjectDiscovery {
                locate: p.locate.clone(),
                option: p.option.clone(),
            }),
        build_dir: workspace.as_ref().and_then(|w| w.build_dir.clone()),
        restart_on: workspace
            .as_ref()
            .map(|w| w.restart_on.clone())
            .unwrap_or_default(),
        query_bounds: query_bounds.as_ref().map(|b| QueryBounds {
            call_timeout: std::time::Duration::from_millis(b.call_timeout_ms),
            query_deadline: std::time::Duration::from_millis(b.query_deadline_ms),
            ready_deadline: b.ready_deadline_ms.map(std::time::Duration::from_millis),
        }),
    }
}

/// Exhaustive timing conversion prevents a host from choosing different bounds.
pub fn session_bounds(declared: &hylla_settings::LspSessionBounds) -> SessionBounds {
    let hylla_settings::LspSessionBounds {
        initialize_timeout_ms,
        call_timeout_ms,
        rename_deadline_ms,
        rename_retry_ms,
        query_deadline_ms,
        query_retry_ms,
        ready_deadline_ms,
        ready_retry_ms,
        shutdown_timeout_ms,
        exit_deadline_ms,
        exit_poll_ms,
    } = *declared;
    let ms = std::time::Duration::from_millis;
    SessionBounds {
        initialize_timeout: ms(initialize_timeout_ms),
        call_timeout: ms(call_timeout_ms),
        rename_deadline: ms(rename_deadline_ms),
        rename_retry: ms(rename_retry_ms),
        query_deadline: ms(query_deadline_ms),
        query_retry: ms(query_retry_ms),
        ready_deadline: ms(ready_deadline_ms),
        ready_retry: ms(ready_retry_ms),
        shutdown_timeout: ms(shutdown_timeout_ms),
        exit_deadline: ms(exit_deadline_ms),
        exit_poll: ms(exit_poll_ms),
        // Candidate declarations replace these before configuration.
        process_id: None,
        initialization_options: None,
        experimental_capabilities: None,
        ready_failures: Vec::new(),
        ready_signals: Vec::new(),
        missing_executable_patterns: Vec::new(),
        diagnostic_failures: Vec::new(),
        hover_content_format: SessionBounds::default().hover_content_format,
        stderr_tail_bytes: SessionBounds::default().stderr_tail_bytes,
    }
}

//! Who may reach the desktop's terminals and launch agents. A session may call one of those
//! tools only when the board name it holds by its live lock is held, under that exact spelling,
//! by a starting, living or lost agent record whose type's limit keeps the tool. A session
//! started by hand has no such record, so it is refused whatever name it holds.
//!
//! The exact spelling counts, never an alias: the live lock covers only the name held, so a
//! serve that binds a new spelling of an agent's name must not borrow that agent's record.

use hylla_settings::{SettingsDb, SettingsError};

/// Whether a session may call a terminal tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalAuthority {
    /// A record of a type whose limit keeps the tool holds the session's name.
    Allowed,
    /// No such record holds it; the words say which link failed.
    Refused(String),
}

/// Whether the session that holds `held` by its live lock (`None`: it holds no board name) may
/// call `tool`.
///
/// # Errors
/// A failed read of the record, its type or its limit: who may use the tool is then unknown,
/// and the caller refuses.
pub async fn terminal_authority(
    settings: &SettingsDb,
    held: Option<&str>,
    tool: &str,
) -> Result<TerminalAuthority, SettingsError> {
    let refused = |why: String| Ok(TerminalAuthority::Refused(why));
    let Some(name) = held else {
        return refused(
            "this session holds no board name by its live lock, so no agent record of a type \
             holds this session's name"
                .to_owned(),
        );
    };
    let Some(record) = settings.agent_record_holding_name(name).await? else {
        return refused(format!(
            "no agent record of a type holds this session's name {name}: a session started by \
             hand has none"
        ));
    };
    let Some(agent_type) = settings.agent_type_get(&record.agent.type_id).await? else {
        return refused(format!(
            "the agent record {} that holds this session's name {name} names the agent type {}, \
             which is not stored",
            record.agent.short_id.as_str(),
            record.agent.type_id
        ));
    };
    let type_name = &agent_type.declaration.name;
    let limit_name = &agent_type.declaration.lagom_limit;
    let Some(limit) = settings.lagom_policy(limit_name).await? else {
        return refused(format!(
            "the agent type {type_name} of the record that holds this session's name {name} \
             names the limit {limit_name}, which is not declared"
        ));
    };
    if limit.keeps(tool) {
        Ok(TerminalAuthority::Allowed)
    } else {
        refused(format!(
            "the agent record that holds this session's name {name} is of the type {type_name}, \
             whose limit {limit_name} does not keep {tool}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use hylla_settings::{AgentHost, AgentState, NewAgentRecord, ShortId};

    use super::*;

    /// The board name the records in these checks hold.
    const AGENT: &str = "lead-a";
    /// A newer spelling of [`AGENT`] in the alias case.
    const NEWER: &str = "lead-b";
    const LIST: &str = "hylla_terminal_list";
    const CLOSE: &str = "hylla_terminal_close";
    const START: &str = "hylla_terminal_start";
    const LAUNCH: &str = "hylla_agent_launch";

    /// The shipped agent types, and the limit and type `lister`, which keep the list of
    /// terminals and nothing else, made from the shipped orch type.
    async fn seeded(settings: &SettingsDb) {
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped types");
        settings
            .lagom_policy_set(
                "lister",
                r#"{"lagom_policy":1,"default_presence":"drop","tools":{
                    "hylla_terminal_list":{"presence":"keep"}
                }}"#,
            )
            .await
            .expect("the lister limit");
        let mut declared = settings
            .agent_type_get_by_name("orch")
            .await
            .expect("a type read")
            .expect("the shipped orch type")
            .declaration;
        declared.name = "lister".to_owned();
        declared.lagom_limit = "lister".to_owned();
        // This store holds no start profile; the check reads none.
        declared.profile = String::new();
        settings
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("the lister type");
    }

    /// Saves a record of the stored type `type_name` under the short id `aaaaaa` that holds
    /// [`AGENT`], in `state`. Its host is claimed under `hosts`; a lost record's host is let go
    /// and the lost pass marks it, as a crash does.
    async fn holding(settings: &SettingsDb, type_name: &str, state: AgentState, hosts: &Path) {
        let type_id = settings
            .agent_type_get_by_name(type_name)
            .await
            .expect("a type read")
            .unwrap_or_else(|| panic!("the type {type_name} is stored"))
            .id;
        let host = AgentHost::claim(hosts).expect("a host");
        let short_id = ShortId::parse("aaaaaa").expect("a short id");
        settings
            .agent_record_save(&NewAgentRecord {
                short_id: short_id.clone(),
                name: AGENT.to_owned(),
                type_id,
                terminal: None,
                start_folder: "/agents/aaaaaa".into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: time::OffsetDateTime::now_utc(),
                host: host.mark(),
            })
            .await
            .expect("the record");
        if state != AgentState::Starting {
            settings
                .agent_record_mark_living(&short_id)
                .await
                .expect("living");
        }
        match state {
            AgentState::Ended => {
                settings
                    .agent_record_mark_ended(&short_id, time::OffsetDateTime::now_utc())
                    .await
                    .expect("ended");
            }
            AgentState::Lost => {
                drop(host);
                settings
                    .agent_records_lost_pass(hosts, None)
                    .await
                    .expect("the lost pass");
            }
            AgentState::Starting | AgentState::Living => {}
        }
        let stored = settings
            .agent_record_get(&short_id)
            .await
            .expect("a record read")
            .expect("the record");
        assert_eq!(stored.state, state, "control: the record's state");
    }

    /// It fails when a tool passes a name no starting, living or lost record of a type whose
    /// limit keeps that tool holds under that exact spelling, or refuses one such a record
    /// holds; when a newer spelling of an agent's name borrows its record; or when a refusal
    /// does not say which link failed.
    ///
    /// Red: in `terminal_authority`, look the record up under every spelling of the name.
    #[tokio::test]
    async fn only_the_exact_name_a_record_of_a_keeping_type_holds_passes() {
        const NO_RECORD: &str = "no agent record of a type holds this session's name";
        const DROPPED: &str = "does not keep";
        const ALL: [&str; 4] = [LIST, CLOSE, START, LAUNCH];
        // Each case: its name; the type and state of the record that holds [`AGENT`]; whether
        // [`AGENT`] is declared an older spelling of [`NEWER`]; the name the session holds;
        // the tools that pass; and the words each refusal carries.
        type Held = Option<(&'static str, AgentState)>;
        type Case = (
            &'static str,
            Held,
            bool,
            Option<&'static str>,
            &'static [&'static str],
            &'static str,
        );
        let cases: [Case; 12] = [
            (
                "a living orch",
                Some(("orch", AgentState::Living)),
                false,
                Some(AGENT),
                &ALL,
                "",
            ),
            (
                "a lost orch",
                Some(("orch", AgentState::Lost)),
                false,
                Some(AGENT),
                &ALL,
                "",
            ),
            (
                "a starting orch",
                Some(("orch", AgentState::Starting)),
                false,
                Some(AGENT),
                &ALL,
                "",
            ),
            (
                "an ended orch",
                Some(("orch", AgentState::Ended)),
                false,
                Some(AGENT),
                &[],
                NO_RECORD,
            ),
            ("started by hand", None, false, Some(AGENT), &[], NO_RECORD),
            (
                "no board name",
                Some(("orch", AgentState::Living)),
                false,
                None,
                &[],
                NO_RECORD,
            ),
            (
                "another name",
                Some(("orch", AgentState::Living)),
                false,
                Some(NEWER),
                &[],
                NO_RECORD,
            ),
            (
                "a newer spelling of the orch's name",
                Some(("orch", AgentState::Living)),
                true,
                Some(NEWER),
                &[],
                NO_RECORD,
            ),
            (
                "the orch's own name under an alias",
                Some(("orch", AgentState::Living)),
                true,
                Some(AGENT),
                &ALL,
                "",
            ),
            (
                "a living builder",
                Some(("builder", AgentState::Living)),
                false,
                Some(AGENT),
                &[],
                DROPPED,
            ),
            (
                "a living lister",
                Some(("lister", AgentState::Living)),
                false,
                Some(AGENT),
                &[LIST],
                DROPPED,
            ),
            (
                "a lister under another name",
                Some(("lister", AgentState::Living)),
                false,
                Some(NEWER),
                &[],
                NO_RECORD,
            ),
        ];
        for (case, held, alias, name, passes, words) in cases {
            let dir = tempfile::tempdir().expect("hosts");
            let settings = SettingsDb::open_in_memory().await.expect("settings");
            seeded(&settings).await;
            if let Some((type_name, state)) = held {
                holding(&settings, type_name, state, &dir.path().join("hosts")).await;
            }
            if alias {
                settings
                    .setting_set(
                        hylla_settings::BOARD_ALIASES_KEY,
                        &serde_json::json!({ "aliases": { AGENT: NEWER } }),
                    )
                    .await
                    .expect("the alias");
                let names = settings.board_names().await.expect("the names");
                assert!(
                    names.all_names_of(NEWER).iter().any(|n| n == AGENT),
                    "{case}: control: {AGENT} is a spelling of {NEWER}"
                );
            }
            for tool in ALL {
                let got = terminal_authority(&settings, name, tool)
                    .await
                    .unwrap_or_else(|e| panic!("{case}, {tool}: {e}"));
                if passes.contains(&tool) {
                    assert_eq!(got, TerminalAuthority::Allowed, "{case}, {tool}");
                } else {
                    match got {
                        TerminalAuthority::Refused(why) => {
                            assert!(why.contains(words), "{case}, {tool}: {why}");
                        }
                        TerminalAuthority::Allowed => panic!("{case}, {tool}: allowed"),
                    }
                }
            }
        }
    }

    /// It fails when a store that cannot read the record reads as a refusal rather than a
    /// failure.
    ///
    /// Red: in `terminal_authority`, turn a failed record read into `Refused`.
    #[tokio::test]
    async fn a_record_that_cannot_be_read_is_a_failure_not_a_refusal() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db"))
            .expect("a UTF-8 path");
        let settings = SettingsDb::open(&path).await.expect("settings");
        seeded(&settings).await;
        holding(
            &settings,
            "orch",
            AgentState::Living,
            &dir.path().join("hosts"),
        )
        .await;
        assert_eq!(
            terminal_authority(&settings, Some(AGENT), LAUNCH)
                .await
                .expect("control: the record reads"),
            TerminalAuthority::Allowed
        );
        rusqlite::Connection::open(path.as_std_path())
            .expect("a plain connection")
            .execute(
                "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
                [],
            )
            .expect("a word written around the store");
        let err = terminal_authority(&settings, Some(AGENT), LAUNCH)
            .await
            .expect_err("the record cannot be read");
        assert!(
            matches!(err, SettingsError::UnknownAgentState { .. }),
            "{err:?}"
        );
    }
}

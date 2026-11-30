//! One launch's edited call saved as stored rows: the whole call as a new start profile, the
//! edited words of one component as a new start component, or both, in the rows of the
//! project the launch runs in or in the user's rows.
//!
//! Every save is create-only: a name a row already holds is refused unless the ask says to
//! replace it. The rows are written in one `IMMEDIATE` transaction with the read of the line
//! they come from, and each meets every rule a row written by hand meets, so a refused save
//! writes nothing.

use std::collections::{BTreeMap, BTreeSet};

use super::project::{
    project_profiles_naming, put_project_component, put_project_profile, repo_profiles_naming,
};
use super::{
    RowHome, StartEntry, StartProfile, StartRowsError, StartScope, StartWord, USER_SCOPE,
    check_component, check_naming_profile, check_naming_profile_in, check_profile,
    check_profile_in, check_project_profiles_reading, component_present, edited, found_component,
    found_profile, insert_component, insert_profile, profile_names, profile_present,
    profile_with_words_in, profiles_naming, replace_component, replace_profile, screen_names,
    set_profile_model, type_and_profile,
};
use crate::agent_types::{AgentTypeKey, agent_types_naming_profile};
use crate::db::{Transaction, TransactionBehavior};
use crate::launch_call::{CallSaveError, CallSaved, LineEdits, SaveAsk, SavedRow};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::{AgentTypeStartLineError, ProfileName, SettingsDb, SettingsError, util};

impl SettingsDb {
    /// Saves what `save` asks of one launch's edited call in the user's rows, as
    /// [`Self::agent_type_call_save_in`] saves it for a launch in no project.
    ///
    /// # Errors
    /// As [`Self::agent_type_call_save_in`].
    pub async fn agent_type_call_save(
        &self,
        key: AgentTypeKey<'_>,
        profile: Option<&ProfileName>,
        edits: &LineEdits,
        save: &SaveAsk,
    ) -> Result<CallSaved, AgentTypeStartLineError> {
        self.agent_type_call_save_in(&USER_SCOPE, key, profile, edits, save)
            .await
    }

    /// Saves what `save` asks of one launch's edited call: the line the agent type `key` makes
    /// from the start profile `profile`, else the type's own, with `edits` applied, as
    /// [`Self::agent_type_start_line_in`] reads it in `scope`.
    ///
    /// The rows go in the rows of the project of `scope`; with `save.user`, or in no project,
    /// in the user's rows. Each `--save-component` saves the words that stand at its place, a
    /// place of the profile as read counted from one, with every `--use` and `--word` there
    /// applied. A `--save-profile` first saves a new component `<profile>-<component>` for each
    /// place whose words a `--word` gave and no `--save-component` saved, then saves the
    /// profile: the edited before text, the edited places in launch order, each naming the
    /// component this save wrote for it, and as its default model the edits' model, else the
    /// read profile's. Every row is create-only; with `save.replace` a taken name is replaced
    /// instead. A project's save counts a name taken when the project, the repository file or
    /// the user's rows hold it, since its row would stand in their place; it never changes the
    /// repository file or the user's rows.
    ///
    /// # Errors
    /// As [`Self::agent_type_start_line_in`] for the read; inside
    /// [`AgentTypeStartLineError::Line`]: [`StartRowsError::Save`] with
    /// [`CallSaveError::Taken`] or, for a profile of the user's rows that agent types start
    /// with, [`CallSaveError::NamedByTypes`] when a name is taken and `save.replace` is not
    /// set, [`CallSaveError::NoPlace`] or [`CallSaveError::PlaceDropped`] for a place the
    /// edited line does not keep, [`CallSaveError::NameTwice`] when two saves would write one
    /// name with other words; every refusal a hand-written component or profile meets, a
    /// replaced component breaking another profile that reads it: for a project's save, any
    /// profile that project reads, of its own rows, the repository file or the user's rows; for
    /// a save in the user's rows, a profile of the user's rows or of a project that reads the
    /// user's component. A
    /// profile saved in the user's rows may name only components of the user's rows. Nothing
    /// is written then.
    pub async fn agent_type_call_save_in(
        &self,
        scope: &StartScope,
        key: AgentTypeKey<'_>,
        profile: Option<&ProfileName>,
        edits: &LineEdits,
        save: &SaveAsk,
    ) -> Result<CallSaved, AgentTypeStartLineError> {
        let now = util::now_rfc3339()?;
        let (given, edits, save, scope) =
            (profile.cloned(), edits.clone(), save.clone(), scope.clone());
        let (by_id, asked) = match key {
            AgentTypeKey::Id(id) => (true, id.to_owned()),
            AgentTypeKey::Name(name) => (false, name.to_owned()),
        };
        self.conn()
            .with_conn(move |conn| -> Result<_, AgentTypeStartLineError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let key = if by_id {
                    AgentTypeKey::Id(&asked)
                } else {
                    AgentTypeKey::Name(&asked)
                };
                let (_, name, _) = type_and_profile(&tx, &scope, key, given)?;
                let (read, words, _) = profile_with_words_in(&tx, &scope, &name)?;
                let line = edited::edited(&tx, &scope, &read, &words, &edits)?;
                let plan = planned(&read, &line, &save)?;
                let model = edits.model.as_deref().unwrap_or(read.model.as_str());
                let saved = match scope.project_key().filter(|_| !save.user) {
                    Some(project) => {
                        save_project_rows(&tx, &scope, project, &line, &plan, model, &save, &now)?
                    }
                    None => save_rows(&tx, &line, &plan, model, &save, &now)?,
                };
                commit_with_lock_retry(tx)?;
                Ok(saved)
            })
            .await
    }
}

/// The rows a save writes, before any is checked against the store: each component's name and
/// words, in the order written, and the profile's name and places when one is asked for.
struct Plan<'a> {
    writes: Vec<(ProfileName, Vec<StartWord>)>,
    profile: Option<(&'a ProfileName, Vec<StartEntry>)>,
}

/// The rows `save` asks for from `line`, the edited line of `read`.
fn planned<'a>(
    read: &StartProfile,
    line: &edited::EditedLine,
    save: &'a SaveAsk,
) -> Result<Plan<'a>, StartRowsError> {
    let places = read.components.len();
    let mut writes: Vec<(ProfileName, Vec<StartWord>)> = Vec::new();
    let mut saved_at: BTreeMap<usize, ProfileName> = BTreeMap::new();
    for (place, name) in &save.components {
        if !(1..=places).contains(place) {
            return Err(CallSaveError::NoPlace {
                place: *place,
                places,
            }
            .into());
        }
        let Some((at, stands)) = line.at_stored(*place) else {
            return Err(CallSaveError::PlaceDropped { place: *place }.into());
        };
        add_write(&mut writes, name, &stands.words)?;
        saved_at.entry(at).or_insert_with(|| name.clone());
    }
    if let Some(profile) = &save.profile {
        for (at, stands) in line.places.iter().enumerate() {
            if !stands.words_given() || saved_at.contains_key(&at) {
                continue;
            }
            let joined = format!("{}-{}", profile.as_str(), stands.component.as_str());
            let name = ProfileName::parse(&joined).map_err(|_| {
                SettingsError::CorruptRow(format!(
                    "the start component name {joined:?} made from two row names is blank"
                ))
            })?;
            add_write(&mut writes, &name, &stands.words)?;
            saved_at.insert(at, name);
        }
    }
    screen_names(writes.iter().map(|(name, _)| name))?;
    let profile = save.profile.as_ref().map(|profile| {
        let entries: Vec<StartEntry> = line
            .places
            .iter()
            .enumerate()
            .map(|(at, stands)| StartEntry {
                component: saved_at
                    .get(&at)
                    .cloned()
                    .unwrap_or_else(|| stands.component.clone()),
                optional: stands.optional,
            })
            .collect();
        (profile, entries)
    });
    if let Some((profile, entries)) = &profile {
        screen_names(profile_names(profile, entries))?;
    }
    Ok(Plan { writes, profile })
}

/// Writes `plan` in the user's rows, in the caller's transaction. `model` is the saved
/// profile's default model.
fn save_rows(
    tx: &Transaction,
    line: &edited::EditedLine,
    plan: &Plan<'_>,
    model: &str,
    save: &SaveAsk,
    now: &str,
) -> Result<CallSaved, StartRowsError> {
    let profile_taken = match &plan.profile {
        Some((profile, _)) => {
            let taken = profile_present(tx, profile)?;
            if taken && !save.replace {
                return Err(taken_profile(tx, profile, RowHome::User)?.into());
            }
            taken
        }
        None => false,
    };
    let mut saved = CallSaved::default();
    for (name, words) in &plan.writes {
        let taken = component_present(tx, name)?;
        if taken && !save.replace {
            return Err(CallSaveError::Taken {
                row: "component",
                name: name.clone(),
                home: RowHome::User,
            }
            .into());
        }
        check_component(name, words)?;
        if taken {
            for (naming, before, named) in profiles_naming(tx, name)? {
                // The profile this save replaces is checked whole once it is written.
                if profile_taken && plan.profile.as_ref().is_some_and(|(p, _)| **p == naming) {
                    continue;
                }
                check_naming_profile(tx, name, Some(words), naming, &before, &named)?;
            }
            check_project_profiles_reading(tx, name, Some(words))?;
            replace_component(tx, name, words, now.to_owned())?;
        } else {
            insert_component(tx, name, words, now.to_owned())?;
        }
        saved.components.push(SavedRow {
            name: name.clone(),
            replaced: taken,
            project: None,
        });
    }
    if let Some((profile, entries)) = &plan.profile {
        check_profile(tx, profile, &line.before, entries)?;
        let before = line.before.clone();
        if profile_taken {
            replace_profile(tx, profile, before, entries, now.to_owned())?;
        } else {
            insert_profile(tx, profile, before, entries, now.to_owned())?;
        }
        set_profile_model(tx, profile, model.to_owned(), now.to_owned())?;
        saved.profile = Some(SavedRow {
            name: (*profile).clone(),
            replaced: profile_taken,
            project: None,
        });
    }
    Ok(saved)
}

/// Writes `plan` in the rows of the project `project`, in the caller's transaction. A name
/// is taken when `scope` finds a row of it anywhere. Each row is checked as `scope` reads it,
/// so the saved profile may name a component of the project, the repository file or the
/// user's rows.
#[allow(clippy::too_many_arguments)]
fn save_project_rows(
    tx: &Transaction,
    scope: &StartScope,
    project: &str,
    line: &edited::EditedLine,
    plan: &Plan<'_>,
    model: &str,
    save: &SaveAsk,
    now: &str,
) -> Result<CallSaved, StartRowsError> {
    let profile_held = match &plan.profile {
        Some((profile, _)) => {
            let held = found_profile(tx, scope, profile)?.map(|(_, home)| home);
            if let (Some(home), false) = (held, save.replace) {
                return Err(taken_profile(tx, profile, home)?.into());
            }
            held.is_some()
        }
        None => false,
    };
    let mut saved = CallSaved::default();
    for (name, words) in &plan.writes {
        let held = found_component(tx, scope, name)?.map(|found| found.home);
        if let (Some(home), false) = (held, save.replace) {
            return Err(CallSaveError::Taken {
                row: "component",
                name: name.clone(),
                home,
            }
            .into());
        }
        check_component(name, words)?;
        if held.is_some() {
            let written = plan.profile.as_ref().map(|(profile, _)| *profile);
            check_profiles_reading(tx, scope, project, name, words, written)?;
        }
        put_project_component(tx, project, name, words, now.to_owned())?;
        saved.components.push(SavedRow {
            name: name.clone(),
            replaced: held.is_some(),
            project: Some(project.to_owned()),
        });
    }
    if let Some((profile, entries)) = &plan.profile {
        check_profile_in(tx, scope, profile, &line.before, entries)?;
        put_project_profile(
            tx,
            project,
            profile,
            line.before.clone(),
            entries,
            model.to_owned(),
            now.to_owned(),
        )?;
        saved.profile = Some(SavedRow {
            name: (*profile).clone(),
            replaced: profile_held,
            project: Some(project.to_owned()),
        });
    }
    Ok(saved)
}

/// Checks every profile the project `project` of `scope` reads that names `component`, with
/// `words` in place of the row `scope` finds now: a new row of the project stands under each of
/// them, whether it is the project's own, the repository file's or the user's. Each profile is
/// taken as `scope` finds its name, so one another home stands over in this project is checked
/// as that home holds it. `written` is the profile the save writes, checked whole once written.
fn check_profiles_reading(
    tx: &Transaction,
    scope: &StartScope,
    project: &str,
    component: &ProfileName,
    words: &[StartWord],
    written: Option<&ProfileName>,
) -> Result<(), StartRowsError> {
    let mut names: BTreeSet<ProfileName> = project_profiles_naming(tx, project, component)?
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    names.extend(repo_profiles_naming(scope, component));
    names.extend(
        profiles_naming(tx, component)?
            .into_iter()
            .map(|(name, _, _)| name),
    );
    for naming in names {
        if written == Some(&naming) {
            continue;
        }
        let Some((profile, _)) = found_profile(tx, scope, &naming)? else {
            continue;
        };
        if !profile.components.iter().any(|e| &e.component == component) {
            continue;
        }
        check_naming_profile_in(
            tx,
            scope,
            component,
            Some(words),
            naming,
            &profile.before,
            &profile.components,
        )?;
    }
    Ok(())
}

/// The refusal of a save of the profile `profile`, which `home` already holds: the agent types
/// that start with it when it is of the user's rows and any does, else taken.
fn taken_profile(
    tx: &Transaction,
    profile: &ProfileName,
    home: RowHome,
) -> Result<CallSaveError, SettingsError> {
    let types = if home == RowHome::User {
        agent_types_naming_profile(tx, profile.as_str())?
    } else {
        Vec::new()
    };
    let name = profile.clone();
    Ok(if types.is_empty() {
        CallSaveError::Taken {
            row: "profile",
            name,
            home,
        }
    } else {
        CallSaveError::NamedByTypes { name, types }
    })
}

/// Adds the write of component `name` with `words`, once: a second write of one name with
/// the same words is the same write, and with other words is refused.
fn add_write(
    writes: &mut Vec<(ProfileName, Vec<StartWord>)>,
    name: &ProfileName,
    words: &[StartWord],
) -> Result<(), CallSaveError> {
    match writes.iter().find(|(taken, _)| taken == name) {
        Some((_, same)) if same.as_slice() == words => Ok(()),
        Some(_) => Err(CallSaveError::NameTwice { name: name.clone() }),
        None => {
            writes.push((name.clone(), words.to_vec()));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StartPart;
    use crate::launch_call::{CallSave, LaunchCall};
    use crate::launcher_arguments::Values;

    const BOARD: &str = "/b/board.json";

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    /// A store with the shipped start rows and agent types; the builder starts with
    /// `claude-code`, whose place 6 is `claude-permission-mode`.
    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        db
    }

    /// The values of a fill that gives no model, so the line's model comes from the edits or
    /// the profile.
    fn values() -> Values<'static> {
        Values {
            name: Some("ana"),
            board_config: Some(BOARD),
            ..Values::default()
        }
    }

    fn edits_of(call: &LaunchCall) -> LineEdits {
        call.edits().expect("the call reads")
    }

    fn ask(save: CallSave) -> SaveAsk {
        save.read().expect("the save reads")
    }

    /// A call that gives place 6's second word, unsets one before name and names a model.
    fn plan_call() -> LaunchCall {
        LaunchCall {
            model: Some("claude-made-up-1".to_owned()),
            words: vec!["6.2=plan".to_owned()],
            unset: vec!["CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_owned()],
            ..LaunchCall::default()
        }
    }

    async fn save(
        db: &SettingsDb,
        call: &LaunchCall,
        save: CallSave,
    ) -> Result<CallSaved, AgentTypeStartLineError> {
        db.agent_type_call_save(
            AgentTypeKey::Name("builder"),
            None,
            &edits_of(call),
            &ask(save),
        )
        .await
    }

    /// The texts of the builder's line from `profile` with `edits`.
    async fn texts(db: &SettingsDb, profile: Option<&str>, edits: &LineEdits) -> Vec<String> {
        let profile = profile.map(name);
        db.agent_type_start_line_with(
            AgentTypeKey::Name("builder"),
            &values(),
            profile.as_ref(),
            edits,
        )
        .await
        .expect("the line fills")
        .words
        .into_iter()
        .map(|word| word.text)
        .collect()
    }

    fn refusal(err: &AgentTypeStartLineError) -> Option<&CallSaveError> {
        match err {
            AgentTypeStartLineError::Line(inner) => match &**inner {
                StartRowsError::Save(save) => Some(save),
                _ => None,
            },
            _ => None,
        }
    }

    /// `--save-profile` saves the whole edited call: a new component
    /// `<profile>-<component>` for the place whose words were given, then a profile with the
    /// edited before text, that component at its place and the call's model. The saved profile
    /// with no edits makes the line the call made; the profile it was read from is unchanged.
    ///
    /// Red: in `save_rows`, drop `saved_at.insert(at, name);` in the profile's loop, and the
    /// profile names the stored `claude-permission-mode`.
    #[tokio::test]
    async fn a_saved_profile_makes_the_edited_line() {
        let db = seeded().await;
        let call = plan_call();
        let edited = texts(&db, None, &edits_of(&call)).await;
        let before = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("read");

        let saved = save(
            &db,
            &call,
            CallSave {
                profile: Some("mine".to_owned()),
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        assert_eq!(
            saved.lines(),
            [
                "saved start component \"mine-claude-permission-mode\" in the user's rows",
                "saved start profile \"mine\" in the user's rows",
            ]
        );
        let component = db
            .start_component_get(&name("mine-claude-permission-mode"))
            .await
            .expect("the new component");
        assert_eq!(
            component.words,
            [
                vec![StartPart::Text("--permission-mode".to_owned())],
                vec![StartPart::Text("plan".to_owned())],
            ]
        );
        let profile = db
            .start_profile_get(&name("mine"))
            .await
            .expect("the profile");
        assert_eq!(profile.model, "claude-made-up-1");
        assert!(!profile.before.contains("CLAUDE_CODE_AUTO_COMPACT_WINDOW"));
        let named: Vec<&str> = profile
            .components
            .iter()
            .map(|entry| entry.component.as_str())
            .collect();
        assert_eq!(named[5], "mine-claude-permission-mode");
        assert_eq!(named.len(), before.components.len());
        assert_eq!(
            texts(&db, Some("mine"), &LineEdits::default()).await,
            edited
        );
        let after = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("read");
        assert_eq!(after, before, "the profile read is unchanged");
    }

    /// `--save-component` saves the words at its place after the call's `--use` and
    /// `--word`, and saves no profile. With `--save-profile` too, the profile names the
    /// component saved for that place, and no `<profile>-<component>` is made for it.
    ///
    /// Red: in `save_rows`, drop `|| saved_at.contains_key(&at)`, and a
    /// `mine-claude-permission-mode` is saved too.
    #[tokio::test]
    async fn a_saved_component_holds_its_places_edited_words() {
        let db = seeded().await;
        let call = plan_call();
        let saved = save(
            &db,
            &call,
            CallSave {
                components: vec!["6:plan-mode".to_owned()],
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        assert_eq!(
            saved.lines(),
            ["saved start component \"plan-mode\" in the user's rows"]
        );
        assert!(saved.profile.is_none());
        let words = db
            .start_component_get(&name("plan-mode"))
            .await
            .expect("the component")
            .words;
        assert_eq!(words[1], vec![StartPart::Text("plan".to_owned())]);
        let listed = db.start_profile_list(None).await.expect("list");
        assert!(listed.items.iter().all(|p| p.name.as_str() != "mine"));

        let both = save(
            &db,
            &call,
            CallSave {
                profile: Some("mine".to_owned()),
                components: vec!["6:plan-two".to_owned()],
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        assert_eq!(
            both.lines(),
            [
                "saved start component \"plan-two\" in the user's rows",
                "saved start profile \"mine\" in the user's rows"
            ]
        );
        let profile = db.start_profile_get(&name("mine")).await.expect("profile");
        assert_eq!(profile.components[5].component, name("plan-two"));
    }

    /// A taken name is refused and nothing is written; `--replace` replaces it. A profile an
    /// agent type starts with is refused naming the type, and with `--replace` the type starts
    /// with the saved line.
    ///
    /// Red: in `save_rows`, change `if taken && !save.replace` for the component to
    /// `if false`.
    #[tokio::test]
    async fn a_taken_name_is_replaced_only_when_asked() {
        let db = seeded().await;
        let mine = || CallSave {
            profile: Some("mine".to_owned()),
            ..CallSave::default()
        };
        save(&db, &plan_call(), mine())
            .await
            .expect("the first save");
        let other = LaunchCall {
            words: vec!["6.2=default".to_owned()],
            ..LaunchCall::default()
        };
        let refused = save(&db, &other, mine()).await.expect_err("taken");
        assert!(
            matches!(
                refusal(&refused),
                Some(CallSaveError::Taken { row: "profile", name, home: RowHome::User }) if name.as_str() == "mine"
            ),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("--replace"), "{refused}");
        let component = CallSave {
            components: vec!["6:mine-claude-permission-mode".to_owned()],
            ..CallSave::default()
        };
        let refused = save(&db, &other, component).await.expect_err("taken");
        assert!(
            matches!(
                refusal(&refused),
                Some(CallSaveError::Taken {
                    row: "component",
                    ..
                })
            ),
            "{refused:?}"
        );
        let kept = db
            .start_component_get(&name("mine-claude-permission-mode"))
            .await
            .expect("kept");
        assert_eq!(kept.words[1], vec![StartPart::Text("plan".to_owned())]);

        let replaced = save(
            &db,
            &other,
            CallSave {
                replace: true,
                ..mine()
            },
        )
        .await
        .expect("the replace");
        assert_eq!(
            replaced.lines(),
            [
                "replaced start component \"mine-claude-permission-mode\" in the user's rows",
                "replaced start profile \"mine\" in the user's rows",
            ]
        );
        let profile = db.start_profile_get(&name("mine")).await.expect("profile");
        assert_eq!(
            profile.model, "",
            "the replace takes the read profile's model"
        );

        let own = CallSave {
            profile: Some("claude-code".to_owned()),
            ..CallSave::default()
        };
        let refused = save(&db, &plan_call(), own.clone())
            .await
            .expect_err("a type starts with it");
        assert!(
            matches!(
                refusal(&refused),
                Some(CallSaveError::NamedByTypes { types, .. }) if types.iter().any(|t| t == "builder")
            ),
            "{refused:?}"
        );
        let edited = texts(&db, None, &edits_of(&plan_call())).await;
        save(
            &db,
            &plan_call(),
            CallSave {
                replace: true,
                ..own
            },
        )
        .await
        .expect("the replace");
        assert_eq!(texts(&db, None, &LineEdits::default()).await, edited);
    }

    /// `--save-component` at a place the profile lacks, or one `--drop` takes out, is
    /// refused and writes nothing.
    ///
    /// Red: in `save_rows`, drop the `NoPlace` check.
    #[tokio::test]
    async fn a_save_at_a_place_the_line_does_not_keep_is_refused() {
        let db = seeded().await;
        let dropped = LaunchCall {
            drops: vec!["6".to_owned()],
            ..LaunchCall::default()
        };
        for (place, want) in [
            ("6", "which --drop takes out"),
            ("9", "the start profile has 8"),
        ] {
            let refused = save(
                &db,
                &dropped,
                CallSave {
                    components: vec![format!("{place}:x")],
                    ..CallSave::default()
                },
            )
            .await
            .expect_err(place);
            assert!(refused.to_string().contains(want), "{refused}");
        }
        let listed = db.start_component_list(None).await.expect("list");
        assert!(listed.items.iter().all(|c| c.name.as_str() != "x"));
    }
}

//! Settings ready: the shipped agent types and start rows seeded into the settings store before
//! a launch, a serve or a workflow run reads one.
//!
//! The store's open writes nothing, since read-only tools, tests and checks open the file too.
//! So each host that reads these rows calls [`settings_ready()`] first, and this is the one place
//! that says what a ready store holds. Each seed keeps the conffile rule: a row the user edited
//! is kept, a shipped row the user deleted stays deleted, and a seed that finds every row as it
//! ships writes nothing.

use hylla_settings::{
    SettingsDb, SettingsError, ShippedSeedReport, StartRowsSeed, kept_edit_warning,
};

/// What making the settings store ready did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsReady {
    /// The seed of the shipped agent types.
    pub agent_types: ShippedSeedReport,
    /// The seed of the shipped start components and start profiles.
    pub start_rows: StartRowsSeed,
}

impl SettingsReady {
    /// The lines a host logs at WARN: one for each shipped row the user's edit kept, then one
    /// when the user's own start rows held the start-row seed back.
    pub fn warnings(&self) -> Vec<String> {
        let kept = self
            .agent_types
            .edited_kept
            .iter()
            .chain(&self.start_rows.report.edited_kept)
            .map(|row| kept_edit_warning(row));
        let held = self.start_rows.held_back.iter().map(|held| held.warning());
        kept.chain(held).collect()
    }
}

/// Why the settings store could not be made ready.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadyError {
    /// The shipped agent types could not be seeded.
    #[error("seed the shipped agent types")]
    AgentTypes(#[source] SettingsError),
    /// The shipped start components and start profiles could not be seeded.
    #[error("seed the shipped start components and start profiles")]
    StartRows(#[source] SettingsError),
}

/// Seeds the shipped agent types, then the shipped start rows, into `settings`. It may run any
/// number of times: a store already ready is read and left as it is.
///
/// # Errors
/// [`ReadyError::AgentTypes`] or [`ReadyError::StartRows`] with the store's refusal, as
/// [`SettingsDb::seed_default_agent_types`] and [`SettingsDb::seed_default_start_rows`] give it.
/// A start-row seed the user's own rows hold back is no error: it is in
/// [`StartRowsSeed::held_back`].
pub async fn settings_ready(settings: &SettingsDb) -> Result<SettingsReady, ReadyError> {
    let agent_types = settings
        .seed_default_agent_types()
        .await
        .map_err(ReadyError::AgentTypes)?;
    let start_rows = settings
        .seed_default_start_rows()
        .await
        .map_err(ReadyError::StartRows)?;
    Ok(SettingsReady {
        agent_types,
        start_rows,
    })
}

#[cfg(test)]
mod tests {
    use hylla_settings::SettingsDb;

    use super::settings_ready;

    /// A store no host has seeded gets the shipped rows at the first call, and a second call
    /// writes nothing and finds nothing to warn of.
    ///
    /// Red: in `settings_ready`, drop the start-row seed, and the first call writes no start row.
    #[tokio::test]
    async fn a_second_call_finds_the_store_ready_and_writes_nothing() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let first = settings_ready(&settings).await.expect("the first call");
        assert!(first.agent_types.written() > 0, "{first:?}");
        assert!(first.start_rows.report.written() > 0, "{first:?}");
        assert!(first.start_rows.held_back.is_none(), "{first:?}");
        let types = settings.agent_type_list(None).await.expect("the types");
        assert!(
            types.items.iter().any(|t| t.declaration.name == "builder"),
            "{types:?}"
        );
        let again = settings_ready(&settings).await.expect("the second call");
        assert_eq!(again, super::SettingsReady::default());
        assert!(again.warnings().is_empty());
    }

    /// A store a host seeded before, as `hylla serve` seeded it, is left as it is, in either
    /// order of the two seeds.
    ///
    /// Red: in `settings_ready`, push a key into `agent_types.inserted` before it answers, and
    /// the call reports a write on a store that was ready.
    #[tokio::test]
    async fn a_store_seeded_before_is_left_as_it_is() {
        for types_first in [true, false] {
            let settings = SettingsDb::open_in_memory().await.expect("settings");
            if types_first {
                settings.seed_default_agent_types().await.expect("types");
                settings.seed_default_start_rows().await.expect("rows");
            } else {
                settings.seed_default_start_rows().await.expect("rows");
                settings.seed_default_agent_types().await.expect("types");
            }
            let ready = settings_ready(&settings).await.expect("the call");
            assert_eq!(
                ready,
                super::SettingsReady::default(),
                "types first: {types_first}"
            );
        }
    }

    /// A shipped agent type the user edited is kept, named in the report and in the warnings,
    /// and its edit stays.
    ///
    /// Red: in `SettingsReady::warnings`, drop the agent types' kept rows.
    #[tokio::test]
    async fn an_edited_type_is_kept_and_warned_of() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings_ready(&settings).await.expect("the first call");
        let builder = settings
            .agent_type_get_by_name("builder")
            .await
            .expect("read the builder")
            .expect("the builder is stored");
        let mut edited = builder.declaration.clone();
        edited.skills = vec!["research-and-debate".to_owned()];
        settings
            .agent_type_upsert(Some(&builder.id), &edited.stated())
            .await
            .expect("the edit is stored");
        let ready = settings_ready(&settings).await.expect("the second call");
        assert_eq!(ready.agent_types.edited_kept.len(), 1, "{ready:?}");
        assert_eq!(ready.warnings().len(), 1, "{ready:?}");
        let kept = settings
            .agent_type_get(&builder.id)
            .await
            .expect("read the builder")
            .expect("the builder is stored");
        assert_eq!(kept.declaration, edited);
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn zz_seed_cost_timing() {
        fn med(mut v: Vec<f64>) -> f64 { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[v.len() / 2] }
        let (mut empty, mut seeded, mut mem_empty, mut mem_seeded) = (vec![], vec![], vec![], vec![]);
        for _ in 0..9 {
            let temp = tempfile::tempdir().expect("tempdir");
            let path = temp.path().join("settings.db");
            let settings = SettingsDb::open(path.to_str().unwrap()).await.expect("open");
            let t = std::time::Instant::now();
            let first = settings_ready(&settings).await.expect("first");
            empty.push(t.elapsed().as_secs_f64() * 1000.0);
            if empty.len() == 1 { println!("SEEDCOST written: types {} rows {}", first.agent_types.written(), first.start_rows.report.written()); }
            drop(settings);
            let settings = SettingsDb::open(path.to_str().unwrap()).await.expect("reopen");
            let t = std::time::Instant::now();
            let again = settings_ready(&settings).await.expect("again");
            seeded.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(again, super::SettingsReady::default());
            drop(settings);
            let m = SettingsDb::open_in_memory().await.expect("mem");
            let t = std::time::Instant::now();
            settings_ready(&m).await.expect("m1");
            mem_empty.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = std::time::Instant::now();
            settings_ready(&m).await.expect("m2");
            mem_seeded.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("SEEDCOST file empty ms {:?}", empty);
        println!("SEEDCOST file seeded ms {:?}", seeded);
        println!("SEEDCOST mem empty ms {:?}", mem_empty);
        println!("SEEDCOST mem seeded ms {:?}", mem_seeded);
        println!("SEEDCOST medians file empty {:.3} file seeded {:.3} mem empty {:.3} mem seeded {:.3}", med(empty), med(seeded), med(mem_empty), med(mem_seeded));
    }
}

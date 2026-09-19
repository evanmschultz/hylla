//! Every node kind the parser emits for the fixture is classified exactly once
//! (unit, container or graph-only) by the per-language declaration a fresh
//! data dir carries (DL-348 item 6).
//!
//! Contract later units must meet, because this test reads it: the declaration
//! lives in settings.db table `unit_kind_rules(language, kind, class, ...)`, one
//! row per `(language, kind)`, languages spelled as bage's `Lang::name()`, kinds
//! as bage's block kinds plus its tier-2 family spellings; a data dir opened
//! through the production settings path already holds the shipped rows.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use support::*;

/// The fixture's code languages. Config formats (the fixture's `Cargo.toml`,
/// `package.json`, ...) get their rule sets after these (DL-348 item 6), so
/// they are not asserted here yet.
const CODE_LANGUAGES: [&str; 5] = ["rust", "python", "typescript", "javascript", "go"];

/// `language -> kinds` bage emits over the fixture's code files: declaration
/// blocks plus tier-2 statement-level sites.
fn emitted_kinds() -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in fixture_files().keys() {
        let full = format!("{FIXTURE_DIR}/{path}");
        let opened = bage::inspect::open_file(&full)
            .unwrap_or_else(|e| panic!("setup: bage opens fixture file {path}: {e:?}"));
        if !CODE_LANGUAGES.contains(&opened.lang.name()) {
            continue;
        }
        let kinds = out.entry(opened.lang.name().to_owned()).or_default();
        kinds.extend(
            bage::inspect::read_blocks(&opened, false)
                .into_iter()
                .map(|b| b.kind),
        );
        for site in bage::tier2::tier2_sites(&opened) {
            let family = serde_json::to_value(site.family).expect("setup: family serializes");
            kinds.insert(
                family
                    .as_str()
                    .expect("setup: family is a string")
                    .to_owned(),
            );
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn every_bage_kind_in_foundation_fixture_classifies_once() {
    let emitted = emitted_kinds();
    for language in CODE_LANGUAGES {
        assert!(
            emitted.get(language).is_some_and(|k| !k.is_empty()),
            "precondition: bage emitted no kinds for {language}; emitted = {emitted:?}"
        );
    }
    let world = Foundation::new();
    // The production open path: migrations and any shipped seeding run here.
    drop(
        hylla_cli::cmd::common::open_settings_db(Some(&world.config))
            .await
            .expect("setup: open settings.db"),
    );
    let conn = libsql::Builder::new_local(world.settings_path().as_str())
        .build()
        .await
        .expect("setup: open settings file")
        .connect()
        .expect("setup: connect settings");
    let mut rows = match conn
        .query("SELECT language, kind, class FROM unit_kind_rules", ())
        .await
    {
        Ok(rows) => rows,
        Err(e) => panic!(
            "the shipped per-language unit-rule declaration is absent: settings.db has no \
             `unit_kind_rules` (hylla-settings `SettingsDb::unit_rules` / \
             `seed_default_unit_rules`): {e}"
        ),
    };
    let mut declared: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    while let Some(row) = rows.next().await.expect("setup: rule row") {
        declared
            .entry((
                row.get::<String>(0).expect("setup: language"),
                row.get::<String>(1).expect("setup: kind"),
            ))
            .or_default()
            .push(row.get::<String>(2).expect("setup: class"));
    }
    let mut wrong = Vec::new();
    for (language, kinds) in &emitted {
        for kind in kinds {
            match declared.get(&(language.clone(), kind.clone())) {
                Some(classes) if classes.len() == 1 => {}
                other => wrong.push(format!("{language}/{kind}: {other:?}")),
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a fresh data dir does not classify every emitted fixture kind exactly once \
         ({} declared rows); (language/kind: classes) = {wrong:#?}",
        declared.len()
    );
}

//! Seeds shipped prompt components and profiles ONCE PER NAME (DL-378 item 1).
//!
//! Three [`seed_set`] sets, one per level a user can edit or delete: the
//! component row (`prompt_groups`, by name), each body (`prompt_templates`, by
//! its full key), and the profile (`prompt_profiles`, by name). A recorded key
//! is never written again, so an edit survives and a deletion stays deleted,
//! while a key a later release adds still lands.
//!
//! A file that predates these records holds none of them, so its first open
//! seeds every shipped key once: a shipped COMPONENT the user deleted comes
//! back, with every shipped body under it, not only a deleted body. From then
//! on a deletion holds.
//!
//! The shipped data is the caller's; this module owns only how it lands.

use libsql::{Transaction, Value};

use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::prompt::checked_body;
use crate::prompt_profile::components_json;
use crate::seed::{SeedRow, recorded, seed_rows};
use crate::{Description, ProfileName, SealDriverError, SettingsDb, SettingsError, util};

/// One shipped body inside a component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodySeed {
    /// Node-type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The body.
    pub template: String,
}

/// One shipped component: a described group and its bodies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSeed {
    /// The component's name.
    pub name: ProfileName,
    /// What it is for.
    pub description: Description,
    /// Its bodies.
    pub bodies: Vec<BodySeed>,
}

/// One shipped profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSeed {
    /// The profile's name.
    pub name: ProfileName,
    /// What it is for.
    pub description: Description,
    /// Component names, in order.
    pub components: Vec<ProfileName>,
}

/// A shipped profile left unwritten because components it names are absent —
/// a user deleted them. It is NOT recorded, so it lands once they exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedProfile {
    /// The profile.
    pub name: ProfileName,
    /// Its absent components, in list order.
    pub missing: Vec<ProfileName>,
}

/// A shipped body left unwritten because its component is absent — a user
/// deleted it. NOT recorded, so it lands if the component is created again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedBody {
    /// The absent component.
    pub component: ProfileName,
    /// Node-type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

/// What one seeding pass wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptSeedReport {
    /// Component rows inserted, or given a description they lacked.
    pub components_inserted: usize,
    /// Bodies inserted.
    pub bodies_inserted: usize,
    /// Bodies not written this pass, because their component is absent.
    pub bodies_skipped: Vec<SkippedBody>,
    /// Profiles inserted.
    pub profiles_inserted: usize,
    /// Profiles not written this pass, and why.
    pub profiles_skipped: Vec<SkippedProfile>,
}

/// The seed key of one body: its three key halves as a JSON array, so no
/// separator can collide with a name.
fn body_key(group: &ProfileName, body: &BodySeed) -> Result<String, SettingsError> {
    Ok(serde_json::to_string(&[
        group.as_str(),
        body.node_type.as_str(),
        body.action.as_str(),
    ])?)
}

impl SettingsDb {
    /// Seeds `components` then `profiles`, each key at most once for the life
    /// of this file.
    ///
    /// Every body passes the same check the write path runs BEFORE anything is
    /// written. A component row present from before this record existed keeps
    /// its description unless it had none. A body whose component is absent,
    /// and a profile naming an absent component, are skipped, reported, and
    /// left unrecorded — never stored dangling.
    ///
    /// # Errors
    /// [`SettingsError::BlankPromptTemplate`] or
    /// [`SettingsError::UnservablePromptTemplate`] before any write; storage
    /// failures otherwise.
    pub async fn seed_prompt_defaults(
        &self,
        components: &[ComponentSeed],
        profiles: &[ProfileSeed],
    ) -> Result<PromptSeedReport, SettingsError> {
        for component in components {
            for body in &component.bodies {
                checked_body(
                    &component.name,
                    &body.node_type,
                    &body.action,
                    &body.template,
                )?;
            }
        }
        let now = util::now_rfc3339()?;
        let mut report = PromptSeedReport::default();
        // ONE `IMMEDIATE` transaction for every read and write below: a
        // component a rival deletes between the presence read and the insert
        // would otherwise gain a dangling body or profile that is then
        // recorded and never repaired.
        let tx = begin_migration_tx(self.conn()).await?;

        let group_rows = components
            .iter()
            .map(|c| SeedRow {
                key: c.name.as_str().to_owned(),
                params: vec![
                    Value::Text(c.name.as_str().to_owned()),
                    Value::Text(c.description.as_str().to_owned()),
                    Value::Text(now.clone()),
                ],
            })
            .collect();
        report.components_inserted = seed_rows(
            &tx,
            "prompt_groups",
            // Fills ONLY a missing description: a row that predates the
            // record keeps any text a user gave it.
            "INSERT INTO prompt_groups (name, description, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET description = excluded.description
             WHERE prompt_groups.description = ''",
            group_rows,
            &now,
        )
        .await?;

        let mut body_rows = Vec::new();
        for c in components {
            let present = group_present(&tx, &c.name).await?;
            for body in &c.bodies {
                let key = body_key(&c.name, body)?;
                if !present {
                    if !recorded(&tx, "prompt_templates", &key).await? {
                        report.bodies_skipped.push(SkippedBody {
                            component: c.name.clone(),
                            node_type: body.node_type.clone(),
                            action: body.action.clone(),
                        });
                    }
                    continue;
                }
                body_rows.push(SeedRow {
                    key,
                    params: vec![
                        Value::Text(c.name.as_str().to_owned()),
                        Value::Text(body.node_type.clone()),
                        Value::Text(body.action.clone()),
                        Value::Text(body.template.clone()),
                        Value::Text(now.clone()),
                    ],
                });
            }
        }
        report.bodies_inserted = seed_rows(
            &tx,
            "prompt_templates",
            "INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(prompt_group, node_type, action) DO NOTHING",
            body_rows,
            &now,
        )
        .await?;

        let mut profile_rows = Vec::new();
        for p in profiles {
            // A recorded profile is the user's to have deleted; its components
            // being gone is no skip to report.
            if recorded(&tx, "prompt_profiles", p.name.as_str()).await? {
                continue;
            }
            let mut missing = Vec::new();
            for component in &p.components {
                if !group_present(&tx, component).await? {
                    missing.push(component.clone());
                }
            }
            if !missing.is_empty() {
                report.profiles_skipped.push(SkippedProfile {
                    name: p.name.clone(),
                    missing,
                });
                continue;
            }
            profile_rows.push(SeedRow {
                key: p.name.as_str().to_owned(),
                params: vec![
                    Value::Text(p.name.as_str().to_owned()),
                    Value::Text(p.description.as_str().to_owned()),
                    Value::Text(components_json(&p.components)?),
                    Value::Text(now.clone()),
                ],
            });
        }
        report.profiles_inserted = seed_rows(
            &tx,
            "prompt_profiles",
            "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(name) DO NOTHING",
            profile_rows,
            &now,
        )
        .await?;
        commit_migration_tx(tx).await?;
        Ok(report)
    }
}

async fn group_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM prompt_groups WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .await
        .seal()?;
    // The cursor drops on return: an open one locks the caller's next write.
    Ok(rows.next().await.seal()?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PromptProfileError;

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    fn describe(raw: &str) -> Description {
        Description::parse(raw).expect("description")
    }

    fn body(node_type: &str, template: &str) -> BodySeed {
        BodySeed {
            node_type: node_type.into(),
            action: "summarize".into(),
            template: template.into(),
        }
    }

    fn component(n: &str, bodies: Vec<BodySeed>) -> ComponentSeed {
        ComponentSeed {
            name: name(n),
            description: describe(&format!("shipped {n}")),
            bodies,
        }
    }

    fn profile(n: &str, components: &[&str]) -> ProfileSeed {
        ProfileSeed {
            name: name(n),
            description: describe(&format!("shipped profile {n}")),
            components: components.iter().map(|c| name(c)).collect(),
        }
    }

    /// Release one: a `rust` component with two bodies and a `code` profile.
    fn release_one() -> (Vec<ComponentSeed>, Vec<ProfileSeed>) {
        (
            vec![component(
                "rust",
                vec![
                    body("code.function", "fn v1"),
                    body("code.module", "mod v1"),
                ],
            )],
            vec![profile("code", &["rust"])],
        )
    }

    /// Once per name at every level. An edited body survives; a deleted body,
    /// a deleted profile and a deleted component each stay deleted; and a body,
    /// a component and a profile a LATER release adds still land — the positive
    /// control that the record does not simply block everything.
    #[tokio::test]
    async fn seeding_is_once_per_name_and_a_later_release_still_lands() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (components, profiles) = release_one();
        let first = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("seed");
        assert_eq!(
            (
                first.components_inserted,
                first.bodies_inserted,
                first.profiles_inserted
            ),
            (1, 2, 1)
        );
        assert_eq!(
            db.group_get(&name("rust"))
                .await
                .expect("component")
                .description,
            Some(describe("shipped rust"))
        );
        assert_eq!(
            db.profile_get(&name("code"))
                .await
                .expect("profile")
                .components,
            vec![name("rust")]
        );

        db.prompt_upsert(&name("rust"), "code.function", "summarize", "my edit")
            .await
            .expect("edit");
        assert!(
            db.prompt_delete(&name("rust"), "code.module", "summarize")
                .await
                .expect("delete body")
        );
        assert!(
            db.profile_delete(&name("code"))
                .await
                .expect("delete profile")
        );

        let again = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("re-seed");
        assert_eq!(
            again,
            PromptSeedReport::default(),
            "a re-seed wrote something"
        );
        assert_eq!(
            db.prompt_get(&name("rust"), "code.function", "summarize")
                .await
                .expect("edited body")
                .template,
            "my edit"
        );
        assert!(
            db.prompt_get(&name("rust"), "code.module", "summarize")
                .await
                .is_err(),
            "a deleted body came back"
        );
        assert!(
            matches!(
                db.profile_get(&name("code")).await,
                Err(PromptProfileError::NotFound { .. })
            ),
            "a deleted profile came back"
        );

        // Delete the component too, then ship release two: the old names stay
        // gone, the new ones land.
        assert!(
            db.prompt_delete(&name("rust"), "code.function", "summarize")
                .await
                .expect("clear body")
        );
        assert!(
            db.group_delete(&name("rust"))
                .await
                .expect("delete component")
        );

        let (mut components, mut profiles) = release_one();
        components[0].bodies.push(body("code.test", "test v2"));
        components.push(component(
            "markdown",
            vec![body("markdown.section", "md v2")],
        ));
        profiles.push(profile("docs", &["markdown"]));
        let second = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("release two");
        assert_eq!(
            (
                second.components_inserted,
                second.bodies_inserted,
                second.profiles_inserted
            ),
            (1, 1, 1),
            "{second:?}"
        );
        assert!(
            db.group_get(&name("rust")).await.is_err(),
            "deleted component came back"
        );
        // A new body for a component the user deleted is reported, never
        // stored as an orphan; the recorded ones are not re-reported.
        assert_eq!(
            second.bodies_skipped,
            vec![SkippedBody {
                component: name("rust"),
                node_type: "code.test".into(),
                action: "summarize".into(),
            }]
        );
        assert!(
            db.prompt_list(Some(&name("rust")), None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a body landed under a deleted component"
        );
        db.group_create_described(&name("rust"), &describe("mine again"))
            .await
            .expect("user recreates rust");
        let third = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("after recreate");
        assert_eq!(third.bodies_inserted, 1, "{third:?}");
        assert_eq!(
            db.prompt_get(&name("rust"), "code.test", "summarize")
                .await
                .expect("the skipped body lands once its component exists")
                .template,
            "test v2"
        );
        assert!(
            db.prompt_get(&name("rust"), "code.function", "summarize")
                .await
                .is_err(),
            "deleted body came back"
        );
        assert_eq!(
            db.group_get(&name("rust")).await.expect("rust").description,
            Some(describe("mine again")),
            "the user's recreated component kept its own description"
        );
        assert_eq!(
            db.prompt_get(&name("markdown"), "markdown.section", "summarize")
                .await
                .expect("new component's body")
                .template,
            "md v2"
        );
        assert_eq!(
            db.profile_get(&name("docs"))
                .await
                .expect("new profile")
                .components,
            vec![name("markdown")]
        );
        assert!(second.profiles_skipped.is_empty(), "{second:?}");
    }

    /// A shipped profile whose component the user deleted before it ever
    /// seeded is skipped, REPORTED, and not recorded — so it lands once the
    /// component exists. It never stores a dangling name.
    #[tokio::test]
    async fn a_profile_naming_an_absent_component_is_reported_and_lands_later() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(&[component("rust", vec![])], &[])
            .await
            .expect("component only");
        assert!(
            db.group_delete(&name("rust"))
                .await
                .expect("user deletes it")
        );

        let report = db
            .seed_prompt_defaults(&[component("rust", vec![])], &[profile("code", &["rust"])])
            .await
            .expect("seed");
        assert_eq!(report.profiles_inserted, 0);
        assert_eq!(
            report.profiles_skipped,
            vec![SkippedProfile {
                name: name("code"),
                missing: vec![name("rust")],
            }]
        );
        assert!(db.profile_get(&name("code")).await.is_err());

        db.group_create_described(&name("rust"), &describe("mine"))
            .await
            .expect("user recreates it");
        let later = db
            .seed_prompt_defaults(&[component("rust", vec![])], &[profile("code", &["rust"])])
            .await
            .expect("seed");
        assert_eq!(later.profiles_inserted, 1, "{later:?}");
        assert!(later.profiles_skipped.is_empty());
    }

    /// A component row from before the record existed keeps a description the
    /// user gave it and gains the shipped one only where it had none.
    #[tokio::test]
    async fn a_pre_existing_component_gains_only_a_missing_description() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.group_create(&name("bare")).await.expect("undescribed");
        db.group_create_described(&name("mine"), &describe("user text"))
            .await
            .expect("described");

        db.seed_prompt_defaults(&[component("bare", vec![]), component("mine", vec![])], &[])
            .await
            .expect("seed");
        assert_eq!(
            db.group_get(&name("bare")).await.expect("bare").description,
            Some(describe("shipped bare"))
        );
        assert_eq!(
            db.group_get(&name("mine")).await.expect("mine").description,
            Some(describe("user text"))
        );
    }

    /// A shipped profile with no components is refused, and the ONE seed
    /// transaction rolls back everything listed ahead of it.
    #[tokio::test]
    async fn an_empty_shipped_profile_refuses_the_whole_seed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(
            &[component("good", vec![body("a", "fine")])],
            &[profile("empty", &[])],
        )
        .await
        .expect_err("an empty profile must refuse");
        assert!(db.group_list(None).await.expect("list").items.is_empty());
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
        assert!(db.profile_list(None).await.expect("list").items.is_empty());
    }

    /// A body the write path refuses stops the seed before ANY row lands,
    /// including the components and bodies listed ahead of it.
    #[tokio::test]
    async fn an_unservable_body_refuses_the_whole_seed_before_writing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .seed_prompt_defaults(
                &[
                    component("good", vec![body("a", "fine")]),
                    component("bad", vec![body("b", "   ")]),
                ],
                &[profile("p", &["good"])],
            )
            .await
            .expect_err("a blank body must refuse");
        assert!(
            matches!(err, SettingsError::BlankPromptTemplate { .. }),
            "{err:?}"
        );
        assert!(db.group_list(None).await.expect("list").items.is_empty());
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
        assert!(db.profile_list(None).await.expect("list").items.is_empty());
        // The refused names were not recorded: a fixed seed lands them.
        let fixed = db
            .seed_prompt_defaults(
                &[component("good", vec![body("a", "fine")])],
                &[profile("p", &["good"])],
            )
            .await
            .expect("fixed seed");
        assert_eq!((fixed.components_inserted, fixed.profiles_inserted), (1, 1));
    }
}

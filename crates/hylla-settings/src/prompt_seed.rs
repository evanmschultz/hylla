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

use std::collections::BTreeSet;

use libsql::{Connection, Transaction, Value};

use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::prompt::checked_body;
use crate::prompt_profile::{
    BodyOverlap, ProfileClash, body_clashes, body_overlaps, components_json,
};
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
/// a user deleted them — or because they would give it two bodies for one kind
/// (DL-383 item 2). It is NOT recorded, so it lands once the cause is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedProfile {
    /// The profile.
    pub name: ProfileName,
    /// Its absent components, in list order.
    pub missing: Vec<ProfileName>,
    /// Kinds its present components would each supply a body for.
    pub overlaps: Vec<BodyOverlap>,
}

/// A shipped body left unwritten because its component is absent — a user
/// deleted it — or because it would give a stored profile two bodies for one
/// kind (DL-383 item 2). NOT recorded, so it lands once the cause is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedBody {
    /// The component the body belongs to.
    pub component: ProfileName,
    /// Node-type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The profiles it would break; empty when the component is absent.
    pub clashes: Vec<ProfileClash>,
}

/// What one seeding pass wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptSeedReport {
    /// Component rows inserted, or given a description they lacked.
    pub components_inserted: usize,
    /// Bodies inserted.
    pub bodies_inserted: usize,
    /// Bodies not written this pass, and why.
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
    /// left unrecorded — never stored dangling. So is a body or profile that
    /// would give a profile two bodies for one kind (DL-383 item 2).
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
        // Every shipped body not yet written stands beneath the rows already,
        // so a clash with one is judged now, not only once it is a row.
        let layer = shipped_layer_on(&tx, components).await?;

        for c in components {
            let present = group_present(&tx, &c.name).await?;
            for body in &c.bodies {
                let key = body_key(&c.name, body)?;
                if recorded(&tx, "prompt_templates", &key).await? {
                    continue;
                }
                let clashes = if present {
                    body_clashes(&tx, &layer, &c.name, &body.node_type, &body.action).await?
                } else {
                    Vec::new()
                };
                if !present || !clashes.is_empty() {
                    report.bodies_skipped.push(SkippedBody {
                        component: c.name.clone(),
                        node_type: body.node_type.clone(),
                        action: body.action.clone(),
                        clashes,
                    });
                    continue;
                }
                report.bodies_inserted += seed_rows(
                    &tx,
                    "prompt_templates",
                    "INSERT INTO prompt_templates
                         (prompt_group, node_type, action, template, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(prompt_group, node_type, action) DO NOTHING",
                    vec![SeedRow {
                        key,
                        params: vec![
                            Value::Text(c.name.as_str().to_owned()),
                            Value::Text(body.node_type.clone()),
                            Value::Text(body.action.clone()),
                            Value::Text(body.template.clone()),
                            Value::Text(now.clone()),
                        ],
                    }],
                    &now,
                )
                .await?;
            }
        }

        let mut profile_rows = Vec::new();
        for p in profiles {
            // A recorded profile is the user's to have deleted; its components
            // being gone is no skip to report.
            if recorded(&tx, "prompt_profiles", p.name.as_str()).await? {
                continue;
            }
            let mut missing = Vec::new();
            for component in &p.components {
                if !component_present(&tx, &layer, component).await? {
                    missing.push(component.clone());
                }
            }
            // Read after this pass's bodies are in, so a shipped clash and one a
            // user's own body makes are refused alike.
            let overlaps = if missing.is_empty() {
                body_overlaps(&tx, &layer, &p.components).await?
            } else {
                Vec::new()
            };
            if !missing.is_empty() || !overlaps.is_empty() {
                report.profiles_skipped.push(SkippedProfile {
                    name: p.name.clone(),
                    missing,
                    overlaps,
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

/// The shipped prompt definitions that stand beneath the stored rows (DL-390
/// item 2): what [`SettingsDb::seed_prompt_defaults`] would write now, read
/// without writing anything.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShippedPromptLayer {
    /// Shipped components that stand: stored, or never seeded and so never
    /// deleted.
    pub components: BTreeSet<ProfileName>,
    /// Shipped bodies under a standing component that no stored row shadows
    /// and no user deleted.
    pub bodies: Vec<(ProfileName, BodySeed)>,
}

impl ShippedPromptLayer {
    /// The standing shipped body at one coordinate.
    #[must_use]
    pub fn body(&self, group: &ProfileName, node_type: &str, action: &str) -> Option<&str> {
        self.bodies
            .iter()
            .find(|(g, b)| g == group && b.node_type == node_type && b.action == action)
            .map(|(_, b)| b.template.as_str())
    }
}

impl SettingsDb {
    /// Which of `shipped` stands beneath the stored rows.
    ///
    /// A seed record with no row is a user's deletion and hides the shipped
    /// definition; no record means the definition was never written, so it
    /// stands. The records are read BEFORE the rows: a seed committing between
    /// the two reads then shows its row, never a false deletion.
    ///
    /// # Errors
    /// Driver failures, or a stored group that is not a usable name.
    pub async fn prompt_shipped_layer(
        &self,
        shipped: &[ComponentSeed],
    ) -> Result<ShippedPromptLayer, SettingsError> {
        shipped_layer_on(self.conn(), shipped).await
    }
}

/// [`SettingsDb::prompt_shipped_layer`] read on `conn`, so a writer holding a
/// transaction judges its write against the layer as that transaction sees it.
pub(crate) async fn shipped_layer_on(
    conn: &Connection,
    shipped: &[ComponentSeed],
) -> Result<ShippedPromptLayer, SettingsError> {
    if shipped.is_empty() {
        return Ok(ShippedPromptLayer::default());
    }
    let mut seeded_groups = BTreeSet::new();
    let mut seeded_bodies = BTreeSet::new();
    let mut rows = conn
        .query(
            "SELECT seed_set, seed_key FROM shipped_seed_rows
             WHERE seed_set IN ('prompt_groups', 'prompt_templates')",
            (),
        )
        .await
        .seal()?;
    while let Some(row) = rows.next().await.seal()? {
        let set: String = row.get(0).seal()?;
        let key: String = row.get(1).seal()?;
        if set == "prompt_groups" {
            seeded_groups.insert(key);
        } else {
            seeded_bodies.insert(key);
        }
    }
    drop(rows);

    let mut stored_groups = BTreeSet::new();
    let mut rows = conn
        .query("SELECT name FROM prompt_groups", ())
        .await
        .seal()?;
    while let Some(row) = rows.next().await.seal()? {
        stored_groups.insert(row.get::<String>(0).seal()?);
    }
    drop(rows);

    let mut stored_bodies = BTreeSet::new();
    let mut rows = conn
        .query(
            "SELECT prompt_group, node_type, action FROM prompt_templates",
            (),
        )
        .await
        .seal()?;
    while let Some(row) = rows.next().await.seal()? {
        stored_bodies.insert((
            row.get::<String>(0).seal()?,
            row.get::<String>(1).seal()?,
            row.get::<String>(2).seal()?,
        ));
    }
    drop(rows);

    let mut layer = ShippedPromptLayer::default();
    for component in shipped {
        let name = component.name.as_str();
        let stands = stored_groups.contains(name) || !seeded_groups.contains(name);
        if !stands {
            continue;
        }
        layer.components.insert(component.name.clone());
        for body in &component.bodies {
            let shadowed = stored_bodies.contains(&(
                name.to_owned(),
                body.node_type.clone(),
                body.action.clone(),
            ));
            // Seeded with no row: the user deleted it.
            if shadowed || seeded_bodies.contains(&body_key(&component.name, body)?) {
                continue;
            }
            layer.bodies.push((component.name.clone(), body.clone()));
        }
    }
    Ok(layer)
}

/// Whether `name` is a component: a stored row, or a shipped one standing
/// beneath the rows.
pub(crate) async fn component_present(
    tx: &Transaction,
    layer: &ShippedPromptLayer,
    name: &ProfileName,
) -> Result<bool, SettingsError> {
    Ok(layer.components.contains(name) || group_present(tx, name).await?)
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

        db.prompt_upsert(&[], &name("rust"), "code.function", "summarize", "my edit")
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
                clashes: Vec::new(),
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
        db.group_create_described(&[], &name("rust"), &describe("mine again"))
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

    /// The layer is what a seed WOULD write, read without writing: every
    /// shipped definition stands on a fresh file, a stored row shadows its
    /// shipped body, a user's deletion hides it, and a body a later release
    /// adds still stands. Reading mints no row and no seed record.
    #[tokio::test]
    async fn the_shipped_layer_stands_beneath_rows_and_respects_deletions() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (components, profiles) = release_one();
        let rust = name("rust");

        let fresh = db.prompt_shipped_layer(&components).await.expect("layer");
        assert!(fresh.components.contains(&rust));
        assert_eq!(
            fresh.body(&rust, "code.function", "summarize"),
            Some("fn v1")
        );
        assert_eq!(
            fresh.body(&rust, "code.module", "summarize"),
            Some("mod v1")
        );
        assert!(db.group_list(None).await.expect("list").items.is_empty());
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
        assert_eq!(
            db.seed_prompt_defaults(&components, &profiles)
                .await
                .expect("the layer read recorded nothing, so everything still seeds")
                .bodies_inserted,
            2
        );

        db.prompt_upsert(&[], &rust, "code.function", "summarize", "my edit")
            .await
            .expect("edit");
        assert!(
            db.prompt_delete(&rust, "code.module", "summarize")
                .await
                .expect("delete")
        );
        let seeded = db.prompt_shipped_layer(&components).await.expect("layer");
        assert!(
            seeded.components.contains(&rust),
            "a stored component stands"
        );
        assert_eq!(
            seeded.body(&rust, "code.function", "summarize"),
            None,
            "a stored row must shadow the shipped body"
        );
        assert_eq!(
            seeded.body(&rust, "code.module", "summarize"),
            None,
            "a deleted shipped body came back"
        );

        let (mut later, _) = release_one();
        later[0].bodies.push(body("code.test", "test v2"));
        let later_layer = db.prompt_shipped_layer(&later).await.expect("layer");
        assert_eq!(
            later_layer.body(&rust, "code.test", "summarize"),
            Some("test v2"),
            "a body a later release adds must stand"
        );

        assert!(
            db.prompt_delete(&rust, "code.function", "summarize")
                .await
                .expect("clear")
        );
        assert!(
            db.profile_delete(&name("code"))
                .await
                .expect("delete profile")
        );
        assert!(db.group_delete(&rust).await.expect("delete component"));
        let gone = db.prompt_shipped_layer(&later).await.expect("layer");
        assert!(
            !gone.components.contains(&rust),
            "a deleted shipped component came back"
        );
        assert!(gone.bodies.is_empty(), "{gone:?}");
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
                overlaps: Vec::new(),
            }]
        );
        assert!(db.profile_get(&name("code")).await.is_err());

        db.group_create_described(&[], &name("rust"), &describe("mine"))
            .await
            .expect("user recreates it");
        let later = db
            .seed_prompt_defaults(&[component("rust", vec![])], &[profile("code", &["rust"])])
            .await
            .expect("seed");
        assert_eq!(later.profiles_inserted, 1, "{later:?}");
        assert!(later.profiles_skipped.is_empty());
    }

    /// A shipped profile whose components would give one kind two bodies is
    /// skipped, REPORTED naming both, and not recorded; once the user removes
    /// the clash, the next seed lands it.
    #[tokio::test]
    async fn a_shipped_profile_with_overlapping_bodies_is_reported_and_lands_later() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let components = [
            component("rust", vec![body("code.function", "rust fn")]),
            component("docs", vec![body("code.function", "docs fn")]),
        ];
        let profiles = [profile("code", &["rust", "docs"])];

        let report = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("seed");
        assert_eq!(report.profiles_inserted, 0, "{report:?}");
        assert_eq!(
            report.profiles_skipped,
            vec![SkippedProfile {
                name: name("code"),
                missing: Vec::new(),
                overlaps: vec![BodyOverlap {
                    node_type: "code.function".into(),
                    action: "summarize".into(),
                    components: vec![name("rust"), name("docs")],
                }],
            }]
        );
        assert!(db.profile_get(&name("code")).await.is_err());

        assert!(
            db.prompt_delete(&name("docs"), "code.function", "summarize")
                .await
                .expect("user removes the clash")
        );
        let later = db
            .seed_prompt_defaults(&components, &profiles)
            .await
            .expect("seed");
        assert_eq!(later.profiles_inserted, 1, "{later:?}");
        assert!(later.profiles_skipped.is_empty());
    }

    /// A shipped body arriving in a component a user's profile names, where
    /// another of that profile's components already holds a body for the same
    /// kind, is skipped, REPORTED naming the profile, and not recorded; once
    /// the user removes the clash, the next seed lands it.
    #[tokio::test]
    async fn a_shipped_body_that_would_give_a_user_profile_two_bodies_is_skipped() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(&[component("rust", Vec::new())], &[])
            .await
            .expect("first release ships an empty component");
        db.group_create_described(&[], &name("mine"), &describe("my prompts"))
            .await
            .expect("user component");
        db.prompt_upsert(&[], &name("mine"), "code.function", "summarize", "my body")
            .await
            .expect("user body");
        db.profile_create(
            &[],
            &name("p"),
            &describe("p"),
            &[name("rust"), name("mine")],
        )
        .await
        .expect("user profile");

        let next = [component("rust", vec![body("code.function", "rust fn")])];
        let report = db.seed_prompt_defaults(&next, &[]).await.expect("seed");
        assert_eq!(report.bodies_inserted, 0, "{report:?}");
        assert_eq!(
            report.bodies_skipped,
            vec![SkippedBody {
                component: name("rust"),
                node_type: "code.function".into(),
                action: "summarize".into(),
                clashes: vec![ProfileClash {
                    profile: name("p"),
                    components: vec![name("rust"), name("mine")],
                }],
            }]
        );
        assert!(
            db.prompt_get(&name("rust"), "code.function", "summarize")
                .await
                .is_err()
        );

        assert!(
            db.prompt_delete(&name("mine"), "code.function", "summarize")
                .await
                .expect("user removes the clash")
        );
        let later = db.seed_prompt_defaults(&next, &[]).await.expect("seed");
        assert_eq!(later.bodies_inserted, 1, "{later:?}");
        assert!(later.bodies_skipped.is_empty(), "{later:?}");
    }

    /// A release that ships a body clashing with a user's profile never locks
    /// the user out of editing a body they already hold: rewriting a row's text
    /// gives no component a new kind, so no profile gains a second body. The
    /// control is a NEW body at the same clashing coordinate, still refused.
    #[tokio::test]
    async fn a_release_clash_never_refuses_an_edit_of_the_users_own_body() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(&[component("rust", Vec::new())], &[])
            .await
            .expect("first release ships an empty component");
        db.group_create_described(&[], &name("mine"), &describe("my prompts"))
            .await
            .expect("user component");
        db.prompt_upsert(&[], &name("mine"), "code.function", "summarize", "my body")
            .await
            .expect("user body");
        db.profile_create(
            &[],
            &name("p"),
            &describe("p"),
            &[name("rust"), name("mine")],
        )
        .await
        .expect("user profile");
        let next = [component("rust", vec![body("code.function", "rust fn")])];
        db.seed_prompt_defaults(&next, &[]).await.expect("seed");

        db.prompt_upsert(
            &next,
            &name("mine"),
            "code.function",
            "summarize",
            "my edited body",
        )
        .await
        .expect("editing a body the component already holds adds no holder");
        assert_eq!(
            db.prompt_get(&name("mine"), "code.function", "summarize")
                .await
                .expect("get")
                .template,
            "my edited body"
        );

        assert!(
            db.prompt_delete(&name("mine"), "code.function", "summarize")
                .await
                .expect("delete")
        );
        match db
            .prompt_upsert(&next, &name("mine"), "code.function", "summarize", "again")
            .await
        {
            Err(SettingsError::PromptBodyOverlap { clashes, .. }) => assert_eq!(
                clashes,
                vec![ProfileClash {
                    profile: name("p"),
                    components: vec![name("rust"), name("mine")],
                }]
            ),
            other => panic!("a new body at a clashing kind must refuse, got {other:?}"),
        }
    }

    /// Two shipped bodies a release adds to two components one user profile
    /// joins, for the same kind: each stands beneath the rows before it is
    /// written, so each clashes with the other and BOTH are skipped and
    /// reported. A seed that judged rows alone wrote whichever came first.
    #[tokio::test]
    async fn two_shipped_bodies_a_user_profile_joins_for_one_kind_are_both_skipped() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(
            &[component("docs", Vec::new()), component("rust", Vec::new())],
            &[],
        )
        .await
        .expect("first release ships empty components");
        db.profile_create(
            &[],
            &name("p"),
            &describe("p"),
            &[name("rust"), name("docs")],
        )
        .await
        .expect("user profile");

        let next = [
            component("docs", vec![body("code.function", "docs fn")]),
            component("rust", vec![body("code.function", "rust fn")]),
        ];
        let report = db.seed_prompt_defaults(&next, &[]).await.expect("seed");
        assert_eq!(report.bodies_inserted, 0, "{report:?}");
        let clash = |component: &str| SkippedBody {
            component: name(component),
            node_type: "code.function".into(),
            action: "summarize".into(),
            clashes: vec![ProfileClash {
                profile: name("p"),
                components: vec![name("rust"), name("docs")],
            }],
        };
        assert_eq!(report.bodies_skipped, vec![clash("docs"), clash("rust")]);
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }

    /// A component row from before the record existed keeps a description the
    /// user gave it and gains the shipped one only where it had none.
    #[tokio::test]
    async fn a_pre_existing_component_gains_only_a_missing_description() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.group_create(&name("bare")).await.expect("undescribed");
        db.group_create_described(&[], &name("mine"), &describe("user text"))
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

    /// A shipped body a release could not seed, because it clashes in a user's
    /// profile, still stands beneath the rows and is served by ingest, so its
    /// component HOLDS that coordinate. Editing it writes a row in its place and
    /// gives no profile a new holder: it is allowed. The control is the same
    /// write from a component that holds nothing there, still refused. The
    /// profile itself still holds two bodies for the kind, so an update keeping
    /// both components is refused, and dropping one is allowed.
    #[tokio::test]
    async fn an_edit_of_a_standing_shipped_body_is_never_refused_as_a_clash() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_prompt_defaults(
            &[component("docs", Vec::new()), component("rust", Vec::new())],
            &[],
        )
        .await
        .expect("first release ships empty components");
        db.group_create_described(&[], &name("mine"), &describe("my prompts"))
            .await
            .expect("user component");
        let both = [name("rust"), name("docs")];
        db.profile_create(&[], &name("p"), &describe("p"), &both)
            .await
            .expect("user profile");
        db.profile_create(
            &[],
            &name("q"),
            &describe("q"),
            &[name("mine"), name("docs")],
        )
        .await
        .expect("second user profile");
        let next = [
            component("docs", vec![body("code.function", "docs fn")]),
            component("rust", vec![body("code.function", "rust fn")]),
        ];
        let report = db.seed_prompt_defaults(&next, &[]).await.expect("seed");
        assert_eq!(report.bodies_inserted, 0, "{report:?}");
        assert!(
            db.prompt_get(&name("rust"), "code.function", "summarize")
                .await
                .is_err(),
            "the skipped body has no row"
        );
        assert_eq!(
            db.prompt_shipped_layer(&next).await.expect("layer").body(
                &name("rust"),
                "code.function",
                "summarize"
            ),
            Some("rust fn"),
            "the skipped body stands beneath the rows"
        );

        db.prompt_upsert(
            &next,
            &name("rust"),
            "code.function",
            "summarize",
            "my rust",
        )
        .await
        .expect("editing the body rust already holds adds no holder");
        assert_eq!(
            db.prompt_get(&name("rust"), "code.function", "summarize")
                .await
                .expect("the edit is a row")
                .template,
            "my rust"
        );

        match db
            .prompt_upsert(&next, &name("mine"), "code.function", "summarize", "mine")
            .await
        {
            Err(SettingsError::PromptBodyOverlap { clashes, .. }) => assert_eq!(
                clashes,
                vec![ProfileClash {
                    profile: name("q"),
                    components: vec![name("mine"), name("docs")],
                }]
            ),
            other => panic!("a new body beside a standing shipped one must refuse, got {other:?}"),
        }

        match db
            .profile_update(&next, &name("p"), &describe("new text"), &both)
            .await
        {
            Err(PromptProfileError::OverlappingBodies { overlaps, .. }) => {
                assert_eq!(overlaps.len(), 1, "{overlaps:?}");
                assert_eq!(overlaps[0].components, both.to_vec());
            }
            other => panic!("the clash still stands in `p`, got {other:?}"),
        }
        db.profile_update(&next, &name("p"), &describe("new text"), &[name("rust")])
            .await
            .expect("dropping one holder resolves the clash");
    }
}

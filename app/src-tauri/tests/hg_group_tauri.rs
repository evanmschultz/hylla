use std::collections::BTreeSet;

use hylla_app_lib::settings_groups::{
    group_create_impl, group_delete_impl, group_get_impl, group_list_impl, GroupCommandError,
    ReferencingTemplateWire,
};
use hylla_settings::{Description, ProfileName, SettingsDb};

/// A create reusing a shipped component's name is refused even while that
/// component has no row, since a body write and ingest both find it existing.
/// Nothing here seeds, so only the shipped layer the core passes can refuse it.
#[tokio::test]
async fn a_create_reusing_a_shipped_component_name_is_refused() {
    let settings = SettingsDb::open_in_memory()
        .await
        .expect("open settings.db");
    let shipped = hylla_workflow::shipped_prompt_components()
        .expect("shipped")
        .first()
        .expect("the shipped set holds a component")
        .name
        .as_str()
        .to_owned();

    assert_eq!(
        group_create_impl(&settings, &shipped, "My prompts.")
            .await
            .expect_err("a shipped component's name is taken"),
        GroupCommandError::AlreadyExists { name: shipped }
    );
    assert!(
        settings
            .group_list(None)
            .await
            .expect("list")
            .items
            .is_empty(),
        "a refused create wrote a row"
    );
}

/// The complete group-command sequence uses one real settings database.  Its
/// final listing is compared with an independently declared set, while the
/// referenced-group branch proves deletion returns structured refusal data and
/// leaves the template intact.
#[tokio::test]
async fn group_cores_drive_one_real_database_and_refuse_orphaning() {
    let settings = SettingsDb::open_in_memory()
        .await
        .expect("open settings.db");

    let fetched = ProfileName::parse("seeded-for-get").expect("valid fetched group");
    let deleted = ProfileName::parse("seeded-for-delete").expect("valid deleted group");
    let referenced = ProfileName::parse("seeded-and-referenced").expect("valid referenced group");
    for group in [&fetched, &deleted, &referenced] {
        settings.group_create(group).await.expect("seed group");
    }
    settings
        .prompt_upsert(
            &[],
            &referenced,
            "code.function",
            "summarize",
            "persisted template body",
        )
        .await
        .expect("seed referencing template");

    group_create_impl(&settings, "created-through-core", "Core prompts.")
        .await
        .expect("create through core");
    assert_eq!(
        settings
            .group_get(&ProfileName::parse("created-through-core").expect("name"))
            .await
            .expect("created")
            .description,
        Some(Description::parse("Core prompts.").expect("description")),
        "the create must store the description it was given"
    );
    assert_eq!(
        group_create_impl(&settings, "created-through-core", "Someone else's text.")
            .await
            .expect_err("a taken name must refuse"),
        GroupCommandError::AlreadyExists {
            name: "created-through-core".to_owned(),
        }
    );
    assert_eq!(
        settings
            .group_get(&ProfileName::parse("created-through-core").expect("name"))
            .await
            .expect("still there")
            .description,
        Some(Description::parse("Core prompts.").expect("description")),
        "a refused create must keep the stored description"
    );

    let persisted_fetched = settings
        .group_get(&fetched)
        .await
        .expect("read independently persisted group");
    let got = group_get_impl(&settings, "  seeded-for-get\t")
        .await
        .expect("get through core");
    assert_eq!(got.name, persisted_fetched.name.as_str());
    assert_eq!(
        got.updated_at,
        persisted_fetched.updated_at.unix_timestamp()
    );

    assert!(group_delete_impl(&settings, deleted.as_str())
        .await
        .expect("delete through core"));
    assert!(!group_delete_impl(&settings, deleted.as_str())
        .await
        .expect("repeat delete through core"));

    let refusal = group_delete_impl(&settings, referenced.as_str())
        .await
        .expect_err("a referenced group must not be deleted");
    assert_eq!(
        refusal,
        GroupCommandError::InUse {
            name: "seeded-and-referenced".to_owned(),
            templates: vec![ReferencingTemplateWire {
                node_type: "code.function".to_owned(),
                action: "summarize".to_owned(),
            }],
        }
    );
    assert_eq!(
        settings
            .prompt_get(&referenced, "code.function", "summarize")
            .await
            .expect("refused delete preserves the template")
            .template,
        "persisted template body"
    );

    let observed = group_list_impl(&settings)
        .await
        .expect("fully drained group list")
        .into_iter()
        .map(|group| group.name)
        .collect::<BTreeSet<_>>();
    let expected = BTreeSet::from([
        "created-through-core".to_owned(),
        "seeded-and-referenced".to_owned(),
        "seeded-for-get".to_owned(),
    ]);
    assert_eq!(observed, expected);
}

/// A saved profile naming a component makes its delete refuse with the
/// profile-specific error, naming every profile — never collapsed into the
/// template refusal or a generic settings error. Once released, it deletes.
#[tokio::test]
async fn a_component_named_by_a_profile_refuses_deletion_by_name() {
    let settings = SettingsDb::open_in_memory()
        .await
        .expect("open settings.db");
    let component = ProfileName::parse("named-component").expect("name");
    let other = ProfileName::parse("other-component").expect("name");
    group_create_impl(&settings, component.as_str(), "Named prompts.")
        .await
        .expect("component");
    group_create_impl(&settings, other.as_str(), "Other prompts.")
        .await
        .expect("other");
    let describe = |raw: &str| Description::parse(raw).expect("description");
    for profile in ["zeta-books", "alpha-books"] {
        settings
            .profile_create(
                &[],
                &ProfileName::parse(profile).expect("name"),
                &describe(profile),
                std::slice::from_ref(&component),
            )
            .await
            .expect("profile");
    }

    let refusal = group_delete_impl(&settings, component.as_str())
        .await
        .expect_err("a named component must not be deleted");
    assert_eq!(
        refusal,
        GroupCommandError::NamedByProfiles {
            name: "named-component".to_owned(),
            profiles: vec!["alpha-books".to_owned(), "zeta-books".to_owned()],
        }
    );
    assert!(group_get_impl(&settings, component.as_str()).await.is_ok());

    for profile in ["zeta-books", "alpha-books"] {
        settings
            .profile_update(
                &[],
                &ProfileName::parse(profile).expect("name"),
                &describe(profile),
                std::slice::from_ref(&other),
            )
            .await
            .expect("profile lets go");
    }
    assert!(group_delete_impl(&settings, component.as_str())
        .await
        .expect("an unnamed component deletes"));
}

/// A component is never born without a description: a blank one is refused
/// with a short plain message, and nothing is created.
#[tokio::test]
async fn a_component_without_a_description_is_refused() {
    let settings = SettingsDb::open_in_memory()
        .await
        .expect("open settings.db");
    for blank in ["", "  \t", "\u{200B}"] {
        let refusal = group_create_impl(&settings, "undescribed", blank)
            .await
            .expect_err("a blank description must refuse");
        assert_eq!(
            refusal,
            GroupCommandError::InvalidDescription {
                message: "Add a description: say what this component is for.".to_owned(),
            }
        );
    }
    assert!(matches!(
        group_get_impl(&settings, "undescribed").await,
        Err(GroupCommandError::NotFound { .. })
    ));
}

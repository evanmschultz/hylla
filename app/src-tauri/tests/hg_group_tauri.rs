use std::collections::BTreeSet;

use hylla_app_lib::settings_groups::{
    group_create_impl, group_delete_impl, group_get_impl, group_list_impl, GroupCommandError,
    ReferencingTemplateWire,
};
use hylla_settings::{ProfileName, SettingsDb};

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
            &referenced,
            "code.function",
            "summarize",
            "persisted template body",
        )
        .await
        .expect("seed referencing template");

    group_create_impl(&settings, "created-through-core")
        .await
        .expect("create through core");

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

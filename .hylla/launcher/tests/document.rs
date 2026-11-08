//! The constitution document's checks and full renderers, each defect named exactly. The
//! launcher and `cargo xtask constitution` both refuse a document through these, so a check that
//! lets a defect through, or flags a valid document, would reach every agent home.

mod common;

use common::{document, rule};
use hylla_agent_launch::constitution::{
    Document, constitution_md, content_digest, document_defects, is_slug, role_md, sha256,
    shared_md, skill_md,
};

fn sealed(mut doc: Document) -> Document {
    doc.digest = content_digest(&doc).unwrap();
    doc
}

/// The defects of `doc` once sealed, so only the change under test can be named.
fn defects(doc: Document) -> Vec<String> {
    document_defects(&sealed(doc), false).unwrap()
}

fn shared_ref_defects(doc: Document) -> Vec<String> {
    document_defects(&sealed(doc), true).unwrap()
}

fn with(change: impl FnOnce(&mut Document)) -> Vec<String> {
    let mut doc = document();
    change(&mut doc);
    defects(doc)
}

#[test]
fn a_valid_document_has_no_defect() {
    assert_eq!(defects(document()), Vec::<String>::new());
    assert_eq!(shared_ref_defects(document()), Vec::<String>::new());
}

#[test]
fn format_and_digest_are_checked() {
    assert_eq!(with(|d| d.format = 2), ["format is 2, this verb reads 1"]);
    let mut stale = sealed(document());
    stale.roles.push("researcher".into());
    assert_eq!(
        document_defects(&stale, false).unwrap(),
        [
            "the digest is not the content's: run `cargo xtask constitution seal` on \
          constitutions/hylla.json"
        ]
    );
}

#[test]
fn each_budget_figure_at_zero_is_refused_alone() {
    let zero = ["every budget figure must be above zero"];
    assert_eq!(with(|d| d.budget.max_tokens = 0), zero);
    assert_eq!(with(|d| d.budget.compact_window = 0), zero);
    assert_eq!(with(|d| d.budget.hook_char_cap = 0), zero);
    // A zero cap also puts every trigger over it.
    assert_eq!(
        with(|d| d.budget.skill_description_cap = 0),
        [
            "every budget figure must be above zero",
            "skill \"build\"'s trigger is 10 characters, over the listing's 0",
            "skill \"test\"'s trigger is 9 characters, over the listing's 0",
            "skill \"plan\"'s trigger is 9 characters, over the listing's 0",
        ]
    );
}

#[test]
fn the_window_share_must_be_above_zero_and_at_most_one() {
    assert_eq!(
        with(|d| d.budget.max_window_share = 0.0),
        ["max_window_share 0 is not in (0, 1]"]
    );
    assert_eq!(
        with(|d| d.budget.max_window_share = 1.5),
        ["max_window_share 1.5 is not in (0, 1]"]
    );
    assert_eq!(
        with(|d| d.budget.max_window_share = f64::NAN),
        ["max_window_share NaN is not in (0, 1]"]
    );
    assert_eq!(
        with(|d| d.budget.max_window_share = 1.0),
        Vec::<String>::new()
    );
}

#[test]
fn roles_must_be_distinct_slugs() {
    assert_eq!(
        with(|d| d.roles.push("orch".into())),
        ["a role is listed twice"]
    );
    assert_eq!(
        with(|d| d.roles.push("Planner".into())),
        ["role \"Planner\" is not a plain slug ([a-z0-9][a-z0-9-]*)"]
    );
}

#[test]
fn exactly_one_constitution_is_shared_and_it_names_no_roles() {
    assert_eq!(
        with(|d| d.constitutions[1].shared = true),
        [
            "exactly one constitution must be shared, found 2",
            "the shared constitution \"orch-rules\" names roles",
        ]
    );
    assert_eq!(
        with(|d| d.constitutions[0].shared = false),
        [
            "exactly one constitution must be shared, found 0",
            "constitution \"shared\" is neither shared nor for any role",
        ]
    );
}

#[test]
fn a_constitution_names_only_declared_roles_and_has_a_title_and_index() {
    assert_eq!(
        with(|d| d.constitutions[1].roles.push("ghost".into())),
        ["constitution \"orch-rules\" names the undeclared role \"ghost\""]
    );
    let empty = ["constitution \"orch-rules\" has an empty title or index"];
    assert_eq!(with(|d| d.constitutions[1].title = " ".into()), empty);
    assert_eq!(with(|d| d.constitutions[1].index = "\n".into()), empty);
}

#[test]
fn ids_and_names_are_slugs_and_unique_across_constitutions_and_skills() {
    assert_eq!(
        with(|d| d.constitutions[1].id = "Orch".into()),
        ["constitution id \"Orch\" is not a plain slug ([a-z0-9][a-z0-9-]*)"]
    );
    assert_eq!(
        with(|d| d.constitutions[1].id = "shared".into()),
        ["the name \"shared\" is used twice"]
    );
    assert_eq!(
        with(|d| d.constitutions[1].id = "plan".into()),
        ["the name \"plan\" is used twice"]
    );
    assert_eq!(
        with(|d| d.skills[0].name = "Build".into()),
        ["skill name \"Build\" is not a plain slug ([a-z0-9][a-z0-9-]*)"]
    );
}

#[test]
fn every_owner_holds_rules_with_unique_slug_ids_and_full_text() {
    assert_eq!(
        with(|d| d.constitutions[1].rules.clear()),
        ["constitution \"orch-rules\" holds no rule"]
    );
    assert_eq!(
        with(|d| d.skills[0].rules.clear()),
        ["skill \"build\" holds no rule"]
    );
    assert_eq!(
        with(|d| d.constitutions[1].rules[0].id = "Orch-a".into()),
        ["rule id \"Orch-a\" in constitution \"orch-rules\" is not a plain slug"]
    );
    let empty =
        ["rule \"orch-a\" in constitution \"orch-rules\" has an empty title, body or source"];
    assert_eq!(
        with(|d| d.constitutions[1].rules[0].title = " ".into()),
        empty
    );
    assert_eq!(
        with(|d| d.constitutions[1].rules[0].body = "".into()),
        empty
    );
    assert_eq!(
        with(|d| d.constitutions[1].rules[0].source = "\t".into()),
        empty
    );
}

#[test]
fn a_rule_id_used_twice_is_refused_unless_shared_references_admit_one_identical_rule() {
    let twice_in_one = |d: &mut Document| d.constitutions[1].rules.push(rule("orch-a"));
    assert_eq!(
        with(twice_in_one),
        [
            "rule id \"orch-a\" is used twice in constitution \"orch-rules\"",
            "rule id \"orch-a\" is used twice",
        ]
    );
    let mut doc = document();
    twice_in_one(&mut doc);
    assert_eq!(
        shared_ref_defects(doc),
        ["rule id \"orch-a\" is used twice in constitution \"orch-rules\""],
        "one owner never carries a rule twice"
    );

    let mut doc = document();
    doc.skills[0].rules.push(rule("shared-a"));
    assert_eq!(defects(doc.clone()), ["rule id \"shared-a\" is used twice"]);
    assert_eq!(shared_ref_defects(doc.clone()), Vec::<String>::new());
    doc.skills[0].rules[1].body.push('!');
    assert_eq!(
        shared_ref_defects(doc),
        ["rule id \"shared-a\" is used twice"],
        "a shared reference must be identical"
    );
}

#[test]
fn a_skill_has_text_a_one_line_trigger_within_the_cap_and_real_requirements() {
    let empty = ["skill \"build\" has an empty title, index or trigger"];
    assert_eq!(with(|d| d.skills[0].title = " ".into()), empty);
    assert_eq!(with(|d| d.skills[0].index = " ".into()), empty);
    assert_eq!(with(|d| d.skills[0].trigger = " ".into()), empty);
    assert_eq!(
        with(|d| d.skills[0].trigger = "Use\nbuild.".into()),
        ["skill \"build\"'s trigger spans lines; the description is one line"]
    );
    // "Use build." is the longest trigger, at ten characters; the others are nine.
    assert_eq!(
        with(|d| d.budget.skill_description_cap = 10),
        Vec::<String>::new()
    );
    assert_eq!(
        with(|d| d.budget.skill_description_cap = 9),
        ["skill \"build\"'s trigger is 10 characters, over the listing's 9"]
    );
    assert_eq!(
        with(|d| d.skills[0].requires.push("build".into())),
        ["skill \"build\" requires itself"]
    );
    assert_eq!(
        with(|d| d.skills[0].requires.push("ghost".into())),
        ["skill \"build\" requires \"ghost\", which names nothing"]
    );
}

#[test]
fn slugs_are_lowercase_ascii_letters_digits_and_inner_dashes() {
    for good in ["a", "0", "a-", "a-1", "build"] {
        assert!(is_slug(good), "{good}");
    }
    for bad in ["", "-a", "A", "aB", "a_b", "a b", "é"] {
        assert!(!is_slug(bad), "{bad}");
    }
}

#[test]
fn the_digest_is_sha256_of_everything_but_the_digest() {
    assert_eq!(
        sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let mut a = document();
    let b = a.clone();
    a.digest = "anything".into();
    assert_eq!(content_digest(&a).unwrap(), content_digest(&b).unwrap());
    let mut unsealed = b.clone();
    unsealed.digest = String::new();
    assert_eq!(
        content_digest(&b).unwrap(),
        sha256(&serde_json::to_vec(&unsealed).unwrap())
    );
    a.roles.push("planner".into());
    assert_ne!(content_digest(&a).unwrap(), content_digest(&b).unwrap());
}

#[test]
fn the_full_renderers_keep_every_rule_id_and_source() {
    let mut doc = document();
    assert_eq!(
        shared_md(&doc),
        "# Shared\n\nShared index.\n\n## Title shared-a (rule shared-a)\n\nBody shared-a\n\
         \nSource: DL-1\n"
    );
    assert_eq!(constitution_md(&doc.constitutions[0]), shared_md(&doc));
    let orch = "# Orch\n\nOrch index.\n\n## Title orch-a (rule orch-a)\n\nBody orch-a\n\
                \nSource: DL-1\n";
    assert_eq!(role_md(&doc, "orch").as_deref(), Some(orch));
    assert_eq!(role_md(&doc, "builder"), None);
    let mut second = doc.constitutions[1].clone();
    second.id = "orch-more".into();
    second.title = "More".into();
    doc.constitutions.push(second);
    assert_eq!(
        role_md(&doc, "orch").unwrap(),
        format!("{orch}\n{}", orch.replacen("# Orch", "# More", 1))
    );

    let mut plan = document().skills[2].clone();
    assert_eq!(
        skill_md(&plan),
        "---\nname: plan\ndescription: Use plan.\n---\n\n# Skill plan\n\nIndex plan\n\
         \nRequires: shared.\n\n## Title plan-a (rule plan-a)\n\nBody plan-a\n\nSource: DL-1\n"
    );
    plan.disable_model_invocation = true;
    plan.requires.clear();
    assert_eq!(
        skill_md(&plan),
        "---\nname: plan\ndescription: Use plan.\ndisable-model-invocation: true\n---\n\n\
         # Skill plan\n\nIndex plan\n\n## Title plan-a (rule plan-a)\n\nBody plan-a\n\
         \nSource: DL-1\n"
    );
}

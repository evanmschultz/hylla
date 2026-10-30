//! Pure source selection and named historical approval parsing.

use super::Budget;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const APPROVAL_LIMITATION: &str = "Revocation is not detected.";
pub const APPROVAL_CARD: &str = "constitution-board-only-source-2026-10-24";

#[derive(Debug, PartialEq, Eq)]
pub enum SourceError {
    Header,
    SourceSchema(String),
    InvalidSource(&'static str),
    ApprovalFence,
    ApprovalSchema(String),
    InvalidApproval(&'static str),
    Entry(&'static str),
    Pins,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SourceSetV1 {
    pub schema_version: u32,
    pub kind: String,
    pub name: String,
    pub selection_revision: i64,
    pub shared_root: String,
    pub skill_roots: Vec<String>,
    pub selected_content_keys: Vec<String>,
    pub budget: Budget,
    pub role_bindings: BTreeMap<String, RoleBinding>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RoleBinding {
    pub mode: BindingMode,
    pub roots: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BindingMode {
    SharedOnly,
    ExplicitIndex,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub card_key: String,
    pub version: String,
    pub body_sha256: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HistoricalApprovalV1 {
    pub schema_version: u32,
    pub decision: String,
    pub source_set_key: String,
    pub pins: Vec<Pin>,
}

/// Metadata comes from the named entry response, not from its editable body.
pub struct NamedEntry<'a> {
    pub node_id: &'a str,
    pub kind: &'a str,
    pub card_key: &'a str,
    pub board_author: &'a str,
    pub body: &'a str,
}

pub fn parse_source_set(text: &str) -> Result<SourceSetV1, SourceError> {
    let header = delimited(text, "+++", "+++", true).ok_or(SourceError::Header)?;
    let source: SourceSetV1 =
        toml::from_str(header).map_err(|e| SourceError::SourceSchema(e.to_string()))?;
    if source.schema_version != 1 || source.kind != "source-set" {
        return Err(SourceError::InvalidSource("schema_version or kind"));
    }
    if source.name.trim().is_empty() || source.shared_root.trim().is_empty() {
        return Err(SourceError::InvalidSource("empty name or shared root"));
    }
    let mut roots = BTreeSet::from([source.shared_root.as_str()]);
    if source.skill_roots.is_empty() || source.role_bindings.is_empty() {
        return Err(SourceError::InvalidSource("empty roots or bindings"));
    }
    for root in &source.skill_roots {
        if root.trim().is_empty() || !roots.insert(root.as_str()) {
            return Err(SourceError::InvalidSource("empty or duplicate root"));
        }
    }
    for (role, binding) in &source.role_bindings {
        if role.trim().is_empty()
            || match binding.mode {
                BindingMode::SharedOnly => !binding.roots.is_empty(),
                BindingMode::ExplicitIndex => binding.roots.is_empty(),
            }
        {
            return Err(SourceError::InvalidSource("binding mode or roots"));
        }
        let mut binding_roots = BTreeSet::new();
        for root in &binding.roots {
            if root.trim().is_empty()
                || roots.contains(root.as_str())
                || !binding_roots.insert(root.as_str())
            {
                return Err(SourceError::InvalidSource("empty or duplicate root"));
            }
        }
    }
    let mut selected = BTreeSet::new();
    for key in &source.selected_content_keys {
        if key.trim().is_empty() || !selected.insert(key.as_str()) {
            return Err(SourceError::InvalidSource(
                "empty or duplicate selected key",
            ));
        }
    }
    if roots.iter().any(|root| !selected.contains(root))
        || source
            .role_bindings
            .values()
            .flat_map(|b| &b.roots)
            .any(|root| !selected.contains(root.as_str()))
    {
        return Err(SourceError::InvalidSource(
            "root missing from selected membership",
        ));
    }
    let b = &source.budget;
    if b.max_tokens == 0
        || b.compact_window == 0
        || b.hook_char_cap == 0
        || b.skill_description_cap == 0
        || !b.max_window_share.is_finite()
        || !(b.max_window_share > 0.0 && b.max_window_share <= 1.0)
    {
        return Err(SourceError::InvalidSource("invalid budget"));
    }
    Ok(source)
}

pub(crate) fn frontmatter(text: &str) -> Option<(&str, &str)> {
    let header = delimited(text, "+++", "+++", true)?;
    let start = header.as_ptr() as usize - text.as_ptr() as usize;
    let closing = start + header.len();
    let line = text[closing..].split_inclusive('\n').next()?;
    Some((header, &text[closing + line.len()..]))
}

/// Hash the supplied bytes, including their original whitespace and line endings.
pub fn body_sha256(body: &[u8]) -> String {
    super::sha256(body)
}

/// Only complete, exact delimiter lines count. The payload retains its original bytes.
fn delimited<'a>(text: &'a str, open: &str, close: &str, at_start: bool) -> Option<&'a str> {
    let mut offset = 0;
    let mut start = None;
    let mut payload = None;
    for line in text.split_inclusive('\n') {
        let marker = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .strip_suffix('\r')
            .unwrap_or(line.strip_suffix('\n').unwrap_or(line));
        if start.is_none() && marker == open {
            if payload.is_some() || (at_start && offset != 0) {
                return None;
            }
            start = Some(offset + line.len());
        } else if let Some(begin) = start {
            if marker == close {
                payload = Some(&text[begin..offset]);
                start = None;
                if at_start {
                    return payload;
                }
            } else if marker == open {
                return None;
            }
        }
        offset += line.len();
    }
    if start.is_some() { None } else { payload }
}

fn valid_pin(pin: &Pin) -> bool {
    !pin.card_key.trim().is_empty()
        && !pin.version.trim().is_empty()
        && pin.body_sha256.len() == 64
        && pin
            .body_sha256
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub fn validate_historical_approval(
    requested_node_id: &str,
    entry: &NamedEntry<'_>,
    source_set: &Pin,
    closure: &[Pin],
) -> Result<HistoricalApprovalV1, SourceError> {
    // Board comment IDs use the work graph's fixed artifact, branch and kind.
    let key = requested_node_id.strip_prefix("hylla.work@main/comment/");
    if requested_node_id != entry.node_id
        || !key.is_some_and(|key| {
            !key.is_empty()
                && key.trim() == key
                && !key.contains('/')
                && !matches!(key, "." | "..")
                && !key.chars().any(char::is_control)
        })
    {
        return Err(SourceError::Entry("requested full node ID"));
    }
    if entry.kind != "comment" {
        return Err(SourceError::Entry("kind"));
    }
    if entry.card_key != APPROVAL_CARD {
        return Err(SourceError::Entry("work card"));
    }
    if entry.board_author != "orch" {
        return Err(SourceError::Entry("board author"));
    }
    let json = delimited(entry.body, "```hylla-source-approval-v1", "```", false)
        .ok_or(SourceError::ApprovalFence)?;
    // Deserialize directly into structs: an intermediate Value would erase duplicate keys.
    let approval: HistoricalApprovalV1 =
        serde_json::from_str(json).map_err(|e| SourceError::ApprovalSchema(e.to_string()))?;
    if approval.schema_version != 1
        || approval.decision != "approve"
        || approval.source_set_key != source_set.card_key
    {
        return Err(SourceError::InvalidApproval(
            "schema, decision or source-set key",
        ));
    }
    let expected: Vec<_> = std::iter::once(source_set).chain(closure).collect();
    let mut expected_keys = BTreeSet::new();
    let mut actual_keys = BTreeSet::new();
    if expected
        .iter()
        .any(|p| !valid_pin(p) || !expected_keys.insert(&p.card_key))
        || approval
            .pins
            .iter()
            .any(|p| !valid_pin(p) || !actual_keys.insert(&p.card_key))
        || approval.pins.len() != expected.len()
        || expected.iter().any(|p| !approval.pins.contains(p))
    {
        return Err(SourceError::Pins);
    }
    Ok(approval)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> String {
        "+++\nschema_version = 1\nkind = 'source-set'\nname = 'synthetic'\nselection_revision = 7\nshared_root = 'shared-fixture'\nskill_roots = ['skill-fixture']\nselected_content_keys = ['shared-fixture', 'skill-fixture', 'role-fixture']\n[budget]\nmax_tokens = 123\nmax_window_share = 0.25\ncompact_window = 1000\nhook_char_cap = 40\nskill_description_cap = 50\n[role_bindings.reader]\nmode = 'shared-only'\nroots = []\n[role_bindings.writer]\nmode = 'explicit-index'\nroots = ['role-fixture']\n+++\nBody stays outside the header.\n".into()
    }

    fn pin(key: &str) -> Pin {
        Pin {
            card_key: key.into(),
            version: "7c73f54a-8b82-4fa9-a49c-b068981f9a43".into(),
            body_sha256: "a".repeat(64),
        }
    }

    fn approval() -> String {
        format!(
            "Prose is not approval.\n```hylla-source-approval-v1\n{{\"schema_version\":1,\"decision\":\"approve\",\"source_set_key\":\"selection-fixture\",\"pins\":[{{\"card_key\":\"selection-fixture\",\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\",\"body_sha256\":\"{}\"}},{{\"card_key\":\"closure-fixture\",\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\",\"body_sha256\":\"{}\"}}]}}\n```\n",
            "a".repeat(64),
            "a".repeat(64)
        )
    }

    fn entry(body: &str) -> NamedEntry<'_> {
        NamedEntry {
            node_id: "hylla.work@main/comment/synthetic-full-node",
            kind: "comment",
            card_key: APPROVAL_CARD,
            board_author: "orch",
            body,
        }
    }

    fn validate(body: &str) -> Result<HistoricalApprovalV1, SourceError> {
        validate_historical_approval(
            "hylla.work@main/comment/synthetic-full-node",
            &entry(body),
            &pin("selection-fixture"),
            &[pin("closure-fixture")],
        )
    }

    #[test]
    fn source_allows_role_bindings_to_converge_on_one_root() {
        let text = source().replace(
            "mode = 'shared-only'\nroots = []",
            "mode = 'explicit-index'\nroots = ['role-fixture']",
        );
        let parsed = parse_source_set(&text).expect("roles may share their role index");
        let roots: BTreeSet<_> = parsed
            .role_bindings
            .values()
            .flat_map(|binding| &binding.roots)
            .collect();
        assert_eq!(roots.len(), 1);
        assert_eq!(parsed.role_bindings.len(), 2);
    }

    #[test]
    fn approval_wire_accepts_uuid_versions_and_rejects_malformed_versions() {
        let version = "7c73f54a-8b82-4fa9-a49c-b068981f9a43";
        let wire = approval().replace(
            "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
            &format!("\"version\":\"{version}\""),
        );
        let parsed: HistoricalApprovalV1 = serde_json::from_str(
            delimited(&wire, "```hylla-source-approval-v1", "```", false).unwrap(),
        )
        .expect("card UUID versions must parse");
        let accepted = validate_historical_approval(
            "hylla.work@main/comment/synthetic-full-node",
            &entry(&wire),
            &parsed.pins[0],
            &parsed.pins[1..],
        )
        .expect("exact wire identities must match");
        assert_eq!(accepted.pins, parsed.pins);
        for malformed in ["null", "3", "{}", "[]", "true", "\"\"", "\"   \""] {
            let body = wire.replace(&format!("\"{version}\""), malformed);
            assert!(
                validate_historical_approval(
                    "hylla.work@main/comment/synthetic-full-node",
                    &entry(&body),
                    &parsed.pins[0],
                    &parsed.pins[1..]
                )
                .is_err(),
                "accepted {malformed}"
            );
        }
        let changed = wire.replace(version, "7c73f54a-8b82-4fa9-a49c-b068981f9a44");
        assert!(matches!(
            validate_historical_approval(
                "hylla.work@main/comment/synthetic-full-node",
                &entry(&changed),
                &parsed.pins[0],
                &parsed.pins[1..]
            ),
            Err(SourceError::Pins)
        ));
    }

    #[test]
    fn published_source_set_membership_is_required_and_exact() {
        let text = source();
        let membership =
            "selected_content_keys = ['shared-fixture', 'skill-fixture', 'role-fixture']\n";
        assert!(
            parse_source_set(&text).is_ok(),
            "published membership must parse"
        );
        assert!(
            parse_source_set(&text.replace(membership, "")).is_err(),
            "membership is mandatory"
        );
        for keys in [
            "[]",
            "['shared-fixture', 'shared-fixture']",
            "['skill-fixture']",
            "['shared-fixture', 'skill-fixture']",
            "['shared-fixture', 'skill-fixture', 'role-fixture', ' ']",
            "['shared-fixture', 'skill-fixture', 'role-fixture', 'role-fixture']",
        ] {
            assert!(
                parse_source_set(
                    &text.replace("['shared-fixture', 'skill-fixture', 'role-fixture']", keys)
                )
                .is_err(),
                "accepted {keys}"
            );
        }
        let with_leaf = text.replace(membership, "selected_content_keys = ['shared-fixture', 'skill-fixture', 'role-fixture', 'leaf-fixture']\n");
        assert_eq!(
            parse_source_set(&with_leaf)
                .unwrap()
                .selected_content_keys
                .last()
                .unwrap(),
            "leaf-fixture"
        );
    }

    #[test]
    fn source_preserves_declared_selection_and_budget() {
        let s = parse_source_set(&source()).expect("valid source-set must parse");
        assert_eq!(s.selection_revision, 7);
        assert_eq!(s.shared_root, "shared-fixture");
        assert_eq!(s.budget.max_tokens, 123);
        assert_eq!(s.budget.max_window_share, 0.25);
        assert_eq!(s.role_bindings["writer"].roots, ["role-fixture"]);
    }

    #[test]
    fn source_rejects_each_schema_and_selection_defect() {
        for (from, to) in [
            ("schema_version = 1", "schema_version = 2"),
            ("kind = 'source-set'", "kind = 'skill'"),
            ("name = 'synthetic'", "name = ' '"),
            ("selection_revision = 7", "selection_revision = 1.5"),
            ("shared_root = 'shared-fixture'", "shared_root = ''"),
            ("skill_roots = ['skill-fixture']", "skill_roots = []"),
            (
                "skill_roots = ['skill-fixture']",
                "skill_roots = ['x', 'x']",
            ),
            (
                "skill_roots = ['skill-fixture']",
                "skill_roots = ['shared-fixture']",
            ),
            ("roots = []", "roots = ['not-empty']"),
            ("roots = ['role-fixture']", "roots = []"),
            ("roots = ['role-fixture']", "roots = ['x', 'x']"),
            ("roots = ['role-fixture']", "roots = ['shared-fixture']"),
            ("roots = ['role-fixture']", "roots = ['skill-fixture']"),
            ("mode = 'shared-only'", "mode = 'guessed'"),
            ("max_tokens = 123", "max_tokens = 0"),
            ("max_window_share = 0.25", "max_window_share = nan"),
            ("max_window_share = 0.25", "max_window_share = 1.1"),
            ("compact_window = 1000", "compact_window = -1"),
            ("hook_char_cap = 40", "hook_char_cap = 0"),
            ("skill_description_cap = 50", "skill_description_cap = 0"),
            (
                "schema_version = 1",
                "unexpected = true\nschema_version = 1",
            ),
            ("max_tokens = 123", "unknown = 1\nmax_tokens = 123"),
            ("mode = 'shared-only'", "unknown = 1\nmode = 'shared-only'"),
            ("[role_bindings.reader]", "[role_bindings.' ']"),
            ("[role_bindings.writer]", "[role_bindings.reader]"),
        ] {
            assert!(
                parse_source_set(&source().replace(from, to)).is_err(),
                "accepted {to}"
            );
        }
        assert!(parse_source_set(&source().replace("+++", "---")).is_err());
        assert!(
            parse_source_set(&source().replace("+++\nBody stays outside the header.\n", ""))
                .is_err()
        );
    }

    #[test]
    fn exact_body_hash_is_byte_sensitive() {
        assert_eq!(
            body_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(body_sha256(b"abc\n"), body_sha256(b"abc\r\n"));
        assert_ne!(body_sha256(b"abc"), body_sha256(b"abc "));
    }

    #[test]
    fn named_historical_approval_accepts_exact_pins_in_any_order() {
        assert!(validate(&approval()).is_ok());
        let body = approval()
            .replace("selection-fixture\",\"version", "TEMP\",\"version")
            .replace(
                "closure-fixture\",\"version",
                "selection-fixture\",\"version",
            )
            .replace("TEMP\",\"version", "closure-fixture\",\"version");
        assert!(validate(&body).is_ok());
        assert_eq!(APPROVAL_LIMITATION, "Revocation is not detected.");
    }

    #[test]
    fn named_approval_rejects_equal_short_ids() {
        let body = approval();
        let mut e = entry(&body);
        for id in [
            "synthetic-full-node",
            "work:comment:synthetic-full-node",
            "hylla.work@main/comment/",
            "hylla.work@other/comment/key",
            "hylla.work@main/card/key",
            "hylla.work@main/comment/key/extra",
            "hylla.work@main/comment/ key",
            "hylla.work@main/comment/key ",
            "hylla.work@main/comment/.",
            "hylla.work@main/comment/..",
            "hylla.work@main/comment/key\n",
        ] {
            e.node_id = id;
            assert_eq!(
                validate_historical_approval(
                    id,
                    &e,
                    &pin("selection-fixture"),
                    &[pin("closure-fixture")],
                ),
                Err(SourceError::Entry("requested full node ID")),
                "accepted {id:?}"
            );
        }
    }

    #[test]
    fn named_entry_metadata_is_not_body_authority() {
        let body = approval();
        for field in 0..5 {
            let mut e = entry(&body);
            match field {
                0 => e.node_id = "synthetic-full-node",
                1 => e.kind = "card",
                2 => e.card_key = "other",
                3 => e.board_author = "developer",
                _ => e.board_author = "",
            }
            assert!(matches!(
                validate_historical_approval(
                    "hylla.work@main/comment/synthetic-full-node",
                    &e,
                    &pin("selection-fixture"),
                    &[pin("closure-fixture")]
                ),
                Err(SourceError::Entry(_))
            ));
        }
    }

    #[test]
    fn approval_rejects_schema_digest_duplicates_and_pin_mismatch() {
        let body = approval();
        for (from, to) in [
            ("\"schema_version\":1", "\"schema_version\":2"),
            ("\"decision\":\"approve\"", "\"decision\":\"reject\""),
            ("\"schema_version\":1", "\"unknown\":1,\"schema_version\":1"),
            (
                "\"schema_version\":1",
                "\"schema_version\":1,\"schema_version\":1",
            ),
            (
                "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
                "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\",\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
            ),
            (
                "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
                "\"unknown\":1,\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
            ),
            (
                "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a43\"",
                "\"version\":\"7c73f54a-8b82-4fa9-a49c-b068981f9a44\"",
            ),
            ("closure-fixture", "missing-fixture"),
            ("closure-fixture", "selection-fixture"),
            ("hylla-source-approval-v1", "json"),
        ] {
            assert!(validate(&body.replace(from, to)).is_err(), "accepted {to}");
        }
        assert!(validate(&body.replace(&"a".repeat(64), "not-a-digest")).is_err());
        assert!(validate(&format!("{body}{body}")).is_err());
        assert!(validate("approve selection-fixture").is_err());
        assert!(
            validate_historical_approval(
                "hylla.work@main/comment/synthetic-full-node",
                &entry(&body),
                &pin("selection-fixture"),
                &[]
            )
            .is_err()
        );
        assert!(
            validate_historical_approval(
                "hylla.work@main/comment/synthetic-full-node",
                &entry(&body),
                &pin("selection-fixture"),
                &[pin("closure-fixture"), pin("extra")]
            )
            .is_err()
        );
    }
}

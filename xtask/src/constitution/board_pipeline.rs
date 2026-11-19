//! Board reads remain outside rendering so protocol identity cannot come from editable prose.

use super::board_source::{self, BindingMode, NamedEntry, Pin, SourceSetV1};
use super::{Constitution, Document, Rule, Skill};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub enum PipelineError {
    Read(String),
    Identity(String),
    Source(String),
    Header(String),
    Membership(String),
    Cycle(String),
    Scope(String),
    Approval(String),
    Render(Vec<String>),
    Drift(String),
}

/// Readers preserve MCP identities; captured-folder readers cannot establish live approval.
pub trait BoardRead {
    fn card(&mut self, key: &str) -> Result<Card, PipelineError>;
    fn entry(&mut self, full_node_id: &str) -> Result<Entry, PipelineError>;
}

/// A host supplies its already-authorized MCP connection; this layer never chooses a data root.
pub trait McpTools {
    fn call(&mut self, name: &str, arguments: serde_json::Value) -> Result<String, PipelineError>;
}

pub struct McpBoard<T> {
    pub tools: T,
}

impl<T: McpTools> BoardRead for McpBoard<T> {
    fn card(&mut self, key: &str) -> Result<Card, PipelineError> {
        let wire = self.tools.call(
            "hylla_card_get",
            serde_json::json!({"card_id":key,"include_threads":false}),
        )?;
        serde_json::from_str(&wire).map_err(|e| PipelineError::Read(e.to_string()))
    }
    fn entry(&mut self, id: &str) -> Result<Entry, PipelineError> {
        let wire = self
            .tools
            .call("hylla_board_entry_get", serde_json::json!({"entry_id":id}))?;
        serde_json::from_str(&wire).map_err(|e| PipelineError::Read(e.to_string()))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Card {
    pub card_id: String,
    pub node_id: String,
    pub title: String,
    pub body: String,
    pub version: String,
    pub column: String,
    pub archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub card_id: String,
    pub entry: EntryBody,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EntryBody {
    pub node_id: String,
    pub kind: String,
    pub author: String,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    schema_version: u32,
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    disable_model_invocation: bool,
    #[serde(rename = "type")]
    kind: String,
    applies_to: String,
    roles: Vec<String>,
    requires: Vec<String>,
}

#[derive(Debug)]
struct Content {
    card: Card,
    header: Header,
    name: String,
    prose: String,
}

fn content(card: Card, source: &SourceSetV1) -> Result<Content, PipelineError> {
    let (header, prose) = board_source::frontmatter(&card.body)
        .ok_or_else(|| PipelineError::Header(card.card_id.clone()))?;
    let h: Header = toml::from_str(header)
        .map_err(|e| PipelineError::Header(format!("{}: {e}", card.card_id)))?;
    // A leaf's transport key is stable even when its published header has no name.
    // Loading artifact paths still require an explicit declared index name.
    let name = match (&h.name, h.kind.as_str()) {
        (Some(name), _) => name.clone(),
        (None, "rule") => card.card_id.clone(),
        _ => return Err(PipelineError::Header(card.card_id)),
    };
    if h.schema_version != 1
        || !super::is_slug(&name)
        || !matches!(h.kind.as_str(), "index" | "rule")
        || prose.trim().is_empty()
        || (h.kind == "rule" && !h.requires.is_empty())
        || (h.kind == "index" && h.description.as_ref().is_none_or(|d| d.trim().is_empty()))
        || h.requires.iter().collect::<BTreeSet<_>>().len() != h.requires.len()
        || h.roles.iter().collect::<BTreeSet<_>>().len() != h.roles.len()
        || h.roles
            .iter()
            .any(|r| !source.role_bindings.contains_key(r))
        || !match h.applies_to.as_str() {
            "all" => h.roles.is_empty(),
            "roles" => !h.roles.is_empty(),
            _ => false,
        }
    {
        return Err(PipelineError::Header(card.card_id));
    }
    let prose = prose.to_owned();
    Ok(Content {
        card,
        header: h,
        name,
        prose,
    })
}

fn read_card(reader: &mut impl BoardRead, key: &str) -> Result<Card, PipelineError> {
    let card = reader.card(key)?;
    if card.card_id != key
        || card.node_id != format!("hylla.work@main/card/{key}")
        || card.version.trim().is_empty()
        || card.column != "role_constitutions"
        || card.archived
    {
        return Err(PipelineError::Identity(key.into()));
    }
    Ok(card)
}

fn pin(card: &Card) -> Pin {
    Pin {
        card_key: card.card_id.clone(),
        version: card.version.clone(),
        body_sha256: board_source::body_sha256(card.body.as_bytes()),
    }
}

fn visit(
    key: &str,
    cards: &BTreeMap<String, Content>,
    active: &mut BTreeSet<String>,
    seen: &mut BTreeSet<String>,
) -> Result<(), PipelineError> {
    if active.contains(key) {
        return Err(PipelineError::Cycle(key.into()));
    }
    if !seen.insert(key.into()) {
        return Ok(());
    }
    let c = cards
        .get(key)
        .ok_or_else(|| PipelineError::Membership(key.into()))?;
    active.insert(key.into());
    for child in &c.header.requires {
        visit(child, cards, active, seen)?;
    }
    active.remove(key);
    Ok(())
}

fn rules(
    key: &str,
    cards: &BTreeMap<String, Content>,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<Rule>,
) {
    let c = &cards[key];
    if !seen.insert(key.into()) {
        return;
    }
    if c.header.kind == "rule" {
        out.push(Rule {
            id: c.name.clone(),
            title: c.card.title.clone(),
            body: c.prose.clone(),
            source: format!("[{}](hylla://board/card/{})", c.card.title, c.card.card_id),
        });
    } else {
        for child in &c.header.requires {
            // Other loading artifacts keep their own dependency order and prose.
            if cards[child].header.kind == "rule" {
                rules(child, cards, seen, out);
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationManifest {
    pub schema_version: u32,
    pub approval_node_id: String,
    pub pins: Vec<Pin>,
    pub files: BTreeMap<String, String>,
    pub warning: String,
}

pub struct ApprovedPrepared(Prepared);

impl std::ops::Deref for ApprovedPrepared {
    type Target = Prepared;
    fn deref(&self) -> &Prepared {
        &self.0
    }
}

pub struct Prepared {
    pub(super) document: Document,
    source_pin: Pin,
    pins: Vec<Pin>,
    approval_node_id: String,
    files: BTreeMap<String, Vec<u8>>,
    approval: Option<Entry>,
    cost_report: super::CostReport,
}

impl Prepared {
    pub(super) fn metadata(&self) -> serde_json::Value {
        let approval = self.approval.as_ref().map(|a| {
            serde_json::json!({
                "card_id": a.card_id, "node_id": a.entry.node_id,
                "kind": a.entry.kind, "author": a.entry.author, "body": a.entry.body,
            })
        });
        serde_json::json!({"generation": self.manifest(), "document": self.document,
            "approval": approval})
    }

    pub fn cost_report(&self) -> &super::CostReport {
        &self.cost_report
    }

    /// Observed drift refusal, not a transactional board snapshot or future-edit guarantee.
    pub fn revalidate(&self, reader: &mut impl BoardRead) -> Result<(), PipelineError> {
        for expected in std::iter::once(&self.source_pin).chain(&self.pins) {
            if pin(&read_card(reader, &expected.card_key)?) != *expected {
                return Err(PipelineError::Drift(expected.card_key.clone()));
            }
        }
        if let Some(approval) = &self.approval {
            let current = reader.entry(&self.approval_node_id)?;
            if current.card_id != approval.card_id
                || current.entry.node_id != approval.entry.node_id
                || current.entry.kind != approval.entry.kind
                || current.entry.author != approval.entry.author
                || current.entry.body != approval.entry.body
            {
                return Err(PipelineError::Drift(self.approval_node_id.clone()));
            }
        }
        Ok(())
    }

    pub fn warning(&self) -> &'static str {
        board_source::APPROVAL_LIMITATION
    }

    pub fn manifest(&self) -> GenerationManifest {
        GenerationManifest {
            schema_version: 1,
            approval_node_id: self.approval_node_id.clone(),
            pins: self.pins().cloned().collect(),
            files: self
                .files
                .iter()
                .map(|(p, b)| (p.clone(), board_source::body_sha256(b)))
                .collect(),
            warning: self.warning().into(),
        }
    }

    pub fn verify_artifacts(
        &self,
        artifacts: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), PipelineError> {
        if artifacts != &self.files {
            return Err(PipelineError::Drift("artifact membership or bytes".into()));
        }
        Ok(())
    }

    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }
    pub fn pins(&self) -> impl Iterator<Item = &Pin> {
        std::iter::once(&self.source_pin).chain(&self.pins)
    }
}

pub fn prepare(
    reader: &mut impl BoardRead,
    source_key: &str,
    approval_id: &str,
) -> Result<ApprovedPrepared, PipelineError> {
    prepare_inner(reader, source_key, Some(approval_id)).map(ApprovedPrepared)
}

/// Collects a proposal only. Its artifacts do not authorize installation.
pub fn propose(reader: &mut impl BoardRead, source_key: &str) -> Result<Prepared, PipelineError> {
    prepare_inner(reader, source_key, None)
}

fn prepare_inner(
    reader: &mut impl BoardRead,
    source_key: &str,
    approval_id: Option<&str>,
) -> Result<Prepared, PipelineError> {
    let source_card = read_card(reader, source_key)?;
    let source_pin = pin(&source_card);
    let source = board_source::parse_source_set(&source_card.body)
        .map_err(|e| PipelineError::Source(format!("{e:?}")))?;
    let mut cards = BTreeMap::new();
    let mut names = BTreeSet::new();
    for key in &source.selected_content_keys {
        let c = content(read_card(reader, key)?, &source)?;
        if !names.insert(c.name.clone()) {
            return Err(PipelineError::Header(key.clone()));
        }
        cards.insert(key.clone(), c);
    }
    let role_roots: BTreeSet<_> = source
        .role_bindings
        .values()
        .flat_map(|b| b.roots.iter())
        .collect();
    let roots: Vec<_> = std::iter::once(&source.shared_root)
        .chain(&source.skill_roots)
        .chain(role_roots.iter().copied())
        .collect();
    let mut seen = BTreeSet::new();
    for key in &roots {
        visit(key, &cards, &mut BTreeSet::new(), &mut seen)?;
    }
    if seen.len() != cards.len() {
        return Err(PipelineError::Membership(
            "disconnected selected card".into(),
        ));
    }
    let index_roots: BTreeSet<_> = roots.iter().map(|k| k.as_str()).collect();
    if cards
        .iter()
        .any(|(key, c)| c.header.kind == "index" && !index_roots.contains(key.as_str()))
    {
        return Err(PipelineError::Membership(
            "index without loading artifact".into(),
        ));
    }
    for (key, c) in &cards {
        if c.header.kind == "rule"
            && !roots
                .iter()
                .any(|root| cards[*root].header.requires.contains(key))
        {
            return Err(PipelineError::Membership(format!(
                "rule without owning artifact: {key}"
            )));
        }
    }
    let mut constitutions = Vec::new();
    for key in std::iter::once(&source.shared_root).chain(role_roots.iter().copied()) {
        let c = &cards[key];
        let shared = key == &source.shared_root;
        let roles: Vec<_> = source
            .role_bindings
            .iter()
            .filter(|(_, b)| b.mode == BindingMode::ExplicitIndex && b.roots.contains(key))
            .map(|(r, _)| r.clone())
            .collect();
        if c.header.kind != "index"
            || (shared && c.header.applies_to != "all")
            || (!shared
                && (c.header.applies_to != "roles"
                    || c.header.roles.iter().collect::<BTreeSet<_>>() != roles.iter().collect()))
        {
            return Err(PipelineError::Scope(key.clone()));
        }
        let mut leaf_rules = Vec::new();
        rules(key, &cards, &mut BTreeSet::new(), &mut leaf_rules);
        constitutions.push(Constitution {
            id: c.name.clone(),
            title: c.card.title.clone(),
            shared,
            roles,
            index: c.prose.clone(),
            rules: leaf_rules,
        });
    }
    let mut skills = Vec::new();
    for key in &source.skill_roots {
        let c = &cards[key];
        if c.header.kind != "index" || c.header.applies_to != "all" {
            return Err(PipelineError::Scope(key.clone()));
        }
        let mut leaf_rules = Vec::new();
        rules(key, &cards, &mut BTreeSet::new(), &mut leaf_rules);
        skills.push(Skill {
            name: c.name.clone(),
            title: c.card.title.clone(),
            trigger: c.header.description.clone().unwrap_or_default(),
            disable_model_invocation: c.header.disable_model_invocation,
            index: c.prose.clone(),
            requires: c
                .header
                .requires
                .iter()
                .filter(|k| cards[*k].header.kind == "index")
                .map(|k| cards[k].name.clone())
                .collect(),
            // The board's skill cards carry no role list; the document's own map is kept by
            // whoever merges an export into it.
            roles: Vec::new(),
            rules: leaf_rules,
        });
    }
    // Every selected rule must be rendered once; scope must never leak across its owning artifact.
    let rendered: BTreeSet<_> = constitutions
        .iter()
        .flat_map(|c| &c.rules)
        .chain(skills.iter().flat_map(|s| &s.rules))
        .map(|r| r.id.as_str())
        .collect();
    if cards
        .values()
        .any(|c| c.header.kind == "rule" && !rendered.contains(c.name.as_str()))
    {
        return Err(PipelineError::Membership("unrendered rule".into()));
    }
    for key in cards.keys() {
        let parent = &cards[key];
        for child in &parent.header.requires {
            let leaf = &cards[child];
            if leaf.header.applies_to == "roles"
                && (parent.header.applies_to == "all"
                    || parent
                        .header
                        .roles
                        .iter()
                        .any(|r| !leaf.header.roles.contains(r)))
            {
                return Err(PipelineError::Scope(child.clone()));
            }
        }
    }
    let pins: Vec<_> = source
        .selected_content_keys
        .iter()
        .map(|key| pin(&cards[key].card))
        .collect();
    let approval = if let Some(id) = approval_id {
        let approval = reader.entry(id)?;
        let e = &approval.entry;
        board_source::validate_historical_approval(
            id,
            &NamedEntry {
                node_id: &e.node_id,
                kind: &e.kind,
                card_key: &approval.card_id,
                board_author: &e.author,
                body: &e.body,
            },
            &source_pin,
            &pins,
        )
        .map_err(|e| PipelineError::Approval(format!("{e:?}")))?;
        Some(approval)
    } else {
        None
    };
    let mut doc = Document {
        format: 1,
        digest: String::new(),
        budget: source.budget,
        roles: source.role_bindings.keys().cloned().collect(),
        constitutions,
        skills,
    };
    doc.digest = super::content_digest(&doc).map_err(|e| PipelineError::Read(e.to_string()))?;
    let mut defects =
        super::document_defects(&doc, true).map_err(|e| PipelineError::Read(e.to_string()))?;
    defects.extend(super::over_budget(&doc));
    if !defects.is_empty() {
        return Err(PipelineError::Render(defects));
    }
    let prepared = Prepared {
        source_pin,
        pins,
        approval_node_id: approval_id.unwrap_or_default().into(),
        files: super::plan(&doc),
        approval,
        cost_report: super::cost_report(&doc),
        document: doc,
    };
    prepared.revalidate(reader)?;
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ProtocolFixture {
        cards: BTreeMap<String, String>,
        entry: String,
        reads: Vec<String>,
    }

    impl McpTools for ProtocolFixture {
        fn call(&mut self, name: &str, args: serde_json::Value) -> Result<String, PipelineError> {
            match name {
                "hylla_card_get" => {
                    assert_eq!(args["include_threads"], false);
                    let key = args["card_id"].as_str().unwrap();
                    self.reads
                        .push(format!("hylla_card_get:{key}:include_threads=false"));
                    self.cards
                        .get(key)
                        .cloned()
                        .ok_or_else(|| PipelineError::Read(key.into()))
                }
                "hylla_board_entry_get" => {
                    let id = args["entry_id"].as_str().unwrap();
                    self.reads.push(format!("hylla_board_entry_get:{id}"));
                    Ok(self.entry.clone())
                }
                _ => panic!("unexpected MCP route {name}"),
            }
        }
    }

    impl BoardRead for ProtocolFixture {
        fn card(&mut self, key: &str) -> Result<Card, PipelineError> {
            McpBoard { tools: self }.card(key)
        }
        fn entry(&mut self, id: &str) -> Result<Entry, PipelineError> {
            McpBoard { tools: self }.entry(id)
        }
    }

    impl McpTools for &mut ProtocolFixture {
        fn call(&mut self, name: &str, args: serde_json::Value) -> Result<String, PipelineError> {
            (**self).call(name, args)
        }
    }

    #[test]
    fn board_export_serializes_the_exact_approved_document() {
        let mut reader = fixture();
        let approved =
            prepare(&mut reader, "selection", "hylla.work@main/comment/fixture").unwrap();
        let dir = tempfile::tempdir().unwrap();
        super::super::export_approved(dir.path(), &approved, &mut reader, |from, to| {
            std::fs::rename(from, to)
        })
        .unwrap();
        let actual: Document = serde_json::from_slice(
            &std::fs::read(dir.path().join(super::super::DOCUMENT)).unwrap(),
        )
        .unwrap();
        assert_eq!(actual, approved.document);
    }

    #[test]
    fn board_export_publication_failure_cleans_owned_staging_and_keeps_destination() {
        let mut reader = fixture();
        let approved =
            prepare(&mut reader, "selection", "hylla.work@main/comment/fixture").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(super::super::DOCUMENT);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"original document").unwrap();
        let mut reached = false;
        let error =
            super::super::export_approved(dir.path(), &approved, &mut reader, |from, to| {
                reached = true;
                let staged: Document =
                    serde_json::from_slice(&std::fs::read(from).unwrap()).unwrap();
                assert_eq!(staged, approved.document);
                assert_eq!(std::fs::read(to).unwrap(), b"original document");
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected publication failure",
                ))
            })
            .unwrap_err();
        assert!(reached);
        assert!(format!("{error:#}").contains("injected publication failure"));
        assert_eq!(std::fs::read(&target).unwrap(), b"original document");
        assert!(!target.with_extension("tmp-export").exists());
    }

    #[test]
    fn board_export_target_drift_after_staging_refuses_before_publication() {
        struct ChangingBoard {
            inner: ProtocolFixture,
            target: std::path::PathBuf,
            observed: bool,
        }
        impl BoardRead for ChangingBoard {
            fn card(&mut self, key: &str) -> Result<Card, PipelineError> {
                if !self.observed {
                    let staged: Document = serde_json::from_slice(
                        &std::fs::read(self.target.with_extension("tmp-export")).unwrap(),
                    )
                    .unwrap();
                    assert!(!staged.digest.is_empty());
                    std::fs::write(&self.target, b"concurrent writer").unwrap();
                    self.observed = true;
                }
                self.inner.card(key)
            }
            fn entry(&mut self, id: &str) -> Result<Entry, PipelineError> {
                self.inner.entry(id)
            }
        }
        let mut inner = fixture();
        let approved = prepare(&mut inner, "selection", "hylla.work@main/comment/fixture").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(super::super::DOCUMENT);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"original document").unwrap();
        let mut reader = ChangingBoard {
            inner,
            target: target.clone(),
            observed: false,
        };
        let error = super::super::export_approved(dir.path(), &approved, &mut reader, |_, _| {
            panic!("target drift must refuse before publication")
        })
        .unwrap_err();
        assert!(reader.observed);
        assert_eq!(
            error.to_string(),
            "export target changed before publication"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"concurrent writer");
        assert!(!target.with_extension("tmp-export").exists());
    }

    #[test]
    fn published_nameless_rule_preserves_transport_identity_title_and_prose() {
        let body = "+++\nschema_version = 1\ntype = \"rule\"\napplies_to = \"all\"\nroles = []\nrequires = []\n+++\n\nUse the developer's newest answer on the board for intent. A summary's omission or narrower wording is a defect, not repeal. Only the developer may drop or defer ruled scope. Silence is never consent. Keep ruled-but-unbuilt obligations.\n\nDistinguish intended behaviour from shipped evidence. Code/git describe implementation; the board holds work order/status. Cite headings/searchable phrases; re-derive line coordinates.\n\nSource: preamble precedence. Required for every task.\n";
        let mut reader = fixture();
        let mut wire: serde_json::Value =
            serde_json::from_str(&reader.cards["shared-leaf"]).unwrap();
        wire["body"] = body.into();
        wire["title"] = "shared: preserve authority and ruled scope".into();
        reader.cards.insert("shared-leaf".into(), wire.to_string());
        let proposal = propose(&mut reader, "selection").unwrap();
        let shared = &proposal.document.constitutions[0];
        assert!(shared.shared);
        assert_eq!(shared.rules[0].id, "shared-leaf");
        let rendered = hylla_agent_launch::shared_md_light(&proposal.document);
        assert!(rendered.contains("shared: preserve authority and ruled scope"));
        assert!(rendered.contains(board_source::frontmatter(body).unwrap().1.trim()));
        assert!(proposal.pins().any(|p| p.card_key == "shared-leaf"
            && p.body_sha256 == board_source::body_sha256(body.as_bytes())));
    }

    #[test]
    fn leaf_name_exception_keeps_required_fields_and_index_names_strict() {
        let reader = fixture();
        let source_card: Card = serde_json::from_str(&reader.cards["selection"]).unwrap();
        let source = board_source::parse_source_set(&source_card.body).unwrap();
        let mut card: Card = serde_json::from_str(&reader.cards["shared-leaf"]).unwrap();
        card.body = "+++\nschema_version=1\ntype='rule'\napplies_to='all'\nroles=[]\nrequires=[]\n+++\nKeep every rule.".into();
        assert_eq!(content(card.clone(), &source).unwrap().name, "shared-leaf");
        for (from, to) in [
            ("schema_version=1\n", ""),
            ("type='rule'\n", ""),
            ("applies_to='all'\n", ""),
            ("roles=[]\n", ""),
            ("requires=[]\n", ""),
            ("schema_version=1", "schema_version=2"),
            ("requires=[]", "requires=['shared-key']"),
            ("roles=[]", "roles=['unknown']"),
            ("type='rule'", "type='index'"),
            ("type='rule'", "type='other'"),
            ("schema_version=1", "schema_version=1\nunknown=true"),
            ("schema_version=1", "schema_version=1\nname=''"),
            ("schema_version=1", "schema_version=1\nname=42"),
            ("schema_version=1", "schema_version=1\nname=[]"),
            ("schema_version=1", "schema_version=1\nname='not a slug'"),
        ] {
            let mut changed = card.clone();
            changed.body = changed.body.replace(from, to);
            assert!(
                matches!(content(changed, &source), Err(PipelineError::Header(_))),
                "{from} -> {to}"
            );
        }
        let mut index: Card = serde_json::from_str(&reader.cards["shared-key"]).unwrap();
        index.body = index.body.replace("name='shared'\n", "");
        assert!(matches!(
            content(index, &source),
            Err(PipelineError::Header(_))
        ));
        // Explicit leaf names must keep their declared identity.
        card.body = card
            .body
            .replace("type='rule'", "type='rule'\nname='explicit-leaf'");
        assert_eq!(content(card, &source).unwrap().name, "explicit-leaf");
    }

    #[test]
    fn proposal_collects_exact_pins_without_claiming_or_reading_approval() {
        let mut reader = fixture();
        reader.entry = "not an approval".into();
        let proposal = propose(&mut reader, "selection").unwrap();
        assert!(proposal.manifest().approval_node_id.is_empty());
        let report = proposal.cost_report();
        assert_eq!(report.roles.len(), 1);
        let role = &report.roles[0];
        assert_eq!(role.role, "builder");
        assert_eq!(role.role_chars, 0);
        let context_chars = super::super::role_context("builder", None).chars().count();
        assert_eq!(role.context_chars, context_chars);
        assert_eq!(role.hook_char_margin, 9000 - context_chars as i128);
        let shared_chars = hylla_agent_launch::shared_md_light(&proposal.document)
            .chars()
            .count();
        let listing_chars = "fixture".chars().count() + "Run fixture".chars().count() + 4;
        assert_eq!(
            role.tokens,
            super::super::tokens_estimate(shared_chars + context_chars + listing_chars)
        );
        assert_eq!(report.budget.hook_char_cap, 9000);
        assert_eq!(report.token_cap, 30000);
        assert_eq!(proposal.pins().count(), 5);
        assert!(
            !reader
                .reads
                .iter()
                .any(|r| r.starts_with("hylla_board_entry_get:"))
        );
        proposal.verify_artifacts(proposal.files()).unwrap();
        let mut changed = proposal.files().clone();
        changed.insert("extra".into(), vec![]);
        assert!(proposal.verify_artifacts(&changed).is_err());
    }

    fn fixture() -> ProtocolFixture {
        let source = "+++\nschema_version=1\nkind='source-set'\nname='fixture'\nselection_revision=2\nshared_root='shared-key'\nskill_roots=['skill-key']\nselected_content_keys=['shared-key','shared-leaf','skill-key','skill-leaf']\n[budget]\nmax_tokens=70000\nmax_window_share=0.15\ncompact_window=200000\nhook_char_cap=9000\nskill_description_cap=1536\n[role_bindings.builder]\nmode='shared-only'\nroots=[]\n+++\nNot loaded.\n";
        let body = |name: &str, kind: &str, requires: &str, prose: &str| {
            format!(
                "+++\nschema_version=1\nname='{name}'\ntype='{kind}'\ndescription='Run fixture'\napplies_to='all'\nroles=[]\nrequires={requires}\n+++\n{prose}"
            )
        };
        let bodies = [
            ("selection", source.to_owned()),
            (
                "shared-key",
                body("shared", "index", "['shared-leaf']", "Shared prose."),
            ),
            (
                "shared-leaf",
                body("shared-leaf", "rule", "[]", "Keep every rule."),
            ),
            (
                "skill-key",
                body(
                    "fixture",
                    "index",
                    "['shared-key', 'skill-leaf']",
                    "Conditional: use build for resources, not always.",
                ),
            ),
            (
                "skill-leaf",
                body(
                    "skill-leaf",
                    "rule",
                    "[]",
                    "Task prose.\r\nKeep both lines.",
                ),
            ),
        ];
        let cards: BTreeMap<_, _> = bodies
            .into_iter()
            .map(|(key, body)| {
                (
                    key.to_owned(),
                    serde_json::to_string(&serde_json::json!({
                        "card_id":key,"node_id":format!("hylla.work@main/card/{key}"),
                        "version":"opaque-version", "body":body,"title":key,
                        "column":"role_constitutions","archived":false,
                        "counts":{"comments":0}
                    }))
                    .unwrap(),
                )
            })
            .collect();
        let pins: Vec<_> = cards.values().map(|wire| pin(&serde_json::from_str::<Card>(wire).unwrap())).map(|p| serde_json::json!({"card_key":p.card_key,"version":p.version,"body_sha256":p.body_sha256})).collect();
        let payload = serde_json::json!({"schema_version":1,"decision":"approve","source_set_key":"selection","pins":pins});
        let entry = serde_json::json!({"card_id":board_source::APPROVAL_CARD,"entry":{"node_id":"hylla.work@main/comment/fixture","kind":"comment","author":"orch","body":format!("```hylla-source-approval-v1\n{payload}\n```\n")}}).to_string();
        ProtocolFixture {
            cards,
            entry,
            reads: Vec::new(),
        }
    }

    fn folder_fixture() -> (tempfile::TempDir, serde_json::Value) {
        let dir = tempfile::tempdir().unwrap();
        let mut selected = Vec::new();
        let mut source = serde_json::Value::Null;
        for (key, wire) in fixture().cards {
            let card: Card = serde_json::from_str(&wire).unwrap();
            let file = format!("{key}.txt");
            std::fs::write(dir.path().join(&file), card.body.as_bytes()).unwrap();
            let value = serde_json::json!({
                "card_key": key, "node_id": card.node_id, "version": card.version,
                "title": card.title, "column": card.column, "archived": card.archived,
                "body_file": file, "body_sha256": board_source::body_sha256(card.body.as_bytes())
            });
            if key == "selection" {
                source = value;
            } else {
                selected.push(value);
            }
        }
        let manifest =
            serde_json::json!({"schema_version":1,"source_set":source,"selected_content":selected});
        write_capture(&dir, &manifest);
        (dir, manifest)
    }

    fn write_capture(dir: &tempfile::TempDir, manifest: &serde_json::Value) {
        std::fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(manifest).unwrap(),
        )
        .unwrap();
    }

    fn open_capture(
        dir: &tempfile::TempDir,
    ) -> Result<super::super::board_folder::FolderBoard, PipelineError> {
        super::super::board_folder::FolderBoard::open(
            &dir.path().canonicalize().unwrap(),
            "selection",
        )
    }

    #[test]
    fn folder_capture_reaches_real_pipeline_and_preserves_bytes() {
        let (dir, _) = folder_fixture();
        let mut folder = open_capture(&dir).unwrap();
        let actual = propose(&mut folder, "selection").unwrap();
        let expected = propose(&mut fixture(), "selection").unwrap();
        assert_eq!(actual.files(), expected.files());
        actual.revalidate(&mut folder).unwrap();
        assert!(matches!(
            folder.entry("hylla.work@main/comment/fixture"),
            Err(PipelineError::Approval(_))
        ));
        std::fs::write(dir.path().join("skill-leaf.txt"), b"tampered").unwrap();
        assert!(matches!(
            actual.revalidate(&mut folder),
            Err(PipelineError::Drift(_))
        ));
    }

    #[test]
    fn folder_capture_selects_and_revalidates_refreshed_manifest() {
        let (dir, mut manifest) = folder_fixture();
        let root = dir.path().canonicalize().unwrap();
        let refreshed = root.join("manifest-refreshed.json");
        manifest["source_set"]["version"] = "refreshed-version".into();
        std::fs::write(&refreshed, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let mut folder = super::super::board_folder::FolderBoard::open_with_manifest(
            &root,
            "selection",
            "manifest-refreshed.json",
        )
        .unwrap();
        assert_eq!(
            folder.card("selection").unwrap().version,
            "refreshed-version"
        );
        assert_eq!(
            open_capture(&dir)
                .unwrap()
                .card("selection")
                .unwrap()
                .version,
            "opaque-version"
        );
        let prepared = propose(&mut folder, "selection").unwrap();
        prepared.revalidate(&mut folder).unwrap();
        std::fs::write(root.join("manifest.json"), b"unselected manifest changed").unwrap();
        prepared.revalidate(&mut folder).unwrap();
        std::fs::write(&refreshed, b"tampered manifest").unwrap();
        assert!(matches!(
            prepared.revalidate(&mut folder),
            Err(PipelineError::Drift(_))
        ));
        std::fs::write(&refreshed, serde_json::to_vec(&manifest).unwrap()).unwrap();
        prepared.revalidate(&mut folder).unwrap();
        std::fs::write(root.join("skill-leaf.txt"), b"tampered body").unwrap();
        assert!(matches!(
            prepared.revalidate(&mut folder),
            Err(PipelineError::Drift(_))
        ));
    }

    #[test]
    fn folder_capture_refuses_unsafe_manifest_filenames() {
        let (dir, _) = folder_fixture();
        let root = dir.path().canonicalize().unwrap();
        for filename in [
            "",
            ".",
            "..",
            "../manifest.json",
            "/manifest.json",
            "nested/manifest.json",
            "./manifest.json",
            "manifest.json/",
            "nested/../manifest.json",
        ] {
            assert!(
                super::super::board_folder::FolderBoard::open_with_manifest(
                    &root,
                    "selection",
                    filename,
                )
                .is_err(),
                "{filename:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn folder_capture_refuses_selected_manifest_symlinks() {
        let (dir, _) = folder_fixture();
        let root = dir.path().canonicalize().unwrap();
        std::os::unix::fs::symlink(
            root.join("manifest.json"),
            root.join("manifest-refreshed.json"),
        )
        .unwrap();
        assert!(
            super::super::board_folder::FolderBoard::open_with_manifest(
                &root,
                "selection",
                "manifest-refreshed.json",
            )
            .is_err()
        );
    }

    #[test]
    fn folder_capture_rejects_hash_identity_membership_paths_and_unknown_fields() {
        for mutation in 0..10 {
            let (dir, mut manifest) = folder_fixture();
            match mutation {
                0 => manifest["selected_content"][0]["body_sha256"] = "bad".into(),
                1 => manifest["source_set"]["version"] = " ".into(),
                2 => manifest["source_set"]["node_id"] = "wrong".into(),
                3 => {
                    manifest["selected_content"].as_array_mut().unwrap().pop();
                }
                4 => {
                    let duplicate = manifest["selected_content"][0].clone();
                    manifest["selected_content"]
                        .as_array_mut()
                        .unwrap()
                        .push(duplicate);
                }
                5 => manifest["selected_content"][0]["body_file"] = "../outside.txt".into(),
                6 => manifest["selected_content"][0]["body_file"] = "/outside.txt".into(),
                7 => manifest["unexpected"] = true.into(),
                8 => manifest["selected_content"][0]["unexpected"] = true.into(),
                9 => manifest["selected_content"][0]["body_file"] = "missing.txt".into(),
                _ => unreachable!(),
            }
            write_capture(&dir, &manifest);
            assert!(open_capture(&dir).is_err(), "mutation {mutation}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn folder_capture_refuses_symlink_body_and_manifest_drift() {
        let (dir, mut manifest) = folder_fixture();
        std::os::unix::fs::symlink(
            dir.path().join("shared-key.txt"),
            dir.path().join("link.txt"),
        )
        .unwrap();
        manifest["selected_content"][0]["body_file"] = "link.txt".into();
        write_capture(&dir, &manifest);
        assert!(open_capture(&dir).is_err());
        let (dir, mut manifest) = folder_fixture();
        let mut folder = open_capture(&dir).unwrap();
        manifest["source_set"]["version"] = "other-opaque-version".into();
        write_capture(&dir, &manifest);
        assert!(matches!(
            folder.card("selection"),
            Err(PipelineError::Drift(_))
        ));
    }

    fn prepared(f: &mut ProtocolFixture) -> Result<ApprovedPrepared, PipelineError> {
        prepare(f, "selection", "hylla.work@main/comment/fixture")
    }

    #[test]
    fn protocol_fixture_reaches_real_renderer_and_exact_membership() {
        let mut f = fixture();
        let p = prepared(&mut f).unwrap();
        assert_eq!(
            p.files.keys().map(String::as_str).collect::<Vec<_>>(),
            [".claude/skills/fixture/SKILL.md"]
        );
        let skill = std::str::from_utf8(&p.files[".claude/skills/fixture/SKILL.md"]).unwrap();
        assert!(skill.contains("Conditional: use build for resources, not always."));
        assert!(skill.contains("Task prose.\r\nKeep both lines."));
        assert_eq!(p.pins().count(), 5);
        assert_eq!(p.warning(), "Revocation is not detected.");
        assert_eq!(f.reads.len(), 12);
        assert!(f.reads.iter().all(|s| s.starts_with("hylla_card_get:")
            || s == "hylla_board_entry_get:hylla.work@main/comment/fixture"));
    }

    #[test]
    fn artifact_verification_rejects_omitted_extra_and_forged_hash_content() {
        let p = prepared(&mut fixture()).unwrap();
        assert!(p.verify_artifacts(p.files()).is_ok());
        let skill = ".claude/skills/fixture/SKILL.md";
        let mut artifacts = p.files().clone();
        artifacts.remove(skill);
        assert!(p.verify_artifacts(&artifacts).is_err());
        let mut artifacts = p.files().clone();
        artifacts.insert(".claude/settings.json".into(), b"{}".to_vec());
        assert!(p.verify_artifacts(&artifacts).is_err());
        // AGENTS.md is spliced, never a whole-file artifact, so the plan never names it.
        let mut artifacts = p.files().clone();
        artifacts.insert("AGENTS.md".into(), b"# Agents\n".to_vec());
        assert!(p.verify_artifacts(&artifacts).is_err());
        let mut artifacts = p.files().clone();
        artifacts.insert(skill.into(), b"forged".to_vec());
        let mut forged = p.manifest();
        forged
            .files
            .insert(skill.into(), board_source::body_sha256(b"forged"));
        assert!(p.verify_artifacts(&artifacts).is_err());
        assert_ne!(forged.files, p.manifest().files);
        assert_eq!(p.manifest().files.len(), 1);
    }

    #[test]
    fn protocol_metadata_and_missing_reads_refuse_before_render() {
        for (from, to) in [
            ("role_constitutions", "backlog"),
            ("\"archived\":false", "\"archived\":true"),
            (
                "hylla.work@main/card/shared-leaf",
                "hylla.work@main/card/other",
            ),
        ] {
            let mut f = fixture();
            let wire = f.cards.get_mut("shared-leaf").unwrap();
            *wire = wire.replace(from, to);
            assert!(matches!(prepared(&mut f), Err(PipelineError::Identity(_))));
        }
        let mut f = fixture();
        f.cards.remove("shared-leaf");
        assert!(matches!(prepared(&mut f), Err(PipelineError::Read(_))));
    }

    #[test]
    fn role_scoped_required_child_cannot_leak_to_shared() {
        let mut f = fixture();
        let mut value: serde_json::Value = serde_json::from_str(&f.cards["shared-leaf"]).unwrap();
        value["body"] = value["body"]
            .as_str()
            .unwrap()
            .replace("applies_to='all'", "applies_to='roles'")
            .replace("roles=[]", "roles=['builder']")
            .into();
        f.cards.insert("shared-leaf".into(), value.to_string());
        assert!(matches!(prepared(&mut f), Err(PipelineError::Scope(_))));
    }

    #[test]
    fn revalidation_rejects_version_body_and_approval_drift() {
        for mode in 0..3 {
            let mut f = fixture();
            let p = prepared(&mut f).unwrap();
            if mode == 2 {
                f.entry = f
                    .entry
                    .replace("\"author\":\"orch\"", "\"author\":\"other\"");
            } else {
                let wire = f.cards.get_mut("shared-leaf").unwrap();
                *wire = if mode == 0 {
                    wire.replace("opaque-version", "new-version")
                } else {
                    wire.replace("Keep every rule.", "Keep fewer rules.")
                };
            }
            assert!(matches!(p.revalidate(&mut f), Err(PipelineError::Drift(_))));
        }
    }

    #[test]
    fn required_header_fields_never_default_to_empty_scope_or_edges() {
        let f = fixture();
        let card: Card = serde_json::from_str(&f.cards["skill-leaf"]).unwrap();
        let source: Card = serde_json::from_str(&f.cards["selection"]).unwrap();
        let source = board_source::parse_source_set(&source.body).unwrap();
        for line in [
            "schema_version=1\n",
            "type='rule'\n",
            "applies_to='all'\n",
            "roles=[]\n",
            "requires=[]\n",
        ] {
            let mut c = card.clone();
            assert!(c.body.contains(line));
            c.body = c.body.replace(line, "");
            assert!(
                matches!(content(c, &source), Err(PipelineError::Header(_))),
                "accepted absent {line}"
            );
        }
        let mut nameless = card.clone();
        nameless.body = nameless.body.replace("name='skill-leaf'\n", "");
        let nameless = content(nameless, &source).unwrap();
        assert_eq!(nameless.name, card.card_id);
        let c = content(card, &source).unwrap();
        assert_eq!(c.name, "skill-leaf");
        assert_eq!(nameless.prose, c.prose);
        assert!(c.prose.ends_with("Task prose.\r\nKeep both lines."));
    }

    #[test]
    fn explicit_and_fallback_rule_identities_cannot_collide() {
        for nameless_key in [None, Some("shared-leaf"), Some("skill-leaf")] {
            let mut f = fixture();
            for key in ["shared-leaf", "skill-leaf"] {
                let mut card: serde_json::Value = serde_json::from_str(&f.cards[key]).unwrap();
                let declaration = format!("name='{key}'\n");
                let replacement = if nameless_key == Some(key) {
                    String::new()
                } else {
                    format!("name='{}'\n", nameless_key.unwrap_or("duplicate-leaf"))
                };
                let body = card["body"].as_str().unwrap();
                assert!(body.contains(&declaration));
                card["body"] = body.replace(&declaration, &replacement).into();
                f.cards.insert(key.into(), card.to_string());
            }
            assert!(
                matches!(propose(&mut f, "selection"), Err(PipelineError::Header(_))),
                "accepted identity collision with fallback {nameless_key:?}"
            );
        }
    }

    #[test]
    fn closure_headers_scope_and_approval_are_discriminating() {
        for (key, from, to, expected) in [
            (
                "shared-leaf",
                "requires=[]",
                "requires=['skill-key']",
                "header",
            ),
            (
                "skill-key",
                "['shared-key', 'skill-leaf']",
                "['shared-key', 'missing']",
                "membership",
            ),
            (
                "skill-key",
                "['shared-key', 'skill-leaf']",
                "['shared-key', 'skill-key', 'skill-leaf']",
                "cycle",
            ),
            (
                "skill-leaf",
                "applies_to='all'",
                "applies_to='unknown'",
                "header",
            ),
            (
                "skill-leaf",
                "name='skill-leaf'",
                "name='shared-leaf'",
                "header",
            ),
            ("skill-leaf", "roles=[]", "roles=['builder']", "header"),
            (
                "skill-leaf",
                "schema_version=1",
                "schema_version=2",
                "header",
            ),
        ] {
            let mut f = fixture();
            let mut value: serde_json::Value = serde_json::from_str(&f.cards[key]).unwrap();
            let body = value["body"].as_str().unwrap();
            assert!(body.contains(from));
            value["body"] = body.replace(from, to).into();
            f.cards.insert(key.into(), value.to_string());
            let error = prepared(&mut f).err().expect("must refuse");
            assert!(
                match expected {
                    "header" => matches!(error, PipelineError::Header(_)),
                    "membership" => matches!(error, PipelineError::Membership(_)),
                    "cycle" => matches!(error, PipelineError::Cycle(_)),
                    _ => false,
                },
                "wrong refusal: {error:?}"
            );
        }
        let mut f = fixture();
        f.entry = f
            .entry
            .replace("\"author\":\"orch\"", "\"author\":\"other\"");
        assert!(matches!(prepared(&mut f), Err(PipelineError::Approval(_))));
    }

    #[test]
    fn selected_membership_refuses_disconnected_and_unselected_content() {
        for (from, to) in [
            (
                "'shared-key','shared-leaf','skill-key','skill-leaf'",
                "'shared-key','shared-leaf','skill-key'",
            ),
            ("['shared-key', 'skill-leaf']", "['shared-key']"),
        ] {
            let mut f = fixture();
            let key = if from.starts_with("[") {
                "skill-key"
            } else {
                "selection"
            };
            let mut value: serde_json::Value = serde_json::from_str(&f.cards[key]).unwrap();
            let body = value["body"].as_str().unwrap();
            assert!(body.contains(from));
            value["body"] = body.replace(from, to).into();
            f.cards.insert(key.into(), value.to_string());
            assert!(matches!(
                prepared(&mut f),
                Err(PipelineError::Membership(_))
            ));
        }
    }

    #[test]
    fn exact_body_hash_includes_frontmatter_and_large_payload() {
        let mut f = fixture();
        let mut c: Card = serde_json::from_str(&f.cards["shared-leaf"]).unwrap();
        let old = pin(&c);
        c.body.push_str(&"λ".repeat(600_000));
        assert_ne!(pin(&c), old);
        // The protocol boundary must not truncate a realistic body at common pipe buffer sizes.
        let wire = serde_json::json!({"card_id":c.card_id,"node_id":c.node_id,"title":c.title,"body":c.body,"version":c.version,"column":c.column,"archived":c.archived}).to_string();
        assert!(wire.len() > 1_048_576);
        f.cards.insert("shared-leaf".into(), wire);
        assert!(matches!(prepared(&mut f), Err(PipelineError::Approval(_))));
    }
}

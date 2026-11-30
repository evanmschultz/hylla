//! The contributor constitution document (`.hylla/constitutions.json`): its exact parse, its
//! checks and the Markdown each part renders to. The launcher and `cargo xtask constitution` read
//! it through this one module, so both see the same rules from the same bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The tracked document, relative to the checkout.
pub const DOCUMENT: &str = ".hylla/constitutions.json";
/// The one format this module reads.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub format: u32,
    pub digest: String,
    pub budget: Budget,
    /// Every role a session may name; a role constitution may cover only these.
    pub roles: Vec<String>,
    pub constitutions: Vec<Constitution>,
    pub skills: Vec<Skill>,
}

/// What a role may cost at cold start, declared by the document, never by this code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub max_tokens: u64,
    pub max_window_share: f64,
    pub compact_window: u64,
    /// Claude Code's cap on one hook's `additionalContext`, in characters.
    pub hook_char_cap: usize,
    /// Claude Code's cap on a skill's description in the skill listing, in characters.
    pub skill_description_cap: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Constitution {
    pub id: String,
    pub title: String,
    /// The one constitution every role loads; a shared one names no roles.
    pub shared: bool,
    #[serde(default)]
    pub roles: Vec<String>,
    pub index: String,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub title: String,
    pub body: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub name: String,
    pub title: String,
    /// The skill listing's description: when to load it.
    pub trigger: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disable_model_invocation: bool,
    pub index: String,
    /// Constitution ids and skill names this skill relies on.
    #[serde(default)]
    pub requires: Vec<String>,
    /// The roles whose agents get this skill when none is chosen by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    pub rules: Vec<Rule>,
}

#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parsing {path}: {source}")]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("serializing the document: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("{path} is refused:\n  {}", defects.join("\n  "))]
    Defective { path: PathBuf, defects: Vec<String> },
}

/// Reads `<root>/.hylla/constitutions.json` exactly; no check beyond the parse.
pub fn load(root: &Path) -> Result<Document, DocumentError> {
    let path = root.join(DOCUMENT);
    let text = std::fs::read_to_string(&path).map_err(|source| DocumentError::Read {
        path: path.clone(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| DocumentError::Parse { path, source })
}

/// Reads the document and refuses it, every defect named, unless it is valid.
pub fn load_valid(root: &Path) -> Result<Document, DocumentError> {
    let doc = load(root)?;
    let defects = document_defects(&doc, false)?;
    if !defects.is_empty() {
        return Err(DocumentError::Defective {
            path: root.join(DOCUMENT),
            defects,
        });
    }
    Ok(doc)
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The digest of everything but the digest field itself.
pub fn content_digest(doc: &Document) -> Result<String, serde_json::Error> {
    let mut unsealed = doc.clone();
    unsealed.digest = String::new();
    Ok(sha256(&serde_json::to_vec(&unsealed)?))
}

pub fn is_slug(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Every defect of `doc`, each named; empty when it is valid. `shared_references` admits one rule
/// carried, identical, by more than one owner.
pub fn document_defects(
    doc: &Document,
    shared_references: bool,
) -> Result<Vec<String>, serde_json::Error> {
    let mut bad = Vec::new();
    if doc.format != FORMAT {
        bad.push(format!(
            "format is {}, this verb reads {FORMAT}",
            doc.format
        ));
    }
    if doc.digest != content_digest(doc)? {
        bad.push(format!(
            "the digest is not the content's: run `cargo xtask constitution seal` on {DOCUMENT}"
        ));
    }
    let b = &doc.budget;
    if b.max_tokens == 0
        || b.compact_window == 0
        || b.hook_char_cap == 0
        || b.skill_description_cap == 0
    {
        bad.push("every budget figure must be above zero".to_owned());
    }
    if !(b.max_window_share > 0.0 && b.max_window_share <= 1.0) {
        bad.push(format!(
            "max_window_share {} is not in (0, 1]",
            b.max_window_share
        ));
    }
    let mut names = BTreeSet::new();
    let slug = |what: &str, name: &str, bad: &mut Vec<String>| {
        if !is_slug(name) {
            bad.push(format!(
                "{what} {name:?} is not a plain slug ([a-z0-9][a-z0-9-]*)"
            ));
        }
    };
    let roles: BTreeSet<&str> = doc.roles.iter().map(String::as_str).collect();
    if roles.len() != doc.roles.len() {
        bad.push("a role is listed twice".to_owned());
    }
    for r in &doc.roles {
        slug("role", r, &mut bad);
    }
    let shared = doc.constitutions.iter().filter(|c| c.shared).count();
    if shared != 1 {
        bad.push(format!(
            "exactly one constitution must be shared, found {shared}"
        ));
    }
    let mut rule_ids = BTreeMap::new();
    let mut rules = |owner: &str, list: &[Rule], bad: &mut Vec<String>| {
        if list.is_empty() {
            bad.push(format!("{owner} holds no rule"));
        }
        let mut local_ids = BTreeSet::new();
        for r in list {
            if !local_ids.insert(r.id.as_str()) {
                bad.push(format!("rule id {:?} is used twice in {owner}", r.id));
            }
            if !is_slug(&r.id) {
                bad.push(format!("rule id {:?} in {owner} is not a plain slug", r.id));
            }
            if let Some(previous) = rule_ids.insert(r.id.clone(), r.clone())
                && (!shared_references || previous != *r)
            {
                bad.push(format!("rule id {:?} is used twice", r.id));
            }
            if r.title.trim().is_empty() || r.body.trim().is_empty() || r.source.trim().is_empty() {
                bad.push(format!(
                    "rule {:?} in {owner} has an empty title, body or source",
                    r.id
                ));
            }
        }
    };
    for c in &doc.constitutions {
        slug("constitution id", &c.id, &mut bad);
        if !names.insert(c.id.clone()) {
            bad.push(format!("the name {:?} is used twice", c.id));
        }
        if c.shared && !c.roles.is_empty() {
            bad.push(format!("the shared constitution {:?} names roles", c.id));
        }
        if !c.shared && c.roles.is_empty() {
            bad.push(format!(
                "constitution {:?} is neither shared nor for any role",
                c.id
            ));
        }
        for r in &c.roles {
            if !roles.contains(r.as_str()) {
                bad.push(format!(
                    "constitution {:?} names the undeclared role {r:?}",
                    c.id
                ));
            }
        }
        if c.title.trim().is_empty() || c.index.trim().is_empty() {
            bad.push(format!(
                "constitution {:?} has an empty title or index",
                c.id
            ));
        }
        rules(&format!("constitution {:?}", c.id), &c.rules, &mut bad);
    }
    for s in &doc.skills {
        slug("skill name", &s.name, &mut bad);
        if !names.insert(s.name.clone()) {
            bad.push(format!("the name {:?} is used twice", s.name));
        }
        if s.title.trim().is_empty() || s.index.trim().is_empty() || s.trigger.trim().is_empty() {
            bad.push(format!(
                "skill {:?} has an empty title, index or trigger",
                s.name
            ));
        }
        if s.trigger.contains('\n') {
            bad.push(format!(
                "skill {:?}'s trigger spans lines; the description is one line",
                s.name
            ));
        }
        if s.trigger.chars().count() > b.skill_description_cap {
            bad.push(format!(
                "skill {:?}'s trigger is {} characters, over the listing's {}",
                s.name,
                s.trigger.chars().count(),
                b.skill_description_cap
            ));
        }
        for r in &s.roles {
            if !roles.contains(r.as_str()) {
                bad.push(format!(
                    "skill {:?} names the undeclared role {r:?}",
                    s.name
                ));
            }
        }
        rules(&format!("skill {:?}", s.name), &s.rules, &mut bad);
    }
    for s in &doc.skills {
        for r in &s.requires {
            if r == &s.name {
                bad.push(format!("skill {:?} requires itself", s.name));
            } else if !names.contains(r) {
                bad.push(format!(
                    "skill {:?} requires {r:?}, which names nothing",
                    s.name
                ));
            }
        }
    }
    Ok(bad)
}

// A rule's source stays in the document for the audit of the developer's words; written
// files carry only the rule.
fn rule_md(out: &mut String, r: &Rule) {
    out.push_str(&format!(
        "\n## {} (rule {})\n\n{}\n",
        r.title,
        r.id,
        r.body.trim()
    ));
}

pub fn constitution_md(c: &Constitution) -> String {
    let mut out = format!("# {}\n\n{}\n", c.title, c.index.trim());
    for r in &c.rules {
        rule_md(&mut out, r);
    }
    out
}

/// The shared constitution with each rule's id; only this crate's tests call it today.
pub fn shared_md(doc: &Document) -> String {
    doc.constitutions
        .iter()
        .find(|c| c.shared)
        .map(constitution_md)
        .expect("a valid document has one shared constitution")
}

/// The role file for `role`, or None for a role with only the shared constitution.
pub fn role_md(doc: &Document, role: &str) -> Option<String> {
    let parts: Vec<String> = doc
        .constitutions
        .iter()
        .filter(|c| !c.shared && c.roles.iter().any(|r| r == role))
        .map(constitution_md)
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Whether any constitution beyond the shared one is for `role`.
pub fn has_role_part(doc: &Document, role: &str) -> bool {
    doc.constitutions
        .iter()
        .any(|c| !c.shared && c.roles.iter().any(|r| r == role))
}

/// The skills the document gives `role`, in document order, with every skill they require
/// added; empty when no skill names the role.
pub fn role_skills(doc: &Document, role: &str) -> Vec<String> {
    let mut chosen: Vec<String> = doc
        .skills
        .iter()
        .filter(|s| s.roles.iter().any(|r| r == role))
        .map(|s| s.name.clone())
        .collect();
    let mut i = 0;
    while i < chosen.len() {
        let wants = doc
            .skills
            .iter()
            .find(|s| s.name == chosen[i])
            .map(|s| s.requires.clone())
            .unwrap_or_default();
        for want in wants {
            if doc.skills.iter().any(|s| s.name == want) && !chosen.contains(&want) {
                chosen.push(want);
            }
        }
        i += 1;
    }
    chosen
}

pub fn skill_md(s: &Skill) -> String {
    let mut out = format!("---\nname: {}\ndescription: {}\n", s.name, s.trigger);
    if s.disable_model_invocation {
        out.push_str("disable-model-invocation: true\n");
    }
    out.push_str(&format!("---\n\n# {}\n\n{}\n", s.title, s.index.trim()));
    if !s.requires.is_empty() {
        out.push_str(&format!("\nRequires: {}.\n", s.requires.join(", ")));
    }
    for r in &s.rules {
        rule_md(&mut out, r);
    }
    out
}

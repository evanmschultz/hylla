//! The Markdown an agent home carries. An agent needs the rules, not where they came from, so
//! these renderers drop every rule's id and source; the full renderers in
//! [`crate::constitution`] keep them for the tracked files.

use crate::constitution::{Constitution, Document, Rule, Skill};

fn rule_md(out: &mut String, r: &Rule) {
    out.push_str(&format!("\n## {}\n\n{}\n", r.title, r.body.trim()));
}

fn constitution_md(out: &mut String, c: &Constitution) {
    out.push_str(&format!("# {}\n\n{}\n", c.title, c.index.trim()));
    for r in &c.rules {
        rule_md(out, r);
    }
}

/// AGENTS.md for `role`: the shared constitution, then each constitution for the role.
pub fn agents_md(doc: &Document, role: &str) -> String {
    let mut out = String::new();
    for c in doc.constitutions.iter().filter(|c| c.shared) {
        constitution_md(&mut out, c);
    }
    for c in doc
        .constitutions
        .iter()
        .filter(|c| !c.shared && c.roles.iter().any(|r| r == role))
    {
        out.push('\n');
        constitution_md(&mut out, c);
    }
    out
}

/// A skill's SKILL.md: the same front matter the tracked file carries, then its rules.
pub fn skill_md_light(s: &Skill) -> String {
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

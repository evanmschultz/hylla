//! The builtin-tool floor a route DECLARES (DL-304 item 1).
//!
//! A compiled constant a user cannot override is a HYLLA.md §1 violation even
//! when its value is the one we want, so the floor arrives as data: the route's
//! `deny_set_ref` names an editable deny set in `settings.db`, the resolve layer
//! reads it, and the adapter stamps exactly what it was handed.
//!
//! DL-197 splits what a deny set buys. CONTEXT MINIMALITY needs the adapter to
//! actually REMOVE the tool from the advertised set; AUTHORITY GATING is the
//! lagom seal plus pinned arguments and never deny-by-name. A harness whose only
//! deny surface is an approval gate therefore buys the first of those NOTHING,
//! which is why an adapter with no per-tool deny surface at all refuses a
//! non-empty set ([`crate::AdapterError::DenySetUnsupported`]) instead of
//! accepting a declaration it cannot honour.
//!
//! Beyond the deny list the asset may declare the rest of a spawned agent's
//! floor: an ALLOWLIST, harness launch flags, generated-settings keys, and the
//! argv the floor VOUCHES FOR. Those are harness-specific by nature, so only an
//! adapter that can honour them accepts them; the others refuse by field name
//! ([`crate::AdapterError::FloorFieldUnsupported`]).
//!
//! [`BuiltinDenySet::argv_allow`] and [`BuiltinDenySet::config_allow`] invert
//! the direction of the others. A deny list names what to remove; these name
//! what a declaration is TRUSTED to pass through, and an adapter honouring them
//! refuses every token they do not cover. An enumeration of known-bad spellings
//! is not a guard — undecidable must deny.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A spawned agent's declared builtin-tool floor, in DECLARED order.
///
/// Order is preserved rather than sorted: the generated config is snapshotted,
/// and re-ordering a user's declaration would make the file disagree with the
/// asset it came from.
///
/// EMPTY IS LEGAL AND MEANS EMPTY — a spawned agent with its harness's full
/// builtin surface, shell included (DL-304 item 1a). It is never a stand-in for
/// "undeclared": an absent `deny_set_ref` never reaches this type, because the
/// resolve layer refuses it.
///
/// No `Default`: a route that forgot its floor would otherwise get the empty one
/// and record it as a choice. Every empty floor is spelled at its call site.
///
/// ```
/// let _ = hylla_harness::BuiltinDenySet::new(Vec::new());
/// ```
///
/// ```compile_fail
/// let _ = hylla_harness::BuiltinDenySet::default();
/// ```
///
/// `Serialize` so the audit row carries every field by construction — a field
/// added here and missed by a hand-written record would be a floor applied and
/// never audited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuiltinDenySet {
    deny: Vec<String>,
    allow: Vec<String>,
    args: Vec<String>,
    settings: Map<String, Value>,
    argv_allow: Vec<String>,
    config_allow: Vec<String>,
}

impl BuiltinDenySet {
    /// Wraps a declared deny list verbatim, declaring nothing else.
    #[must_use]
    pub fn new(tools: Vec<String>) -> Self {
        Self {
            deny: tools,
            allow: Vec::new(),
            args: Vec::new(),
            settings: Map::new(),
            argv_allow: Vec::new(),
            config_allow: Vec::new(),
        }
    }

    /// The whole floor as the audit row's JSON object, one key per field.
    #[must_use]
    pub fn audit_json(&self) -> String {
        serde_json::to_string(self)
            .expect("strings and a JSON map always serialize: no non-string key, no fallible impl")
    }

    /// The declared tool names to deny.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.deny
    }

    /// Whether the declaration denies nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.deny.is_empty()
    }

    /// Tool rules the harness may run without asking. Under a refuse-unless-allowed
    /// permission mode this list IS the floor: a tool it does not name is refused.
    #[must_use]
    pub fn allow(&self) -> &[String] {
        &self.allow
    }

    /// Harness launch flags, appended verbatim — where inheritance of the parent's
    /// settings, hooks, skills and builtin tools is switched off.
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Extra keys for the harness's generated settings file.
    #[must_use]
    pub fn settings(&self) -> &Map<String, Value> {
        &self.settings
    }

    /// Argv tokens a declaration may pass through to this harness (DL-375). A
    /// dash-led entry covers the flag it names whatever value is ATTACHED to it
    /// with `=`; a bare entry covers that token verbatim. Case is not folded —
    /// a short flag and its opposite case are different flags.
    #[must_use]
    pub fn argv_allow(&self) -> &[String] {
        &self.argv_allow
    }

    /// Config keys a declaration may set on this harness's own config surface.
    /// An entry covers that dotted key and everything beneath it. Codex's
    /// alone: it is the only harness we spawn that takes `-c key=value`.
    #[must_use]
    pub fn config_allow(&self) -> &[String] {
        &self.config_allow
    }

    /// The first floor field beyond `deny` this declaration sets that `honoured`
    /// does not name. An adapter refuses on it BY NAME, because a floor field
    /// silently ignored is a floor nobody applied.
    ///
    /// The array below is the ONE list of non-`deny` fields; a field added to the
    /// document and not to it would be unrefusable by every adapter.
    #[must_use]
    pub fn first_unhonoured_field(&self, honoured: &[&str]) -> Option<&'static str> {
        [
            ("allow", !self.allow.is_empty()),
            ("args", !self.args.is_empty()),
            ("settings", !self.settings.is_empty()),
            ("argv_allow", !self.argv_allow.is_empty()),
            ("config_allow", !self.config_allow.is_empty()),
        ]
        .into_iter()
        .find(|(name, set)| *set && !honoured.contains(name))
        .map(|(name, _)| name)
    }

    /// The first floor field beyond `deny` this declaration sets, if any.
    #[must_use]
    pub fn first_non_deny_field(&self) -> Option<&'static str> {
        self.first_unhonoured_field(&[])
    }
}

/// The declared floor as the resolve layer hands it over. The stored form and
/// its write-time rules belong to `settings.db`; this crate reads no settings,
/// so the caller builds one of these from what it resolved.
///
/// `deny_unknown_fields` so a misspelled key is a refusal rather than a document
/// that parses to an EMPTY floor — silently handing an agent the full builtin
/// surface is the failure mode this shape exists to prevent. `deny` stays
/// required for the same reason; the other fields are optional because an
/// absent one declares nothing.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenySetDocument {
    /// Tool names, in the spelling the target harness uses. No normalization:
    /// approval lookup is an exact match in every harness we ship an adapter for,
    /// so a case-folded key would be INERT (the `ast-edit`/`ast_edit` hole).
    pub deny: Vec<String>,
    /// Tool rules the harness may run without asking.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Harness launch flags, appended verbatim.
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra keys for the generated settings file.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// Argv tokens the declaration vouches for. ABSENT MEANS VOUCHES NOTHING, so
    /// an adapter honouring this field refuses every declared token — the safe
    /// direction for a field a document may simply not have reached yet.
    #[serde(default)]
    pub argv_allow: Vec<String>,
    /// Config keys the declaration vouches for, with the same absent-means-none
    /// reading.
    #[serde(default)]
    pub config_allow: Vec<String>,
}

/// The shipped deny sets, as `hylla-settings` compiles them in.
#[cfg(test)]
const SHIPPED_DENY_SETS: &str = include_str!("../../hylla-settings/seed/deny_sets.json");

/// The shipped deny set `name`, parsed through the production deserializer.
///
/// WHY A TEST MAY NOT RESTATE ONE: a hand copy does not move when the shipped
/// set moves, so every negative arm keeps passing while the vouch list the gate
/// is made of grows. Measured — adding `--dangerously-skip-permissions` to the
/// claude floor left the whole crate green.
#[cfg(test)]
pub(crate) fn shipped_floor(name: &str) -> BuiltinDenySet {
    let seeds: Vec<Value> =
        serde_json::from_str(SHIPPED_DENY_SETS).expect("the shipped deny sets parse");
    let entry = seeds
        .into_iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no shipped deny set {name:?}"));
    let floor: BuiltinDenySet =
        serde_json::from_value::<DenySetDocument>(entry["deny_set"].clone())
            .expect("a shipped floor parses")
            .into();
    floor
        .check_env()
        .expect("a shipped floor declares only listed env switches");
    floor
}

/// The env switches a floor's `[settings.env]` may set (DL-387 item 4, amending
/// DL-164 for these names only). Each turns a harness feature OFF and carries no
/// secret, so its value may live in a tracked file. Every other name stays
/// refused: a declared env value has its home in the environment, never on disk.
///
/// Each is Claude Code's own variable (code.claude.com/docs/en/env-vars).
pub const FLOOR_ENV_SWITCHES: [&str; 5] = [
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "CLAUDE_CODE_DISABLE_CLAUDE_MDS",
    "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS",
    "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS",
    "CLAUDE_CODE_DISABLE_CRON",
];

/// The one value a listed switch may carry. A free value would let a listed name
/// carry arbitrary bytes to disk, which is the thing the refusal exists to stop.
pub const FLOOR_ENV_SWITCH_ON: &str = "1";

/// Why a floor's `[settings.env]` was refused. Names the VARIABLE and never its
/// value, which is the half that may be a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FloorEnvError {
    /// `env` is present but is not a table of name = value pairs.
    #[error("floor `[settings.env]` must be a table of NAME = \"1\" switches")]
    NotATable,
    /// A name off [`FLOOR_ENV_SWITCHES`].
    #[error(
        "floor `[settings.env]` sets `{name}`, which is not a listed non-secret switch; a declared \
         env value is refused unless its name is one of: {allowed}"
    )]
    UnlistedName {
        /// The refused variable name.
        name: String,
        /// The listed names, comma-joined.
        allowed: String,
    },
    /// A listed name carrying anything but [`FLOOR_ENV_SWITCH_ON`].
    #[error("floor `[settings.env]` `{name}` must be the string \"1\"")]
    UnsupportedValue {
        /// The variable whose value was refused.
        name: String,
    },
}

impl BuiltinDenySet {
    /// Refuses any `[settings.env]` entry that is not a listed switch set to `"1"`.
    /// Run by the loader, so a bad asset fails before a route resolves, and again
    /// by every adapter that writes `settings`, so a floor built any other way
    /// cannot carry a value to disk either.
    ///
    /// # Errors
    /// [`FloorEnvError`] naming the first offending variable.
    pub fn check_env(&self) -> Result<(), FloorEnvError> {
        check_floor_env(&self.settings)
    }
}

fn check_floor_env(settings: &Map<String, Value>) -> Result<(), FloorEnvError> {
    let Some(env) = settings.get("env") else {
        return Ok(());
    };
    let Value::Object(env) = env else {
        return Err(FloorEnvError::NotATable);
    };
    for (name, value) in env {
        if !FLOOR_ENV_SWITCHES.contains(&name.as_str()) {
            return Err(FloorEnvError::UnlistedName {
                name: name.clone(),
                allowed: FLOOR_ENV_SWITCHES.join(", "),
            });
        }
        if value.as_str() != Some(FLOOR_ENV_SWITCH_ON) {
            return Err(FloorEnvError::UnsupportedValue { name: name.clone() });
        }
    }
    Ok(())
}

impl From<DenySetDocument> for BuiltinDenySet {
    fn from(doc: DenySetDocument) -> Self {
        Self {
            deny: doc.deny,
            allow: doc.allow,
            args: doc.args,
            settings: doc.settings,
            argv_allow: doc.argv_allow,
            config_allow: doc.config_allow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Result<BuiltinDenySet, FloorEnvError> {
        let floor: BuiltinDenySet = toml::from_str::<DenySetDocument>(body)
            .expect("the document parses")
            .into();
        floor.check_env().map(|()| floor)
    }

    #[test]
    fn every_listed_switch_set_to_one_is_accepted() {
        let body = FLOOR_ENV_SWITCHES
            .iter()
            .map(|name| format!("{name} = \"1\"\n"))
            .collect::<String>();
        let floor = parse(&format!("deny = []\n[settings.env]\n{body}")).expect("listed");
        assert_eq!(
            floor.settings()["env"]
                .as_object()
                .expect("env table")
                .len(),
            FLOOR_ENV_SWITCHES.len()
        );
    }

    /// The refusal names the variable and never echoes its value.
    #[test]
    fn a_name_off_the_list_is_refused_naming_the_variable_only() {
        let err = parse("deny = []\n[settings.env]\nANTHROPIC_API_KEY = \"sk-floor-leak\"\n")
            .expect_err("an unlisted name must refuse");
        let rendered = format!("{err} {err:?}");
        assert!(rendered.contains("ANTHROPIC_API_KEY"), "{rendered}");
        assert!(!rendered.contains("sk-floor-leak"), "{rendered}");
        assert!(matches!(err, FloorEnvError::UnlistedName { .. }), "{err:?}");
    }

    #[test]
    fn a_listed_switch_with_any_other_value_is_refused() {
        for value in ["\"0\"", "\"true\"", "\"sk-x\"", "1", "true"] {
            let err = parse(&format!(
                "deny = []\n[settings.env]\nCLAUDE_CODE_DISABLE_CRON = {value}\n"
            ))
            .expect_err("only \"1\" is accepted");
            assert_eq!(
                err,
                FloorEnvError::UnsupportedValue {
                    name: "CLAUDE_CODE_DISABLE_CRON".to_owned()
                },
                "{value}"
            );
        }
    }

    #[test]
    fn an_env_that_is_not_a_table_is_refused() {
        let err = parse("deny = []\n[settings]\nenv = \"CLAUDE_CODE_DISABLE_CRON=1\"\n")
            .expect_err("env must be a table");
        assert_eq!(err, FloorEnvError::NotATable);
    }

    /// `packaging/lagom/deny/*.toml` are readable copies of the shipped floors, and nothing reads
    /// them: a route names a deny set, resolved from `settings.db`, seeded from
    /// `seed/deny_sets.json`. A copy that drifts tells its reader a floor no agent runs under, so
    /// there is one per shipped set, none other, and each parses through the production
    /// deserializer to exactly the shipped floor.
    #[test]
    fn every_packaged_deny_toml_is_exactly_its_shipped_floor() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/lagom/deny");
        let seeds: Vec<Value> =
            serde_json::from_str(SHIPPED_DENY_SETS).expect("the shipped deny sets parse");
        let shipped: std::collections::BTreeSet<String> = seeds
            .iter()
            .map(|s| {
                s["name"]
                    .as_str()
                    .expect("a shipped set has a name")
                    .to_owned()
            })
            .collect();
        let packaged: std::collections::BTreeSet<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.expect("a directory entry").path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .map(|p| {
                p.file_stem()
                    .expect("a file name")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            packaged, shipped,
            "one packaged copy per shipped deny set, none other"
        );
        let drifted: Vec<String> = shipped
            .iter()
            .filter_map(|name| {
                let path = dir.join(format!("{name}.toml"));
                let body = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                let copy: BuiltinDenySet = toml::from_str::<DenySetDocument>(&body)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
                    .into();
                let floor = shipped_floor(name);
                (copy != floor)
                    .then(|| format!("{name}:\n  packaged {copy:?}\n  shipped  {floor:?}"))
            })
            .collect();
        assert!(
            drifted.is_empty(),
            "packaged copies differ from the shipped floors:\n{}",
            drifted.join("\n")
        );
    }
}

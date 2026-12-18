//! The start components and start profiles Hylla ships, and the way back to them.
//!
//! A shipped row is Hylla's only while `shipped_seed_rows` holds a record for
//! its set and name. A row of a shipped name with no record is the user's own,
//! whatever it holds, and no seed or reset writes over it. Hylla's rows follow
//! the conffile rule: an unedited row moves to a newer shipped body, an edited
//! one is kept and reported, a deleted one stays deleted, and a row no release
//! ships any more goes when it is unedited and no profile needs it.
//!
//! A seed decides first in a read-only pass, so a start with nothing to write
//! takes no write lock. When a row or record is due, it writes both sets and
//! their records in one `IMMEDIATE` transaction and checks, in it, every
//! profile its changes reach, so a seed that would break a profile writes
//! nothing at all.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value as Json;

use super::project::{
    project_profile_reads_user_component, project_profiles_reading_user_component,
};
use super::{
    ComponentDeclaration, ProfileDeclaration, RepoRows, StartEntry, StartPart, StartRowsError,
    StartScope, StartWord, breaks_profile, check_component, check_naming_profile, check_profile,
    check_project_profiles_reading, component_present, decode_entries, insert_component,
    insert_profile, naming_profile_fault, naming_profile_fault_in, profile_present,
    profiles_naming, remove_component, remove_profile, replace_component, replace_profile,
    screen_stored, stored_name, stored_words,
};
use crate::db::{Query, Transaction, TransactionBehavior, Value};
use crate::key_shape::key_like;
use crate::launcher_arguments::{Argument, Component, Part, Template};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::seed::{
    ShippedDifference, ShippedSeedReport, canonical_hash, insert_record, record_shipped, recorded,
    seed_record, shipped_row_id, unreadable, update_record,
};
use crate::util;
use crate::{
    ProfileFault, ProfileFaultKind, ProfileName, SealDriverError, SettingsDb, SettingsError,
};

/// The shipped start components: ordinary rows the user edits or removes like any other.
const SEED_START_COMPONENTS: &str = include_str!("../../seed/start_components.json");

/// The shipped start profiles, each naming shipped components.
const SEED_START_PROFILES: &str = include_str!("../../seed/start_profiles.json");

/// The set a shipped start component's `<set>/<name>` names.
pub(crate) const START_COMPONENT_SEED_SET: &str = "start_components";

/// The set a shipped start profile's `<set>/<name>` names.
pub(crate) const START_PROFILE_SEED_SET: &str = "start_profiles";

/// One shipped component as its seed file writes it. `deny_unknown_fields`, so a misspelled
/// key refuses the seed rather than shipping a row missing a field.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedComponent {
    name: String,
    declaration: ComponentDeclaration,
}

/// One shipped profile as its seed file writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedProfile {
    name: String,
    declaration: ProfileDeclaration,
}

/// A shipped component, parsed and checked, with the hash of its body.
struct ShippedComponent {
    name: ProfileName,
    words: Vec<StartWord>,
    hash: String,
}

/// A shipped profile, parsed and screened, with the hash of its body.
struct ShippedProfile {
    name: ProfileName,
    before: String,
    entries: Vec<StartEntry>,
    hash: String,
}

/// Both shipped sets of one release.
struct Shipped {
    components: Vec<ShippedComponent>,
    profiles: Vec<ShippedProfile>,
}

/// A stored row: `None` when there is none, `Some(Err(..))` when it does not read.
type Stored<T> = Option<Result<T, SettingsError>>;

/// The hash of a stored row: `None` when there is none, `Some(None)` when it does not
/// read, so it matches no hash.
type RowHash = Option<Option<String>>;

/// The body a component's hash covers, in the shape the store writes its words.
fn component_body(words: &[StartWord]) -> Json {
    serde_json::json!({ "words": words })
}

/// The body a profile's hash covers, in the shape the store writes its places.
fn profile_body<'a>(before: &str, places: impl IntoIterator<Item = (&'a str, bool)>) -> Json {
    let components: Vec<Json> = places
        .into_iter()
        .map(|(component, optional)| {
            serde_json::json!({ "component": component, "optional": optional })
        })
        .collect();
    serde_json::json!({ "before_text": before, "components": components })
}

/// A profile's places as its body names them.
fn entry_places(entries: &[StartEntry]) -> impl Iterator<Item = (&str, bool)> {
    entries.iter().map(|e| (e.component.as_str(), e.optional))
}

/// A shipped name. One the key screen refuses, or that is not a name in the form the store
/// writes, refuses the seed before anything is read.
fn shipped_name(set: &str, raw: &str) -> Result<ProfileName, StartRowsError> {
    if let Some(rule) = key_like(raw) {
        return Err(StartRowsError::KeyLikeName { rule });
    }
    stored_name(raw).ok_or_else(|| {
        SettingsError::CorruptRow(format!("the {set} seed holds the unusable name {raw:?}")).into()
    })
}

/// Refuses a seed that names one row twice: which body ships would depend on the file order.
fn named_once(
    set: &str,
    seen: &mut BTreeSet<ProfileName>,
    name: &ProfileName,
) -> Result<(), StartRowsError> {
    if seen.insert(name.clone()) {
        return Ok(());
    }
    Err(SettingsError::CorruptRow(format!("the {set} seed names {:?} twice", name.as_str())).into())
}

/// Parses a shipped component file. A component the store's own write would refuse refuses
/// the seed, so no shipped row holds what a user could not write.
fn parse_components(text: &str) -> Result<Vec<ShippedComponent>, StartRowsError> {
    let seeds: Vec<SeedComponent> = serde_json::from_str(text).map_err(SettingsError::from)?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(seeds.len());
    for seed in seeds {
        let name = shipped_name(START_COMPONENT_SEED_SET, &seed.name)?;
        named_once(START_COMPONENT_SEED_SET, &mut seen, &name)?;
        let words = seed.declaration.words;
        check_component(&name, &words)?;
        out.push(ShippedComponent {
            hash: canonical_hash(&component_body(&words))?,
            name,
            words,
        });
    }
    Ok(out)
}

/// Parses a shipped profile file. Every name and the before text pass the key screen here;
/// the whole profile is checked against the stored components when it is written.
fn parse_profiles(text: &str) -> Result<Vec<ShippedProfile>, StartRowsError> {
    let seeds: Vec<SeedProfile> = serde_json::from_str(text).map_err(SettingsError::from)?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(seeds.len());
    for seed in seeds {
        let name = shipped_name(START_PROFILE_SEED_SET, &seed.name)?;
        named_once(START_PROFILE_SEED_SET, &mut seen, &name)?;
        let ProfileDeclaration {
            before_text: before,
            components,
            model,
        } = seed.declaration;
        // A shipped row is told from the user's by the hash of its before text and places, so
        // a shipped profile names no default model.
        if !model.is_empty() {
            return Err(StartRowsError::Declaration {
                row: "profile",
                reason: "a shipped start profile names no model".to_owned(),
            });
        }
        let mut entries = Vec::with_capacity(components.len());
        for e in components {
            entries.push(StartEntry {
                component: shipped_name(START_PROFILE_SEED_SET, &e.component)?,
                optional: e.optional,
            });
        }
        if let Some(rule) = key_like(&before) {
            return Err(StartRowsError::Profile {
                profile: name,
                fault: ProfileFault::BeforeKeyLike { rule },
            });
        }
        out.push(ShippedProfile {
            hash: canonical_hash(&profile_body(&before, entry_places(&entries)))?,
            name,
            before,
            entries,
        });
    }
    Ok(out)
}

/// The names of the start profiles this release ships, so a shipped agent type can name only
/// one of them whichever set is seeded first.
pub(crate) fn shipped_start_profile_names() -> Result<Vec<ProfileName>, SettingsError> {
    let profiles = parse_profiles(SEED_START_PROFILES).map_err(settings_refusal)?;
    Ok(profiles.into_iter().map(|p| p.name).collect())
}

/// Parses both files of a release. A shipped profile may name only components the same
/// release ships: one naming any other would be written over a row that is not Hylla's.
fn parse_shipped(components: &str, profiles: &str) -> Result<Shipped, StartRowsError> {
    let components = parse_components(components)?;
    let profiles = parse_profiles(profiles)?;
    for p in &profiles {
        if let Some(e) = p
            .entries
            .iter()
            .find(|e| !components.iter().any(|c| c.name == e.component))
        {
            return Err(SettingsError::CorruptRow(format!(
                "the {START_PROFILE_SEED_SET} seed's {:?} names the unshipped {:?}",
                p.name.as_str(),
                e.component.as_str()
            ))
            .into());
        }
    }
    Ok(Shipped {
        components,
        profiles,
    })
}

/// Refuses a release with a profile that cannot start with the components the same release
/// ships. Then a shipped profile the seed's write refuses faults only on a component the
/// user edited. Shipped names and the check's own message hold no stored text.
fn shipped_profiles_start(shipped: &Shipped) -> Result<(), StartRowsError> {
    shipped
        .profiles
        .iter()
        .try_for_each(|p| shipped_profile_starts(p, &shipped.components))
}

/// Refuses one shipped profile that cannot start with the shipped components it names.
/// [`parse_shipped`] has checked that each one is shipped.
fn shipped_profile_starts(
    p: &ShippedProfile,
    components: &[ShippedComponent],
) -> Result<(), StartRowsError> {
    let parts: Vec<Vec<Vec<Part<'_>>>> = p
        .entries
        .iter()
        .filter_map(|e| components.iter().find(|c| c.name == e.component))
        .map(|c| {
            c.words
                .iter()
                .map(|w| w.iter().map(StartPart::borrowed).collect())
                .collect()
        })
        .collect();
    let arguments: Vec<Vec<Argument<'_>>> = parts
        .iter()
        .map(|c| c.iter().map(Vec::as_slice).collect())
        .collect();
    let places: Vec<Component<'_>> = p
        .entries
        .iter()
        .zip(&arguments)
        .map(|(e, words)| Component {
            optional: e.optional,
            words: words.as_slice(),
        })
        .collect();
    let template = Template {
        before: &p.before,
        components: &places,
    };
    template.validate().map_err(|e| {
        SettingsError::CorruptRow(format!(
            "the {START_PROFILE_SEED_SET} seed's {:?} cannot start: {e}",
            p.name.as_str()
        ))
        .into()
    })
}

/// What a seed does with one shipped key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// No record and no row: write it.
    Insert,
    /// Hylla's and unedited, but an older body: write the shipped one.
    Replace,
    /// Already the shipped body, recorded so.
    Current,
    /// Already the shipped body under another recorded hash: move the record.
    Stale,
    /// Hylla's, and the user edited it: keep it, and say so.
    EditedKept,
    /// Hylla's, and the user deleted it: it stays deleted.
    Deleted,
    /// A row with no record: the user's own, whatever it holds.
    Users,
}

/// Decides one shipped key. Ownership comes first: without a record a row is the user's,
/// even when it holds the shipped body. With one, the recorded hash is the only baseline: a
/// row is unedited when it still holds it. A row the user set back to a body some earlier
/// release shipped differs from its record, so it is an edit and is kept.
fn verdict(record: Option<Option<&str>>, current: Option<Option<&str>>, shipped: &str) -> Verdict {
    match (record, current) {
        (None, None) => Verdict::Insert,
        (None, Some(_)) => Verdict::Users,
        (Some(_), None) => Verdict::Deleted,
        (Some(recorded), Some(Some(cur))) if cur == shipped => {
            if recorded == Some(shipped) {
                Verdict::Current
            } else {
                Verdict::Stale
            }
        }
        (Some(recorded), Some(Some(cur))) if recorded == Some(cur) => Verdict::Replace,
        (Some(_), Some(_)) => Verdict::EditedKept,
    }
}

fn borrowed(hash: &Option<Option<String>>) -> Option<Option<&str>> {
    hash.as_ref().map(|h| h.as_deref())
}

/// The stored words of component `name`, read in the caller's transaction.
fn stored_component(
    tx: &Transaction,
    name: &ProfileName,
) -> Result<Stored<Vec<StartWord>>, SettingsError> {
    match stored_words(tx, name) {
        Ok(words) => Ok(words.map(Ok)),
        Err(e @ SettingsError::CorruptRow(_)) => Ok(Some(Err(e))),
        Err(e) => Err(e),
    }
}

/// The stored before text and places of profile `name`, read in the caller's transaction.
fn stored_profile(
    tx: &Transaction,
    name: &ProfileName,
) -> Result<Stored<(String, Vec<StartEntry>)>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT before_text, components FROM start_profiles WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    let before: String = row.get(0).seal()?;
    let raw: String = row.get(1).seal()?;
    Ok(Some(
        decode_entries(name.as_str(), &raw).map(|entries| (before, entries)),
    ))
}

fn row_hash<T>(stored: Stored<T>, body: impl Fn(&T) -> Json) -> Result<RowHash, SettingsError> {
    match stored {
        None => Ok(None),
        Some(Err(_)) => Ok(Some(None)),
        Some(Ok(row)) => Ok(Some(Some(canonical_hash(&body(&row))?))),
    }
}

fn component_hash(tx: &Transaction, name: &ProfileName) -> Result<RowHash, SettingsError> {
    row_hash(stored_component(tx, name)?, |words| component_body(words))
}

fn profile_hash(tx: &Transaction, name: &ProfileName) -> Result<RowHash, SettingsError> {
    row_hash(stored_profile(tx, name)?, |(before, entries)| {
        profile_body(before, entry_places(entries))
    })
}

/// Whether a stored row still holds the hash its record holds.
fn unedited(current: &RowHash, recorded: Option<&str>) -> bool {
    matches!((current, recorded), (Some(Some(cur)), Some(rec)) if cur == rec)
}

/// Whether `name` is a shipped component Hylla recorded and the user kept: the only kind a
/// shipped profile is written over.
fn shipped_component_ready(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    Ok(recorded(tx, START_COMPONENT_SEED_SET, name.as_str())? && component_present(tx, name)?)
}

/// The first component `entries` names that is not ready, if any.
fn first_unready<'a>(
    tx: &Transaction,
    entries: &'a [StartEntry],
) -> Result<Option<&'a ProfileName>, SettingsError> {
    for e in entries {
        if !shipped_component_ready(tx, &e.component)? {
            return Ok(Some(&e.component));
        }
    }
    Ok(None)
}

/// Every key of `set` with a record, ascending, with the hash it records.
fn records_of(tx: &Transaction, set: &str) -> Result<Vec<(String, Option<String>)>, SettingsError> {
    let rows = tx
        .query(
            "SELECT seed_key, seeded_hash FROM shipped_seed_rows WHERE seed_set = ?1
             ORDER BY seed_key",
            [Value::Text(set.to_owned())],
        )
        .seal()?;
    let mut out = Vec::new();
    for row in rows {
        let key: String = row.get(0).seal()?;
        let hash: Option<String> = row.get(1).seal()?;
        out.push((key, hash));
    }
    Ok(out)
}

/// Drops the record of `key`: the row, if any, is no longer Hylla's to move.
fn remove_record(tx: &Transaction, set: &str, key: &str) -> Result<(), SettingsError> {
    tx.execute(
        "DELETE FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
        [Value::Text(set.to_owned()), Value::Text(key.to_owned())],
    )
    .seal()?;
    Ok(())
}

/// What a seed decides for shipped component `c`, read in the caller's transaction.
fn component_verdict(tx: &Transaction, c: &ShippedComponent) -> Result<Verdict, SettingsError> {
    let record = seed_record(tx, START_COMPONENT_SEED_SET, c.name.as_str())?;
    let current = component_hash(tx, &c.name)?;
    Ok(verdict(borrowed(&record), borrowed(&current), &c.hash))
}

/// What a seed decides for shipped profile `p`, read in the caller's transaction. `None`
/// while it is due to be written and a component it names is deleted or the user's own: it
/// waits, unwritten and unrecorded, and lands at a later seed.
fn profile_verdict(tx: &Transaction, p: &ShippedProfile) -> Result<Option<Verdict>, SettingsError> {
    let record = seed_record(tx, START_PROFILE_SEED_SET, p.name.as_str())?;
    let current = profile_hash(tx, &p.name)?;
    let decided = verdict(borrowed(&record), borrowed(&current), &p.hash);
    let due = matches!(decided, Verdict::Insert | Verdict::Replace);
    if due && first_unready(tx, &p.entries)?.is_some() {
        return Ok(None);
    }
    Ok(Some(decided))
}

/// What a seed does with a recorded row this release no longer ships.
enum Retired {
    /// The row, if any, stays as the user's own; the record goes.
    Forget,
    /// The unedited row goes with its record.
    Remove(ProfileName),
    /// The unedited component a profile still names stays, recorded.
    Keep,
}

/// What a seed does with the recorded profile `key` this release no longer ships: an
/// unedited row goes with its record; an edited one stays as the user's own.
fn retired_profile(
    tx: &Transaction,
    key: &str,
    recorded_hash: Option<&str>,
) -> Result<Retired, SettingsError> {
    if let Some(name) = stored_name(key)
        && unedited(&profile_hash(tx, &name)?, recorded_hash)
    {
        return Ok(Retired::Remove(name));
    }
    Ok(Retired::Forget)
}

/// What a seed does with the recorded component `key` this release no longer ships: an
/// unedited row no profile names goes with its record; one a profile still names, the user's
/// or a project's that reads it, stays, recorded; an edited one stays as the user's own.
fn retired_component(
    tx: &Transaction,
    key: &str,
    recorded_hash: Option<&str>,
) -> Result<Retired, SettingsError> {
    let Some(name) = stored_name(key) else {
        return Ok(Retired::Forget);
    };
    if !unedited(&component_hash(tx, &name)?, recorded_hash) {
        return Ok(Retired::Forget);
    }
    if profiles_naming(tx, &name)?.is_empty() && !project_profile_reads_user_component(tx, &name)? {
        Ok(Retired::Remove(name))
    } else {
        Ok(Retired::Keep)
    }
}

/// Files a verdict that writes nothing into `report`, as the write pass would. `false` for a
/// verdict that writes a row or a record.
fn note_settled(decided: Verdict, id: String, report: &mut ShippedSeedReport) -> bool {
    match decided {
        Verdict::EditedKept => {
            report.edited_kept.push(id);
            true
        }
        Verdict::Current | Verdict::Deleted | Verdict::Users => true,
        Verdict::Insert | Verdict::Replace | Verdict::Stale => false,
    }
}

/// The report a seed gives when it has nothing to write, read in the caller's transaction.
/// `None` when any row or record is due. It uses the write pass's own verdicts and hands that
/// pass no decision: the write pass decides everything again under the lock.
fn settled(
    tx: &Transaction,
    shipped: &Shipped,
) -> Result<Option<ShippedSeedReport>, StartRowsError> {
    let mut report = ShippedSeedReport::default();
    for c in &shipped.components {
        let id = shipped_row_id(START_COMPONENT_SEED_SET, c.name.as_str());
        if !note_settled(component_verdict(tx, c)?, id, &mut report) {
            return Ok(None);
        }
    }
    for p in &shipped.profiles {
        let Some(decided) = profile_verdict(tx, p)? else {
            continue;
        };
        let id = shipped_row_id(START_PROFILE_SEED_SET, p.name.as_str());
        if !note_settled(decided, id, &mut report) {
            return Ok(None);
        }
    }
    for (key, recorded_hash) in records_of(tx, START_PROFILE_SEED_SET)? {
        if shipped.profiles.iter().any(|p| p.name.as_str() == key) {
            continue;
        }
        if !matches!(
            retired_profile(tx, &key, recorded_hash.as_deref())?,
            Retired::Keep
        ) {
            return Ok(None);
        }
    }
    for (key, recorded_hash) in records_of(tx, START_COMPONENT_SEED_SET)? {
        if shipped.components.iter().any(|c| c.name.as_str() == key) {
            continue;
        }
        if !matches!(
            retired_component(tx, &key, recorded_hash.as_deref())?,
            Retired::Keep
        ) {
            return Ok(None);
        }
    }
    Ok(Some(report))
}

/// What a seed wrote, for the checks it makes before it commits.
#[derive(Default)]
struct Applied<'a> {
    /// Components inserted, replaced or removed.
    components: BTreeSet<ProfileName>,
    /// Shipped profiles inserted or replaced.
    profiles: Vec<&'a ShippedProfile>,
}

/// Writes one shipped component as its verdict says.
fn seed_component(
    tx: &Transaction,
    c: &ShippedComponent,
    now: &str,
    report: &mut ShippedSeedReport,
    applied: &mut Applied<'_>,
) -> Result<(), StartRowsError> {
    let (set, key) = (START_COMPONENT_SEED_SET, c.name.as_str());
    let id = shipped_row_id(set, key);
    match component_verdict(tx, c)? {
        Verdict::Insert => {
            insert_component(tx, &c.name, &c.words, now.to_owned())?;
            insert_record(tx, set, key, Some(c.hash.as_str()), now)?;
            applied.components.insert(c.name.clone());
            report.inserted.push(id);
        }
        Verdict::Replace => {
            replace_component(tx, &c.name, &c.words, now.to_owned())?;
            update_record(tx, set, key, &c.hash, now)?;
            applied.components.insert(c.name.clone());
            report.updated.push(id);
        }
        Verdict::Stale => update_record(tx, set, key, &c.hash, now)?,
        Verdict::EditedKept => report.edited_kept.push(id),
        Verdict::Current | Verdict::Deleted | Verdict::Users => {}
    }
    Ok(())
}

/// Writes one shipped profile as its verdict says. A profile due to be written waits, with no
/// record, while a component it names is deleted or the user's own: it lands at a later seed.
fn seed_profile<'a>(
    tx: &Transaction,
    p: &'a ShippedProfile,
    now: &str,
    report: &mut ShippedSeedReport,
    applied: &mut Applied<'a>,
) -> Result<(), StartRowsError> {
    let (set, key) = (START_PROFILE_SEED_SET, p.name.as_str());
    let id = shipped_row_id(set, key);
    let Some(decided) = profile_verdict(tx, p)? else {
        return Ok(());
    };
    match decided {
        Verdict::Insert => {
            insert_profile(tx, &p.name, p.before.clone(), &p.entries, now.to_owned())?;
            insert_record(tx, set, key, Some(p.hash.as_str()), now)?;
            applied.profiles.push(p);
            report.inserted.push(id);
        }
        Verdict::Replace => {
            replace_profile(tx, &p.name, p.before.clone(), &p.entries, now.to_owned())?;
            update_record(tx, set, key, &p.hash, now)?;
            applied.profiles.push(p);
            report.updated.push(id);
        }
        Verdict::Stale => update_record(tx, set, key, &p.hash, now)?,
        Verdict::EditedKept => report.edited_kept.push(id),
        Verdict::Current | Verdict::Deleted | Verdict::Users => {}
    }
    Ok(())
}

/// Takes out every recorded profile this release no longer ships, as [`retired_profile`]
/// decides.
fn retire_profiles(tx: &Transaction, shipped: &[ShippedProfile]) -> Result<(), StartRowsError> {
    let set = START_PROFILE_SEED_SET;
    for (key, recorded_hash) in records_of(tx, set)? {
        if shipped.iter().any(|p| p.name.as_str() == key) {
            continue;
        }
        match retired_profile(tx, &key, recorded_hash.as_deref())? {
            Retired::Remove(name) => {
                remove_profile(tx, &name)?;
                remove_record(tx, set, &key)?;
            }
            Retired::Forget => remove_record(tx, set, &key)?,
            Retired::Keep => {}
        }
    }
    Ok(())
}

/// Takes out every recorded component this release no longer ships, as
/// [`retired_component`] decides.
fn retire_components(
    tx: &Transaction,
    shipped: &[ShippedComponent],
    applied: &mut Applied<'_>,
) -> Result<(), StartRowsError> {
    let set = START_COMPONENT_SEED_SET;
    for (key, recorded_hash) in records_of(tx, set)? {
        if shipped.iter().any(|c| c.name.as_str() == key) {
            continue;
        }
        match retired_component(tx, &key, recorded_hash.as_deref())? {
            Retired::Remove(name) => {
                remove_component(tx, &name)?;
                remove_record(tx, set, &key)?;
                applied.components.insert(name);
            }
            Retired::Forget => remove_record(tx, set, &key)?,
            Retired::Keep => {}
        }
    }
    Ok(())
}

/// The component a fault points at, when it points at one.
fn fault_component(fault: &ProfileFault) -> Option<&ProfileName> {
    match fault {
        ProfileFault::Program { component, .. } => component.as_ref(),
        ProfileFault::PromptPosition { component, .. }
        | ProfileFault::UnknownSlot { component, .. }
        | ProfileFault::Nul { component }
        | ProfileFault::KeyLike { component, .. } => Some(component),
        ProfileFault::BeforeText | ProfileFault::TooLong | ProfileFault::BeforeKeyLike { .. } => {
            None
        }
    }
}

/// Refuses a shipped profile that names a missing component or cannot start, with the same
/// refusal the store's own write gives.
fn check_shipped_profile(tx: &Transaction, p: &ShippedProfile) -> Result<(), StartRowsError> {
    match check_profile(tx, &p.name, &p.before, &p.entries) {
        Err(StartRowsError::Profile { profile, fault }) => {
            screen_stored(fault.texts())?;
            Err(StartRowsError::Profile { profile, fault })
        }
        other => other,
    }
}

/// Checks, before the commit, every profile the seed's changes reach. A kept profile a
/// component change breaks is refused as that change would be, naming the changed component
/// its fault points at, else the first changed component it names.
fn check_applied(tx: &Transaction, applied: &Applied<'_>) -> Result<(), StartRowsError> {
    let written: BTreeSet<&ProfileName> = applied.profiles.iter().map(|p| &p.name).collect();
    let mut checked = BTreeSet::new();
    for component in &applied.components {
        for (profile, before, entries) in profiles_naming(tx, component)? {
            if written.contains(&profile) || !checked.insert(profile.clone()) {
                continue;
            }
            let Some(fault) = naming_profile_fault(tx, None, &profile, &before, &entries)? else {
                continue;
            };
            let blamed = fault_component(&fault)
                .filter(|c| applied.components.contains(*c))
                .unwrap_or(component)
                .clone();
            return Err(breaks_profile(&blamed, profile, fault));
        }
        for (project, profile, before, entries) in
            project_profiles_reading_user_component(tx, component)?
        {
            let reads = StartScope::project(project, RepoRows::default());
            let Some(fault) =
                naming_profile_fault_in(tx, &reads, None, &profile, &before, &entries)?
            else {
                continue;
            };
            let blamed = fault_component(&fault)
                .filter(|c| applied.components.contains(*c))
                .unwrap_or(component)
                .clone();
            return Err(breaks_profile(&blamed, profile, fault));
        }
    }
    for p in &applied.profiles {
        check_shipped_profile(tx, p)?;
    }
    Ok(())
}

/// One whole seed in the caller's transaction: components, then profiles, then what this
/// release no longer ships, then the checks.
fn seed_in(
    tx: &Transaction,
    shipped: &Shipped,
    now: &str,
) -> Result<ShippedSeedReport, StartRowsError> {
    let mut report = ShippedSeedReport::default();
    let mut applied = Applied::default();
    for c in &shipped.components {
        seed_component(tx, c, now, &mut report, &mut applied)?;
    }
    for p in &shipped.profiles {
        seed_profile(tx, p, now, &mut report, &mut applied)?;
    }
    retire_profiles(tx, &shipped.profiles)?;
    retire_components(tx, &shipped.components, &mut applied)?;
    check_applied(tx, &applied)?;
    Ok(report)
}

/// Writes the shipped component over its row, or brings it back, then checks every profile
/// that names it and records it as shipped.
fn reset_component_in(
    tx: &Transaction,
    c: &ShippedComponent,
    now: &str,
) -> Result<(), StartRowsError> {
    let key = c.name.as_str();
    let present = component_present(tx, &c.name)?;
    if present && !recorded(tx, START_COMPONENT_SEED_SET, key)? {
        return Err(StartRowsError::ComponentIsYours {
            name: c.name.clone(),
        });
    }
    if present {
        replace_component(tx, &c.name, &c.words, now.to_owned())?;
    } else {
        insert_component(tx, &c.name, &c.words, now.to_owned())?;
    }
    for (profile, before, entries) in profiles_naming(tx, &c.name)? {
        check_naming_profile(tx, &c.name, None, profile, &before, &entries)?;
    }
    check_project_profiles_reading(tx, &c.name, None)?;
    record_shipped(tx, START_COMPONENT_SEED_SET, key, &c.hash, now)?;
    Ok(())
}

/// Writes the shipped profile over its row, or brings it back, once every component it names
/// is Hylla's and present, then checks it and records it as shipped.
fn reset_profile_in(tx: &Transaction, p: &ShippedProfile, now: &str) -> Result<(), StartRowsError> {
    let key = p.name.as_str();
    let present = profile_present(tx, &p.name)?;
    if present && !recorded(tx, START_PROFILE_SEED_SET, key)? {
        return Err(StartRowsError::ProfileIsYours {
            name: p.name.clone(),
        });
    }
    if let Some(component) = first_unready(tx, &p.entries)? {
        return Err(StartRowsError::ResetNeedsComponent {
            profile: p.name.clone(),
            component: component.clone(),
        });
    }
    if present {
        replace_profile(tx, &p.name, p.before.clone(), &p.entries, now.to_owned())?;
    } else {
        insert_profile(tx, &p.name, p.before.clone(), &p.entries, now.to_owned())?;
    }
    check_shipped_profile(tx, p)?;
    record_shipped(tx, START_PROFILE_SEED_SET, key, &p.hash, now)?;
    Ok(())
}

/// What a review shows for a shipped row the user deleted.
fn deleted() -> Json {
    serde_json::json!({ "deleted": true })
}

/// Carries a start-row refusal through a call that answers [`SettingsError`].
fn settings_refusal(e: StartRowsError) -> SettingsError {
    match e {
        StartRowsError::Storage(e) => e,
        refusal => SettingsError::StartRowRefused(Box::new(refusal)),
    }
}

/// What a seed of the shipped start rows did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartRowsSeed {
    /// The rows written and the edits kept. Empty when the seed is held back.
    pub report: ShippedSeedReport,
    /// Set when the user's own rows refuse the seed: it wrote nothing.
    pub held_back: Option<StartRowsHeldBack>,
}

/// Why the user's own rows refuse a seed of the shipped start rows. The only stored text it
/// holds is the key of the profile it names, `start_profiles/<name>`: a refusal whose stored
/// name looks like a key value is [`Self::StoredKeyLikeName`] instead, so a log line can show
/// it whole. A fault kind holds no stored text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartRowsHeldBack {
    /// A change to a shipped component would break the start profile `profile` names.
    BreaksProfile {
        /// The key of the profile, `start_profiles/<name>`.
        profile: String,
        /// The rule the profile would break.
        fault: ProfileFaultKind,
    },
    /// The shipped start profile `profile` names cannot start with a component the user
    /// edited.
    ProfileCannotStart {
        /// The key of the profile, `start_profiles/<name>`.
        profile: String,
    },
    /// The refusal would show a stored name that looks like a key value.
    StoredKeyLikeName,
}

impl StartRowsHeldBack {
    /// The line every host logs at WARN for a held-back seed, so no host words it differently.
    /// It names the profile's key when the refusal names one.
    pub fn warning(&self) -> String {
        let kept = "Your rows are kept; the next start tries again";
        match self {
            Self::BreaksProfile { profile, fault } => format!(
                "this release's start rows are not seeded: one would break start profile \
                 {profile}, which names it: {}. {kept}",
                fault.rule()
            ),
            Self::ProfileCannotStart { profile } => format!(
                "this release's start rows are not seeded: shipped start profile {profile} \
                 cannot start with a start component you edited. {kept}"
            ),
            Self::StoredKeyLikeName => format!(
                "this release's start rows are not seeded: a stored start row text looks like \
                 a key value, so the reason is not shown. {kept}"
            ),
        }
    }
}

/// Sorts a refusal of the seed's own transaction. One the user's own rows cause holds the
/// seed back, with the key of the profile it names; any other is an error. A malformed
/// shipped file is refused before this, when it is parsed and its profiles are checked
/// against its own components.
fn held_back(refusal: StartRowsError) -> Result<StartRowsHeldBack, SettingsError> {
    let key = |p: &ProfileName| shipped_row_id(START_PROFILE_SEED_SET, p.as_str());
    match refusal {
        StartRowsError::BreaksProfile { profile, fault, .. } => {
            Ok(StartRowsHeldBack::BreaksProfile {
                profile: key(&profile),
                fault: fault.kind(),
            })
        }
        StartRowsError::Profile { profile, .. } => Ok(StartRowsHeldBack::ProfileCannotStart {
            profile: key(&profile),
        }),
        StartRowsError::StoredKeyLikeName { .. } => Ok(StartRowsHeldBack::StoredKeyLikeName),
        StartRowsError::Storage(e) => Err(e),
        refusal @ (StartRowsError::ComponentNotFound { .. }
        | StartRowsError::ComponentExists { .. }
        | StartRowsError::ProfileNotFound { .. }
        | StartRowsError::ProfileExists { .. }
        | StartRowsError::UnknownSlot { .. }
        | StartRowsError::Nul { .. }
        | StartRowsError::KeyLike { .. }
        | StartRowsError::KeyLikeName { .. }
        | StartRowsError::UnknownComponents { .. }
        | StartRowsError::NamedByProfiles { .. }
        | StartRowsError::ComponentIsYours { .. }
        | StartRowsError::ProfileIsYours { .. }
        | StartRowsError::ResetNeedsComponent { .. }
        | StartRowsError::Unfilled { .. }
        | StartRowsError::Edit(_)
        | StartRowsError::Save(_)
        | StartRowsError::Model { .. }
        | StartRowsError::Declaration { .. }) => {
            Err(SettingsError::StartRowRefused(Box::new(refusal)))
        }
    }
}

/// A reset of a name no shipped row has. A key-like name is refused as such, so the
/// caller's text is not echoed back.
fn not_shipped(set: &str, key: &str) -> SettingsError {
    if let Some(rule) = key_like(key) {
        return settings_refusal(StartRowsError::KeyLikeName { rule });
    }
    SettingsError::NotShipped {
        id: shipped_row_id(set, key),
    }
}

impl SettingsDb {
    /// Seeds the shipped start components and start profiles. A read-only pass decides first,
    /// so a start with nothing to write takes no write lock. Otherwise ONE transaction decides
    /// again under the lock: every due row and record lands, or none does.
    ///
    /// A shipped name with no record and no row is written and recorded. A row of a shipped
    /// name with no record is the user's own and is left as it is, unrecorded. A recorded row
    /// the user deleted stays deleted. A recorded row moves to this release's body only when
    /// its recorded hash equals its stored body; one the user edited is kept and named in
    /// [`ShippedSeedReport::edited_kept`]. A shipped profile due for its first insert waits
    /// while a component it names is deleted or the user's own: no row and no record are
    /// written, and it lands at a later seed. A shipped profile due for an update waits the
    /// same way: its old row and record stay. A recorded row this release no longer ships goes
    /// when it is unedited and, for a component, no profile names it. Keys in the report are
    /// `start_components/<name>` and `start_profiles/<name>`.
    ///
    /// When the user's own rows refuse the seed, it writes nothing and still answers `Ok`:
    /// [`StartRowsSeed::held_back`] names the kind of refusal and the profile it names, and
    /// the report is empty. That
    /// happens when a component change would break a profile that names it, the user's own
    /// included; when a shipped profile cannot start with a component the user edited; and
    /// when the refusal would show a stored name that looks like a key value.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a shipped file that names a row twice, holds a name
    /// the name rule refuses, has a profile naming a component the release does not ship, or
    /// has a profile that cannot start with the shipped components;
    /// [`SettingsError::StartRowRefused`] for a shipped name or text the key screen or the
    /// component check refuses; [`SettingsError::Json`] for a shipped file that does not
    /// parse, or a stored body that does not; other storage failures,
    /// [`SettingsError::LockRetryExhausted`] included when a row is due under a held lock.
    pub async fn seed_default_start_rows(&self) -> Result<StartRowsSeed, SettingsError> {
        let shipped =
            parse_shipped(SEED_START_COMPONENTS, SEED_START_PROFILES).map_err(settings_refusal)?;
        shipped_profiles_start(&shipped).map_err(settings_refusal)?;
        self.seed_release(shipped).await
    }

    /// Seeds a parsed release and sorts a refusal: held back by the user's own rows, or an
    /// error.
    async fn seed_release(&self, shipped: Shipped) -> Result<StartRowsSeed, SettingsError> {
        match self.seed_shipped(shipped).await {
            Ok(report) => Ok(StartRowsSeed {
                report,
                held_back: None,
            }),
            Err(refusal) => held_back(refusal).map(|kind| StartRowsSeed {
                report: ShippedSeedReport::default(),
                held_back: Some(kind),
            }),
        }
    }

    /// Seeds the release in `components_json` and `profiles_json` as
    /// [`Self::seed_default_start_rows`] describes, with every refusal as it is.
    #[cfg(test)]
    async fn seed_start_rows(
        &self,
        components_json: &str,
        profiles_json: &str,
    ) -> Result<ShippedSeedReport, StartRowsError> {
        self.seed_shipped(parse_shipped(components_json, profiles_json)?)
            .await
    }

    /// Seeds a parsed release: the read-only pass, then, when it does not settle the seed,
    /// the write pass. A failed read-only pass goes to the write pass too, so every error is
    /// the write pass's own.
    async fn seed_shipped(&self, shipped: Shipped) -> Result<ShippedSeedReport, StartRowsError> {
        let shipped = Arc::new(shipped);
        let probe = Arc::clone(&shipped);
        let read = self
            .conn()
            .with_read(move |conn| -> Result<_, StartRowsError> {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let found = settled(&tx, &probe);
                tx.rollback().seal()?;
                found
            })
            .await;
        if let Ok(Some(report)) = read {
            return Ok(report);
        }
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let report = seed_in(&tx, &shipped, &now)?;
                commit_with_lock_retry(tx)?;
                Ok(report)
            })
            .await
    }

    /// Every shipped start component Hylla recorded whose stored row is not this release's
    /// body. One the user deleted is listed as `{"deleted": true}`, so the review can offer
    /// its reset; a seed never brings it back. A row of the user's own is not listed.
    pub(crate) async fn start_components_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        self.start_component_differences(SEED_START_COMPONENTS)
            .await
    }

    async fn start_component_differences(
        &self,
        components_json: &str,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let shipped = parse_components(components_json).map_err(settings_refusal)?;
        self.conn()
            .with_read(move |conn| {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let mut out = Vec::new();
                for c in &shipped {
                    let key = c.name.as_str();
                    if !recorded(&tx, START_COMPONENT_SEED_SET, key)? {
                        continue;
                    }
                    let yours = match stored_component(&tx, &c.name)? {
                        None => deleted(),
                        Some(Ok(words)) => component_body(&words),
                        Some(Err(e)) => unreadable(&e),
                    };
                    if canonical_hash(&yours)? != c.hash {
                        let shipped = component_body(&c.words);
                        out.push(ShippedDifference::new(
                            START_COMPONENT_SEED_SET,
                            key,
                            yours,
                            shipped,
                        ));
                    }
                }
                tx.rollback().seal()?;
                Ok(out)
            })
            .await
    }

    /// Every shipped start profile Hylla recorded whose stored row is not this release's body.
    /// One the user deleted is listed as `{"deleted": true}`; a row of the user's own is not
    /// listed.
    pub(crate) async fn start_profiles_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        self.start_profile_differences(SEED_START_PROFILES).await
    }

    async fn start_profile_differences(
        &self,
        profiles_json: &str,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let shipped = parse_profiles(profiles_json).map_err(settings_refusal)?;
        self.conn()
            .with_read(move |conn| {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let mut out = Vec::new();
                for p in &shipped {
                    let key = p.name.as_str();
                    if !recorded(&tx, START_PROFILE_SEED_SET, key)? {
                        continue;
                    }
                    let yours = match stored_profile(&tx, &p.name)? {
                        None => deleted(),
                        Some(Ok((before, entries))) => {
                            profile_body(&before, entry_places(&entries))
                        }
                        Some(Err(e)) => unreadable(&e),
                    };
                    if canonical_hash(&yours)? != p.hash {
                        let shipped = profile_body(&p.before, entry_places(&p.entries));
                        out.push(ShippedDifference::new(
                            START_PROFILE_SEED_SET,
                            key,
                            yours,
                            shipped,
                        ));
                    }
                }
                tx.rollback().seal()?;
                Ok(out)
            })
            .await
    }

    /// Writes this release's start component `name` over its row, bringing back one the user
    /// deleted, and records it as shipped. The write, the check of every profile that names it
    /// and the record share one transaction: a refusal writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped component is named `name`;
    /// [`SettingsError::StartRowRefused`] carrying [`StartRowsError::KeyLikeName`] for a
    /// key-like `name`, [`StartRowsError::ComponentIsYours`]
    /// for a row of the user's own, or [`StartRowsError::BreaksProfile`] for a profile the
    /// shipped words would break; storage failures.
    pub(crate) async fn start_component_reset_to_shipped(
        &self,
        name: &str,
    ) -> Result<(), SettingsError> {
        self.start_component_reset(SEED_START_COMPONENTS, name)
            .await
    }

    async fn start_component_reset(
        &self,
        components_json: &str,
        name: &str,
    ) -> Result<(), SettingsError> {
        let shipped = parse_components(components_json)
            .map_err(settings_refusal)?
            .into_iter()
            .find(|c| c.name.as_str() == name)
            .ok_or_else(|| not_shipped(START_COMPONENT_SEED_SET, name))?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| -> Result<(), StartRowsError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                reset_component_in(&tx, &shipped, &now)?;
                commit_with_lock_retry(tx)?;
                Ok(())
            })
            .await
            .map_err(settings_refusal)
    }

    /// Writes this release's start profile `name` over its row, bringing back one the user
    /// deleted, and records it as shipped. It never brings back a component: every component
    /// the shipped profile names must be Hylla's and present first.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped profile is named `name`;
    /// [`SettingsError::StartRowRefused`] carrying [`StartRowsError::KeyLikeName`] for a
    /// key-like `name`, [`StartRowsError::ProfileIsYours`],
    /// [`StartRowsError::ResetNeedsComponent`] naming the first component that is deleted or
    /// the user's own, or [`StartRowsError::Profile`] when the shipped profile cannot start
    /// with the stored components; storage failures.
    pub(crate) async fn start_profile_reset_to_shipped(
        &self,
        name: &str,
    ) -> Result<(), SettingsError> {
        self.start_profile_reset(SEED_START_PROFILES, name).await
    }

    async fn start_profile_reset(
        &self,
        profiles_json: &str,
        name: &str,
    ) -> Result<(), SettingsError> {
        let shipped = parse_profiles(profiles_json)
            .map_err(settings_refusal)?
            .into_iter()
            .find(|p| p.name.as_str() == name)
            .ok_or_else(|| not_shipped(START_PROFILE_SEED_SET, name))?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| -> Result<(), StartRowsError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                reset_profile_in(&tx, &shipped, &now)?;
                commit_with_lock_retry(tx)?;
                Ok(())
            })
            .await
            .map_err(settings_refusal)
    }
}

#[cfg(test)]
mod tests {
    use camino::{Utf8Path, Utf8PathBuf};
    use serde_json::json;

    use super::*;
    use crate::CallEditError;
    use crate::key_shape::KeyRule;
    use crate::launcher_arguments::Values;
    use crate::{
        AgentTypeKey, AgentTypeStartLineError, LineSource, LineWord, StartComponent, StartProfile,
    };

    const CS: &str = START_COMPONENT_SEED_SET;
    const PS: &str = START_PROFILE_SEED_SET;

    /// Release A's components, in file order.
    const A_COMPONENTS: [&str; 5] = ["fx-program", "fx-name", "fx-model", "fx-type", "fx-prompt"];
    const A_BEFORE: &str = "FX_MODE=1";
    /// Release A's places of `fx-line`.
    const A_PLACES: [(&str, bool); 5] = [
        ("fx-program", false),
        ("fx-type", false),
        ("fx-name", false),
        ("fx-model", true),
        ("fx-prompt", true),
    ];
    const B_BEFORE: &str = "FX_MODE=2";

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    fn text(s: &str) -> StartPart {
        StartPart::Text(s.to_owned())
    }

    fn slot(s: &str) -> StartPart {
        StartPart::Slot(s.to_owned())
    }

    fn places(list: &[(&str, bool)]) -> Vec<StartEntry> {
        list.iter()
            .map(|(component, optional)| StartEntry {
                component: name(component),
                optional: *optional,
            })
            .collect()
    }

    /// The words release A ships for `component`.
    fn a_words(component: &str) -> Vec<StartWord> {
        match component {
            "fx-program" => vec![vec![text("claude")]],
            "fx-name" => vec![vec![text("--name="), slot("name")]],
            "fx-model" => vec![vec![text("--model="), slot("model")]],
            "fx-type" => vec![vec![text("--type="), slot("type")]],
            "fx-prompt" => vec![vec![text("--")], vec![slot("prompt")]],
            other => panic!("release A ships no component {other}"),
        }
    }

    /// The words release B ships for `fx-name`.
    fn b_name() -> Vec<StartWord> {
        vec![vec![text("--agent-name="), slot("name")]]
    }

    fn a_hash(component: &str) -> String {
        canonical_hash(&component_body(&a_words(component))).expect("hash")
    }

    fn component_json(name: &str, words: &[StartWord]) -> Json {
        json!({ "name": name, "declaration": { "words": words } })
    }

    fn places_json(list: &[(&str, bool)]) -> Json {
        Json::Array(
            list.iter()
                .map(
                    |(component, optional)| json!({ "component": component, "optional": optional }),
                )
                .collect(),
        )
    }

    fn profile_json(name: &str, before: &str, list: &[(&str, bool)]) -> Json {
        let components = places_json(list);
        json!({
            "name": name,
            "declaration": { "before_text": before, "components": components },
        })
    }

    /// One made-up release: the two seed files as JSON values.
    #[derive(Clone)]
    struct Release {
        components: Vec<Json>,
        profiles: Vec<Json>,
    }

    impl Release {
        fn a() -> Self {
            Self {
                components: A_COMPONENTS
                    .iter()
                    .map(|c| component_json(c, &a_words(c)))
                    .collect(),
                profiles: vec![profile_json("fx-line", A_BEFORE, &A_PLACES)],
            }
        }

        /// A with new words for `fx-name` and a new before text for `fx-line`.
        fn b() -> Self {
            Self::a()
                .words("fx-name", &b_name())
                .before("fx-line", B_BEFORE)
        }

        /// This release with `component` shipping `words`, added when it ships none.
        fn words(mut self, component: &str, words: &[StartWord]) -> Self {
            let at = self.components.iter().position(|e| e["name"] == component);
            match at {
                Some(at) => self.components[at]["declaration"]["words"] = json!(words),
                None => self.components.push(component_json(component, words)),
            }
            self
        }

        fn without(mut self, component: &str) -> Self {
            self.components.retain(|e| e["name"] != component);
            self
        }

        fn before(mut self, profile: &str, before: &str) -> Self {
            let at = self.profile_at(profile);
            self.profiles[at]["declaration"]["before_text"] = json!(before);
            self
        }

        fn places(mut self, profile: &str, list: &[(&str, bool)]) -> Self {
            let at = self.profile_at(profile);
            self.profiles[at]["declaration"]["components"] = places_json(list);
            self
        }

        fn no_profiles(mut self) -> Self {
            self.profiles.clear();
            self
        }

        fn profile_at(&self, profile: &str) -> usize {
            self.profiles
                .iter()
                .position(|e| e["name"] == profile)
                .expect("a profile of the release")
        }

        fn components_text(&self) -> String {
            Json::Array(self.components.clone()).to_string()
        }

        fn profiles_text(&self) -> String {
            Json::Array(self.profiles.clone()).to_string()
        }
    }

    async fn seed(db: &SettingsDb, release: &Release) -> Result<ShippedSeedReport, StartRowsError> {
        db.seed_start_rows(&release.components_text(), &release.profiles_text())
            .await
    }

    async fn memory() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open")
    }

    /// A settings file in a temporary folder that removes itself on drop.
    async fn store() -> (tempfile::TempDir, Utf8PathBuf, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        (dir, path, db)
    }

    async fn reopen(db: SettingsDb, path: &Utf8Path) -> SettingsDb {
        drop(db);
        SettingsDb::open(path).await.expect("reopen")
    }

    /// Every start row and every start-row record, as stored.
    #[derive(Debug, Default, PartialEq)]
    struct Snapshot {
        components: Vec<StartComponent>,
        profiles: Vec<StartProfile>,
        records: Vec<Vec<Value>>,
    }

    async fn snapshot(db: &SettingsDb) -> Snapshot {
        let records: Vec<Vec<Value>> = db
            .conn()
            .query(
                "SELECT seed_set, seed_key, seeded_at, seeded_hash FROM shipped_seed_rows
                 WHERE seed_set IN ('start_components', 'start_profiles')
                 ORDER BY seed_set, seed_key",
                (),
            )
            .await
            .expect("read the records")
            .map(|row| {
                (0..4)
                    .map(|i| row.get::<Value>(i).expect("column"))
                    .collect::<Vec<_>>()
            })
            .collect();
        Snapshot {
            components: db.start_component_list(None).await.expect("list").items,
            profiles: db.start_profile_list(None).await.expect("list").items,
            records,
        }
    }

    /// The hash the record of `key` holds: `None` when there is no record.
    async fn record(db: &SettingsDb, set: &str, key: &str) -> Option<Option<String>> {
        db.conn()
            .query(
                "SELECT seeded_hash FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
                [Value::Text(set.to_owned()), Value::Text(key.to_owned())],
            )
            .await
            .expect("read the record")
            .next()
            .map(|row| row.get::<Option<String>>(0).expect("seeded_hash"))
    }

    async fn words(db: &SettingsDb, component: &str) -> Vec<StartWord> {
        db.start_component_get(&name(component))
            .await
            .expect(component)
            .words
    }

    async fn profile(db: &SettingsDb, profile: &str) -> Option<StartProfile> {
        match db.start_profile_get(&name(profile)).await {
            Ok(row) => Some(row),
            Err(StartRowsError::ProfileNotFound { .. }) => None,
            Err(e) => panic!("read {profile}: {e:?}"),
        }
    }

    fn ids(set: &str, keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| shipped_row_id(set, k)).collect()
    }

    /// The start-row refusal a reset carried through [`SettingsError`].
    fn start_refusal(e: SettingsError) -> StartRowsError {
        match e {
            SettingsError::StartRowRefused(refusal) => *refusal,
            other => panic!("not a start-row refusal: {other:?}"),
        }
    }

    /// The start line profile `profile` makes from its stored rows.
    async fn start_line(db: &SettingsDb, profile: &str, values: &Values<'_>) -> Vec<String> {
        let profile = db.start_profile_get(&name(profile)).await.expect("profile");
        let mut stored = Vec::new();
        for entry in &profile.components {
            stored.push(words(db, entry.component.as_str()).await);
        }
        let parts: Vec<Vec<Vec<Part<'_>>>> = stored
            .iter()
            .map(|c| {
                c.iter()
                    .map(|w| w.iter().map(StartPart::borrowed).collect())
                    .collect()
            })
            .collect();
        let arguments: Vec<Vec<Argument<'_>>> = parts
            .iter()
            .map(|c| c.iter().map(Vec::as_slice).collect())
            .collect();
        let components: Vec<Component<'_>> = profile
            .components
            .iter()
            .zip(&arguments)
            .map(|(entry, place_words)| Component {
                optional: entry.optional,
                words: place_words.as_slice(),
            })
            .collect();
        let template = Template {
            before: &profile.before,
            components: &components,
        };
        let filled = template.words(values).expect("the seeded profile starts");
        let before = (!profile.before.is_empty()).then(|| profile.before.clone());
        before
            .into_iter()
            .chain(filled.into_iter().map(|(_, word)| word))
            .collect()
    }

    /// The before text of release A, then `words`.
    fn line(words: &[&str]) -> Vec<String> {
        line_after(A_BEFORE, words)
    }

    /// `before` when it is not empty, then `words`.
    fn line_after(before: &str, words: &[&str]) -> Vec<String> {
        let before = (!before.is_empty()).then_some(before);
        before
            .into_iter()
            .chain(words.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    /// A fresh store seeded with A holds exactly A's rows, each recorded with its shipped
    /// hash, and a second seed of A changes no row, no time and no record. Fails when a seed
    /// misses a row or record, or rewrites one that has not changed.
    #[tokio::test]
    async fn a_fresh_seed_writes_every_shipped_row_and_a_second_seed_changes_nothing() {
        let db = memory().await;
        let report = seed(&db, &Release::a()).await.expect("seed A");
        assert_eq!(
            report.inserted,
            [ids(CS, &A_COMPONENTS), ids(PS, &["fx-line"])].concat()
        );
        assert!(
            report.updated.is_empty() && report.edited_kept.is_empty(),
            "{report:?}"
        );

        let first = snapshot(&db).await;
        let mut expected = A_COMPONENTS.to_vec();
        expected.sort_unstable();
        let stored: Vec<&str> = first.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(stored, expected);
        for c in &first.components {
            let key = c.name.as_str();
            assert_eq!(c.words, a_words(key), "{key}");
            assert_eq!(record(&db, CS, key).await, Some(Some(a_hash(key))), "{key}");
        }
        let [line_row] = first.profiles.as_slice() else {
            panic!("one profile: {:?}", first.profiles);
        };
        assert_eq!(line_row.name, name("fx-line"));
        assert_eq!(line_row.before, A_BEFORE);
        assert_eq!(line_row.components, places(&A_PLACES));
        let a_line = canonical_hash(&profile_body(A_BEFORE, A_PLACES.iter().copied()));
        assert_eq!(
            record(&db, PS, "fx-line").await,
            Some(Some(a_line.expect("hash")))
        );
        assert_eq!(first.records.len(), A_COMPONENTS.len() + 1);

        let again = seed(&db, &Release::a()).await.expect("seed A again");
        assert_eq!(again, ShippedSeedReport::default());
        assert_eq!(snapshot(&db).await, first);
    }

    /// The components this release ships, in file order.
    const SHIPPED_COMPONENTS: [&str; 11] = [
        "claude-program",
        "claude-name",
        "claude-agent-type",
        "claude-model",
        "claude-permission-mode",
        "claude-board-connection",
        "claude-channels",
        "claude-first-prompt",
        "codex-program",
        "codex-model",
        "codex-first-prompt",
    ];
    /// The profiles this release ships, in file order.
    const SHIPPED_PROFILES: [&str; 2] = ["claude-code", "codex"];
    /// The shipped line sets no role variable: one fixed role would reach every type that names
    /// this profile, and the role belongs to the type.
    const CLAUDE_BEFORE: &str =
        "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000";
    /// The rows the release before this one shipped, as a store that ran it holds them.
    const BEFORE_COMPONENTS: &str = include_str!("release_before/start_components.json");
    const BEFORE_PROFILES: &str = include_str!("release_before/start_profiles.json");
    /// The developer's example: fable9, a builder.
    const FABLE9_BOARD: &str = "/home/person/.hylla/agents/hylla/fable9.mcp.json";
    const FIRST_PROMPT: &str = "Read your newest hand-off card.";
    /// The line a person types today to start fable9, from the first word after its `cd`
    /// on, each word with the row that puts it there.
    const FABLE9_TARGET: [(&str, &str); 13] = [
        ("before", CLAUDE_BEFORE),
        ("claude-program", "claude"),
        ("claude-board-connection", "--mcp-config"),
        ("claude-board-connection", FABLE9_BOARD),
        ("claude-channels", "--dangerously-load-development-channels"),
        ("claude-channels", "server:hylla_board"),
        ("claude-name", "--name"),
        ("claude-name", "fable9"),
        ("claude-model", "--model"),
        ("claude-model", "claude-fable-5-2"),
        ("claude-permission-mode", "--permission-mode"),
        ("claude-permission-mode", "auto"),
        ("claude-first-prompt", FIRST_PROMPT),
    ];
    /// Two type ids, in the form Hylla makes at create.
    const BUILDER_ID: &str = "0b5c1f6e-2a4d-4c3b-9e7f-1d2a3b4c5d6e";
    const VERIFIER_ID: &str = "7e1d9a40-5b6c-4f2e-8a3d-9c0b1a2f3e4d";

    /// A fresh store seeded by the public seed holds exactly the shipped components and
    /// profiles, each recorded, and a second seed writes nothing. Fails when a shipped row is
    /// missing, an extra one lands, the seed is held back on a fresh store, or a warm seed
    /// writes.
    #[tokio::test]
    async fn the_shipped_seed_writes_its_rows_once() {
        let db = memory().await;
        let seeded = db.seed_default_start_rows().await.expect("seed");
        assert_eq!(seeded.held_back, None);
        assert_eq!(
            seeded.report.inserted,
            [ids(CS, &SHIPPED_COMPONENTS), ids(PS, &SHIPPED_PROFILES)].concat()
        );
        assert!(
            seeded.report.updated.is_empty() && seeded.report.edited_kept.is_empty(),
            "{seeded:?}"
        );
        let first = snapshot(&db).await;
        let mut expected = SHIPPED_COMPONENTS.to_vec();
        expected.sort_unstable();
        let stored: Vec<&str> = first.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(stored, expected);
        let stored: Vec<&str> = first.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(stored, SHIPPED_PROFILES);
        assert_eq!(
            first.records.len(),
            SHIPPED_COMPONENTS.len() + SHIPPED_PROFILES.len()
        );

        let again = db.seed_default_start_rows().await.expect("seed again");
        assert_eq!(again, StartRowsSeed::default());
        assert_eq!(snapshot(&db).await, first);
    }

    /// The values a seeded start line is filled with in the tests below. The claude-code
    /// profile needs a model, so one is given.
    fn claude_values<'a>(agent_type: &'a str, type_id: &'a str) -> Values<'a> {
        Values {
            name: Some("b1"),
            agent_type: Some(agent_type),
            type_id: Some(type_id),
            model: Some("claude-opus-5-5"),
            settings_file: Some("/s/settings.json"),
            board_config: Some("/s/board.json"),
            ..Values::default()
        }
    }

    /// The values of the developer's example, plus a settings file, so a `--settings` place
    /// that comes back, even as optional, is filled and seen.
    fn fable9_values() -> Values<'static> {
        Values {
            name: Some("fable9"),
            agent_type: Some("builder"),
            model: Some("claude-fable-5-2"),
            settings_file: Some("/s/settings.json"),
            board_config: Some(FABLE9_BOARD),
            prompt: Some(FIRST_PROMPT),
            ..Values::default()
        }
    }

    /// What the shipped claude-code profile fills for fable9: the target, with the type
    /// sentence the developer's answers put in kept before the first prompt.
    fn fable9_expected() -> Vec<(&'static str, &'static str)> {
        let kept_type = [
            ("claude-agent-type", "--append-system-prompt"),
            ("claude-agent-type", "Your Hylla agent type is builder."),
        ];
        [&FABLE9_TARGET[..12], &kept_type[..], &FABLE9_TARGET[12..]].concat()
    }

    /// Each entry of a filled line as the row it came from and its text.
    fn traced(line: &[LineWord]) -> Vec<(&str, &str)> {
        line.iter()
            .map(|word| {
                let source = match &word.source {
                    LineSource::Before => "before",
                    LineSource::Component(component) => component.as_str(),
                };
                (source, word.text.as_str())
            })
            .collect()
    }

    /// The shipped claude-code profile fills to the line a person types today for fable9, a
    /// builder: word for word, in its order, each word named by the row that puts it there,
    /// with no shell wrapper around it.
    ///
    /// One part of that line is not here: the `cd` to the start folder, since the before
    /// text takes no slot, so no value goes into shell text.
    ///
    /// Control: give `claude-name` back its one word `--name={name}`, or put `--` back
    /// before the prompt, and this fails.
    #[tokio::test]
    async fn the_shipped_claude_code_profile_fills_to_the_line_a_person_types() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        let line = db
            .start_line(&name("claude-code"), &fable9_values())
            .await
            .expect("the shipped profile fills");
        assert_eq!(traced(&line), fable9_expected());
    }

    /// `agent_type_start_line` reads the type and fills its start profile in one call: the
    /// shipped builder fills to the fable9 line by its name and by its id; a type that names no
    /// start profile is refused in plain words; a name and an id no type has are refused; a type
    /// whose profile was deleted is refused in the store's own words. Values that name another
    /// type still fill the builder's line, since the type read fills the `type` slot. Control:
    /// the builder fills before its profile is deleted; take the `type` slot from `values`
    /// instead of the type read and the line says `verifier`.
    #[tokio::test]
    async fn an_agent_types_start_line_is_read_in_one_call() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let values = fable9_values();
        let builder = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &values)
            .await
            .expect("the builder fills");
        assert_eq!(builder.agent_type.declaration.name, "builder");
        assert_eq!(builder.agent_type.declaration.profile, "claude-code");
        assert_eq!(traced(&builder.words), fable9_expected());
        let by_id = db
            .agent_type_start_line(AgentTypeKey::Id(&builder.agent_type.id), &values)
            .await
            .expect("the builder's id fills");
        assert_eq!(by_id, builder);
        let another_type = Values {
            agent_type: Some("verifier"),
            type_id: Some("not-the-builders-id"),
            ..fable9_values()
        };
        let named_by_the_type = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &another_type)
            .await
            .expect("the builder fills with values that name another type");
        assert_eq!(named_by_the_type, builder);

        let mut no_line = builder.agent_type.declaration.clone();
        no_line.name = "no-line".to_owned();
        no_line.profile = String::new();
        no_line.model = String::new();
        db.agent_type_upsert(None, &no_line.stated())
            .await
            .expect("a type that names no start profile");
        let refused = db
            .agent_type_start_line(AgentTypeKey::Name("no-line"), &values)
            .await
            .expect_err("no-line names no start profile");
        assert_eq!(
            refused.to_string(),
            "agent type \"no-line\" names no start profile, so it has no start line"
        );
        assert!(
            matches!(
                &refused,
                AgentTypeStartLineError::NoStartProfile { name } if name == "no-line"
            ),
            "{refused:?}"
        );
        let unknown = db
            .agent_type_start_line(AgentTypeKey::Name("no-such-type"), &values)
            .await
            .expect_err("no type has the name");
        assert_eq!(
            unknown.to_string(),
            "no agent type is named \"no-such-type\""
        );
        let unknown = db
            .agent_type_start_line(AgentTypeKey::Id("no-such-id"), &values)
            .await
            .expect_err("no type has the id");
        assert_eq!(unknown.to_string(), "no agent type has id \"no-such-id\"");

        let deleted = db.start_profile_delete(&name("claude-code")).await;
        assert!(deleted.expect("delete"));
        let gone = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &values)
            .await
            .expect_err("the profile is gone");
        assert_eq!(gone.to_string(), "no start profile named \"claude-code\"");
        assert!(
            matches!(
                &gone,
                AgentTypeStartLineError::Line(inner)
                    if matches!(**inner, StartRowsError::ProfileNotFound { .. })
            ),
            "{gone:?}"
        );
    }

    /// `agent_type_start_line_with` fills the start profile the caller names in place of the
    /// type's own and says which one it used; it reads the type as `agent_type_start_line`
    /// does. A named profile no row has is refused in the store's words, naming it. Control:
    /// with no profile named, the builder's line is its own `claude-code` line.
    ///
    /// Red: in `SettingsDb::agent_type_start_line_with`, read the type's own profile whatever
    /// `profile` gives.
    #[tokio::test]
    async fn a_named_start_profile_fills_in_place_of_the_types_own() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let values = fable9_values();
        let builder = AgentTypeKey::Name("builder");
        let own = db
            .agent_type_start_line_with(builder, &values, None, &crate::LineEdits::default())
            .await
            .expect("the builder's own line");
        assert_eq!(own.profile, name("claude-code"));
        assert_eq!(
            own,
            db.agent_type_start_line(builder, &values)
                .await
                .expect("the same line by the plain call")
        );
        assert!(own.uses_board_config);

        let codex = db
            .agent_type_start_line_with(
                builder,
                &values,
                Some(&name("codex")),
                &crate::LineEdits::default(),
            )
            .await
            .expect("the codex line for the builder");
        assert_eq!(codex.profile, name("codex"));
        assert_eq!(codex.agent_type, own.agent_type);
        assert!(
            codex.words.iter().any(|word| word.text == "--"),
            "the codex line holds its --"
        );
        assert!(!codex.uses_board_config);

        let missing = db
            .agent_type_start_line_with(
                builder,
                &values,
                Some(&name("no-such-profile")),
                &crate::LineEdits::default(),
            )
            .await
            .expect_err("no row has the profile");
        assert_eq!(
            missing.to_string(),
            "no start profile named \"no-such-profile\""
        );
        assert!(
            matches!(
                &missing,
                AgentTypeStartLineError::Line(inner)
                    if matches!(**inner, StartRowsError::ProfileNotFound { .. })
            ),
            "{missing:?}"
        );
    }

    /// The builder's line with `edits`, its words each as `(row, text, changed)`.
    async fn edited_words(
        db: &SettingsDb,
        values: &Values<'_>,
        profile: Option<&str>,
        edits: &crate::LineEdits,
    ) -> Result<Vec<(String, String, bool)>, AgentTypeStartLineError> {
        let profile = profile.map(name);
        let line = db
            .agent_type_start_line_with(
                AgentTypeKey::Name("builder"),
                values,
                profile.as_ref(),
                edits,
            )
            .await?;
        Ok(line
            .words
            .into_iter()
            .map(|word| {
                let source = match word.source {
                    LineSource::Before => "before".to_owned(),
                    LineSource::Component(component) => component.as_str().to_owned(),
                };
                (source, word.text, word.changed)
            })
            .collect())
    }

    /// The edits a launch call holds, which must read.
    fn edits_of(call: crate::LaunchCall) -> crate::LineEdits {
        call.edits().expect("the call reads")
    }

    /// A launch's model, `--set`, `--unset`, `--word` and `--drop` change only its own line,
    /// and each word they changed is marked so; every other word is not. The stored profile
    /// is the same afterwards. Control: with no edit no word is marked.
    ///
    /// Red: in `EditedLine::changed`, answer `false`, and no word is marked.
    #[tokio::test]
    async fn a_launchs_edits_change_its_line_and_mark_each_changed_word() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let stored = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("the shipped profile");
        let own = edited_words(&db, &fable9_values(), None, &crate::LineEdits::default())
            .await
            .expect("the builder's own line");
        assert!(own.iter().all(|(_, _, changed)| !changed), "{own:?}");
        let edits = edits_of(crate::LaunchCall {
            model: Some("claude-opus-5-5".to_owned()),
            set: vec![
                "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0".to_owned(),
                "HYLLA_MADE_UP=1".to_owned(),
            ],
            unset: vec!["CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_owned()],
            words: vec!["6.2=plan".to_owned()],
            drops: vec!["3".to_owned()],
            ..crate::LaunchCall::default()
        });
        let line = edited_words(&db, &fable9_values(), None, &edits)
            .await
            .expect("the edited line");
        let changed: Vec<(&str, &str)> = line
            .iter()
            .filter(|(_, _, changed)| *changed)
            .map(|(row, text, _)| (row.as_str(), text.as_str()))
            .collect();
        assert_eq!(
            changed,
            [
                (
                    "before",
                    "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0 HYLLA_MADE_UP=1"
                ),
                ("claude-model", "claude-opus-5-5"),
                ("claude-permission-mode", "plan"),
            ]
        );
        assert!(
            !line.iter().any(|(row, _, _)| row == "claude-channels"),
            "place 3 is dropped: {line:?}"
        );
        assert_eq!(line.len() + 2, own.len(), "only the two channel words went");
        assert_eq!(
            db.start_profile_get(&name("claude-code"))
                .await
                .expect("the profile"),
            stored,
            "no stored row changed"
        );
    }

    /// What a launch's edits take out whole is named on its line, since no word shows it: the
    /// before text that unsetting every name of it emptied, and each dropped place with the
    /// component that stood there. Control: edits that keep the before text and drop no
    /// place take nothing out.
    ///
    /// Red: in `EditedLine::taken_out`, answer `Vec::new()`.
    #[tokio::test]
    async fn a_launchs_edits_name_what_they_take_out_whole() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let stored = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("the shipped profile");
        let unset: Vec<String> = stored
            .before
            .split(' ')
            .filter_map(|word| word.split_once('=').map(|(name, _)| name.to_owned()))
            .collect();
        assert!(!unset.is_empty(), "the shipped profile sets names");
        let builder = AgentTypeKey::Name("builder");
        let emptied = edits_of(crate::LaunchCall {
            unset,
            drops: vec!["3".to_owned()],
            ..crate::LaunchCall::default()
        });
        let line = db
            .agent_type_start_line_with(builder, &fable9_values(), None, &emptied)
            .await
            .expect("the edited line");
        assert!(
            line.words
                .iter()
                .all(|word| !matches!(word.source, LineSource::Before)),
            "no before word is left"
        );
        assert_eq!(
            line.taken_out,
            [
                crate::TakenOut::Before,
                crate::TakenOut::Place {
                    place: 3,
                    component: stored.components[2].component.clone(),
                },
            ]
        );
        let kept = edits_of(crate::LaunchCall {
            words: vec!["6.2=plan".to_owned()],
            ..crate::LaunchCall::default()
        });
        let control = db
            .agent_type_start_line_with(builder, &fable9_values(), None, &kept)
            .await
            .expect("the edited line");
        assert!(control.taken_out.is_empty(), "{:?}", control.taken_out);
    }

    /// `--use` swaps the component at a place and `--add` puts one in before a place; every
    /// word of each is marked changed. Here the permission mode moves to place 2.
    ///
    /// Red: in `edited`, push each added place after the place it names, and the order differs.
    #[tokio::test]
    async fn use_and_add_put_stored_components_at_their_places() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let edits = edits_of(crate::LaunchCall {
            uses: vec!["3=claude-name".to_owned()],
            adds: vec!["2=claude-permission-mode".to_owned()],
            drops: vec!["4".to_owned(), "6".to_owned()],
            ..crate::LaunchCall::default()
        });
        let line = edited_words(&db, &fable9_values(), None, &edits)
            .await
            .expect("the edited line");
        let rows: Vec<(&str, bool)> = line
            .iter()
            .map(|(row, _, changed)| (row.as_str(), *changed))
            .collect();
        assert_eq!(
            rows,
            [
                ("before", false),
                ("claude-program", false),
                ("claude-permission-mode", true),
                ("claude-permission-mode", true),
                ("claude-board-connection", false),
                ("claude-board-connection", false),
                ("claude-name", true),
                ("claude-name", true),
                ("claude-model", false),
                ("claude-model", false),
                ("claude-agent-type", false),
                ("claude-agent-type", false),
                ("claude-first-prompt", false),
            ]
        );
    }

    /// The rows of an edited line list every place in line order with what the call did to it:
    /// an added row with its add, a swapped place with the profile's own, a dropped place where
    /// it stood with no word marked changed, and a given word marked alone. The extra words go
    /// before the row whose first word guards the first prompt: here the agent type's flag.
    ///
    /// Red: in `EditedLine::rows`, push each dropped row after every place, and the order differs.
    #[tokio::test]
    async fn the_rows_of_an_edited_line_say_what_the_call_did_at_each_place() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let stored = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("the shipped profile");
        let own = |place: usize| stored.components[place - 1].component.clone();
        let edits = edits_of(crate::LaunchCall {
            uses: vec!["3=claude-name".to_owned()],
            adds: vec!["2=claude-permission-mode".to_owned()],
            drops: vec!["4".to_owned()],
            words: vec!["6.2=plan".to_owned()],
            ..crate::LaunchCall::default()
        });
        let line = db
            .agent_type_start_line_with(
                AgentTypeKey::Name("builder"),
                &fable9_values(),
                None,
                &edits,
            )
            .await
            .expect("the edited line");
        /// A row's component, place, add, and whether it was dropped or given a word.
        type Shown = (ProfileName, Option<usize>, Option<usize>, bool, bool);
        let shown: Vec<Shown> = line
            .rows
            .iter()
            .map(|row| {
                (
                    row.component.clone(),
                    row.place,
                    row.added,
                    row.dropped,
                    row.words_given,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (own(1), Some(1), None, false, false),
                (name("claude-permission-mode"), None, Some(0), false, false),
                (own(2), Some(2), None, false, false),
                (name("claude-name"), Some(3), None, false, false),
                (own(4), Some(4), None, true, false),
                (own(5), Some(5), None, false, false),
                (own(6), Some(6), None, false, true),
                (own(7), Some(7), None, false, false),
                (own(8), Some(8), None, false, false),
            ]
        );
        assert_eq!(line.rows[3].swapped_from, Some(own(3)));
        assert!(
            line.rows
                .iter()
                .enumerate()
                .all(|(at, row)| (at == 3) == row.swapped_from.is_some())
        );
        assert!(line.rows[3].words.iter().all(|word| word.changed));
        assert!(line.rows[4].words.iter().all(|word| !word.changed));
        let given: Vec<(&str, bool)> = line.rows[6]
            .words
            .iter()
            .map(|word| (word.text.as_str(), word.changed))
            .collect();
        assert_eq!(given.get(1), Some(&("plan", true)), "{given:?}");
        assert!(!given[0].1, "{given:?}");
        assert_eq!(
            line.extra_row.map(|at| line.rows[at].component.clone()),
            Some(own(7))
        );
    }

    /// An edit that does not fit the profile is refused naming what is wrong, and a line the
    /// edits leave unable to start is refused by the rule it breaks: here the first prompt no
    /// longer follows the one-value flag, and a key-like value set in the before text, which
    /// is not shown.
    ///
    /// Red: in `edited`, drop the `place_at("drop", ...)` check, and place 9 is let through.
    #[tokio::test]
    async fn an_edit_that_does_not_fit_or_breaks_the_line_is_refused() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let values = fable9_values();
        let refused = |e: AgentTypeStartLineError| match e {
            AgentTypeStartLineError::Line(inner) => *inner,
            other => panic!("not the store's refusal: {other:?}"),
        };
        let call = crate::LaunchCall::default;
        for (edits, want) in [
            (
                crate::LaunchCall {
                    drops: vec!["9".to_owned()],
                    ..call()
                },
                CallEditError::NoPlace {
                    flag: "drop",
                    place: 9,
                    places: 8,
                },
            ),
            (
                crate::LaunchCall {
                    adds: vec!["10=claude-name".to_owned()],
                    ..call()
                },
                CallEditError::NoPlace {
                    flag: "add",
                    place: 10,
                    places: 8,
                },
            ),
            (
                crate::LaunchCall {
                    words: vec!["1.2=x".to_owned()],
                    ..call()
                },
                CallEditError::NoWord {
                    place: 1,
                    word: 2,
                    words: 1,
                },
            ),
            (
                crate::LaunchCall {
                    unset: vec!["NOT_SET".to_owned()],
                    ..call()
                },
                CallEditError::NotSet {
                    name: "NOT_SET".to_owned(),
                },
            ),
        ] {
            let e = edited_words(&db, &values, None, &edits_of(edits))
                .await
                .expect_err("refused");
            let e = refused(e);
            assert!(
                matches!(&e, StartRowsError::Edit(found) if *found == want),
                "{e:?}"
            );
            assert!(
                e.to_string()
                    .starts_with("this launch's change to its start line is refused: "),
                "{e}"
            );
        }
        let missing = crate::LaunchCall {
            uses: vec!["2=no-such".to_owned()],
            ..call()
        };
        let e = refused(
            edited_words(&db, &values, None, &edits_of(missing))
                .await
                .expect_err("no such component"),
        );
        assert_eq!(e.to_string(), "no start component named \"no-such\"");
        let unguarded = crate::LaunchCall {
            adds: vec!["8=claude-channels".to_owned()],
            ..call()
        };
        let e = refused(
            edited_words(&db, &values, None, &edits_of(unguarded))
                .await
                .expect_err("the prompt has lost its guard"),
        );
        assert!(
            matches!(
                &e,
                StartRowsError::Profile {
                    fault: ProfileFault::PromptPosition { .. },
                    ..
                }
            ),
            "{e:?}"
        );
        let key = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        let keyed = crate::LaunchCall {
            set: vec![format!("HYLLA_X={key}")],
            ..call()
        };
        let e = edited_words(&db, &values, None, &edits_of(keyed))
            .await
            .expect_err("a key in the before text");
        assert!(!e.to_string().contains(&key), "{e}");
        assert!(matches!(
            refused(e),
            StartRowsError::Profile {
                fault: ProfileFault::BeforeKeyLike { .. },
                ..
            }
        ));
    }

    /// The `{model}` slot takes the launch's model, then the start profile's default model,
    /// then the agent type's own; the profile's model reads back in its declaration and a model
    /// that is no model name is refused at the set.
    ///
    /// Red: in `agent_type_start_line_with`, drop
    /// `.or((!profile_model.is_empty()).then_some(profile_model))`, and the type's model fills.
    #[tokio::test]
    async fn the_model_is_the_launchs_then_the_profiles_then_the_types() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let values = Values {
            model: None,
            ..fable9_values()
        };
        let model_word = |line: Vec<(String, String, bool)>| {
            line.into_iter()
                .find(|(row, _, _)| row == "codex-model")
                .map(|(_, text, changed)| (text, changed))
        };
        let none = crate::LineEdits::default();
        let typed = edited_words(&db, &values, Some("codex"), &none)
            .await
            .expect("the type's model");
        assert_eq!(
            model_word(typed),
            Some(("--model=claude-opus-5-5".to_owned(), false))
        );
        let mut declared = db
            .start_profile_declaration("codex")
            .await
            .expect("the declaration");
        declared["model"] = "-x".into();
        let refused = db
            .start_profile_set_declaration("codex", &declared.to_string())
            .await
            .expect_err("no model name");
        assert!(
            matches!(
                &refused,
                StartRowsError::Model {
                    reason: "starts with a dash",
                    ..
                }
            ),
            "{refused:?}"
        );
        declared["model"] = "gpt-made-up".into();
        db.start_profile_set_declaration("codex", &declared.to_string())
            .await
            .expect("a default model");
        assert_eq!(
            db.start_profile_get(&name("codex"))
                .await
                .expect("the profile")
                .model,
            "gpt-made-up"
        );
        let declared = db
            .start_profile_declaration("codex")
            .await
            .expect("the declaration");
        assert_eq!(declared["model"], "gpt-made-up");
        let profiled = edited_words(&db, &values, Some("codex"), &none)
            .await
            .expect("the profile's model");
        assert_eq!(
            model_word(profiled),
            Some(("--model=gpt-made-up".to_owned(), false))
        );
        let launch = edits_of(crate::LaunchCall {
            model: Some("gpt-for-this-launch".to_owned()),
            ..crate::LaunchCall::default()
        });
        let launched = edited_words(&db, &values, Some("codex"), &launch)
            .await
            .expect("the launch's model");
        assert_eq!(
            model_word(launched),
            Some(("--model=gpt-for-this-launch".to_owned(), true))
        );
        let mut cleared = declared.clone();
        cleared.as_object_mut().expect("an object").remove("model");
        db.start_profile_set_declaration("codex", &cleared.to_string())
            .await
            .expect("a declaration with no model clears it");
        assert_eq!(
            db.start_profile_get(&name("codex"))
                .await
                .expect("the profile")
                .model,
            ""
        );
    }

    /// Every shipped type starts with `claude-code` and fills its line with its own model when
    /// the caller gives none: `--model`, then the type's model, from the `claude-model` place.
    /// The shipped models are pinned: orch `claude-fable-5-2`, and builder, planner, researcher
    /// and verifier `claude-opus-5-5`. A model the caller gives wins over the type's own.
    ///
    /// Red: in `SettingsDb::agent_type_start_line`, change
    /// `model: values.model.or((!own.is_empty()).then_some(own)),` to `model: values.model,`.
    /// Also red: set `"model"` of the orch to `"claude-opus-5-5"` in `seed/agent_types.json`.
    /// Also red: change that line to `model: (!own.is_empty()).then_some(own).or(values.model),`.
    #[tokio::test]
    async fn every_shipped_claude_type_previews_with_its_model() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed rows");
        db.seed_default_agent_types().await.expect("seed the types");
        let no_model = Values {
            model: None,
            ..fable9_values()
        };
        let types = db.agent_type_list(None).await.expect("the types").items;
        let mut filled = Vec::new();
        for row in &types {
            if row.declaration.profile != "claude-code" {
                continue;
            }
            let name = row.declaration.name.as_str();
            let line = db
                .agent_type_start_line(AgentTypeKey::Id(&row.id), &no_model)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let words = traced(&line.words);
            let at = words
                .iter()
                .position(|word| *word == ("claude-model", "--model"))
                .unwrap_or_else(|| panic!("{name}: no --model in {words:?}"));
            assert_eq!(
                words.get(at + 1),
                Some(&("claude-model", row.declaration.model.as_str())),
                "{name}"
            );
            filled.push((name, row.declaration.model.as_str()));
        }
        assert_eq!(
            filled,
            [
                ("builder", "claude-opus-5-5"),
                ("orch", "claude-fable-5-2"),
                ("planner", "claude-opus-5-5"),
                ("researcher", "claude-opus-5-5"),
                ("verifier", "claude-opus-5-5"),
            ]
        );
        assert_eq!(filled.len(), types.len(), "every shipped type fills");
        let given = Values {
            model: Some("claude-fable-5-2"),
            ..fable9_values()
        };
        let line = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &given)
            .await
            .expect("the builder fills with the caller's model");
        let words = traced(&line.words);
        let at = words
            .iter()
            .position(|word| *word == ("claude-model", "--model"))
            .unwrap_or_else(|| panic!("no --model in {words:?}"));
        assert_eq!(
            words.get(at + 1),
            Some(&("claude-model", "claude-fable-5-2")),
            "the caller's model wins"
        );
    }

    /// A type whose profile is `claude-code` and that has no model, filled with no model given,
    /// is refused in plain words that name the type and the tool that sets its model. The
    /// control is the same type with a model given by the caller, which fills.
    ///
    /// Red: in `seed/start_profiles.json`, set the `claude-model` place of `claude-code` back
    /// to `"optional": true`.
    #[tokio::test]
    async fn a_claude_type_with_no_model_is_refused_in_plain_words() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed rows");
        db.seed_default_agent_types().await.expect("seed the types");
        let mut bare = db
            .agent_type_get_by_name("builder")
            .await
            .expect("read")
            .expect("the shipped builder")
            .declaration;
        bare.name = "bare-builder".to_owned();
        bare.model = String::new();
        db.agent_type_upsert(None, &bare.stated())
            .await
            .expect("a type with no model");
        let no_model = Values {
            model: None,
            ..fable9_values()
        };
        let err = db
            .agent_type_start_line(AgentTypeKey::Name("bare-builder"), &no_model)
            .await
            .expect_err("a claude-code type with no model has no line");
        assert!(
            matches!(&err, AgentTypeStartLineError::NoModel { name } if name == "bare-builder"),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            "agent type \"bare-builder\" has no model; set it with hylla_admin_agent_type_upsert"
        );
        db.agent_type_start_line(AgentTypeKey::Name("bare-builder"), &fable9_values())
            .await
            .expect("control: a model the caller gives fills");
    }

    /// The start line says where a caller's extra words go: at the first word of what guards
    /// the first prompt, so the prompt still stands by the prompt-position rule. Claude lists
    /// two one-value guards: `--append-system-prompt` and `--system-prompt`. The shipped
    /// claude-code profile uses the former. The shipped codex profile uses `--`.
    /// With no prompt given there is no place; a profile
    /// with no `{prompt}` slot has no prompt place at all. Two words put at that place leave
    /// the prompt last and right after its guard. Red: in `Template::fill`, change
    /// `extra_at = Some(first_separator.or(flag).unwrap_or(here));` to
    /// `extra_at = Some(here);`, and the claude-code and codex places fail.
    #[tokio::test]
    async fn the_start_line_says_where_extra_words_go() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let claude = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &fable9_values())
            .await
            .expect("the builder fills");
        assert_eq!(claude.agent_type.declaration.profile, "claude-code");
        let flag = claude
            .words
            .iter()
            .position(|word| word.text == "--append-system-prompt")
            .expect("the claude-code line holds its guard flag");
        assert_eq!(claude.extra_at, Some(flag));
        assert!(claude.has_prompt_place);
        assert!(claude.uses_board_config);

        let with_profile = |type_name: &str, profile: &str| {
            let mut declared = claude.agent_type.declaration.clone();
            declared.name = type_name.to_owned();
            declared.profile = profile.to_owned();
            declared.stated()
        };
        db.agent_type_upsert(None, &with_profile("codex-builder", "codex"))
            .await
            .expect("a codex type");
        let codex_values = Values {
            prompt: Some(FIRST_PROMPT),
            ..Values::default()
        };
        let codex = db
            .agent_type_start_line(AgentTypeKey::Name("codex-builder"), &codex_values)
            .await
            .expect("the codex type fills");
        let separator = codex
            .words
            .iter()
            .position(|word| word.text == "--")
            .expect("the codex line holds its --");
        assert_eq!(codex.extra_at, Some(separator));
        assert!(codex.has_prompt_place);
        assert!(!codex.uses_board_config);

        let no_prompt = Values {
            prompt: None,
            ..fable9_values()
        };
        let unprompted = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &no_prompt)
            .await
            .expect("the builder fills with no prompt");
        assert_eq!(unprompted.extra_at, None);
        assert!(unprompted.has_prompt_place);

        db.start_profile_create(&name("no-prompt"), "", &places(&[("codex-program", false)]))
            .await
            .expect("a profile with no prompt slot");
        db.agent_type_upsert(None, &with_profile("no-prompt-type", "no-prompt"))
            .await
            .expect("a type with no prompt place");
        let placeless = db
            .agent_type_start_line(AgentTypeKey::Name("no-prompt-type"), &codex_values)
            .await
            .expect("the type fills");
        assert_eq!(placeless.extra_at, None);
        assert!(!placeless.has_prompt_place);
        assert!(!placeless.uses_board_config);

        for (line, guard_back) in [(&claude, 3), (&codex, 2)] {
            let at = line.extra_at.expect("a place for extra words");
            let mut words: Vec<&str> = line.words.iter().map(|word| word.text.as_str()).collect();
            let guard = words[at];
            words.insert(at, "--extra-two");
            words.insert(at, "--extra-one");
            assert_eq!(words.last(), Some(&FIRST_PROMPT), "{words:?}");
            assert_eq!(words[words.len() - guard_back], guard, "{words:?}");
        }
    }

    /// No word the developer does not type comes back. Control, one per line: put the
    /// `claude-settings` place back in the claude-code profile, or `claude-only-board-connection`,
    /// or the `--` word in `claude-first-prompt`, or the one-word `--model={model}`, or
    /// `export` in the before text, and its line fails.
    #[tokio::test]
    async fn the_claude_code_line_holds_no_word_a_person_does_not_type() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        let line = db
            .start_line(&name("claude-code"), &fable9_values())
            .await
            .expect("the shipped profile fills");
        let words: Vec<&str> = line.iter().map(|word| word.text.as_str()).collect();
        assert!(!words.contains(&"/bin/sh"), "{words:?}");
        assert!(!words.contains(&"hylla-launch"), "{words:?}");
        assert!(
            !words.iter().any(|w| w.starts_with("--settings")),
            "{words:?}"
        );
        assert!(!words.contains(&"--strict-mcp-config"), "{words:?}");
        assert!(!words.contains(&"--"), "{words:?}");
        for flag in ["name", "model", "mcp-config", "permission-mode"] {
            let joined = format!("--{flag}=");
            assert!(
                !words.iter().any(|w| w.starts_with(&joined)),
                "{joined}: {words:?}"
            );
        }
        assert!(!words[0].contains("export"), "{words:?}");
    }

    /// The codex profile and its components ship as the release before shipped them.
    /// Control: change any codex word or place in the seed files and this fails.
    #[test]
    fn the_codex_rows_are_unchanged() {
        let codex = |text: &str| -> Vec<Json> {
            serde_json::from_str::<Vec<Json>>(text)
                .expect("a seed file")
                .into_iter()
                .filter(|row| row["name"].to_string().contains("codex"))
                .collect()
        };
        assert_eq!(codex(SEED_START_COMPONENTS), codex(BEFORE_COMPONENTS));
        assert_eq!(codex(SEED_START_PROFILES), codex(BEFORE_PROFILES));
        assert_eq!(codex(SEED_START_PROFILES).len(), 1);
    }

    /// A store that ran the release before, holding its rows and records as that release's
    /// seed wrote them. Its claude-code before text starts with `export`, which this release
    /// refuses at a save, so the rows are written past the save checks.
    async fn ran_the_release_before(db: &SettingsDb) {
        let shipped = parse_shipped(BEFORE_COMPONENTS, BEFORE_PROFILES).expect("it parses");
        let now = util::now_rfc3339().expect("now");
        db.conn()
            .with_conn(move |conn| -> Result<(), StartRowsError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                for c in &shipped.components {
                    insert_component(&tx, &c.name, &c.words, now.clone())?;
                    insert_record(&tx, CS, c.name.as_str(), Some(c.hash.as_str()), &now)?;
                }
                for p in &shipped.profiles {
                    insert_profile(&tx, &p.name, p.before.clone(), &p.entries, now.clone())?;
                    insert_record(&tx, PS, p.name.as_str(), Some(p.hash.as_str()), &now)?;
                }
                commit_with_lock_retry(tx)?;
                Ok(())
            })
            .await
            .expect("the release before's rows");
    }

    /// Sets the stored before text of `profile` to `before` as an edit under the release
    /// before could, past this release's save check.
    async fn edit_before(db: &SettingsDb, profile: &str, before: &str) {
        db.conn()
            .execute(
                "UPDATE start_profiles SET before_text = ?1 WHERE name = ?2",
                [
                    Value::Text(before.to_owned()),
                    Value::Text(profile.to_owned()),
                ],
            )
            .await
            .expect("the user's edit");
    }

    /// A store that ran the release before moves its unedited claude-code rows to the typed
    /// line at the next seed, and the two components no profile names any more go with their
    /// records. Control: make `verdict` answer `EditedKept` for an unedited row, or leave
    /// `retire_components` out of `seed_in`, and this fails.
    #[tokio::test]
    async fn an_unedited_claude_code_profile_moves_to_the_typed_line() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        let seeded = db.seed_default_start_rows().await.expect("this release");
        assert_eq!(seeded.held_back, None);
        assert!(seeded.report.edited_kept.is_empty(), "{seeded:?}");
        assert!(
            seeded
                .report
                .updated
                .contains(&shipped_row_id(PS, "claude-code")),
            "{seeded:?}"
        );
        let line = db
            .start_line(&name("claude-code"), &fable9_values())
            .await
            .expect("the moved profile fills");
        assert_eq!(traced(&line), fable9_expected());
        for gone in ["claude-settings", "claude-only-board-connection"] {
            assert!(
                matches!(
                    db.start_component_get(&name(gone)).await,
                    Err(StartRowsError::ComponentNotFound { .. })
                ),
                "{gone}"
            );
            assert_eq!(record(&db, CS, gone).await, None, "{gone}");
        }
    }

    /// A component this release no longer ships stays while a project profile reads it, as it
    /// stays while one of the user's profiles names it.
    ///
    /// Red: in `retired_component`, drop `&& !project_profile_reads_user_component(tx, &name)?`.
    #[tokio::test]
    async fn a_retired_component_a_project_profile_reads_stays() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        db.conn()
            .execute_batch(
                r#"INSERT INTO project_start_profiles (project, name, before_text, components,
                       created_at, updated_at)
                   VALUES ('/work/project', 'mine', '',
                       '[{"component":"claude-program","optional":false},
                         {"component":"claude-settings","optional":true}]',
                       '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')"#,
            )
            .await
            .expect("a project profile");
        let seeded = db.seed_default_start_rows().await.expect("this release");
        assert_eq!(seeded.held_back, None);
        db.start_component_get(&name("claude-settings"))
            .await
            .expect("the project profile still reads it");
        assert!(
            matches!(
                db.start_component_get(&name("claude-only-board-connection"))
                    .await,
                Err(StartRowsError::ComponentNotFound { .. })
            ),
            "the control goes"
        );
    }

    /// A store seeded by the release whose claude-code profile marked its model place optional
    /// moves that unedited profile to this release's body, where the model is required. The
    /// control is the codex profile, whose model place stays optional.
    ///
    /// Red: in `seed/start_profiles.json`, set the `claude-model` place of `claude-code` back
    /// to `"optional": true`.
    #[tokio::test]
    async fn an_unedited_claude_code_profile_moves_to_the_required_model() {
        let mut profiles: Vec<Json> = serde_json::from_str(SEED_START_PROFILES).expect("profiles");
        let claude = profiles
            .iter_mut()
            .find(|row| row["name"] == "claude-code")
            .expect("the claude-code profile");
        let place = claude["declaration"]["components"]
            .as_array_mut()
            .expect("its places")
            .iter_mut()
            .find(|place| place["component"] == "claude-model")
            .expect("the model place");
        place["optional"] = json!(true);
        let earlier = Json::Array(profiles).to_string();
        let db = memory().await;
        db.seed_start_rows(SEED_START_COMPONENTS, &earlier)
            .await
            .expect("the release with an optional model");
        let model_place = |row: &StartProfile| {
            row.components
                .iter()
                .find(|entry| entry.component.as_str() == "claude-model")
                .map(|entry| entry.optional)
        };
        let before = profile(&db, "claude-code").await.expect("earlier");
        assert_eq!(model_place(&before), Some(true));

        let seeded = db.seed_default_start_rows().await.expect("this release");
        assert_eq!(seeded.held_back, None);
        assert_eq!(
            seeded.report.updated,
            [shipped_row_id(PS, "claude-code")],
            "{seeded:?}"
        );
        assert!(seeded.report.edited_kept.is_empty(), "{seeded:?}");
        let moved = profile(&db, "claude-code").await.expect("moved");
        assert_eq!(model_place(&moved), Some(false));
        let codex = profile(&db, "codex").await.expect("the codex profile");
        let codex_model = codex
            .components
            .iter()
            .find(|entry| entry.component.as_str() == "codex-model")
            .map(|entry| entry.optional);
        assert_eq!(codex_model, Some(true));
    }

    /// No shipped profile moves a program's config folder: Claude Code keeps its default
    /// folder, and a set `CLAUDE_CONFIG_DIR` moves even its `.claude.json` into the folder named.
    ///
    /// Red: put `CLAUDE_CONFIG_DIR=$HOME/.claude-hylla` back at the start of the claude-code
    /// before text in `seed/start_profiles.json`.
    #[test]
    fn no_shipped_profile_names_a_config_folder() {
        let profiles: Vec<Json> = serde_json::from_str(SEED_START_PROFILES).expect("profiles");
        assert_eq!(profiles.len(), SHIPPED_PROFILES.len());
        for row in &profiles {
            let profile = row["name"].as_str().expect("a name");
            let before = row["declaration"]["before_text"]
                .as_str()
                .expect("a before text");
            assert!(!before.contains("CLAUDE_CONFIG_DIR"), "{profile}: {before}");
        }
    }

    /// The claude-code body an earlier release shipped: its before text moved
    /// Claude Code's config folder.
    fn with_the_config_folder_before() -> String {
        let mut profiles: Vec<Json> = serde_json::from_str(SEED_START_PROFILES).expect("profiles");
        let claude = profiles
            .iter_mut()
            .find(|row| row["name"] == "claude-code")
            .expect("the claude-code profile");
        claude["declaration"]["before_text"] = json!(format!(
            "CLAUDE_CONFIG_DIR=$HOME/.claude-hylla {CLAUDE_BEFORE}"
        ));
        Json::Array(profiles).to_string()
    }

    /// A store seeded by the release whose claude-code before text set `CLAUDE_CONFIG_DIR`
    /// moves that unedited profile to this release's before text, and keeps one the user
    /// edited, named. The codex profile, which did not change, is not rewritten.
    ///
    /// Red: put `CLAUDE_CONFIG_DIR=$HOME/.claude-hylla` back at the start of the claude-code
    /// before text in `seed/start_profiles.json`.
    #[tokio::test]
    async fn a_claude_code_profile_drops_the_config_folder_unless_edited() {
        for (case, edited) in [("unedited", None), ("edited", Some("MINE=1"))] {
            let db = memory().await;
            db.seed_start_rows(SEED_START_COMPONENTS, &with_the_config_folder_before())
                .await
                .expect("the release that set the config folder");
            let earlier = profile(&db, "claude-code").await.expect("earlier");
            assert!(earlier.before.starts_with("CLAUDE_CONFIG_DIR="), "{case}");
            if let Some(before) = edited {
                edit_before(&db, "claude-code", before).await;
            }

            let seeded = db.seed_default_start_rows().await.expect("this release");
            assert_eq!(seeded.held_back, None, "{case}");
            let id = [shipped_row_id(PS, "claude-code")];
            let after = profile(&db, "claude-code").await.expect("after");
            match edited {
                None => {
                    assert_eq!(seeded.report.updated, id, "{case}: {seeded:?}");
                    assert!(seeded.report.edited_kept.is_empty(), "{case}: {seeded:?}");
                    assert_eq!(after.before, CLAUDE_BEFORE, "{case}");
                }
                Some(before) => {
                    assert!(seeded.report.updated.is_empty(), "{case}: {seeded:?}");
                    assert_eq!(seeded.report.edited_kept, id, "{case}: {seeded:?}");
                    assert_eq!(after.before, before, "{case}");
                }
            }
        }
    }

    /// A claude-code profile the user edited under the release before is kept at the next
    /// seed and named, and the components it still names stay, when this release's checks
    /// pass it: here its before text is plain words and the type sentence pair stands
    /// before the first prompt. Control: make `verdict` answer `Replace` for an edited row
    /// and this fails.
    #[tokio::test]
    async fn an_edited_claude_code_profile_is_kept_and_named() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        let old = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("the earlier profile");
        let mut mine = old.components.clone();
        let at = mine
            .iter()
            .position(|e| e.component == name("claude-agent-type"))
            .expect("the type place");
        let agent_type = mine.remove(at);
        mine.insert(mine.len() - 1, agent_type);
        let before = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 MINE=1";
        db.start_profile_update(&name("claude-code"), before, &mine)
            .await
            .expect("the user's edit");
        let seeded = db.seed_default_start_rows().await.expect("this release");
        assert_eq!(seeded.held_back, None);
        assert_eq!(
            seeded.report.edited_kept,
            [shipped_row_id(PS, "claude-code")]
        );
        let kept = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("the kept profile");
        assert_eq!(kept.before, before);
        assert_eq!(kept.components, mine);
        for named in ["claude-settings", "claude-only-board-connection"] {
            db.start_component_get(&name(named))
                .await
                .expect("a kept profile still names it");
        }
    }

    /// The claude-code profile the user edited under the release before, as that release let
    /// him, still starts with `export`: typed, `export` would take every word as its
    /// argument and Claude Code would never start. This release's seed is held back, writes
    /// nothing, keeps the row as it is and names it. Control: make `check_before` answer
    /// `Ok(())` and the fault is no longer the before text.
    #[tokio::test]
    async fn an_earlier_edited_profile_that_starts_with_export_holds_the_seed_back() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        let mine = "export CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 MINE=1";
        edit_before(&db, "claude-code", mine).await;
        let before = snapshot(&db).await;

        let refused = db
            .seed_start_rows(SEED_START_COMPONENTS, SEED_START_PROFILES)
            .await
            .expect_err("the kept profile cannot start");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile {
                    profile,
                    fault: ProfileFault::BeforeText,
                    ..
                } if *profile == name("claude-code")
            ),
            "{refused:?}"
        );
        let seeded = db.seed_default_start_rows().await.expect("held back");
        let held = seeded.held_back.expect("held back");
        assert_eq!(
            held,
            kept_breaks("claude-code", ProfileFaultKind::BeforeText)
        );
        let warning = held.warning();
        assert!(warning.contains("start_profiles/claude-code"), "{warning}");
        assert!(
            warning.contains("the text before the command is not plain NAME=value words"),
            "{warning}"
        );
        assert_eq!(seeded.report, ShippedSeedReport::default());
        assert_eq!(snapshot(&db).await, before);
        let kept = profile(&db, "claude-code").await.expect("kept");
        assert_eq!(kept.before, mine);
    }

    /// A claude-code profile the user edited under the release before keeps its old order,
    /// where the channels pair stands right before the first prompt. The unedited
    /// first-prompt component loses its `--` at this seed, and
    /// `--dangerously-load-development-channels` may take the prompt as one more value, so
    /// the seed is held back, writes nothing, and its warning names the profile and the rule
    /// it would break. Control: add `("claude", "--dangerously-load-development-channels")` to
    /// `ONE_VALUE_FLAGS` and the seed lands; make `held_back` drop the fault kind and the
    /// warning check fails.
    #[tokio::test]
    async fn a_kept_profile_whose_prompt_would_follow_the_channels_pair_holds_the_seed_back() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        edit_before(
            &db,
            "claude-code",
            "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 MINE=1",
        )
        .await;
        let before = snapshot(&db).await;

        let refused = db
            .seed_start_rows(SEED_START_COMPONENTS, SEED_START_PROFILES)
            .await
            .expect_err("the kept profile would lose its prompt");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile {
                    component,
                    profile,
                    fault: ProfileFault::PromptPosition { component: at, word: 0 },
                } if *component == name("claude-first-prompt")
                    && *profile == name("claude-code")
                    && *at == name("claude-first-prompt")
            ),
            "{refused:?}"
        );
        let seeded = db.seed_default_start_rows().await.expect("held back");
        let held = seeded.held_back.expect("held back");
        assert_eq!(
            held,
            kept_breaks("claude-code", ProfileFaultKind::PromptPosition)
        );
        let warning = held.warning();
        assert!(warning.contains("start_profiles/claude-code"), "{warning}");
        assert!(
            warning.contains(
                "its first prompt has no \"--\" before it and does not follow the value of a \
                 flag known to take one value"
            ),
            "{warning}"
        );
        assert_eq!(snapshot(&db).await, before);
    }

    /// A claude-code profile the user edited under the release before, whose `claude-program`
    /// component he also changed to a path, is kept at the next seed. Its program word is not
    /// exactly one Hylla runs, so the seed is held back, writes nothing, and its warning names
    /// the profile, the rule and every program a profile may run. Control: make
    /// `ProfileFault::kind` answer `ProfileFaultKind::BeforeText` for `Program` and this
    /// fails; add a program to `PROGRAMS` and leave `ProfileFaultKind::rule` as it is, and
    /// the words check fails.
    #[tokio::test]
    async fn a_kept_profile_whose_program_word_is_a_path_holds_the_seed_back() {
        let db = memory().await;
        ran_the_release_before(&db).await;
        edit_before(
            &db,
            "claude-code",
            "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 MINE=1",
        )
        .await;
        let path: Vec<StartWord> = vec![vec![text("/usr/local/bin/claude")]];
        db.conn()
            .execute(
                "UPDATE start_components SET words = ?1 WHERE name = ?2",
                [
                    Value::Text(serde_json::to_string(&path).expect("words")),
                    Value::Text("claude-program".to_owned()),
                ],
            )
            .await
            .expect("the user's edit");
        let before = snapshot(&db).await;

        let refused = db
            .seed_start_rows(SEED_START_COMPONENTS, SEED_START_PROFILES)
            .await
            .expect_err("the kept profile cannot start");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile {
                    profile,
                    fault: ProfileFault::Program { .. },
                    ..
                } if *profile == name("claude-code")
            ),
            "{refused:?}"
        );
        let seeded = db.seed_default_start_rows().await.expect("held back");
        let held = seeded.held_back.expect("held back");
        assert_eq!(held, kept_breaks("claude-code", ProfileFaultKind::Program));
        let warning = held.warning();
        assert!(warning.contains("start_profiles/claude-code"), "{warning}");
        assert!(warning.contains("its program word is not"), "{warning}");
        for program in crate::launcher_arguments::PROGRAMS {
            assert!(warning.contains(&format!("{program:?}")), "{warning}");
        }
        assert_eq!(snapshot(&db).await, before);
    }

    /// The held-back seed that would break the kept profile `profile` by the rule `fault`.
    fn kept_breaks(profile: &str, fault: ProfileFaultKind) -> StartRowsHeldBack {
        StartRowsHeldBack::BreaksProfile {
            profile: shipped_row_id(PS, profile),
            fault,
        }
    }

    /// A shipped profile that cannot start holds the seed back and names its key, in the
    /// line every host logs. Control: make `held_back` answer
    /// `StartRowsHeldBack::StoredKeyLikeName` for `StartRowsError::Profile` and this fails.
    #[test]
    fn a_profile_that_cannot_start_holds_the_seed_back_by_its_key() {
        let refusal = StartRowsError::Profile {
            profile: name("claude-code"),
            fault: ProfileFault::BeforeText,
        };
        let held = held_back(refusal).expect("held back");
        assert_eq!(
            held,
            StartRowsHeldBack::ProfileCannotStart {
                profile: "start_profiles/claude-code".to_owned(),
            }
        );
        assert!(held.warning().contains("start_profiles/claude-code"));
    }

    /// The shipped codex profile builds this exact line, with no before text, when every
    /// value is given. Fails when a shipped word, its order, or the before text changes.
    #[tokio::test]
    async fn the_shipped_codex_profile_builds_the_exact_start_line() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        let full = Values {
            model: Some("gpt"),
            prompt: Some("Work card k"),
            ..Values::default()
        };
        assert_eq!(
            start_line(&db, "codex", &full).await,
            line_after("", &["codex", "--model=gpt", "--", "Work card k"])
        );
    }

    /// With no prompt, the claude-code line tells the agent its type's name in one word right
    /// after its flag, and two types change only that word. Fails when the type
    /// sentence moves, splits, or carries the type's id.
    #[tokio::test]
    async fn the_claude_code_line_carries_the_type_name_in_one_word() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        let builder = claude_values("builder", BUILDER_ID);
        let builder = start_line(&db, "claude-code", &builder).await;
        let verifier = claude_values("verifier", VERIFIER_ID);
        let verifier = start_line(&db, "claude-code", &verifier).await;
        for (argv, type_name) in [(&builder, "builder"), (&verifier, "verifier")] {
            let sentence = format!("Your Hylla agent type is {type_name}.");
            assert!(
                argv.windows(2)
                    .any(|pair| pair[0] == "--append-system-prompt" && pair[1] == sentence),
                "{argv:?}"
            );
        }
        assert_eq!(builder.len(), verifier.len());
        let differ: Vec<usize> = (0..builder.len())
            .filter(|&at| builder[at] != verifier[at])
            .collect();
        let [at] = differ.as_slice() else {
            panic!("one word differs: {differ:?}");
        };
        assert_eq!(builder[*at], "Your Hylla agent type is builder.");
        assert_eq!(verifier[*at], "Your Hylla agent type is verifier.");
    }

    /// The type is ordinary data: no check narrows it. The claude-code line and a user's own
    /// profile that places `{type}` get the name as it is given, whatever its letters; the
    /// codex line places no type. Fails when a type value is screened or changed on its way.
    #[tokio::test]
    async fn a_type_value_is_ordinary_data_in_every_profile() {
        fn typed(agent_type: &str) -> Values<'_> {
            Values {
                model: Some("gpt"),
                ..claude_values(agent_type, BUILDER_ID)
            }
        }
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        let named = start_line(&db, "claude-code", &typed("Équipe")).await;
        assert!(
            named
                .iter()
                .any(|word| word == "Your Hylla agent type is Équipe."),
            "{named:?}"
        );
        assert_eq!(
            start_line(&db, "codex", &typed("Équipe")).await,
            line_after("", &["codex", "--model=gpt"])
        );

        db.start_component_create(&name("my-type"), &[vec![text("--type="), slot("type")]])
            .await
            .expect("the user's own component");
        db.start_profile_create(
            &name("mine"),
            "",
            &places(&[("codex-program", false), ("my-type", false)]),
        )
        .await
        .expect("the user's own profile");
        assert_eq!(
            start_line(&db, "mine", &typed("Équipe")).await,
            line_after("", &["codex", "--type=Équipe"])
        );
    }

    /// A store seeded by a release whose claude-code line carried the type's id moves that
    /// unedited row to the name sentence at the next seed. Fails when the seed keeps the id
    /// sentence in a row the user never edited.
    #[tokio::test]
    async fn an_unedited_id_sentence_moves_to_the_name_sentence() {
        let earlier = SEED_START_COMPONENTS
            .replacen(
                "Your Hylla agent type is ",
                "Your Hylla agent type id is ",
                1,
            )
            .replacen("\"slot\": \"type\"", "\"slot\": \"type_id\"", 1);
        assert_ne!(earlier, SEED_START_COMPONENTS);
        let db = memory().await;
        db.seed_start_rows(&earlier, SEED_START_PROFILES)
            .await
            .expect("the earlier release");
        let values = claude_values("builder", BUILDER_ID);
        let with_id = format!("Your Hylla agent type id is {BUILDER_ID}.");
        assert!(
            start_line(&db, "claude-code", &values)
                .await
                .contains(&with_id)
        );
        db.seed_default_start_rows().await.expect("this release");
        let now = start_line(&db, "claude-code", &values).await;
        assert!(
            now.iter()
                .any(|word| word == "Your Hylla agent type is builder."),
            "{now:?}"
        );
        assert!(!now.contains(&with_id), "{now:?}");
    }

    /// The seeded profile builds this exact line, word for word, and drops the optional model
    /// and prompt places when their values are missing. Fails when a seeded row does not hold
    /// what the release ships, or a place loses its order or its mark.
    #[tokio::test]
    async fn the_seeded_profile_builds_the_exact_start_line() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        let full = Values {
            name: Some("b1"),
            agent_type: Some("builder"),
            model: Some("opus"),
            prompt: Some("Work card k"),
            ..Values::default()
        };
        assert_eq!(
            start_line(&db, "fx-line", &full).await,
            line(&[
                "claude",
                "--type=builder",
                "--name=b1",
                "--model=opus",
                "--",
                "Work card k",
            ])
        );
        let bare = Values {
            name: Some("b1"),
            agent_type: Some("builder"),
            ..Values::default()
        };
        assert_eq!(
            start_line(&db, "fx-line", &bare).await,
            line(&["claude", "--type=builder", "--name=b1"])
        );
    }

    /// A component and a profile the user edited keep the user's words when a release ships
    /// new ones, and both are named as kept. Fails when a seed overwrites an edit.
    #[tokio::test]
    async fn an_edited_row_keeps_the_users_words_and_is_reported() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        let mine = vec![vec![text("--name="), slot("name")], vec![text("--quiet")]];
        db.start_component_update(&name("fx-name"), &mine)
            .await
            .expect("edit the component");
        db.start_profile_update(&name("fx-line"), "FX_MODE=mine", &places(&A_PLACES))
            .await
            .expect("edit the profile");

        let report = seed(&db, &Release::b()).await.expect("seed B");
        assert_eq!(
            report.edited_kept,
            [ids(CS, &["fx-name"]), ids(PS, &["fx-line"])].concat()
        );
        assert_eq!(report.written(), 0, "{report:?}");
        assert_eq!(words(&db, "fx-name").await, mine);
        let kept = profile(&db, "fx-line").await.expect("the profile");
        assert_eq!(kept.before, "FX_MODE=mine");
    }

    /// Unedited rows move to the new release; rows the release did not change keep their
    /// time. Fails when an unedited row stays behind, or an unchanged row is rewritten.
    #[tokio::test]
    async fn an_unedited_row_moves_and_an_unchanged_row_is_not_rewritten() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        let before = snapshot(&db).await;
        let report = seed(&db, &Release::b()).await.expect("seed B");
        assert_eq!(
            report.updated,
            [ids(CS, &["fx-name"]), ids(PS, &["fx-line"])].concat()
        );
        let after = snapshot(&db).await;
        assert_eq!(words(&db, "fx-name").await, b_name());
        assert_eq!(
            profile(&db, "fx-line").await.expect("the profile").before,
            B_BEFORE
        );
        let b_hash = canonical_hash(&component_body(&b_name())).expect("hash");
        assert_eq!(record(&db, CS, "fx-name").await, Some(Some(b_hash)));
        for (old, new) in before.components.iter().zip(&after.components) {
            assert_eq!(old.name, new.name);
            if old.name != name("fx-name") {
                assert_eq!(old, new, "an unchanged row was rewritten");
            }
        }
    }

    /// The recorded hash is the only baseline. A row the user set back to what an earlier
    /// release shipped is an edit: the next release keeps it and reports it. Its twin, still
    /// at the recorded body, moves. Fails when a body some release once shipped counts as
    /// unedited.
    #[tokio::test]
    async fn an_edit_back_to_an_earlier_shipped_body_is_kept() {
        let c_name = vec![vec![text("--called="), slot("name")]];
        let c = Release::b().words("fx-name", &c_name);

        let edited = memory().await;
        seed(&edited, &Release::a()).await.expect("seed A");
        seed(&edited, &Release::b()).await.expect("seed B");
        edited
            .start_component_update(&name("fx-name"), &a_words("fx-name"))
            .await
            .expect("the user's edit back to A's words");
        let report = seed(&edited, &c).await.expect("seed C");
        assert_eq!(words(&edited, "fx-name").await, a_words("fx-name"));
        assert_eq!(report.edited_kept, ids(CS, &["fx-name"]));
        assert_eq!(report.updated, Vec::<String>::new());

        let untouched = memory().await;
        seed(&untouched, &Release::a()).await.expect("seed A");
        seed(&untouched, &Release::b()).await.expect("seed B");
        let report = seed(&untouched, &c).await.expect("seed C");
        assert_eq!(words(&untouched, "fx-name").await, c_name);
        assert_eq!(report.updated, ids(CS, &["fx-name"]));
    }

    /// A shipped profile and a shipped component the user deleted stay deleted when the same
    /// release seeds again, and the other rows stay as they are. Fails when a seed brings a
    /// deleted row back.
    #[tokio::test]
    async fn a_deleted_row_stays_deleted() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        assert!(
            db.start_profile_delete(&name("fx-line"))
                .await
                .expect("delete")
        );
        assert!(
            db.start_component_delete(&name("fx-model"))
                .await
                .expect("delete")
        );
        let before = snapshot(&db).await;
        let report = seed(&db, &Release::a()).await.expect("seed A again");
        assert_eq!(report, ShippedSeedReport::default());
        assert_eq!(snapshot(&db).await, before);
        assert_eq!(profile(&db, "fx-line").await, None);
    }

    /// A component the user made before any seed, even byte for byte the shipped body, is
    /// the user's: the seed records nothing for it and a later release does not move it. The
    /// control: the same name written by the seed does move. Fails when a seed takes a row it
    /// never wrote as its own.
    #[tokio::test]
    async fn a_users_row_equal_to_the_shipped_body_is_never_taken_over() {
        let db = memory().await;
        let theirs = db
            .start_component_create(&name("fx-name"), &a_words("fx-name"))
            .await
            .expect("the user's own component");
        let report = seed(&db, &Release::a()).await.expect("seed A");
        assert_eq!(
            report.inserted,
            ids(CS, &["fx-program", "fx-model", "fx-type", "fx-prompt"])
        );
        assert!(report.edited_kept.is_empty(), "{report:?}");
        assert_eq!(record(&db, CS, "fx-name").await, None);

        let report = seed(&db, &Release::b()).await.expect("seed B");
        assert!(report.edited_kept.is_empty(), "{report:?}");
        assert_eq!(
            db.start_component_get(&name("fx-name")).await.expect("get"),
            theirs
        );
        assert_eq!(record(&db, CS, "fx-name").await, None);

        let control = memory().await;
        seed(&control, &Release::a()).await.expect("seed A");
        seed(&control, &Release::b()).await.expect("seed B");
        assert_eq!(words(&control, "fx-name").await, b_name());
    }

    /// A shipped profile waits, unwritten and unrecorded, while a component it names is the
    /// user's own or deleted, and lands at the first seed after that is mended. Fails when a
    /// profile is written over a component Hylla does not hold, or never lands.
    #[tokio::test]
    async fn a_shipped_profile_waits_for_its_components() {
        let db = memory().await;
        db.start_component_create(&name("fx-name"), &a_words("fx-name"))
            .await
            .expect("the user's own component");
        seed(&db, &Release::a()).await.expect("seed A");
        assert_eq!(profile(&db, "fx-line").await, None);
        assert_eq!(record(&db, PS, "fx-line").await, None);
        assert!(
            db.start_component_delete(&name("fx-name"))
                .await
                .expect("remove the user's own")
        );
        let report = seed(&db, &Release::a()).await.expect("seed A again");
        assert_eq!(
            report.inserted,
            [ids(CS, &["fx-name"]), ids(PS, &["fx-line"])].concat()
        );
        assert!(profile(&db, "fx-line").await.is_some());

        let db = memory().await;
        seed(&db, &Release::a().no_profiles())
            .await
            .expect("seed the components");
        assert!(
            db.start_component_delete(&name("fx-model"))
                .await
                .expect("delete")
        );
        let report = seed(&db, &Release::a()).await.expect("seed A");
        assert_eq!(report, ShippedSeedReport::default());
        assert_eq!(profile(&db, "fx-line").await, None);
        assert_eq!(record(&db, PS, "fx-line").await, None);
        db.start_component_reset(&Release::a().components_text(), "fx-model")
            .await
            .expect("reset the component");
        let report = seed(&db, &Release::a()).await.expect("seed A again");
        assert_eq!(report.inserted, ids(PS, &["fx-line"]));
    }

    /// A release whose valid change comes first and whose second change breaks two profiles
    /// writes nothing: after a reopen both components hold A's rows and A's record hashes.
    /// A release that mends its own profile is still refused while the user's profile breaks;
    /// once that profile is gone, the first change lands. Fails when a refused seed keeps part
    /// of its writes or records, or a seed skips the user's own profiles in its check.
    #[tokio::test]
    async fn a_seed_that_breaks_a_profile_writes_nothing_at_all() {
        let (_dir, path, db) = store().await;
        seed(&db, &Release::a()).await.expect("seed A");
        db.start_profile_create(
            &name("mine"),
            "",
            &places(&[("fx-program", false), ("fx-prompt", false)]),
        )
        .await
        .expect("the user's own profile");
        let unguarded = [vec![slot("prompt")], vec![text("--last")]];
        let c = Release::a()
            .words("fx-name", &b_name())
            .words("fx-prompt", &unguarded);
        let before = snapshot(&db).await;

        let refused = seed(&db, &c).await.expect_err("C breaks two profiles");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile {
                    component,
                    profile,
                    fault: ProfileFault::PromptPosition { .. },
                } if *component == name("fx-prompt") && *profile == name("fx-line")
            ),
            "{refused:?}"
        );
        let db = reopen(db, &path).await;
        assert_eq!(snapshot(&db).await, before);
        for key in ["fx-name", "fx-prompt"] {
            assert_eq!(words(&db, key).await, a_words(key), "{key}");
            assert_eq!(record(&db, CS, key).await, Some(Some(a_hash(key))), "{key}");
        }

        let mended = c.words("fx-guard", &[vec![text("--")]]).places(
            "fx-line",
            &[
                ("fx-program", false),
                ("fx-type", false),
                ("fx-name", false),
                ("fx-model", true),
                ("fx-guard", false),
                ("fx-prompt", true),
            ],
        );
        let refused = seed(&db, &mended)
            .await
            .expect_err("the user's own profile still breaks");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile { component, profile, .. }
                    if *component == name("fx-prompt") && *profile == name("mine")
            ),
            "{refused:?}"
        );
        assert_eq!(snapshot(&db).await, before);

        assert!(
            db.start_profile_delete(&name("mine"))
                .await
                .expect("the user's fix")
        );
        let report = seed(&db, &mended).await.expect("the mended release seeds");
        assert_eq!(report.inserted, ids(CS, &["fx-guard"]));
        assert_eq!(
            report.updated,
            [ids(CS, &["fx-name", "fx-prompt"]), ids(PS, &["fx-line"])].concat()
        );
        assert_eq!(words(&db, "fx-name").await, b_name());
    }

    /// A component a release stops shipping goes with its record when it is unedited and no
    /// profile names it; it stays, recorded, while a user's profile names it; an edited one
    /// stays and loses its record; a deleted one loses its record. A profile a release stops
    /// shipping goes the same way. Fails when a seed deletes a row the user needs or edited,
    /// or keeps a dead record.
    #[tokio::test]
    async fn a_row_no_release_ships_goes_only_when_unedited_and_unneeded() {
        let d = Release::a().without("fx-model").places(
            "fx-line",
            &[
                ("fx-program", false),
                ("fx-type", false),
                ("fx-name", false),
                ("fx-prompt", true),
            ],
        );

        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        seed(&db, &d).await.expect("seed D");
        assert!(matches!(
            db.start_component_get(&name("fx-model")).await,
            Err(StartRowsError::ComponentNotFound { .. })
        ));
        assert_eq!(record(&db, CS, "fx-model").await, None);
        seed(&db, &d.clone().no_profiles())
            .await
            .expect("seed D with no profile");
        assert_eq!(profile(&db, "fx-line").await, None);
        assert_eq!(record(&db, PS, "fx-line").await, None);

        let named = memory().await;
        seed(&named, &Release::a()).await.expect("seed A");
        named
            .start_profile_create(
                &name("mine"),
                "",
                &places(&[("fx-program", false), ("fx-model", true)]),
            )
            .await
            .expect("a user's profile names it");
        seed(&named, &d).await.expect("seed D");
        assert_eq!(words(&named, "fx-model").await, a_words("fx-model"));
        assert_eq!(
            record(&named, CS, "fx-model").await,
            Some(Some(a_hash("fx-model")))
        );

        let edited = memory().await;
        seed(&edited, &Release::a()).await.expect("seed A");
        let mine = vec![vec![text("--fast")]];
        edited
            .start_component_update(&name("fx-model"), &mine)
            .await
            .expect("edit");
        seed(&edited, &d).await.expect("seed D");
        assert_eq!(words(&edited, "fx-model").await, mine);
        assert_eq!(record(&edited, CS, "fx-model").await, None);

        let deleted = memory().await;
        seed(&deleted, &Release::a()).await.expect("seed A");
        assert!(
            deleted
                .start_profile_delete(&name("fx-line"))
                .await
                .expect("delete")
        );
        assert!(
            deleted
                .start_component_delete(&name("fx-model"))
                .await
                .expect("delete")
        );
        seed(&deleted, &d.clone().no_profiles())
            .await
            .expect("seed D with no profile");
        assert_eq!(record(&deleted, PS, "fx-line").await, None);
        assert_eq!(record(&deleted, CS, "fx-model").await, None);

        let retained = memory().await;
        seed(&retained, &Release::a()).await.expect("seed A");
        retained
            .start_profile_update(&name("fx-line"), "FX_MODE=mine", &places(&A_PLACES))
            .await
            .expect("edit the profile");
        seed(&retained, &d.no_profiles())
            .await
            .expect("seed D with no profile");
        let row = profile(&retained, "fx-line").await.expect("kept");
        assert_eq!(row.before, "FX_MODE=mine");
        assert_eq!(record(&retained, PS, "fx-line").await, None);
        assert_eq!(
            record(&retained, CS, "fx-model").await,
            Some(Some(a_hash("fx-model"))),
            "the kept profile still names it"
        );
    }

    /// The review lists a recorded row the user edited, with both sides, and a reset clears
    /// it; a deleted row is not listed and a reset brings it back; a name the release does
    /// not ship is not shipped; a profile reset waits for a deleted component's reset; a reset
    /// that would break a user's profile, or that would write over a user's own row, changes
    /// nothing, and the review does not list a user's own row. The public review and reset
    /// reach only the real seed, which ships no `fx-` row. Fails when a reset writes over what
    /// the user owns or needs, or the review hides an edit or lists a row that is not Hylla's.
    #[tokio::test]
    async fn the_review_and_reset_follow_ownership() {
        let a = Release::a();
        let (a_components, a_profiles) = (a.components_text(), a.profiles_text());
        let db = memory().await;
        seed(&db, &a).await.expect("seed A");
        let mine = [vec![text("--agent="), slot("name")]];
        db.start_component_update(&name("fx-name"), &mine)
            .await
            .expect("edit");

        let review = db
            .start_component_differences(&a_components)
            .await
            .expect("review");
        let [diff] = review.as_slice() else {
            panic!("one difference: {review:?}");
        };
        assert_eq!(diff.id, "start_components/fx-name");
        assert_eq!(diff.yours, component_body(&mine));
        assert_eq!(diff.shipped, component_body(&a_words("fx-name")));
        let public = db.shipped_differences().await.expect("public review");
        assert!(
            public.iter().all(|d| d.set != CS && d.set != PS),
            "{public:?}"
        );
        let err = db
            .reset_to_shipped("start_components/fx-name")
            .await
            .expect_err("the real seed ships no fx- rows");
        assert!(matches!(&err, SettingsError::NotShipped { .. }), "{err:?}");

        db.start_component_reset(&a_components, "fx-name")
            .await
            .expect("reset");
        assert_eq!(words(&db, "fx-name").await, a_words("fx-name"));
        assert_eq!(
            record(&db, CS, "fx-name").await,
            Some(Some(a_hash("fx-name")))
        );
        let review = db
            .start_component_differences(&a_components)
            .await
            .expect("review");
        assert_eq!(review, []);

        assert!(
            db.start_profile_delete(&name("fx-line"))
                .await
                .expect("delete")
        );
        let review = db
            .start_profile_differences(&a_profiles)
            .await
            .expect("review");
        assert_eq!(
            review
                .iter()
                .map(|d| (d.id.as_str(), &d.yours))
                .collect::<Vec<_>>(),
            [("start_profiles/fx-line", &json!({ "deleted": true }))],
            "the review lists the deleted row, so its reset can be offered"
        );
        db.start_profile_reset(&a_profiles, "fx-line")
            .await
            .expect("reset brings it back");
        let review = db
            .start_profile_differences(&a_profiles)
            .await
            .expect("review");
        assert_eq!(review, []);
        assert_eq!(
            profile(&db, "fx-line").await.expect("back").before,
            A_BEFORE
        );

        let err = db
            .start_component_reset(&a_components, "nope")
            .await
            .expect_err("never shipped");
        assert!(
            matches!(&err, SettingsError::NotShipped { id } if id == "start_components/nope"),
            "{err:?}"
        );

        assert!(
            db.start_profile_delete(&name("fx-line"))
                .await
                .expect("delete")
        );
        assert!(
            db.start_component_delete(&name("fx-model"))
                .await
                .expect("delete")
        );
        let refused = db
            .start_profile_reset(&a_profiles, "fx-line")
            .await
            .expect_err("a component it names is deleted");
        assert!(
            matches!(
                start_refusal(refused),
                StartRowsError::ResetNeedsComponent { profile, component }
                    if profile == name("fx-line") && component == name("fx-model")
            ),
            "the refusal names the deleted component"
        );
        assert_eq!(profile(&db, "fx-line").await, None);
        let review = db
            .start_component_differences(&a_components)
            .await
            .expect("review");
        assert_eq!(
            review
                .iter()
                .map(|d| (d.id.as_str(), &d.yours))
                .collect::<Vec<_>>(),
            [("start_components/fx-model", &json!({ "deleted": true }))],
            "the review lists the deleted component"
        );
        db.start_component_reset(&a_components, "fx-model")
            .await
            .expect("reset the component");
        db.start_profile_reset(&a_profiles, "fx-line")
            .await
            .expect("the profile reset passes now");

        let program = [vec![text("codex")]];
        db.start_component_update(&name("fx-model"), &program)
            .await
            .expect("edit");
        db.start_profile_create(&name("mine"), "", &places(&[("fx-model", false)]))
            .await
            .expect("a user's profile relies on the edit");
        let before = snapshot(&db).await;
        let refused = db
            .start_component_reset(&a_components, "fx-model")
            .await
            .expect_err("the shipped words break the user's profile");
        assert!(
            matches!(
                start_refusal(refused),
                StartRowsError::BreaksProfile { component, profile, .. }
                    if component == name("fx-model") && profile == name("mine")
            ),
            "the refusal names the broken profile"
        );
        assert_eq!(snapshot(&db).await, before);

        let fresh = memory().await;
        fresh
            .start_component_create(&name("fx-name"), &a_words("fx-name"))
            .await
            .expect("the user's own component");
        fresh
            .start_component_create(&name("fx-program"), &[vec![text("codex")]])
            .await
            .expect("the user's own component");
        fresh
            .start_profile_create(&name("fx-line"), "", &places(&[("fx-program", false)]))
            .await
            .expect("the user's own profile");
        let review = fresh
            .start_component_differences(&a_components)
            .await
            .expect("review");
        assert_eq!(review, [], "a user's own component is not reviewed");
        let review = fresh
            .start_profile_differences(&a_profiles)
            .await
            .expect("review");
        assert_eq!(review, [], "a user's own profile is not reviewed");
        let before = snapshot(&fresh).await;
        let refused = fresh
            .start_component_reset(&a_components, "fx-name")
            .await
            .expect_err("the user's own component");
        assert!(
            matches!(
                start_refusal(refused),
                StartRowsError::ComponentIsYours { name: n } if n == name("fx-name")
            ),
            "a reset over the user's own component is refused"
        );
        let refused = fresh
            .start_profile_reset(&a_profiles, "fx-line")
            .await
            .expect_err("the user's own profile");
        assert!(
            matches!(
                start_refusal(refused),
                StartRowsError::ProfileIsYours { name: n } if n == name("fx-line")
            ),
            "a reset over the user's own profile is refused"
        );
        assert_eq!(snapshot(&fresh).await, before);
    }

    /// A seed text with an unknown field, in a row or in a component's declaration, a repeated
    /// name, an unknown slot, a key-like word, a key-like name, or a profile naming a component
    /// the release does not ship is refused, and no valid row beside it is written. Fails when a malformed seed writes a row or
    /// record, or a refusal shows the key.
    #[tokio::test]
    async fn a_malformed_seed_text_is_refused_and_writes_nothing() {
        let key = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        let a = Release::a();
        let mut unknown_field = a.clone();
        unknown_field.components[0]["extra"] = json!(1);
        let mut unknown_component_field = a.clone();
        unknown_component_field.components[0]["declaration"]["after_words"] = json!([]);
        let mut unknown_profile_field = a.clone();
        unknown_profile_field.profiles[0]["declaration"]["after_text"] = json!("");
        let mut twice = a.clone();
        twice.components.push(component_json("fx-name", &b_name()));
        let mut twice_profile = a.clone();
        twice_profile
            .profiles
            .push(profile_json("fx-line", B_BEFORE, &A_PLACES));
        let unknown_slot = a
            .clone()
            .words("fx-name", &[vec![text("--name="), slot("nope")]]);
        let key_word = a
            .clone()
            .words("fx-name", &[vec![text(&format!("--key={key}"))]]);
        let key_name = a.clone().words(&key, &[vec![text("tool")]]);
        let unshipped = a
            .clone()
            .places("fx-line", &[("fx-program", false), ("fx-other", false)]);
        let key_before = a.before("fx-line", &format!("FX_TOKEN={key}"));

        type Expected = fn(&StartRowsError) -> bool;
        let cases: [(&str, Release, Expected); 10] = [
            ("unknown field", unknown_field, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::Json(_)))
            }),
            ("unknown component field", unknown_component_field, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::Json(_)))
            }),
            ("unknown profile field", unknown_profile_field, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::Json(_)))
            }),
            ("repeated component", twice, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::CorruptRow(_)))
            }),
            ("repeated profile", twice_profile, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::CorruptRow(_)))
            }),
            ("unknown slot", unknown_slot, |e| {
                matches!(
                    e,
                    StartRowsError::UnknownSlot { component, slot }
                        if *component == name("fx-name") && slot == "nope"
                )
            }),
            ("key-like word", key_word, |e| {
                matches!(
                    e,
                    StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                        if *component == name("fx-name")
                )
            }),
            ("key-like name", key_name, |e| {
                matches!(
                    e,
                    StartRowsError::KeyLikeName {
                        rule: KeyRule::KnownPrefix
                    }
                )
            }),
            ("unshipped component", unshipped, |e| {
                matches!(e, StartRowsError::Storage(SettingsError::CorruptRow(_)))
            }),
            ("key-like before text", key_before, |e| {
                matches!(
                    e,
                    StartRowsError::Profile {
                        fault: ProfileFault::BeforeKeyLike { .. },
                        ..
                    }
                )
            }),
        ];
        let db = memory().await;
        for (label, release, expected) in cases {
            let refused = seed(&db, &release).await.expect_err(label);
            assert!(expected(&refused), "{label}: {refused:?}");
            for shown in [refused.to_string(), format!("{refused:?}")] {
                assert!(!shown.contains(&key), "{label}: {shown}");
            }
            assert_eq!(snapshot(&db).await, Snapshot::default(), "{label} wrote");
        }
    }

    /// A release the user's own profile refuses answers `Ok`, held back, with nothing written.
    /// Fails when that refusal stops a host's start, or when part of the release lands.
    #[tokio::test]
    async fn a_seed_the_users_own_profile_refuses_is_held_back_not_failed() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        db.start_profile_create(
            &name("mine"),
            "",
            &places(&[("fx-program", false), ("fx-prompt", false)]),
        )
        .await
        .expect("the user's own profile");
        let next = Release::a()
            .words("fx-prompt", &[vec![slot("prompt")], vec![text("--last")]])
            .words("fx-guard", &[vec![text("--")]])
            .places(
                "fx-line",
                &[
                    ("fx-program", false),
                    ("fx-type", false),
                    ("fx-name", false),
                    ("fx-model", true),
                    ("fx-guard", false),
                    ("fx-prompt", true),
                ],
            );
        let before = snapshot(&db).await;

        let shipped = parse_shipped(&next.components_text(), &next.profiles_text())
            .expect("the release parses");
        let seeded = db
            .seed_release(shipped)
            .await
            .expect("held back, not failed");
        assert!(matches!(
            seeded.held_back,
            Some(StartRowsHeldBack::BreaksProfile { .. })
        ));
        assert!(seeded.report.inserted.is_empty() && seeded.report.updated.is_empty());
        assert!(seeded.report.edited_kept.is_empty());
        assert_eq!(snapshot(&db).await, before);
    }

    #[test]
    fn a_release_whose_profile_cannot_start_with_its_own_components_is_refused() {
        let components = r#"[
            {"name": "fx-program", "declaration": {"words": [[{"text": "claude"}]]}},
            {"name": "fx-bare-prompt", "declaration": {"words": [
                [{"slot": "prompt"}], [{"text": "--last"}]
            ]}}
        ]"#;
        let profiles = r#"[{"name": "fx-line", "declaration": {"before_text": "", "components": [
            {"component": "fx-program", "optional": false},
            {"component": "fx-bare-prompt", "optional": true}
        ]}}]"#;
        let shipped = parse_shipped(components, profiles).expect("each row parses alone");
        let refusal = shipped_profiles_start(&shipped).expect_err("an unguarded prompt");
        assert!(
            matches!(
                &refusal,
                StartRowsError::Storage(SettingsError::CorruptRow(text)) if text.contains("fx-line")
            ),
            "{refusal:?}"
        );
    }

    /// No start line this release ships, or the release before shipped, has a wrapper: each
    /// shipped profile's first place is required and starts with its program word.
    ///
    /// Red: in `seed/start_components.json`, put a `[{"text": "ful"}]` word before the
    /// `claude` word of `claude-program`.
    #[test]
    fn no_shipped_start_line_has_a_wrapper() {
        for (components, profiles) in [
            (SEED_START_COMPONENTS, SEED_START_PROFILES),
            (BEFORE_COMPONENTS, BEFORE_PROFILES),
        ] {
            let shipped = parse_shipped(components, profiles).expect("it parses");
            for p in &shipped.profiles {
                let first = p.entries.first().expect("a first place");
                assert!(!first.optional, "{}", p.name.as_str());
                let program = shipped
                    .components
                    .iter()
                    .find(|c| c.name == first.component)
                    .expect("a shipped component");
                let word: Option<String> = program.words.first().map(|word| {
                    word.iter()
                        .map(|part| match part {
                            StartPart::Text(text) => text.as_str(),
                            StartPart::Slot(_) => "{slot}",
                        })
                        .collect()
                });
                assert!(
                    word.as_deref()
                        .is_some_and(|first| crate::launcher_arguments::PROGRAMS.contains(&first)),
                    "{}: {word:?}",
                    p.name.as_str()
                );
            }
        }
    }

    /// A program component may hold a wrapper word before its program word: the update is
    /// checked against the profiles that name it and stored, and the agent type's start line
    /// then holds the wrapper first, counts it, and puts the place for extra words one word
    /// later.
    ///
    /// Red: in `Template::leading_wrappers`, change `.take_while(|word| wrapper_word(word))` to
    /// `.take_while(|_| false)`.
    #[tokio::test]
    async fn a_wrapped_program_component_is_stored_and_its_profiles_still_start() {
        let db = memory().await;
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        let builder = AgentTypeKey::Name("builder");
        let unwrapped = db
            .agent_type_start_line(builder, &fable9_values())
            .await
            .expect("the builder fills");
        assert_eq!(unwrapped.wrappers, 0);
        assert!(unwrapped.extra_at.is_some(), "a place for extra words");
        let wrapped_words = vec![vec![text("ful")], vec![text("claude")]];
        db.start_component_update(&name("claude-program"), &wrapped_words)
            .await
            .expect("the wrapped component is stored");
        let wrapped = db
            .agent_type_start_line(builder, &fable9_values())
            .await
            .expect("the wrapped builder fills");
        assert_eq!(wrapped.wrappers, 1);
        assert_eq!(
            traced(&wrapped.words)[..3],
            [
                ("before", CLAUDE_BEFORE),
                ("claude-program", "ful"),
                ("claude-program", "claude"),
            ]
        );
        assert_eq!(wrapped.extra_at, unwrapped.extra_at.map(|at| at + 1));
    }

    /// A shipped profile update lands over a program component the user wrapped: the kept
    /// component is checked with the new profile and passes, and the line starts with the
    /// wrapper.
    ///
    /// Red: in `Template::leading_wrappers`, change `.take_while(|word| wrapper_word(word))` to
    /// `.take_while(|_| false)`.
    #[tokio::test]
    async fn a_shipped_profile_update_lands_over_a_wrapped_component() {
        let db = memory().await;
        seed(&db, &Release::a()).await.expect("seed A");
        let wrapped = vec![vec![text("ful")], vec![text("claude")]];
        db.start_component_update(&name("fx-program"), &wrapped)
            .await
            .expect("the user's wrapper");
        let report = seed(&db, &Release::b()).await.expect("seed B");
        assert_eq!(report.edited_kept, ids(CS, &["fx-program"]));
        assert_eq!(
            report.updated,
            [ids(CS, &["fx-name"]), ids(PS, &["fx-line"])].concat()
        );
        assert_eq!(words(&db, "fx-program").await, wrapped);
        let values = Values {
            name: Some("b1"),
            agent_type: Some("builder"),
            ..Values::default()
        };
        let line = start_line(&db, "fx-line", &values).await;
        assert_eq!(line[..3], [B_BEFORE, "ful", "claude"]);
    }
}

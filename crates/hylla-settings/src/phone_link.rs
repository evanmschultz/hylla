//! The phone link's declaration, as one `settings` row ([`PHONE_LINK_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/phone_link.json`), never a compiled
//! table. Every surface that writes it — the desktop app and MCP — goes through
//! [`SettingsDb::phone_link_set`], so the refusals below hold on every path.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::db::Query;
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::seed::{SeedRow, canonical_hash, record_shipped, seed_record, seed_set};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// The `settings` key holding [`PhoneLink`].
pub const PHONE_LINK_KEY: &str = "phone_link";

const SEED_PHONE_LINK: &str = include_str!("../seed/phone_link.json");
const SEED_FULL_APP: &str = include_str!("../seed/phone_link_full_app.json");
/// Every whole-app list an earlier release shipped, so a row still holding one
/// is known to be the unedited choice although nothing recorded it.
const SEED_FULL_APP_PREVIOUS: &str = include_str!("../seed/phone_link_full_app_previous.json");
const SEED_SUGGESTED_PORT: &str = include_str!("../seed/phone_link_suggested_port.json");
const SEED_TAILSCALE: &str = include_str!("../seed/phone_link_tailscale.json");

/// How the Pairing panel finds this machine's addresses: Tailscale's own
/// list, then the source address of each route probe. A CLI that does not
/// answer within `wait_ms` costs only the Tailscale label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TailscaleLookup {
    pub wait_ms: std::num::NonZeroU64,
    pub poll_ms: std::num::NonZeroU64,
    /// Tried in order; the first that answers wins. Empty: no lookup.
    pub clis: Vec<String>,
    /// Destinations whose route picks a source address. Only the routing
    /// table is consulted; nothing is sent. Empty: Tailscale's list only.
    /// Shipped: Tailscale's resolver, reachable only over the tailnet route,
    /// then a TEST-NET-1 address, which can only select the default route.
    pub route_probes: Vec<std::net::SocketAddrV4>,
    /// Names an address Tailscale when the routing table alone shows it, so a
    /// CLI that hangs or is missing still leaves the tailnet usable. `None`:
    /// only Tailscale's own list names one.
    pub route_claim: Option<RouteClaim>,
}

/// The rule that reads Tailscale from routes: the tailnet probe leaves from a
/// shared-space (100.64.0.0/10) address that the default-route probe does not.
/// An ISP's carrier NAT puts the default route itself in shared space, so both
/// probes leave from the same address there and nothing is claimed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteClaim {
    /// Reachable only over the tailnet route. Must be one of `route_probes`.
    pub tailnet_probe: std::net::SocketAddrV4,
    /// Selects only the default route. Must be one of `route_probes`.
    pub default_probe: std::net::SocketAddrV4,
}

/// What a paired phone may always do, whatever `commands` holds: list the
/// desktop's terminals, watch them, type into them, paint them in the
/// desktop's theme, and name the computer as it names itself. None of these
/// starts a process — a terminal is written only by attaching it, and an
/// attached terminal's size stays the desktop's until the phone takes it — so
/// an empty `commands` is a phone that starts no terminal. The theme is read
/// only; changing it stays a declared command. The name is read from the first
/// screen after pairing, so the phone never calls its computer a second way.
pub const VIEW_AND_TYPE: [&str; 10] = [
    "remote_sessions",
    "theme_authority_snapshot",
    "remote_pty_attach",
    "terminal_owner",
    "terminal_take",
    "pty_write",
    "pty_resize",
    "plugin:event|listen",
    "plugin:event|unlisten",
    "desktop_name",
];

/// Whether the phone link runs, where it listens, what the phone may start,
/// and the bounds the link observes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneLink {
    pub enabled: bool,
    /// `ip:port`; an IPv6 address is bracketed.
    pub listen: Option<String>,
    /// Commands the phone may run beyond viewing and typing into the
    /// desktop's own terminals. Empty: the phone starts nothing.
    pub commands: Vec<String>,
    pub tuning: PhoneLinkTuning,
}

/// Every bound the link observes. All required: a missing one is a corrupt
/// row, never a compiled default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneLinkTuning {
    pub origins: Vec<String>,
    pub pairing_ttl_secs: u64,
    pub device_ttl_secs: u64,
    pub expiry_recheck_secs: u64,
    /// How often a running desktop re-reads this row, so an edit made outside
    /// the app (MCP) takes effect within this many milliseconds.
    pub settings_recheck_ms: u64,
    pub replay_ring_bytes: u64,
    pub broadcast_chunks: u64,
    pub osc_selectors: Vec<u64>,
    pub osc_max_bytes: u64,
    pub reply_hold_max: u64,
    pub typing_hold_ms: u64,
    pub typing_wait_limit_ms: u64,
    pub typing_queue_max: u64,
    /// How long, at least, a full-screen program is kept a row taller to make
    /// it redraw for a phone, in milliseconds.
    pub repaint_hold_ms: u64,
    /// How long at most, from the resize, a repaint waits for output to be
    /// counted before it sets the size back, in milliseconds, so a quiet
    /// program a busy machine runs late can still find the taller size.
    /// It bounds the wait, not the time at the taller size, and counted
    /// output does not show the program read the size. At least
    /// `repaint_hold_ms`.
    pub repaint_wait_limit_ms: u64,
    pub outbound_frames: u64,
    pub concurrent_calls: u64,
    /// The largest app frame either end sends or accepts, in bytes. ADMIT
    /// carries it to the phone, so both ends bound one frame by one number.
    pub max_frame_bytes: u64,
    /// The most bytes one answer frame carries; a larger answer is held on
    /// the desktop and the phone reads it in parts of this size, so terminal
    /// output passes between them.
    pub reply_part_bytes: u64,
    /// The most answer bytes one phone connection may have held at once; an
    /// answer past it is refused by name, never cut short.
    pub held_reply_bytes: u64,
    /// How long a held answer nobody reads is kept, in milliseconds.
    pub held_reply_idle_ms: u64,
    /// How long the device waits for the first board answer, in milliseconds.
    pub board_start_wait_ms: u64,
    pub pending_handshakes: u64,
    pub handshakes_per_source: u64,
    pub handshake_window_secs: u64,
    pub failed_auths_before_revoke: u64,
    pub record_buckets: Vec<u64>,
    pub keystroke_tick_ms: u64,
    pub keystroke_chaff_min_ms: u64,
    pub keystroke_chaff_max_ms: u64,
    pub keystroke_record_bytes: u64,
}

/// Why a phone-link declaration was refused. Each names the field and says
/// what to do in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidPhoneLink {
    ListenRequired,
    ListenUnparsable {
        value: String,
        reason: String,
    },
    /// Every network at once (`0.0.0.0`, `::`, `::ffff:0.0.0.0`).
    ListenUnspecified {
        value: String,
    },
    ListenPortZero {
        value: String,
    },
    Command {
        entry: String,
        reason: &'static str,
    },
    Origin {
        entry: String,
        reason: &'static str,
    },
    /// A desktop told to never re-read the row would never see an edit made
    /// outside it, including turning the link off.
    SettingsRecheckZero,
    /// One part of a large answer travels as one frame beside its 5-byte
    /// head, so a part larger than that never reaches the phone.
    PartOverFrame {
        reply_part_bytes: u64,
        max_frame_bytes: u64,
    },
    /// The wait for a program to answer a repaint runs from the same moment
    /// as the hold, so a shorter one would cut the hold itself short.
    RepaintWaitUnderHold {
        repaint_wait_limit_ms: u64,
        repaint_hold_ms: u64,
    },
}

/// The tag and call id an answer frame carries before its body.
pub const ANSWER_HEAD_BYTES: u64 = 5;

impl fmt::Display for InvalidPhoneLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ListenRequired => write!(f, "listen: set an address before turning the link on"),
            Self::ListenUnparsable { value, reason } => {
                // The seed is test-locked to parse; a broken one still leaves
                // the refusal readable, and the panel's own read of it fails loud.
                let port =
                    shipped_suggested_port().map_or_else(|_| "port".to_owned(), |p| p.to_string());
                write!(
                    f,
                    "listen: {value:?} is not an address and port ({reason}); write it as 100.64.0.1:{port} or [fd7a::1]:{port}"
                )
            }
            Self::ListenUnspecified { value } => write!(
                f,
                "listen: {value:?} means every network at once; use this machine's own address instead"
            ),
            Self::ListenPortZero { value } => write!(
                f,
                "listen: {value:?} has port 0, which picks a random port the phone cannot know; choose a port"
            ),
            Self::Command { entry, reason } => write!(f, "commands: {entry:?} {reason}"),
            Self::Origin { entry, reason } => write!(f, "tuning.origins: {entry:?} {reason}"),
            Self::SettingsRecheckZero => write!(
                f,
                "tuning.settings_recheck_ms: 0 means an edit made outside the app is never seen; use a number of milliseconds such as 1000"
            ),
            Self::PartOverFrame {
                reply_part_bytes,
                max_frame_bytes,
            } => write!(
                f,
                "tuning.reply_part_bytes: {reply_part_bytes} does not fit one frame of tuning.max_frame_bytes {max_frame_bytes} beside its {ANSWER_HEAD_BYTES}-byte head; use at most {}",
                max_frame_bytes.saturating_sub(ANSWER_HEAD_BYTES)
            ),
            Self::RepaintWaitUnderHold {
                repaint_wait_limit_ms,
                repaint_hold_ms,
            } => write!(
                f,
                "tuning.repaint_wait_limit_ms: {repaint_wait_limit_ms} is shorter than tuning.repaint_hold_ms {repaint_hold_ms}; use at least {repaint_hold_ms}"
            ),
        }
    }
}

impl std::error::Error for InvalidPhoneLink {}

/// A refused or failed phone-link write.
#[derive(Debug, thiserror::Error)]
pub enum PhoneLinkError {
    /// Nothing was written.
    #[error("{}", join(.0))]
    Invalid(Vec<InvalidPhoneLink>),
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

fn join(all: &[InvalidPhoneLink]) -> String {
    all.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `true` for an address that listens on every network. Mapped IPv4 is
/// canonicalized first, so `::ffff:0.0.0.0` cannot slip past as IPv6.
#[must_use]
pub fn is_unspecified_host(ip: std::net::IpAddr) -> bool {
    ip.to_canonical().is_unspecified()
}

impl PhoneLink {
    /// Every refusal at once, so one save reports everything to fix.
    ///
    /// # Errors
    /// The refusals, in field order.
    pub fn validate(&self) -> Result<(), Vec<InvalidPhoneLink>> {
        let mut refused = Vec::new();
        match &self.listen {
            None if self.enabled => refused.push(InvalidPhoneLink::ListenRequired),
            None => {}
            Some(value) => {
                if let Err(e) = listen_addr(value) {
                    refused.push(e);
                }
            }
        }
        for entry in &self.commands {
            if let Some(reason) = command_fault(entry) {
                refused.push(InvalidPhoneLink::Command {
                    entry: entry.clone(),
                    reason,
                });
            }
        }
        let mut seen = HashSet::new();
        for entry in &self.commands {
            if !seen.insert(entry.as_str()) {
                refused.push(InvalidPhoneLink::Command {
                    entry: entry.clone(),
                    reason: "is listed twice",
                });
            }
        }
        for entry in &self.tuning.origins {
            let reason = if entry.trim().is_empty() {
                Some("is empty")
            } else if entry.contains(',') || entry.chars().any(char::is_whitespace) {
                Some("must be one origin with no commas or spaces")
            } else {
                None
            };
            if let Some(reason) = reason {
                refused.push(InvalidPhoneLink::Origin {
                    entry: entry.clone(),
                    reason,
                });
            }
        }
        if self.tuning.settings_recheck_ms == 0 {
            refused.push(InvalidPhoneLink::SettingsRecheckZero);
        }
        let t = &self.tuning;
        if t.reply_part_bytes.saturating_add(ANSWER_HEAD_BYTES) > t.max_frame_bytes {
            refused.push(InvalidPhoneLink::PartOverFrame {
                reply_part_bytes: t.reply_part_bytes,
                max_frame_bytes: t.max_frame_bytes,
            });
        }
        if t.repaint_wait_limit_ms < t.repaint_hold_ms {
            refused.push(InvalidPhoneLink::RepaintWaitUnderHold {
                repaint_wait_limit_ms: t.repaint_wait_limit_ms,
                repaint_hold_ms: t.repaint_hold_ms,
            });
        }
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused)
        }
    }

    /// The listen address, parsed and checked.
    ///
    /// # Errors
    /// The same refusal [`PhoneLink::validate`] gives for it.
    pub fn listen_addr(&self) -> Result<Option<SocketAddr>, InvalidPhoneLink> {
        self.listen.as_deref().map(listen_addr).transpose()
    }
}

fn listen_addr(value: &str) -> Result<SocketAddr, InvalidPhoneLink> {
    let addr: SocketAddr = value
        .trim()
        .parse()
        .map_err(
            |e: std::net::AddrParseError| InvalidPhoneLink::ListenUnparsable {
                value: value.to_owned(),
                reason: e.to_string(),
            },
        )?;
    if is_unspecified_host(addr.ip()) {
        return Err(InvalidPhoneLink::ListenUnspecified {
            value: value.to_owned(),
        });
    }
    if addr.port() == 0 {
        return Err(InvalidPhoneLink::ListenPortZero {
            value: value.to_owned(),
        });
    }
    Ok(addr)
}

/// Commands travel to the link as one comma-joined declaration, so a comma
/// inside an entry would split it into two.
fn command_fault(entry: &str) -> Option<&'static str> {
    if entry.is_empty() {
        return Some("is empty");
    }
    if entry.contains(',') || entry.chars().any(char::is_whitespace) {
        return Some("must be one command name with no commas or spaces");
    }
    match entry.strip_suffix("|*") {
        Some(prefix) if prefix.is_empty() || prefix.contains('*') => {
            Some("needs a plain name before `|*`")
        }
        Some(_) => None,
        None if entry.contains('*') => Some("may use `*` only as a trailing `|*`"),
        None => None,
    }
}

/// The shipped declaration, parsed.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_phone_link() -> Result<PhoneLink, SettingsError> {
    Ok(serde_json::from_str(SEED_PHONE_LINK)?)
}

/// Every command the desktop app itself uses, offered as one choice for a
/// phone meant to be the whole app. Never applied unless chosen.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped list does not parse.
pub fn shipped_full_app_commands() -> Result<Vec<String>, SettingsError> {
    Ok(serde_json::from_str(SEED_FULL_APP)?)
}

/// The `shipped_seed_rows` set and key the whole-app choice is recorded under.
const FULL_APP_SEED_SET: &str = "phone_link_commands";
const FULL_APP_SEED_KEY: &str = "full_app";

/// What following the shipped whole-app list did to the stored row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullAppFollow {
    /// No row, an unreadable one, or a phone that may start nothing: the
    /// whole app was never chosen, so there is nothing to follow.
    NotChosen,
    /// The row already holds this release's whole-app list.
    Current,
    /// The row held an earlier release's whole-app list and now holds this
    /// one's; `added` names what it gained.
    Updated { added: Vec<String> },
    /// The user's own list, kept as it is; `missing` names the shipped
    /// commands it leaves out.
    EditedKept { missing: Vec<String> },
}

/// One hash per SET of commands: the panel compares the whole app as a set,
/// so order and a repeat must not read as an edit.
fn commands_hash(commands: &[String]) -> Result<String, SettingsError> {
    let set: BTreeSet<&str> = commands.iter().map(String::as_str).collect();
    canonical_hash(&serde_json::json!(set))
}

/// The shipped whole-app commands `commands` leaves out, in shipped order.
/// Empty for a phone that may start nothing: that is the shipped choice, not
/// a list with something missing.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped list does not parse.
pub fn full_app_missing(commands: &[String]) -> Result<Vec<String>, SettingsError> {
    if commands.is_empty() {
        return Ok(Vec::new());
    }
    let held: HashSet<&str> = commands.iter().map(String::as_str).collect();
    Ok(shipped_full_app_commands()?
        .into_iter()
        .filter(|c| !held.contains(c.as_str()))
        .collect())
}

/// The port an address choice is offered with when none is typed yet. Only a
/// suggestion: never applied unless an address is picked, and editable after.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped value is not a port number.
pub fn shipped_suggested_port() -> Result<u16, SettingsError> {
    Ok(serde_json::from_str(SEED_SUGGESTED_PORT)?)
}

/// The shipped Tailscale lookup.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse, including a
/// wait or poll of 0.
pub fn shipped_tailscale_lookup() -> Result<TailscaleLookup, SettingsError> {
    Ok(serde_json::from_str(SEED_TAILSCALE)?)
}

impl SettingsDb {
    /// Writes the shipped declaration unless it was seeded before, so a
    /// user's edit or removal survives every later open. Returns the count
    /// inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_phone_link(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_phone_link()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: PHONE_LINK_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(PHONE_LINK_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared phone link; `None` when the row is absent.
    ///
    /// # Errors
    /// A running desktop takes the link down on a read that fails, so a rival
    /// writer's lock is waited out under the handle's declared
    /// `storage.write.*` budget first, when it has one.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`PhoneLink`]; [`SettingsError::OpenLockContended`] when a lock outlasts
    /// the declared budget; driver failures otherwise.
    pub async fn phone_link(&self) -> Result<Option<PhoneLink>, SettingsError> {
        let read = || async {
            self.setting_get(PHONE_LINK_KEY)
                .await?
                .map(|entry| {
                    serde_json::from_value(entry.value).map_err(|e| {
                        SettingsError::CorruptRow(format!("settings `{PHONE_LINK_KEY}`: {e}"))
                    })
                })
                .transpose()
        };
        match self.lock_budget() {
            // The budget's loop re-runs its closure whole; a read replays safely.
            Some(budget) => crate::retry::open_with_lock_budget(budget, |_| read()).await,
            None => read().await,
        }
    }

    /// The phone link the next launch runs with, read without writing: the
    /// stored row; where none is stored and none was ever seeded, the shipped
    /// one the launch seeds; `None` when a seeded row was removed, since the
    /// launch never seeds it again.
    ///
    /// # Errors
    /// As [`SettingsDb::phone_link`]; a malformed shipped seed; driver failures.
    pub async fn phone_link_as_launched(&self) -> Result<Option<PhoneLink>, SettingsError> {
        if let Some(link) = self.phone_link().await? {
            return Ok(Some(link));
        }
        let seeded = self
            .conn()
            .query(
                "SELECT 1 FROM shipped_seed_rows WHERE seed_set = 'settings' AND seed_key = ?1",
                [PHONE_LINK_KEY],
            )
            .await
            .seal()?
            .next()
            .is_some();
        if seeded {
            Ok(None)
        } else {
            shipped_phone_link().map(Some)
        }
    }

    /// Declares the phone link, replacing any earlier declaration. Refused
    /// whole, with nothing written, when [`PhoneLink::validate`] refuses.
    ///
    /// # Errors
    /// [`PhoneLinkError::Invalid`] naming every refusal; serialization,
    /// timestamp, or driver failures otherwise.
    pub async fn phone_link_set(&self, link: &PhoneLink) -> Result<(), PhoneLinkError> {
        link.validate().map_err(PhoneLinkError::Invalid)?;
        let value = serde_json::to_value(link).map_err(SettingsError::from)?;
        self.setting_set(PHONE_LINK_KEY, &value).await?;
        // Recorded at the save, not only at the next launch: the next launch
        // may be a newer release, which must still read this row as unedited.
        let held = commands_hash(&link.commands)?;
        if held == commands_hash(&shipped_full_app_commands()?)? {
            let now = util::now_rfc3339()?;
            self.conn()
                .with_conn(move |conn| {
                    let tx = begin_migration_tx(conn)?;
                    record_shipped(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY, &held, &now)?;
                    commit_migration_tx(tx)
                })
                .await?;
        }
        Ok(())
    }

    /// Moves a row that holds an earlier release's whole-app list to this
    /// release's, in one transaction, so a command a newer release ships
    /// reaches a phone that was given the whole app. A list the user wrote is
    /// kept, and what it leaves out is named.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn phone_link_follow_full_app(&self) -> Result<FullAppFollow, SettingsError> {
        let full = shipped_full_app_commands()?;
        let shipped = commands_hash(&full)?;
        let previous = serde_json::from_str::<Vec<Vec<String>>>(SEED_FULL_APP_PREVIOUS)?
            .iter()
            .map(|list| commands_hash(list))
            .collect::<Result<Vec<_>, _>>()?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                let stored = tx
                    .query(
                        "SELECT value FROM settings WHERE key = ?1",
                        [PHONE_LINK_KEY],
                    )
                    .seal()?
                    .next()
                    .map(|row| row.get::<String>(0).seal())
                    .transpose()?;
                // A row that does not parse is left to the read path, which names it.
                let link = stored.and_then(|text| serde_json::from_str::<PhoneLink>(&text).ok());
                let Some(mut link) = link.filter(|l| !l.commands.is_empty()) else {
                    tx.rollback().seal()?;
                    return Ok(FullAppFollow::NotChosen);
                };
                let held = commands_hash(&link.commands)?;
                if held == shipped {
                    record_shipped(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY, &shipped, &now)?;
                    commit_migration_tx(tx)?;
                    return Ok(FullAppFollow::Current);
                }
                let recorded = seed_record(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY)?;
                // A record is what this install last held as the whole app, so it
                // alone decides. The earlier lists stand in only where no release
                // recorded one: a list cut down by hand can equal an earlier list.
                let unedited = match recorded.flatten() {
                    Some(recorded) => recorded == held,
                    None => previous.contains(&held),
                };
                // No save writes a name twice, so a row that has one was written
                // around the save and is its owner's.
                let names: BTreeSet<&str> = link.commands.iter().map(String::as_str).collect();
                let unedited = unedited && names.len() == link.commands.len();
                if !unedited {
                    tx.rollback().seal()?;
                    return Ok(FullAppFollow::EditedKept {
                        missing: full_app_missing(&link.commands)?,
                    });
                }
                let added = full_app_missing(&link.commands)?;
                link.commands = full;
                tx.execute(
                    "UPDATE settings SET value = ?1, updated_at = ?2 WHERE key = ?3",
                    [
                        crate::db::Value::Text(serde_json::to_string(&link)?),
                        crate::db::Value::Text(now.clone()),
                        crate::db::Value::Text(PHONE_LINK_KEY.to_owned()),
                    ],
                )
                .seal()?;
                record_shipped(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY, &shipped, &now)?;
                commit_migration_tx(tx)?;
                Ok(FullAppFollow::Updated { added })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(listen: &str) -> PhoneLink {
        PhoneLink {
            enabled: true,
            listen: Some(listen.to_owned()),
            ..shipped_phone_link().expect("seed parses")
        }
    }

    #[test]
    fn the_shipped_link_is_off_with_no_address_and_no_commands() {
        let shipped = shipped_phone_link().expect("seed parses");
        assert_eq!(
            (
                shipped.enabled,
                shipped.listen.as_deref(),
                shipped.commands.len()
            ),
            (false, None, 0)
        );
        assert_eq!(shipped.validate(), Ok(()));
    }

    #[test]
    fn the_full_app_list_is_valid_and_holds_what_starts_a_shell() {
        let full = shipped_full_app_commands().expect("list parses");
        let link = PhoneLink {
            commands: full.clone(),
            ..on("127.0.0.1:4960")
        };
        assert_eq!(link.validate(), Ok(()));
        assert!(full.iter().any(|c| c == "pty_open"));
        assert!(full.iter().any(|c| c == "shell_run_command"));
    }

    /// Port 0 would let the OS pick a port no phone can be told in advance.
    #[test]
    fn the_suggested_port_is_one_a_link_can_be_saved_with() {
        let port = shipped_suggested_port().expect("a port number");
        assert_eq!(
            (port != 0, on(&format!("100.64.0.1:{port}")).validate()),
            (true, Ok(()))
        );
    }

    #[test]
    fn the_shipped_tailscale_lookup_parses_and_a_zero_wait_is_refused() {
        let shipped = shipped_tailscale_lookup().expect("the seed parses");
        let mut zero = serde_json::to_value(&shipped).expect("json");
        zero["wait_ms"] = serde_json::json!(0);
        let mut unknown = serde_json::to_value(&shipped).expect("json");
        unknown["timeout"] = serde_json::json!(5);
        let mut portless = serde_json::to_value(&shipped).expect("json");
        portless["route_probes"] = serde_json::json!(["192.0.2.1"]);
        let mut claim_unknown = serde_json::to_value(&shipped).expect("json");
        claim_unknown["route_claim"]["range"] = serde_json::json!("100.64.0.0/10");
        assert_eq!(
            (
                shipped.clis.is_empty(),
                shipped.route_probes.is_empty(),
                serde_json::from_value::<TailscaleLookup>(zero).is_err(),
                serde_json::from_value::<TailscaleLookup>(unknown).is_err(),
                serde_json::from_value::<TailscaleLookup>(portless).is_err(),
                serde_json::from_value::<TailscaleLookup>(claim_unknown).is_err(),
            ),
            (false, false, true, true, true, true)
        );
    }

    /// A claim probe that is not also a route probe is never probed, so the
    /// shipped claim must name two of the shipped probes, and two different ones.
    #[test]
    fn the_shipped_route_claim_names_two_of_the_shipped_probes() {
        let shipped = shipped_tailscale_lookup().expect("the seed parses");
        let claim = shipped
            .route_claim
            .expect("the seed declares a route claim");
        assert_eq!(
            (
                shipped.route_probes.contains(&claim.tailnet_probe),
                shipped.route_probes.contains(&claim.default_probe),
                claim.tailnet_probe == claim.default_probe,
            ),
            (true, true, false)
        );
    }

    #[test]
    fn an_unparsable_address_is_shown_with_the_suggested_port() {
        let port = shipped_suggested_port().expect("a port number");
        let text = on("fd7a::1:1").validate().expect_err("refused")[0].to_string();
        assert!(
            text.ends_with(&format!(
                "write it as 100.64.0.1:{port} or [fd7a::1]:{port}"
            )),
            "{text}"
        );
    }

    #[test]
    fn every_way_of_writing_every_network_is_refused() {
        for value in [
            "0.0.0.0:4960",
            "[::]:4960",
            "[::ffff:0.0.0.0]:4960",
            "[0:0:0:0:0:ffff:0:0]:4960",
        ] {
            assert_eq!(
                on(value).validate(),
                Err(vec![InvalidPhoneLink::ListenUnspecified {
                    value: value.to_owned()
                }]),
                "{value}"
            );
        }
    }

    #[test]
    fn a_mapped_unspecified_address_is_caught_only_by_canonicalizing() {
        let mapped: std::net::IpAddr = "::ffff:0.0.0.0".parse().expect("an address");
        assert!(!mapped.is_unspecified(), "std alone misses it");
        assert!(is_unspecified_host(mapped));
    }

    #[test]
    fn specific_addresses_are_accepted_and_bad_ones_named() {
        for good in [
            "100.109.253.88:4960",
            "127.0.0.1:4960",
            "[fd7a:115c:a1e0::1]:4960",
        ] {
            assert_eq!(on(good).validate(), Ok(()), "{good}");
        }
        assert!(matches!(
            on("fd7a::1:4960")
                .validate()
                .expect_err("refused")
                .as_slice(),
            [InvalidPhoneLink::ListenUnparsable { .. }]
        ));
        assert!(matches!(
            on("127.0.0.1:0")
                .validate()
                .expect_err("refused")
                .as_slice(),
            [InvalidPhoneLink::ListenPortZero { .. }]
        ));
        let no_address = PhoneLink {
            listen: None,
            ..on("127.0.0.1:1")
        };
        assert_eq!(
            no_address.validate(),
            Err(vec![InvalidPhoneLink::ListenRequired])
        );
    }

    #[test]
    fn every_bad_command_is_reported_at_once() {
        let link = PhoneLink {
            commands: ["", "a,b", "pty_*", "|*", "ok", "ok", "plugin:fs|*"]
                .map(str::to_owned)
                .to_vec(),
            ..on("127.0.0.1:4960")
        };
        let refused = link.validate().expect_err("refused");
        let entries: Vec<&str> = refused
            .iter()
            .map(|r| match r {
                InvalidPhoneLink::Command { entry, .. } => entry.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(entries, ["", "a,b", "pty_*", "|*", "ok"]);
    }

    /// A file stamped just before the recheck step, holding `row`, as a build
    /// that predates the step wrote it.
    async fn pre_step_file(row: &serde_json::Value) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        before_step(row, crate::migrate::PHONE_LINK_RECHECK_STEP).await
    }

    /// A file stamped just before `step`, holding `row`.
    async fn before_step(
        row: &serde_json::Value,
        step: i64,
    ) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.setting_set(PHONE_LINK_KEY, row)
            .await
            .expect("the old row is written");
        db.conn()
            .execute_batch(&format!("PRAGMA user_version = {}", step - 1))
            .await
            .expect("the file predates the step");
        assert!(
            matches!(db.phone_link().await, Err(SettingsError::CorruptRow(_))),
            "the old shape must not already read cleanly"
        );
        (dir, path)
    }

    /// A row saved before `settings_recheck_ms` existed, opened by this build.
    #[tokio::test]
    async fn a_pre_step_row_without_the_settings_recheck_gains_the_shipped_value() {
        let saved = on("100.64.0.1:4960");
        let mut old_shape = serde_json::to_value(&saved).expect("json");
        old_shape["tuning"]
            .as_object_mut()
            .expect("an object")
            .remove("settings_recheck_ms");
        let (_dir, path) = pre_step_file(&old_shape).await;

        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let shipped = shipped_phone_link()
            .expect("seed parses")
            .tuning
            .settings_recheck_ms;
        assert_eq!(
            db.phone_link().await.expect("reads cleanly"),
            Some(PhoneLink {
                tuning: PhoneLinkTuning {
                    settings_recheck_ms: shipped,
                    ..saved.tuning.clone()
                },
                ..saved
            })
        );
    }

    /// A row saved before `repaint_hold_ms` existed, opened by this build.
    #[tokio::test]
    async fn a_pre_step_row_without_the_repaint_hold_gains_the_shipped_value() {
        let saved = on("100.64.0.1:4960");
        let mut old_shape = serde_json::to_value(&saved).expect("json");
        old_shape["tuning"]
            .as_object_mut()
            .expect("an object")
            .remove("repaint_hold_ms");
        let (_dir, path) = before_step(&old_shape, crate::migrate::PHONE_LINK_REPAINT_STEP).await;

        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let shipped = shipped_phone_link()
            .expect("seed parses")
            .tuning
            .repaint_hold_ms;
        assert_eq!(
            (shipped > 0, db.phone_link().await.expect("reads cleanly")),
            (
                true,
                Some(PhoneLink {
                    tuning: PhoneLinkTuning {
                        repaint_hold_ms: shipped,
                        ..saved.tuning.clone()
                    },
                    ..saved
                })
            )
        );
    }

    #[tokio::test]
    async fn old_link_gains_preparation_wait_and_keeps_its_idle_limit() {
        let mut saved = on("100.64.0.1:4960");
        saved.tuning.held_reply_idle_ms = 2000;
        let mut old = serde_json::to_value(saved).expect("json");
        old["tuning"]
            .as_object_mut()
            .unwrap()
            .remove("board_start_wait_ms");
        let (_dir, path) = before_step(&old, crate::migrate::BOARD_START_WAIT_STEP).await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let read = serde_json::to_value(db.phone_link().await.unwrap().unwrap()).unwrap();
        assert_eq!(read["tuning"]["held_reply_idle_ms"], 2000);
        assert_eq!(read["tuning"]["board_start_wait_ms"], 60_000);
    }

    /// A row saved before the answer-part bounds existed, opened by this
    /// build, gains the shipped values; one that holds its own keeps them.
    #[tokio::test]
    async fn a_pre_step_row_without_the_part_bounds_gains_the_shipped_values() {
        let saved = on("100.64.0.1:4960");
        let mut old_shape = serde_json::to_value(&saved).expect("json");
        let tuning = old_shape["tuning"].as_object_mut().expect("an object");
        for key in [
            "max_frame_bytes",
            "reply_part_bytes",
            "held_reply_bytes",
            "held_reply_idle_ms",
        ] {
            tuning.remove(key);
        }
        let (_dir, path) = before_step(&old_shape, crate::migrate::PHONE_LINK_PARTS_STEP).await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let shipped = shipped_phone_link().expect("seed parses").tuning;
        assert_eq!(
            db.phone_link().await.expect("reads cleanly"),
            Some(PhoneLink {
                tuning: PhoneLinkTuning {
                    max_frame_bytes: shipped.max_frame_bytes,
                    reply_part_bytes: shipped.reply_part_bytes,
                    held_reply_bytes: shipped.held_reply_bytes,
                    held_reply_idle_ms: shipped.held_reply_idle_ms,
                    ..saved.tuning.clone()
                },
                ..saved.clone()
            })
        );

        let mut own = saved.clone();
        own.tuning.reply_part_bytes = 4096;
        let mut kept_shape = serde_json::to_value(&own).expect("json");
        kept_shape["tuning"]
            .as_object_mut()
            .expect("an object")
            .remove("held_reply_idle_ms");
        let (_dir, path) = before_step(&kept_shape, crate::migrate::PHONE_LINK_PARTS_STEP).await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let read = db.phone_link().await.expect("reads").expect("row");
        assert_eq!(
            (read.tuning.reply_part_bytes, read.tuning.held_reply_idle_ms),
            (4096, shipped.held_reply_idle_ms),
            "an edited bound is kept; only the missing one is filled"
        );
    }

    /// A part that cannot ride one frame beside its head is refused by name,
    /// and the largest that can is accepted.
    #[test]
    fn a_reply_part_larger_than_one_frame_is_refused() {
        let mut link = on("100.64.0.1:4960");
        link.tuning.max_frame_bytes = 1000;
        link.tuning.reply_part_bytes = 995;
        assert_eq!(link.validate(), Ok(()));
        link.tuning.reply_part_bytes = 996;
        let refused = link.validate().expect_err("refused");
        assert_eq!(
            refused,
            vec![InvalidPhoneLink::PartOverFrame {
                reply_part_bytes: 996,
                max_frame_bytes: 1000
            }]
        );
        assert!(refused[0].to_string().contains("use at most 995"));
    }

    /// A repaint wait shorter than its hold is refused by name, never cut to
    /// the hold; one equal to it is accepted, and the shipped one is longer.
    #[test]
    fn a_repaint_wait_limit_under_the_hold_is_refused() {
        let shipped = shipped_phone_link().expect("seed parses").tuning;
        let mut link = on("100.64.0.1:4960");
        link.tuning.repaint_hold_ms = 300;
        link.tuning.repaint_wait_limit_ms = 300;
        assert_eq!(link.validate(), Ok(()));
        link.tuning.repaint_wait_limit_ms = 299;
        let refused = link.validate().expect_err("refused");
        assert_eq!(
            (
                refused.clone(),
                shipped.repaint_wait_limit_ms > shipped.repaint_hold_ms
            ),
            (
                vec![InvalidPhoneLink::RepaintWaitUnderHold {
                    repaint_wait_limit_ms: 299,
                    repaint_hold_ms: 300
                }],
                true
            )
        );
        assert!(refused[0].to_string().contains("use at least 300"));
    }

    /// A row saved before `repaint_wait_limit_ms` existed, opened by this
    /// build, gains the shipped wait; one whose own hold is longer than that
    /// gains its hold instead, so it still reads as a valid row.
    #[tokio::test]
    async fn a_pre_step_row_without_the_repaint_wait_limit_gains_one_no_shorter_than_its_hold() {
        let shipped = shipped_phone_link()
            .expect("seed parses")
            .tuning
            .repaint_wait_limit_ms;
        for (hold, want) in [(100, shipped), (shipped + 500, shipped + 500)] {
            let mut saved = on("100.64.0.1:4960");
            saved.tuning.repaint_hold_ms = hold;
            let mut old_shape = serde_json::to_value(&saved).expect("json");
            old_shape["tuning"]
                .as_object_mut()
                .expect("an object")
                .remove("repaint_wait_limit_ms");
            let (_dir, path) =
                before_step(&old_shape, crate::migrate::PHONE_LINK_REPAINT_WAIT_STEP).await;

            let db = SettingsDb::open(&path).await.expect("reopen migrates");
            let read = db.phone_link().await.expect("reads cleanly");
            assert_eq!(
                read.as_ref().map(PhoneLink::validate),
                Some(Ok(())),
                "hold {hold}"
            );
            assert_eq!(
                read,
                Some(PhoneLink {
                    tuning: PhoneLinkTuning {
                        repaint_wait_limit_ms: want,
                        ..saved.tuning.clone()
                    },
                    ..saved
                }),
                "hold {hold}"
            );
        }
    }

    /// The replay size every release before the raise shipped.
    const OLD_SHIPPED_REPLAY: u64 = 262_144;
    const TWO_MIB: u64 = 2 * 1024 * 1024;

    /// A file stamped just before the replay raise, holding `row` as an earlier
    /// build saved it. Unlike [`before_step`], the row reads cleanly already:
    /// the raise changes a value, not the shape.
    async fn before_the_replay_raise(row: &PhoneLink) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(row).expect("json"))
            .await
            .expect("the old row is written");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::PHONE_LINK_REPLAY_STEP - 1
            ))
            .await
            .expect("the file predates the raise");
        (dir, path)
    }

    fn with_replay(bytes: u64) -> PhoneLink {
        let mut link = on("100.64.0.1:4960");
        link.tuning.replay_ring_bytes = bytes;
        link
    }

    #[test]
    fn the_shipped_replay_is_two_mib() {
        assert_eq!(
            shipped_phone_link()
                .expect("seed parses")
                .tuning
                .replay_ring_bytes,
            TWO_MIB
        );
    }

    /// A shipped default change reaches an existing install: a row still at
    /// the old shipped size is raised, and every other field it holds is kept.
    #[tokio::test]
    async fn an_existing_install_at_the_old_shipped_replay_is_raised_to_the_new_one() {
        let saved = with_replay(OLD_SHIPPED_REPLAY);
        let (_dir, path) = before_the_replay_raise(&saved).await;

        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(
            db.phone_link().await.expect("reads cleanly"),
            Some(PhoneLink {
                tuning: PhoneLinkTuning {
                    replay_ring_bytes: TWO_MIB,
                    ..saved.tuning.clone()
                },
                ..saved
            })
        );
    }

    /// A size the user chose is theirs: smaller, larger, or one byte off the
    /// old default, the row and its stamp are left exactly as they were.
    #[tokio::test]
    async fn a_replay_size_the_user_chose_is_left_exactly_as_it_was() {
        for chosen in [65_536, OLD_SHIPPED_REPLAY + 1, 1_048_576, 8 * 1_048_576] {
            let (_dir, path) = before_the_replay_raise(&with_replay(chosen)).await;
            let unmigrated = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("raw open");
            let stamped = raw_row(&unmigrated).await;
            drop(unmigrated);

            let db = SettingsDb::open(&path).await.expect("reopen migrates");
            assert_eq!(raw_row(db.conn()).await, stamped, "{chosen}");
        }
    }

    /// A fresh install is seeded with the new size and the raise finds
    /// nothing to do.
    #[tokio::test]
    async fn a_new_install_gets_the_two_mib_replay() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_phone_link().await.expect("seed");
        assert_eq!(
            db.phone_link()
                .await
                .expect("read")
                .map(|l| l.tuning.replay_ring_bytes),
            Some(TWO_MIB)
        );
    }

    /// The stored text and its stamp, exactly as on disk.
    async fn raw_row(conn: &crate::db::Connection) -> (String, String) {
        let mut rows = conn
            .query(
                "SELECT value, updated_at FROM settings WHERE key = ?1",
                [PHONE_LINK_KEY],
            )
            .await
            .expect("query");
        let row = rows.next().expect("a row");
        (
            row.get::<String>(0).expect("value"),
            row.get::<String>(1).expect("updated_at"),
        )
    }

    /// A row with no `tuning` object is corrupt before the step and after it;
    /// the step neither patches it nor restamps it.
    #[tokio::test]
    async fn a_pre_step_row_without_a_tuning_object_is_left_exactly_as_it_was() {
        for tuning in [serde_json::json!("not an object"), serde_json::Value::Null] {
            let mut row = serde_json::json!({ "enabled": true, "listen": null, "commands": [] });
            if !tuning.is_null() {
                row["tuning"] = tuning;
            }
            let (_dir, path) = pre_step_file(&row).await;
            // Read around `SettingsDb::open`, which would migrate first.
            let unmigrated = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("raw open");
            let stamped = raw_row(&unmigrated).await;
            let db = SettingsDb::open(&path).await.expect("reopen migrates");

            assert_eq!(
                (
                    raw_row(db.conn()).await,
                    matches!(db.phone_link().await, Err(SettingsError::CorruptRow(_))),
                ),
                (stamped, true),
                "{row}"
            );
        }
    }

    /// The earlier lists hold each list once, all inside this release's, and
    /// the release before this one's among them: this release's less the
    /// commands it adds.
    #[test]
    fn the_earlier_whole_app_lists_are_distinct_and_grow_into_this_one() {
        let sets: Vec<BTreeSet<String>> = earlier_full_app_lists()
            .into_iter()
            .map(|list| list.into_iter().collect())
            .collect();
        let shipped: BTreeSet<String> = shipped_full_app_commands()
            .expect("list parses")
            .into_iter()
            .collect();
        let distinct: BTreeSet<&BTreeSet<String>> = sets.iter().collect();
        let mut before_this = shipped.clone();
        let added = [
            "hylla_notice_read_sync_get",
            "hylla_notice_read_sync_set",
            "hylla_kanban_card_graph",
            "hylla_kanban_board_graph",
            "hylla_flow_view",
        ]
        .map(|c| before_this.remove(c));
        assert_eq!(
            (
                sets.len(),
                distinct.len(),
                sets.iter().all(|list| list.is_subset(&shipped)),
                added,
                sets.contains(&before_this),
            ),
            (22, 22, true, [true; 5], true)
        );
    }

    /// An edited list is its owner's: one command more, one fewer, one alone,
    /// or one named twice, and the follow leaves the row and its stamp exactly
    /// as they were.
    #[tokio::test]
    async fn an_edited_whole_app_list_is_left_exactly_as_it_was() {
        let newest = earlier_full_app_lists().pop().expect("at least one");
        let mut more = newest.clone();
        more.push("pty_extra".to_owned());
        let fewer = newest[1..].to_vec();
        // A doubled name never validates, so every row is written around the
        // save, as a build with no record of the choice left it.
        let mut twice = newest.clone();
        twice.push(newest[0].clone());
        for stored in [more, fewer, vec!["pty_open".to_owned()], twice] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            let saved = PhoneLink {
                commands: stored.clone(),
                ..on("100.64.0.1:4960")
            };
            db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(&saved).expect("json"))
                .await
                .expect("the old row is written");
            let before = raw_row(db.conn()).await;

            let follow = db.phone_link_follow_full_app().await.expect("follow");

            assert_eq!(
                (
                    matches!(follow, FullAppFollow::EditedKept { .. }),
                    raw_row(db.conn()).await
                ),
                (true, before),
                "{} commands: {follow:?}",
                stored.len()
            );
        }
    }

    #[test]
    fn a_settings_recheck_of_zero_is_refused() {
        let mut link = on("127.0.0.1:4960");
        link.tuning.settings_recheck_ms = 0;
        assert_eq!(
            link.validate(),
            Err(vec![InvalidPhoneLink::SettingsRecheckZero])
        );
    }

    #[tokio::test]
    async fn a_refused_write_leaves_the_row_as_it_was() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.seed_default_phone_link().await.expect("seed"), 1);
        let before = db.phone_link().await.expect("read");

        let err = db
            .phone_link_set(&on("0.0.0.0:4960"))
            .await
            .expect_err("refused");
        assert!(
            matches!(&err, PhoneLinkError::Invalid(r) if matches!(r.as_slice(), [InvalidPhoneLink::ListenUnspecified { .. }])),
            "{err:?}"
        );
        assert_eq!(db.phone_link().await.expect("read"), before);

        db.phone_link_set(&on("127.0.0.1:4960"))
            .await
            .expect("accepted");
        assert_eq!(
            db.phone_link().await.expect("read"),
            Some(on("127.0.0.1:4960"))
        );
    }

    /// Every field a retired `[remote_terminal]` key moved to is a field of
    /// this row, so a comparison never reads a field that is not there.
    #[test]
    fn every_retired_remote_terminal_key_names_a_field_of_this_row() {
        let shipped = serde_json::to_value(shipped_phone_link().expect("seed")).expect("json");
        let mut keys = 0;
        for (key, fields) in hylla_config::remote_terminal_fields() {
            keys += 1;
            for field in fields {
                assert!(shipped.pointer(field).is_some(), "{key} -> {field}");
            }
        }
        // The 25 keys the last shipped `[remote_terminal]` table held.
        assert_eq!((hylla_config::PHONE_LINK_ROW, keys), (PHONE_LINK_KEY, 25));
    }

    /// The launch's own view: the stored row; the shipped one before any
    /// seed; nothing once a seeded row was removed. Reading writes nothing.
    #[tokio::test]
    async fn the_link_as_launched_follows_the_seed_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let shipped = shipped_phone_link().expect("seed");
        assert_eq!(
            db.phone_link_as_launched().await.expect("read"),
            Some(shipped.clone())
        );
        assert_eq!(db.setting_get(PHONE_LINK_KEY).await.expect("get"), None);
        db.seed_default_phone_link().await.expect("seed");
        db.phone_link_set(&on("127.0.0.1:4960"))
            .await
            .expect("edit");
        assert_eq!(
            db.phone_link_as_launched().await.expect("read"),
            Some(on("127.0.0.1:4960"))
        );
        db.setting_delete(PHONE_LINK_KEY).await.expect("remove");
        assert_eq!(db.phone_link_as_launched().await.expect("read"), None);
    }

    #[tokio::test]
    async fn reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_phone_link().await.expect("seed");
        db.phone_link_set(&on("127.0.0.1:4960"))
            .await
            .expect("edit");
        assert_eq!(db.seed_default_phone_link().await.expect("reseed"), 0);
        assert_eq!(
            db.phone_link().await.expect("read"),
            Some(on("127.0.0.1:4960"))
        );
    }

    fn earlier_full_app_lists() -> Vec<Vec<String>> {
        serde_json::from_str(SEED_FULL_APP_PREVIOUS).expect("the earlier lists parse")
    }

    /// Every earlier list is a real earlier list: valid, and not this
    /// release's, or the follow could never move a row off it.
    #[test]
    fn every_earlier_whole_app_list_is_valid_and_differs_from_this_one() {
        let now = commands_hash(&shipped_full_app_commands().expect("list")).expect("hash");
        let earlier = earlier_full_app_lists();
        assert!(!earlier.is_empty());
        for list in earlier {
            let link = PhoneLink {
                commands: list.clone(),
                ..on("127.0.0.1:4960")
            };
            assert_eq!(link.validate(), Ok(()));
            assert_ne!(commands_hash(&list).expect("hash"), now);
        }
    }

    /// A phone given the whole app by an earlier release gains what this
    /// release ships, whatever order the row holds it in, and keeps every
    /// other field; the next launch finds nothing to do.
    #[tokio::test]
    async fn a_row_holding_an_earlier_whole_app_list_gains_the_new_shipped_commands() {
        for mut earlier in earlier_full_app_lists() {
            let db = SettingsDb::open_in_memory().await.expect("open");
            let expected_added = full_app_missing(&earlier).expect("missing");
            assert!(!expected_added.is_empty());
            earlier.reverse();
            let saved = PhoneLink {
                commands: earlier,
                ..on("100.64.0.1:4960")
            };
            db.phone_link_set(&saved)
                .await
                .expect("an earlier release's save");

            let follow = db.phone_link_follow_full_app().await.expect("follow");
            assert_eq!(
                follow,
                FullAppFollow::Updated {
                    added: expected_added
                }
            );
            assert_eq!(
                db.phone_link().await.expect("read"),
                Some(PhoneLink {
                    commands: shipped_full_app_commands().expect("list"),
                    ..saved
                })
            );
            assert_eq!(
                db.phone_link_follow_full_app().await.expect("again"),
                FullAppFollow::Current
            );
        }
    }

    #[tokio::test]
    async fn an_unstamped_draft_enabled_whole_app_list_gains_read_sync_commands() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let predecessor = earlier_full_app_lists().pop().expect("the predecessor");
        for command in ["hylla_draft_get", "hylla_draft_save", "hylla_draft_clear"] {
            assert!(predecessor.iter().any(|held| held == command));
        }
        let saved = PhoneLink {
            commands: predecessor,
            ..on("100.64.0.1:4960")
        };
        db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(&saved).expect("json"))
            .await
            .expect("write without a whole-app stamp");
        let recorded = db
            .conn()
            .with_conn(|conn| {
                let tx = begin_migration_tx(conn)?;
                let recorded = seed_record(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY)?;
                commit_migration_tx(tx)?;
                Ok::<_, SettingsError>(recorded)
            })
            .await
            .expect("read stamp");
        assert_eq!(recorded, None);

        assert_eq!(
            db.phone_link_follow_full_app().await.expect("follow"),
            FullAppFollow::Updated {
                added: vec![
                    "hylla_flow_view".to_owned(),
                    "hylla_kanban_card_graph".to_owned(),
                    "hylla_kanban_board_graph".to_owned(),
                    "hylla_notice_read_sync_get".to_owned(),
                    "hylla_notice_read_sync_set".to_owned(),
                ]
            }
        );
        assert_eq!(
            db.phone_link().await.expect("read"),
            Some(PhoneLink {
                commands: shipped_full_app_commands().expect("list"),
                ..saved
            })
        );
        assert_eq!(
            db.phone_link_follow_full_app().await.expect("again"),
            FullAppFollow::Current
        );
    }

    /// A list the user wrote is kept byte for byte and what it leaves out is
    /// named; a phone that may start nothing, and a missing row, are not
    /// touched and miss nothing.
    #[tokio::test]
    async fn an_edited_list_is_kept_and_what_it_leaves_out_is_named() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.phone_link_follow_full_app().await.expect("no row"),
            FullAppFollow::NotChosen
        );
        db.seed_default_phone_link().await.expect("seed");
        assert_eq!(
            db.phone_link_follow_full_app().await.expect("nothing"),
            FullAppFollow::NotChosen
        );
        assert_eq!(
            full_app_missing(&[]).expect("missing"),
            Vec::<String>::new()
        );

        // The whole app as an earlier release shipped it, less one command
        // the user took out: an edit, not that release's list.
        let mut edited = earlier_full_app_lists().pop().expect("an earlier list");
        edited.retain(|c| c != "fs_delete");
        let saved = PhoneLink {
            commands: edited.clone(),
            ..on("100.64.0.1:4960")
        };
        db.phone_link_set(&saved).await.expect("save");
        let before = raw_row(db.conn()).await;
        let follow = db.phone_link_follow_full_app().await.expect("follow");
        let FullAppFollow::EditedKept { missing } = follow else {
            panic!("an edited list is kept: {follow:?}");
        };
        assert!(missing.iter().any(|c| c == "fs_delete"), "{missing:?}");
        assert_eq!(missing, full_app_missing(&edited).expect("missing"));
        assert!(missing.len() >= 2, "the newer shipped command is named too");
        assert_eq!(raw_row(db.conn()).await, before);
    }

    /// The whole app saved by this release is recorded at the save, so a
    /// later edit reads as an edit and the unedited row as current.
    #[tokio::test]
    async fn saving_the_whole_app_records_it_so_only_a_later_edit_reads_as_one() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let full = shipped_full_app_commands().expect("list");
        let whole = PhoneLink {
            commands: full.clone(),
            ..on("100.64.0.1:4960")
        };
        db.phone_link_set(&whole).await.expect("save");
        let recorded = db
            .conn()
            .with_conn(|conn| {
                let tx = begin_migration_tx(conn)?;
                let recorded = seed_record(&tx, FULL_APP_SEED_SET, FULL_APP_SEED_KEY)?;
                commit_migration_tx(tx)?;
                Ok::<_, SettingsError>(recorded)
            })
            .await
            .expect("record");
        assert_eq!(recorded, Some(Some(commands_hash(&full).expect("hash"))));
        assert_eq!(
            db.phone_link_follow_full_app().await.expect("follow"),
            FullAppFollow::Current
        );

        let mut fewer = full;
        fewer.retain(|c| c != "hylla_attachment_read");
        db.phone_link_set(&PhoneLink {
            commands: fewer,
            ..whole
        })
        .await
        .expect("edit");
        assert_eq!(
            db.phone_link_follow_full_app().await.expect("follow"),
            FullAppFollow::EditedKept {
                missing: vec!["hylla_attachment_read".to_owned()]
            }
        );
    }

    #[tokio::test]
    async fn a_row_missing_a_bound_is_corrupt_never_completed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(on("127.0.0.1:4960")).expect("json");
        row["tuning"]
            .as_object_mut()
            .expect("an object")
            .remove("typing_hold_ms");
        db.setting_set(PHONE_LINK_KEY, &row).await.expect("write");
        let err = db.phone_link().await.expect_err("refused");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("typing_hold_ms")),
            "{err:?}"
        );
    }
}

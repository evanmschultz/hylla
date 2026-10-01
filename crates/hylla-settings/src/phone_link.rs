//! The phone link's declaration, as one `settings` row ([`PHONE_LINK_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/phone_link.json`), never a compiled
//! table. Every surface that writes it — the desktop app and MCP — goes through
//! [`SettingsDb::phone_link_set`], so the refusals below hold on every path.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::net::SocketAddr;

use libsql::Transaction;
use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// The `settings` key holding [`PhoneLink`].
pub const PHONE_LINK_KEY: &str = "phone_link";

const SEED_PHONE_LINK: &str = include_str!("../seed/phone_link.json");
const SEED_FULL_APP: &str = include_str!("../seed/phone_link_full_app.json");
const SEED_FULL_APP_EARLIER: &str = include_str!("../seed/phone_link_full_app_earlier.json");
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
}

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
    pub outbound_frames: u64,
    pub concurrent_calls: u64,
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
}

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

/// The full-app lists earlier builds offered: the first, and what each later
/// one added to the one before.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EarlierFullApp {
    first: Vec<String>,
    then: Vec<Vec<String>>,
}

/// Every full-app list an earlier build offered, oldest first.
fn earlier_full_app_lists() -> Result<Vec<BTreeSet<String>>, SettingsError> {
    let seed: EarlierFullApp = serde_json::from_str(SEED_FULL_APP_EARLIER)?;
    let mut list: BTreeSet<String> = seed.first.into_iter().collect();
    let mut all = vec![list.clone()];
    for added in seed.then {
        list.extend(added);
        all.push(list.clone());
    }
    Ok(all)
}

/// Moves a link that holds an earlier build's full-app list, unedited, to the
/// list this build ships. A phone chosen to be the whole app would otherwise
/// keep refusing every command added since its owner made that choice.
///
/// A list that matches no earlier one was edited, and is its owner's: it is
/// left exactly as it is, as is a row that does not read as a link at all.
pub(crate) async fn take_shipped_full_app(
    tx: &Transaction,
    now: &str,
) -> Result<(), SettingsError> {
    let mut rows = tx
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            [PHONE_LINK_KEY],
        )
        .await
        .seal()?;
    let Some(row) = rows.next().await.seal()? else {
        return Ok(());
    };
    let text: String = row.get(0).seal()?;
    drop(rows);
    let Ok(mut link) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(());
    };
    let Some(stored) = link.get("commands").and_then(|c| c.as_array()) else {
        return Ok(());
    };
    let names: Option<BTreeSet<String>> = stored
        .iter()
        .map(|c| c.as_str().map(str::to_owned))
        .collect();
    let earlier = earlier_full_app_lists()?;
    // A list naming one command twice is not one any build wrote.
    let unedited =
        names.is_some_and(|names| names.len() == stored.len() && earlier.contains(&names));
    if !unedited {
        return Ok(());
    }
    link["commands"] = serde_json::to_value(shipped_full_app_commands()?)?;
    tx.execute(
        "UPDATE settings SET value = ?1, updated_at = ?2 WHERE key = ?3",
        [
            libsql::Value::Text(serde_json::to_string(&link)?),
            libsql::Value::Text(now.to_owned()),
            libsql::Value::Text(PHONE_LINK_KEY.to_owned()),
        ],
    )
    .await
    .seal()?;
    Ok(())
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
                    libsql::Value::Text(PHONE_LINK_KEY.to_owned()),
                    libsql::Value::Text(value),
                    libsql::Value::Text(now.clone()),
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
        Ok(())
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
        assert_eq!(
            (
                shipped.clis.is_empty(),
                shipped.route_probes.is_empty(),
                serde_json::from_value::<TailscaleLookup>(zero).is_err(),
                serde_json::from_value::<TailscaleLookup>(unknown).is_err(),
                serde_json::from_value::<TailscaleLookup>(portless).is_err(),
            ),
            (false, false, true, true, true)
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
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.setting_set(PHONE_LINK_KEY, row)
            .await
            .expect("the old row is written");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::PHONE_LINK_RECHECK_STEP - 1
            ))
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

    /// The stored text and its stamp, exactly as on disk.
    async fn raw_row(conn: &libsql::Connection) -> (String, String) {
        let mut rows = conn
            .query(
                "SELECT value, updated_at FROM settings WHERE key = ?1",
                [PHONE_LINK_KEY],
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("step").expect("a row");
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
            let unmigrated = libsql::Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("raw open")
                .connect()
                .expect("connect");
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

    /// A file stamped just before the full-app step, holding a link whose
    /// commands are `commands`, as an earlier build saved it.
    async fn pre_full_app_file(
        commands: &[String],
    ) -> (tempfile::TempDir, camino::Utf8PathBuf, PhoneLink) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let saved = PhoneLink {
            commands: commands.to_vec(),
            ..on("100.64.0.1:4960")
        };
        let db = SettingsDb::open(&path).await.expect("open");
        db.setting_set(PHONE_LINK_KEY, &serde_json::to_value(&saved).expect("json"))
            .await
            .expect("the old row is written");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::PHONE_FULL_APP_STEP - 1
            ))
            .await
            .expect("the file predates the step");
        (dir, path, saved)
    }

    /// The newest earlier list is the shipped one less what this build added,
    /// so a link paired on the build before this one is among those moved.
    #[test]
    fn the_earlier_full_app_lists_grow_into_the_shipped_one() {
        let earlier = earlier_full_app_lists().expect("the seed parses");
        let shipped: BTreeSet<String> = shipped_full_app_commands()
            .expect("list parses")
            .into_iter()
            .collect();
        let newest = earlier.last().expect("at least one");
        let added: Vec<&String> = shipped.difference(newest).collect();
        assert_eq!(
            (
                earlier.len(),
                earlier.iter().all(|list| list.is_subset(&shipped)),
                earlier.contains(&shipped),
                added,
            ),
            (
                5,
                true,
                false,
                vec![&"desktop_name".to_owned(), &"desktop_platform".to_owned()]
            )
        );
    }

    /// A phone made the whole app on any earlier build gains what this build
    /// added, with no re-pairing and nothing else in the row touched.
    #[tokio::test]
    async fn an_unedited_earlier_full_app_list_takes_the_shipped_one() {
        let shipped = shipped_full_app_commands().expect("list parses");
        for earlier in earlier_full_app_lists().expect("the seed parses") {
            // Saved in another order: the panel compares the list as a set.
            let stored: Vec<String> = earlier.into_iter().rev().collect();
            let (_dir, path, saved) = pre_full_app_file(&stored).await;

            let db = SettingsDb::open(&path).await.expect("reopen migrates");

            assert_eq!(
                db.phone_link().await.expect("reads cleanly"),
                Some(PhoneLink {
                    commands: shipped.clone(),
                    ..saved
                }),
                "{} commands",
                stored.len()
            );
        }
    }

    /// An edited list is its owner's: one command more, one fewer, none at
    /// all, or one named twice, and the step leaves the row and its stamp
    /// exactly as they were.
    #[tokio::test]
    async fn an_edited_full_app_list_is_left_exactly_as_it_was() {
        let newest: Vec<String> = earlier_full_app_lists()
            .expect("the seed parses")
            .pop()
            .expect("at least one")
            .into_iter()
            .collect();
        let mut more = newest.clone();
        more.push("pty_extra".to_owned());
        let fewer = newest[1..].to_vec();
        let mut twice = newest.clone();
        twice.push(newest[0].clone());
        for stored in [more, fewer, Vec::new(), vec!["pty_open".to_owned()]] {
            let (_dir, path, _) = pre_full_app_file(&stored).await;
            let unmigrated = libsql::Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("raw open")
                .connect()
                .expect("connect");
            let before = raw_row(&unmigrated).await;

            let db = SettingsDb::open(&path).await.expect("reopen migrates");

            assert_eq!(
                raw_row(db.conn()).await,
                before,
                "{} commands",
                stored.len()
            );
        }
        // A doubled name never validates, so it is written around the check.
        let (_dir, path, _) = pre_full_app_file(&newest).await;
        let unmigrated = libsql::Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("raw open")
            .connect()
            .expect("connect");
        unmigrated
            .execute(
                "UPDATE settings SET value = json_set(value, '$.commands', json(?1)) WHERE key = ?2",
                [
                    serde_json::to_string(&twice).expect("json"),
                    PHONE_LINK_KEY.to_owned(),
                ],
            )
            .await
            .expect("the doubled list is written");
        let before = raw_row(&unmigrated).await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(raw_row(db.conn()).await, before);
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

//! Each paired phone's Apple push device token, one `settings` row per phone
//! (`apns_device.<device id>`), with the APNs environment it was issued for and
//! the bundle id of the app that holds it (the push topic).
//!
//! One row per phone, so the desktop registering one phone and `hylla serve`
//! dropping another's dead token never rewrite the same row. A token is not a
//! secret: sending to it needs the provider's signing key, which never lands
//! here.

use serde::{Deserialize, Serialize};

use crate::db::Value;
use crate::retry::count_returned_with_lock_retry;
use crate::{SettingsDb, SettingsError};

/// Every phone's row key starts with this; the rest is the paired device id.
pub const APNS_DEVICE_KEY_PREFIX: &str = "apns_device.";

/// Longest device id a row key carries; the link store mints 32 hex chars.
const MAX_DEVICE_ID_LEN: usize = 64;
/// Shortest and longest token, in hex characters. Apple says a token's length
/// may change, so the bound is wide; it only keeps a pasted blob out.
const MIN_TOKEN_HEX: usize = 32;
const MAX_TOKEN_HEX: usize = 512;

/// Which APNs host a token belongs to. A development-signed build gets a
/// sandbox token, a TestFlight or App Store build a production one; sent to
/// the other host, a token is refused as `BadDeviceToken`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApnsEnvironment {
    /// `api.sandbox.push.apple.com`.
    Sandbox,
    /// `api.push.apple.com`.
    Production,
}

/// One paired phone's push registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApnsDevice {
    /// The paired phone's id in the link store.
    pub device_id: String,
    /// The device token, lowercase hex.
    pub token: String,
    /// The host the token belongs to.
    pub environment: ApnsEnvironment,
    /// The bundle id of the app holding the token, which a push to it must
    /// name: a development build and a TestFlight build differ. `None` for a
    /// phone registered before it said, sent under the declared topic.
    pub topic: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDevice {
    token: String,
    environment: ApnsEnvironment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    topic: Option<String>,
}

/// A refused or failed device registration.
#[derive(Debug, thiserror::Error)]
pub enum ApnsDeviceError {
    /// The device id is empty, too long, or holds more than `[A-Za-z0-9_-]`.
    #[error("an APNs device id must be 1 to {MAX_DEVICE_ID_LEN} letters, digits, `_` or `-`")]
    InvalidDeviceId,
    /// The token is not an even run of hex digits of a plausible length. Never
    /// rendered: a wrong paste may be something else.
    #[error(
        "an APNs device token must be {MIN_TOKEN_HEX} to {MAX_TOKEN_HEX} hex digits, an even count"
    )]
    InvalidToken,
    /// The topic is not a bundle id. Never rendered, for the same reason.
    #[error("an APNs topic must be a bundle id such as `io.hylla.mobile`")]
    InvalidTopic,
    /// The store refused.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

fn key(device_id: &str) -> Result<String, ApnsDeviceError> {
    let valid = !device_id.is_empty()
        && device_id.len() <= MAX_DEVICE_ID_LEN
        && device_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return Err(ApnsDeviceError::InvalidDeviceId);
    }
    Ok(format!("{APNS_DEVICE_KEY_PREFIX}{device_id}"))
}

/// The token in lowercase, or the refusal. The token rides a URL path, so
/// only hex digits pass.
fn canonical_token(token: &str) -> Result<String, ApnsDeviceError> {
    let valid = (MIN_TOKEN_HEX..=MAX_TOKEN_HEX).contains(&token.len())
        && token.len().is_multiple_of(2)
        && token.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(ApnsDeviceError::InvalidToken);
    }
    Ok(token.to_ascii_lowercase())
}

impl SettingsDb {
    /// Records `token` for paired phone `device_id`, replacing any earlier one:
    /// a phone holds one token per app install. `topic` is the bundle id of the
    /// app holding it, when the phone says.
    ///
    /// # Errors
    /// [`ApnsDeviceError::InvalidDeviceId`], [`ApnsDeviceError::InvalidToken`],
    /// [`ApnsDeviceError::InvalidTopic`], or the store's own failure.
    pub async fn apns_device_set(
        &self,
        device_id: &str,
        token: &str,
        environment: ApnsEnvironment,
        topic: Option<&str>,
    ) -> Result<(), ApnsDeviceError> {
        let key = key(device_id)?;
        if topic.is_some_and(|t| !hylla_config::is_bundle_id(t)) {
            return Err(ApnsDeviceError::InvalidTopic);
        }
        let stored = StoredDevice {
            token: canonical_token(token)?,
            environment,
            topic: topic.map(str::to_owned),
        };
        let value = serde_json::to_value(&stored).map_err(SettingsError::from)?;
        self.setting_set(&key, &value).await?;
        Ok(())
    }

    /// Every registered phone, ordered by device id.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming the row for one that does not
    /// parse; driver failures otherwise.
    pub async fn apns_devices(&self) -> Result<Vec<ApnsDevice>, SettingsError> {
        let rows = self.setting_list_prefix(APNS_DEVICE_KEY_PREFIX).await?;
        rows.items
            .into_iter()
            .filter_map(|entry| {
                let device_id = entry.key.strip_prefix(APNS_DEVICE_KEY_PREFIX)?.to_owned();
                Some(
                    serde_json::from_value::<StoredDevice>(entry.value)
                        .map_err(|e| {
                            SettingsError::CorruptRow(format!("settings `{}`: {e}", entry.key))
                        })
                        .map(|stored| ApnsDevice {
                            device_id,
                            token: stored.token,
                            environment: stored.environment,
                            topic: stored.topic,
                        }),
                )
            })
            .collect()
    }

    /// Forgets paired phone `device_id`'s token: the phone was unpaired.
    /// Returns whether a row was removed.
    ///
    /// # Errors
    /// [`ApnsDeviceError::InvalidDeviceId`] or driver failures.
    pub async fn apns_device_remove(&self, device_id: &str) -> Result<bool, ApnsDeviceError> {
        Ok(self.setting_delete(&key(device_id)?).await?)
    }

    /// Forgets `device_id`'s token only while it is still `token`: Apple said
    /// it is dead, and a phone that registered a fresh one meanwhile keeps it.
    /// Returns whether a row was removed.
    ///
    /// # Errors
    /// [`ApnsDeviceError::InvalidDeviceId`] or driver failures.
    pub async fn apns_device_drop_token(
        &self,
        device_id: &str,
        token: &str,
    ) -> Result<bool, ApnsDeviceError> {
        let params = vec![
            Value::Text(key(device_id)?),
            Value::Text(token.to_ascii_lowercase()),
        ];
        let removed = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM settings WHERE key = ?1 AND json_extract(value, '$.token') = ?2 \
                     RETURNING key",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(removed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN_A: &str = "A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F90";
    const TOKEN_B: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[tokio::test]
    async fn a_token_per_phone_round_trips_lowercased_and_is_replaced_by_the_next() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.apns_device_set("phone-b", TOKEN_B, ApnsEnvironment::Production, None)
            .await
            .expect("b");
        db.apns_device_set(
            "phone-a",
            TOKEN_A,
            ApnsEnvironment::Sandbox,
            Some("io.hylla.mobile.test"),
        )
        .await
        .expect("a");
        db.apns_device_set(
            "phone-a",
            TOKEN_B,
            ApnsEnvironment::Production,
            Some("io.hylla.mobile"),
        )
        .await
        .expect("a again");
        db.setting_set("apns_devicex", &serde_json::json!(1))
            .await
            .expect("a neighbour key");

        assert_eq!(
            db.apns_devices().await.expect("read"),
            vec![
                ApnsDevice {
                    device_id: "phone-a".to_owned(),
                    token: TOKEN_B.to_owned(),
                    environment: ApnsEnvironment::Production,
                    topic: Some("io.hylla.mobile".to_owned()),
                },
                ApnsDevice {
                    device_id: "phone-b".to_owned(),
                    token: TOKEN_B.to_owned(),
                    environment: ApnsEnvironment::Production,
                    topic: None,
                },
            ]
        );
        db.apns_device_set("phone-c", TOKEN_A, ApnsEnvironment::Sandbox, None)
            .await
            .expect("c");
        assert!(
            db.apns_devices()
                .await
                .expect("read")
                .iter()
                .any(|d| d.device_id == "phone-c" && d.token == TOKEN_A.to_ascii_lowercase())
        );
    }

    #[tokio::test]
    async fn a_bad_id_or_token_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let long_id = "x".repeat(MAX_DEVICE_ID_LEN + 1);
        for (id, token) in [
            ("", TOKEN_A),
            ("a.b", TOKEN_A),
            (long_id.as_str(), TOKEN_A),
            ("ok", "abc"),
            ("ok", &TOKEN_A[..63]),
            ("ok", &format!("{}zz", &TOKEN_A[..62])),
            ("ok", "/../../3/device/x0000000000000000000000000000000000"),
        ] {
            assert!(
                db.apns_device_set(id, token, ApnsEnvironment::Sandbox, None)
                    .await
                    .is_err(),
                "{id:?} / {token:?}"
            );
        }
        for topic in [
            "",
            "io..hylla",
            "io.hylla mobile",
            "io.hylla\r\nx: y",
            "io/hylla",
        ] {
            assert!(
                matches!(
                    db.apns_device_set("ok", TOKEN_A, ApnsEnvironment::Sandbox, Some(topic))
                        .await,
                    Err(ApnsDeviceError::InvalidTopic)
                ),
                "{topic:?}"
            );
        }
        assert!(db.apns_devices().await.expect("read").is_empty());
    }

    /// A row written before phones named their topic still reads, with none.
    #[tokio::test]
    async fn a_row_without_a_topic_reads_as_naming_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            "apns_device.older",
            &serde_json::json!({"token": TOKEN_B, "environment": "production"}),
        )
        .await
        .expect("write");
        assert_eq!(
            db.apns_devices().await.expect("read"),
            vec![ApnsDevice {
                device_id: "older".to_owned(),
                token: TOKEN_B.to_owned(),
                environment: ApnsEnvironment::Production,
                topic: None,
            }]
        );
    }

    #[tokio::test]
    async fn a_dead_token_drops_only_while_it_is_still_the_phones() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.apns_device_set("phone", TOKEN_A, ApnsEnvironment::Sandbox, None)
            .await
            .expect("set");
        db.apns_device_set(
            "phone",
            TOKEN_B,
            ApnsEnvironment::Sandbox,
            Some("io.hylla.mobile.test"),
        )
        .await
        .expect("re-registered");

        let stale = db
            .apns_device_drop_token("phone", TOKEN_A)
            .await
            .expect("drop");
        let still = db.apns_devices().await.expect("read").len();
        let live = db
            .apns_device_drop_token("phone", TOKEN_B)
            .await
            .expect("drop");

        assert_eq!(
            (
                stale,
                still,
                live,
                db.apns_devices().await.expect("read").len()
            ),
            (false, 1, true, 0)
        );
    }

    #[tokio::test]
    async fn removing_a_phone_forgets_its_token() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.apns_device_set("phone", TOKEN_A, ApnsEnvironment::Production, None)
            .await
            .expect("set");
        assert_eq!(
            (
                db.apns_device_remove("phone").await.expect("remove"),
                db.apns_device_remove("phone").await.expect("again"),
                db.apns_devices().await.expect("read").len(),
            ),
            (true, false, 0)
        );
    }

    #[tokio::test]
    async fn a_corrupt_row_is_named() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("apns_device.phone", &serde_json::json!({"token": 1}))
            .await
            .expect("write");
        let err = db.apns_devices().await.expect_err("refused");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("apns_device.phone")),
            "{err:?}"
        );
    }
}

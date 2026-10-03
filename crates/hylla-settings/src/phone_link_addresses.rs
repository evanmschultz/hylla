//! Which of this machine's addresses Pairing takes when it turns on with none
//! saved, as one `settings` row ([`PHONE_LINK_ADDRESS_ORDER_KEY`]). Shipped as
//! seeded, editable data (`seed/phone_link_address_order.json`).

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the address order.
pub const PHONE_LINK_ADDRESS_ORDER_KEY: &str = "phone_link_address_order";

const SEED_ADDRESS_ORDER: &str = include_str!("../seed/phone_link_address_order.json");

/// A kind of address this machine may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddressPreference {
    /// An address Tailscale itself lists for this machine.
    Tailscale,
    /// A private home or office network address.
    Lan,
    /// Shared space (100.64.0.0/10) Tailscale does not claim.
    Other,
}

/// Kinds in the order Pairing tries them. A kind left out is still offered as
/// a choice but never taken unasked; an empty list takes nothing.
pub type AddressOrder = Vec<AddressPreference>;

fn parse(raw: serde_json::Value) -> Result<AddressOrder, SettingsError> {
    let order: AddressOrder = serde_json::from_value(raw).map_err(|e| {
        SettingsError::CorruptRow(format!("settings `{PHONE_LINK_ADDRESS_ORDER_KEY}`: {e}"))
    })?;
    let mut seen = std::collections::HashSet::new();
    if let Some(twice) = order.iter().find(|k| !seen.insert(**k)) {
        return Err(SettingsError::CorruptRow(format!(
            "settings `{PHONE_LINK_ADDRESS_ORDER_KEY}`: {twice:?} is listed twice"
        )));
    }
    Ok(order)
}

/// The shipped order, parsed.
///
/// # Errors
/// [`SettingsError::CorruptRow`] when the shipped seed does not parse.
pub fn shipped_address_order() -> Result<AddressOrder, SettingsError> {
    parse(serde_json::from_str(SEED_ADDRESS_ORDER)?)
}

impl SettingsDb {
    /// Writes the shipped order unless it was seeded before, so an edit or a
    /// removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_address_order(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_address_order()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: PHONE_LINK_ADDRESS_ORDER_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(PHONE_LINK_ADDRESS_ORDER_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared order; `None` when the row is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a list of known
    /// kinds, or lists one twice; driver failures otherwise.
    pub async fn address_order(&self) -> Result<Option<AddressOrder>, SettingsError> {
        self.setting_get(PHONE_LINK_ADDRESS_ORDER_KEY)
            .await?
            .map(|entry| parse(entry.value))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_seeded_order_is_read_back_and_an_edit_survives_a_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let absent = db.address_order().await.expect("read");
        let seeded = db.seed_default_address_order().await.expect("seed");
        let shipped = db.address_order().await.expect("read");
        db.setting_set(
            PHONE_LINK_ADDRESS_ORDER_KEY,
            &serde_json::json!(["lan", "tailscale"]),
        )
        .await
        .expect("edit");
        let reseeded = db.seed_default_address_order().await.expect("reseed");

        assert_eq!(
            (
                absent,
                seeded,
                shipped,
                reseeded,
                db.address_order().await.expect("read")
            ),
            (
                None,
                1,
                Some(vec![AddressPreference::Tailscale, AddressPreference::Lan]),
                0,
                Some(vec![AddressPreference::Lan, AddressPreference::Tailscale]),
            )
        );
    }

    #[tokio::test]
    async fn an_unknown_kind_or_a_kind_listed_twice_is_a_corrupt_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut refused = Vec::new();
        for row in [
            serde_json::json!(["wifi"]),
            serde_json::json!(["lan", "lan"]),
            serde_json::json!("lan"),
        ] {
            db.setting_set(PHONE_LINK_ADDRESS_ORDER_KEY, &row)
                .await
                .expect("write");
            refused.push(matches!(
                db.address_order().await,
                Err(SettingsError::CorruptRow(m)) if m.contains(PHONE_LINK_ADDRESS_ORDER_KEY)
            ));
        }
        assert_eq!(refused, vec![true, true, true]);
    }
}

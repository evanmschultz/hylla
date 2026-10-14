//! Which networks each paired device reaches the desktop on, as one `settings`
//! row ([`PHONE_LINK_ROUTES_KEY`]). Shipped as seeded, editable data
//! (`seed/phone_link_routes.json`): home Wi-Fi first, then Tailscale.
//!
//! `next` is what the next pairing offers; `devices` holds each paired
//! device's own choice by its enrolled id. A list's order is the device's
//! preference when more than one route answers; a route left out is off for it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the routes.
pub const PHONE_LINK_ROUTES_KEY: &str = "phone_link_routes";

const SEED_ROUTES: &str = include_str!("../seed/phone_link_routes.json");

/// A network a paired device can reach the desktop on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    /// The home or office network both are on.
    Lan,
    /// The owner's own tailnet.
    Tailscale,
}

/// The whole row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneLinkRoutes {
    /// What the next pairing offers, in preference order.
    pub next: Vec<Route>,
    /// Each paired device's routes, by its enrolled id.
    pub devices: BTreeMap<String, Vec<Route>>,
}

/// Why a routes row is refused: one per problem, naming where it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRoutes {
    /// A device with no route can never connect; unpair it instead.
    #[error("{0}: pick at least one network")]
    Empty(String),
    #[error("{0}: {1:?} is listed twice")]
    Twice(String, Route),
}

impl PhoneLinkRoutes {
    /// Every problem at once, so one save names them all.
    ///
    /// # Errors
    /// One [`InvalidRoutes`] per list that is empty or lists a route twice.
    pub fn validate(&self) -> Result<(), Vec<InvalidRoutes>> {
        let mut refused = Vec::new();
        let lists = std::iter::once(("next pairing".to_owned(), &self.next)).chain(
            self.devices
                .iter()
                .map(|(id, routes)| (format!("device {id}"), routes)),
        );
        for (place, routes) in lists {
            if routes.is_empty() {
                refused.push(InvalidRoutes::Empty(place.clone()));
            }
            let mut seen = std::collections::HashSet::new();
            if let Some(twice) = routes.iter().find(|r| !seen.insert(**r)) {
                refused.push(InvalidRoutes::Twice(place, *twice));
            }
        }
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused)
        }
    }

    /// `id`'s routes. A device paired before it had a row of its own is
    /// served on what a pairing offers now, so it is never cut off.
    #[must_use]
    pub fn of(&self, id: &str) -> &[Route] {
        self.devices.get(id).map_or(&self.next, Vec::as_slice)
    }

    /// Every route the next pairing offers while `pairing` (its code is on
    /// screen), and every route a paired device uses: the only routes the
    /// desktop listens on.
    #[must_use]
    pub fn wanted<'a>(
        &self,
        enrolled: impl IntoIterator<Item = &'a str>,
        pairing: bool,
    ) -> Vec<Route> {
        let mut all: Vec<Route> = if pairing {
            self.next.clone()
        } else {
            Vec::new()
        };
        for id in enrolled {
            for route in self.of(id) {
                if !all.contains(route) {
                    all.push(*route);
                }
            }
        }
        all
    }
}

fn parse(raw: serde_json::Value) -> Result<PhoneLinkRoutes, SettingsError> {
    let routes: PhoneLinkRoutes = serde_json::from_value(raw).map_err(|e| {
        SettingsError::CorruptRow(format!("settings `{PHONE_LINK_ROUTES_KEY}`: {e}"))
    })?;
    routes.validate().map_err(|refused| {
        let lines: Vec<String> = refused.iter().map(ToString::to_string).collect();
        SettingsError::CorruptRow(format!(
            "settings `{PHONE_LINK_ROUTES_KEY}`: {}",
            lines.join("; ")
        ))
    })?;
    Ok(routes)
}

/// The shipped row, parsed.
///
/// # Errors
/// [`SettingsError::CorruptRow`] when the shipped seed does not parse.
pub fn shipped_phone_link_routes() -> Result<PhoneLinkRoutes, SettingsError> {
    parse(serde_json::from_str(SEED_ROUTES)?)
}

/// Why a write was refused.
#[derive(Debug, thiserror::Error)]
pub enum RoutesError {
    #[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<InvalidRoutes>),
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

impl SettingsDb {
    /// Writes the shipped row unless it was seeded before, so an edit survives
    /// every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_phone_link_routes(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_phone_link_routes()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: PHONE_LINK_ROUTES_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(PHONE_LINK_ROUTES_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The row; `None` when it is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or fails
    /// [`PhoneLinkRoutes::validate`]; driver failures otherwise.
    pub async fn phone_link_routes(&self) -> Result<Option<PhoneLinkRoutes>, SettingsError> {
        self.setting_get(PHONE_LINK_ROUTES_KEY)
            .await?
            .map(|entry| parse(entry.value))
            .transpose()
    }

    /// Replaces the row; a refused row writes nothing.
    ///
    /// # Errors
    /// [`RoutesError::Invalid`] naming every problem; driver failures otherwise.
    pub async fn phone_link_routes_set(&self, routes: &PhoneLinkRoutes) -> Result<(), RoutesError> {
        routes.validate().map_err(RoutesError::Invalid)?;
        self.setting_set(
            PHONE_LINK_ROUTES_KEY,
            &serde_json::to_value(routes).map_err(SettingsError::from)?,
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_row_offers_home_wifi_first_then_tailscale() {
        assert_eq!(
            shipped_phone_link_routes().expect("parses"),
            PhoneLinkRoutes {
                next: vec![Route::Lan, Route::Tailscale],
                devices: BTreeMap::new(),
            }
        );
    }

    #[tokio::test]
    async fn the_seed_lands_once_and_an_edit_survives_a_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let absent = db.phone_link_routes().await.expect("read");
        let seeded = db.seed_default_phone_link_routes().await.expect("seed");
        let mut edited = shipped_phone_link_routes().expect("parses");
        edited.next = vec![Route::Tailscale];
        edited.devices.insert("d1".into(), vec![Route::Lan]);
        db.phone_link_routes_set(&edited).await.expect("edit");
        let reseeded = db.seed_default_phone_link_routes().await.expect("reseed");
        assert_eq!(
            (
                absent,
                seeded,
                reseeded,
                db.phone_link_routes().await.expect("read")
            ),
            (None, 1, 0, Some(edited))
        );
    }

    #[tokio::test]
    async fn an_empty_or_repeated_list_is_refused_on_write_and_on_read() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut bad = shipped_phone_link_routes().expect("parses");
        bad.next = vec![];
        bad.devices
            .insert("d1".into(), vec![Route::Lan, Route::Lan]);
        let refused = db.phone_link_routes_set(&bad).await;
        assert!(
            matches!(&refused, Err(RoutesError::Invalid(v)) if v.len() == 2),
            "{refused:?}"
        );
        assert_eq!(db.phone_link_routes().await.expect("read"), None);
        for row in [
            serde_json::json!({"next": [], "devices": {}}),
            serde_json::json!({"next": ["wifi"], "devices": {}}),
            serde_json::json!({"next": ["lan"]}),
            serde_json::json!({"next": ["lan"], "devices": {}, "extra": 1}),
        ] {
            db.setting_set(PHONE_LINK_ROUTES_KEY, &row)
                .await
                .expect("raw write");
            assert!(
                matches!(db.phone_link_routes().await, Err(SettingsError::CorruptRow(m)) if m.contains(PHONE_LINK_ROUTES_KEY)),
                "{row}"
            );
        }
    }

    /// The next pairing's routes count only while its code is on screen: with no device and no
    /// code shown, nothing is wanted at all.
    #[test]
    fn a_device_without_a_row_takes_the_next_pairings_routes_and_wanted_is_their_union() {
        let routes = PhoneLinkRoutes {
            next: vec![Route::Lan],
            devices: BTreeMap::from([("old".to_owned(), vec![Route::Tailscale])]),
        };
        assert_eq!(
            (
                routes.of("old"),
                routes.of("unlisted"),
                routes.wanted(["old", "unlisted"], false),
                routes.wanted(["old"], true),
                routes.wanted(["old"], false),
                routes.wanted([], true),
                routes.wanted([], false),
            ),
            (
                &[Route::Tailscale][..],
                &[Route::Lan][..],
                vec![Route::Tailscale, Route::Lan],
                vec![Route::Lan, Route::Tailscale],
                vec![Route::Tailscale],
                vec![Route::Lan],
                vec![],
            )
        );
    }
}

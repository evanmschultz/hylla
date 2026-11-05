//! Where the desktop app's views sit, as one `settings` row ([`WORKBENCH_KEY`]).
//!
//! View ids stay OPEN strings: which views exist is the app's registry, and a
//! compiled list here would be policy the user cannot change. This type owns
//! only the shape and the invariants every writer must hold, so the desktop
//! app and the devserver refuse the same layouts.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`WorkbenchLayout`].
pub const WORKBENCH_KEY: &str = "ui.workbench";

/// The one shape this build reads and writes.
pub const WORKBENCH_VERSION: u32 = 1;

/// Longer than any view id a registry would mint; bounds what a bad writer
/// can store in a row every launch reads.
const MAX_ID_CHARS: usize = 128;

/// A size a window could hold, in px for a sidebar or percent for a main view.
const MAX_SIZE: f64 = 100_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkbenchSide {
    Left,
    Right,
}

/// View ids per place, in screen order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbenchRegions {
    /// Rail order of the primary sidebar.
    pub primary: Vec<String>,
    /// Rail order of the secondary sidebar.
    pub secondary: Vec<String>,
    /// Views open in the main area, left to right. A sidebar view listed here
    /// runs here, and its sidebar shows only a way back to it.
    pub main: Vec<String>,
}

/// The showing view per sidebar; `None` is folded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbenchActive {
    pub primary: Option<String>,
    pub secondary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkbenchLayout {
    pub version: u32,
    /// The side the primary sidebar sits on; the secondary takes the other.
    pub primary_side: WorkbenchSide,
    pub regions: WorkbenchRegions,
    pub active: WorkbenchActive,
    /// The view the person last chose per sidebar, kept while it is folded so
    /// unfolding it, in this session or after a relaunch, shows that view again.
    pub chosen: WorkbenchActive,
    /// Main-area views folded to their edge. Always a subset of `regions.main`.
    pub minimized: Vec<String>,
    /// Sizes the user chose, by name: sidebar widths in px, and panel and box
    /// sizes in px under the app's own keys. Keys are open strings, as view ids are.
    pub sizes: BTreeMap<String, f64>,
}

/// Why a layout was refused. Each names the field and the offending id.
#[derive(Debug, Clone, PartialEq)]
pub enum InvalidWorkbench {
    Version {
        found: u32,
    },
    EmptyId {
        field: &'static str,
    },
    IdTooLong {
        field: &'static str,
        id: String,
    },
    Repeated {
        field: &'static str,
        id: String,
    },
    /// One view in both sidebars would have two rail buttons.
    InBothSidebars {
        id: String,
    },
    ActiveNotInSidebar {
        field: &'static str,
        id: String,
    },
    MinimizedNotInMain {
        id: String,
    },
    EmptySizeKey,
    Size {
        key: String,
        value: f64,
    },
}

impl fmt::Display for InvalidWorkbench {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version { found } => write!(
                f,
                "version: {found} is not a layout this Hylla reads (it reads {WORKBENCH_VERSION})"
            ),
            Self::EmptyId { field } => write!(f, "{field}: a view id is empty"),
            Self::IdTooLong { field, id } => write!(
                f,
                "{field}: view id {:?}… is over {MAX_ID_CHARS} characters",
                id.chars().take(32).collect::<String>()
            ),
            Self::Repeated { field, id } => write!(f, "{field}: {id:?} is listed twice"),
            Self::InBothSidebars { id } => write!(f, "regions: {id:?} is in both sidebars"),
            Self::ActiveNotInSidebar { field, id } => {
                write!(f, "{field}: {id:?} is not in that sidebar")
            }
            Self::MinimizedNotInMain { id } => {
                write!(f, "minimized: {id:?} is not open in the main area")
            }
            Self::EmptySizeKey => write!(f, "sizes: a key is empty"),
            Self::Size { key, value } => {
                write!(f, "sizes: {key:?} is {value}, outside 0..={MAX_SIZE}")
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WorkbenchError {
    /// Nothing was written.
    #[error("{}", join(.0))]
    Invalid(Vec<InvalidWorkbench>),
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

fn join(all: &[InvalidWorkbench]) -> String {
    all.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn check_ids<'a>(
    field: &'static str,
    ids: impl IntoIterator<Item = &'a String>,
    out: &mut Vec<InvalidWorkbench>,
) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.is_empty() {
            out.push(InvalidWorkbench::EmptyId { field });
        } else if id.chars().count() > MAX_ID_CHARS {
            out.push(InvalidWorkbench::IdTooLong {
                field,
                id: id.clone(),
            });
        } else if !seen.insert(id.as_str()) {
            out.push(InvalidWorkbench::Repeated {
                field,
                id: id.clone(),
            });
        }
    }
    seen
}

impl WorkbenchLayout {
    /// Every refusal at once, so a writer fixes them in one pass.
    ///
    /// # Errors
    /// Each broken invariant, named.
    pub fn validate(&self) -> Result<(), Vec<InvalidWorkbench>> {
        let mut out = Vec::new();
        if self.version != WORKBENCH_VERSION {
            out.push(InvalidWorkbench::Version {
                found: self.version,
            });
        }
        let primary = check_ids("regions.primary", &self.regions.primary, &mut out);
        let secondary = check_ids("regions.secondary", &self.regions.secondary, &mut out);
        let main = check_ids("regions.main", &self.regions.main, &mut out);
        check_ids("minimized", &self.minimized, &mut out);

        let mut both: Vec<&&str> = primary.intersection(&secondary).collect();
        both.sort();
        out.extend(both.into_iter().map(|id| InvalidWorkbench::InBothSidebars {
            id: (*id).to_owned(),
        }));
        for (field, active, members) in [
            ("active.primary", &self.active.primary, &primary),
            ("active.secondary", &self.active.secondary, &secondary),
            ("chosen.primary", &self.chosen.primary, &primary),
            ("chosen.secondary", &self.chosen.secondary, &secondary),
        ] {
            if let Some(id) = active
                && !members.contains(id.as_str())
            {
                out.push(InvalidWorkbench::ActiveNotInSidebar {
                    field,
                    id: id.clone(),
                });
            }
        }
        for id in &self.minimized {
            if !id.is_empty() && !main.contains(id.as_str()) {
                out.push(InvalidWorkbench::MinimizedNotInMain { id: id.clone() });
            }
        }
        for (key, &value) in &self.sizes {
            if key.is_empty() {
                out.push(InvalidWorkbench::EmptySizeKey);
            }
            if !(0.0..=MAX_SIZE).contains(&value) {
                out.push(InvalidWorkbench::Size {
                    key: key.clone(),
                    value,
                });
            }
        }
        if out.is_empty() { Ok(()) } else { Err(out) }
    }
}

impl SettingsDb {
    /// The saved layout; `None` when nothing has been saved, so the app's
    /// shipped default applies.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a valid
    /// [`WorkbenchLayout`]; driver failures otherwise.
    pub async fn workbench(&self) -> Result<Option<WorkbenchLayout>, SettingsError> {
        let Some(entry) = self.setting_get(WORKBENCH_KEY).await? else {
            return Ok(None);
        };
        let layout: WorkbenchLayout = serde_json::from_value(entry.value)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{WORKBENCH_KEY}`: {e}")))?;
        layout.validate().map_err(|all| {
            SettingsError::CorruptRow(format!("settings `{WORKBENCH_KEY}`: {}", join(&all)))
        })?;
        Ok(Some(layout))
    }

    /// Saves the layout whole, replacing any earlier one. Refused whole, with
    /// nothing written, when [`WorkbenchLayout::validate`] refuses.
    ///
    /// # Errors
    /// [`WorkbenchError::Invalid`] naming every refusal; driver failures otherwise.
    pub async fn workbench_set(&self, layout: &WorkbenchLayout) -> Result<(), WorkbenchError> {
        layout.validate().map_err(WorkbenchError::Invalid)?;
        let value = serde_json::to_value(layout).map_err(SettingsError::from)?;
        self.setting_set(WORKBENCH_KEY, &value).await?;
        Ok(())
    }

    /// Forgets the saved layout; `true` when there was one.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn workbench_reset(&self) -> Result<bool, SettingsError> {
        self.setting_delete(WORKBENCH_KEY).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn layout() -> WorkbenchLayout {
        serde_json::from_value(json!({
            "version": 1,
            "primarySide": "left",
            "regions": {
                "primary": ["explorer", "source-control"],
                "secondary": ["graph", "board"],
                "main": ["terminal", "board"]
            },
            "active": { "primary": "explorer", "secondary": null },
            "chosen": { "primary": "explorer", "secondary": "board" },
            "minimized": ["board"],
            "sizes": { "primary": 260.0, "secondary": 300.0 }
        }))
        .expect("the wire shape parses")
    }

    /// A folded sidebar keeps the view the person last chose in it, so a
    /// relaunch unfolds it to that view rather than the first in its rail.
    #[tokio::test]
    async fn a_folded_sidebars_chosen_view_survives_a_save() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.workbench_set(&layout()).await.unwrap();
        let read = db.workbench().await.unwrap().expect("saved");
        assert_eq!(read.active.secondary, None, "the sidebar is folded");
        assert_eq!(read.chosen.secondary.as_deref(), Some("board"));
    }

    /// A chosen view its sidebar no longer holds is refused, as an active one is.
    #[test]
    fn a_chosen_view_outside_its_sidebar_is_refused() {
        let mut l = layout();
        l.chosen.secondary = Some("explorer".into());
        assert_eq!(
            l.validate(),
            Err(vec![InvalidWorkbench::ActiveNotInSidebar {
                field: "chosen.secondary",
                id: "explorer".into()
            }])
        );
    }

    /// A row saved before `chosen` existed reads cleanly after the upgrade,
    /// taking each sidebar's showing view as its choice; a row that holds its
    /// own choice keeps it.
    #[tokio::test]
    async fn a_row_from_before_chosen_gains_the_showing_views() {
        let mut older = serde_json::to_value(layout()).unwrap();
        older.as_object_mut().unwrap().remove("chosen");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        async fn rewind(db: &SettingsDb) -> Result<(), SettingsError> {
            db.conn()
                .execute_batch(&format!(
                    "PRAGMA user_version = {}",
                    crate::migrate::WORKBENCH_CHOSEN_STEP - 1
                ))
                .await?;
            Ok(())
        }
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.setting_set(WORKBENCH_KEY, &older).await.unwrap();
        rewind(&db).await.expect("the file predates the step");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        let read = db.workbench().await.expect("reads cleanly").expect("kept");
        assert_eq!(
            read.chosen,
            WorkbenchActive {
                primary: Some("explorer".into()),
                secondary: None,
            }
        );

        db.workbench_set(&layout()).await.unwrap();
        crate::migrate::before_command_step(db.conn())
            .await
            .expect("legacy schema");
        rewind(&db).await.expect("rewind");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(db.workbench().await.unwrap(), Some(layout()));
    }

    #[tokio::test]
    async fn a_saved_layout_reads_back_whole_and_reset_forgets_it() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        assert_eq!(db.workbench().await.unwrap(), None);

        db.workbench_set(&layout()).await.unwrap();
        assert_eq!(db.workbench().await.unwrap(), Some(layout()));

        assert!(db.workbench_reset().await.unwrap());
        assert_eq!(db.workbench().await.unwrap(), None);
        assert!(!db.workbench_reset().await.unwrap());
    }

    #[tokio::test]
    async fn a_refused_layout_writes_nothing_and_names_every_fault() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.workbench_set(&layout()).await.unwrap();

        let mut bad = layout();
        bad.version = 2;
        bad.regions.primary.push("graph".into());
        bad.regions.main.push("terminal".into());
        bad.active.primary = Some("board".into());
        bad.minimized = vec!["graph".into()];
        bad.sizes.insert("secondary".into(), -1.0);
        bad.regions.secondary.push(String::new());

        let Err(WorkbenchError::Invalid(all)) = db.workbench_set(&bad).await else {
            panic!("an invalid layout must be refused");
        };
        assert_eq!(
            all,
            vec![
                InvalidWorkbench::Version { found: 2 },
                InvalidWorkbench::EmptyId {
                    field: "regions.secondary"
                },
                InvalidWorkbench::Repeated {
                    field: "regions.main",
                    id: "terminal".into()
                },
                InvalidWorkbench::InBothSidebars { id: "graph".into() },
                InvalidWorkbench::ActiveNotInSidebar {
                    field: "active.primary",
                    id: "board".into()
                },
                InvalidWorkbench::MinimizedNotInMain { id: "graph".into() },
                InvalidWorkbench::Size {
                    key: "secondary".into(),
                    value: -1.0
                },
            ]
        );
        assert_eq!(
            db.workbench().await.unwrap(),
            Some(layout()),
            "nothing written"
        );
    }

    #[tokio::test]
    async fn a_row_written_around_the_type_reads_as_corrupt_not_as_absent() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.setting_set(WORKBENCH_KEY, &json!({ "version": 1 }))
            .await
            .unwrap();
        assert!(matches!(
            db.workbench().await,
            Err(SettingsError::CorruptRow(msg)) if msg.contains(WORKBENCH_KEY)
        ));

        let mut dup = serde_json::to_value(layout()).unwrap();
        dup["regions"]["main"] = json!(["terminal", "terminal"]);
        db.setting_set(WORKBENCH_KEY, &dup).await.unwrap();
        assert!(matches!(
            db.workbench().await,
            Err(SettingsError::CorruptRow(msg)) if msg.contains("listed twice")
        ));
    }

    #[test]
    fn an_unknown_field_is_refused_at_the_parse_boundary() {
        let mut value = serde_json::to_value(layout()).unwrap();
        value["maximized"] = json!(["board"]);
        assert!(serde_json::from_value::<WorkbenchLayout>(value).is_err());
    }

    #[test]
    fn view_ids_are_open_strings() {
        let mut l = layout();
        l.regions.secondary.push("someone-elses-applet".into());
        assert_eq!(l.validate(), Ok(()));
    }
}

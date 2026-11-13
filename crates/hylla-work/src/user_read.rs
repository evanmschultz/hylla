//! User actions are distinct from delivery receipts, so an agent ack cannot clear a bubble.

use crate::{Author, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use hylla_model::NodeId;
use serde::{Deserialize, Serialize};

/// An identity resolved by the host from the desktop or paired connection.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ReadDevice(String);

impl ReadDevice {
    /// # Errors
    /// An identity outside the host-issued 32-hex format.
    pub fn new(id: impl Into<String>) -> Result<Self, crate::WorkError> {
        let id = id.into();
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(crate::WorkError::BadUserRead {
                reason: "a device identity must contain exactly 32 hexadecimal characters"
                    .to_owned(),
            });
        }
        Ok(Self(id.to_ascii_lowercase()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ReadDevice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::new(id).map_err(serde::de::Error::custom)
    }
}

/// Dismissing an item also reads it; reading it does not dismiss it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserReadAction {
    Read,
    Dismiss,
}

/// One immutable action on one exact target from one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserReadRecord {
    pub device: ReadDevice,
    pub action: UserReadAction,
    pub at: String,
}

impl UserReadAction {
    fn token(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Dismiss => "dismiss",
        }
    }
}

impl WorkGraph {
    /// Records only the exact target the user saw; retries preserve the first action.
    ///
    /// # Errors
    /// An invalid target, malformed action or storage failure.
    pub async fn record_user_read(
        &self,
        target: &NodeId,
        device: &ReadDevice,
        action: UserReadAction,
        person: &Author,
    ) -> Result<WorkNode, WorkError> {
        if !person.is_developer() {
            return Err(WorkError::BadUserRead {
                reason: "only the person can record a user read".to_owned(),
            });
        }
        if self.is_compact_notice(target) {
            return Err(WorkError::BadUserRead {
                reason: "a notice on a Compact board keeps its read mark on its row".to_owned(),
            });
        }
        let kind = self.read_node(target).await?.kind;
        if !WorkEdgeKind::ReadOf.admits(WorkNodeKind::UserRead, kind) {
            return Err(WorkError::IllegalEdge {
                edge: WorkEdgeKind::ReadOf,
                from: WorkNodeKind::UserRead,
                to: kind,
            });
        }
        let part = |value: &str| {
            value
                .replace('%', "%25")
                .replace('/', "%2F")
                .replace('.', "%2E")
        };
        let key = format!(
            "{}.{}.{}",
            part(target.as_str()),
            part(device.as_str()),
            action.token()
        );
        let id = self.id_for(WorkNodeKind::UserRead, &key)?;
        let mut fresh = WorkNode::fresh(
            id,
            WorkNodeKind::UserRead,
            person.clone(),
            action.token().to_owned(),
        );
        fresh.user_read = Some(UserReadRecord {
            device: device.clone(),
            action,
            at: crate::now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
        });
        match self
            .insert(fresh, &key, &[(WorkEdgeKind::ReadOf, target.clone())])
            .await
        {
            Ok(node) => Ok(node),
            Err(WorkError::AlreadyExists { id }) => self.read_node(&id).await,
            Err(error) => Err(error),
        }
    }
}

/// The projection for one device, without changing the target's content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserReadState {
    pub read: bool,
    pub dismissed: bool,
}

impl crate::WorkHead {
    /// Projects only user actions; agent delivery receipts cannot affect it.
    ///
    /// # Errors
    /// A missing or malformed user-read source.
    pub fn user_read_state(
        &self,
        target: &NodeId,
        device: &ReadDevice,
        sync: bool,
    ) -> Result<UserReadState, WorkError> {
        let mut state = UserReadState::default();
        for id in self.sources_into(target, WorkEdgeKind::ReadOf) {
            let node = self.node(&id)?;
            let record = node.user_read.ok_or_else(|| WorkError::BadUserRead {
                reason: "a read_of source carries no typed action".to_owned(),
            })?;
            if sync || record.device == *device {
                state.read = true;
                state.dismissed |= record.action == UserReadAction::Dismiss;
            }
        }
        Ok(state)
    }
}

impl UserReadRecord {
    pub(crate) fn check(&self) -> Result<(), crate::WorkError> {
        ReadDevice::new(self.device.0.clone())?;
        if !crate::is_rfc3339(&self.at) {
            return Err(crate::WorkError::BadUserRead {
                reason: "the action time is not RFC 3339".to_owned(),
            });
        }
        Ok(())
    }
}

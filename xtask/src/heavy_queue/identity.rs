//! Who a request comes from. A lane is known by its own checkout: the service proves that the
//! checkout is a worktree git lists for this repository, and that folder's name is the lane, with
//! no credential and no grant. Every run of a lane must build into the lane's own build folder. A
//! holder name, a same-user socket peer or a board entry id proves nothing: any process of the
//! service's user can name any of them, and any such process that names a lane's checkout is that
//! lane. An operator is known by a credential: a trusted [`Issuer`] binds it to the session it was
//! issued to and the operator that session is, and the service asks it about every operator
//! request.
//!
//! The production issuer is the file issuer (`file_issuer`), which `heavy serve` makes for the
//! config's operators. Tests bring their own issuer, outside the shipping library.
//!
//! A credential may be bound to a grant ([`GrantRef`]): the assignment, its generation and the
//! declared job the session was given. A grant can be withdrawn after a run is queued, so the
//! service asks a [`GrantCheck`] before the run's slot is taken, after its facts read. A run keeps the grant it was
//! submitted under, and the service shows the run only to a principal whose grant has the same
//! authority ([`grants_match`]).

use std::fmt;

use serde::{Deserialize, Serialize};

/// An opaque credential a requester presents with each request. It never goes to the audit log,
/// the store or a debug line.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Credential(String);

impl Credential {
    /// Wraps text a client was handed, to present it. It grants nothing: only an issuer decides
    /// whom a credential names.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The credential's text, for the one place that sends it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential(<redacted>)")
    }
}

/// What a credential was granted for: one assignment of one session, at one generation, for one
/// declared job. It holds no secret: a run's stored meta keeps the grant it was submitted under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantRef {
    pub assignment_id: String,
    pub assignee: String,
    /// Changes only when the assignment is given to another session.
    pub generation: u64,
    /// The declared job's name.
    pub job: String,
    /// The board card the run's notices are written on.
    pub card: String,
}

impl GrantRef {
    /// Whether `other` carries the same authority: the same assignment, given to the same
    /// assignee, at the same generation. The job and the card say what the grant is for and
    /// where its notices go, not who may act.
    pub fn same_authority(&self, other: &GrantRef) -> bool {
        self.assignment_id == other.assignment_id
            && self.assignee == other.assignee
            && self.generation == other.generation
    }
}

/// Whether a run stored under `stored` may be shown to a principal presenting `presented`: both
/// carry no grant, or both carry the same authority ([`GrantRef::same_authority`]).
pub fn grants_match(stored: Option<&GrantRef>, presented: Option<&GrantRef>) -> bool {
    match (stored, presented) {
        (None, None) => true,
        (Some(stored), Some(presented)) => stored.same_authority(presented),
        _ => false,
    }
}

/// Who asks: the session a credential was issued to, or a lane known by its own checkout
/// ([`super::service`]); the holder; and the grant, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub session_id: String,
    pub holder: String,
    /// `None` for a lane, and when the in-process fixture issuer or a test binds no grant; the
    /// service then asks no [`GrantCheck`].
    pub grant: Option<GrantRef>,
}

/// Why an issuer did not accept a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "credential refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// Says who presented a credential. Only an issuer the service trusts may answer.
pub trait Issuer: Send + Sync {
    fn verify(&self, credential: &Credential) -> Result<Principal, Refused>;
}

/// Says whether a grant still holds now for the session it was issued to. The service asks it
/// with its lock let go, after the queued run's facts read and before the run's slot is taken; a
/// withdrawal after the answer is not seen. It must return in bounded time: a check that hangs
/// stops all admission and the scheduler's join at shutdown.
pub trait GrantCheck: Send + Sync {
    fn holds(&self, session_id: &str, grant: &GrantRef) -> Result<(), Refused>;
}

/// An issuer for this crate's own tests: random opaque credentials kept in memory; one it never
/// issued or has revoked is refused. It exists only in test builds.
#[cfg(test)]
pub(crate) mod testing {
    use std::collections::HashMap;
    use std::io;
    use std::sync::Mutex;

    use super::{Credential, GrantRef, Issuer, Principal, Refused};
    use crate::heavy_queue::store::random_hex;

    #[derive(Default)]
    pub(crate) struct TestIssuer {
        table: Mutex<HashMap<String, Issued>>,
    }

    struct Issued {
        principal: Principal,
        revoked: bool,
    }

    impl TestIssuer {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        /// A new credential for `session_id`, assigned `holder`, bound to no grant.
        pub(crate) fn issue(&self, session_id: &str, holder: &str) -> io::Result<Credential> {
            self.issue_for(session_id, holder, None)
        }

        /// A new credential for `session_id`, assigned `holder`, bound to `grant`. Only the
        /// macOS-only service tests use it.
        #[cfg(target_os = "macos")]
        pub(crate) fn issue_granted(
            &self,
            session_id: &str,
            holder: &str,
            grant: GrantRef,
        ) -> io::Result<Credential> {
            self.issue_for(session_id, holder, Some(grant))
        }

        fn issue_for(
            &self,
            session_id: &str,
            holder: &str,
            grant: Option<GrantRef>,
        ) -> io::Result<Credential> {
            let token = random_hex(32)?;
            let principal = Principal {
                session_id: session_id.to_string(),
                holder: holder.to_string(),
                grant,
            };
            self.table.lock().unwrap_or_else(|e| e.into_inner()).insert(
                token.clone(),
                Issued {
                    principal,
                    revoked: false,
                },
            );
            Ok(Credential(token))
        }

        /// Refuses `credential` from now on.
        pub(crate) fn revoke(&self, credential: &Credential) {
            if let Some(issued) = self
                .table
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&credential.0)
            {
                issued.revoked = true;
            }
        }

        /// Binds `credential` to `grant` from now on, as the issuer does when the session's
        /// assignment moves to another generation. Only the macOS-only service tests use it.
        #[cfg(target_os = "macos")]
        pub(crate) fn rebind(&self, credential: &Credential, grant: GrantRef) {
            if let Some(issued) = self
                .table
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&credential.0)
            {
                issued.principal.grant = Some(grant);
            }
        }
    }

    impl Issuer for TestIssuer {
        fn verify(&self, credential: &Credential) -> Result<Principal, Refused> {
            let table = self.table.lock().unwrap_or_else(|e| e.into_inner());
            match table.get(&credential.0) {
                None => Err(Refused("the issuer never issued it".into())),
                Some(issued) if issued.revoked => Err(Refused("it is revoked".into())),
                Some(issued) => Ok(issued.principal.clone()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestIssuer;
    use super::*;

    #[test]
    fn an_issued_credential_names_its_session_and_holder() {
        let issuer = TestIssuer::new();
        let credential = issuer.issue("s1", "ada").unwrap();
        assert_eq!(
            issuer.verify(&credential).unwrap(),
            Principal {
                session_id: "s1".into(),
                holder: "ada".into(),
                grant: None,
            }
        );
    }

    #[test]
    fn two_credentials_for_one_holder_name_their_own_sessions() {
        let issuer = TestIssuer::new();
        let first = issuer.issue("s1", "ada").unwrap();
        let second = issuer.issue("s2", "ada").unwrap();
        assert_ne!(first, second);
        assert_eq!(issuer.verify(&second).unwrap().session_id, "s2");
    }

    #[test]
    fn an_unknown_or_revoked_credential_is_refused() {
        let issuer = TestIssuer::new();
        let unknown = issuer.verify(&Credential::new("made-up")).unwrap_err();
        assert!(unknown.to_string().contains("never issued"), "{unknown}");
        let credential = issuer.issue("s1", "ada").unwrap();
        issuer.revoke(&credential);
        let revoked = issuer.verify(&credential).unwrap_err();
        assert!(revoked.to_string().contains("revoked"), "{revoked}");
    }

    fn grant(generation: u64) -> GrantRef {
        GrantRef {
            assignment_id: "a1".into(),
            assignee: "s1".into(),
            generation,
            job: "check".into(),
            card: "card-a1".into(),
        }
    }

    #[test]
    fn a_grant_matches_only_the_same_assignment_assignee_and_generation() {
        let first = grant(1);
        let mut other_job = first.clone();
        other_job.job = "test".into();
        other_job.card = "card-other".into();
        assert!(grants_match(Some(&first), Some(&other_job)));
        assert!(grants_match(None, None));
        assert!(!grants_match(Some(&first), Some(&grant(2))));
        let mut other_assignment = first.clone();
        other_assignment.assignment_id = "a2".into();
        assert!(!grants_match(Some(&first), Some(&other_assignment)));
        let mut other_assignee = first.clone();
        other_assignee.assignee = "s2".into();
        assert!(!grants_match(Some(&first), Some(&other_assignee)));
        assert!(!grants_match(Some(&first), None));
        assert!(!grants_match(None, Some(&first)));
    }

    #[test]
    fn a_credential_never_shows_in_a_debug_line() {
        let issuer = TestIssuer::new();
        let credential = issuer.issue("s1", "ada").unwrap();
        let shown = format!("{credential:?}");
        assert!(!shown.contains(credential.expose()), "{shown}");
    }
}

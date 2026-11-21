//! Who a request comes from. A holder name, a same-user socket peer, a working folder or a board
//! entry id proves nothing: any process of the service's user can name any of them. A trusted
//! [`Issuer`] binds a credential to the session it was issued to and the holder that session is
//! assigned, and the service asks it about every request that touches a run or its notices.
//!
//! This build has no production issuer, so `heavy serve` refuses to start and no live service
//! exists to ask. Nothing public here mints a credential an issuer accepts: tests bring their own
//! issuer, outside the shipping library. The one issuer the library holds is private to
//! `heavy serve-fixture` (`demo`): it accepts only the one credential it minted in memory for its
//! own in-process requester, and its service has no socket, so no other process can present it.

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

/// The session a credential was issued to, and the holder that session is assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub session_id: String,
    pub holder: String,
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

/// An issuer for this crate's own tests: random opaque credentials kept in memory; one it never
/// issued or has revoked is refused. It exists only in test builds.
#[cfg(test)]
pub(crate) mod testing {
    use std::collections::HashMap;
    use std::io;
    use std::sync::Mutex;

    use super::{Credential, Issuer, Principal, Refused};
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

        /// A new credential for `session_id`, assigned `holder`.
        pub(crate) fn issue(&self, session_id: &str, holder: &str) -> io::Result<Credential> {
            let token = random_hex(32)?;
            let principal = Principal {
                session_id: session_id.to_string(),
                holder: holder.to_string(),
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

    #[test]
    fn a_credential_never_shows_in_a_debug_line() {
        let issuer = TestIssuer::new();
        let credential = issuer.issue("s1", "ada").unwrap();
        let shown = format!("{credential:?}");
        assert!(!shown.contains(credential.expose()), "{shown}");
    }
}

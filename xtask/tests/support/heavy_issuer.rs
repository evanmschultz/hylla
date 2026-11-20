//! An issuer for the heavy queue's integration tests. It lives here, outside the shipping library,
//! so nothing a build ships can mint a credential a service accepts.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::sync::Mutex;

use xtask::heavy_queue::identity::{Credential, Issuer, Principal, Refused};

/// Issues random opaque credentials, keeps them in memory, and refuses one it never issued or has
/// revoked.
#[derive(Default)]
pub struct TestIssuer {
    table: Mutex<HashMap<String, Issued>>,
}

struct Issued {
    principal: Principal,
    revoked: bool,
}

impl TestIssuer {
    pub fn new() -> Self {
        Self::default()
    }

    /// A new credential for `session_id`, assigned `holder`.
    pub fn issue(&self, session_id: &str, holder: &str) -> io::Result<Credential> {
        let mut bytes = [0u8; 32];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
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
        Ok(Credential::new(token))
    }

    /// Refuses `credential` from now on.
    pub fn revoke(&self, credential: &Credential) {
        if let Some(issued) = self
            .table
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(credential.expose())
        {
            issued.revoked = true;
        }
    }
}

impl Issuer for TestIssuer {
    fn verify(&self, credential: &Credential) -> Result<Principal, Refused> {
        let table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        match table.get(credential.expose()) {
            None => Err(Refused("the issuer never issued it".into())),
            Some(issued) if issued.revoked => Err(Refused("it is revoked".into())),
            Some(issued) => Ok(issued.principal.clone()),
        }
    }
}

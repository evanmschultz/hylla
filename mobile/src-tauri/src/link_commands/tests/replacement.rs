use super::*;
use crate::link_identity::{load, ALT_ACCOUNT};
use std::sync::atomic::AtomicUsize;

const POLICY: AccessPolicy = AccessPolicy::UserPresence;
const PUBLIC: AccessPolicy = AccessPolicy::DeviceUnlocked;

#[derive(Clone, Copy, Debug)]
enum Reply {
    Allow,
    Decline,
    Offline,
    Cancel,
    Timeout,
    Disconnect,
}

struct Owner<'a> {
    reply: Reply,
    offered: &'a mut Option<[u8; KEY_LEN]>,
    pin: PinnedDesktop,
    at: Moment,
    disk: &'a MemoryStore,
    old: &'a StaticKeypair,
}

impl Enrollment for Owner<'_> {
    async fn enroll(
        self,
        device: &StaticKeypair,
        _: &mut Receiver<()>,
    ) -> Result<Answer, LinkCommandError> {
        assert_ne!(device.public(), self.old.public());
        assert!(self.disk.get(ALT_ACCOUNT).as_deref() == Some(self.old.private().as_slice()));
        assert_eq!(self.disk.policy("device-static-pending"), Some(POLICY));
        *self.offered = Some(*device.public());
        let answer = match self.reply {
            Reply::Allow => Some(Ok(())),
            Reply::Decline => Some(Err(ClientError::Rejected {
                code: 4009,
                reason: "declined".into(),
            })),
            Reply::Offline => {
                return Err(LinkCommandError::Client(ClientError::Unreachable(vec![])))
            }
            Reply::Cancel => return Err(LinkCommandError::Cancelled),
            Reply::Timeout => None,
            Reply::Disconnect => Some(Err(ClientError::Disconnected)),
        };
        Ok((self.pin, self.at, answer))
    }
}

struct Mark;
impl RemovalMark for Mark {
    fn clear_and_save(&self) -> Result<(), LinkCommandError> {
        panic!("old mark cleared before promotion")
    }
}

// Stop before any one Keychain operation. A kill unwinds the entire command;
// a refusal returns through its normal error path. Neither trips on restart.
struct Fault {
    disk: Arc<MemoryStore>,
    at: usize,
    step: AtomicUsize,
    kill: bool,
}
impl Fault {
    fn step(&self) -> Result<(), IdentityError> {
        if self.step.fetch_add(1, Ordering::SeqCst) == self.at {
            if self.kill {
                std::panic::panic_any(link_identity::Crash);
            }
            return Err(IdentityError::Keychain { status: -25308 });
        }
        Ok(())
    }
}
impl SecretStore for Fault {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.step()?;
        self.disk.read(name)
    }
    fn read_unprotected(&self, name: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.step()?;
        self.disk.read_unprotected(name)
    }
    fn write(&self, name: &str, bytes: &[u8], policy: AccessPolicy) -> Result<(), IdentityError> {
        self.step()?;
        if matches!(name, "pair-promote" | "desktop-pending") {
            assert_eq!(policy, PUBLIC);
        }
        self.disk.write(name, bytes, policy)
    }
    fn delete(&self, name: &str) -> Result<(), IdentityError> {
        self.step()?;
        self.disk.delete(name)
    }
}

fn pin(port: u16) -> PinnedDesktop {
    PinnedDesktop {
        addr: ([10, 0, 0, 1], port).into(),
        also: vec![],
        public: *StaticKeypair::generate().unwrap().public(),
        handshake_timeout: Duration::from_secs(5),
    }
}

fn row(reply: Reply, at: usize, kill: bool, camera: bool) -> usize {
    let disk = Arc::new(MemoryStore::default());
    let old = StaticKeypair::generate().unwrap();
    let before = pin(4500);
    let after = pin(4501);
    let new_pin = encode_pin(&after).unwrap();
    disk.write(link_identity::PROTECTION_ACCOUNT, POLICY.record(), PUBLIC)
        .unwrap();
    disk.write(ALT_ACCOUNT, old.private(), POLICY).unwrap();
    disk.write(PIN_ACCOUNT, &encode_pin(&before).unwrap(), PUBLIC)
        .unwrap();
    let fault = Arc::new(Fault {
        disk: disk.clone(),
        at,
        step: AtomicUsize::new(0),
        kill,
    });
    let mut offered = None;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        block_on(async {
            let lock = shipped_lock();
            lock.unlock(disk.clone()).await.unwrap();
            let secrets = Secrets::new(fault.clone());
            let input = if camera {
                PairInput::Opened {
                    handle: "offer".into(),
                }
            } else {
                PairInput::Scan(String::new())
            };
            let moment = Moment::new(std::time::SystemTime::UNIX_EPOCH, Instant::now());
            let owner = Owner {
                reply,
                offered: &mut offered,
                pin: after,
                at: moment,
                disk: &disk,
                old: &old,
            };
            let paired = pair_with(
                &secrets,
                &lock,
                &LinkSession::default(),
                &input,
                &Mark,
                owner,
                || moment,
            )
            .await?;
            assert_eq!(
                paired.previous.as_deref(),
                Some(&describe(&before).unwrap())
            );
            assert_eq!(admit(&lock)?.map(|k| *k.public()), offered);
            let mut ready = secrets.ready().await.map_err(LinkCommandError::Identity)?;
            ready.cleaned().map_err(LinkCommandError::Identity)
        })
    }));
    let steps = fault.step.load(Ordering::SeqCst);
    let success = match outcome {
        Err(e) if e.is::<link_identity::Crash>() => false,
        Err(e) => std::panic::resume_unwind(e),
        Ok(result) => result.is_ok(),
    };
    assert_eq!(
        success,
        at == usize::MAX && matches!(reply, Reply::Allow) && !camera,
        "{reply:?} step {at}"
    );
    // Four initial operations (marker, discard both, read pin), then two
    // verified staging writes. Step eight writes the commit record. A cut
    // *before* it must retain old; every subsequent cut must finish new.
    let committed = matches!(reply, Reply::Allow) && !camera && at > 8;
    if camera {
        assert!(offered.is_none());
    }
    block_on(async {
        let restarted = Secrets::new(disk.clone());
        let mut ready = restarted.ready().await.unwrap();
        let store = ready.store();
        let actual = read_pin(store.as_ref()).unwrap().unwrap();
        let key = load(store.as_ref(), POLICY).unwrap().unwrap();
        let expected = if committed {
            (new_pin, offered.unwrap())
        } else {
            (encode_pin(&before).unwrap(), *old.public())
        };
        assert_eq!(
            (encode_pin(&actual).unwrap(), *key.public()),
            expected,
            "{reply:?} step {at} kill {kill}"
        );
        assert_eq!(disk.key_policy(), Some(POLICY));
        assert_eq!(disk.policy(PIN_ACCOUNT), Some(PUBLIC));
        assert!(disk.get("device-static-pending").is_none());
        assert!(disk.get("desktop-pending").is_none());
        assert_eq!(ready.previous().is_some(), committed && !success);
        ready.cleaned().unwrap();
        assert!(disk.get("pair-promote").is_none());
    });
    steps
}

#[test]
fn every_keychain_failure_and_kill_restarts_with_one_complete_pair() {
    let steps = row(Reply::Allow, usize::MAX, false, false);
    for at in 0..steps {
        for kill in [false, true] {
            row(Reply::Allow, at, kill, false);
        }
    }
    println!("{} Keychain failure/kill rows plus success", steps * 2);
}

#[test]
fn no_owner_approval_or_camera_replacement_keeps_the_live_pair() {
    for reply in [
        Reply::Decline,
        Reply::Offline,
        Reply::Cancel,
        Reply::Timeout,
        Reply::Disconnect,
    ] {
        row(reply, usize::MAX, false, false);
    }
    row(Reply::Allow, usize::MAX, false, true);
}

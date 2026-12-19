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
    fn exists(&self, name: &str) -> Result<bool, IdentityError> {
        self.step()?;
        self.disk.exists(name)
    }
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.step()?;
        assert!(
            !self
                .disk
                .policy(name)
                .is_some_and(AccessPolicy::requires_user),
            "unexpected authentication sheet for {name}"
        );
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
    // verified staging writes and a post-wait key check. Step nine commits. A cut
    // *before* it must retain old; every subsequent cut must finish new.
    let committed = matches!(reply, Reply::Allow) && !camera && at > 9;
    if camera {
        assert!(offered.is_none());
    }
    block_on(async {
        let restarted = Secrets::new(disk.clone());
        if matches!(restarted.ready().await, Err(IdentityError::UnlockRequired)) {
            phone_lock::unlock_pairing(&restarted, &shipped_lock())
                .await
                .unwrap();
        }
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

struct Waiting(Moment, Receiver<()>);
impl Enrollment for Waiting {
    async fn enroll(
        mut self,
        _: &StaticKeypair,
        _: &mut Receiver<()>,
    ) -> Result<Answer, LinkCommandError> {
        // Deliberately deliver a late Allow even after cancellation.
        self.1.recv().await.unwrap();
        Ok((pin(4501), self.0, Some(Ok(()))))
    }
}

#[derive(Clone, Copy)]
enum During {
    Reconnect,
    Replace,
    Cancel,
    Forget,
}

#[test]
fn old_link_can_reconnect_while_the_owner_decides() {
    for during in [
        During::Reconnect,
        During::Replace,
        During::Cancel,
        During::Forget,
    ] {
        block_on(async {
            let disk = Arc::new(MemoryStore::default());
            let old = link_identity::load_or_create(disk.as_ref(), POLICY).unwrap();
            let before = pin(4500);
            disk.write(PIN_ACCOUNT, &encode_pin(&before).unwrap(), PUBLIC)
                .unwrap();
            let lock = shipped_lock();
            lock.unlock(disk.clone()).await.unwrap();
            let secrets = Secrets::new(disk.clone());
            let session = LinkSession::default();
            let input = PairInput::Scan(String::new());
            let at = Moment::new(std::time::SystemTime::UNIX_EPOCH, Instant::now());
            let (allow, wait) = async_runtime::channel(1);
            let mut pairing = std::pin::pin!(pair_with(
                &secrets,
                &lock,
                &session,
                &input,
                &Mark,
                Waiting(at, wait),
                || at
            ));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(pairing.as_mut().poll(&mut cx).is_pending());
            {
                let mut read = std::pin::pin!(secrets.ready());
                let Poll::Ready(Ok(ready)) = read.as_mut().poll(&mut cx) else {
                    panic!("approval blocked reconnect")
                };
                let (saved, cached) = resume_identity(&ready, &lock, admit(&lock).unwrap())
                    .await
                    .unwrap();
                assert_eq!(
                    (saved.public, cached.public()),
                    (before.public, old.public())
                );
            }
            let mut later = None;
            match during {
                During::Reconnect => (),
                During::Cancel => {
                    session.pairing.lock().await.take();
                }
                During::Forget => secrets.erase(&lock, &session).await.unwrap(),
                During::Replace => {
                    let (tx, rx) = async_runtime::channel(1);
                    tx.try_send(()).unwrap();
                    let second = pair_with(
                        &secrets,
                        &lock,
                        &session,
                        &input,
                        &Mark,
                        Waiting(at, rx),
                        || at,
                    )
                    .await
                    .unwrap();
                    later = Some((second.fingerprint, *admit(&lock).unwrap().unwrap().public()));
                }
            }
            allow.try_send(()).unwrap();
            let result = pairing.await;
            assert!(disk.get("device-static-pending").is_none());
            assert!(disk.get("desktop-pending").is_none());
            let saved = read_pin(disk.as_ref()).unwrap();
            if matches!(during, During::Reconnect) {
                assert_eq!(result.unwrap().host, "10.0.0.1:4501");
                assert_ne!(admit(&lock).unwrap().unwrap().public(), old.public());
                return;
            }
            assert!(matches!(result, Err(LinkCommandError::Cancelled)));
            if matches!(during, During::Forget) {
                assert!(saved.is_none() && disk.key().is_none() && admit(&lock).unwrap().is_none());
            } else {
                let expected = later
                    .unwrap_or_else(|| (describe(&before).unwrap().fingerprint, *old.public()));
                let key = load(disk.as_ref(), POLICY).unwrap().unwrap();
                assert_eq!(
                    (
                        describe(&saved.unwrap()).unwrap().fingerprint,
                        *key.public()
                    ),
                    expected
                );
            }
        });
    }
}

fn interrupted() -> (Arc<MemoryStore>, StaticKeypair) {
    let disk = Arc::new(MemoryStore::default());
    let old = encode_pin(&pin(4500)).unwrap();
    let new = StaticKeypair::generate().unwrap();
    disk.write(PIN_ACCOUNT, &old, PUBLIC).unwrap();
    link_identity::load_or_create(disk.as_ref(), POLICY).unwrap();
    disk.write("device-static-pending", new.private(), POLICY)
        .unwrap();
    disk.write("desktop-pending", &encode_pin(&pin(4501)).unwrap(), PUBLIC)
        .unwrap();
    disk.write(
        "pair-promote",
        &[b"user-presence\0".as_slice(), &old].concat(),
        PUBLIC,
    )
    .unwrap();
    (disk, new)
}

#[test]
fn locked_launch_preserves_staging_and_only_explicit_unlock_prompts_once() {
    block_on(async {
        let (disk, new) = interrupted();
        let secrets = Secrets::new(disk.clone());
        disk.break_reads_of(Some("pair-promote"));
        assert!(secrets.ready().await.is_err());
        assert!(
            disk.exists("desktop-pending").unwrap()
                && disk.exists("device-static-pending").unwrap()
        );
        disk.break_reads_of(None);
        let prompts = || {
            disk.ops().iter().filter(|op| matches!(op, StoreOp::Read(name) if name == "device-static-pending" || name == link_identity::ACCOUNT)).count()
        };
        let initial = prompts();
        assert!(matches!(
            secrets.ready().await,
            Err(IdentityError::UnlockRequired)
        ));
        assert_eq!(prompts(), initial);
        let lock = shipped_lock();
        phone_lock::unlock_pairing(&secrets, &lock).await.unwrap();
        assert_eq!(prompts(), initial + 1);
        assert_eq!(admit(&lock).unwrap().unwrap().public(), new.public());
        assert_eq!(read_pin(disk.as_ref()).unwrap().unwrap().addr.port(), 4501);
    });
}

#[test]
fn forget_escapes_missing_key_corrupt_or_unreadable_marker() {
    for fault in ["missing", "corrupt", "unreadable"] {
        block_on(async {
            let (disk, _) = interrupted();
            let secrets = Secrets::new(disk.clone());
            let lock = shipped_lock();
            match fault {
                "missing" => disk.delete("device-static-pending").unwrap(),
                "corrupt" => disk.write("pair-promote", b"broken", PUBLIC).unwrap(),
                _ => disk.break_reads_of(Some("pair-promote")),
            }
            assert!(secrets.ready().await.is_err());
            assert!(phone_lock::unlock_pairing(&secrets, &lock).await.is_err());
            secrets.erase(&lock, &LinkSession::default()).await.unwrap();
            disk.break_reads_of(None);
            for name in [
                "device-static-pending",
                "desktop-pending",
                "pair-promote",
                PIN_ACCOUNT,
                link_identity::ACCOUNT,
                ALT_ACCOUNT,
                link_identity::PROTECTION_ACCOUNT,
            ] {
                assert!(disk.get(name).is_none(), "{name} stayed after {fault}");
            }
            assert!(
                read_pin(Secrets::new(disk).ready().await.unwrap().store().as_ref())
                    .unwrap()
                    .is_none()
            );
        });
    }
}

#[test]
fn interrupted_forget_never_replays_or_exposes_a_half_installed_pair() {
    for partially_installed in [false, true] {
        for stop in [
            "device-static-pending",
            "desktop-pending",
            PIN_ACCOUNT,
            link_identity::ACCOUNT,
            ALT_ACCOUNT,
            link_identity::PROTECTION_ACCOUNT,
            "pair-promote",
        ] {
            block_on(async {
                let (disk, new) = interrupted();
                if partially_installed {
                    disk.delete(link_identity::ACCOUNT).unwrap();
                    disk.write(link_identity::ACCOUNT, new.private(), POLICY)
                        .unwrap();
                }
                disk.break_deletes_of(Some(stop));
                let secrets = Secrets::new(disk.clone());
                assert!(secrets
                    .erase(&shipped_lock(), &LinkSession::default())
                    .await
                    .is_err());
                disk.break_deletes_of(None);
                let restart = Secrets::new(disk.clone());
                let ready = restart
                    .ready()
                    .await
                    .expect("Forget must not ask to replay");
                assert!(ready.previous().is_none());
                assert!(
                    read_pin(ready.store().as_ref()).unwrap().is_none(),
                    "pin returned at {stop}"
                );
                assert!(disk.key().is_none());
                for name in [
                    "pair-promote",
                    "device-static-pending",
                    "desktop-pending",
                    link_identity::PROTECTION_ACCOUNT,
                ] {
                    assert!(disk.get(name).is_none(), "{name} stayed at {stop}");
                }
            });
        }
    }
}

#[test]
fn failed_forget_intent_keeps_the_existing_live_pair() {
    block_on(async {
        let disk = Arc::new(MemoryStore::default());
        let old = link_identity::load_or_create(disk.as_ref(), POLICY).unwrap();
        let before = pin(4500);
        disk.write(PIN_ACCOUNT, &encode_pin(&before).unwrap(), PUBLIC)
            .unwrap();
        disk.break_writes_to(Some("pair-promote"));
        assert!(Secrets::new(disk.clone())
            .erase(&shipped_lock(), &LinkSession::default())
            .await
            .is_err());
        disk.break_writes_to(None);
        let restart = Secrets::new(disk);
        let store = restart.ready().await.unwrap().store();
        assert_eq!(
            load(store.as_ref(), POLICY).unwrap().unwrap().public(),
            old.public()
        );
        assert_eq!(
            read_pin(store.as_ref()).unwrap().unwrap().public,
            before.public
        );
    });
}

#[test]
fn noninteractive_probe_distinguishes_protected_from_missing() {
    let disk = MemoryStore::default();
    let account = "device-static-pending";
    assert!(!disk.exists(account).unwrap());
    let key = StaticKeypair::generate().unwrap();
    disk.write(account, key.private(), POLICY).unwrap();
    assert!(disk.exists(account).unwrap());
    assert!(disk.read_unprotected(account).unwrap().is_none());
}

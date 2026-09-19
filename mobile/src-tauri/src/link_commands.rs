//! The phone's encrypted link to its desktop. Socket, Noise handshake, keys and nonces stay in
//! this process; the webview only ever sees plaintext app frames and a final typed end message.
//! Every bound is the desktop's declaration — from the pairing link, then from its sealed ADMIT —
//! so this shell compiles none.

use std::future::Future;
use std::task::Poll;
use std::time::Duration;

use hylla_remote_link::client::{ClientError, PinnedDesktop, SealedClient};
use hylla_remote_link::handshake::{fingerprint, LinkError, StaticKeypair, KEY_LEN};
use hylla_remote_link::link::{LinkFormatError, PairingLink};
use hylla_remote_link::record::Inbound;
use tauri::async_runtime::{self, Mutex, Receiver, Sender};
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, IpcResponse, Request};
use tauri::{AppHandle, Manager, Runtime, State};

use crate::link_identity::{self, AccessPolicy, IdentityError, SecretStore, Secrets};
use crate::phone_lock::{Moment, OnLockLink, PhoneLock, Refusal};

/// The device key's declared policy; no declaration, no key.
fn device_key(
    store: &dyn SecretStore,
    lock: &PhoneLock,
) -> Result<StaticKeypair, LinkCommandError> {
    let policy = lock
        .device_key_policy()
        .map_err(|e| LinkCommandError::Identity(IdentityError::LockDeclaration(e)))?;
    link_identity::load_or_create(store, policy).map_err(LinkCommandError::Identity)
}

/// Every command that reaches the desktop passes here first, so a webview that skips the lock
/// screen is still refused before any socket or key is touched.
fn admit(lock: &PhoneLock) -> Result<Option<StaticKeypair>, LinkCommandError> {
    lock.unlocked_key().map_err(|refusal| match refusal {
        Refusal::Locked => LinkCommandError::Locked,
        Refusal::Undeclared(e) => LinkCommandError::Identity(IdentityError::LockDeclaration(e)),
    })
}

/// Resume hook: locks per the declaration and, when it says so, ends the live link. The lock
/// takes effect before this returns; only the sealed CLOSE runs afterwards.
pub fn resumed<R: Runtime>(app: &AppHandle<R>, at: Moment) {
    if app.state::<PhoneLock>().on_resumed(at) == Some(OnLockLink::Close) {
        let app = app.clone();
        async_runtime::spawn(async move { app.state::<LinkSession>().end().await });
    }
}

/// Keychain account holding the pinned desktop: its 32-byte static public key, its declared
/// handshake timeout as big-endian milliseconds, then its `ip:port` as UTF-8.
pub const PIN_ACCOUNT: &str = "desktop";
const PIN_TIMEOUT_LEN: usize = 8;

/// Close code the phone sends when the webview ends the link or forgets the desktop.
const PHONE_CLOSE_CODE: u16 = 1000;

#[derive(Debug)]
pub enum LinkCommandError {
    Identity(IdentityError),
    BadLink(LinkFormatError),
    Client(ClientError),
    Crypto(LinkError),
    NotPaired,
    /// The pin entry cannot be the key, timeout, address layout; never guessed at or rewritten.
    CorruptPin {
        len: usize,
    },
    /// A declared handshake timeout the pin's millisecond field cannot hold.
    UnstorableTimeout(Duration),
    NotOpen,
    AlreadyOpen,
    RawBodyRequired,
    Locked,
}

impl std::fmt::Display for LinkCommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Identity(e) => write!(f, "{e}"),
            Self::BadLink(e) => write!(f, "{e}"),
            Self::Client(e) => f.write_str(&chain(e)),
            Self::Crypto(e) => f.write_str(&chain(e)),
            Self::NotPaired => f.write_str("no desktop is paired"),
            Self::CorruptPin { len } => write!(
                f,
                "stored desktop pin is {len} bytes and unreadable; forget the link to reset"
            ),
            Self::UnstorableTimeout(d) => write!(
                f,
                "desktop declared a handshake timeout of {d:?}, which cannot be pinned"
            ),
            Self::NotOpen => f.write_str("no link is open"),
            Self::AlreadyOpen => f.write_str("a link is already open; close it first"),
            Self::RawBodyRequired => f.write_str("link_send takes the frame as a raw byte body"),
            Self::Locked => f.write_str("the phone is locked; unlock it to reach the desktop"),
        }
    }
}

impl std::error::Error for LinkCommandError {}

impl serde::Serialize for LinkCommandError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// The whole source chain: the client's top-level messages name only the layer that failed.
fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    while let Some(cause) = next {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        next = cause.source();
    }
    out
}

/// What the webview may know about the pinned desktop: where it is and a fingerprint to compare
/// against the desktop's screen. Never a key.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Paired {
    pub host: String,
    pub fingerprint: String,
}

/// The last message on a `link_open` channel; every earlier message is a raw app frame.
#[derive(Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum LinkEnd {
    /// The desktop's sealed CLOSE.
    Close { code: u16, reason: String },
    /// The link failed without one.
    Error { message: String },
}

fn encode_pin(pin: &PinnedDesktop) -> Result<Vec<u8>, LinkCommandError> {
    let ms = u64::try_from(pin.handshake_timeout.as_millis())
        .ok()
        .filter(|&ms| ms > 0)
        .ok_or(LinkCommandError::UnstorableTimeout(pin.handshake_timeout))?;
    let mut out = pin.public.to_vec();
    out.extend_from_slice(&ms.to_be_bytes());
    out.extend_from_slice(pin.addr.to_string().as_bytes());
    Ok(out)
}

fn decode_pin(stored: &[u8]) -> Result<PinnedDesktop, LinkCommandError> {
    let corrupt = || LinkCommandError::CorruptPin { len: stored.len() };
    let (key, rest) = stored.split_first_chunk::<KEY_LEN>().ok_or_else(corrupt)?;
    let (ms, addr) = rest
        .split_first_chunk::<PIN_TIMEOUT_LEN>()
        .ok_or_else(corrupt)?;
    let ms = u64::from_be_bytes(*ms);
    if ms == 0 {
        return Err(corrupt());
    }
    let addr = std::str::from_utf8(addr)
        .ok()
        .and_then(|a| a.parse().ok())
        .ok_or_else(corrupt)?;
    Ok(PinnedDesktop {
        addr,
        public: *key,
        handshake_timeout: Duration::from_millis(ms),
    })
}

fn describe(pin: &PinnedDesktop) -> Result<Paired, LinkCommandError> {
    Ok(Paired {
        host: pin.addr.to_string(),
        fingerprint: fingerprint(&pin.public).map_err(LinkCommandError::Crypto)?,
    })
}

fn read_pin(store: &dyn SecretStore) -> Result<Option<PinnedDesktop>, LinkCommandError> {
    store
        .read(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?
        .map(|stored| decode_pin(&stored))
        .transpose()
}

enum Outgoing {
    Frame(Vec<u8>, Sender<Result<(), ClientError>>),
    Close(Sender<Result<(), ClientError>>),
}

/// The one live link. Its sender is the only handle on the pump task; dropping it closes the link.
#[derive(Default)]
pub struct LinkSession {
    live: Mutex<Option<Sender<Outgoing>>>,
}

impl LinkSession {
    /// A sender whose pump has ended is a closed link, not an open one.
    async fn open_sender(&self) -> Result<Sender<Outgoing>, LinkCommandError> {
        match self.live.lock().await.as_ref() {
            Some(tx) if !tx.is_closed() => Ok(tx.clone()),
            _ => Err(LinkCommandError::NotOpen),
        }
    }

    /// Dropping the sender is the pump's signal to send a sealed CLOSE and stop.
    pub async fn end(&self) {
        self.live.lock().await.take();
    }
}

/// Pairs with the desktop named by a v2 link and pins it. `path` is the endpoint the desktop
/// serves the link on; the handshake binds it, so it must match byte for byte.
#[tauri::command]
pub async fn link_pair(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
    link: String,
    label: String,
    path: String,
) -> Result<Paired, LinkCommandError> {
    let link = PairingLink::parse(&link).map_err(LinkCommandError::BadLink)?;
    let store = secrets.0.as_ref();
    let device = device_key(store, &lock)?;
    // Returns only once the desktop's ADMIT arrived, so a pair it refused never reaches the pin.
    let client = SealedClient::pair(&link, &device, &label, &path)
        .await
        .map_err(LinkCommandError::Client)?;
    let pin = client.pinned();
    store
        // The pin holds no secret and `link_status` reads it at every launch, so it never prompts.
        .write(
            PIN_ACCOUNT,
            &encode_pin(&pin)?,
            AccessPolicy::DeviceUnlocked,
        )
        .map_err(LinkCommandError::Identity)?;
    // The desktop already enrolled this phone and the pin is written; a failed close ends a
    // link nothing else uses, and reporting it would call a completed pairing a failure.
    let _ = client.close(PHONE_CLOSE_CODE, "").await;
    describe(&pin)
}

/// RESUMEs against the pinned desktop and streams every received app frame to `channel` as raw
/// bytes, ending with one typed [`LinkEnd`].
#[tauri::command]
pub async fn link_open(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
    path: String,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), LinkCommandError> {
    // Checked under the session lock, so a lock landing mid-open still ends this link: its
    // CLOSE waits on the same mutex.
    let mut live = session.live.lock().await;
    let cached = admit(&lock)?;
    if live.as_ref().is_some_and(|tx| !tx.is_closed()) {
        return Err(LinkCommandError::AlreadyOpen);
    }
    let store = secrets.0.as_ref();
    let pin = read_pin(store)?.ok_or(LinkCommandError::NotPaired)?;
    // Unlocked with a cached key: reconnects never prompt again.
    let device = match cached {
        Some(key) => key,
        None => device_key(store, &lock)?,
    };
    let client = SealedClient::resume(&pin, &device, &path)
        .await
        .map_err(LinkCommandError::Client)?;
    // Depth 1: a send waits for the previous one to reach the socket, so the webview feels
    // backpressure instead of queueing unboundedly in this process.
    let (tx, commands) = async_runtime::channel(1);
    async_runtime::spawn(pump(client, commands, channel));
    *live = Some(tx);
    Ok(())
}

/// Sends one app frame; the request body is the frame's raw bytes.
#[tauri::command]
pub async fn link_send(
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
    request: Request<'_>,
) -> Result<(), LinkCommandError> {
    admit(&lock)?;
    let InvokeBody::Raw(frame) = request.body() else {
        return Err(LinkCommandError::RawBodyRequired);
    };
    let tx = session.open_sender().await?;
    let (reply, mut sent) = async_runtime::channel(1);
    tx.send(Outgoing::Frame(frame.clone(), reply))
        .await
        .map_err(|_| LinkCommandError::NotOpen)?;
    match sent.recv().await {
        Some(result) => result.map_err(LinkCommandError::Client),
        None => Err(LinkCommandError::NotOpen),
    }
}

#[tauri::command]
pub async fn link_close(session: State<'_, LinkSession>) -> Result<(), LinkCommandError> {
    let tx = session.open_sender().await?;
    let (reply, mut closed) = async_runtime::channel(1);
    tx.send(Outgoing::Close(reply))
        .await
        .map_err(|_| LinkCommandError::NotOpen)?;
    session.live.lock().await.take();
    match closed.recv().await {
        Some(result) => result.map_err(LinkCommandError::Client),
        None => Err(LinkCommandError::NotOpen),
    }
}

/// Ends any live link, then deletes the desktop pin and the device key.
#[tauri::command]
pub async fn link_forget(
    secrets: State<'_, Secrets>,
    session: State<'_, LinkSession>,
) -> Result<(), LinkCommandError> {
    session.end().await;
    let store = secrets.0.as_ref();
    store
        .delete(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?;
    link_identity::forget(store).map_err(LinkCommandError::Identity)
}

#[tauri::command]
pub fn link_status(secrets: State<'_, Secrets>) -> Result<Option<Paired>, LinkCommandError> {
    read_pin(secrets.0.as_ref())?
        .map(|pin| describe(&pin))
        .transpose()
}

enum Event {
    Command(Option<Outgoing>),
    Inbound(Result<Inbound, ClientError>),
}

/// Owns the client for the link's lifetime. `SealedClient::recv` is dropped mid-wait whenever a
/// command arrives; that is safe because its only suspension point is the socket read, and a
/// partially reassembled frame lives in the codec, not the future.
async fn pump(
    mut client: SealedClient,
    mut commands: Receiver<Outgoing>,
    channel: Channel<InvokeResponseBody>,
) {
    loop {
        let event = {
            let mut recv = std::pin::pin!(client.recv());
            std::future::poll_fn(|cx| {
                if let Poll::Ready(command) = commands.poll_recv(cx) {
                    return Poll::Ready(Event::Command(command));
                }
                recv.as_mut().poll(cx).map(Event::Inbound)
            })
            .await
        };
        match event {
            Event::Command(Some(Outgoing::Frame(frame, reply))) => {
                let sent = client.send(&frame).await;
                let failure = sent.as_ref().err().map(|e| chain(e));
                // The caller may have stopped waiting; the failure still ends the stream below.
                let _ = reply.send(sent).await;
                if let Some(message) = failure {
                    return end(&channel, LinkEnd::Error { message });
                }
            }
            Event::Command(Some(Outgoing::Close(reply))) => {
                let closed = client.close(PHONE_CLOSE_CODE, "").await;
                // The caller may have stopped waiting; nothing else can take the result.
                let _ = reply.send(closed).await;
                return;
            }
            Event::Command(None) => {
                // Forgotten: nobody is left to hand a close failure to.
                let _ = client.close(PHONE_CLOSE_CODE, "").await;
                return;
            }
            Event::Inbound(Ok(Inbound::Frame(frame))) => {
                if channel.send(InvokeResponseBody::Raw(frame)).is_err() {
                    // The webview is gone; no reader remains for a close failure.
                    let _ = client.close(PHONE_CLOSE_CODE, "").await;
                    return;
                }
            }
            Event::Inbound(Ok(Inbound::Close { code, reason })) => {
                return end(&channel, LinkEnd::Close { code, reason });
            }
            Event::Inbound(Err(e)) => {
                return end(&channel, LinkEnd::Error { message: chain(&e) });
            }
        }
    }
}

fn end(channel: &Channel<InvokeResponseBody>, last: LinkEnd) {
    // The link is over either way; a webview that cannot take its end message has already gone.
    let _ = last.body().and_then(|body| channel.send(body));
}

#[cfg(test)]
mod tests {
    use std::sync::{mpsc, Arc};

    use hylla_remote_link::handshake::{fingerprint, Mode, PSK_LEN};
    use hylla_remote_link::pacing::KeystrokePolicy;
    use hylla_remote_link::record::{Inbound, LinkBounds, RecordBuckets};
    use hylla_remote_link::test_responder::InProcessDesktop;
    use serde_json::{json, Value};
    use tauri::async_runtime::block_on;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
    use tauri::test::{
        get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
    };
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewWindow, WebviewWindowBuilder};

    use super::*;
    use crate::link_identity::{self, MemoryStore, StoreOp};
    use crate::phone_lock::{self, LockDeclaration, KEY_ON_LOCK_LINK, SHIPPED_DEFAULT};

    fn refusal(response: Result<InvokeResponseBody, Value>) -> Value {
        response.expect_err("the command was refused")
    }

    fn lock_with(on_lock_link: &str) -> PhoneLock {
        let mut declared: Value = serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default");
        declared[KEY_ON_LOCK_LINK] = json!(on_lock_link);
        PhoneLock::new(LockDeclaration::parse(|k| declared.get(k).cloned()))
    }

    fn shipped_lock() -> PhoneLock {
        let shipped: Value = serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default");
        PhoneLock::new(LockDeclaration::parse(|k| shipped.get(k).cloned()))
    }

    /// Background then foreground past the shipped zero-second interval.
    fn background_and_return(app: &tauri::App<MockRuntime>) {
        let at = Moment::now();
        app.state::<PhoneLock>().on_suspended(at);
        resumed(app.handle(), at);
    }

    /// A mock app over `store` with every link and lock command, frames to the webview landing on
    /// the returned receiver.
    fn link_app(
        store: Arc<MemoryStore>,
        lock: PhoneLock,
    ) -> (
        tauri::App<MockRuntime>,
        WebviewWindow<MockRuntime>,
        mpsc::Receiver<InvokeResponseBody>,
    ) {
        let (to_webview, from_link) = mpsc::channel::<InvokeResponseBody>();
        let app = mock_builder()
            .manage(Secrets(store))
            .manage(lock)
            .manage(LinkSession::default())
            .channel_interceptor(move |_, callback, _, body| {
                if callback.0 != CHANNEL_ID {
                    return false;
                }
                // The test may have finished reading; late frames have nowhere to go.
                let _ = to_webview.send(body.clone());
                true
            })
            .invoke_handler(tauri::generate_handler![
                link_pair,
                link_open,
                link_send,
                link_close,
                phone_lock::phone_unlock
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        (app, webview, from_link)
    }

    fn open_body() -> InvokeBody {
        InvokeBody::Json(json!({"channel": format!("__CHANNEL__:{CHANNEL_ID}"), "path": PATH}))
    }

    fn pair(webview: &WebviewWindow<MockRuntime>, desktop: &InProcessDesktop) {
        let link = desktop.link(*desktop.public(), PSK).to_link_string();
        invoke(
            webview,
            "link_pair",
            InvokeBody::Json(json!({"link": link, "label": "test phone", "path": PATH})),
        )
        .expect("link_pair");
    }

    #[test]
    fn link_send_while_locked_is_refused_and_never_reaches_the_desktop() {
        let store = Arc::new(MemoryStore::default());
        // `keep`: the link stays open across the lock, so only the gate can stop the frame.
        let (app, webview, _frames) = link_app(store.clone(), lock_with("keep"));
        let mut desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        let locked = json!(LinkCommandError::Locked.to_string());
        // Both send paths must meet the gate: a keystroke-sized frame is queued on the pacer, a
        // larger one leaves as bulk.
        let record_body = declared_bounds().keystrokes.record_body();
        let paced = b"while locked".to_vec();
        let bulk = vec![0x5a; record_body + 1];
        assert!(
            paced.len() <= record_body,
            "the locked frame would not be paced"
        );

        // Cold start is locked: no RESUME, and the device key is not even read.
        let reads = store.ops().len();
        assert_eq!(refusal(invoke(&webview, "link_open", open_body())), locked);
        assert!(
            !store.ops()[reads..].iter().any(|op| matches!(
                op,
                StoreOp::Read(a) | StoreOp::ReadUnprotected(a) if a == link_identity::ACCOUNT
            )),
            "a locked link_open read the device key"
        );

        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        invoke(&webview, "link_open", open_body()).expect("link_open after unlock");
        let mut live = block_on(desktop.next_admitted());
        assert_eq!(live.mode, Mode::Resume);

        background_and_return(&app);
        assert!(app.state::<PhoneLock>().is_locked());
        assert_eq!(
            refusal(invoke(&webview, "link_send", InvokeBody::Raw(paced))),
            locked
        );
        assert_eq!(
            refusal(invoke(&webview, "link_send", InvokeBody::Raw(bulk))),
            locked
        );

        // The link stayed open, so the next frame the desktop sees is the first one sent after
        // unlocking: neither locked one arrived, not even as a queued paced record.
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock again");
        invoke(
            &webview,
            "link_send",
            InvokeBody::Raw(b"after unlock".to_vec()),
        )
        .expect("link_send after unlock");
        assert_eq!(
            block_on(live.link.next()),
            Some(Inbound::Frame(b"after unlock".to_vec()))
        );
    }

    #[test]
    fn locking_closes_the_link_and_unlock_resumes_it() {
        let store = Arc::new(MemoryStore::default());
        let (app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        invoke(&webview, "link_open", open_body()).expect("link_open");
        let mut first = block_on(desktop.next_admitted());

        background_and_return(&app);

        assert_eq!(
            block_on(first.link.next()),
            Some(Inbound::Close {
                code: PHONE_CLOSE_CODE,
                reason: String::new()
            }),
            "locking left the link open"
        );
        assert_eq!(
            refusal(invoke(
                &webview,
                "link_send",
                InvokeBody::Raw(b"late".to_vec())
            )),
            json!(LinkCommandError::Locked.to_string())
        );
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock again");
        invoke(&webview, "link_open", open_body()).expect("reopen");
        let second = block_on(desktop.next_admitted());
        assert_eq!(second.mode, Mode::Resume);
        assert_eq!(second.phone, first.phone);
    }

    const PATH: &str = "/ws";
    /// Values no phone would pick on its own: a pass proves they came from the desktop.
    fn declared_bounds() -> LinkBounds {
        let buckets = RecordBuckets::new(vec![53, 999, 30_011]).expect("buckets");
        LinkBounds {
            max_frame: 2 * 1024 * 1024 + 3,
            handshake_timeout: Duration::from_millis(3217),
            keystrokes: KeystrokePolicy::from_millis(3, 13, 31, 999, &buckets).expect("pacing"),
            buckets,
        }
    }
    const PSK: [u8; PSK_LEN] = [0x42; PSK_LEN];
    const CHANNEL_ID: u32 = 7;
    const WAIT: Duration = Duration::from_secs(5);
    const CLOSE_CODE: u16 = 4100;
    const CLOSE_REASON: &str = "desktop ended the session";

    fn invoke(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: InvokeBody,
    ) -> Result<InvokeResponseBody, Value> {
        get_ipc_response(
            webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                // The app's own origin: the phone shell ships no ACL manifest, so only a local
                // origin reaches app commands.
                url: "tauri://localhost".parse().expect("url"),
                body,
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
    }

    fn json_of(body: InvokeResponseBody) -> Value {
        body.deserialize().expect("json response")
    }

    #[test]
    fn a_pair_the_desktop_refuses_after_confirm_stores_no_pin() {
        let store = Arc::new(MemoryStore::default());
        let app = mock_builder()
            .manage(Secrets(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            .invoke_handler(tauri::generate_handler![link_pair, link_status])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        desktop.state().refuse_admission = true;
        let link = desktop.link(*desktop.public(), PSK).to_link_string();

        let refused = invoke(
            &webview,
            "link_pair",
            InvokeBody::Json(json!({"link": link, "label": "test phone", "path": PATH})),
        );

        assert!(refused.is_err(), "the refused pair reported success");
        assert_eq!(store.get(PIN_ACCOUNT), None, "a refused pair stored a pin");
        let status = invoke(&webview, "link_status", InvokeBody::default()).expect("status");
        assert_eq!(json_of(status), Value::Null);

        // Control: once the desktop admits, the same link pins it.
        desktop.state().refuse_admission = false;
        invoke(
            &webview,
            "link_pair",
            InvokeBody::Json(json!({"link": link, "label": "test phone", "path": PATH})),
        )
        .expect("admitted pair");
        assert!(store.get(PIN_ACCOUNT).is_some());
    }

    #[test]
    fn a_link_without_the_desktops_handshake_timeout_is_refused_before_any_connection() {
        let store = Arc::new(MemoryStore::default());
        let app = mock_builder()
            .manage(Secrets(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            .invoke_handler(tauri::generate_handler![link_pair])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        let whole = desktop.link(*desktop.public(), PSK).to_link_string();
        let (without_h, _) = whole.rsplit_once("&h=").expect("the link carries h");

        let refused = invoke(
            &webview,
            "link_pair",
            InvokeBody::Json(json!({"link": without_h, "label": "test phone", "path": PATH})),
        )
        .expect_err("a link without h is refused");

        assert_eq!(
            refused,
            json!(
                LinkFormatError::Missing(hylla_remote_link::link::LinkField::HandshakeTimeout)
                    .to_string()
            )
        );
        assert_eq!(store.get(PIN_ACCOUNT), None);
        assert_eq!(
            desktop.state().offer,
            Some(PSK),
            "the refused link consumed the offer"
        );
        // Control: the whole link pairs.
        invoke(
            &webview,
            "link_pair",
            InvokeBody::Json(json!({"link": whole, "label": "test phone", "path": PATH})),
        )
        .expect("whole link pairs");
        assert_eq!(block_on(desktop.next_admitted()).mode, Mode::Pair);
    }

    #[test]
    fn link_open_streams_desktop_frames_to_the_channel_and_link_send_reaches_the_desktop() {
        let store = Arc::new(MemoryStore::default());
        let (to_webview, from_link) = mpsc::channel::<InvokeResponseBody>();
        let app = mock_builder()
            .manage(Secrets(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            // Stands in for the webview end of the channel: what reaches it is exactly what
            // JavaScript would receive.
            .channel_interceptor(move |_, callback, _, body| {
                if callback.0 != CHANNEL_ID {
                    return false;
                }
                to_webview.send(body.clone()).expect("test alive");
                true
            })
            .invoke_handler(tauri::generate_handler![
                link_pair,
                link_open,
                link_send,
                link_close,
                link_forget,
                link_status,
                phone_lock::phone_unlock
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        let expected = json!({
            "host": desktop.addr().to_string(),
            "fingerprint": fingerprint(desktop.public()).expect("fingerprint"),
        });

        // PAIR pins the desktop and reports it by host and fingerprint.
        let link = desktop.link(*desktop.public(), PSK).to_link_string();
        let paired = invoke(
            &webview,
            "link_pair",
            InvokeBody::Json(json!({"link": link, "label": "test phone", "path": PATH})),
        )
        .expect("link_pair");
        assert_eq!(json_of(paired), expected);
        let device = link_identity::decode(&store.get(link_identity::ACCOUNT).expect("device key"))
            .expect("device key decodes");
        let enrolled = block_on(desktop.next_admitted());
        assert_eq!(
            (enrolled.mode, enrolled.label.as_deref()),
            (Mode::Pair, Some("test phone"))
        );
        assert_eq!(&enrolled.phone, device.public());
        let status = invoke(&webview, "link_status", InvokeBody::default()).expect("status");
        assert_eq!(json_of(status), expected);
        // The pin holds the handshake bound the desktop declared, not one the phone chose.
        let pin = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        assert_eq!(pin.handshake_timeout, declared_bounds().handshake_timeout);

        // RESUME against the pin; the desktop's frame arrives on the channel as raw bytes.
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("phone_unlock");
        invoke(
            &webview,
            "link_open",
            InvokeBody::Json(json!({"channel": format!("__CHANNEL__:{CHANNEL_ID}"), "path": PATH})),
        )
        .expect("link_open");
        let mut live = block_on(desktop.next_admitted());
        assert_eq!(live.mode, Mode::Resume);
        assert_eq!(&live.phone, device.public());
        live.link.send(b"desktop frame");
        match from_link
            .recv_timeout(WAIT)
            .expect("desktop frame on the channel")
        {
            InvokeResponseBody::Raw(bytes) => assert_eq!(bytes, b"desktop frame"),
            other => panic!("expected raw frame bytes, got {other:?}"),
        }

        // A raw request body reaches the desktop as one app frame.
        invoke(
            &webview,
            "link_send",
            InvokeBody::Raw(b"phone frame".to_vec()),
        )
        .expect("link_send");
        assert_eq!(
            block_on(live.link.next()),
            Some(Inbound::Frame(b"phone frame".to_vec()))
        );

        // A sealed CLOSE ends the stream with a typed message carrying its code and reason.
        live.link.close(CLOSE_CODE, CLOSE_REASON);
        let end = from_link.recv_timeout(WAIT).expect("close on the channel");
        assert_eq!(
            json_of(end),
            json!({"kind": "close", "code": CLOSE_CODE, "reason": CLOSE_REASON})
        );
        assert!(invoke(&webview, "link_send", InvokeBody::Raw(b"late".to_vec())).is_err());
    }
}

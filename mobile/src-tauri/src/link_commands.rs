//! The phone's encrypted link to its desktop. Socket, Noise handshake, keys and nonces stay in
//! this process; the webview only ever sees plaintext app frames and a final typed end message.

use std::future::Future;
use std::net::SocketAddr;
use std::task::Poll;
use std::time::Duration;

use hylla_remote_link::client::{ClientConfig, ClientError, SealedClient};
use hylla_remote_link::handshake::{fingerprint, LinkError, KEY_LEN};
use hylla_remote_link::link::{LinkFormatError, PairingLink};
use hylla_remote_link::record::Inbound;
use tauri::async_runtime::{self, Mutex, Receiver, Sender};
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, IpcResponse, Request};
use tauri::State;

use crate::link_identity::{self, IdentityError, SecretStore, Secrets};

/// Keychain account holding the pinned desktop: its 32-byte static public key, then its
/// `ip:port` as UTF-8.
pub const PIN_ACCOUNT: &str = "desktop";
/// Must equal the desktop's frame bound: the record codec kills a link whose peer sends larger.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// The desktop refuses a connection that has not sent CONFIRM within its 5 s admission window,
/// so waiting longer only delays the refusal.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Close code the phone sends when the webview ends the link or forgets the desktop.
const PHONE_CLOSE_CODE: u16 = 1000;

#[derive(Debug)]
pub enum LinkCommandError {
    Identity(IdentityError),
    BadLink(LinkFormatError),
    Client(ClientError),
    Crypto(LinkError),
    NotPaired,
    /// The pin entry cannot be the key-then-address layout; never guessed at or rewritten.
    CorruptPin {
        len: usize,
    },
    NotOpen,
    AlreadyOpen,
    RawBodyRequired,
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
            Self::NotOpen => f.write_str("no link is open"),
            Self::AlreadyOpen => f.write_str("a link is already open; close it first"),
            Self::RawBodyRequired => f.write_str("link_send takes the frame as a raw byte body"),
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

struct Pin {
    addr: SocketAddr,
    desktop_public: [u8; KEY_LEN],
}

impl Pin {
    fn encode(&self) -> Vec<u8> {
        let mut out = self.desktop_public.to_vec();
        out.extend_from_slice(self.addr.to_string().as_bytes());
        out
    }

    fn decode(stored: &[u8]) -> Result<Self, LinkCommandError> {
        let corrupt = || LinkCommandError::CorruptPin { len: stored.len() };
        let (key, addr) = stored.split_first_chunk::<KEY_LEN>().ok_or_else(corrupt)?;
        let addr = std::str::from_utf8(addr)
            .ok()
            .and_then(|a| a.parse().ok())
            .ok_or_else(corrupt)?;
        Ok(Self {
            addr,
            desktop_public: *key,
        })
    }

    fn describe(&self) -> Result<Paired, LinkCommandError> {
        Ok(Paired {
            host: self.addr.to_string(),
            fingerprint: fingerprint(&self.desktop_public).map_err(LinkCommandError::Crypto)?,
        })
    }
}

fn read_pin(store: &dyn SecretStore) -> Result<Option<Pin>, LinkCommandError> {
    store
        .read(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?
        .map(|stored| Pin::decode(&stored))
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
}

fn config(path: String) -> ClientConfig {
    ClientConfig {
        path,
        max_frame: MAX_FRAME,
        handshake_timeout: HANDSHAKE_TIMEOUT,
    }
}

/// Pairs with the desktop named by a v2 link and pins it. `path` is the endpoint the desktop
/// serves the link on; the handshake binds it, so it must match byte for byte.
#[tauri::command]
pub async fn link_pair(
    secrets: State<'_, Secrets>,
    link: String,
    label: String,
    path: String,
) -> Result<Paired, LinkCommandError> {
    let link = PairingLink::parse(&link).map_err(LinkCommandError::BadLink)?;
    let store = secrets.0.as_ref();
    let device = link_identity::load_or_create(store).map_err(LinkCommandError::Identity)?;
    let client = SealedClient::pair(&link, &device, &label, &config(path))
        .await
        .map_err(LinkCommandError::Client)?;
    // CONFIRM is sent: the pin is the key snow authenticated, which is the link's key.
    let pin = Pin {
        addr: link.addr(),
        desktop_public: *client.session().remote_static(),
    };
    store
        .write(PIN_ACCOUNT, &pin.encode())
        .map_err(LinkCommandError::Identity)?;
    client
        .close(PHONE_CLOSE_CODE, "")
        .await
        .map_err(LinkCommandError::Client)?;
    pin.describe()
}

/// RESUMEs against the pinned desktop and streams every received app frame to `channel` as raw
/// bytes, ending with one typed [`LinkEnd`].
#[tauri::command]
pub async fn link_open(
    secrets: State<'_, Secrets>,
    session: State<'_, LinkSession>,
    path: String,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), LinkCommandError> {
    let mut live = session.live.lock().await;
    if live.as_ref().is_some_and(|tx| !tx.is_closed()) {
        return Err(LinkCommandError::AlreadyOpen);
    }
    let store = secrets.0.as_ref();
    let pin = read_pin(store)?.ok_or(LinkCommandError::NotPaired)?;
    let device = link_identity::load_or_create(store).map_err(LinkCommandError::Identity)?;
    let client = SealedClient::resume(pin.addr, &pin.desktop_public, &device, &config(path))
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
    session: State<'_, LinkSession>,
    request: Request<'_>,
) -> Result<(), LinkCommandError> {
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
    // Dropping the sender is the pump's signal to send a sealed CLOSE and stop.
    session.live.lock().await.take();
    let store = secrets.0.as_ref();
    store
        .delete(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?;
    link_identity::forget(store).map_err(LinkCommandError::Identity)
}

#[tauri::command]
pub fn link_status(secrets: State<'_, Secrets>) -> Result<Option<Paired>, LinkCommandError> {
    read_pin(secrets.0.as_ref())?
        .map(|pin| pin.describe())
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
    use hylla_remote_link::record::Inbound;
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
    use crate::link_identity::{self, MemoryStore};

    const PATH: &str = "/ws";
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
    fn link_open_streams_desktop_frames_to_the_channel_and_link_send_reaches_the_desktop() {
        let store = Arc::new(MemoryStore::default());
        let (to_webview, from_link) = mpsc::channel::<InvokeResponseBody>();
        let app = mock_builder()
            .manage(Secrets(store.clone()))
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
                link_status
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = block_on(InProcessDesktop::start(PATH, MAX_FRAME, Some(PSK)));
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

        // RESUME against the pin; the desktop's frame arrives on the channel as raw bytes.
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

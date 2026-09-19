//! Test fixtures: a desktop served over a temp-dir link store, and a phone
//! driving it through the client the phone itself ships.

use std::fmt;
use std::net::SocketAddr;
use std::ops::Deref;
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use hylla_config::Cascade;
use hylla_remote_link::client::{ClientConfig, ClientError, SealedClient};
use hylla_remote_link::handshake::{Initiator, StaticKeypair, KEY_LEN};
use hylla_remote_link::link::PairingLink;
use hylla_remote_link::record::Inbound;
use tauri::{AppHandle, Runtime};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

use super::link_store::{LinkStore, LinkTtls};
use super::server::{start_if_declared, RemoteError, RemoteServer, MAX_WRITE_BUFFER};

pub(crate) const TTLS: LinkTtls = LinkTtls {
    offer: Duration::from_secs(600),
    device: Duration::from_secs(3600),
};

/// A running server whose link store lives in a temp dir that lives as long.
pub(crate) struct Served {
    server: RemoteServer,
    _dir: tempfile::TempDir,
}

impl Deref for Served {
    type Target = RemoteServer;
    fn deref(&self) -> &RemoteServer {
        &self.server
    }
}

impl fmt::Debug for Served {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.server.fmt(f)
    }
}

pub(crate) fn store_in(dir: &std::path::Path) -> LinkStore {
    LinkStore::load_or_create_at(dir, TTLS).expect("a temp link store opens")
}

pub(crate) async fn serve<R: Runtime>(
    cascade: &Cascade,
    app: &AppHandle<R>,
) -> Result<Option<Served>, RemoteError> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let store = store_in(dir.path());
    Ok(start_if_declared(cascade, store, app)
        .await?
        .map(|server| Served { server, _dir: dir }))
}

pub(crate) fn config(path: &str) -> ClientConfig {
    ClientConfig {
        path: path.to_owned(),
        max_frame: MAX_WRITE_BUFFER,
        handshake_timeout: Duration::from_secs(10),
    }
}

/// The link the pairing panel would show now.
pub(crate) fn pairing_link(server: &RemoteServer) -> PairingLink {
    let shown = server
        .pairing(SystemTime::now())
        .expect("a pairing link")
        .link();
    PairingLink::parse(&shown).expect("the shown link parses")
}

/// A sealed close's code and reason; any other end is code 0 and the error.
pub(crate) type Ended = (u16, String);

fn ended(e: ClientError) -> Ended {
    match e {
        ClientError::Rejected { code, reason } => (code, reason),
        other => (0, other.to_string()),
    }
}

pub(crate) struct Phone {
    client: SealedClient,
    pub(crate) key: StaticKeypair,
}

impl Phone {
    /// A fresh phone key PAIRed from the server's current pairing link.
    pub(crate) async fn pair(server: &RemoteServer, path: &str) -> Phone {
        let key = StaticKeypair::generate().expect("a phone key");
        Self::try_pair(&pairing_link(server), key, path)
            .await
            .unwrap_or_else(|e| panic!("the pairing was refused: {e:?}"))
    }

    pub(crate) async fn try_pair(
        link: &PairingLink,
        key: StaticKeypair,
        path: &str,
    ) -> Result<Phone, Ended> {
        let client = SealedClient::pair(link, &key, "test phone", &config(path))
            .await
            .map_err(ended)?;
        Ok(Phone { client, key })
    }

    pub(crate) async fn try_resume(
        addr: SocketAddr,
        desktop: &[u8; KEY_LEN],
        key: StaticKeypair,
        path: &str,
    ) -> Result<Phone, Ended> {
        let client = SealedClient::resume(addr, desktop, &key, &config(path))
            .await
            .map_err(ended)?;
        Ok(Phone { client, key })
    }

    pub(crate) fn desktop(&self) -> [u8; KEY_LEN] {
        *self.client.session().remote_static()
    }

    pub(crate) async fn send(&mut self, frame: &[u8]) {
        self.client.send(frame).await.expect("the frame is sent");
    }

    /// The next whole frame, or how the link ended. Unbounded, like the
    /// phone's own read: callers bound it.
    pub(crate) async fn recv(&mut self) -> Result<Vec<u8>, Ended> {
        match self.client.recv().await {
            Ok(Inbound::Frame(frame)) => Ok(frame),
            Ok(Inbound::Close { code, reason }) => Err((code, reason)),
            Err(e) => Err(ended(e)),
        }
    }

    pub(crate) async fn close(self) {
        self.client
            .close(1000, "done")
            .await
            .expect("the close handshake completes");
    }
}

/// A raw WebSocket carrying `origin`, then a RESUME hello: what a browser
/// page holding an enrolled key would see. `Ok` is the desktop's reply.
pub(crate) async fn resume_hello_from(
    addr: SocketAddr,
    path: &str,
    origin: &str,
    key: &StaticKeypair,
    desktop: &[u8; KEY_LEN],
) -> Result<(), Ended> {
    let mut request = format!("ws://{addr}{path}")
        .into_client_request()
        .expect("a request");
    request
        .headers_mut()
        .insert("Origin", origin.parse().expect("an origin"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("the upgrade");
    let (_, hello) = Initiator::resume(key, desktop, path.as_bytes()).expect("a hello");
    ws.send(Message::Binary(hello.into()))
        .await
        .expect("the hello");
    first_answer(&mut ws).await
}

/// What the desktop answers `first` with, sent as the first message.
pub(crate) async fn answer_to(addr: SocketAddr, path: &str, first: Message) -> Result<(), Ended> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    ws.send(first).await.expect("the first message");
    first_answer(&mut ws).await
}

/// A connection that sends nothing: what the desktop does at its bound.
pub(crate) async fn answer_to_silence(addr: SocketAddr, path: &str) -> Result<(), Ended> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    first_answer(&mut ws).await
}

async fn first_answer(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<(), Ended> {
    match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
        Ok(Some(Ok(Message::Binary(_)))) => Ok(()),
        Ok(Some(Ok(Message::Close(Some(f))))) => Err((u16::from(f.code), f.reason.to_string())),
        other => Err((0, format!("{other:?}"))),
    }
}

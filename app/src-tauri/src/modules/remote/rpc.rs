//! Authenticated request/response calls beside the terminal stream: the phone
//! runs the desktop UI and every command it invokes runs here.

mod channel;
mod cmd_fs;
mod cmd_git;
mod cmd_hylla;
mod cmd_misc;
mod events;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "channel and event frames are sent by the units that stream"
    )
)]
mod frames;
mod pty;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use hylla_config::Cascade;
use serde_json::{Map, Value};
use tauri::{AppHandle, Runtime};
use tokio::sync::watch;

use super::auth::{CLOSE_REJECTED, REJECTED_REASON};
use super::server::{upgrade, RemoteError, Shared};
use super::terminal::{close, finish_close, revoked};
use frames::{DesktopFrame, PhoneFrame};

/// Commands a paired phone may invoke: exact names, or `prefix|*` for every
/// command of one plugin. Required once a bind is declared.
pub const COMMANDS_KEY: &str = "remote_terminal.commands";

// Post-auth closes: the client has proven the token, so each may say what it is.
const CLOSE_REVOKED: (u16, &str) = (CLOSE_REJECTED, REJECTED_REASON);
const CLOSE_UNSUPPORTED: (u16, &str) = (1003, "unsupported");
const CLOSE_INVALID_FRAME: (u16, &str) = (1007, "invalid_frame");
/// An answer that cannot even be framed as ERR leaves the call unanswerable.
const CLOSE_UNANSWERABLE: (u16, &str) = (1011, "unanswerable");

/// What the phone sent with the command.
#[allow(
    dead_code,
    reason = "each group's arms read the shapes their commands take"
)]
enum Args {
    Json(Map<String, Value>),
    Raw {
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
}

#[allow(
    dead_code,
    reason = "raw replies are built by the groups whose commands return bytes"
)]
enum Reply {
    Json(Value),
    Raw(Vec<u8>),
}

type ArmFuture = Pin<Box<dyn Future<Output = Result<Reply, String>> + Send>>;
type Arm = Box<dyn Fn(Args) -> ArmFuture + Send + Sync>;

/// Filled by each group's `register`, so adding a command never edits this file.
#[derive(Default)]
struct Table {
    arms: HashMap<&'static str, Arm>,
}

impl Table {
    fn add<F, Fut>(&mut self, cmd: &'static str, arm: F)
    where
        F: Fn(Args) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply, String>> + Send + 'static,
    {
        let previous = self
            .arms
            .insert(cmd, Box::new(move |args| Box::pin(arm(args))));
        // Two arms for one name means one of them silently never runs.
        assert!(
            previous.is_none(),
            "rpc command {cmd:?} is registered twice"
        );
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Declared {
    Many(Vec<String>),
    Listed(String),
}

#[derive(Debug)]
struct Allowlist {
    exact: HashSet<String>,
    /// Each ends in `|`, so `plugin:fs|*` never admits `plugin:fsx|read`.
    prefixes: Vec<String>,
}

impl Allowlist {
    fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        let declared = cascade
            .resolve_optional::<Declared>(COMMANDS_KEY)
            .map_err(RemoteError::Config)?
            .ok_or(RemoteError::Undeclared { key: COMMANDS_KEY })?
            .value;
        let entries = match declared {
            Declared::Many(list) => list,
            Declared::Listed(text) => text.split(',').map(str::to_owned).collect(),
        };
        let mut allow = Self {
            exact: HashSet::new(),
            prefixes: Vec::new(),
        };
        for entry in entries {
            let entry = entry.trim();
            let invalid = |reason| RemoteError::InvalidLimit {
                key: COMMANDS_KEY,
                value: entry.to_owned(),
                reason,
            };
            if entry.is_empty() {
                return Err(invalid("empty entry"));
            }
            match entry.strip_suffix("|*") {
                Some(prefix) if !prefix.is_empty() && !prefix.contains('*') => {
                    allow.prefixes.push(format!("{prefix}|"));
                }
                Some(_) => return Err(invalid("a `|*` pattern needs a plain prefix")),
                None if entry.contains('*') => {
                    return Err(invalid("`*` is only allowed as a trailing `|*`"))
                }
                None => {
                    allow.exact.insert(entry.to_owned());
                }
            }
        }
        Ok(allow)
    }

    fn admits(&self, cmd: &str) -> bool {
        self.exact.contains(cmd)
            || self
                .prefixes
                .iter()
                .any(|p| cmd.len() > p.len() && cmd.starts_with(p.as_str()))
    }
}

/// The declared allowlist over the compiled arms. Built before the socket is
/// bound, so a bad declaration refuses the launch rather than a later call.
pub(super) struct Dispatcher {
    allow: Allowlist,
    arms: HashMap<&'static str, Arm>,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher")
            .field("allow", &self.allow)
            .field("arms", &self.arms.len())
            .finish()
    }
}

impl Dispatcher {
    pub(super) fn declared<R: Runtime>(
        cascade: &Cascade,
        app: &AppHandle<R>,
    ) -> Result<Self, RemoteError> {
        let allow = Allowlist::declared(cascade)?;
        let mut table = Table::default();
        channel::register(&mut table, app);
        cmd_fs::register(&mut table, app);
        cmd_git::register(&mut table, app);
        cmd_hylla::register(&mut table, app);
        cmd_misc::register(&mut table, app);
        events::register(&mut table, app);
        pty::register(&mut table, app);
        Ok(Self {
            allow,
            arms: table.arms,
        })
    }

    async fn dispatch(&self, call: PhoneFrame) -> (u32, Result<Reply, String>) {
        let (id, cmd, args) = match call {
            PhoneFrame::Call { id, cmd, args } => (id, cmd, Args::Json(args)),
            PhoneFrame::CallRaw {
                id,
                cmd,
                headers,
                body,
            } => (id, cmd, Args::Raw { headers, body }),
        };
        if !self.allow.admits(&cmd) {
            return (
                id,
                Err(format!("{cmd:?} is not declared in {COMMANDS_KEY}")),
            );
        }
        let Some(arm) = self.arms.get(cmd.as_str()) else {
            return (
                id,
                Err(format!(
                    "{cmd:?} is declared in {COMMANDS_KEY} but is not yet remotable"
                )),
            );
        };
        (id, arm(args).await)
    }
}

pub(super) async fn handle(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    upgrade(shared, &headers, ws, |socket, shared, epoch| {
        serve(socket, shared.rpc.clone(), epoch)
    })
}

/// `epoch` must have been subscribed while the admitting secret was current,
/// so a re-key between admission and here still ends the connection.
async fn serve(mut socket: WebSocket, rpc: Arc<Dispatcher>, mut epoch: watch::Receiver<u64>) {
    loop {
        let frame = tokio::select! {
            () = revoked(&mut epoch) => return close(&mut socket, CLOSE_REVOKED).await,
            frame = socket.recv() => frame,
        };
        let bytes = match frame {
            Some(Ok(Message::Binary(bytes))) => bytes,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Text(_))) => return close(&mut socket, CLOSE_UNSUPPORTED).await,
            Some(Ok(Message::Close(_))) => return finish_close(socket).await,
            Some(Err(_)) | None => return,
        };
        let call = match PhoneFrame::decode(&bytes) {
            Ok(call) => call,
            Err(e) => {
                log::debug!("remote rpc: refused a frame: {e}");
                return close(&mut socket, CLOSE_INVALID_FRAME).await;
            }
        };
        let (id, outcome) = tokio::select! {
            () = revoked(&mut epoch) => return close(&mut socket, CLOSE_REVOKED).await,
            answered = rpc.dispatch(call) => answered,
        };
        let Some(answer) = answer_frame(id, outcome) else {
            return close(&mut socket, CLOSE_UNANSWERABLE).await;
        };
        if socket.send(Message::Binary(answer.into())).await.is_err() {
            return;
        }
    }
}

/// A reply too large to frame still reaches the phone, as ERR on its call id.
fn answer_frame(id: u32, outcome: Result<Reply, String>) -> Option<Vec<u8>> {
    let frame = match outcome {
        Ok(Reply::Json(value)) => DesktopFrame::OkJson { id, value },
        Ok(Reply::Raw(bytes)) => DesktopFrame::OkRaw { id, bytes },
        Err(message) => DesktopFrame::Error { id, message },
    };
    match frame.encode() {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            log::debug!("remote rpc: call id={id} answered with ERR: {e}");
            DesktopFrame::Error {
                id,
                message: e.to_string(),
            }
            .encode()
            .ok()
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::net::SocketAddr;
    use std::time::Duration;

    use futures_util::{SinkExt, StreamExt};
    use hylla_config::{Cascade, Layer};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

    use super::frames::{DesktopFrame, PhoneFrame};
    use super::COMMANDS_KEY;
    use crate::modules::remote::{mock_app_handle, start_if_declared, RemoteAuth, RemoteServer};

    type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    const ORIGIN: &str = "tauri://localhost";
    const SECRET: [u8; 32] = [9; 32];
    const COMMANDS_ENV: &str = "HYLLA_REMOTE_TERMINAL__COMMANDS";

    fn declaration(commands: Option<&str>) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
            ]
            .into_iter()
            .chain(commands.map(|c| (COMMANDS_ENV, c)))
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    async fn start(commands: Option<&str>) -> Result<Option<RemoteServer>, String> {
        start_if_declared(
            &declaration(commands),
            RemoteAuth::from_bytes(SECRET),
            &mock_app_handle(),
        )
        .await
        .map_err(|e| e.to_string())
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The upgrade plus AUTH; the answer to AUTH is whatever comes next.
    async fn phone(addr: SocketAddr, origin: &str, secret: [u8; 32]) -> Ws {
        let mut request = format!("ws://{addr}/rpc")
            .into_client_request()
            .expect("a client request");
        request
            .headers_mut()
            .insert("Origin", origin.parse().expect("an origin"));
        let (mut ws, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("the upgrade");
        let mut auth = vec![0x01, 0x01];
        auth.extend_from_slice(hex(&secret).as_bytes());
        ws.send(WsMessage::Binary(auth.into()))
            .await
            .expect("the AUTH frame");
        ws
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Answer {
        Frame(DesktopFrame),
        Closed(u16, String),
        Other(String),
    }

    async fn next(ws: &mut Ws) -> Answer {
        match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => match DesktopFrame::decode(&b) {
                Ok(frame) => Answer::Frame(frame),
                Err(e) => Answer::Other(format!("undecodable: {e}")),
            },
            Ok(Some(Ok(WsMessage::Close(Some(f))))) => {
                Answer::Closed(u16::from(f.code), f.reason.to_string())
            }
            other => Answer::Other(format!("{other:?}")),
        }
    }

    async fn call(ws: &mut Ws, frame: PhoneFrame) -> Answer {
        let bytes = frame.encode().expect("the CALL encodes");
        ws.send(WsMessage::Binary(bytes.into()))
            .await
            .expect("the CALL is sent");
        next(ws).await
    }

    fn plain(id: u32, cmd: &str) -> PhoneFrame {
        PhoneFrame::Call {
            id,
            cmd: cmd.to_owned(),
            args: serde_json::Map::new(),
        }
    }

    fn err_naming(answer: &Answer, id: u32, needles: &[&str]) -> bool {
        matches!(answer, Answer::Frame(DesktopFrame::Error { id: got, message })
            if *got == id && needles.iter().all(|n| message.contains(n)))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_undeclared_command_is_refused_naming_remote_terminal_commands_and_a_declared_pty_shell_name_answers(
    ) {
        let server = start(Some("pty_list_shells, plugin:dialog|*"))
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let direct = serde_json::to_value(crate::modules::pty::pty_list_shells())
            .expect("the direct answer serializes");

        let mut ws = phone(addr, ORIGIN, SECRET).await;
        let shells = call(&mut ws, plain(1, "pty_list_shells")).await;
        let raw = call(
            &mut ws,
            PhoneFrame::CallRaw {
                id: 2,
                cmd: "pty_list_shells".to_owned(),
                headers: Vec::new(),
                body: Vec::new(),
            },
        )
        .await;
        let undeclared = call(&mut ws, plain(3, "secrets_get")).await;
        let unimplemented = call(&mut ws, plain(4, "plugin:dialog|open")).await;
        let bare_prefix = call(&mut ws, plain(5, "plugin:dialog|")).await;

        let foreign = next(&mut phone(addr, "http://evil.example", SECRET).await).await;
        let wrong_token = next(&mut phone(addr, ORIGIN, [8; 32]).await).await;
        server.rekey(RemoteAuth::from_bytes([6; 32]));
        let revoked = next(&mut ws).await;

        let rejected = Answer::Closed(4000, "rejected".to_owned());
        assert_eq!(
            (
                shells,
                raw,
                err_naming(
                    &undeclared,
                    3,
                    &["\"secrets_get\"", "is not declared in", COMMANDS_KEY]
                ),
                err_naming(
                    &unimplemented,
                    4,
                    &["\"plugin:dialog|open\"", COMMANDS_KEY, "not yet remotable"]
                ),
                err_naming(&bare_prefix, 5, &["\"plugin:dialog|\"", "is not declared in"]),
                foreign,
                wrong_token,
                revoked,
            ),
            (
                Answer::Frame(DesktopFrame::OkJson {
                    id: 1,
                    value: direct.clone()
                }),
                Answer::Frame(DesktopFrame::OkJson {
                    id: 2,
                    value: direct
                }),
                true,
                true,
                true,
                rejected.clone(),
                rejected.clone(),
                rejected,
            ),
            "undeclared {undeclared:?}\nunimplemented {unimplemented:?}\nbare prefix {bare_prefix:?}"
        );
    }

    /// The example is what operators copy, so its list must parse and must keep
    /// out what the plan excludes.
    #[test]
    fn the_documented_example_list_parses_and_keeps_out_secrets_and_close_all() {
        let example = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/examples/desktop-settings.toml");
        let mut declared = Cascade::new();
        declared.push(Layer::from_file(&example).expect("the example parses"));
        let allow = super::Allowlist::declared(&declared).expect("the example list is valid");
        let admitted = |cmd: &str| allow.admits(cmd);

        assert_eq!(
            (
                admitted("pty_list_shells"),
                admitted("plugin:event|listen"),
                admitted("secrets_get"),
                admitted("secrets_get_all"),
                admitted("pty_close_all"),
                admitted("open_settings_window"),
                admitted("remote_pairing_show"),
                admitted("plugin:process|restart"),
            ),
            (true, true, false, false, false, false, false, false),
        );
    }

    #[tokio::test]
    async fn a_declared_bind_without_remote_terminal_commands_refuses_the_launch_naming_it() {
        let refusal = |got: Result<Option<RemoteServer>, String>| match got {
            Ok(server) => format!("started: {server:?}"),
            Err(e) => e,
        };
        let absent = refusal(start(None).await);
        let empty_entry = refusal(start(Some("pty_list_shells,")).await);
        let inner_star = refusal(start(Some("pty_*")).await);
        let bare_star = refusal(start(Some("|*")).await);
        let whole = start(Some("pty_list_shells,plugin:event|*")).await;

        assert_eq!(
            (
                absent.contains(COMMANDS_KEY),
                empty_entry.contains(COMMANDS_KEY),
                inner_star.contains(COMMANDS_KEY) && inner_star.contains("pty_*"),
                bare_star.contains(COMMANDS_KEY),
                matches!(whole, Ok(Some(_))),
            ),
            (true, true, true, true, true),
            "{absent}\n{empty_entry}\n{inner_star}\n{bare_star}\n{whole:?}"
        );
    }
}

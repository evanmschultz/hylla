//! The authenticated session surface (SESSIONS, ATTACH, output, input).

use axum::extract::ws::{CloseFrame, Message, WebSocket};

/// Post-auth, so deliberately outside the uniform pre-auth class: a client
/// that sees it knows its credentials were accepted.
const CLOSE_NOT_IMPLEMENTED: u16 = 4501;

pub(super) async fn serve_authenticated(mut socket: WebSocket) {
    let close = Message::Close(Some(CloseFrame {
        code: CLOSE_NOT_IMPLEMENTED,
        reason: "not_implemented".into(),
    }));
    // A peer that already hung up has nothing left to be told.
    let _ = socket.send(close).await;
}

//! Authenticated request/response calls beside the terminal stream.

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the /rpc endpoint is the first consumer")
)]
mod frames;

use axum::http::StatusCode;

pub(super) async fn handle() -> StatusCode {
    StatusCode::NOT_IMPLEMENTED
}

//! The peer and channel share a name lock. No stdio or elapsed-time fallback.
use super::{as_the_cli_prints, serve_fixture, server};
use crate::{HyllaServer, ServeStdioError, board_channel::BoardChannel};
use hylla_work::Author;
use rmcp::ServiceExt as _;
use std::{path::Path, time::Duration};

async fn named(dir: &Path) -> HyllaServer {
    let db = hylla_settings::SettingsDb::open(
        camino::Utf8PathBuf::from_path_buf(dir.join("settings.db")).expect("path"),
    )
    .await
    .expect("settings");
    let claim = hylla_settings::claim_board_name(dir, "planner").expect("free name");
    let channel = BoardChannel::new(
        Duration::from_secs(1),
        Author::new("planner").expect("author"),
        None,
    )
    .holding(claim);
    server().await.with_settings(db).with_board_channel(channel)
}

#[tokio::test]
async fn a_serve_that_never_starts_records_no_board_name() {
    let dir = tempfile::tempdir().expect("dir");
    let server = named(dir.path()).await;
    let settings = server.settings.clone().expect("settings");
    let (client, pipe) = tokio::io::duplex(4096);
    drop(client);
    let error = server.serve(pipe).await.expect_err("no handshake");
    let said = ServeStdioError::Initialize(Box::new(error)).to_string();
    assert!(said.contains("could not start a session"), "{said}");
    assert!(settings.board_identities().await.expect("names").is_empty());
    let (running, client) = serve_fixture(named(dir.path()).await, 65536).await;
    drop(client);
    running.waiting().await.expect("join");
    let names = settings.board_identities().await.expect("names");
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name, "planner");
}

#[tokio::test]
async fn a_serve_whose_start_fails_says_why_in_one_plain_line() {
    use tokio::io::AsyncWriteExt as _;
    for (bytes, cause) in [
        ("", "the client closed the connection"),
        // A notification before the first request is ignored. EOF ends the wait.
        (
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "the client closed the connection",
        ),
        // An unsolicited reply, unlike a notification, is a bad handshake.
        (
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n",
            "did not ask to start a session",
        ),
    ] {
        let (mut client, pipe) = tokio::io::duplex(4096);
        client.write_all(bytes.as_bytes()).await.expect("write");
        drop(client);
        let err = server().await.serve(pipe).await.expect_err("bad start");
        let text = as_the_cli_prints(&ServeStdioError::Initialize(Box::new(err)));
        assert_eq!(text.lines().count(), 1);
        assert_eq!(text.matches(cause).count(), 1, "{text}");
        assert!(
            text.contains("could not start a session") && text.ends_with("(/mcp)"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn a_serve_whose_transport_dies_with_stdin_open_exits_and_frees_its_name() {
    let dir = tempfile::tempdir().expect("dir");
    let (running, mut client) = serve_fixture(named(dir.path()).await, 65536).await;
    assert!(hylla_settings::claim_board_name(dir.path(), "planner").is_err());
    drop(client.reads.take());
    client.send(&serde_json::json!({"jsonrpc":"2.0"})).await;
    crate::session_ended(running.waiting().await.expect("join")).expect("closed");
    assert!(client.writes.is_some());
    let _again = hylla_settings::claim_board_name(dir.path(), "planner").expect("free name");
}

fn unread_client() -> String {
    let dir = tempfile::tempdir().expect("dir");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("serve runtime");
    let (client, result) = runtime.block_on(async {
        let (running, mut client) = serve_fixture(named(dir.path()).await, 65536).await;
        assert!(hylla_settings::claim_board_name(dir.path(), "planner").is_err());
        drop(client.reads.take());
        let peer = running.peer().clone();
        let result = crate::supervise(running, async move {
            peer.notify_tool_list_changed()
                .await
                .map_err(crate::board_channel::BoardChannelError::Send)
        })
        .await
        .expect_err("failed write");
        (client, result)
    });
    // The CLI exits after supervision fails. End its tasks, not the client's input.
    drop(runtime);
    assert!(client.writes.is_some());
    let _again = hylla_settings::claim_board_name(dir.path(), "planner").expect("free name");
    as_the_cli_prints(&result)
}

#[test]
fn an_idle_client_still_sees_the_serve_end_and_its_name_freed() {
    let said = unread_client();
    assert_eq!(said.lines().count(), 1);
    assert!(
        said.contains("board channel could not send an event"),
        "{said}"
    );
}

#[test]
fn a_serve_that_cannot_write_its_channel_says_why_in_one_plain_line() {
    let line = unread_client();
    assert!(!line.contains("::") && !line.contains('<'), "{line}");
    assert_eq!(
        line.to_lowercase().matches("broken pipe").count(),
        1,
        "{line}"
    );
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
}

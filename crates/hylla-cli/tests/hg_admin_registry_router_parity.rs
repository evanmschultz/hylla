//! Live advertisement oracle for the construction-stage administrative MCP surface.
//!
//! The served side comes from a real unbound `hylla serve` session. The other
//! side is the linked `hylla_mcp::registry::REGISTRY` from this same build. The
//! comparison reports both set differences so a routed-but-unregistered tool
//! and a registered ghost remain distinguishable.

use std::collections::BTreeSet;
use std::process::{Command, Stdio};

use serde_json::json;

mod common;

use common::{ServeIo, response_ceiling, send_line};

/// Drains every `tools/list` page into one sorted wire-name set.
fn drain_tool_names(
    child: &mut std::process::Child,
    stdin: &mut impl std::io::Write,
    io: &ServeIo,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut cursor: Option<String> = None;
    let mut request_id = 2_u64;

    loop {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
        send_line(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "method": "tools/list",
                "params": params,
            }),
        );
        request_id += 1;

        let response = io.recv_response(child, response_ceiling());
        let tools = response["result"]["tools"].as_array().unwrap_or_else(|| {
            panic!("tools/list response missing result.tools array: {response}")
        });
        for tool in tools {
            let name = tool["name"]
                .as_str()
                .unwrap_or_else(|| panic!("tools/list entry missing string name: {tool}"));
            names.insert(name.to_owned());
        }

        cursor = response["result"]["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            return names;
        }
    }
}

#[test]
fn admin_registry_matches_served_router() {
    println!("selected 1");

    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // Serve resolves this declaration but never dials it: the oracle
            // only initializes and lists tools.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write serve config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn unbound hylla serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let io = ServeIo::attach(&mut child);

    send_line(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "hg-admin-parity", "version": "0.1.0"},
            },
        }),
    );
    let initialized = io.recv_response(&mut child, response_ceiling());
    assert!(
        initialized.get("result").is_some(),
        "initialize did not succeed: {initialized}"
    );
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );

    let served = drain_tool_names(&mut child, &mut stdin, &io);
    drop(stdin);
    let status = child.wait().expect("wait for hylla serve EOF shutdown");
    assert!(status.success(), "hylla serve exited non-zero: {status:?}");
    io.join();

    let served_admin: BTreeSet<String> = served
        .into_iter()
        .filter(|name| name.starts_with("hylla_admin_"))
        .collect();
    for family in ["prompt_", "group_", "workflow_", "harness_", "routes_"] {
        let prefix = format!("hylla_admin_{family}");
        assert!(
            served_admin.iter().any(|name| name.starts_with(&prefix)),
            "served admin population is missing required family prefix {prefix:?}: \
             {served_admin:?}"
        );
    }

    let registered_admin: BTreeSet<String> = hylla_mcp::registry::REGISTRY
        .iter()
        .filter(|spec| !spec.planned && spec.wire_name.starts_with("hylla_admin_"))
        .map(|spec| spec.wire_name.to_owned())
        .collect();
    let served_only: Vec<_> = served_admin
        .difference(&registered_admin)
        .cloned()
        .collect();
    let registry_only: Vec<_> = registered_admin
        .difference(&served_admin)
        .cloned()
        .collect();

    assert!(
        served_only.is_empty() && registry_only.is_empty(),
        "admin registry/served-router equality failed\nserved-only: {served_only:?}\n\
         registry-only: {registry_only:?}"
    );

    println!("executed 1");
}

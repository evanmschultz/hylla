//! Opt-in two-call measurement over one real stdio server and fresh storage.

use std::process::Stdio;
use std::time::Instant;

use serde_json::{Value, json};

use crate::common;
use crate::settings_rows;

fn request(
    io: &common::ServeIo,
    child: &mut std::process::Child,
    id: u64,
    deadline: Instant,
) -> Result<Value, String> {
    loop {
        let message = io.recv_until(child, deadline)?;
        if message.get("id") == Some(&json!(id)) {
            return Ok(message);
        }
        println!("MCP_MEASURE_EVENT {message}");
    }
}

#[test]
fn an_expired_measurement_deadline_is_not_a_product_outcome() {
    let root = tempfile::tempdir().expect("fresh expiry fixture");
    let mut child = settings_rows::hylla(root.path())
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("owned serve");
    let stdin = child.stdin.take().unwrap();
    let io = common::ServeIo::attach(&mut child);
    let failure = io.recv_until(&mut child, Instant::now()).unwrap_err();
    assert_eq!(failure, "harness bound expired");
    drop(stdin);
    if child.try_wait().unwrap().is_none() {
        child.kill().expect("stop exact owned serve");
    }
    child.wait().expect("reap owned serve");
    let _stderr = io.join_with_stderr();
    assert!(
        child.try_wait().unwrap().is_some(),
        "owned serve was not reaped"
    );
}

#[test]
#[ignore = "requires HYLLA_MEASURE_INGEST_ARGS and an explicitly declared measurement input"]
fn two_ingests_in_one_throwaway_serve() {
    let mut arguments: Value = serde_json::from_str(
        &std::env::var("HYLLA_MEASURE_INGEST_ARGS")
            .expect("declare HYLLA_MEASURE_INGEST_ARGS as the supported hylla_ingest arguments"),
    )
    .expect("ingest arguments JSON");
    let object = arguments.as_object_mut().expect("ingest arguments object");
    assert_eq!(
        object.get("mode"),
        Some(&json!("structural")),
        "this measurement declares no embedding route"
    );
    assert!(
        !object.contains_key("blob_root"),
        "blob_root belongs to the fresh measurement root"
    );
    for field in [
        "repo",
        "artifact_id",
        "branch",
        "version",
        "artifact_type",
        "prompt_profile",
    ] {
        assert!(
            object.get(field).is_some_and(Value::is_string),
            "declare {field}"
        );
    }
    let root = tempfile::tempdir().expect("fresh measurement root");
    let data = root.path().join("state");
    settings_rows::declare_corpus(&data, root.path().join("corpus.db").to_str().unwrap());
    let settings = tokio::runtime::Runtime::new().unwrap().block_on(async {
        let path = camino::Utf8PathBuf::from_path_buf(data.join("settings.db")).unwrap();
        let settings = hylla_settings::SettingsDb::open(path).await.unwrap();
        hylla_workflow::seed_shipped_defaults(&settings)
            .await
            .unwrap();
        if let Some(raw) = std::env::var_os("HYLLA_MEASURE_READY_DEADLINE_MS") {
            let value: u64 = raw
                .to_str()
                .expect("UTF-8 ready override")
                .parse()
                .expect("ready override milliseconds");
            let mut bounds = settings
                .lsp_session_bounds()
                .await
                .unwrap()
                .expect("seeded bounds");
            bounds.ready_deadline_ms = value;
            settings
                .lsp_session_bounds_set(&bounds)
                .await
                .expect("declare diagnostic bounds");
            println!(
                "MCP_MEASURE_DIAGNOSTIC {}",
                json!({
                    "scope":"session-wide", "ready_deadline_ms":value,
                    "label":"diagnostic only; not a product-default fix"
                })
            );
        }
        println!(
            "MCP_MEASURE_BOUNDS {}",
            serde_json::to_value(settings.lsp_session_bounds().await.unwrap()).unwrap()
        );
        println!(
            "MCP_MEASURE_POOL {}",
            serde_json::to_value(settings.lsp_session_pool().await.unwrap()).unwrap()
        );
        let declarations = settings.lsp_declarations(None).await.unwrap();
        for declaration in declarations.items {
            for (candidate, server) in declaration.candidates().iter().enumerate() {
                println!(
                    "MCP_MEASURE_QUERY_BOUNDS {}",
                    json!({
                        "language":declaration.language(), "candidate":candidate,
                        "query_bounds":server.query_bounds
                    })
                );
            }
        }
        settings
    });
    drop(settings);
    let outer_secs: u64 = std::env::var("HYLLA_MEASURE_OUTER_SECS")
        .expect("declare measurement-only outer bound seconds")
        .parse()
        .expect("positive outer bound seconds");
    assert!(outer_secs > 0, "outer bound must be positive");
    let versions: [String; 2] = serde_json::from_str(
        &std::env::var("HYLLA_MEASURE_VERSIONS").expect("declare the two release versions"),
    )
    .expect("two release version strings");
    let shutdown_secs: u64 = std::env::var("HYLLA_MEASURE_SHUTDOWN_SECS")
        .expect("declare measurement shutdown grace seconds")
        .parse()
        .expect("positive shutdown grace seconds");
    assert!(shutdown_secs > 0, "shutdown grace must be positive");
    println!(
        "MCP_MEASURE_HARNESS_BOUNDS {}",
        json!({"outer_secs":outer_secs,"shutdown_secs":shutdown_secs})
    );
    let total = Instant::now();
    let deadline = total
        .checked_add(std::time::Duration::from_secs(outer_secs))
        .expect("representable measurement deadline");
    let mut child = settings_rows::hylla(&data)
        .env("RUST_LOG", "debug")
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn owned measurement serve");
    let mut stdin = child.stdin.take().expect("stdin");
    let io = common::ServeIo::attach(&mut child);
    common::send_line(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},
            "clientInfo":{"name":"ingest-measure","version":"0.0.1"}
        }}),
    );
    let initialized = request(&io, &mut child, 1, deadline);
    let mut failure = match initialized {
        Ok(value) if value.get("error").is_none() => None,
        other => Some(format!("initialize: {other:?}")),
    };
    if failure.is_none() {
        common::send_line(
            &mut stdin,
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        );
    }
    println!("MCP_MEASURE_INPUT {arguments}");
    println!("MCP_MEASURE_VERSION_NOTE a07=GitOrdinal pair=SemverDecimal");
    let mut outcomes = Vec::new();
    for (id, version) in [2, 3].into_iter().zip(versions) {
        if failure.is_some() {
            break;
        }
        arguments["version"] = json!(version);
        let started = Instant::now();
        common::send_line(
            &mut stdin,
            &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":"hylla_ingest","arguments":arguments
            }}),
        );
        match request(&io, &mut child, id, deadline) {
            Ok(outcome) => {
                println!(
                    "MCP_MEASURE_CALL {}",
                    json!({"call":id - 1,"arguments":arguments,"wall_ms":started.elapsed().as_millis(),"outcome":outcome})
                );
                outcomes.push(outcome);
            }
            Err(error) => {
                println!(
                    "MCP_MEASURE_HARNESS {}",
                    json!({"call":id - 1,"error":error})
                );
                failure = Some(error);
            }
        }
    }
    // Closing the client transport lets the owned server close its language-server pool.
    drop(stdin);
    let shutdown_deadline = Instant::now()
        .checked_add(std::time::Duration::from_secs(shutdown_secs))
        .expect("representable shutdown deadline");
    let mut forced = false;
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll owned serve") {
            break status;
        }
        if Instant::now() >= shutdown_deadline {
            failure.get_or_insert_with(|| "harness bound expired during shutdown".to_owned());
            println!(
                "MCP_MEASURE_STOP {}",
                json!({"owned_serve_pid":child.id(),"reason":failure})
            );
            forced = true;
            child.kill().expect("stop exact owned serve");
            break child.wait().expect("reap owned serve");
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    };
    while !io.drains_finished() && Instant::now() < shutdown_deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let drain_complete = io.drains_finished();
    let (remaining, stderr) = if drain_complete {
        let remaining = io.remaining_after_exit();
        (remaining, io.join_with_stderr())
    } else {
        failure.get_or_insert_with(|| "harness drain bound expired".to_owned());
        (Vec::new(), io.stderr_so_far())
    };
    println!("MCP_MEASURE_STDERR\n{stderr}");
    println!(
        "MCP_MEASURE_END {}",
        json!({"wall_ms":total.elapsed().as_millis(),"status":status.code(),"remaining":remaining,
            "drain_complete":drain_complete,"language_servers_may_remain":forced || !drain_complete})
    );
    assert!(failure.is_none(), "measurement harness failed: {failure:?}");
    assert!(status.success(), "serve exit: {status}");
    assert_eq!(outcomes.len(), 2);
}

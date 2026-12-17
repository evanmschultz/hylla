//! The graph gate has a fixed read ceiling and no board identity.

use hylla_config::DATA_DIR_VAR;
use hylla_harness::{
    CardReach, CorpusScope, GateError, GateProgram, RunDir, SessionScope, SnapshotPin, ToolDef,
    UpstreamCommand, compile_session_overlay, load_mint_checked, materialize_authority_upstream,
    mint_and_seed, verify_narrows, verify_session_pins,
};
use serde_json::{Value, json};

use crate::graph_target::GraphTarget;
use crate::serve_binding::SERVE_SUBCOMMAND;

const SERVER: &str = "hylla_graph";

pub(crate) async fn graph_entry(
    run: &RunDir,
    program: &GateProgram,
    root: &str,
    tools: &[ToolDef],
    target: &GraphTarget,
) -> Result<Value, String> {
    // A settings override for a route must never widen the session's graph access.
    let base = hylla_settings::shipped_lagom_policies()
        .map_err(|err| err.to_string())?
        .into_iter()
        .find(|entry| entry.name == "graph-reader")
        .ok_or_else(|| "missing shipped graph-reader policy".to_owned())?
        .policy;
    if hylla_harness::kept_tools(tools, &base).len() != base.tools.len() {
        return Err("the server does not offer all graph reads".into());
    }
    let scope = SessionScope {
        session: format!("{}-graph", run.run_id()),
        corpus: Some(CorpusScope {
            artifact_id: target.artifact.clone(),
            branch: target.branch.clone(),
            snapshot: SnapshotPin::Concrete(target.snapshot),
        }),
        card: CardReach::Unbound,
        author: None,
    };
    let spawn = scope
        .spawn_scope()
        .ok_or_else(|| "graph connection needs a corpus".to_owned())?;
    let serve = UpstreamCommand {
        command: program.path().as_str().to_owned(),
        args: vec![SERVE_SUBCOMMAND.to_owned()],
        env: Vec::new(),
    };
    let refused = |err: GateError| err.to_string();
    let mut bound = materialize_authority_upstream(&spawn, &serve, None).map_err(refused)?;
    bound.args.push("--published-graph".into());
    let compiled = compile_session_overlay(&scope, &base, tools).map_err(refused)?;
    let graph = RunDir::new(run.root(), scope.session.clone())
        .seed()
        .await
        .map_err(|err| err.to_string())?;
    let mut gate = mint_and_seed(
        &graph,
        scope.session.clone(),
        &base,
        Some(&compiled.overlay),
        bound.clone(),
        SERVER,
        program,
    )
    .await
    .map_err(refused)?;
    let persisted = load_mint_checked(&gate.record_path, gate.record_digest)
        .await
        .map_err(refused)?;
    verify_narrows(tools, &base, &persisted.resolved.policy).map_err(refused)?;
    verify_session_pins(&scope, &base, tools, &persisted).map_err(refused)?;
    let recorded = &persisted.resolved.upstream;
    if recorded.command != bound.command || recorded.args != bound.args {
        return Err("the graph serve command differs from its verified launch scope".into());
    }

    let mut entry = gate.mcp_seed["mcpServers"][SERVER].take();
    entry["env"] = json!({(DATA_DIR_VAR): root});
    // The board run owns this subtree, including on a failed identity bind.
    let _ = graph.into_kept();
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use hylla_harness::{gate_invocation, kept_tools};

    use super::*;

    #[tokio::test]
    async fn graph_gate_has_its_own_record_but_lives_only_as_long_as_the_board_run() {
        let temp = tempfile::tempdir().expect("scratch folder");
        let board = RunDir::new(temp.path().to_str().expect("utf8"), "agent-example")
            .seed()
            .await
            .expect("board run");
        let program = GateProgram::new("/fixture/hylla").expect("absolute path");
        let target = GraphTarget {
            artifact: "example.org/project".into(),
            branch: "work".into(),
            snapshot: 3_000_000,
            message: String::new(),
        };
        let reads = [
            "hylla_search",
            "hylla_node_full",
            "hylla_graph_nav",
            "hylla_imports_find",
            "hylla_god_nodes",
            "hylla_shortest_path",
            "hylla_graph_stats",
            "hylla_query",
        ];
        let mut tools: Vec<_> = reads
            .iter()
            .map(|name| {
                ToolDef::new(
                    *name,
                    None,
                    json!({"type":"object", "properties": {
                        "artifact_id":{"type":"string"}, "branch":{"type":"string"},
                        "version_pin":{"type":"string"}, "reinforce":{"type":"boolean"}
                    }}),
                )
            })
            .collect();
        tools.push(ToolDef::new(
            "hylla_card_get",
            None,
            json!({"type":"object"}),
        ));
        let entry = graph_entry(board.as_ref(), &program, "/data", &tools, &target)
            .await
            .expect("graph gate");
        assert_eq!(entry["env"], json!({(DATA_DIR_VAR): "/data"}));
        let argv: Vec<_> = std::iter::once(&entry["command"])
            .chain(entry["args"].as_array().expect("gate arguments"))
            .map(|arg| OsString::from(arg.as_str().expect("string")))
            .collect();
        let gate = gate_invocation(&argv).expect("gate").expect("valid argv");
        assert_eq!(
            gate.upstream,
            [
                "/fixture/hylla",
                "serve",
                "--artifact-id",
                "example.org/project",
                "--branch",
                "work",
                "--version-pin",
                "snapshot:3000000",
                "--published-graph"
            ]
        );
        assert!(gate.record.starts_with(board.root()));
        assert!(!gate.record.starts_with(board.lagom()));
        let record = load_mint_checked(&gate.record, gate.record_digest)
            .await
            .expect("live graph mint");
        assert_eq!(
            kept_tools(&tools, &record.resolved.policy),
            reads.into_iter().map(String::from).collect()
        );
        drop(board);
        assert!(!gate.record.exists());
    }
}

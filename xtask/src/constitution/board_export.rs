//! Scratch proposals never alter an installed loading surface.

use super::board_pipeline::{self, McpBoard, McpTools, PipelineError};
use anyhow::{Context, Result, bail};
use hylla_runtime::upstream::{UpstreamCommand, UpstreamSession};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    argv: Vec<String>,
    cwd: PathBuf,
    timeout_ms: u64,
}

struct Tools(UpstreamSession);

impl McpTools for Tools {
    fn call(&mut self, name: &str, arguments: serde_json::Value) -> Result<String, PipelineError> {
        if !matches!(name, "hylla_card_get" | "hylla_board_entry_get") {
            return Err(PipelineError::Read(
                "export permits board reads only".into(),
            ));
        }
        let result = self
            .0
            .call_tool(name, arguments)
            .map_err(|e| PipelineError::Read(e.to_string()))?;
        serde_json::to_string(&result).map_err(|e| PipelineError::Read(e.to_string()))
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let [
        config_flag,
        config,
        source_flag,
        source,
        scratch_flag,
        scratch,
        out_flag,
        out,
    ] = args
    else {
        bail!(
            "usage: constitution board-propose --mcp <declaration.json> --source <card-key> --scratch-root <marker-root> --out <new-directory>"
        );
    };
    if config_flag != "--mcp"
        || source_flag != "--source"
        || scratch_flag != "--scratch-root"
        || out_flag != "--out"
    {
        bail!("unexpected proposal arguments");
    }
    let declaration: Declaration = serde_json::from_slice(&fs::read(config)?)?;
    let Some((program, argv)) = declaration.argv.split_first() else {
        bail!("the MCP declaration needs an argv");
    };
    if !Path::new(program).is_absolute()
        || !declaration.cwd.is_absolute()
        || declaration.timeout_ms == 0
    {
        bail!("MCP program/cwd must be absolute and timeout_ms must be positive");
    }
    let root = fs::canonicalize(scratch)?;
    if !root.join(".hylla-scratch-root").is_file() {
        bail!("scratch root has no .hylla-scratch-root marker");
    }
    let target = Path::new(out);
    let parent = fs::canonicalize(target.parent().context("output needs a parent")?)?;
    let name = target
        .file_name()
        .context("output needs a directory name")?;
    if !parent.starts_with(&root) || parent == root && name == ".hylla-scratch-root" {
        bail!("output must be a new directory inside declared scratch");
    }
    let target = parent.join(name);
    if fs::symlink_metadata(&target).is_ok() {
        bail!("output already exists; partial proposals are kept, never overwritten");
    }
    let upstream = UpstreamCommand {
        command: program.clone(),
        args: argv.to_vec(),
        env: Vec::new(),
    };
    let session = UpstreamSession::open(
        &upstream,
        &declaration.cwd,
        Duration::from_millis(declaration.timeout_ms),
    )?;
    let mut board = McpBoard {
        tools: Tools(session),
    };
    let prepared = board_pipeline::propose(&mut board, source)
        .map_err(|e| anyhow::anyhow!("proposal refused: {e:?}"))?;
    for path in prepared.files().keys() {
        if !Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            bail!("renderer returned an unsafe relative path");
        }
    }
    prepared
        .revalidate(&mut board)
        .map_err(|e| anyhow::anyhow!("proposal drift: {e:?}"))?;
    fs::create_dir(&target)?;
    // Absence of proposal.json marks an interrupted, unpublished proposal. Keep it for diagnosis.
    for (relative, bytes) in prepared.files() {
        let path = target.join(relative);
        fs::create_dir_all(path.parent().context("artifact needs parent")?)?;
        fs::write(path, bytes)?;
    }
    let observed = prepared
        .files()
        .keys()
        .map(|relative| Ok((relative.clone(), fs::read(target.join(relative))?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    prepared
        .verify_artifacts(&observed)
        .map_err(|e| anyhow::anyhow!("artifact drift: {e:?}"))?;
    prepared
        .revalidate(&mut board)
        .map_err(|e| anyhow::anyhow!("publication refused: {e:?}"))?;
    let manifest = serde_json::json!({
        "mode": "proposal-only", "install_approved": false,
        "generation": prepared.manifest(),
    });
    fs::write(
        target.join("proposal.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    println!(
        "Proposal only; installation is not approved. {}",
        prepared.warning()
    );
    println!("{}", target.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_transport_performs_handshake_and_surfaces_board_refusal() {
        let script = "import json,sys\nfor line in sys.stdin:\n q=json.loads(line)\n if 'id' not in q: continue\n if q['method']=='initialize':\n  result={'protocolVersion':'2025-11-25','capabilities':{},'serverInfo':{'name':'fixture','version':'1'}}\n else:\n  assert q['method']=='tools/call'\n  assert q['params']=={'name':'hylla_card_get','arguments':{'card_id':'selection','include_threads':False}}\n  result={'isError':True,'content':[{'type':'text','text':'board access denied'}]}\n print(json.dumps({'jsonrpc':'2.0','id':q['id'],'result':result}),flush=True)\n";
        let command = UpstreamCommand {
            command: "/usr/bin/python3".into(),
            args: vec!["-I".into(), "-u".into(), "-c".into(), script.into()],
            env: Vec::new(),
        };
        let cwd = Path::new(env!("CARGO_MANIFEST_DIR"));
        let session = UpstreamSession::open(&command, cwd, Duration::from_secs(2)).unwrap();
        let mut board = McpBoard {
            tools: Tools(session),
        };
        let error = board_pipeline::propose(&mut board, "selection")
            .err()
            .expect("board refusal must propagate");
        assert!(
            matches!(error, PipelineError::Read(message) if message.contains("board access denied"))
        );
    }
}

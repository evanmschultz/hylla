//! Scratch proposals never alter an installed loading surface.

use super::board_folder::{FolderBoard, LIMITATION};
use super::board_pipeline::{self, BoardRead, McpBoard, McpTools, PipelineError};
use anyhow::{Context, Result, bail};
use hylla_runtime::upstream::{UpstreamCommand, UpstreamSession};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, serde::Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Declaration {
    argv: Vec<String>,
    cwd: PathBuf,
    timeout_ms: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_notice",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) notice: Option<String>,
}

fn deserialize_notice<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let notice = String::deserialize(deserializer)
        .map_err(|e| serde::de::Error::custom(format!("notice must be a string: {e}")))?;
    if notice.trim().is_empty() {
        return Err(serde::de::Error::custom("notice must be nonblank"));
    }
    Ok(Some(notice))
}

pub(super) struct Tools(UpstreamSession);

impl Declaration {
    pub(super) fn read(path: &Path) -> Result<Self> {
        serde_json::from_slice(&fs::read(path)?).context("reading MCP declaration")
    }

    pub(super) fn connect(&self) -> Result<McpBoard<Tools>> {
        let Some((program, argv)) = self.argv.split_first() else {
            bail!("the MCP declaration needs an argv");
        };
        if !Path::new(program).is_absolute() || !self.cwd.is_absolute() || self.timeout_ms == 0 {
            bail!("MCP program/cwd must be absolute and timeout_ms must be positive");
        }
        let upstream = UpstreamCommand {
            command: program.clone(),
            args: argv.to_vec(),
            env: Vec::new(),
        };
        let session =
            UpstreamSession::open(&upstream, &self.cwd, Duration::from_millis(self.timeout_ms))?;
        Ok(McpBoard {
            tools: Tools(session),
        })
    }
}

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

fn proposal_args(args: &[String]) -> Result<([&str; 8], Option<&str>)> {
    let mut positional = Vec::new();
    let mut manifest = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--manifest" {
            if manifest.is_some() {
                bail!("duplicate --manifest");
            }
            let filename = args.next().context("--manifest needs a filename")?;
            if filename.is_empty() || filename.starts_with("--") {
                bail!("--manifest needs a filename");
            }
            manifest = Some(filename.as_str());
        } else {
            positional.push(arg.as_str());
        }
    }
    let positional: [&str; 8] = positional.try_into().map_err(|_| anyhow::anyhow!(
        "usage: constitution board-propose <--input folder [--manifest filename] | --mcp declaration.json> --source <card-key> --scratch-root <marker-root> --out <new-directory>"
    ))?;
    if !matches!(positional[0], "--mcp" | "--input")
        || positional[2] != "--source"
        || positional[4] != "--scratch-root"
        || positional[6] != "--out"
        || manifest.is_some() && positional[0] != "--input"
    {
        bail!("unexpected proposal arguments");
    }
    Ok((positional, manifest))
}

pub fn run(args: &[String]) -> Result<()> {
    let ([config_flag, config, _, source, _, scratch, _, out], manifest) = proposal_args(args)?;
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
    if config_flag == "--input" {
        let mut board = match manifest {
            Some(filename) => FolderBoard::open_with_manifest(Path::new(config), source, filename),
            None => FolderBoard::open(Path::new(config), source),
        }
        .map_err(|e| anyhow::anyhow!("capture refused: {e:?}"))?;
        return publish(&mut board, source, &target, Some(LIMITATION), None);
    }
    let declaration = Declaration::read(Path::new(config))?;
    let mut board = declaration.connect()?;
    publish(
        &mut board,
        source,
        &target,
        None,
        declaration.notice.as_deref(),
    )
}

fn publish(
    board: &mut impl BoardRead,
    source: &str,
    target: &Path,
    limitation: Option<&str>,
    notice: Option<&str>,
) -> Result<()> {
    let prepared = board_pipeline::propose(board, source)
        .map_err(|e| anyhow::anyhow!("proposal refused: {e:?}"))?;
    let over = super::over_budget_with_notice(&prepared.document, notice);
    if !over.is_empty() {
        bail!("proposal refused:\n  {}", over.join("\n  "));
    }
    let adjusted_cost =
        notice.map(|notice| super::cost_report_with_notice(&prepared.document, Some(notice)));
    let cost_report = adjusted_cost
        .as_ref()
        .unwrap_or_else(|| prepared.cost_report());
    for path in prepared.files().keys() {
        if !Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            bail!("renderer returned an unsafe relative path");
        }
    }
    prepared
        .revalidate(board)
        .map_err(|e| anyhow::anyhow!("proposal drift: {e:?}"))?;
    fs::create_dir(target)?;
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
        .revalidate(board)
        .map_err(|e| anyhow::anyhow!("publication refused: {e:?}"))?;
    let manifest = serde_json::json!({
        "mode": "proposal-only", "install_approved": false,
        "generation": prepared.manifest(),
        "cost_report": cost_report,
        "input_limitation": limitation,
    });
    fs::write(
        target.join("proposal.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    println!(
        "Proposal only; installation is not approved. {}",
        prepared.warning()
    );
    if let Some(warning) = limitation {
        println!("{warning}");
    }
    println!("{}", target.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_arguments_select_manifest_only_for_folder_input() {
        let base = [
            "--input",
            "/capture",
            "--source",
            "selection",
            "--scratch-root",
            "/scratch",
            "--out",
            "/scratch/proposal",
        ];
        let args: Vec<String> = base.iter().map(|s| (*s).into()).collect();
        assert_eq!(proposal_args(&args).unwrap().1, None);
        let mut refreshed = args.clone();
        refreshed.splice(
            2..2,
            ["--manifest".into(), "manifest-refreshed.json".into()],
        );
        assert_eq!(
            proposal_args(&refreshed).unwrap().1,
            Some("manifest-refreshed.json")
        );
        let mut mcp = args.clone();
        mcp[0] = "--mcp".into();
        assert!(proposal_args(&mcp).is_ok());
        mcp.extend(["--manifest".into(), "manifest.json".into()]);
        assert!(proposal_args(&mcp).is_err());
        for extra in [
            vec!["--manifest"],
            vec!["--manifest", ""],
            vec!["--manifest", "--unknown"],
            vec!["--unknown", "manifest.json"],
            vec![
                "--manifest",
                "manifest.json",
                "--manifest",
                "manifest-refreshed.json",
            ],
        ] {
            let mut invalid = args.clone();
            invalid.extend(extra.into_iter().map(str::to_owned));
            assert!(proposal_args(&invalid).is_err(), "{invalid:?}");
        }
    }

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

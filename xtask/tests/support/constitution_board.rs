//! The external board is synthetic; installation and hook execution use the real xtask binary.

use super::{checkout, hook, refused, text, xtask};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

#[path = "constitution_harness2.rs"]
mod harness2;

const APPROVAL: &str = "hylla.work@main/comment/installer-fixture-approval";
const WORK_CARD: &str = "constitution-board-only-source-2026-10-24";
const SHARED_BODY: &str =
    "Keep the board as the only rule source.\nRefuse a failed read; do not guess.";
const ROLE_BODY: &str = "Only orch may change git state.\nKeep the full scope of each approved rule.\nDo not shorten this body to meet a budget.";
const SKILL_BODY: &str =
    "Test the real executable boundary.\nKeep the accepted control and the refusal control.";

fn body(name: &str, kind: &str, requires: &[&str], role: bool, prose: &str) -> String {
    let scope = if role { "roles" } else { "all" };
    let roles = if role { "['orch']" } else { "[]" };
    format!(
        "+++\nschema_version=1\nname='{name}'\ntype='{kind}'\ndescription='Use for test work.'\napplies_to='{scope}'\nroles={roles}\nrequires={}\n+++\n{prose}",
        serde_json::to_string(requires).unwrap()
    )
}

fn board_wire() -> Value {
    board_wire_with_shared(SHARED_BODY)
}

fn board_wire_with_shared(shared_body: &str) -> Value {
    let source = "+++\nschema_version=1\nkind='source-set'\nname='installer-fixture'\nselection_revision=2\nshared_root='shared-key'\nskill_roots=['skill-key']\nselected_content_keys=['shared-key','shared-leaf','role-key','orch-git','skill-key','skill-leaf']\n[budget]\nmax_tokens=70000\nmax_window_share=0.15\ncompact_window=200000\nhook_char_cap=10000\nskill_description_cap=1536\n[role_bindings.builder]\nmode='shared-only'\nroots=[]\n[role_bindings.orch]\nmode='explicit-index'\nroots=['role-key']\n+++\nSelection metadata is not a loaded rule.\n";
    let bodies = [
        ("selection", source.to_owned()),
        (
            "shared-key",
            body(
                "shared",
                "index",
                &["shared-leaf"],
                false,
                "Every agent reads the shared rules.",
            ),
        ),
        (
            "shared-leaf",
            body("shared-leaf", "rule", &[], false, shared_body),
        ),
        (
            "role-key",
            body(
                "orch",
                "index",
                &["orch-git"],
                true,
                "Orch authority stays separate from shared rules.",
            ),
        ),
        ("orch-git", body("orch-git", "rule", &[], true, ROLE_BODY)),
        (
            "skill-key",
            body(
                "test",
                "index",
                &["shared-key", "skill-leaf"],
                false,
                "Use the smallest real-boundary test.",
            ),
        ),
        (
            "skill-leaf",
            body("skill-leaf", "rule", &[], false, SKILL_BODY),
        ),
    ];
    let cards: BTreeMap<_, _> = bodies
        .into_iter()
        .map(|(key, body)| {
            (
                key,
                json!({"card_id":key,"node_id":format!("hylla.work@main/card/{key}"),
            "version":format!("opaque-{key}-v1"),"body":body,"title":key,
            "column":"role_constitutions","archived":false,"counts":{"comments":0}}),
            )
        })
        .collect();
    let pins: Vec<_> = cards.iter().map(|(key, card)| json!({
        "card_key":key,"version":card["version"],
        "body_sha256":Sha256::digest(card["body"].as_str().unwrap().as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect::<String>()
    })).collect();
    let payload =
        json!({"schema_version":1,"decision":"approve","source_set_key":"selection","pins":pins});
    json!({"cards":cards,"approval":{"card_id":WORK_CARD,"entry":{
        "node_id":APPROVAL,"kind":"comment","author":"orch",
        "body":format!("```hylla-source-approval-v1\n{payload}\n```\n")}}})
}

fn declaration(root: &Path, wire: &Value) -> PathBuf {
    // The subprocess fixture uses its own cwd, not a real board or contributor session.
    let server = root.join("synthetic-board");
    fs::create_dir(&server).unwrap();
    fs::write(server.join("board-wire.json"), wire.to_string()).unwrap();
    let path = root.join("mcp-declaration.json");
    fs::write(&path, json!({
        "argv":[std::env::current_exe().unwrap(), "--exact", "board_install::mcp_fixture_process", "--ignored", "--nocapture", "--quiet"],
        "cwd":server,"timeout_ms":5000
    }).to_string()).unwrap();
    path
}

const HARNESS_FIXTURE: &str = "hylla-rules-harness-1-fixture";

/// The declared scratch root: CASCADE_SCRATCH_ROOT, absolute, holding a regular (non-symlink)
/// `.hylla-scratch-root` marker that names its real path, the rule the cargo guard applies.
fn declared_harness_scratch() -> PathBuf {
    let raw = std::env::var_os("CASCADE_SCRATCH_ROOT")
        .filter(|v| !v.is_empty())
        .expect("CASCADE_SCRATCH_ROOT must be declared for the harness fixture");
    let root = PathBuf::from(raw)
        .canonicalize()
        .expect("CASCADE_SCRATCH_ROOT must resolve");
    let marker = root.join(".hylla-scratch-root");
    let meta = fs::symlink_metadata(&marker)
        .unwrap_or_else(|error| panic!("no scratch marker {}: {error}", marker.display()));
    assert!(
        meta.file_type().is_file(),
        "scratch marker {} must be a regular file",
        marker.display()
    );
    let recorded = fs::read_to_string(&marker).expect("scratch marker must be readable");
    assert_eq!(
        Path::new(recorded.trim()),
        root,
        "scratch marker must name its own dir"
    );
    validate_harness_scratch(&root).unwrap_or_else(|error| panic!("{error}"));
    root
}

fn validate_harness_scratch(root: &Path) -> Result<(), &'static str> {
    if !root.is_absolute() || root.parent().is_none() {
        return Err("harness scratch must be an existing absolute non-root directory");
    }
    let canonical = root
        .canonicalize()
        .map_err(|_| "unusable harness scratch")?;
    if root.as_os_str() != canonical.as_os_str() {
        return Err("harness scratch aliases are not permitted");
    }
    for ancestor in root.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(|_| "inspect harness scratch")?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("harness scratch ancestors must be real directories");
        }
    }
    Ok(())
}

fn fixture_destination(
    value: Option<std::ffi::OsString>,
    scratch: &Path,
    name: &str,
) -> Result<PathBuf, &'static str> {
    validate_harness_scratch(scratch)?;
    let expected = scratch.join(name);
    match value {
        Some(value) if value == expected.as_os_str() => Ok(expected),
        _ => Err(
            "HYLLA_RULES_HARNESS_FIXTURE must exactly name the permitted fixture under declared scratch",
        ),
    }
}

fn check_fixture_destinations(scratch: &Path, name: &str) {
    let expected = scratch.join(name);
    assert!(fixture_destination(None, scratch, name).is_err());
    assert_eq!(
        fixture_destination(Some(expected.clone().into_os_string()), scratch, name).unwrap(),
        expected
    );
    for value in [
        std::ffi::OsString::new(),
        " ".into(),
        name.into(),
        scratch.as_os_str().to_owned(),
        scratch.join(format!("{name}-other")).into_os_string(),
        scratch.parent().unwrap().join(name).into_os_string(),
        expected.join("../live").into_os_string(),
        scratch.join(".").join(name).into_os_string(),
        {
            let mut trailing = expected.as_os_str().to_owned();
            trailing.push(std::path::MAIN_SEPARATOR_STR);
            trailing
        },
    ] {
        assert!(
            fixture_destination(Some(value.clone()), scratch, name).is_err(),
            "{value:?}"
        );
    }
    for root in [
        PathBuf::new(),
        PathBuf::from(" "),
        PathBuf::from("relative"),
        scratch.join("missing"),
        scratch.join("."),
    ] {
        assert!(fixture_destination(Some(expected.as_os_str().to_owned()), &root, name).is_err());
    }
    let file = scratch.join("not-a-directory");
    fs::write(&file, "owned invalid scratch control").unwrap();
    assert!(fixture_destination(Some(expected.into_os_string()), &file, name).is_err());
}

#[cfg(unix)]
#[test]
fn harness_fixture_refuses_symlink_scratch_and_ancestors() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let real = root.join("real");
    fs::create_dir(&real).unwrap();
    fs::create_dir(real.join("child")).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    for scratch in [&alias, &alias.join("child")] {
        assert!(
            fixture_destination(
                Some(scratch.join(HARNESS_FIXTURE).into_os_string()),
                scratch,
                HARNESS_FIXTURE
            )
            .is_err()
        );
    }
    check_fixture_destinations(&real, HARNESS_FIXTURE);
}

/// An AGENTS.md holding only the two marker lines, as a fixture root needs before an install.
fn empty_agents(root: &Path) {
    fs::write(
        root.join("AGENTS.md"),
        format!("{}\n\n{}\n", super::BEGIN, super::END),
    )
    .expect("write fixture AGENTS.md");
}

const HARNESS_RULE: &str = "Harness fixture rule: Report the exact phrase copper heron checks the full rule on cold start and resume.";

fn harness_destination(
    value: Option<std::ffi::OsString>,
    scratch: &Path,
) -> Result<PathBuf, &'static str> {
    fixture_destination(value, scratch, HARNESS_FIXTURE)
}

/// Persistence lets the real harness read the same synthetic source on startup and resume.
#[test]
#[ignore = "explicit persistent fixture preparation; orch invokes this helper only"]
fn prepare_harness_fixture() {
    let scratch = declared_harness_scratch();
    let root = harness_destination(std::env::var_os("HYLLA_RULES_HARNESS_FIXTURE"), &scratch)
        .unwrap_or_else(|error| panic!("{error}"));
    // Check each ancestor itself so a symlink cannot redirect fixture writes into live state.
    for ancestor in root.parent().unwrap().ancestors() {
        let metadata = fs::symlink_metadata(ancestor)
            .unwrap_or_else(|error| panic!("inspect {}: {error}", ancestor.display()));
        assert!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "fixture ancestor must be a real directory: {}",
            ancestor.display()
        );
    }
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("inspect {}: {error}", root.display()),
        Ok(_) => panic!("fixture destination already exists: {}", root.display()),
    }
    let wire = board_wire_with_shared(&format!("{SHARED_BODY}\n{HARNESS_RULE}"));
    assert!(wire.get("postwrite_control").is_none());
    // create_dir also refuses a destination created after the check, including an empty one.
    fs::create_dir(&root).expect("create new persistent fixture directory");
    empty_agents(&root);
    let path = declaration(&root, &wire);
    println!("declaration: {}", path.display());
    println!(
        "wire: {}",
        root.join("synthetic-board/board-wire.json").display()
    );
    println!("source: selection");
    println!("approval: {APPROVAL}");
    println!("rule: {HARNESS_RULE}");
}

#[test]
fn harness_fixture_requires_the_exact_explicit_destination() {
    let temporary = tempfile::tempdir().unwrap();
    let scratch = temporary.path().canonicalize().unwrap();
    check_fixture_destinations(&scratch, HARNESS_FIXTURE);
    assert_eq!(
        harness_destination(
            Some(scratch.join(HARNESS_FIXTURE).into_os_string()),
            &scratch
        )
        .unwrap(),
        scratch.join(HARNESS_FIXTURE)
    );
    let wire = board_wire_with_shared(&format!("{SHARED_BODY}\n{HARNESS_RULE}"));
    assert!(wire.get("postwrite_control").is_none());
    let body = wire["cards"]["shared-leaf"]["body"].as_str().unwrap();
    assert_eq!(body.lines().filter(|line| *line == HARNESS_RULE).count(), 1);
    let approval = wire["approval"]["entry"]["body"].as_str().unwrap();
    let payload: Value = serde_json::from_str(
        approval
            .strip_prefix("```hylla-source-approval-v1\n")
            .unwrap()
            .strip_suffix("\n```\n")
            .unwrap(),
    )
    .unwrap();
    let pin = payload["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["card_key"] == "shared-leaf")
        .unwrap();
    let hash: String = Sha256::digest(body.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(pin["body_sha256"], hash);
    assert_eq!(wire["cards"]["selection"]["version"], "opaque-selection-v1");
}

/// Runs in a separate executable so no installer or board-reader code is substituted.
#[test]
#[ignore = "stdio MCP endpoint; launched by the integration controls"]
fn mcp_fixture_process() {
    fs::write("spawn-observed", b"synthetic MCP process started").unwrap();
    let mut output = std::io::stdout().lock();
    let mut source_reads = 0;
    for line in std::io::stdin().lock().lines() {
        let q: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = q.get("id") else { continue };
        let result = match q["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"synthetic-board","version":"1"}})
            }
            "tools/list" => json!({"tools":[
                {"name":"hylla_card_get","inputSchema":{"type":"object"}},
                {"name":"hylla_board_entry_get","inputSchema":{"type":"object"}}
            ]}),
            "tools/call" => {
                let mut wire: Value =
                    serde_json::from_slice(&fs::read("board-wire.json").unwrap()).unwrap();
                let args = &q["params"]["arguments"];
                if q["params"]["name"] == "hylla_card_get" && args["card_id"] == "selection" {
                    source_reads += 1;
                    // Prepare reads twice; acceptance reads once before and once after writing.
                    if source_reads == 4 && wire.get("postwrite_control").is_some() {
                        let root = std::env::current_dir()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .to_owned();
                        for (path, body) in [
                            ("AGENTS.md", SHARED_BODY),
                            (".claude/constitution/roles/orch.md", ROLE_BODY),
                            (".claude/skills/test/SKILL.md", SKILL_BODY),
                        ] {
                            assert!(fs::read_to_string(root.join(path)).unwrap().contains(body));
                        }
                        assert_eq!(
                            fs::read(root.join(".claude/constitution/bin/constitution-hook"))
                                .unwrap(),
                            fs::read(env!("CARGO_BIN_EXE_xtask")).unwrap()
                        );
                        assert!(!root.join(".claude/constitution/stamp.json").exists());
                        let pending: Value = serde_json::from_slice(
                            &fs::read(root.join(".claude/constitution/install-pending.json"))
                                .unwrap(),
                        )
                        .unwrap();
                        // The record names each file it wrote with the digest of its bytes.
                        for path in [
                            ".claude/constitution/roles/orch.md",
                            ".claude/skills/test/SKILL.md",
                        ] {
                            let digest: String = Sha256::digest(fs::read(root.join(path)).unwrap())
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect();
                            let named = pending["files"][path].as_array().unwrap();
                            assert!(named.contains(&json!(digest)), "{path}: {pending}");
                        }
                        // It names every temporary copy the install writes through.
                        let copies = pending["copies"].as_array().unwrap();
                        for copy in [
                            ".claude/constitution/roles/orch.tmp-install",
                            ".claude/skills/test/SKILL.tmp-install",
                            ".claude/constitution/stamp.tmp-install",
                            ".claude/constitution/install-pending.tmp-install",
                            ".claude/constitution/bin/constitution-hook.tmp-install",
                            ".claude/constitution/AGENTS.tmp-install",
                        ] {
                            assert!(copies.contains(&json!(copy)), "{copy}: {pending}");
                        }
                        // The yes covered a stamped file a person changed, so the record holds
                        // the digest of those bytes too.
                        if let Some(changed) =
                            wire.get("changed_by_hand").and_then(Value::as_object)
                        {
                            for (path, digest) in changed {
                                let named = pending["files"][path.as_str()].as_array().unwrap();
                                assert!(named.contains(digest), "{path}: {pending}");
                            }
                        }
                        fs::write(
                            "postwrite-observed.json",
                            json!({"source_reads":source_reads,
                            "generation_written":true,"stamp_present":false})
                            .to_string(),
                        )
                        .unwrap();
                        if wire["postwrite_control"] == "occupy_stamp" {
                            fs::write(
                                root.join(".claude/constitution/stamp.json"),
                                b"other writer",
                            )
                            .unwrap();
                        }
                        if wire["postwrite_control"] == "drift" {
                            wire["cards"]["selection"]["version"] = json!("postwrite-source-drift");
                        }
                    }
                }
                if source_reads >= 3 {
                    match wire["export_drift"].as_str() {
                        Some("version") => {
                            wire["cards"]["shared-leaf"]["version"] = json!("export-drift")
                        }
                        Some("body") => {
                            wire["cards"]["shared-leaf"]["body"] = json!("changed rule body")
                        }
                        Some("approval") => wire["approval"]["entry"]["body"] = json!("revoked"),
                        _ => {}
                    }
                    if wire["export_drift"].is_string()
                        && ((q["params"]["name"] == "hylla_card_get"
                            && args["card_id"] == "shared-leaf")
                            || q["params"]["name"] == "hylla_board_entry_get")
                    {
                        fs::write(
                            "export-drift-observed.json",
                            json!({"source_reads":source_reads,
                            "kind":wire["export_drift"],"tool":q["params"]["name"],
                            "card":wire["cards"]["shared-leaf"],"approval":wire["approval"]})
                            .to_string(),
                        )
                        .unwrap();
                    }
                }
                let value = match q["params"]["name"].as_str().unwrap() {
                    "hylla_card_get" => {
                        let key = args["card_id"].as_str().unwrap();
                        assert_eq!(args, &json!({"card_id":key,"include_threads":false}));
                        wire["cards"][key].clone()
                    }
                    "hylla_board_entry_get" => {
                        assert_eq!(args, &json!({"entry_id":APPROVAL}));
                        wire["approval"].clone()
                    }
                    name => panic!("unexpected board tool {name}"),
                };
                if value.is_null() {
                    json!({"isError":true,"content":[{"type":"text","text":"named approval is missing"}]})
                } else {
                    json!({"content":[{"type":"text","text":value.to_string()}]})
                }
            }
            method => panic!("unexpected MCP method {method}"),
        };
        writeln!(
            output,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":result})
        )
        .unwrap();
        output.flush().unwrap();
    }
}

fn export(root: &Path, declaration: &Path) -> std::process::Output {
    xtask(
        root,
        &[
            "board-export",
            "--mcp",
            declaration.to_str().unwrap(),
            "--source",
            "selection",
            "--approval",
            APPROVAL,
        ],
        "",
        &[],
    )
}

#[test]
fn board_export_writes_the_approved_document_and_matches_board_install() {
    let (_direct_dir, direct) = checkout();
    let direct_transport = declaration(&direct, &board_wire());
    accepted(&direct, &direct_transport);
    let (_dir, root) = checkout();
    let transport = declaration(&root, &board_wire());
    super::write_doc(&root, &super::document());
    let sealed = xtask(&root, &["seal"], "", &[]);
    assert!(
        sealed.status.success(),
        "prior valid document: {}",
        text(&sealed)
    );
    let prior_settings = b"{\"test_sentinel\":true}";
    fs::create_dir_all(root.join(".claude")).unwrap();
    fs::write(root.join(".claude/settings.json"), prior_settings).unwrap();
    let out = export(&root, &transport);
    assert!(out.status.success(), "approved export: {}", text(&out));
    assert!(!root.join(".claude/constitution").exists());
    assert!(!root.join(".claude/skills").exists());
    assert_eq!(
        fs::read(root.join(".claude/settings.json")).unwrap(),
        prior_settings
    );
    assert!(!root.join("constitutions/hylla.tmp-export").exists());
    let doc: Value =
        serde_json::from_slice(&fs::read(root.join("constitutions/hylla.json")).unwrap()).unwrap();
    assert_eq!(doc["constitutions"][0]["rules"][0]["body"], SHARED_BODY);
    assert_eq!(doc["constitutions"][1]["rules"][0]["body"], ROLE_BODY);
    assert_eq!(doc["skills"][0]["rules"][0]["body"], SKILL_BODY);
    // The exported document is valid; only AGENTS.md waits for the install.
    let check = xtask(&root, &["check"], "", &[]);
    refused(&check, "AGENTS.md: its marked lines differ");
    assert!(
        text(&check).contains("is valid"),
        "exported document: {}",
        text(&check)
    );
    let installed = xtask(&root, &["install"], "yes\n", &[]);
    assert!(
        installed.status.success(),
        "export install: {}",
        text(&installed)
    );
    let check = xtask(&root, &["check"], "", &[]);
    assert!(check.status.success(), "installed export: {}", text(&check));
    for path in [
        "AGENTS.md",
        ".claude/constitution/roles/orch.md",
        ".claude/skills/test/SKILL.md",
    ] {
        assert_eq!(
            fs::read(root.join(path)).unwrap(),
            fs::read(direct.join(path)).unwrap(),
            "{path}"
        );
    }
}

fn wire_with_skill_header(field: &str) -> Value {
    let mut wire = board_wire();
    let original = wire["cards"]["skill-key"]["body"].as_str().unwrap();
    let changed = original.replacen("\n+++\n", &format!("\n{field}\n+++\n"), 1);
    assert_ne!(changed, original);
    wire["cards"]["skill-key"]["body"] = json!(changed);
    let approval = wire["approval"]["entry"]["body"].as_str().unwrap();
    let mut payload: Value = serde_json::from_str(
        approval
            .strip_prefix("```hylla-source-approval-v1\n")
            .unwrap()
            .strip_suffix("\n```\n")
            .unwrap(),
    )
    .unwrap();
    let pin = payload["pins"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|pin| pin["card_key"] == "skill-key")
        .unwrap();
    pin["body_sha256"] = json!(
        Sha256::digest(changed.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    wire["approval"]["entry"]["body"] =
        json!(format!("```hylla-source-approval-v1\n{payload}\n```\n"));
    wire
}

#[test]
fn board_skill_disable_model_invocation_survives_export_and_matches_legacy_install() {
    let (_baseline_dir, baseline) = checkout();
    let transport = declaration(&baseline, &board_wire());
    accepted(&baseline, &transport);
    let skill_path = ".claude/skills/test/SKILL.md";
    let prior_skill = fs::read_to_string(baseline.join(skill_path)).unwrap();
    assert!(!prior_skill.contains("disable-model-invocation:"));
    for flag in [None, Some(false), Some(true)] {
        let wire = match flag {
            None => board_wire(),
            Some(flag) => wire_with_skill_header(&format!("disable_model_invocation={flag}")),
        };
        let (_direct_dir, direct) = checkout();
        let transport = declaration(&direct, &wire);
        accepted(&direct, &transport);
        let rendered = fs::read_to_string(direct.join(skill_path)).unwrap();
        if flag == Some(true) {
            let header = rendered
                .strip_prefix("---\n")
                .unwrap()
                .split("\n---\n")
                .next()
                .unwrap();
            assert_eq!(
                header
                    .lines()
                    .filter(|line| *line == "disable-model-invocation: true")
                    .count(),
                1,
                "true must be YAML metadata: {rendered}"
            );
        } else {
            assert_eq!(rendered, prior_skill, "absent/false must keep prior output");
        }
        let (_export_dir, root) = checkout();
        let transport = declaration(&root, &wire);
        let out = export(&root, &transport);
        assert!(out.status.success(), "export {flag:?}: {}", text(&out));
        assert!(!root.join(".claude").exists());
        let doc: Value =
            serde_json::from_slice(&fs::read(root.join("constitutions/hylla.json")).unwrap())
                .unwrap();
        if flag == Some(true) {
            assert_eq!(doc["skills"][0]["disable_model_invocation"], true);
        }
        let check = xtask(&root, &["check"], "", &[]);
        refused(&check, "AGENTS.md: its marked lines differ");
        assert!(
            text(&check).contains("is valid"),
            "check {flag:?}: {}",
            text(&check)
        );
        let installed = xtask(&root, &["install"], "yes\n", &[]);
        assert!(
            installed.status.success(),
            "install {flag:?}: {}",
            text(&installed)
        );
        let check = xtask(&root, &["check"], "", &[]);
        assert!(check.status.success(), "check {flag:?}: {}", text(&check));
        for path in [
            "AGENTS.md",
            ".claude/constitution/roles/orch.md",
            skill_path,
        ] {
            assert_eq!(
                fs::read(root.join(path)).unwrap(),
                fs::read(direct.join(path)).unwrap(),
                "{flag:?}: {path}"
            );
        }
    }
}

#[test]
fn board_skill_invalid_disable_model_invocation_refuses_without_partial_output() {
    for (field, key, diagnostic) in [
        (
            "disable_model_invocation='true'",
            "disable_model_invocation",
            "expected a boolean",
        ),
        (
            "disable_model_invocation=1",
            "disable_model_invocation",
            "expected a boolean",
        ),
        (
            "disable_model_invokation=true",
            "disable_model_invokation",
            "unknown field",
        ),
    ] {
        let wire = wire_with_skill_header(field);
        for exporting in [false, true] {
            let (_dir, root) = checkout();
            let transport = declaration(&root, &wire);
            let target = root.join("constitutions/hylla.json");
            if exporting {
                fs::write(&target, b"existing export must survive").unwrap();
            }
            fs::create_dir(root.join(".claude")).unwrap();
            let settings = root.join(".claude/settings.json");
            let sentinel = b"{\"test_sentinel\":true}";
            fs::write(&settings, sentinel).unwrap();
            let out = if exporting {
                export(&root, &transport)
            } else {
                install(&root, &transport, "yes\n")
            };
            refused(&out, "Header(");
            for detail in ["skill-key", key, diagnostic] {
                assert!(
                    text(&out).contains(detail),
                    "{field}: missing {detail}: {}",
                    text(&out)
                );
            }
            assert_eq!(fs::read(settings).unwrap(), sentinel);
            assert!(!root.join(".claude/constitution").exists());
            assert!(!root.join(".claude/skills").exists());
            assert!(!root.join("constitutions/hylla.tmp-export").exists());
            if exporting {
                assert_eq!(fs::read(target).unwrap(), b"existing export must survive");
            } else {
                assert!(!target.exists());
            }
        }
    }
}

#[test]
fn board_export_drift_refuses_before_publishing_or_replacing_document() {
    for (existing, drift) in [
        (false, "version"),
        (true, "version"),
        (true, "body"),
        (true, "approval"),
    ] {
        let (_dir, root) = checkout();
        let target = root.join("constitutions/hylla.json");
        if existing {
            fs::write(&target, b"existing document must survive").unwrap();
        }
        let mut wire = board_wire();
        wire["export_drift"] = json!(drift);
        let transport = declaration(&root, &wire);
        let out = export(&root, &transport);
        let offender = if drift == "approval" {
            APPROVAL
        } else {
            "shared-leaf"
        };
        refused(&out, &format!("Drift(\"{offender}\")"));
        let witness: Value = serde_json::from_slice(
            &fs::read(root.join("synthetic-board/export-drift-observed.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(witness["source_reads"], 3);
        assert_eq!(witness["kind"], drift);
        match drift {
            "version" => assert_eq!(witness["card"]["version"], "export-drift"),
            "body" => assert_eq!(witness["card"]["body"], "changed rule body"),
            "approval" => assert_eq!(witness["approval"]["entry"]["body"], "revoked"),
            _ => unreachable!(),
        }
        assert!(!root.join("constitutions/hylla.tmp-export").exists());
        if existing {
            assert_eq!(
                fs::read(&target).unwrap(),
                b"existing document must survive"
            );
        } else {
            assert!(!target.exists());
        }
        assert!(!root.join(".claude/constitution/stamp.json").exists());
    }
}

#[test]
fn board_export_malformed_approval_preserves_existing_document() {
    let (_dir, root) = checkout();
    let target = root.join("constitutions/hylla.json");
    fs::write(&target, b"original document").unwrap();
    let mut wire = board_wire();
    wire["approval"]["entry"]["body"] = json!("not an approval");
    let transport = declaration(&root, &wire);
    let out = export(&root, &transport);
    refused(&out, "Approval(");
    assert_eq!(fs::read(target).unwrap(), b"original document");
    assert!(!root.join("constitutions/hylla.tmp-export").exists());
}

#[test]
fn board_export_staging_failure_preserves_existing_document_and_staging_bytes() {
    let (_dir, root) = checkout();
    let target = root.join("constitutions/hylla.json");
    let staging = root.join("constitutions/hylla.tmp-export");
    fs::write(&target, b"original document").unwrap();
    fs::write(&staging, b"another writer owns this").unwrap();
    let transport = declaration(&root, &board_wire());
    let out = export(&root, &transport);
    refused(&out, "creating");
    assert_eq!(fs::read(target).unwrap(), b"original document");
    assert_eq!(fs::read(staging).unwrap(), b"another writer owns this");
    assert!(!root.join(".claude/constitution").exists());
}

fn install(root: &Path, declaration: &Path, answer: &str) -> std::process::Output {
    assert!(!root.join("constitutions/hylla.json").exists());
    xtask(
        root,
        &[
            "board-install",
            "--mcp",
            declaration.to_str().unwrap(),
            "--source",
            "selection",
            "--approval",
            APPROVAL,
        ],
        answer,
        &[],
    )
}

fn accepted(root: &Path, declaration: &Path) {
    let out = install(root, declaration, "yes\n");
    assert!(out.status.success(), "board-only install: {}", text(&out));
    assert!(
        !root.join("constitutions/hylla.json").exists(),
        "board installation must not create legacy JSON"
    );
    for (path, body) in [
        ("AGENTS.md", SHARED_BODY),
        (".claude/constitution/roles/orch.md", ROLE_BODY),
        (".claude/skills/test/SKILL.md", SKILL_BODY),
    ] {
        let rendered = fs::read_to_string(root.join(path)).unwrap();
        assert!(
            rendered.contains(body),
            "complete body missing from {path}: {rendered}"
        );
    }
    assert!(!root.join(".claude/constitution/shared.md").exists());
    assert!(root.join(".claude/constitution/stamp.json").is_file());
    assert!(
        root.join(".claude/constitution/bin/constitution-hook")
            .is_file()
    );
    assert!(!root.join(".claude/constitution/roles/builder.md").exists());
}

fn install_after_preview(
    root: &Path,
    declaration: &Path,
    change: impl FnOnce(),
) -> std::process::Output {
    use std::io::{BufReader, Read};
    use std::process::{Command, Stdio};

    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["constitution", "board-install", "--mcp"])
        .arg(declaration)
        .args(["--source", "selection", "--approval", APPROVAL, "--root"])
        .arg(root)
        .current_dir(root)
        .env_remove(super::ROLE_VAR)
        .env_remove(super::LEGACY_ROLE_VAR)
        .env_remove("CLAUDE_PROJECT_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut preview = String::new();
    loop {
        let mut line = String::new();
        assert_ne!(
            stdout.read_line(&mut line).unwrap(),
            0,
            "no acceptance prompt: {preview}"
        );
        preview.push_str(&line);
        if line.trim_end() == "Type yes to write them:" {
            break;
        }
    }
    assert!(preview.contains("write .claude/constitution/stamp.json"));
    change();
    child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    let mut bytes = preview.into_bytes();
    stdout.read_to_end(&mut bytes).unwrap();
    let mut out = child.wait_with_output().unwrap();
    out.stdout = bytes;
    out
}

#[test]
fn board_install_rechecks_source_and_approval_after_preview_before_first_write() {
    for drift in [None, Some("source"), Some("approval")] {
        let (_d, root) = checkout();
        let mut wire = board_wire();
        let declaration = declaration(&root, &wire);
        let out = install_after_preview(&root, &declaration, || {
            assert!(!root.join(".claude").exists());
            match drift {
                Some("source") => wire["cards"]["selection"]["version"] = json!("prompt-drift"),
                Some("approval") => wire["approval"]["entry"]["author"] = json!("builder"),
                None => {}
                _ => unreachable!(),
            }
            fs::write(
                root.join("synthetic-board/board-wire.json"),
                wire.to_string(),
            )
            .unwrap();
        });
        if let Some(drift) = drift {
            let key = if drift == "source" {
                "selection"
            } else {
                APPROVAL
            };
            refused(
                &out,
                &format!("source/approval drift or read failure: Drift(\"{key}\")"),
            );
            assert!(!root.join(".claude").exists(), "prompt drift wrote targets");
            assert!(!text(&out).contains("constitution install: wrote"));
        } else {
            assert!(
                out.status.success(),
                "accepted prompt control: {}",
                text(&out)
            );
            assert!(root.join(".claude/constitution/stamp.json").is_file());
        }
    }
}

#[test]
fn board_install_rechecks_target_and_ownership_after_preview_before_first_write() {
    for drift in [None, Some("target"), Some("agents"), Some("ownership")] {
        let (_d, root) = checkout();
        let declaration = declaration(&root, &board_wire());
        let stamp = root.join(".claude/constitution/stamp.json");
        if drift == Some("ownership") {
            accepted(&root, &declaration);
        }
        let target = root.join(".claude/constitution/roles/orch.md");
        let agents = root.join("AGENTS.md");
        let agents_before = fs::read_to_string(&agents).unwrap();
        let existing: Vec<_> = [
            "AGENTS.md",
            ".claude/constitution/roles/orch.md",
            ".claude/skills/test/SKILL.md",
            ".claude/constitution/bin/constitution-hook",
        ]
        .into_iter()
        .map(|path| (path, fs::read(root.join(path)).ok()))
        .collect();
        let out = install_after_preview(&root, &declaration, || match drift {
            Some("target") => {
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::write(&target, "contributor-owned target").unwrap();
            }
            Some("agents") => {
                fs::write(
                    &agents,
                    format!("{agents_before}\nA line written during the prompt.\n"),
                )
                .unwrap();
            }
            Some("ownership") => {
                let mut changed: Value =
                    serde_json::from_slice(&fs::read(&stamp).unwrap()).unwrap();
                changed["document_digest"] = json!("changed-during-prompt");
                fs::write(&stamp, changed.to_string()).unwrap();
            }
            None => {}
            _ => unreachable!(),
        });
        if let Some(drift) = drift {
            refused(
                &out,
                "install ownership or targets changed during acceptance; nothing written",
            );
            assert!(!text(&out).contains("constitution install: wrote"));
            if drift == "target" {
                assert_eq!(
                    fs::read_to_string(&target).unwrap(),
                    "contributor-owned target"
                );
                assert!(!stamp.exists());
                assert!(!root.join(".claude/constitution/bin").exists());
                assert!(!root.join(".claude/skills").exists());
                assert_eq!(fs::read_to_string(&agents).unwrap(), agents_before);
            } else if drift == "agents" {
                assert_eq!(
                    fs::read_to_string(&agents).unwrap(),
                    format!("{agents_before}\nA line written during the prompt.\n")
                );
                assert!(
                    !root.join(".claude").exists(),
                    "AGENTS.md drift wrote targets"
                );
            } else {
                let current: Value = serde_json::from_slice(&fs::read(&stamp).unwrap()).unwrap();
                assert_eq!(current["document_digest"], "changed-during-prompt");
                for (path, bytes) in &existing {
                    assert_eq!(
                        fs::read(root.join(path)).ok(),
                        *bytes,
                        "refusal changed {path}"
                    );
                }
            }
        } else {
            assert!(
                out.status.success(),
                "accepted ownership control: {}",
                text(&out)
            );
            assert!(stamp.is_file());
        }
    }
}

#[test]
fn board_install_preserves_a_stamp_created_after_the_target_recheck() {
    for reinstall in [false, true] {
        let (_d, root) = checkout();
        let mut wire = board_wire();
        let declaration = declaration(&root, &wire);
        if reinstall {
            accepted(&root, &declaration);
        }
        wire["postwrite_control"] = json!("occupy_stamp");
        fs::write(
            root.join("synthetic-board/board-wire.json"),
            wire.to_string(),
        )
        .unwrap();
        let out = install(&root, &declaration, "yes\n");
        refused(&out, "without replacement");
        assert_eq!(
            fs::read(root.join(".claude/constitution/stamp.json")).unwrap(),
            b"other writer"
        );
        assert!(!text(&out).contains("constitution install: wrote"));
        assert!(!root.join(".claude/constitution/stamp.tmp-install").exists());
    }
}

#[test]
fn board_install_rechecks_source_after_writes_before_publishing_success_stamp() {
    for (drift, reinstall) in [(false, false), (true, false), (false, true), (true, true)] {
        let (_d, root) = checkout();
        let mut wire = board_wire();
        let declaration = declaration(&root, &wire);
        if reinstall {
            accepted(&root, &declaration);
            let orch = ".claude/constitution/roles/orch.md";
            let changed = b"edited by hand";
            fs::write(root.join(orch), changed).unwrap();
            let digest: String = Sha256::digest(changed)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            wire["changed_by_hand"] = json!({ orch: digest });
        }
        wire["postwrite_control"] = json!(if drift { "drift" } else { "accept" });
        fs::write(
            root.join("synthetic-board/board-wire.json"),
            wire.to_string(),
        )
        .unwrap();
        let out = install(&root, &declaration, "yes\n");
        let observed: Value = serde_json::from_slice(
            &fs::read(root.join("synthetic-board/postwrite-observed.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            observed,
            json!({"source_reads":4,"generation_written":true,"stamp_present":false})
        );
        if drift {
            refused(
                &out,
                "source/approval drift or read failure: Drift(\"selection\")",
            );
            assert!(!root.join(".claude/constitution/stamp.json").exists());
            assert!(!text(&out).contains("constitution install: wrote"));
            wire["postwrite_control"] = json!("accept");
            fs::write(
                root.join("synthetic-board/board-wire.json"),
                wire.to_string(),
            )
            .unwrap();
            if reinstall {
                fs::write(
                    root.join(".claude/constitution/roles/orch.md"),
                    b"edited by hand",
                )
                .unwrap();
            }
            let copy = root.join(".claude/constitution/roles/orch.tmp-install");
            fs::write(&copy, []).unwrap();
            accepted(&root, &declaration);
            assert!(!copy.exists());
            assert!(
                !root
                    .join(".claude/constitution/install-pending.json")
                    .exists()
            );
            assert!(root.join(".claude/constitution/stamp.json").is_file());
        } else {
            assert!(
                out.status.success(),
                "accepted postwrite control: {}",
                text(&out)
            );
            assert!(root.join(".claude/constitution/stamp.json").is_file());
            assert!(text(&out).contains("constitution install: wrote"));
        }
    }
}

#[test]
fn board_install_validates_each_transport_field_before_spawning() {
    for invalid in ["program", "cwd", "timeout"] {
        let (_d, root) = checkout();
        let path = declaration(&root, &board_wire());
        let original = fs::read(&path).unwrap();
        let mut config: Value = serde_json::from_slice(&original).unwrap();
        match invalid {
            // An empty program cannot execute anything, even if validation is removed.
            "program" => config["argv"][0] = json!(""),
            // The CLI's cwd is this owned checkout, never a real board directory.
            "cwd" => config["cwd"] = json!("."),
            "timeout" => config["timeout_ms"] = json!(0),
            _ => unreachable!(),
        }
        fs::write(&path, config.to_string()).unwrap();
        let out = install(&root, &path, "");
        refused(
            &out,
            "MCP program/cwd must be absolute and timeout_ms must be positive",
        );
        assert!(
            !root.join("spawn-observed").exists(),
            "spawned for {invalid}"
        );
        assert!(
            !root.join("synthetic-board/spawn-observed").exists(),
            "spawned for {invalid}"
        );
        assert!(!root.join(".claude").exists());
        fs::write(&path, original).unwrap();
        accepted(&root, &path);
        assert!(root.join("synthetic-board/spawn-observed").is_file());
    }
}

#[test]
fn board_install_preserves_declared_notice_in_stamp_and_startup_and_resume_context() {
    let notices = [
        "  Declared transport notice: copper heron.\nKeep this line exactly.  ",
        "\nDeclared transport notice: 青い鷺 🪶 — résumé.\n",
    ];
    for notice in notices {
        let (_d, root) = checkout();
        let path = declaration(&root, &board_wire());
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["notice"] = json!(notice);
        fs::write(&path, config.to_string()).unwrap();
        accepted(&root, &path);
        let stamp: Value = serde_json::from_slice(
            &fs::read(root.join(".claude/constitution/stamp.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(stamp["board"]["transport"], config);
        assert_eq!(stamp["board"]["transport"]["notice"], notice);
        for role in ["orch", "builder"] {
            let mut startup = None;
            for source in ["startup", "resume"] {
                let (v, ctx) = super::hook_event(&root, Some(role), source);
                assert!(v.get("systemMessage").is_none(), "{role} {source}: {v}");
                assert!(ctx.contains(notice), "exact notice missing: {ctx:?}");
                assert_eq!(ctx.matches(notice).count(), 1, "duplicate notice: {ctx:?}");
                for other in notices {
                    if other != notice {
                        assert!(!ctx.contains(other), "undeclared notice: {ctx:?}");
                    }
                }
                if role == "orch" {
                    assert!(ctx.contains(ROLE_BODY), "full role body missing: {ctx}");
                } else {
                    assert!(ctx.contains("Role builder: the shared rules in AGENTS.md are this role's whole constitution."));
                    assert!(!ctx.contains(ROLE_BODY));
                }
                if let Some(startup) = &startup {
                    assert_eq!(&ctx, startup, "resume changed {role} context");
                } else {
                    startup = Some(ctx);
                }
            }
        }
    }
}

#[test]
fn board_install_without_notice_keeps_existing_startup_and_resume_context() {
    let (_d, root) = checkout();
    let path = declaration(&root, &board_wire());
    accepted(&root, &path);
    let stamp: Value =
        serde_json::from_slice(&fs::read(root.join(".claude/constitution/stamp.json")).unwrap())
            .unwrap();
    assert!(stamp["board"]["transport"].get("notice").is_none());
    for source in ["startup", "resume"] {
        let (v, ctx) = super::hook_event(&root, Some("builder"), source);
        assert!(v.get("systemMessage").is_none(), "{source}: {v}");
        assert_eq!(
            ctx,
            "Role builder: the shared rules in AGENTS.md are this role's whole constitution."
        );
    }
}

#[test]
fn board_install_refuses_blank_and_non_string_notices_before_spawn_or_writes() {
    for notice in [
        json!(""),
        json!(" \t\r\n"),
        json!("\u{2003}\u{00a0}"),
        Value::Null,
        json!(false),
        json!(17),
        json!(["not a string"]),
        json!({"text":"not a string"}),
    ] {
        let (_d, root) = checkout();
        let path = declaration(&root, &board_wire());
        let original = fs::read(&path).unwrap();
        let mut config: Value = serde_json::from_slice(&original).unwrap();
        config["notice"] = notice.clone();
        fs::write(&path, config.to_string()).unwrap();
        let out = install(&root, &path, "yes\n");
        refused(&out, "notice");
        assert!(
            !root.join("spawn-observed").exists(),
            "spawned for {notice}"
        );
        assert!(
            !root.join("synthetic-board/spawn-observed").exists(),
            "spawned for {notice}"
        );
        assert!(!root.join(".claude").exists(), "wrote targets for {notice}");
        assert!(!root.join("constitutions/hylla.json").exists());
        assert_eq!(fs::read(&path).unwrap(), config.to_string().as_bytes());
        fs::write(&path, original).unwrap();
        accepted(&root, &path);
        assert!(root.join("synthetic-board/spawn-observed").is_file());
    }
}

fn wire_with_hook_char_cap(cap: usize) -> Value {
    let mut wire = board_wire();
    let source = wire["cards"]["selection"]["body"]
        .as_str()
        .unwrap()
        .replace("hook_char_cap=10000", &format!("hook_char_cap={cap}"));
    wire["cards"]["selection"]["body"] = json!(source);
    let approval = wire["approval"]["entry"]["body"].as_str().unwrap();
    let mut payload: Value = serde_json::from_str(
        approval
            .strip_prefix("```hylla-source-approval-v1\n")
            .unwrap()
            .strip_suffix("\n```\n")
            .unwrap(),
    )
    .unwrap();
    let pin = payload["pins"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|pin| pin["card_key"] == "selection")
        .unwrap();
    pin["body_sha256"] = json!(
        Sha256::digest(source.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    wire["approval"]["entry"]["body"] =
        json!(format!("```hylla-source-approval-v1\n{payload}\n```\n"));
    wire
}

#[test]
fn board_notice_budget_counts_full_unicode_context_at_exact_cap_and_one_below() {
    let notice = format!("Declared Unicode transport notice: {}", "鷺🪶é".repeat(128));
    let (_calibration, calibration) = checkout();
    let path = declaration(&calibration, &board_wire());
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["notice"] = json!(notice);
    fs::write(&path, config.to_string()).unwrap();
    accepted(&calibration, &path);
    let mut cap = 0;
    for role in ["orch", "builder"] {
        let (v, ctx) = super::hook_event(&calibration, Some(role), "startup");
        assert!(v.get("systemMessage").is_none(), "calibration {role}: {v}");
        assert!(ctx.contains(&notice), "calibration omitted notice: {ctx:?}");
        assert!(
            ctx.len() > ctx.chars().count(),
            "fixture must distinguish bytes"
        );
        assert!(ctx.chars().count() > notice.chars().count());
        cap = cap.max(ctx.chars().count());
    }
    for limit in [cap, cap - 1] {
        let (_d, root) = checkout();
        let path = declaration(&root, &wire_with_hook_char_cap(limit));
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["notice"] = json!(notice);
        fs::write(&path, config.to_string()).unwrap();
        if limit < cap {
            let out = install(&root, &path, "yes\n");
            refused(&out, "hook");
            assert!(
                !root.join(".claude").exists(),
                "over-budget install wrote targets"
            );
            continue;
        }
        accepted(&root, &path);
        let mut maximum = 0;
        for role in ["orch", "builder"] {
            for source in ["startup", "resume"] {
                let (v, ctx) = super::hook_event(&root, Some(role), source);
                assert!(
                    v.get("systemMessage").is_none(),
                    "exact cap {role} {source}: {v}"
                );
                assert!(ctx.contains(&notice), "notice truncated at cap: {ctx:?}");
                assert!(ctx.chars().count() <= limit);
                maximum = maximum.max(ctx.chars().count());
            }
        }
        assert_eq!(maximum, limit, "boundary must count the complete context");
    }
}

// Literal fixture output keeps boundary expectations independent of the production renderer.
const EXPECTED_ORCH_FILE: &str = "# role-key\n\nOrch authority stays separate from shared rules.\n\n## orch-git (rule orch-git)\n\nOnly orch may change git state.\nKeep the full scope of each approved rule.\nDo not shorten this body to meet a budget.\n\nSource: [orch-git](hylla://board/card/orch-git)\n";
// The shared section is the light rendering: no rule id and no source line.
const EXPECTED_SHARED_SECTION: &str = "# shared-key\n\nEvery agent reads the shared rules.\n\n## shared-leaf\n\nKeep the board as the only rule source.\nRefuse a failed read; do not guess.\n";

fn expected_board_context(role: &str) -> String {
    match role {
        "orch" => format!(
            "Role orch: its constitution follows; the shared rules are in AGENTS.md.\n\n{EXPECTED_ORCH_FILE}"
        ),
        "builder" => {
            "Role builder: the shared rules in AGENTS.md are this role's whole constitution."
                .to_owned()
        }
        _ => panic!("unexpected fixture role"),
    }
}

#[test]
fn board_hook_rechecks_notice_budget_after_compliant_install_at_exact_cap_and_over() {
    let (_d, root) = checkout();
    let path = declaration(&root, &board_wire());
    accepted(&root, &path);
    let stamp_path = root.join(".claude/constitution/stamp.json");
    let original: Value = serde_json::from_slice(&fs::read(&stamp_path).unwrap()).unwrap();
    let base = expected_board_context("orch");
    let cap = 10000;
    let notice = "鷺".repeat(cap - base.chars().count() - 2);
    let artifacts: Vec<_> = original["files"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .chain(std::iter::once(
            ".claude/constitution/bin/constitution-hook",
        ))
        .map(|path| (path.to_owned(), fs::read(root.join(path)).unwrap()))
        .collect();
    for extra in ["", "é", ""] {
        // Only transport text changes: current source, approval, metadata and hashes stay valid.
        let mut stamp = original.clone();
        let changed_notice = format!("{notice}{extra}");
        stamp["board"]["transport"]["notice"] = json!(changed_notice);
        fs::write(&stamp_path, stamp.to_string()).unwrap();
        let mut unchanged = stamp.clone();
        unchanged["board"]["transport"]
            .as_object_mut()
            .unwrap()
            .remove("notice");
        assert_eq!(unchanged, original);
        for source in ["startup", "resume"] {
            for role in ["orch", "builder"] {
                let (v, ctx) = super::hook_event(&root, Some(role), source);
                if extra.is_empty() {
                    assert!(v.get("systemMessage").is_none(), "{role} {source}: {v}");
                    let expected = format!("{}\n\n{changed_notice}", expected_board_context(role));
                    assert_eq!(ctx, expected, "full exact-cap payload for {role} {source}");
                    if role == "orch" {
                        assert_eq!(ctx.chars().count(), cap);
                        assert!(
                            ctx.len() > cap,
                            "Unicode must distinguish bytes from characters"
                        );
                    }
                } else {
                    super::warned(
                        &v,
                        &ctx,
                        "board hook refused:\n  role \"orch\"'s hook context is 10001 characters, over the hook cap of 10000",
                    );
                    assert!(!ctx.contains(ROLE_BODY));
                    assert!(!ctx.contains(&changed_notice));
                }
            }
        }
        for (path, bytes) in &artifacts {
            assert_eq!(fs::read(root.join(path)).unwrap(), *bytes, "changed {path}");
        }
    }
}

#[test]
fn board_propose_mcp_counts_notice_at_exact_cap_and_refuses_before_publication() {
    let (_d, root) = checkout();
    let scratch = root.join("owned-proposal-scratch");
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join(".hylla-scratch-root"), "owned test fixture").unwrap();
    let cap = 1000;
    let path = declaration(&root, &wire_with_hook_char_cap(cap));
    let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let notice = "鷺".repeat(cap - expected_board_context("orch").chars().count() - 2);
    for (name, extra) in [("exact", ""), ("over", "é")] {
        let mut config = original.clone();
        config["notice"] = json!(format!("{notice}{extra}"));
        fs::write(&path, config.to_string()).unwrap();
        let target = scratch.join(name);
        assert!(!target.exists());
        // board-propose has no --root option; exercise its real positional parser directly.
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .args(["constitution", "board-propose", "--mcp"])
            .arg(&path)
            .args(["--source", "selection", "--scratch-root"])
            .arg(&scratch)
            .arg("--out")
            .arg(&target)
            .current_dir(&root);
        let out = super::run(command, "", &[]);
        assert!(root.join("synthetic-board/spawn-observed").is_file());
        if !extra.is_empty() {
            refused(
                &out,
                "proposal refused:\n  role \"orch\"'s hook context is 1001 characters, over the hook cap of 1000",
            );
            assert!(
                !target.exists(),
                "over-budget proposal created an output directory"
            );
            assert!(!text(&out).contains("Proposal only; installation is not approved."));
            continue;
        }
        assert!(
            out.status.success(),
            "exact-cap MCP proposal: {}",
            text(&out)
        );
        // A proposal writes whole files only; the shared rules reach AGENTS.md at install.
        assert!(!target.join(".claude/constitution/shared.md").exists());
        assert!(!target.join("AGENTS.md").exists());
        assert_eq!(
            fs::read_to_string(target.join(".claude/constitution/roles/orch.md")).unwrap(),
            EXPECTED_ORCH_FILE
        );
        let manifest: Value =
            serde_json::from_slice(&fs::read(target.join("proposal.json")).unwrap()).unwrap();
        assert_eq!(manifest["mode"], "proposal-only");
        assert_eq!(manifest["install_approved"], false);
        assert!(manifest["input_limitation"].is_null());
        // These inputs are literal fixture text, not the report, hook or renderer under test.
        let expected_costs: Vec<_> = ["builder", "orch"]
            .into_iter()
            .map(|role| {
                let context_chars =
                    expected_board_context(role).chars().count() + 2 + notice.chars().count();
                let role_chars = if role == "orch" {
                    EXPECTED_ORCH_FILE.chars().count()
                } else {
                    0
                };
                // "test" + "Use for test work." + four listing separators = 26 characters.
                let total = EXPECTED_SHARED_SECTION.chars().count() + context_chars + 26;
                json!({
                    "role":role,"role_chars":role_chars,"context_chars":context_chars,
                    "hook_char_margin":cap - context_chars,"tokens":total.div_ceil(4)
                })
            })
            .collect();
        assert_eq!(expected_costs[1]["context_chars"], 1000);
        assert_eq!(expected_costs[1]["hook_char_margin"], 0);
        assert_eq!(
            manifest["cost_report"],
            json!({
                "budget":{"max_tokens":70000,"max_window_share":0.15,"compact_window":200000,
                    "hook_char_cap":1000,"skill_description_cap":1536},
                "token_cap":30000,"roles":expected_costs
            })
        );
    }
    assert!(
        !root.join(".claude").exists(),
        "proposal installed live artifacts"
    );
    assert!(!root.join("constitutions/hylla.json").exists());
}

#[test]
fn board_install_stamp_preserves_independent_wire_provenance() {
    let (_d, root) = checkout();
    let wire = board_wire();
    let declaration = declaration(&root, &wire);
    accepted(&root, &declaration);
    let stamp: Value =
        serde_json::from_slice(&fs::read(root.join(".claude/constitution/stamp.json")).unwrap())
            .unwrap();
    let metadata = &stamp["board"]["metadata"];
    assert!(metadata.is_object(), "board provenance must not be null");
    assert_eq!(stamp["board"]["source"], "selection");
    assert_eq!(stamp["board"]["approval"], APPROVAL);
    assert_eq!(
        stamp["board"]["transport"],
        serde_json::from_slice::<Value>(&fs::read(&declaration).unwrap()).unwrap()
    );
    assert_eq!(
        metadata["approval"],
        json!({
            "card_id":WORK_CARD,"node_id":APPROVAL,"kind":"comment","author":"orch",
            "body":wire["approval"]["entry"]["body"]
        })
    );
    let hash = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let keys = [
        "selection",
        "shared-key",
        "shared-leaf",
        "role-key",
        "orch-git",
        "skill-key",
        "skill-leaf",
    ];
    assert_eq!(wire["cards"].as_object().unwrap().len(), keys.len());
    let pins: Vec<_> = keys
        .iter()
        .map(|key| {
            json!({
                "card_key":key,"version":format!("opaque-{key}-v1"),
                "body_sha256":hash(wire["cards"][*key]["body"].as_str().unwrap().as_bytes())
            })
        })
        .collect();
    let paths = [
        ".claude/constitution/roles/orch.md",
        ".claude/skills/test/SKILL.md",
    ];
    let files: BTreeMap<_, _> = paths
        .iter()
        .map(|path| (*path, hash(&fs::read(root.join(path)).unwrap())))
        .collect();
    assert_eq!(
        metadata["generation"],
        json!({
            "schema_version":1,"approval_node_id":APPROVAL,"pins":pins,"files":files,
            "warning":"Revocation is not detected."
        })
    );
    assert_eq!(stamp["files"], json!(files));
    let expected_rule = |key: &str, prose: &str| {
        json!({
            "id":key,"title":key,"body":prose,
            "source":format!("[{key}](hylla://board/card/{key})")
        })
    };
    let mut document = metadata["document"].clone();
    let digest = document["digest"].as_str().expect("document digest");
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(stamp["document_digest"], digest);
    document["digest"] = json!("");
    assert_eq!(
        document,
        json!({
            "format":1,"digest":"",
            "budget":{"max_tokens":70000,"max_window_share":0.15,"compact_window":200000,
                      "hook_char_cap":10000,"skill_description_cap":1536},
            "roles":["builder","orch"],
            "constitutions":[
                {"id":"shared","title":"shared-key","shared":true,"roles":[],
                 "index":"Every agent reads the shared rules.",
                 "rules":[expected_rule("shared-leaf", SHARED_BODY)]},
                {"id":"orch","title":"role-key","shared":false,"roles":["orch"],
                 "index":"Orch authority stays separate from shared rules.",
                 "rules":[expected_rule("orch-git", ROLE_BODY)]}
            ],
            "skills":[{"name":"test","title":"skill-key","trigger":"Use for test work.",
                       "index":"Use the smallest real-boundary test.","requires":["shared"],
                       "rules":[expected_rule("skill-leaf", SKILL_BODY)]}]
        })
    );
    assert_eq!(
        hash(&fs::read(root.join(".claude/constitution/bin/constitution-hook")).unwrap()),
        stamp["hook_digest"].as_str().unwrap()
    );
}

#[test]
fn board_fixture_serves_exact_cards_and_named_approval() {
    use hylla_runtime::upstream::{UpstreamCommand, UpstreamSession};
    let (_d, root) = checkout();
    let wire = board_wire();
    let path = declaration(&root, &wire);
    let config: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let argv = config["argv"].as_array().unwrap();
    let command = UpstreamCommand {
        command: argv[0].as_str().unwrap().to_owned(),
        args: argv[1..]
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect(),
        env: Vec::new(),
    };
    let mut session = UpstreamSession::open(
        &command,
        Path::new(config["cwd"].as_str().unwrap()),
        std::time::Duration::from_millis(5000),
    )
    .expect("synthetic MCP handshake");
    for (key, expected) in wire["cards"].as_object().unwrap() {
        let actual = session
            .call_tool(
                "hylla_card_get",
                json!({"card_id":key,"include_threads":false}),
            )
            .unwrap();
        assert_eq!(&actual, expected, "wire card {key}");
    }
    let actual = session
        .call_tool("hylla_board_entry_get", json!({"entry_id":APPROVAL}))
        .unwrap();
    assert_eq!(actual, wire["approval"], "named protocol-author approval");
}

#[test]
fn board_install_rejects_unknown_duplicate_and_unpaired_options_before_writing() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    let base = [
        "board-install",
        "--mcp",
        declaration.to_str().unwrap(),
        "--source",
        "selection",
        "--approval",
        APPROVAL,
    ];
    for extra in [vec!["--unknown", "value"], vec!["--source", "selection"]] {
        let mut args = base.to_vec();
        args.extend(extra);
        let out = xtask(&root, &args, "yes\n", &[]);
        refused(&out, "usage: constitution board-install");
        assert!(!root.join(".claude").exists());
    }
    for trailing in ["--source", "--unknown"] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .arg("constitution")
            .args(base)
            .arg("--root")
            .arg(&root)
            .arg(trailing)
            .current_dir(&root);
        let out = super::run(command, "yes\n", &[]);
        refused(&out, "usage: constitution board-install");
        assert!(!text(&out).contains("panicked"));
        assert!(!root.join(".claude").exists());
    }
    accepted(&root, &declaration);
}

#[cfg(unix)]
#[test]
fn board_install_refuses_target_and_ancestor_symlinks_after_preview() {
    use std::os::unix::fs::symlink;

    for (kind, linked, name) in [
        ("target", ".claude/skills/test/SKILL.md", "SKILL.md"),
        ("ancestor", ".claude/constitution/roles", "orch.md"),
        ("agents", "AGENTS.md", "AGENTS.md"),
    ] {
        let ancestor = kind == "ancestor";
        let (_d, root) = checkout();
        let declaration = declaration(&root, &board_wire());
        let destination = root.join("owned-link-destination");
        fs::create_dir(&destination).unwrap();
        let destination_file = destination.join(name);
        fs::write(&destination_file, "owned destination must stay unchanged").unwrap();
        let link = root.join(linked);
        let out = install_after_preview(&root, &declaration, || {
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            if kind == "agents" {
                // AGENTS.md exists before the prompt; it becomes a link while the person reads.
                fs::remove_file(&link).unwrap();
            }
            symlink(
                if ancestor {
                    &destination
                } else {
                    &destination_file
                },
                &link,
            )
            .unwrap();
        });
        refused(&out, &format!("symlink target refused: {}", link.display()));
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(&destination_file).unwrap(),
            "owned destination must stay unchanged"
        );
        assert!(!root.join(".claude/constitution/stamp.json").exists());
        assert!(!root.join(".claude/constitution/bin").exists());
        assert!(!text(&out).contains("constitution install: wrote"));
    }
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    accepted(&root, &declaration);
}

#[test]
fn board_install_reports_non_directory_ancestor_instead_of_treating_it_as_missing() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    let out = install_after_preview(&root, &declaration, || {
        fs::create_dir_all(root.join(".claude/constitution")).unwrap();
        fs::write(
            root.join(".claude/constitution/roles"),
            "owned non-directory ancestor",
        )
        .unwrap();
        let error =
            fs::symlink_metadata(root.join(".claude/constitution/roles/orch.md")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);
    });
    refused(&out, "inspecting install target");
    assert_eq!(
        fs::read_to_string(root.join(".claude/constitution/roles")).unwrap(),
        "owned non-directory ancestor"
    );
    assert!(!text(&out).contains("constitution install: wrote"));
    fs::rename(
        root.join(".claude/constitution/roles"),
        root.join("saved-ancestor"),
    )
    .unwrap();
    accepted(&root, &declaration);
}

#[test]
fn board_install_reports_directory_read_error_instead_of_treating_it_as_missing() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    let target = root.join(".claude/constitution/roles/orch.md");
    let out = install_after_preview(&root, &declaration, || {
        fs::create_dir_all(&target).unwrap();
        let error = fs::read(&target).unwrap_err();
        assert_ne!(error.kind(), std::io::ErrorKind::NotFound);
    });
    refused(&out, &format!("reading {}", target.display()));
    assert!(target.is_dir());
    assert!(!root.join(".claude/constitution/stamp.json").exists());
    assert!(!root.join(".claude/constitution/bin").exists());
    assert!(!text(&out).contains("constitution install: wrote"));
    fs::rename(&target, root.join("saved-directory")).unwrap();
    accepted(&root, &declaration);
}

#[test]
fn board_install_requires_yes_and_preserves_full_bodies_without_legacy_json() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    let agents_before = fs::read(root.join("AGENTS.md")).unwrap();
    for answer in ["", "no\n", "y\n", "YES please\n"] {
        let out = install(&root, &declaration, answer);
        assert!(!out.status.success(), "answer {answer:?}: {}", text(&out));
        assert!(
            text(&out).contains("write AGENTS.md between its marker lines"),
            "preview before acceptance: {}",
            text(&out)
        );
        assert!(
            !root.join(".claude").exists(),
            "refusal created target artifacts"
        );
        assert_eq!(
            fs::read(root.join("AGENTS.md")).unwrap(),
            agents_before,
            "refusal changed AGENTS.md"
        );
    }
    accepted(&root, &declaration);
}

#[test]
fn board_install_missing_or_wrong_author_approval_writes_no_targets() {
    for author in [None, Some("builder")] {
        let (_d, root) = checkout();
        let mut wire = board_wire();
        if let Some(author) = author {
            wire["approval"]["entry"]["author"] = json!(author);
        } else {
            wire["approval"] = Value::Null;
        }
        let declaration = declaration(&root, &wire);
        let out = install(&root, &declaration, "yes\n");
        refused(&out, "approval");
        assert!(
            !root.join(".claude").exists(),
            "invalid approval wrote targets"
        );
        assert!(!root.join("constitutions/hylla.json").exists());
    }
}

#[test]
fn board_install_stale_source_version_approval_writes_no_targets() {
    let (_d, root) = checkout();
    let mut wire = board_wire();
    // Content and hashes remain identical; only the source-set protocol version changes.
    wire["cards"]["selection"]["version"] = json!("opaque-selection-v2");
    let declaration = declaration(&root, &wire);
    let out = install(&root, &declaration, "yes\n");
    refused(&out, "approval");
    assert!(
        !root.join(".claude").exists(),
        "stale source approval wrote targets"
    );
}

#[test]
fn board_install_hook_warns_when_explicit_role_artifact_is_missing() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    accepted(&root, &declaration);
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(
        ctx.contains(ROLE_BODY),
        "accepted role must load before testing damage: {v}"
    );
    assert!(
        v.get("systemMessage").is_none(),
        "accepted control warned: {v}"
    );
    // Move only a file owned by this throwaway install, leaving its stamp and source unchanged.
    fs::rename(
        root.join(".claude/constitution/roles/orch.md"),
        root.join("withheld-orch.md"),
    )
    .unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    super::warned(&v, &ctx, "orch.md");
    assert!(
        !ctx.contains(ROLE_BODY),
        "damaged generation leaked role body: {v}"
    );
}

#[test]
fn board_hook_startup_and_resume_output_requires_current_source_and_exact_artifacts() {
    let (_d, root) = checkout();
    let original = board_wire();
    let declaration = declaration(&root, &original);
    accepted(&root, &declaration);
    for source in ["startup", "resume"] {
        let (v, ctx) = super::hook_event(&root, Some("orch"), source);
        assert!(v.get("systemMessage").is_none(), "{source} control: {v}");
        assert!(ctx.contains(ROLE_BODY), "{source} full body: {ctx}");
    }
    let wire_path = root.join("synthetic-board/board-wire.json");
    let mut drifted = original.clone();
    drifted["cards"]["selection"]["version"] = json!("source-only-drift");
    fs::write(&wire_path, drifted.to_string()).unwrap();
    let (v, ctx) = super::hook_event(&root, Some("orch"), "resume");
    super::warned(&v, &ctx, "source/approval drift");
    fs::write(&wire_path, original.to_string()).unwrap();
    let artifact = root.join(".claude/skills/test/SKILL.md");
    let original_artifact = fs::read(&artifact).unwrap();
    fs::write(&artifact, "artifact-only-drift").unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    super::warned(&v, &ctx, "artifact drift");
    fs::write(&artifact, original_artifact).unwrap();
    let agents = root.join("AGENTS.md");
    let original_agents = fs::read_to_string(&agents).unwrap();
    let edited = original_agents.replace(SHARED_BODY, "An edit by hand.");
    assert_ne!(edited, original_agents);
    fs::write(&agents, edited).unwrap();
    for source in ["startup", "resume"] {
        let (v, ctx) = super::hook_event(&root, Some("orch"), source);
        super::warned(&v, &ctx, "AGENTS.md: its marked lines differ");
        super::warned(&v, &ctx, "cargo xtask constitution board-install");
        assert!(!ctx.contains(ROLE_BODY));
    }
    fs::write(&agents, &original_agents).unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(
        v.get("systemMessage").is_none(),
        "restored AGENTS.md control: {v}"
    );
    assert!(ctx.contains(ROLE_BODY));
    fs::rename(&wire_path, root.join("withheld-board.json")).unwrap();
    let (v, ctx) = super::hook_event(&root, Some("orch"), "resume");
    super::warned(&v, &ctx, "read failure");
    assert!(!ctx.contains(ROLE_BODY));
}

#[test]
fn board_hook_checks_metadata_document_digest_and_file_hashes_independently() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    accepted(&root, &declaration);
    let path = root.join(".claude/constitution/stamp.json");
    let original = fs::read(&path).unwrap();
    for forged in ["metadata", "document_digest", "files"] {
        let mut stamp: Value = serde_json::from_slice(&original).unwrap();
        let expected = match forged {
            "metadata" => {
                stamp["board"]["metadata"] = json!({"independently_forged":true});
                "installed board pins or metadata differ"
            }
            "document_digest" => {
                stamp["document_digest"] = json!("independently-forged-digest");
                "installed board pins or metadata differ"
            }
            "files" => {
                stamp["files"][".claude/constitution/roles/orch.md"] =
                    json!("independently-forged-hash");
                "artifact membership or hashes differ"
            }
            _ => unreachable!(),
        };
        fs::write(&path, stamp.to_string()).unwrap();
        let (v, ctx) = hook(&root, Some("orch"));
        super::warned(&v, &ctx, expected);
        assert!(!ctx.contains(ROLE_BODY));
        fs::write(&path, &original).unwrap();
        let (v, ctx) = hook(&root, Some("orch"));
        assert!(
            v.get("systemMessage").is_none(),
            "restored {forged} control: {v}"
        );
        assert!(ctx.contains(ROLE_BODY));
    }
}

#[test]
fn board_hook_accepts_declared_shared_only_role_and_refuses_undeclared_role() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    accepted(&root, &declaration);
    for role in ["orch", "builder"] {
        let (v, ctx) = hook(&root, Some(role));
        assert!(v.get("systemMessage").is_none(), "declared {role}: {v}");
        if role == "builder" {
            assert_eq!(
                ctx,
                "Role builder: the shared rules in AGENTS.md are this role's whole constitution."
            );
            assert!(!ctx.contains(ROLE_BODY));
            assert!(!root.join(".claude/constitution/roles/builder.md").exists());
        } else {
            assert!(ctx.contains(ROLE_BODY));
        }
    }
    let (v, ctx) = hook(&root, Some("undeclared"));
    super::warned(&v, &ctx, "is not a role the board declares");
    assert!(!ctx.contains(ROLE_BODY));
}

#[test]
fn board_hook_regenerates_required_stamp_membership_instead_of_trusting_it() {
    let (_d, root) = checkout();
    let declaration = declaration(&root, &board_wire());
    accepted(&root, &declaration);
    let path = root.join(".claude/constitution/stamp.json");
    let original = fs::read(&path).unwrap();
    for omitted in [
        ".claude/constitution/roles/orch.md",
        ".claude/skills/test/SKILL.md",
    ] {
        let mut stamp: Value = serde_json::from_slice(&original).unwrap();
        stamp["files"].as_object_mut().unwrap().remove(omitted);
        fs::write(&path, stamp.to_string()).unwrap();
        for source in ["startup", "resume"] {
            let (v, ctx) = super::hook_event(&root, Some("orch"), source);
            super::warned(&v, &ctx, "artifact membership");
            assert!(!ctx.contains(ROLE_BODY));
        }
    }
    // AGENTS.md is spliced, never a stamped artifact: a stamp that names it is not the generation.
    for named in ["AGENTS.md", ".claude/constitution/shared.md"] {
        let mut stamp: Value = serde_json::from_slice(&original).unwrap();
        let digest: String = Sha256::digest(fs::read(root.join("AGENTS.md")).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        stamp["files"][named] = json!(digest);
        fs::write(&path, stamp.to_string()).unwrap();
        let (v, ctx) = hook(&root, Some("orch"));
        super::warned(&v, &ctx, "artifact membership");
        assert!(!ctx.contains(ROLE_BODY));
    }
}

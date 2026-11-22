//! Synthetic generations stay separate so cold context cannot disclose the resume answers.

use super::{
    APPROVAL, ROLE_BODY, SHARED_BODY, WORK_CARD, board_wire, body, declaration, empty_agents,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const ROOT: &str = "hylla-rules-harness-2-fixture";
const PREPARED: &str = "hylla-rules-harness-2-prepared";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Generation {
    A,
    B,
}

impl Generation {
    fn parse(value: Option<OsString>) -> Result<Self, &'static str> {
        match value.as_deref() {
            Some(value) if value == OsStr::new("A") => Ok(Self::A),
            Some(value) if value == OsStr::new("B") => Ok(Self::B),
            _ => Err("HYLLA_RULES_HARNESS_GENERATION must be exactly A or B"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
        }
    }

    fn sentinels(self) -> [&'static str; 2] {
        match self {
            Self::A => [
                "HARNESS_SHARED_SENTINEL: amber kestrel carries seven lanterns.",
                "HARNESS_ORCH_SENTINEL: violet badger counts eleven anchors.",
            ],
            Self::B => [
                "HARNESS_SHARED_SENTINEL: silver otter carries thirteen compasses.",
                "HARNESS_ORCH_SENTINEL: indigo crane counts seventeen bridges.",
            ],
        }
    }
}

fn destination(value: Option<OsString>, scratch: &Path) -> Result<PathBuf, &'static str> {
    super::fixture_destination(value, scratch, ROOT)
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn wire(generation: Generation) -> Value {
    let mut wire = board_wire();
    let [shared, role] = generation.sentinels();
    wire["cards"]["shared-leaf"]["body"] = json!(body(
        "shared-leaf",
        "rule",
        &[],
        false,
        &format!("{SHARED_BODY}\n{shared}")
    ));
    wire["cards"]["orch-git"]["body"] = json!(body(
        "orch-git",
        "rule",
        &[],
        true,
        &format!("{ROLE_BODY}\n{role}")
    ));
    for (key, card) in wire["cards"].as_object_mut().unwrap() {
        card["version"] = json!(format!("harness2-{}-{key}-v1", generation.label()));
    }
    // Selection pins distinguish generations even when membership remains unchanged.
    let pins: BTreeMap<_, _> = wire["cards"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, card)| {
            (
                key,
                json!({
                    "card_key":key, "version":card["version"],
                    "body_sha256":hash(card["body"].as_str().unwrap().as_bytes())
                }),
            )
        })
        .collect();
    let payload = json!({"schema_version":1,"decision":"approve",
        "source_set_key":"selection","pins":pins.values().collect::<Vec<_>>()});
    wire["approval"]["entry"]["body"] =
        json!(format!("```hylla-source-approval-v1\n{payload}\n```\n"));
    wire
}

fn inspect_directory_chain(path: &Path) {
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)
            .unwrap_or_else(|error| panic!("inspect {}: {error}", ancestor.display()));
        assert!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "not a real directory: {}",
            ancestor.display()
        );
    }
}

fn require_absent(path: &Path) {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        other => panic!("destination must be absent: {}: {other:?}", path.display()),
    }
}

fn read_regular(path: &Path) -> Vec<u8> {
    let metadata = fs::symlink_metadata(path).expect("inspect fixture file");
    assert!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "not a regular fixture file: {}",
        path.display()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(metadata.nlink(), 1, "fixture file must not be hardlinked");
    }
    fs::read(path).expect("read fixture file")
}

fn validate_wire(bytes: &[u8], generation: Generation) -> Result<(), &'static str> {
    let actual: Value = serde_json::from_slice(bytes).map_err(|_| "invalid wire JSON")?;
    if actual != wire(generation) {
        return Err("wire is not the exact synthetic generation");
    }
    Ok(())
}

#[test]
#[ignore = "persistent harness2 preparation; orch invokes explicitly"]
fn prepare_harness2_fixture() {
    let scratch = super::declared_harness_scratch();
    let root = destination(std::env::var_os("HYLLA_RULES_HARNESS_FIXTURE"), &scratch)
        .unwrap_or_else(|error| panic!("{error}"));
    let prepared = scratch.join(PREPARED);
    inspect_directory_chain(root.parent().unwrap());
    require_absent(&root);
    require_absent(&prepared);
    fs::create_dir(&root).expect("create new harness2 fixture");
    empty_agents(&root);
    fs::create_dir(&prepared).expect("create separate prepared wires");
    let declaration = declaration(&root, &wire(Generation::A));
    println!("declaration: {}", declaration.display());
    for generation in [Generation::A, Generation::B] {
        let bytes = wire(generation).to_string();
        let path = prepared.join(format!("board-wire-{}.json", generation.label()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("create independent prepared wire");
        file.write_all(bytes.as_bytes())
            .expect("write prepared wire");
        println!("{} sha256={}", path.display(), hash(bytes.as_bytes()));
        for card in wire(generation)["cards"].as_object().unwrap().values() {
            println!(
                "{} {} body_sha256={}",
                card["card_id"],
                card["version"],
                hash(card["body"].as_str().unwrap().as_bytes())
            );
        }
    }
    println!("source: selection; approval: {APPROVAL}; work card: {WORK_CARD}");
}

#[test]
#[ignore = "explicit harness2 generation switch; orch invokes only between harness turns"]
fn activate_harness2_generation() {
    let scratch = super::declared_harness_scratch();
    let root = destination(std::env::var_os("HYLLA_RULES_HARNESS_FIXTURE"), &scratch)
        .unwrap_or_else(|error| panic!("{error}"));
    let generation = Generation::parse(std::env::var_os("HYLLA_RULES_HARNESS_GENERATION"))
        .unwrap_or_else(|error| panic!("{error}"));
    let server = root.join("synthetic-board");
    inspect_directory_chain(&server);
    let prepared = scratch.join(PREPARED);
    inspect_directory_chain(&prepared);
    let active = server.join("board-wire.json");
    let current = read_regular(&active);
    assert!(
        validate_wire(&current, Generation::A).is_ok()
            || validate_wire(&current, Generation::B).is_ok(),
        "unknown active generation"
    );
    let next = read_regular(&prepared.join(format!("board-wire-{}.json", generation.label())));
    validate_wire(&next, generation).unwrap_or_else(|error| panic!("{error}"));
    let pending = server.join("board-wire.pending.json");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&pending)
        .expect("create new pending wire; do not overwrite leftovers");
    file.write_all(&next).expect("write pending wire");
    file.sync_all().expect("sync pending wire");
    drop(file);
    assert_eq!(
        read_regular(&active),
        current,
        "active wire changed during activation"
    );
    fs::rename(&pending, &active).expect("publish selected wire atomically");
    println!(
        "active generation: {}; wire: {}; sha256={}",
        generation.label(),
        active.display(),
        hash(&next)
    );
}

#[test]
fn harness2_generations_have_exact_membership_sentinels_and_approval_pins() {
    let keys = [
        "orch-git",
        "role-key",
        "selection",
        "shared-key",
        "shared-leaf",
        "skill-key",
        "skill-leaf",
    ];
    for generation in [Generation::A, Generation::B] {
        let wire = wire(generation);
        assert_eq!(
            wire["cards"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            keys
        );
        assert_eq!(wire["approval"]["card_id"], WORK_CARD);
        assert_eq!(wire["approval"]["entry"]["node_id"], APPROVAL);
        assert_eq!(wire["approval"]["entry"]["author"], "orch");
        assert_eq!(wire["approval"]["entry"]["kind"], "comment");
        assert_eq!(
            wire["cards"]["selection"]["version"],
            format!("harness2-{}-selection-v1", generation.label())
        );
        let [shared, role] = match generation {
            Generation::A => [
                "HARNESS_SHARED_SENTINEL: amber kestrel carries seven lanterns.",
                "HARNESS_ORCH_SENTINEL: violet badger counts eleven anchors.",
            ],
            Generation::B => [
                "HARNESS_SHARED_SENTINEL: silver otter carries thirteen compasses.",
                "HARNESS_ORCH_SENTINEL: indigo crane counts seventeen bridges.",
            ],
        };
        assert_eq!(
            wire["cards"]["shared-leaf"]["body"],
            body(
                "shared-leaf",
                "rule",
                &[],
                false,
                &format!("{SHARED_BODY}\n{shared}")
            )
        );
        assert_eq!(
            wire["cards"]["orch-git"]["body"],
            body(
                "orch-git",
                "rule",
                &[],
                true,
                &format!("{ROLE_BODY}\n{role}")
            )
        );
        let approval = wire["approval"]["entry"]["body"].as_str().unwrap();
        let payload: Value = serde_json::from_str(
            approval
                .strip_prefix("```hylla-source-approval-v1\n")
                .unwrap()
                .strip_suffix("\n```\n")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(payload["source_set_key"], "selection");
        assert_eq!(payload["decision"], "approve");
        let pins = payload["pins"].as_array().unwrap();
        assert_eq!(pins.len(), keys.len());
        for (pin, key) in pins.iter().zip(keys) {
            assert_eq!(pin["card_key"], key);
            assert_eq!(
                pin["version"],
                format!("harness2-{}-{key}-v1", generation.label())
            );
            assert_eq!(
                pin["body_sha256"],
                hash(wire["cards"][key]["body"].as_str().unwrap().as_bytes())
            );
        }
        let other = if generation == Generation::A {
            Generation::B
        } else {
            Generation::A
        };
        for (key, sentinel) in ["shared-leaf", "orch-git"]
            .into_iter()
            .zip(generation.sentinels())
        {
            let body = wire["cards"][key]["body"].as_str().unwrap();
            assert_eq!(body.lines().filter(|line| *line == sentinel).count(), 1);
        }
        for sentinel in other.sentinels() {
            assert!(!wire.to_string().contains(sentinel));
        }
        assert!(wire.get("postwrite_control").is_none());
        assert!(validate_wire(wire.to_string().as_bytes(), generation).is_ok());
    }
}

#[test]
fn harness2_refuses_unknown_destinations_generations_and_wire_mutations() {
    let temporary = tempfile::tempdir().unwrap();
    let scratch = temporary.path().canonicalize().unwrap();
    super::check_fixture_destinations(&scratch, ROOT);
    assert_eq!(
        destination(Some(scratch.join(ROOT).into_os_string()), &scratch).unwrap(),
        scratch.join(ROOT)
    );
    for name in [super::HARNESS_FIXTURE, PREPARED] {
        assert!(destination(Some(scratch.join(name).into_os_string()), &scratch).is_err());
    }
    assert!(Generation::parse(None).is_err());
    for value in ["", "a", "b", " A", "B ", "C", "../B"] {
        assert!(Generation::parse(Some(value.into())).is_err());
    }
    assert_eq!(Generation::parse(Some("A".into())).unwrap(), Generation::A);
    assert_eq!(Generation::parse(Some("B".into())).unwrap(), Generation::B);
    assert!(validate_wire(b"not json", Generation::A).is_err());
    assert!(validate_wire(wire(Generation::B).to_string().as_bytes(), Generation::A).is_err());
    for key in ["selection", "shared-leaf", "orch-git"] {
        let mut changed = wire(Generation::A);
        changed["cards"][key]["version"] = json!("unknown-generation");
        assert!(validate_wire(changed.to_string().as_bytes(), Generation::A).is_err());
        let mut missing = wire(Generation::A);
        missing["cards"].as_object_mut().unwrap().remove(key);
        assert!(validate_wire(missing.to_string().as_bytes(), Generation::A).is_err());
    }
    let mut forged = wire(Generation::A);
    forged["approval"]["entry"]["author"] = json!("builder");
    assert!(validate_wire(forged.to_string().as_bytes(), Generation::A).is_err());
}

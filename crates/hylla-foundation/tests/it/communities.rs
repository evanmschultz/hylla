//! Community detection over a real ingest: the shipped edge weights cover
//! every edge kind the ingest writes, every node present lands in exactly one
//! community, and the result is the same bytes in a second process reading
//! the same corpus (determinism by construction, no randomness).

use crate::support;

use std::process::Command;

use hylla_cli::cmd::common;
use hylla_search::analytics::{Community, EdgeKindWeights, communities, community_projection};
use support::*;

/// Set in the child process to the data root of the corpus it must read.
const CHILD_CONFIG: &str = "HYLLA_FOUNDATION_COMMUNITIES_DATA";
const BEGIN: &str = "<<<communities-bytes\n";
const END: &str = ">>>communities-bytes";
const TEST_NAME: &str =
    "communities::communities_on_the_ingested_fixture_are_byte_identical_across_processes";

async fn detect_bytes(data: &camino::Utf8Path) -> String {
    let storage = common::open_storage(&common::HostEnv::with_data_dir(data))
        .await
        .expect("setup: open corpus storage");
    let got = communities(&storage, Some(scope()), None, None)
        .await
        .expect("the shipped weights cover every edge kind the real ingest writes");
    serde_json::to_string(&got).expect("serialize communities")
}

fn leaves(communities: &[Community], out: &mut Vec<Vec<hylla_model::NodeId>>) {
    for c in communities {
        match c {
            Community::Leaf(ids) => out.push(ids.clone()),
            Community::Internal(children) => leaves(children, out),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn communities_on_the_ingested_fixture_are_byte_identical_across_processes() {
    if let Some(config) = std::env::var_os(CHILD_CONFIG) {
        let config = camino::Utf8PathBuf::from_path_buf(config.into())
            .expect("setup: utf-8 data root from the parent");
        println!("{BEGIN}{}{END}", detect_bytes(&config).await);
        return;
    }

    require_all_servers();
    let world = Foundation::new();
    world.ingest_ok().await;

    let storage = world.storage().await;
    let got = communities(&storage, Some(scope()), None, None)
        .await
        .expect("the shipped weights cover every edge kind the real ingest writes");
    let projection = community_projection(
        &storage,
        Some(scope()),
        None,
        &EdgeKindWeights::shipped().expect("shipped weights parse"),
    )
    .await
    .expect("projection at HEAD");

    let mut placed = Vec::new();
    let mut groups = Vec::new();
    leaves(&got.communities, &mut groups);
    for g in &groups {
        placed.extend(g.iter().cloned());
    }
    placed.sort();
    eprintln!(
        "communities: {} top-level, {} leaves, {} nodes, {} weighted pairs, dropped {:?}",
        got.communities.len(),
        groups.len(),
        got.node_count,
        got.edge_count,
        got.dropped
    );
    assert_eq!(
        placed, projection.nodes,
        "every node present at HEAD sits in exactly one community"
    );
    assert!(
        got.communities.len() > 1,
        "a five-language fixture must not collapse into one community: {:?}",
        got.communities.len()
    );

    let bytes = serde_json::to_string(&got).expect("serialize communities");
    assert_eq!(
        detect_bytes(&world.data).await,
        bytes,
        "a second read in this process"
    );

    let exe = std::env::current_exe().expect("test binary path");
    let out = Command::new(exe)
        .args(["--exact", TEST_NAME, "--nocapture"])
        .env(CHILD_CONFIG, world.data.as_str())
        .output()
        .expect("child test process runs");
    assert!(out.status.success(), "child failed: {out:?}");
    let stdout = String::from_utf8(out.stdout).expect("utf-8 child output");
    let start = stdout.find(BEGIN).expect("child printed its bytes") + BEGIN.len();
    let end = stdout[start..].find(END).expect("child closed its bytes") + start;
    assert_eq!(&stdout[start..end], bytes, "a second process");
}

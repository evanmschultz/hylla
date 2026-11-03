//! Send samples retain their absolute arrival times so slow work cannot lower the offered rate.

use super::*;

const WATCHERS: usize = 2;
const SAMPLES: usize = 6;
const SNAPSHOTS_PER_SEND: u32 = 1 + 2 * WATCHERS as u32;
const ARRIVAL_NS: u64 = 60_000_000_000 * SNAPSHOTS_PER_SEND as u64 / 19;

#[derive(Debug)]
struct Sample {
    scheduled_us: u128,
    started_us: u128,
    completed_us: u128,
    saved: bool,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug)]
enum Arm {
    QuietBefore,
    Watchers,
    QuietAfter,
}

/// This measurement is opt-in: its long fixed arrival schedule belongs in the load queue.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement: queue explicitly; matched CPU and saturation arms remain owed"]
async fn send_arrivals_with_actual_serve_watchers() {
    let mut counts = Vec::new();
    for arm in [Arm::QuietBefore, Arm::Watchers, Arm::QuietAfter] {
        counts.push(run(arm).await);
    }
    assert!(
        counts.windows(2).all(|pair| pair[0] == pair[1]),
        "unequal snapshot counts cannot support attribution: {counts:?}"
    );
}

async fn run(arm: Arm) -> u64 {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut nodes = Vec::new();
    let mut edges = std::collections::HashMap::new();
    for index in 0..4100 {
        let key = format!("load-card-{index}");
        let id = work.id_for(WorkNodeKind::Card, &key).expect("card id");
        nodes.push(NewWorkNode {
            kind: WorkNodeKind::Card,
            key,
            author: author(ASKER),
            body: "unrelated card".to_owned(),
            to: Vec::new(),
        });
        for thread in 0..4 {
            let key = format!("load-thread-{index}-{thread}");
            let comment = work
                .id_for(WorkNodeKind::Comment, &key)
                .expect("comment id");
            nodes.push(NewWorkNode {
                kind: WorkNodeKind::Comment,
                key,
                author: author(PERSON),
                body: "unrelated ".repeat(103),
                to: Vec::new(),
            });
            edges.insert(comment, vec![(WorkEdgeKind::On, id.clone())]);
        }
    }
    // Keep fixture creation outside the measured interval.
    for node in nodes {
        let id = work.id_for(node.kind, &node.key).expect("node id");
        let links = edges.remove(&id).unwrap_or_default();
        work.create(node, &links).await.expect("fixture node");
    }
    let recipients: Vec<_> = (0..WATCHERS).map(|n| format!("load-watcher-{n}")).collect();
    let mut watchers = Vec::new();
    if matches!(arm, Arm::Watchers) {
        for who in &recipients {
            let mut serve = Serve::spawn_as(&fixture.data_dir, who);
            let init = serve.initialize();
            assert!(init["serverInfo"].is_object(), "{init}");
            watchers.push(serve);
        }
    }
    let mut writers = Vec::new();
    for _ in 0..SAMPLES {
        writers.push((fixture.work().await, fixture.settings().await));
    }
    let before = work.high_water().await.expect("before pin").value();
    let start = Instant::now();
    let (completed, mut results) = tokio::sync::mpsc::channel(SAMPLES);
    let schedule = async {
        let mut tasks = Vec::new();
        for (index, (writer, settings)) in writers.into_iter().enumerate() {
            let deadline = start + Duration::from_nanos(ARRIVAL_NS * index as u64);
            tokio::time::sleep_until(deadline.into()).await;
            let to = recipients.clone();
            let completed = completed.clone();
            tasks.push(tokio::spawn(async move {
                let started_us = start.elapsed().as_micros();
                let body = format!("send sample {index}: {}", "界🙂".repeat(512));
                let result = card_comment(
                    &writer,
                    &settings,
                    &author(PERSON),
                    CardCommentRequest {
                        card_id: CARD.to_owned(),
                        key: format!("measured-{index}"),
                        text: body.clone(),
                        to: Some(to.clone()),
                        attachments: Vec::new(),
                        markups: Vec::new(),
                        label: None,
                        links: Vec::new(),
                    },
                )
                .await;
                let completed_us = start.elapsed().as_micros();
                if let Ok(saved) = &result {
                    let id = hylla_fe_api::parse_node_id(&saved.node_id).expect("saved id");
                    assert_eq!(
                        writer.node(&id).await.expect("persisted comment").body,
                        body
                    );
                }
                let sample = Sample {
                    scheduled_us: deadline.duration_since(start).as_micros(),
                    started_us,
                    completed_us,
                    saved: result.is_ok(),
                    error: result.as_ref().err().map(ToString::to_string),
                };
                completed
                    .send((sample, result.map(|saved| saved.node_id)))
                    .await
                    .expect("sample receiver");
            }));
        }
        drop(completed);
        for task in tasks {
            task.await.expect("sample task");
        }
    };
    let collect = async {
        let mut samples = Vec::new();
        while let Some((sample, result)) = results.recv().await {
            if let Ok(item) = result {
                let id = hylla_fe_api::parse_node_id(&item).expect("saved id");
                for (index, who) in recipients.iter().enumerate() {
                    if matches!(arm, Arm::Watchers) {
                        let event = watchers[index].next_event();
                        assert_eq!(event["meta"]["item_id"], item);
                        await_receipt_by(&work, &item, who, ReceiptStage::Delivered).await;
                    } else {
                        work.record_receipt(&id, &author(who), ReceiptStage::Delivered)
                            .await
                            .expect("replacement delivered");
                    }
                    work.record_receipt(&id, &author(who), ReceiptStage::Received)
                        .await
                        .expect("received");
                }
            }
            samples.push(sample);
        }
        samples
    };
    let ((), samples) = tokio::join!(schedule, collect);
    let after = work.high_water().await.expect("after pin").value();
    let snapshots = u64::try_from((after - before) / hylla_model::Snapshot::SCALE)
        .expect("measured committed snapshot count must be nonnegative");
    for sample in &samples {
        println!(
            "send_load arm={arm:?} scheduled_us={} started_us={} completed_us={} lag_us={} latency_us={} saved={} error={:?}",
            sample.scheduled_us,
            sample.started_us,
            sample.completed_us,
            sample.started_us.saturating_sub(sample.scheduled_us),
            sample.completed_us - sample.started_us,
            sample.saved,
            sample.error
        );
    }
    println!(
        "send_load arm={arm:?} samples={} snapshots={snapshots} watcher_processes={} elapsed_us={} cpu_match=NOT_MEASURED attribution=NOT_PROVEN",
        samples.len(),
        watchers.len(),
        start.elapsed().as_micros()
    );
    for serve in watchers {
        serve.finish();
    }
    assert!(samples.iter().all(|s| s.saved), "{samples:?}");
    assert_eq!(snapshots, SAMPLES as u64 * u64::from(SNAPSHOTS_PER_SEND));
    snapshots
}

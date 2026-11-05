use super::*;

#[tokio::test]
async fn matched_question_words_tick_measure() {
    question_words_tick_samples(9, false).await;
}

#[tokio::test]
async fn interleaved_question_words_tick_sample() {
    question_words_tick_samples(1, false).await;
}

#[tokio::test]
async fn interleaved_question_words_refresh_sample() {
    question_words_tick_samples(1, true).await;
}

async fn question_words_tick_samples(rounds: usize, refresh: bool) {
    let mut fixtures = Vec::new();
    for changed in [0, 10, 100] {
        let dir = tempfile::tempdir().unwrap();
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        let limits = WorkLimits::resolve(&cascade()).unwrap();
        for i in 0..500 {
            let card = card(&work, &format!("matched-{i}"), "orchestrator", &[]).await;
            if i >= 200 {
                continue;
            }
            let question = work
                .ask_about_card(&card, author("orchestrator"), &limits, None)
                .await
                .unwrap();
            if i >= changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &author("orchestrator"),
                        None,
                        Some("Edited words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
            work.answer(&question, author("reviewer"), "yes")
                .await
                .unwrap();
            if i < changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &author("orchestrator"),
                        None,
                        Some("Edited words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
        }
        fixtures.push((dir, work, changed, Vec::new()));
    }
    for round in 0..rounds {
        for offset in 0..3 {
            let (_, work, _, samples) = &mut fixtures[(round + offset) % 3];
            let mut watcher = Watcher::start(channel(None), Arc::clone(work), None);
            if refresh {
                let first = watcher.poll().await.unwrap();
                assert_eq!(
                    first
                        .iter()
                        .filter(|event| event.content.contains("reviewer answered:"))
                        .count(),
                    200
                );
                let target = work
                    .node(
                        &work
                            .id_for(hylla_work::WorkNodeKind::Card, "matched-0")
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
                let limits = WorkLimits::resolve(&cascade()).unwrap();
                hylla_work::Board::new(work, &settings)
                    .edit(
                        &target,
                        &author("orchestrator"),
                        None,
                        Some(format!("Refresh words {round}")),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
            let start = std::time::Instant::now();
            let events = watcher.poll().await.unwrap();
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.content.contains("reviewer answered:"))
                    .count(),
                200
            );
            samples.push(ms);
        }
    }
    for (_, _, changed, samples) in &mut fixtures {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "QUESTION_TICK refresh={refresh} changed={changed} cards=500 answered=200 samples={rounds} mean_ms={:.3} median_ms={:.3} min_ms={:.3} max_ms={:.3}",
            samples.iter().sum::<f64>() / rounds as f64,
            samples[rounds / 2],
            samples[0],
            samples[rounds - 1]
        );
    }
}

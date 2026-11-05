use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn matched_question_words_board_measure() {
    question_words_board_samples(9).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interleaved_question_words_board_sample() {
    question_words_board_samples(1).await;
}

async fn question_words_board_samples(rounds: usize) {
    let mut fixtures = Vec::new();
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
    let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
    for changed in [0, 10, 100] {
        let dir = tempfile::tempdir().unwrap();
        let (work, spy) = counted_work(dir.path()).await;
        seed_board(&work, 500, dir.path()).await;
        let settings = seeded_settings().await;
        let head = work.head().await.unwrap();
        let cards: Vec<_> = head
            .ids_of(WorkNodeKind::Card)
            .into_iter()
            .filter(|id| head.node(id).unwrap().title.is_some())
            .take(200)
            .collect();
        for (i, id) in cards.into_iter().enumerate() {
            let card = head.node(&id).unwrap();
            let maker = work.maker(&card.id).await.unwrap();
            let question = work
                .ask_about_card(&card, author("orchestrator"), &limits, None)
                .await
                .unwrap();
            if i >= changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &maker,
                        None,
                        Some("Edited card words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
            work.answer(&question, author("developer"), "yes")
                .await
                .unwrap();
            if i < changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &maker,
                        None,
                        Some("Edited card words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
        }
        crate::work_board::kanban_board(&work, &settings, None)
            .await
            .unwrap();
        fixtures.push((dir, work, spy, settings, changed, Vec::new()));
    }
    for round in 0..rounds {
        for offset in 0..3 {
            let index = (round + offset) % 3;
            let (_, work, spy, settings, _, samples) = &mut fixtures[index];
            spy.take();
            let start = Instant::now();
            let board = crate::work_board::kanban_board(work, settings, None)
                .await
                .unwrap();
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let counts = spy.take();
            assert_eq!(board.free_cards.len(), 490);
            samples.push((ms, counts));
        }
    }
    for (_, _, _, _, changed, samples) in &mut fixtures {
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!(
            "QUESTION_BOARD changed={changed} cards=500 answered=200 samples={rounds} mean_ms={:.3} median_ms={:.3} min_ms={:.3} max_ms={:.3} calls_drains={:?}",
            samples.iter().map(|s| s.0).sum::<f64>() / rounds as f64,
            samples[rounds / 2].0,
            samples[0].0,
            samples[rounds - 1].0,
            samples.iter().map(|s| s.1).collect::<Vec<_>>()
        );
    }
}

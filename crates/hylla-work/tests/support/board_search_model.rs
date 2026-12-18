//! Use the loopback fixture's vector recipe for stored text and queries alike,
//! without starting a listener. The board's token guard and vector index stay real.

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::time::Duration;

use hylla_llm::{
    BatchLimits, BoundedEmbedder, CL100K_BASE, Embedder, GuardConfig, LlmError, TokenCounter,
};
use hylla_work::BoardEmbedder;

const DIM: u32 = 16;

pub fn vector(text: &str) -> Vec<f32> {
    hylla_test_support::fixture_server::bag_of_words_vector(text, DIM as usize)
}

struct BagOfWords;

#[async_trait::async_trait]
impl Embedder for BagOfWords {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        Ok(inputs.iter().map(|text| vector(text)).collect())
    }

    fn model_id(&self) -> &str {
        "fixture-bag-of-words"
    }
}

pub fn embedder() -> BoardEmbedder {
    BoardEmbedder::new(
        BoundedEmbedder::from_double_for_tests(Arc::new(BagOfWords), Duration::from_secs(5)),
        GuardConfig {
            max_input_tokens: 8192,
            margin: 0,
            batch: BatchLimits {
                max_batch_tokens: NonZeroUsize::new(100_000).expect("batch token limit"),
                max_batch_items: None,
                max_batch_bytes: None,
            },
        },
        TokenCounter::resolve(CL100K_BASE).expect("fixture tokenizer"),
        NonZeroU32::new(DIM).expect("vector width"),
    )
}

//! How long each step of one board search took and how many rows each part
//! read, so a slow or timed-out search says where its time went. A search
//! fills it as it goes; a step that never ended stays empty, which is what a
//! search cut off by its deadline shows. It names no card, so it may be logged;
//! a search that withholds columns logs no row count, since the counts take in
//! rows on withheld cards.

use std::fmt;
use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// One step of a board search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStep {
    /// Reading the setting, the model declaration and the vector handle.
    Setup,
    /// Resolving the model and opening the vector handle, inside the setup.
    VectorsOpen,
    /// Where every card sits, and the decisions laid over them.
    NarrowRead,
    /// The keyword part, whole.
    KeywordPart,
    /// The meaning part, whole: the embed call, the scan and the thread walk.
    MeaningPart,
    /// The call that embeds the query.
    EmbedCall,
    /// The exact scan of every stored vector.
    VectorScan,
    /// The walk of every card's thread edges.
    ThreadWalk,
    /// Fusing the two parts' ranks.
    Fuse,
    /// Reading the page's cards.
    PageRead,
}

impl SearchStep {
    const ALL: [Self; 10] = [
        Self::Setup,
        Self::VectorsOpen,
        Self::NarrowRead,
        Self::KeywordPart,
        Self::MeaningPart,
        Self::EmbedCall,
        Self::VectorScan,
        Self::ThreadWalk,
        Self::Fuse,
        Self::PageRead,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::VectorsOpen => "vectors_open",
            Self::NarrowRead => "narrow_read",
            Self::KeywordPart => "keyword_part",
            Self::MeaningPart => "meaning_part",
            Self::EmbedCall => "embed_call",
            Self::VectorScan => "vector_scan",
            Self::ThreadWalk => "thread_walk",
            Self::Fuse => "fuse",
            Self::PageRead => "page_read",
        }
    }

    fn slot(self) -> usize {
        self as usize
    }
}

/// Node and edge rows each part of one search read, as the report's
/// `board_rows_read` counts them, and the keyword index hits it read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchRows {
    /// Where every card sits, and the decisions laid over them.
    pub narrow: usize,
    /// The keyword part.
    pub keyword: usize,
    /// The meaning part.
    pub meaning: usize,
    /// The page's cards.
    pub page: usize,
    /// Keyword index hits.
    pub keyword_hits: usize,
}

/// The steps and rows of one board search, filled while it runs. Shared by
/// reference, so the caller still holds it when the deadline drops the search.
#[derive(Debug, Default)]
pub struct SearchSteps {
    took: Mutex<[StepTime; SearchStep::ALL.len()]>,
    narrow: AtomicUsize,
    keyword: AtomicUsize,
    meaning: AtomicUsize,
    page: AtomicUsize,
    keyword_hits: AtomicUsize,
    rows_withheld: AtomicBool,
}

#[derive(Debug, Default, Copy, Clone)]
struct StepTime {
    running: Option<Instant>,
    ended: Option<Duration>,
}

impl SearchSteps {
    pub(crate) fn start(&self, step: SearchStep) -> Instant {
        let now = Instant::now();
        self.slots_mut()[step.slot()].running = Some(now);
        now
    }

    /// Caller-visible step timings. Unlike the log, this never includes row counts.
    #[must_use]
    pub fn deadline_timings(&self) -> String {
        let slots = self.slots();
        let now = Instant::now();
        SearchStep::ALL
            .map(|step| {
                let slot = slots[step.slot()];
                let state = match (slot.running, slot.ended) {
                    (Some(start), _) => format!("running for {}ms", (now - start).as_millis()),
                    (None, Some(took)) => format!("ended in {}ms", took.as_millis()),
                    (None, None) => "not started".to_owned(),
                };
                format!("{}={state}", step.name())
            })
            .join(", ")
    }
    /// How long `step` took; `None` when it never ended.
    #[must_use]
    pub fn took(&self, step: SearchStep) -> Option<Duration> {
        self.slots()[step.slot()].ended
    }

    /// The rows each part read.
    #[must_use]
    pub fn rows(&self) -> SearchRows {
        SearchRows {
            narrow: self.narrow.load(Ordering::Relaxed),
            keyword: self.keyword.load(Ordering::Relaxed),
            meaning: self.meaning.load(Ordering::Relaxed),
            page: self.page.load(Ordering::Relaxed),
            keyword_hits: self.keyword_hits.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn ended(&self, step: SearchStep, started: Instant) {
        self.slots_mut()[step.slot()] = StepTime {
            running: None,
            ended: Some(started.elapsed()),
        };
    }

    /// Adds the time since `started` to `step`, for a step that works again
    /// later.
    pub(crate) fn extend(&self, step: SearchStep, started: Instant) {
        let took = started.elapsed();
        let mut slots = self.slots_mut();
        let slot = &mut slots[step.slot()];
        slot.ended = Some(slot.ended.unwrap_or_default() + took);
        slot.running = None;
    }

    /// Runs `future` as `step`, recording its time when it ends.
    pub(crate) async fn time<T>(&self, step: SearchStep, future: impl Future<Output = T>) -> T {
        let started = self.start(step);
        let out = future.await;
        self.ended(step, started);
        out
    }

    pub(crate) fn read(&self, part: Part, rows: usize) {
        self.counter(part).store(rows, Ordering::Relaxed);
    }

    /// Keeps the row counts out of the log line, for a search that withholds
    /// columns.
    pub(crate) fn withhold_rows(&self) {
        self.rows_withheld.store(true, Ordering::Relaxed);
    }

    /// Adds `rows` to what `part` read, for a part that reads again later.
    pub(crate) fn add(&self, part: Part, rows: usize) {
        self.counter(part).fetch_add(rows, Ordering::Relaxed);
    }

    fn counter(&self, part: Part) -> &AtomicUsize {
        match part {
            Part::Narrow => &self.narrow,
            Part::Keyword => &self.keyword,
            Part::Meaning => &self.meaning,
            Part::Page => &self.page,
            Part::KeywordHits => &self.keyword_hits,
        }
    }

    /// Clears what an earlier try of the same search recorded past its setup.
    pub(crate) fn restart(&self) {
        {
            let mut took = self.slots_mut();
            for step in SearchStep::ALL {
                if !matches!(step, SearchStep::Setup | SearchStep::VectorsOpen) {
                    took[step.slot()] = StepTime::default();
                }
            }
        }
        for part in [
            Part::Narrow,
            Part::Keyword,
            Part::Meaning,
            Part::Page,
            Part::KeywordHits,
        ] {
            self.read(part, 0);
        }
    }

    fn slots(&self) -> [StepTime; SearchStep::ALL.len()] {
        *self
            .took
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn slots_mut(&self) -> std::sync::MutexGuard<'_, [StepTime; SearchStep::ALL.len()]> {
        self.took
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// What a row count belongs to.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    Narrow,
    Keyword,
    Meaning,
    Page,
    KeywordHits,
}

/// One line: each step's milliseconds, `-` for a step that never ended,
/// then the rows each part read, or `rows withheld` for a search that
/// withholds columns.
impl fmt::Display for SearchSteps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let took = self.slots();
        for step in SearchStep::ALL {
            match took[step.slot()].ended {
                Some(d) => write!(f, "{}={}ms ", step.name(), d.as_millis())?,
                None => write!(f, "{}=- ", step.name())?,
            }
        }
        if self.rows_withheld.load(Ordering::Relaxed) {
            return f.write_str("rows withheld");
        }
        let rows = self.rows();
        write!(
            f,
            "rows narrow={} keyword={} meaning={} page={} keyword_hits={}",
            rows.narrow, rows.keyword, rows.meaning, rows.page, rows.keyword_hits
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_that_never_ended_shows_as_a_dash_and_a_retry_clears_past_the_setup() {
        let steps = SearchSteps::default();
        steps.ended(SearchStep::Setup, Instant::now());
        steps.ended(SearchStep::KeywordPart, Instant::now());
        steps.read(Part::Keyword, 7);
        let line = steps.to_string();
        assert!(line.starts_with("setup=0ms vectors_open=- "), "{line}");
        assert!(line.contains("keyword_part=0ms"), "{line}");
        assert!(
            line.ends_with("keyword=7 meaning=0 page=0 keyword_hits=0"),
            "{line}"
        );
        steps.restart();
        assert!(steps.took(SearchStep::Setup).is_some());
        assert_eq!(steps.took(SearchStep::KeywordPart), None);
        assert_eq!(steps.rows(), SearchRows::default());
    }

    mod real_wait {
        use super::*;

        #[test]
        fn a_step_that_works_again_adds_its_time() {
            let steps = SearchSteps::default();
            steps.ended(SearchStep::KeywordPart, Instant::now());
            let first = steps.took(SearchStep::KeywordPart).expect("ended");
            let started = Instant::now();
            std::thread::sleep(Duration::from_millis(2));
            steps.extend(SearchStep::KeywordPart, started);
            let both = steps.took(SearchStep::KeywordPart).expect("ended");
            assert!(both >= first + Duration::from_millis(2), "{both:?}");
            steps.extend(SearchStep::Fuse, Instant::now());
            assert!(steps.took(SearchStep::Fuse).is_some());
        }
    }

    #[test]
    fn a_search_that_withholds_columns_logs_no_row_count() {
        let steps = SearchSteps::default();
        steps.read(Part::KeywordHits, 3);
        steps.withhold_rows();
        let line = steps.to_string();
        assert!(line.ends_with("page_read=- rows withheld"), "{line}");
        assert!(!line.contains("keyword_hits"), "{line}");
    }
}

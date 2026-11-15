//! Limits that leave a title's and a body's length unbounded, for text no
//! write may refuse for its size: the person's own words, and text the board
//! already holds that a write only carries over. The caller decides which
//! text that is; these limits only say it. A key stays bounded: it is a name
//! a caller picks, not anyone's words.

use crate::WorkLimits;

impl WorkLimits {
    /// These limits with no bound on a title's or a body's length. The
    /// blank, one-plain-line and key checks stay.
    #[must_use]
    pub fn without_text_limits(self) -> Self {
        Self {
            title_max_chars: usize::MAX,
            body_max_chars: usize::MAX,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{WorkError, WorkLimits};

    fn declared() -> WorkLimits {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        WorkLimits::resolve(&cascade).expect("limits")
    }

    /// A title and a body far over the declared limits pass, while a blank
    /// or broken title, a blank body and an over-long key are still refused.
    /// Catches an unbounded set that drops a shape check or frees keys.
    #[test]
    fn unbounded_text_keeps_every_check_but_length() {
        let declared = declared();
        let free = declared.without_text_limits();
        let title = "t".repeat(declared.title_max_chars() * 3);
        let body = "b".repeat(declared.body_max_chars() * 3);
        assert!(matches!(
            declared.check_title(&title),
            Err(WorkError::TooLong { .. })
        ));
        assert!(free.check_title(&title).is_ok());
        assert!(free.check_body("body", &body).is_ok());
        assert!(matches!(free.check_title("  "), Err(WorkError::EmptyTitle)));
        assert!(matches!(
            free.check_title("two\nlines"),
            Err(WorkError::BadTitle { .. })
        ));
        assert!(matches!(
            free.check_body("body", " "),
            Err(WorkError::EmptyBody { .. })
        ));
        assert!(matches!(
            free.check_key(&"k".repeat(10_000)),
            Err(WorkError::TooLong { field: "key", .. })
        ));
    }
}

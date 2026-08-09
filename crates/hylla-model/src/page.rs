//! `Page<T>` — the single truncation-reporting shape every bounded read
//! returns.
//!
//! The Go MVP defaulted graph reads to `first:100` with no signal that a
//! result had been cut off (`docs/archive/RUST_REWRITE_EVALUATION.md` "storage-model"
//! CHANGE item; SPEC §1.1.22 NO SILENT CAPS). This rebuild's rule is: the
//! *only* way a caller gets fewer rows than exist is an explicit
//! `NonZeroU32` `limit` passed to a `*_page` call, and when that happens the
//! result says so via `truncated` — never a bare `Vec<T>` that looks
//! complete either way. `next_cursor` lets the caller resume; `truncated`
//! tells them a resume is actually needed (as opposed to `next_cursor` being
//! `None` because the query is exhausted).

use serde::{Deserialize, Serialize};

use crate::cursor::Cursor;

/// One page of results from a bounded (`limit`-ed) storage read.
///
/// `truncated` is true exactly when `items.len() == limit` and the
/// underlying query had more rows available — i.e. this page does NOT
/// represent "everything that matched", and the caller must follow
/// `next_cursor` to see the rest. It is false for the final page of a
/// paged read, and always false for the unbounded stream reads (`nodes`/
/// `edges`), which are cursor-drained by default and never truncate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    /// The rows returned by this page.
    pub items: Vec<T>,
    /// Token to pass as `after` on the next `*_page` call to continue past
    /// this page, or `None` if there is nothing further.
    pub next_cursor: Option<Cursor>,
    /// True when `limit` cut the result short and more rows remain
    /// unread — the explicit, non-silent truncation signal (SPEC §1.1.22).
    pub truncated: bool,
}

impl<T> Page<T> {
    /// Builds a final (non-truncated, no-continuation) page — the common
    /// case when a query's full result set fit within one page.
    pub fn complete(items: Vec<T>) -> Self {
        Self {
            items,
            next_cursor: None,
            truncated: false,
        }
    }

    /// Builds a page that was cut short by `limit`, with `next_cursor`
    /// pointing at the next unread row.
    pub fn truncated(items: Vec<T>, next_cursor: Cursor) -> Self {
        Self {
            items,
            next_cursor: Some(next_cursor),
            truncated: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn complete_page_has_no_cursor_and_is_not_truncated() {
        let page = Page::complete(vec![1, 2, 3]);
        assert_eq!(page.items, vec![1, 2, 3]);
        assert_eq!(page.next_cursor, None);
        assert!(!page.truncated);
    }

    #[test]
    fn truncated_page_carries_a_resume_cursor() {
        let page = Page::truncated(vec![1, 2], Cursor::new("rowid:2"));
        assert!(page.truncated);
        assert_eq!(page.next_cursor, Some(Cursor::new("rowid:2")));
    }

    #[test]
    fn truncated_flag_round_trips_through_serde() {
        let page = Page::truncated(vec!["a".to_string()], Cursor::new("tok"));
        let json = serde_json::to_string(&page).unwrap();
        let back: Page<String> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, page);
        assert!(back.truncated);

        let complete: Page<String> = Page::complete(vec!["b".to_string()]);
        let json2 = serde_json::to_string(&complete).unwrap();
        let back2: Page<String> = serde_json::from_str(&json2).unwrap();
        assert_eq!(back2, complete);
        assert!(!back2.truncated);
    }
}

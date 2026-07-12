//! Builds [`hylla_model::Page`] responses for `nodes_page`/`edges_page` from
//! a "fetch `limit + 1` rows" batch — the standard way to detect whether
//! more rows remain without a separate `COUNT(*)` round trip.
//!
//! SPEC §1.1.22 NO SILENT CAPS requires every bounded read to say, loudly,
//! whether it was cut short. `reads.rs` always issues its SQL with
//! `LIMIT limit + 1`; this module is the one place that turns that
//! over-fetched batch into the honest `Page<T>` shape — either every row
//! fit (`Page::complete`) or one extra row proved more remain
//! (`Page::truncated`, with `next_cursor` pointing at the last row actually
//! returned).

use std::num::NonZeroU32;

use hylla_model::Page;

use crate::cursor::ResumeKey;

/// Turns `items` (fetched with `LIMIT limit + 1`) into a `Page<T>`.
///
/// If `items` has more than `limit` entries, the extra one is dropped and
/// the page reports `truncated = true` with `next_cursor` derived from the
/// last KEPT item via `resume_key`; otherwise every fetched row is kept and
/// the page is `complete` (not truncated, no cursor) — this is what tells a
/// caller "you have seen everything" as opposed to "call back with this
/// cursor for more".
///
/// `resume_key` is a closure rather than a fixed field accessor because the
/// resume shape differs between nodes (`node_id` alone) and edges (the
/// composite `(from_id, to_id, kind)` identity) — see [`ResumeKey`].
pub(crate) fn build_page<T>(
    mut items: Vec<T>,
    limit: NonZeroU32,
    resume_key: impl FnOnce(&T) -> ResumeKey,
) -> Page<T> {
    let limit = limit.get() as usize;
    if items.len() > limit {
        items.truncate(limit);
        let cursor = items
            .last()
            .map(resume_key)
            .expect("truncate(limit) with limit >= 1 always leaves at least one item")
            .into_cursor();
        Page::truncated(items, cursor)
    } else {
        Page::complete(items)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn exact_fit_batch_is_complete_not_truncated() {
        let limit = NonZeroU32::new(3).unwrap();
        let page = build_page(vec![1, 2, 3], limit, |n| ResumeKey::Node(n.to_string()));
        assert_eq!(page.items, vec![1, 2, 3]);
        assert!(!page.truncated);
        assert_eq!(page.next_cursor, None);
    }

    #[test]
    fn under_limit_batch_is_complete() {
        let limit = NonZeroU32::new(5).unwrap();
        let page = build_page(vec![1, 2], limit, |n| ResumeKey::Node(n.to_string()));
        assert_eq!(page.items, vec![1, 2]);
        assert!(!page.truncated);
    }

    #[test]
    fn over_limit_batch_drops_the_extra_row_and_reports_truncated() {
        let limit = NonZeroU32::new(2).unwrap();
        let page = build_page(vec![1, 2, 3], limit, |n| ResumeKey::Node(n.to_string()));
        assert_eq!(page.items, vec![1, 2]);
        assert!(page.truncated);
        assert!(page.next_cursor.is_some());
    }

    #[test]
    fn truncated_cursor_is_derived_from_the_last_kept_item() {
        let limit = NonZeroU32::new(2).unwrap();
        let page = build_page(vec!["a", "b", "c"], limit, |s| {
            ResumeKey::Node((*s).to_string())
        });
        let expected = ResumeKey::Node("b".to_string()).into_cursor();
        assert_eq!(page.next_cursor, Some(expected));
    }
}

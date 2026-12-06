//! The thread entries whose text holds a set of words, on the cards offered,
//! best match first: what the `[[` picker offers when a comment is linked
//! from another card.
//!
//! The keyword index drives the read, so it costs the words' hits, never the
//! board's comments. One statement ranks the hits; a second finds each hit's
//! card as the walk reaches it, by a seek on its own `on` edge (an answer's
//! through its `answers` edge first). Both run in one read, so they see the
//! same file.

use std::collections::HashSet;
use std::sync::Arc;

use hylla_model::{EdgeQuery, NodeId, Scope, Snapshot, SnapshotPredicate};
use hylla_storage::{WorkEntryHit, WorkEntryWalk};
use rusqlite::types::Value;

use crate::board_text::PinCheck;
use crate::search::{KeywordIndex, fts5_phrase, parse_node_id};
use crate::window::{ALIASED_NODE_IDENTITY, Layout, push_snapshot_predicate, without_start_seek};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// The node kinds that are entries in a card's thread.
const ENTRY_KINDS: &str = "'work.comment','work.question','work.answer','work.outcome'";

impl SqliteStorage {
    /// Backs [`hylla_storage::Storage::work_entry_hits`]: the entries of
    /// `scope` open at `at` whose indexed text holds every word of `whole`
    /// and a word that begins with `prefix`, best match first and, among
    /// equal matches, the newest row first. The walk passes the first `skip`
    /// hits unread, then keeps each hit whose card is in `offered` until it
    /// holds `want`. An empty ask finds nothing and reads nothing.
    ///
    /// The hits are ranked once, with no cut: a walk for one column goes as
    /// deep as its hits lie without ranking again. The ranking carries each
    /// hit's row number and nothing else of the row; a hit the walk reaches
    /// costs one more statement, which reads its id and seeks its card. The
    /// ranking and every seek run in one read on one connection, at the same
    /// `at`.
    ///
    /// On a Legacy file the index holds each row's stored JSON, so a hit may
    /// hold a word only in a name or a key of it, or inside a longer word
    /// after a line break's `n`. The statement drops a hit whose own text
    /// cannot hold each word at a word's start, and any board-change line; it
    /// keeps any hit it cannot rule out, so the caller still checks the
    /// entry's own text.
    ///
    /// # Errors
    /// [`SqliteError::KeywordPinOutrun`] on a Compact file when a row the pin
    /// saw has closed since; [`SqliteError::CorruptRow`] for an id this
    /// adapter did not write; [`SqliteError::NotBuiltForLean`] on a Lean file;
    /// [`SqliteError::Backend`] on a query failure.
    #[allow(clippy::too_many_arguments)]
    pub async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offered: Arc<HashSet<NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<WorkEntryWalk, SqliteError> {
        let index = self.keyword_index()?;
        let Some(expr) = match_expr(whole, prefix, index) else {
            return Ok(WorkEntryWalk {
                hits: Vec::new(),
                walked: 0,
                ended: true,
            });
        };
        let layout = self.layout();
        let pin_check = match index {
            KeywordIndex::Legacy => None,
            KeywordIndex::Compact => {
                PinCheck::of(layout, Some(scope), Some(SnapshotPredicate::At(at)))?
            }
        };
        let ask = Ask {
            expr: &expr,
            whole,
            prefix,
        };
        let (ranked_sql, ranked_params) = ranked_hits_sql(layout, scope, &ask, at, skip, index);
        let card_seek = CardSeek::of(layout, scope, at);
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                let mut ranked = conn.prepare(&ranked_sql)?;
                let mut card_of = conn.prepare(&card_seek.sql)?;
                let mut found = ranked.query(rusqlite::params_from_iter(ranked_params.iter()))?;
                // One list of values for every seek: only the hit's row
                // number, the last of them, changes from hit to hit.
                let mut seek_params = card_seek.params.clone();
                let row_number_at = seek_params.len() - 1;
                let mut walk = WorkEntryWalk {
                    hits: Vec::new(),
                    walked: 0,
                    ended: false,
                };
                while walk.hits.len() < want as usize {
                    let Some(row) = found.next()? else {
                        walk.ended = true;
                        break;
                    };
                    walk.walked += 1;
                    seek_params[row_number_at] = Value::Integer(row.get(0)?);
                    let (id, card): (String, Option<String>) = card_of
                        .query_row(rusqlite::params_from_iter(seek_params.iter()), |hit| {
                            Ok((hit.get(0)?, hit.get(1)?))
                        })?;
                    let Some(card) = card.as_deref().map(parse_node_id).transpose()? else {
                        continue;
                    };
                    if offered.contains(&card) {
                        walk.hits.push(WorkEntryHit {
                            id: parse_node_id(&id)?,
                            card,
                        });
                    }
                }
                drop(found);
                steps.add(&ranked);
                steps.add(&card_of);
                Ok(walk)
            })
            .await
    }
}

/// The FTS5 expression for the ask: every whole word, and the prefix as a
/// beginning, each quoted so no typed mark is read as syntax, so a row must
/// hold them all. `None` when nothing is asked.
fn match_expr(whole: &[String], prefix: Option<&str>, index: KeywordIndex) -> Option<String> {
    let asked = whole
        .iter()
        .filter(|w| !w.is_empty())
        .map(|w| (w.as_str(), ""))
        .chain(prefix.filter(|p| !p.is_empty()).map(|p| (p, " *")));
    let parts: Vec<String> = match index {
        KeywordIndex::Compact => asked
            .map(|(word, star)| format!("{}{star}", fts5_phrase(word)))
            .collect(),
        // The old format's index reads stored JSON, where a word after a line break or a tab follows `\n` or `\t` and is indexed with that `n` or `t` in front (card search-line-start-word-not-found-2026-11-12).
        KeywordIndex::Legacy => asked
            .map(|(word, star)| {
                let forms: Vec<String> = ["", "n", "t"]
                    .iter()
                    .map(|lead| format!("{}{star}", fts5_phrase(&format!("{lead}{word}"))))
                    .collect();
                format!("({})", forms.join(" OR "))
            })
            .collect(),
    };
    let join = match index {
        KeywordIndex::Compact => " ",
        KeywordIndex::Legacy => " AND ",
    };
    (!parts.is_empty()).then(|| parts.join(join))
}

/// An entry's own text in a Legacy row's stored JSON, lower-cased: its title
/// and its body, as a JSON array. A missing title or body is `null` in it,
/// which can only let more rows through.
const OWN_TEXT: &str = "lower(json_extract(n.content, '$.title', '$.body'))";

/// Where a word starts in an entry's own text as stored JSON, as the `GLOB`
/// pattern before the word: after a character that is no ASCII letter, digit
/// or backslash (a space, a mark, the quote that opens a string); after two
/// backslashes, which is how a typed backslash is stored; after an escape
/// that ends in a letter (`\n`, `\t`, `\r`, `\b`, `\f`); and after a `\uXXXX`
/// escape. `GLOB` reads a backslash as itself, in a class too. A lone
/// backslash is left out of the first pattern because it begins an escape:
/// the `n` of a stored line break is no word.
const WORD_STARTS: [&str; 4] = [
    "*[^a-z0-9\\]",
    "*\\\\",
    "*\\[nrtbf]",
    "*\\u[0-9a-f][0-9a-f][0-9a-f][0-9a-f]",
];

/// What follows a word asked whole: a character that is no ASCII letter or
/// digit. In stored JSON that is the string's closing quote, a mark, or the
/// backslash of an escape; a character beyond ASCII keeps the row by itself.
const WHOLE_WORD_END: &str = "[^a-z0-9]*";

/// What follows the beginning of a word still being typed: anything.
const BEGINNING_END: &str = "*";

/// The Legacy clause that keeps a hit only when its own text may hold every
/// word asked at a word's start, with one `?` for each word and each of its
/// patterns; `None` when it names none. It is never stricter than the caller's check of
/// the text, which splits the text on every character that is not a letter or
/// a digit. The text is searched as stored JSON, where only a run of ASCII
/// letters and digits is certain to be written as it is, so any other word is
/// never looked for; such a word holds no `GLOB` mark (`*`, `?`, `[`, `]`), so
/// each pattern matches the word as typed. SQLite's `lower` folds ASCII
/// letters only, so a text beyond ASCII is always kept, and each word is
/// looked for in lower case.
fn own_text_clause(whole: &[String], prefix: Option<&str>) -> Option<(String, Vec<Value>)> {
    let words: Vec<(String, &str)> = whole
        .iter()
        .map(|word| (word.as_str(), WHOLE_WORD_END))
        .chain(prefix.map(|word| (word, BEGINNING_END)))
        .filter(|(w, _)| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(|(word, end)| (word.to_ascii_lowercase(), end))
        .collect();
    if words.is_empty() {
        return None;
    }
    // A plain `instr` first: most rows that lack the word fail there, before
    // the slower patterns run.
    let starts = vec![format!("{OWN_TEXT} GLOB ?"); WORD_STARTS.len()].join(" OR ");
    let held =
        vec![format!("(instr({OWN_TEXT}, ?) > 0 AND ({starts}))"); words.len()].join(" AND ");
    let patterns = words
        .iter()
        .flat_map(|(word, end)| {
            std::iter::once(Value::Text(word.clone())).chain(
                WORD_STARTS
                    .iter()
                    .map(move |before| Value::Text(format!("{before}{word}{end}"))),
            )
        })
        .collect();
    Some((
        format!("(length({OWN_TEXT}) <> length(CAST({OWN_TEXT} AS BLOB)) OR ({held}))"),
        patterns,
    ))
}

/// The column of each index that holds a row's text: the Legacy index's
/// `name` holds a row's key, and the Compact index's `key` only a card's.
fn text_column(index: KeywordIndex) -> &'static str {
    match index {
        KeywordIndex::Legacy => "content",
        KeywordIndex::Compact => "text",
    }
}

/// The edge clauses of a read at `at`, unqualified, so inside a subquery over
/// `edges` they name its own row. As in the card-place read, `snapshot_start`
/// is kept from the planner, so the seek on `from_id` drives.
fn edge_clauses(layout: Layout, scope: &Scope, at: Snapshot) -> (String, Vec<Value>) {
    let (clauses, params) = crate::reads::edge_predicates(
        layout,
        &EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        },
    );
    let clauses: Vec<String> = clauses.into_iter().map(without_start_seek).collect();
    (clauses.join(" AND "), params)
}

/// What one walk asks of the index: its FTS5 expression, and the words it
/// was made from.
struct Ask<'a> {
    expr: &'a str,
    whole: &'a [String],
    prefix: Option<&'a str>,
}

/// The statement that reads one hit by its row number: its id, and the card
/// its `on` edge names, or for an answer the card its question's `on` edge
/// names; `NULL` for the card when no open edge ties the hit to one.
struct CardSeek {
    sql: String,
    /// The values in the order of the statement's marks. The last is the
    /// hit's row number, still to fill in.
    params: Vec<Value>,
}

impl CardSeek {
    fn of(layout: Layout, scope: &Scope, at: Snapshot) -> Self {
        let (edges, edge_params) = edge_clauses(layout, scope, at);
        let on = |from: &str| {
            format!(
                "(SELECT to_id FROM edges WHERE relation_kind = 'on' AND {edges} AND from_id = {from} LIMIT 1)"
            )
        };
        let question = format!(
            "(SELECT to_id FROM edges WHERE relation_kind = 'answers' AND {edges} AND from_id = h.node_id LIMIT 1)"
        );
        let sql = format!(
            "SELECT h.node_id,
                 CASE WHEN h.kind = 'work.answer' THEN {through} ELSE {direct} END
             FROM nodes h WHERE h.rowid = ?",
            through = on(&question),
            direct = on("h.node_id"),
        );
        // In the order the marks appear: the answer's two seeks, the direct
        // seek, then the row number.
        let mut params = Vec::new();
        params.extend(edge_params.iter().cloned());
        params.extend(edge_params.iter().cloned());
        params.extend(edge_params);
        params.push(Value::Null);
        Self { sql, params }
    }
}

/// The statement that ranks every hit of the ask and passes the first `skip`.
/// It carries each hit's row number alone and reads no edge, so a hit the
/// walk never reaches costs neither its id nor a card seek.
fn ranked_hits_sql(
    layout: Layout,
    scope: &Scope,
    ask: &Ask<'_>,
    at: Snapshot,
    skip: u64,
    index: KeywordIndex,
) -> (String, Vec<Value>) {
    let table = index.table();
    let mut clauses = vec![
        format!("{table} MATCH ?"),
        format!("n.kind IN ({ENTRY_KINDS})"),
    ];
    let mut node_params = vec![Value::Text(format!(
        "{} : ({})",
        text_column(index),
        ask.expr
    ))];
    if index == KeywordIndex::Legacy {
        // The Compact index never holds a board-change line, nor a row's
        // stored keys and names; this one does. Both are read from the row
        // the join has already read.
        let mut kept = "json_type(n.content, '$.change') IS NULL".to_owned();
        if let Some((clause, words)) = own_text_clause(ask.whole, ask.prefix) {
            kept = format!("{kept} AND {clause}");
            node_params.extend(words);
        }
        // As a `WHEN` condition the clause stops at its first deciding part;
        // as a value SQLite would work out every part of it for each hit.
        clauses.push(format!(
            "CASE WHEN json_valid(n.content) THEN (CASE WHEN {kept} THEN 1 ELSE 0 END) ELSE 0 END"
        ));
    }
    push_snapshot_predicate(
        layout,
        &mut clauses,
        &mut node_params,
        Some(SnapshotPredicate::At(at)),
        ALIASED_NODE_IDENTITY,
    );
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    for (column, value) in [
        ("scope_kind", scope_kind),
        ("artifact_id", artifact_id),
        ("branch", branch),
    ] {
        clauses.push(format!("n.{column} = ?"));
        node_params.push(Value::Text(value.to_owned()));
    }
    let sql = format!(
        "SELECT n.rowid, -bm25({table}) AS relevance
         FROM {table} CROSS JOIN nodes n ON n.rowid = {table}.rowid
         WHERE {}
         ORDER BY relevance DESC, n.rowid DESC
         LIMIT -1 OFFSET ?",
        clauses.join(" AND "),
    );
    let mut params = node_params;
    params.push(Value::Integer(i64::try_from(skip).unwrap_or(i64::MAX)));
    (sql, params)
}

#[cfg(test)]
mod tests {
    use hylla_model::ArtifactRef;
    use hylla_storage::BoardFormat;

    use super::*;
    use crate::{StoreRole, WriteContention};

    /// On the old format each word is asked in its three indexed forms, every
    /// typed mark still quoted; the Compact ask is the words side by side.
    #[test]
    fn the_legacy_ask_names_each_word_in_three_forms() {
        let whole = ["plan".to_owned(), "a\"b".to_owned()];
        assert_eq!(
            match_expr(&whole, Some("re"), KeywordIndex::Legacy).as_deref(),
            Some(
                r#"("plan" OR "nplan" OR "tplan") AND ("a""b" OR "na""b" OR "ta""b") AND ("re" * OR "nre" * OR "tre" *)"#
            )
        );
        assert_eq!(
            match_expr(&whole, Some("re"), KeywordIndex::Compact).as_deref(),
            Some(r#""plan" "a""b" "re" *"#)
        );
        assert_eq!(match_expr(&[], None, KeywordIndex::Legacy), None);
    }

    /// The own-text clause looks only for a word of ASCII letters and digits,
    /// in lower case: any other word may be written otherwise in stored JSON.
    #[test]
    fn the_own_text_clause_looks_only_for_plain_words() {
        let words = |clause: Option<(String, Vec<Value>)>| clause.map(|(_, words)| words);
        // Each word with what may follow it: a whole word's end, or anything.
        let text = |words: &[(&str, &str)]| -> Vec<Value> {
            words
                .iter()
                .flat_map(|(w, end)| {
                    std::iter::once(Value::Text((*w).to_owned())).chain(
                        WORD_STARTS
                            .iter()
                            .map(move |before| Value::Text(format!("{before}{w}{end}"))),
                    )
                })
                .collect()
        };
        assert_eq!(
            words(own_text_clause(&[], Some("re2"))),
            Some(vec![
                Value::Text("re2".to_owned()),
                Value::Text(r"*[^a-z0-9\]re2*".to_owned()),
                Value::Text(r"*\\re2*".to_owned()),
                Value::Text(r"*\[nrtbf]re2*".to_owned()),
                Value::Text(r"*\u[0-9a-f][0-9a-f][0-9a-f][0-9a-f]re2*".to_owned()),
            ])
        );
        assert_eq!(
            words(own_text_clause(&["n".to_owned()], None)),
            Some(vec![
                Value::Text("n".to_owned()),
                Value::Text(r"*[^a-z0-9\]n[^a-z0-9]*".to_owned()),
                Value::Text(r"*\\n[^a-z0-9]*".to_owned()),
                Value::Text(r"*\[nrtbf]n[^a-z0-9]*".to_owned()),
                Value::Text(r"*\u[0-9a-f][0-9a-f][0-9a-f][0-9a-f]n[^a-z0-9]*".to_owned()),
            ])
        );
        for odd in [
            "a\"b", "a\\b", "a/b", "a b", "a\nb", "a\u{1}b", "é", "a*", "a?", "[a]",
        ] {
            let whole = ["plan".to_owned(), odd.to_owned()];
            assert_eq!(
                words(own_text_clause(&whole, Some("re2"))),
                Some(text(&[("plan", WHOLE_WORD_END), ("re2", BEGINNING_END)])),
                "{odd:?}"
            );
            assert_eq!(
                words(own_text_clause(&[odd.to_owned()], None)),
                None,
                "{odd:?}"
            );
            assert_eq!(words(own_text_clause(&[], Some(odd))), None, "{odd:?}");
        }
        assert_eq!(
            words(own_text_clause(&["Plan".to_owned()], None)),
            Some(text(&[("plan", WHOLE_WORD_END)]))
        );
    }

    /// Whether the own-text clause keeps a row whose stored JSON is `content`.
    fn kept(content: &str, whole: &[&str], prefix: Option<&str>) -> bool {
        let whole: Vec<String> = whole.iter().map(|w| (*w).to_owned()).collect();
        let (clause, words) = own_text_clause(&whole, prefix).expect("a clause");
        let conn = rusqlite::Connection::open_in_memory().expect("db");
        conn.execute("CREATE TABLE nodes (content TEXT)", [])
            .expect("table");
        conn.execute("INSERT INTO nodes (content) VALUES (?)", [content])
            .expect("row");
        conn.query_row(
            &format!("SELECT {clause} FROM nodes n"),
            rusqlite::params_from_iter(words.iter()),
            |row| row.get(0),
        )
        .expect("kept")
    }

    /// A row's stored JSON, as a work entry's is written.
    fn stored(title: Option<&str>, body: &str) -> String {
        match title {
            Some(title) => serde_json::json!({"author": "w", "title": title, "body": body}),
            None => serde_json::json!({"author": "w", "body": body}),
        }
        .to_string()
    }

    /// The clause keeps a row for every way the caller's check can start a
    /// word: the start of a title or a body, and after a space, any ASCII
    /// mark, or a control character, however stored JSON writes it. It drops
    /// a row that holds the word only inside a longer one.
    #[test]
    fn the_own_text_clause_keeps_every_word_start_and_no_word_inside() {
        let mut marks: Vec<String> = (0x20u8..0x7f)
            .filter(|b| !b.is_ascii_alphanumeric())
            .map(|b| char::from(b).to_string())
            .collect();
        assert_eq!(marks.len(), 33, "space and the 32 ASCII marks");
        marks.extend((0u8..0x20).chain([0x7f]).map(|b| char::from(b).to_string()));
        marks.push("\r\n".to_owned());
        let mut missed = Vec::new();
        for (whole, prefix) in [(&["hello"][..], None), (&[][..], Some("he"))] {
            let mut texts = vec![
                stored(Some("hello"), ""),
                stored(Some("Hello there"), "x"),
                stored(None, "hello"),
                stored(Some("x"), "Hello"),
            ];
            for mark in &marks {
                texts.push(stored(None, &format!("x{mark}hello")));
                texts.push(stored(None, &format!("{mark}hello")));
                texts.push(stored(Some(&format!("x{mark}Hello")), ""));
                texts.push(stored(Some(&format!("{mark}hello")), "x"));
            }
            for text in texts {
                if !kept(&text, whole, prefix) {
                    missed.push((whole, prefix, text));
                }
            }
        }
        assert!(missed.is_empty(), "dropped: {missed:?}");
        for text in ["the other", "and that", "nhello", "thello", "x1hello"] {
            assert!(
                !kept(&stored(None, text), &[], Some("he")),
                "{text:?}: he only inside a word"
            );
        }
        assert!(!kept(&stored(Some("that"), "the"), &[], Some("hat")));
        assert!(!kept(&stored(None, "the hatch"), &["hello"], Some("hat")));
        assert!(kept(
            &stored(None, "the hatch, hello"),
            &["hello"],
            Some("hat")
        ));
        // Looser than the check, never stricter: typed `\n` before a word.
        assert!(kept(&stored(None, r"x\nhello"), &[], Some("he")));
        // Text beyond ASCII is always kept.
        assert!(kept(&stored(None, "the élan"), &[], Some("he")));
    }

    /// A word asked whole is kept before every character that can end it in
    /// stored JSON, and after a typed backslash or a quote; and a longer word
    /// that only begins with it is dropped, where a beginning keeps it.
    #[test]
    fn the_own_text_clause_bounds_a_whole_word_at_its_end() {
        let mut ends: Vec<String> = (0x20u8..0x7f)
            .filter(|b| !b.is_ascii_alphanumeric())
            .map(|b| char::from(b).to_string())
            .collect();
        ends.extend((0u8..0x20).chain([0x7f]).map(|b| char::from(b).to_string()));
        ends.push("é".to_owned());
        let mut missed = Vec::new();
        for end in &ends {
            for text in [
                stored(None, &format!("say hello{end}x")),
                stored(None, &format!("hello{end}")),
                stored(Some(&format!("hello{end}x")), ""),
            ] {
                if !kept(&text, &["hello"], None) {
                    missed.push(text);
                }
            }
        }
        for text in [
            stored(None, "hello"),
            stored(Some("hello"), "x"),
            stored(None, r"a\hello"),
            stored(None, r"a\\hello there"),
            stored(None, "say \"hello\""),
            stored(Some("\"hello\""), ""),
        ] {
            if !kept(&text, &["hello"], None) {
                missed.push(text);
            }
        }
        assert!(missed.is_empty(), "dropped: {missed:?}");
        for text in ["helloes", "say hello2", "hellohello"] {
            assert!(
                !kept(&stored(None, text), &["hello"], None),
                "{text:?}: a longer word"
            );
            assert!(kept(&stored(None, text), &[], Some("hello")), "{text:?}");
        }
    }

    /// The letter of a stored escape is no word: a line break, a tab and the
    /// other control characters are written `\n`, `\t`, `\r`, `\b`, `\f` and
    /// `\u00XX`, and a search for that letter asked whole drops the row. The
    /// same letter standing as a word after any of them is kept.
    #[test]
    fn the_own_text_clause_takes_no_escape_letter_for_a_word() {
        let escapes = [
            ("n", "\n"),
            ("t", "\t"),
            ("r", "\r"),
            ("b", "\u{8}"),
            ("f", "\u{c}"),
            ("u", "\u{1f}"),
        ];
        let mut wrong = Vec::new();
        for (letter, control) in escapes {
            for body in [
                control.to_owned(),
                format!("{control}-"),
                format!("{control}{control}"),
                format!("plan{control}"),
                format!("plan{control}\tplan c"),
                format!("plan not far{control}- but {letter}ear"),
            ] {
                if kept(&stored(None, &body), &[letter], None) {
                    wrong.push(("kept", letter, body));
                }
            }
            for (_, before) in escapes {
                for body in [
                    format!("plan{before}{letter}"),
                    format!("plan{before}{letter}-"),
                    format!("plan{before}{letter} more"),
                ] {
                    if !kept(&stored(None, &body), &[letter], None) {
                        wrong.push(("dropped", letter, body));
                    }
                }
            }
            for body in [
                format!("plan \\{letter} typed"),
                format!("plan \\\\{letter}"),
                format!("plan \"{letter}\""),
                letter.to_owned(),
            ] {
                if !kept(&stored(None, &body), &[letter], None) {
                    wrong.push(("dropped", letter, body));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// SQLite's `GLOB` reads a backslash as itself, never as an escape, in the
    /// pattern and in the text: the clause's escape patterns rely on it.
    #[test]
    fn glob_reads_a_backslash_as_itself() {
        let conn = rusqlite::Connection::open_in_memory().expect("db");
        let glob = |text: &str, pattern: &str| -> bool {
            conn.query_row("SELECT ? GLOB ?", [text, pattern], |row| row.get(0))
                .expect("glob")
        };
        assert!(glob(r"a\nb", r"*\[nrtbf]b*"));
        assert!(glob(r"a\u001fb", r"*\u[0-9a-f][0-9a-f][0-9a-f][0-9a-f]b*"));
        assert!(!glob("anb", r"*\[nrtbf]b*"), "the backslash is no escape");
        // Inside a class too: the class ends at its own bracket.
        assert!(!glob(r"a\nb", r"*[^a-z0-9\]nb*"));
        assert!(glob("a nb", r"*[^a-z0-9\]nb*"));
        assert!(glob(r"a\\nb", r"*\\nb*"));
        assert!(!glob(r"a\nb", r"*\\nb*"));
        assert!(
            glob(r"a\xb", r"a\*b"),
            "`*` after a backslash is still a wildcard"
        );
    }

    /// The walk's two statements, planned on both formats: each card seek, the
    /// answer's two and the direct one, searches `edges` by an index and never
    /// scans it, so a hit walked costs its own seeks, not the board's edges;
    /// and the ranking reads no edge at all.
    #[tokio::test]
    async fn each_card_seek_searches_an_edges_index() {
        for format in [BoardFormat::Legacy, BoardFormat::Compact] {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("work.db");
            if format == BoardFormat::Compact {
                hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
            }
            let storage = SqliteStorage::open_local_as(&path, StoreRole::Work)
                .await
                .expect("open");
            storage
                .configure_write_contention(
                    WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"),
                )
                .await
                .expect("contention");
            storage.ensure_schema().await.expect("schema");
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            assert_eq!(storage.board_format(), Some(format));
            let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
            let index = storage.keyword_index().expect("index");
            let whole = ["plan".to_owned()];
            let expr = match_expr(&whole, Some("re"), index).expect("an ask");
            let ask = Ask {
                expr: &expr,
                whole: &whole,
                prefix: Some("re"),
            };
            let at = Snapshot::committed(1).expect("pin");
            let layout = storage.layout();
            let (ranked_sql, ranked_params) = ranked_hits_sql(layout, &scope, &ask, at, 0, index);
            let card_seek = CardSeek::of(layout, &scope, at);
            let (ranked, plan) = storage
                .conn
                .with_read(move |conn| {
                    let planned = |sql: &str, params: &[Value]| {
                        conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                            .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                                row.get::<_, String>(3)
                            })?
                            .collect::<Result<Vec<_>, _>>()
                    };
                    let ranked = planned(&ranked_sql, &ranked_params)?;
                    let seek = planned(&card_seek.sql, &card_seek.params)?;
                    Ok((ranked, seek))
                })
                .await
                .expect("plan");
            eprintln!("ENTRY_HITS_PLAN {format:?} ranked {ranked:?} card seek {plan:?}");
            assert!(
                !ranked.iter().any(|detail| detail.contains("edges")),
                "{format:?}: the ranking reads no edge: {ranked:?}"
            );
            let seeks = plan
                .iter()
                .filter(|detail| detail.starts_with("SEARCH edges USING INDEX"))
                .count();
            assert_eq!(seeks, 3, "{format:?}: three card seeks: {plan:?}");
            // Each seek's check that no later version replaced its row reads
            // `edges` as `succ`, by the same index.
            assert!(
                plan.iter()
                    .filter(|detail| detail.contains("edges"))
                    .all(|detail| detail.starts_with("SEARCH")),
                "{format:?}: {plan:?}"
            );
            // The ranking reads each hit's row once, by its rowid, and the
            // Legacy own-text check reads that same row: no other read of
            // `nodes` there. The card seek reads a walked hit's row again by
            // its row number, which is what keeps a hit never walked cheap.
            assert_eq!(
                ranked
                    .iter()
                    .filter(|detail| detail.contains(" n ") || detail.ends_with(" n"))
                    .collect::<Vec<_>>(),
                ["SEARCH n USING INTEGER PRIMARY KEY (rowid=?)"],
                "{format:?}: {plan:?}"
            );
            let scans = ["SCAN edges", "SCAN succ"];
            assert!(
                !plan
                    .iter()
                    .any(|detail| scans.iter().any(|scan| detail.starts_with(scan))),
                "{format:?}: {plan:?}"
            );
        }
    }
}

//! Turns a downloaded public retrieval set into the harness layout: one corpus file per
//! document, the split's queries as JSONL, TREC qrels, and a declaration template carrying
//! every corpus file's hash. The source bytes are never rewritten beyond the documented
//! title/text join, so a reader can re-derive every file from the recorded source.
//!
//! Two source shapes: BEIR's own layout (`corpus.jsonl`, `queries.jsonl`,
//! `qrels/<split>.tsv`) and pages of the Hugging Face dataset-viewer `/rows` API, which
//! serves parquet-backed sets as JSON.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{BenchError, FileHash, sha256_hex};

/// `(title + " " + text).strip()`, the string MTEB 1.18.0's retrieval evaluator encodes
/// for a corpus row carrying a title column; a published score over the same set
/// embedded this string, so ours must too.
pub fn doc_text(title: &str, text: &str) -> String {
    format!("{title} {text}").trim().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub id: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgment {
    pub qid: String,
    pub doc: String,
    pub grade: i32,
}

/// A source set as read, before any selection.
#[derive(Debug, Default)]
pub struct Source {
    pub corpus: Vec<Doc>,
    pub queries: BTreeMap<String, String>,
    pub qrels: Vec<Judgment>,
}

fn invalid(path: &Path, line: usize, reason: impl Into<String>) -> BenchError {
    BenchError::MalformedSource {
        path: path.to_path_buf(),
        line,
        reason: reason.into(),
    }
}

fn read_text(path: &Path) -> Result<String, BenchError> {
    std::fs::read_to_string(path).map_err(|source| BenchError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[derive(Deserialize)]
struct BeirDoc {
    #[serde(rename = "_id")]
    id: String,
    #[serde(default)]
    title: String,
    text: String,
}

/// Reads BEIR's `corpus.jsonl`, `queries.jsonl` and `qrels/<split>.tsv` under `dir`.
pub fn read_beir(dir: &Path, split: &str) -> Result<Source, BenchError> {
    let mut src = Source::default();
    let corpus = dir.join("corpus.jsonl");
    for (i, line) in read_text(&corpus)?.lines().enumerate() {
        let d: BeirDoc =
            serde_json::from_str(line).map_err(|e| invalid(&corpus, i + 1, e.to_string()))?;
        src.corpus.push(Doc {
            id: d.id,
            title: d.title,
            text: d.text,
        });
    }
    let queries = dir.join("queries.jsonl");
    for (i, line) in read_text(&queries)?.lines().enumerate() {
        let q: BeirDoc =
            serde_json::from_str(line).map_err(|e| invalid(&queries, i + 1, e.to_string()))?;
        if src.queries.insert(q.id.clone(), q.text).is_some() {
            return Err(invalid(
                &queries,
                i + 1,
                format!("duplicate query {:?}", q.id),
            ));
        }
    }
    let qrels = dir.join("qrels").join(format!("{split}.tsv"));
    for (i, line) in read_text(&qrels)?.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [qid, doc, grade] = fields[..] else {
            return Err(invalid(
                &qrels,
                i + 1,
                "expected `query-id<TAB>corpus-id<TAB>score`",
            ));
        };
        if i == 0 && grade == "score" {
            continue;
        }
        let grade = grade
            .parse()
            .map_err(|_| invalid(&qrels, i + 1, "score is not an integer"))?;
        src.qrels.push(Judgment {
            qid: qid.to_string(),
            doc: doc.to_string(),
            grade,
        });
    }
    Ok(src)
}

/// Rows of one config/split read back from dataset-viewer `/rows` pages, in row order.
/// Every page must agree on `num_rows_total`, rows must be contiguous from 0 and cover
/// that total, and no cell may be truncated: a truncated cell would benchmark a document
/// the source never held.
pub fn read_hf_rows(pages: &[PathBuf]) -> Result<Vec<serde_json::Map<String, Value>>, BenchError> {
    let mut rows: BTreeMap<u64, serde_json::Map<String, Value>> = BTreeMap::new();
    let mut total: Option<u64> = None;
    for page in pages {
        let v: Value =
            serde_json::from_str(&read_text(page)?).map_err(|e| invalid(page, 0, e.to_string()))?;
        let t = v["num_rows_total"]
            .as_u64()
            .ok_or_else(|| invalid(page, 0, "no num_rows_total"))?;
        if *total.get_or_insert(t) != t {
            return Err(invalid(page, 0, "num_rows_total differs between pages"));
        }
        let page_rows = v["rows"]
            .as_array()
            .ok_or_else(|| invalid(page, 0, "no rows array"))?;
        for r in page_rows {
            let idx = r["row_idx"]
                .as_u64()
                .ok_or_else(|| invalid(page, 0, "row without row_idx"))?;
            let truncated = r["truncated_cells"].as_array().map_or(0, Vec::len);
            if truncated != 0 {
                return Err(invalid(page, 0, format!("row {idx} has truncated cells")));
            }
            let row = r["row"]
                .as_object()
                .ok_or_else(|| invalid(page, 0, format!("row {idx} is not an object")))?;
            if rows.insert(idx, row.clone()).is_some() {
                return Err(invalid(page, 0, format!("row {idx} appears twice")));
            }
        }
    }
    let total = total.unwrap_or(0);
    let contiguous = rows.keys().copied().eq(0..total);
    if !contiguous {
        let first = pages.first().map_or_else(PathBuf::new, Clone::clone);
        return Err(invalid(
            &first,
            0,
            format!(
                "rows cover {} of {total}, not 0..{total} exactly",
                rows.len()
            ),
        ));
    }
    Ok(rows.into_values().collect())
}

fn field<'a>(
    row: &'a serde_json::Map<String, Value>,
    name: &str,
    at: &Path,
) -> Result<&'a Value, BenchError> {
    row.get(name)
        .ok_or_else(|| invalid(at, 0, format!("row has no {name:?} field")))
}

fn string_field(
    row: &serde_json::Map<String, Value>,
    name: &str,
    at: &Path,
) -> Result<String, BenchError> {
    match field(row, name, at)? {
        Value::String(s) => Ok(s.clone()),
        Value::Null => Ok(String::new()),
        other => Err(invalid(at, 0, format!("{name:?} is not a string: {other}"))),
    }
}

/// Builds a [`Source`] from dataset-viewer pages in the CoIR/MTEB column layout:
/// corpus and queries rows carry `_id`/`title`/`text`, qrels rows
/// `query-id`/`corpus-id`/`score`.
pub fn read_hf_source(
    corpus_pages: &[PathBuf],
    query_pages: &[PathBuf],
    qrels_pages: &[PathBuf],
) -> Result<Source, BenchError> {
    let at = |pages: &[PathBuf]| pages.first().cloned().unwrap_or_default();
    let mut src = Source::default();
    let corpus_at = at(corpus_pages);
    for row in read_hf_rows(corpus_pages)? {
        src.corpus.push(Doc {
            id: string_field(&row, "_id", &corpus_at)?,
            title: string_field(&row, "title", &corpus_at)?,
            text: string_field(&row, "text", &corpus_at)?,
        });
    }
    let query_at = at(query_pages);
    for row in read_hf_rows(query_pages)? {
        let id = string_field(&row, "_id", &query_at)?;
        let text = string_field(&row, "text", &query_at)?;
        if src.queries.insert(id.clone(), text).is_some() {
            return Err(invalid(&query_at, 0, format!("duplicate query {id:?}")));
        }
    }
    let qrels_at = at(qrels_pages);
    for row in read_hf_rows(qrels_pages)? {
        let grade = field(&row, "score", &qrels_at)?
            .as_i64()
            .and_then(|g| i32::try_from(g).ok())
            .ok_or_else(|| invalid(&qrels_at, 0, "score is not an i32"))?;
        src.qrels.push(Judgment {
            qid: string_field(&row, "query-id", &qrels_at)?,
            doc: string_field(&row, "corpus-id", &qrels_at)?,
            grade,
        });
    }
    Ok(src)
}

/// The corpus file name a document id becomes; ids that cannot be one flat, portable,
/// whitespace-free file name are refused rather than rewritten, because a rewritten id
/// no longer matches the published qrels.
pub fn doc_file(id: &str) -> Result<String, BenchError> {
    let ok = !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(format!("{id}.txt"))
    } else {
        Err(BenchError::UnsafeDocId(id.to_string()))
    }
}

/// What [`write_prepared`] produced.
#[derive(Debug)]
pub struct Prepared {
    pub docs: usize,
    pub queries: usize,
    pub judgments: usize,
    pub template: PathBuf,
}

/// Writes the harness layout for the queries `src.qrels` judges into the fresh
/// directory `out`. Every judged query and document must exist in the source.
pub fn write_prepared(src: &Source, name: &str, out: &Path) -> Result<Prepared, BenchError> {
    let mut files = Vec::with_capacity(src.corpus.len());
    let mut folded = HashSet::new();
    let mut ids = BTreeSet::new();
    for d in &src.corpus {
        let file = doc_file(&d.id)?;
        // Case-insensitive filesystems (the macOS default) would merge two ids that
        // differ only by case into one file.
        if !folded.insert(file.to_ascii_lowercase()) {
            return Err(BenchError::DocIdCollision(d.id.clone()));
        }
        ids.insert(d.id.as_str());
        files.push(file);
    }
    let mut judged = BTreeSet::new();
    let mut qrels = String::new();
    for j in &src.qrels {
        if !src.queries.contains_key(&j.qid) {
            return Err(BenchError::SourceUnknownQuery(j.qid.clone()));
        }
        if !ids.contains(j.doc.as_str()) {
            return Err(BenchError::SourceUnknownDoc {
                qid: j.qid.clone(),
                doc: j.doc.clone(),
            });
        }
        if j.qid.chars().any(char::is_whitespace) {
            return Err(BenchError::TrecUnsafeId(j.qid.clone()));
        }
        judged.insert(j.qid.as_str());
        let _ = writeln!(qrels, "{} 0 {} {}", j.qid, doc_file(&j.doc)?, j.grade); // String write
    }
    let mut queries = String::new();
    for qid in &judged {
        let line = json!({ "_id": qid, "text": src.queries[*qid] });
        let _ = writeln!(queries, "{line}"); // String write
    }

    std::fs::create_dir(out).map_err(|source| match source.kind() {
        std::io::ErrorKind::AlreadyExists => BenchError::RunDirExists(out.to_path_buf()),
        _ => BenchError::Write {
            path: out.to_path_buf(),
            source,
        },
    })?;
    let corpus_dir = out.join("corpus");
    write(&corpus_dir, None)?;
    let mut hashes = Vec::with_capacity(files.len());
    for (d, file) in src.corpus.iter().zip(&files) {
        let body = doc_text(&d.title, &d.text);
        write(&corpus_dir.join(file), Some(body.as_bytes()))?;
        hashes.push(FileHash {
            path: file.clone(),
            sha256: sha256_hex(body.as_bytes()),
        });
    }
    write(&out.join("queries.jsonl"), Some(queries.as_bytes()))?;
    write(&out.join("qrels.trec"), Some(qrels.as_bytes()))?;
    let template = json!({
        "name": name,
        "corpus": { "root": "corpus", "files": hashes },
        "queries": "queries.jsonl",
        "qrels": "qrels.trec",
        "retriever": { "kind": "trec-run" },
        "depth": 0,
        "metrics": [],
        "models": [],
    });
    let template_path = out.join("bench.template.json");
    let body = serde_json::to_vec_pretty(&template).expect("plain-data json serializes");
    write(&template_path, Some(&body))?;
    Ok(Prepared {
        docs: files.len(),
        queries: judged.len(),
        judgments: src.qrels.len(),
        template: template_path,
    })
}

fn write(path: &Path, body: Option<&[u8]>) -> Result<(), BenchError> {
    let r = match body {
        None => std::fs::create_dir(path),
        Some(b) => std::fs::write(path, b),
    };
    r.map_err(|source| BenchError::Write {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(dir: &Path, name: &str, total: u64, rows: Value) -> PathBuf {
        let p = dir.join(name);
        let body = json!({ "rows": rows, "num_rows_total": total });
        std::fs::write(&p, body.to_string()).unwrap();
        p
    }

    #[test]
    fn beir_source_prepares_corpus_queries_qrels_and_hashes() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("beir");
        std::fs::create_dir_all(src_dir.join("qrels")).unwrap();
        std::fs::write(
            src_dir.join("corpus.jsonl"),
            "{\"_id\":\"1\",\"title\":\"T\",\"text\":\"body one\"}\n\
             {\"_id\":\"2\",\"title\":\"\",\"text\":\"body two\\n\"}\n",
        )
        .unwrap();
        std::fs::write(
            src_dir.join("queries.jsonl"),
            "{\"_id\":\"q1\",\"text\":\"first\\tquery\\nline\"}\n{\"_id\":\"q2\",\"text\":\"unjudged\"}\n",
        )
        .unwrap();
        std::fs::write(
            src_dir.join("qrels/test.tsv"),
            "query-id\tcorpus-id\tscore\nq1\t2\t1\n",
        )
        .unwrap();
        let src = read_beir(&src_dir, "test").unwrap();
        let out = tmp.path().join("out");
        let p = write_prepared(&src, "t", &out).unwrap();
        assert_eq!((p.docs, p.queries, p.judgments), (2, 1, 1));
        assert_eq!(
            std::fs::read_to_string(out.join("corpus/1.txt")).unwrap(),
            "T body one"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("corpus/2.txt")).unwrap(),
            "body two"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("qrels.trec")).unwrap(),
            "q1 0 2.txt 1\n"
        );
        let q = std::fs::read_to_string(out.join("queries.jsonl")).unwrap();
        let parsed = crate::judgments::parse_queries(Path::new("q.jsonl"), &q).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].text, "first\tquery\nline");
        let t: Value =
            serde_json::from_slice(&std::fs::read(out.join("bench.template.json")).unwrap())
                .unwrap();
        assert_eq!(t["corpus"]["files"][0]["sha256"], sha256_hex(b"T body one"));
    }

    #[test]
    fn hf_rows_refuse_truncation_and_gaps() {
        let tmp = tempfile::tempdir().unwrap();
        let row = |i: u64, cells: Value| json!({"row_idx": i, "row": {"_id": format!("c{i}"), "title": "", "text": "x"}, "truncated_cells": cells});
        let ok = page(
            tmp.path(),
            "a.json",
            2,
            json!([row(0, json!([])), row(1, json!([]))]),
        );
        assert_eq!(read_hf_rows(&[ok]).unwrap().len(), 2);
        let cut = page(tmp.path(), "b.json", 1, json!([row(0, json!(["text"]))]));
        assert!(matches!(
            read_hf_rows(&[cut]),
            Err(BenchError::MalformedSource { .. })
        ));
        let gap = page(
            tmp.path(),
            "c.json",
            3,
            json!([row(0, json!([])), row(2, json!([]))]),
        );
        assert!(matches!(
            read_hf_rows(&[gap]),
            Err(BenchError::MalformedSource { .. })
        ));
    }

    #[test]
    fn unsafe_or_colliding_ids_and_dangling_judgments_are_refused() {
        for bad in ["", "..", "a/b", "a b", "é"] {
            assert!(
                matches!(doc_file(bad), Err(BenchError::UnsafeDocId(_))),
                "{bad:?}"
            );
        }
        let doc = |id: &str| Doc {
            id: id.into(),
            title: String::new(),
            text: "x".into(),
        };
        let tmp = tempfile::tempdir().unwrap();
        let src = Source {
            corpus: vec![doc("A"), doc("a")],
            ..Source::default()
        };
        assert!(matches!(
            write_prepared(&src, "t", &tmp.path().join("o1")),
            Err(BenchError::DocIdCollision(_))
        ));
        let src = Source {
            corpus: vec![doc("a")],
            queries: BTreeMap::from([("q".into(), "t".into())]),
            qrels: vec![Judgment {
                qid: "q".into(),
                doc: "missing".into(),
                grade: 1,
            }],
        };
        assert!(matches!(
            write_prepared(&src, "t", &tmp.path().join("o2")),
            Err(BenchError::SourceUnknownDoc { .. })
        ));
        assert!(
            !tmp.path().join("o2").exists(),
            "a refused prep writes nothing"
        );
    }
}

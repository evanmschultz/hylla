//! On a real folder on disk: what each operation leaves there, read back by a
//! second store opened on the same folder, as a relaunch would.

use std::path::Path;

use serde_json::json;

use super::*;

fn store(dir: &Path) -> Store {
    Store::open(dir, unprotected).expect("open the store")
}

fn record(key: &str, epoch: u64, seq: u64, text: &str) -> Record {
    Record {
        key: key.to_owned(),
        generation: Generation { epoch, seq },
        moved_from: None,
        body: json!({ "text": text, "to": ["ana"], "links": [{ "label": text }] }),
    }
}

#[test]
fn a_written_box_is_there_whole_for_the_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    let first = store(dir.path());
    let epoch = first.load().unwrap().epoch;
    let written = record("comment/c1", epoch, 1, "hello");
    first.write(&written).unwrap();
    drop(first);

    let loaded = store(dir.path()).load().unwrap();
    assert_eq!(loaded.records, vec![written]);
    assert!(loaded.unreadable.is_empty(), "{:?}", loaded.unreadable);
}

#[test]
fn every_load_gives_a_higher_epoch_than_any_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let one = store(dir.path()).load().unwrap().epoch;
    let two = store(dir.path()).load().unwrap().epoch;
    assert!(two > one, "{two} after {one}");

    // A record from a page with a higher epoch than the file says, as after
    // the epoch file was lost, still lifts the next one above it.
    let s = store(dir.path());
    s.write(&record("comment/c1", 40, 1, "x")).unwrap();
    assert_eq!(s.load().unwrap().epoch, 41);
}

#[test]
fn a_late_write_from_a_reloaded_page_never_puts_older_words_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let old_page = s.load().unwrap().epoch;
    let new_page = s.load().unwrap().epoch;
    s.write(&record("comment/c1", new_page, 1, "newer"))
        .unwrap();

    // The old page's write was on its way when the page reloaded; it arrives last.
    let late = s.write(&record("comment/c1", old_page, 9, "older"));
    assert!(matches!(late, Err(WriteError::Stale { .. })), "{late:?}");
    let kept = store(dir.path()).load().unwrap().records;
    assert_eq!(kept[0].body["text"], "newer");
}

#[test]
fn within_one_page_a_lower_seq_is_refused_and_the_same_one_is_taken_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let e = s.load().unwrap().epoch;
    s.write(&record("k", e, 5, "five")).unwrap();
    assert!(matches!(
        s.write(&record("k", e, 4, "four")),
        Err(WriteError::Stale { .. })
    ));
    // A retried write of the very same generation is the same words.
    s.write(&record("k", e, 5, "five")).unwrap();
    s.write(&record("k", e, 6, "six")).unwrap();
    assert_eq!(s.load().unwrap().records[0].body["text"], "six");
}

#[test]
fn a_stale_refusal_names_the_box_by_hash_never_by_its_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    s.write(&record("comment/secret-card", 2, 1, "the words"))
        .unwrap();
    let said = s
        .write(&record("comment/secret-card", 1, 1, "older words"))
        .unwrap_err()
        .to_string();
    assert!(said.contains(&key_hash("comment/secret-card")), "{said}");
    assert!(
        !said.contains("older words") && !said.contains("the words"),
        "{said}"
    );
    assert!(!said.contains("secret-card"), "{said}");
}

#[test]
fn a_send_removes_only_the_words_it_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let e = s.load().unwrap().epoch;
    let sent = Generation { epoch: e, seq: 1 };
    s.write(&record("comment/c1", e, 1, "sent words")).unwrap();
    s.write(&record("comment/c1", e, 2, "typed since")).unwrap();
    drop(s);

    // The send's cleanup lands after a relaunch, from the generation it sent.
    let again = store(dir.path());
    assert_eq!(
        again.delete_if("comment/c1", sent).unwrap(),
        Deleted::Newer(Generation { epoch: e, seq: 2 })
    );
    assert_eq!(again.load().unwrap().records[0].body["text"], "typed since");

    assert_eq!(
        again
            .delete_if("comment/c1", Generation { epoch: e, seq: 2 })
            .unwrap(),
        Deleted::Removed
    );
    assert!(store(dir.path()).load().unwrap().records.is_empty());
    assert_eq!(
        again.delete_if("comment/c1", sent).unwrap(),
        Deleted::Absent
    );
}

#[test]
fn keys_that_differ_only_in_case_or_try_to_leave_the_folder_stay_apart_and_inside() {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("drafts");
    let s = store(&inside);
    let keys = [
        "comment/Abc",
        "comment/abc",
        "../escape",
        "/etc/passwd",
        "nul\0key",
        "",
    ];
    for (i, key) in keys.iter().enumerate() {
        s.write(&record(key, 1, 1, &format!("words {i}"))).unwrap();
    }
    let loaded = store(&inside).load().unwrap();
    assert_eq!(loaded.records.len(), keys.len());
    for (i, key) in keys.iter().enumerate() {
        let r = loaded.records.iter().find(|r| r.key == *key).unwrap();
        assert_eq!(r.body["text"], format!("words {i}"));
    }
    // Nothing was written beside the folder.
    let beside: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(beside, vec![std::ffi::OsString::from("drafts")]);
}

#[test]
fn one_bad_record_is_listed_and_the_rest_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    s.write(&record("comment/good", 1, 1, "kept")).unwrap();
    let bad_name = format!("{}.json", key_hash("comment/bad"));
    std::fs::write(dir.path().join(&bad_name), b"{ half a rec").unwrap();
    let other_format = format!("{}.json", key_hash("comment/new"));
    std::fs::write(
        dir.path().join(&other_format),
        br#"{"format":2,"key":"comment/new"}"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("stray.txt"), b"?").unwrap();

    let loaded = store(dir.path()).load().unwrap();
    assert_eq!(loaded.records.len(), 1);
    assert_eq!(loaded.records[0].key, "comment/good");
    let files: Vec<_> = loaded.unreadable.iter().map(|u| u.file.as_str()).collect();
    let mut want = vec![bad_name.as_str(), other_format.as_str(), "stray.txt"];
    want.sort_unstable();
    assert_eq!(files, want);
    let newer = loaded
        .unreadable
        .iter()
        .find(|u| u.file == other_format)
        .unwrap();
    assert_eq!(newer.key.as_deref(), Some("comment/new"));
    assert!(newer.why.contains("format"), "{}", newer.why);
    // Each is left on disk: its words may be in it.
    assert!(dir.path().join(&bad_name).exists());
}

#[test]
fn a_record_under_another_boxs_name_is_refused_not_read_as_that_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    s.write(&record("comment/a", 1, 1, "a's words")).unwrap();
    let a = dir.path().join(format!("{}.json", key_hash("comment/a")));
    let b = dir.path().join(format!("{}.json", key_hash("comment/b")));
    std::fs::rename(&a, &b).unwrap();
    let loaded = store(dir.path()).load().unwrap();
    assert!(loaded.records.is_empty());
    assert!(loaded.unreadable[0].why.contains("does not match"));
}

#[test]
fn a_record_that_cannot_be_read_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{}.json", key_hash("comment/c1")));
    std::fs::write(&path, b"damaged but maybe words").unwrap();
    let s = store(dir.path());
    let refused = s.write(&record("comment/c1", 9, 1, "new"));
    assert!(
        matches!(refused, Err(WriteError::Unreadable { .. })),
        "{refused:?}"
    );
    assert!(matches!(
        s.delete_if("comment/c1", Generation { epoch: 9, seq: 1 }),
        Err(WriteError::Unreadable { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"damaged but maybe words");
}

#[test]
fn an_unfinished_write_is_cleared_and_the_record_before_it_stands() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    s.write(&record("comment/c1", 1, 1, "before")).unwrap();
    let name = format!("{}.json.tmp", key_hash("comment/c1"));
    std::fs::write(dir.path().join(&name), b"{\"format\":1,\"key\":\"comm").unwrap();
    let loaded = store(dir.path()).load().unwrap();
    assert_eq!(loaded.records[0].body["text"], "before");
    assert!(loaded.unreadable.is_empty());
    assert!(!dir.path().join(&name).exists());
}

#[test]
fn the_protect_step_runs_on_every_new_file_before_any_words() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEEN_EMPTY: AtomicUsize = AtomicUsize::new(0);
    fn check(path: &Path) -> io::Result<()> {
        assert_eq!(std::fs::metadata(path)?.len(), 0, "words before protection");
        SEEN_EMPTY.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn refuse(_: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "no class"))
    }

    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), check).unwrap();
    s.load().unwrap(); // the epoch file
    s.write(&record("k", 1, 1, "w")).unwrap();
    assert_eq!(SEEN_EMPTY.load(Ordering::SeqCst), 2);

    let other = tempfile::tempdir().unwrap();
    let s = Store::open(other.path(), refuse).unwrap();
    let e = s.write(&record("k", 1, 1, "w")).unwrap_err().to_string();
    assert!(e.contains("protect"), "{e}");
    // A file that could not be protected holds no words, and is no record.
    let loaded = Store::open(other.path(), unprotected)
        .unwrap()
        .load()
        .unwrap();
    assert!(loaded.records.is_empty() && loaded.unreadable.is_empty());
}

#[test]
fn moved_from_is_kept_with_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let mut r = record("comment/c1", 1, 1, "moved");
    r.moved_from = Some("abc123".to_owned());
    s.write(&r).unwrap();
    assert_eq!(store(dir.path()).load().unwrap().records, vec![r]);
}

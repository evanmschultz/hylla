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

/// Every file under `dir`, at any depth, whose raw bytes hold `words`.
fn files_holding(dir: &Path, words: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_dir() {
            found.extend(files_holding(&path, words));
        } else if kind.is_file()
            && std::fs::read(&path)
                .unwrap()
                .windows(words.len())
                .any(|w| w == words.as_bytes())
        {
            found.push(path);
        }
    }
    found
}

fn record_file(dir: &Path, key: &str) -> std::path::PathBuf {
    dir.join(format!("{}.json", key_hash(key)))
}

#[test]
fn a_purge_leaves_no_byte_of_an_unreadable_record_or_an_unfinished_write() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    s.write(&record("comment/good", 1, 1, "readable words"))
        .unwrap();
    std::fs::write(
        record_file(dir.path(), "comment/torn"),
        b"{\"format\":1,\"key\":\"comment/torn\",\"body\":{\"text\":\"typed and lo",
    )
    .unwrap();
    std::fs::write(
        record_file(dir.path(), "comment/next"),
        br#"{"format":2,"key":"comment/next","body":{"text":"typed and lost too"}}"#,
    )
    .unwrap();
    let mut temp = record_file(dir.path(), "comment/good").into_os_string();
    temp.push(".tmp");
    std::fs::write(&temp, b"{\"format\":1,\"body\":{\"text\":\"typed and lo").unwrap();
    assert_eq!(files_holding(dir.path(), "typed and lo").len(), 3);

    let purged = s.remove_unreadable().unwrap();
    assert_eq!(purged.removed, 3, "{purged:?}");
    assert!(purged.left.is_empty(), "{:?}", purged.left);
    assert!(
        files_holding(dir.path(), "typed and lo").is_empty(),
        "unsent words are still on disk"
    );
    let loaded = store(dir.path()).load().unwrap();
    assert_eq!(
        loaded.records,
        vec![record("comment/good", 1, 1, "readable words")]
    );
    assert!(loaded.unreadable.is_empty(), "{:?}", loaded.unreadable);
}

#[test]
fn a_purge_never_touches_a_readable_record() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let e = s.load().unwrap().epoch;
    let kept = [
        record("comment/a", e, 1, "a"),
        record("comment/b", e, 4, "b"),
    ];
    for r in &kept {
        s.write(r).unwrap();
    }
    let before = std::fs::read(record_file(dir.path(), "comment/a")).unwrap();

    let purged = s.remove_unreadable().unwrap();
    assert_eq!(
        purged,
        Purged {
            removed: 0,
            left: Vec::new()
        }
    );
    assert_eq!(store(dir.path()).load().unwrap().records, kept.to_vec());
    assert_eq!(
        std::fs::read(record_file(dir.path(), "comment/a")).unwrap(),
        before
    );
}

/// A record whose bytes cannot be read at all, as a locked phone's protected
/// file cannot, is left and named: nothing says it is damaged. The store's own
/// half-written counter is neither removed nor reported as words left.
#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_opened_is_left_and_named_and_the_counter_is_no_finding() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let e = s.load().unwrap().epoch;
    s.write(&record("comment/locked", e, 1, "kept words"))
        .unwrap();
    let path = record_file(dir.path(), "comment/locked");
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let counter = dir.path().join(format!("{EPOCH_FILE}{TEMP_SUFFIX}"));
    std::fs::write(&counter, b"7").unwrap();

    let purged = s.remove_unreadable().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    assert_eq!(purged.removed, 0);
    assert_eq!(purged.left.len(), 1, "{:?}", purged.left);
    assert_eq!(purged.left[0].file, name);
    assert!(
        purged.left[0].why.starts_with("read: "),
        "{}",
        purged.left[0].why
    );
    assert!(counter.exists(), "the counter's half write is not removed");
    assert_eq!(
        store(dir.path()).load().unwrap().records,
        vec![record("comment/locked", e, 1, "kept words")],
        "the record is whole once it can be read again"
    );
}

#[test]
fn a_record_that_became_readable_since_the_load_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = record_file(dir.path(), "comment/c1");
    std::fs::write(&path, b"{ half a rec").unwrap();
    let s = store(dir.path());
    let loaded = s.load().unwrap();
    assert_eq!(loaded.unreadable.len(), 1);

    // Mended on disk after the page was told it could not be read.
    let mended = record("comment/c1", 3, 1, "mended words");
    let bytes = serde_json::to_vec(&OnDisk {
        format: FORMAT,
        record: mended.clone(),
    })
    .unwrap();
    std::fs::write(&path, bytes).unwrap();

    let purged = s.remove_unreadable().unwrap();
    assert_eq!(purged.removed, 0, "{purged:?}");
    assert_eq!(store(dir.path()).load().unwrap().records, vec![mended]);
}

#[test]
fn a_purge_removes_only_files_named_as_this_stores_records_and_nothing_outside() {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("drafts");
    let s = store(&inside);
    let outside = dir.path().join(format!("{}.json", key_hash("comment/out")));
    std::fs::write(&outside, b"outside words").unwrap();

    std::fs::write(inside.join("stray.txt"), b"stray words").unwrap();
    std::fs::write(inside.join("not-a-hash.json"), b"short-name words").unwrap();
    let upper = format!("{}.json", key_hash("comment/up").to_uppercase());
    std::fs::write(inside.join(&upper), b"upper-case words").unwrap();
    let folder = record_file(&inside, "comment/folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("inner.json"), b"folder words").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, record_file(&inside, "comment/link")).unwrap();

    let purged = s.remove_unreadable().unwrap();
    assert_eq!(purged.removed, 0, "{purged:?}");
    let mut want = vec![
        "not-a-hash.json".to_owned(),
        "stray.txt".to_owned(),
        upper,
        format!("{}.json", key_hash("comment/folder")),
    ];
    if cfg!(unix) {
        want.push(format!("{}.json", key_hash("comment/link")));
    }
    want.sort_unstable();
    let left: Vec<_> = purged.left.iter().map(|u| u.file.clone()).collect();
    assert_eq!(left, want);
    for words in [
        "stray words",
        "short-name words",
        "upper-case words",
        "folder words",
    ] {
        assert_eq!(
            files_holding(&inside, words).len(),
            1,
            "{words} was removed"
        );
    }
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside words");
}

#[test]
fn a_second_purge_finds_nothing_more_to_remove() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(record_file(dir.path(), "comment/c1"), b"damaged words").unwrap();
    let s = store(dir.path());
    assert_eq!(s.remove_unreadable().unwrap().removed, 1);
    assert_eq!(
        s.remove_unreadable().unwrap(),
        Purged {
            removed: 0,
            left: Vec::new()
        }
    );
    assert!(s.load().unwrap().unreadable.is_empty());
}

mod real_program {
    use super::{WriteAnswer, answer_write, record, store};

    /// A write's temp file holds words not yet answered, and the purge removes
    /// every temp file it finds. The two take the same lock, so a purge only ever
    /// sees a temp file no write still owns. Without it, a purge beside a write
    /// takes the write's file before its rename: the write fails and its words are
    /// lost.
    #[test]
    fn a_purge_beside_a_write_never_takes_the_writes_own_file() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        const KEYS: usize = 4;
        const SEQS: u64 = 10;

        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let e = s.load().unwrap().epoch;
        let done = AtomicBool::new(false);

        let (wrong_writes, wrong_purges, purges) = std::thread::scope(|scope| {
            let purger = scope.spawn(|| {
                let mut wrong = Vec::new();
                let mut purges = 0_usize;
                while !done.load(Ordering::SeqCst) {
                    match s.remove_unreadable() {
                        Ok(p) if p.removed == 0 && p.left.is_empty() => {}
                        other => wrong.push(format!("{other:?}")),
                    }
                    purges += 1;
                    std::thread::sleep(Duration::from_micros(200));
                }
                (wrong, purges)
            });
            let mut wrong = Vec::new();
            for seq in 1..=SEQS {
                for k in 0..KEYS {
                    let r = record(&format!("comment/c{k}"), e, seq, &format!("{k} {seq}"));
                    match answer_write(&s, &r) {
                        Ok(WriteAnswer::Written) => {}
                        other => wrong.push(format!("comment/c{k} seq {seq}: {other:?}")),
                    }
                }
            }
            done.store(true, Ordering::SeqCst);
            let (wrong_purges, purges) = purger.join().unwrap();
            (wrong, wrong_purges, purges)
        });

        assert!(purges > 0, "no purge ran beside the writes");
        assert!(wrong_writes.is_empty(), "writes failed: {wrong_writes:?}");
        assert!(
            wrong_purges.is_empty(),
            "a purge removed or left a file: {wrong_purges:?}"
        );
        let loaded = store(dir.path()).load().unwrap();
        let want: Vec<_> = (0..KEYS)
            .map(|k| record(&format!("comment/c{k}"), e, SEQS, &format!("{k} {SEQS}")))
            .collect();
        assert_eq!(loaded.records, want);
        assert!(loaded.unreadable.is_empty(), "{:?}", loaded.unreadable);
    }
}

/// The purge's answer as the page reads it: the file holds it under one name,
/// so the page's test reads it as one value.
#[derive(Serialize)]
struct PurgeVectors<'a> {
    purged: &'a Purged,
}

/// The purge's answer, made by the real store, is held in
/// `app/src/lib/recovery-purge-vectors.json`, and the page's test reads its
/// `Purged` type (`app/src/lib/deviceDrafts.ts`) from that file, so the two
/// sides cannot drift. Each case left has a fixed `why`, with no error text
/// from the operating system and no folder path, and `file` is a name in the
/// folder, so the bytes are the same on every machine. A drift fails here
/// with the answer the store gives now; `HYLLA_RECOVERY_PURGE_BLESS=1`
/// rewrites the file once the page's side has been brought to it.
#[test]
fn the_pages_purged_type_is_held_to_the_stores_answer() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let e = s.load().unwrap().epoch;
    let good = record("comment/good", e, 1, "readable words");
    s.write(&good).unwrap();
    let torn = record_file(dir.path(), "comment/torn");
    std::fs::write(
        &torn,
        b"{\"format\":1,\"key\":\"comment/torn\",\"body\":{\"text\":\"typed and lo",
    )
    .unwrap();
    std::fs::write(dir.path().join("stray.txt"), b"stray words").unwrap();
    std::fs::create_dir(record_file(dir.path(), "comment/folder")).unwrap();

    let purged = s.remove_unreadable().unwrap();
    assert!(!torn.exists(), "the torn record is still on disk");
    assert_eq!(store(dir.path()).load().unwrap().records, vec![good]);

    let now = format!(
        "{}\n",
        serde_json::to_string_pretty(&PurgeVectors { purged: &purged }).expect("vectors print")
    );
    let vectors =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src/lib/recovery-purge-vectors.json");
    let shown = vectors.display();
    if std::env::var_os("HYLLA_RECOVERY_PURGE_BLESS").is_some() {
        std::fs::write(&vectors, &now).expect("write vectors");
        return;
    }
    let held = std::fs::read_to_string(&vectors)
        .unwrap_or_else(|err| panic!("{shown}: {err} (write with HYLLA_RECOVERY_PURGE_BLESS=1)"));
    assert_eq!(
        held, now,
        "the store's purge answer drifted from {shown}: bring the app's `Purged` type \
         (`app/src/lib/deviceDrafts.ts`) to the new answer, then rewrite the file with \
         HYLLA_RECOVERY_PURGE_BLESS=1"
    );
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

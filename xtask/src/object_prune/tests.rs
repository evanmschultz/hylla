use super::*;
use std::fs::FileTimes;

const HOUR: Duration = Duration::from_secs(3600);
const A: &str = "0123456789abcdef";
const B: &str = "fedcba9876543210";

/// Writes `len` bytes at `path`, read and written `age` before `now`.
fn file(path: &Path, len: usize, now: SystemTime, age: Duration) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![0u8; len]).unwrap();
    let t = now - age;
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_times(FileTimes::new().set_accessed(t).set_modified(t))
        .unwrap();
}

/// One unit of crate `foo` with `hash` in all three folders, every file `age` old.
fn unit(profile: &Path, hash: &str, now: SystemTime, age: Duration) {
    file(
        &profile.join(format!(".fingerprint/foo-{hash}/lib-foo")),
        10,
        now,
        age,
    );
    file(
        &profile.join(format!("build/foo-{hash}/out/gen.rs")),
        20,
        now,
        age,
    );
    file(
        &profile.join(format!("deps/libfoo-{hash}.rlib")),
        300,
        now,
        age,
    );
    file(&profile.join(format!("deps/foo-{hash}.d")), 5, now, age);
    let o = format!("deps/foo-{hash}.foo.abc123-cgu.0.rcgu.o");
    file(&profile.join(o), 7, now, age);
}

#[test]
fn unit_hashes_are_read_from_cargo_names() {
    assert_eq!(
        unit_of(&format!("libfoo_bar-{A}.rlib")),
        Some(("libfoo_bar", A))
    );
    assert_eq!(unit_of(&format!("foo-bar-{A}")), Some(("foo-bar", A)));
    assert_eq!(
        unit_of(&format!("cli-{A}.1hn8as4k.11ajr6d.rcgu.o")),
        Some(("cli", A))
    );
    assert_eq!(unit_of(&format!("foo-{A}.dSYM")), Some(("foo", A)));
    for none in [
        "hylla-build",
        "foo-0123456789ABCDEF",
        "foo-0123456789abcde",
        "foo-0123456789abcdef0",
        "-0123456789abcdef",
        "foo.d",
    ] {
        assert_eq!(unit_of(none), None, "{none}");
    }
}

#[test]
fn an_old_unit_goes_and_a_new_unit_of_the_same_crate_stays() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), A, now, 30 * HOUR);
    unit(t.path(), B, now, HOUR);
    let p = plan(t.path(), 24 * HOUR, now);
    assert_eq!(p.units.len(), 2);
    assert!(p.errors.is_empty() && p.skipped.is_empty(), "{p:?}");
    let stale: Vec<&str> = p.stale().map(|u| u.hash.as_str()).collect();
    assert_eq!(stale, [A]);
    assert_eq!(p.stale().next().unwrap().bytes, 342);
    let done = delete(&p);
    assert_eq!((done.removed, done.bytes), (1, 342));
    assert!(done.errors.is_empty() && done.failed.is_empty(), "{done:?}");
    for folder in FOLDERS {
        let names: Vec<String> = fs::read_dir(t.path().join(folder))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| n.contains(B)), "{folder}: {names:?}");
        assert!(!names.is_empty(), "{folder}");
    }
    assert_eq!(
        prune_lines(&done)[0],
        "object files: removed 1 units, 0.0 GiB"
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_build_directory_protects_the_entire_legacy_unit() {
    use std::os::unix::fs::PermissionsExt as _;
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    for hash in [A, B] {
        unit(t.path(), hash, now, 48 * HOUR);
    }
    let build = t.path().join(format!("build/foo-{A}"));
    let original = fs::metadata(&build).unwrap().permissions();
    fs::set_permissions(&build, fs::Permissions::from_mode(0o000)).unwrap();
    let p = plan(t.path(), 24 * HOUR, now);
    fs::set_permissions(&build, original).unwrap();
    assert!(
        p.errors.iter().any(|e| e.contains(build.to_str().unwrap())),
        "{p:?}"
    );
    let done = delete(&p);
    assert_eq!(done.removed, 1, "{p:?}");
    assert!(build.join("out/gen.rs").is_file());
    assert!(
        t.path()
            .join(format!(".fingerprint/foo-{A}/lib-foo"))
            .is_file()
    );
    assert!(t.path().join(format!("deps/libfoo-{A}.rlib")).is_file());
    assert!(!t.path().join(format!("deps/libfoo-{B}.rlib")).exists());
}

#[test]
fn a_vanished_nested_unit_is_reported_without_losing_the_rest_of_the_plan() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let lost = t.path().join("build/foo").join(A);
    fs::create_dir_all(lost.join("fingerprint")).unwrap();
    fs::create_dir_all(lost.join("out")).unwrap();
    file(
        &t.path().join(format!("deps/libbar-{B}.rlib")),
        10,
        now,
        HOUR,
    );
    let calls = std::cell::Cell::new(0);
    let p = plan_with_fingerprint_reads(t.path(), 24 * HOUR, now, true, || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            fs::remove_dir_all(&lost)?;
        }
        Ok(())
    })
    .unwrap();
    assert!(
        p.errors.iter().any(|e| e.contains(lost.to_str().unwrap())),
        "{p:?}"
    );
    assert!(p.units.iter().any(|unit| unit.hash == B));
}

#[test]
fn deleting_the_last_nested_unit_removes_only_an_empty_package_directory() {
    for keep_sibling in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let package = t.path().join("build/example");
        let child = package.join(A);
        for leaf in ["fingerprint/lib-example.json", "out/libexample.rlib"] {
            file(&child.join(leaf), 4, now, 48 * HOUR);
        }
        let sibling = package.join("keep");
        if keep_sibling {
            fs::write(&sibling, b"unknown").unwrap();
        }
        let removed = delete(&plan(t.path(), 24 * HOUR, now));
        assert_eq!(removed.removed, 1, "{removed:?}");
        assert!(removed.errors.is_empty(), "{removed:?}");
        assert!(!child.exists());
        if keep_sibling {
            assert_eq!(fs::read(sibling).unwrap(), b"unknown");
        } else {
            assert!(!package.exists(), "empty package left behind");
            assert!(
                plan(t.path(), 24 * HOUR, now)
                    .unrecognized_output_warning()
                    .is_none()
            );
        }
    }
}

#[test]
fn a_recent_script_run_keeps_its_nested_outputs_but_not_an_old_sibling() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let pkg = t.path().join("build/foo");
    for hash in [A, B] {
        let dir = pkg.join(hash);
        file(
            &dir.join("fingerprint/run-build-script-build.json"),
            2,
            now,
            48 * HOUR,
        );
        file(&dir.join("out/generated.rs"), 8, now, 48 * HOUR);
        let age = if hash == A { HOUR } else { 48 * HOUR };
        file(&dir.join("run/output"), 3, now, age);
    }
    let done = delete(&plan(t.path(), 24 * HOUR, now));
    assert_eq!((done.removed, done.bytes), (1, 13));
    assert!(pkg.join(A).join("out/generated.rs").is_file());
    assert!(!pkg.join(B).exists());
}

#[test]
fn mixed_layout_prunes_the_old_child_not_its_package() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), "0000000000000001", now, HOUR);
    let pkg = t.path().join("build/foo-0000000000000002");
    for (hash, age) in [(A, 48 * HOUR), (B, HOUR)] {
        file(
            &pkg.join(hash).join("fingerprint/lib-foo.json"),
            2,
            now,
            age,
        );
        file(&pkg.join(hash).join("out/libfoo.rlib"), 8, now, age);
    }
    let unknown = pkg.join("unrecognized/keep");
    file(&unknown, 3, now, 48 * HOUR);
    let p = plan(t.path(), 24 * HOUR, now);
    let done = delete(&p);
    assert_eq!(done.removed, 1, "{p:?}");
    assert!(!pkg.join(A).exists());
    assert!(pkg.join(B).join("out/libfoo.rlib").is_file());
    assert!(unknown.is_file());
    assert!(t.path().join("deps/libfoo-0000000000000001.rlib").is_file());
    assert_eq!(p.no_hash, 1);
}

#[test]
fn scoped_age_ignores_only_reads_of_the_nested_fingerprint() {
    let now = SystemTime::now();
    for (recent_leaf, write, scoped_stale) in [
        ("fingerprint/lib-example", false, true),
        ("out/example", false, false),
        ("fingerprint/lib-example", true, false),
    ] {
        let t = tempfile::tempdir().unwrap();
        let unit = t.path().join("build/example").join(A);
        for leaf in ["fingerprint/lib-example", "out/example"] {
            file(&unit.join(leaf), 8, now, 48 * HOUR);
        }
        let times = if write {
            FileTimes::new().set_modified(now)
        } else {
            FileTimes::new().set_accessed(now)
        };
        fs::File::options()
            .write(true)
            .open(unit.join(recent_leaf))
            .unwrap()
            .set_times(times)
            .unwrap();
        let scoped =
            plan_with_fingerprint_reads(t.path(), 24 * HOUR, now, false, || Ok(())).unwrap();
        assert_eq!(
            scoped.stale().count(),
            usize::from(scoped_stale),
            "{recent_leaf}, write={write}"
        );
        assert_eq!(plan(t.path(), 24 * HOUR, now).stale().count(), 0);
    }
}

#[test]
fn dry_trim_keeps_old_built_output_stale_for_prune() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), A, now, 100 * HOUR);
    let dir = t.path().join(format!(".fingerprint/foo-{A}"));
    for (name, text) in [("lib-foo.json", r#"{"deps":[]}"#), ("lib-foo", A)] {
        let path = dir.join(name);
        fs::write(&path, text).unwrap();
        let old = now - 100 * HOUR;
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(FileTimes::new().set_accessed(old).set_modified(old))
            .unwrap();
    }
    let stale = || report(&plan(t.path(), 24 * HOUR, SystemTime::now())).stale_groups;
    assert_eq!(stale(), 1);
    let times = || {
        ["lib-foo.json", "lib-foo"].map(|name| {
            let m = fs::metadata(dir.join(name)).unwrap();
            (m.accessed().unwrap(), m.modified().unwrap())
        })
    };
    let before = times();
    let _trim = crate::build_trim::plan_output(t.path(), 3, None);
    assert_eq!(times(), before, "trim changed fingerprint file times");
    assert_eq!(stale(), 1, "a dry trim is not use of the built output");
    assert!(t.path().join(format!("deps/libfoo-{A}.rlib")).exists());
}

#[test]
fn standalone_prune_keeps_a_recently_read_fingerprint() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), A, now, 100 * HOUR);
    let record = t.path().join(format!(".fingerprint/foo-{A}/lib-foo"));
    fs::File::open(record)
        .unwrap()
        .set_times(FileTimes::new().set_accessed(now - HOUR))
        .unwrap();
    let p = plan(t.path(), 24 * HOUR, now);
    assert_eq!(p.stale().count(), 0);
    assert_eq!(delete(&p), Pruned::default());
    assert!(t.path().join(format!("deps/libfoo-{A}.rlib")).exists());
}

#[test]
fn a_unit_with_a_recently_read_library_is_kept() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), A, now, 100 * HOUR);
    let library = t.path().join(format!("deps/libfoo-{A}.rlib"));
    let old = now - 100 * HOUR;
    let f = fs::File::options().write(true).open(&library).unwrap();
    let read = FileTimes::new().set_accessed(now - HOUR).set_modified(old);
    f.set_times(read).unwrap();
    let p = plan(t.path(), 24 * HOUR, now);
    assert_eq!(p.stale().count(), 0);
    assert_eq!(delete(&p), Pruned::default());
    assert!(t.path().join(format!("deps/libfoo-{A}.rlib")).exists());
}

#[test]
fn only_unrecognized_nested_output_warns_beside_recognized_units() {
    for unknown_nested in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let nested = t.path().join("build/example").join(A);
        file(&nested.join("out/artifact"), 8, now, HOUR);
        if unknown_nested {
            unit(t.path(), B, now, HOUR);
        } else {
            file(&nested.join("fingerprint/lib-example.json"), 8, now, HOUR);
            fs::create_dir_all(t.path().join("deps/rmetaXXXXXX")).unwrap();
        }
        let report = lines(&plan(t.path(), 24 * HOUR, now), 24);
        let warnings: Vec<_> = report
            .iter()
            .filter(|line| line.starts_with("warning:"))
            .collect();
        if unknown_nested {
            assert!(
                warnings.iter().any(|line| line.contains("nested")),
                "{report:?}"
            );
        } else {
            assert!(warnings.is_empty(), "{report:?}");
        }
    }
}

#[test]
fn entries_with_no_hash_are_counted_and_kept() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let old = 100 * HOUR;
    let warning = "warning: build output present but no units recognized; unknown entries kept";
    let warns = |p: &Plan| lines(p, 1).iter().any(|line| line == warning);
    assert!(!warns(&plan(t.path(), HOUR, now)));
    file(&t.path().join("deps/hylla-build"), 50, now, old);
    file(&t.path().join(".fingerprint/stray/x"), 50, now, old);
    file(&t.path().join("build/plain.txt"), 50, now, old);
    let p = plan(t.path(), HOUR, now);
    assert_eq!((p.units.len(), p.no_hash), (0, 3));
    delete(&p);
    assert!(t.path().join("deps/hylla-build").exists());
    assert!(t.path().join(".fingerprint/stray/x").exists());
    assert!(t.path().join("build/plain.txt").exists());
    let l = lines(&p, 1);
    assert!(l.contains(&"object files: kept 3 entries with no unit hash".to_owned()));
    assert!(warns(&p), "{l:?}");
    unit(t.path(), A, now, old);
    assert!(!warns(&plan(t.path(), HOUR, now)));
}

#[cfg(unix)]
#[test]
fn symlinks_are_skipped_never_followed_or_removed_through() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let old = 100 * HOUR;
    file(&outside.path().join("precious.bin"), 5000, now, old);
    unit(t.path(), A, now, old);
    let link = t.path().join(format!("deps/libbar-{B}.rlib"));
    std::os::unix::fs::symlink(outside.path().join("precious.bin"), &link).unwrap();
    let inner = t.path().join(format!("build/foo-{A}/out/link"));
    std::os::unix::fs::symlink(outside.path(), &inner).unwrap();
    let p = plan(t.path(), HOUR, now);
    assert!(
        p.skipped.contains(&link) && p.skipped.contains(&inner),
        "{p:?}"
    );
    assert_eq!(p.units.len(), 1);
    assert_eq!(p.units[0].bytes, 342, "a symlink was counted");
    assert_eq!(delete(&p).removed, 1);
    assert!(fs::symlink_metadata(&link).is_ok());
    assert!(outside.path().join("precious.bin").exists());
    let warn = format!("warning: object files: skipped symlink {}", link.display());
    assert!(lines(&p, 1).contains(&warn));
}

#[cfg(unix)]
#[test]
fn a_symlinked_folder_is_skipped() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(outside.path(), A, now, 100 * HOUR);
    std::os::unix::fs::symlink(outside.path().join("deps"), t.path().join("deps")).unwrap();
    let p = plan(t.path(), HOUR, now);
    assert_eq!(p.skipped, [t.path().join("deps")]);
    assert!(p.units.is_empty());
}

#[test]
fn the_report_sizes_the_12_24_and_48_hour_limits() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let hashes = ["1000000000000000", "2000000000000000", "3000000000000000"];
    let ages = [6, 18, 36];
    let sizes = [1, 10, 100];
    for ((h, age), len) in hashes.iter().zip(ages).zip(sizes) {
        let path = t.path().join(format!("deps/libc{len}-{h}.rlib"));
        file(&path, len, now, age * HOUR);
    }
    file(
        &t.path().join("deps/libbig-4000000000000000.rlib"),
        1000,
        now,
        72 * HOUR,
    );
    let p = plan(t.path(), 24 * HOUR, now);
    let r = report(&p);
    assert_eq!(r.sizing, [(12, 1110), (24, 1100), (48, 1000)]);
    assert_eq!((r.groups, r.stale_groups), (4, 2));
    assert_eq!((r.bytes_total, r.bytes_stale), (1111, 1100));
    let largest: Vec<&str> = r.largest.iter().map(|l| l.0.as_str()).collect();
    assert_eq!(largest, ["libbig", "libc100"]);
    let l = lines(&p, 24);
    assert_eq!(l[0], "object files: 4 units, 2 unused for over 24 hours");
    let sizing = "object files: stale at 12 hours 0.0 GiB, 24 hours 0.0 GiB, 48 hours 0.0 GiB";
    assert_eq!(l[2], sizing);
}

/// A plan, the dry run's whole work, removes nothing.
#[test]
fn a_plan_removes_nothing_and_lists_the_fingerprint_first_then_build_then_deps() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    unit(t.path(), A, now, 100 * HOUR);
    let p = plan(t.path(), HOUR, now);
    let folders: Vec<&str> = p.units[0]
        .entries
        .iter()
        .map(|e| e.parent().unwrap().file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(folders, [".fingerprint", "build", "deps", "deps", "deps"]);
    assert_eq!(p.units[0].name, "foo");
    assert_eq!(p.stale().count(), 1);
    for e in &p.units[0].entries {
        assert!(e.exists(), "{}", e.display());
    }
}

#[test]
fn a_missing_folder_is_noted_and_the_rest_is_planned() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    file(
        &t.path().join(format!("deps/libfoo-{A}.rlib")),
        9,
        now,
        100 * HOUR,
    );
    file(
        &t.path().join(format!("build/foo-{A}/out/x")),
        1,
        now,
        100 * HOUR,
    );
    let p = plan(t.path(), HOUR, now);
    assert_eq!(p.missing, [".fingerprint"]);
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    assert_eq!(delete(&p).removed, 1);
    assert!(!t.path().join(format!("deps/libfoo-{A}.rlib")).exists());
    assert!(lines(&p, 1).contains(&"object files: no .fingerprint folder".to_owned()));
}

#[cfg(unix)]
#[test]
fn a_held_cargo_lock_refuses_the_run() {
    let t = tempfile::tempdir().unwrap();
    let lock = t.path().join(".cargo-lock");
    fs::write(&lock, b"").unwrap();
    // A dry run holds only the lock files that exist and makes none.
    assert_eq!(hold_cargo_locks(t.path(), false).unwrap().len(), 1);
    assert!(!t.path().join(".cargo-build-lock").exists());
    // A delete makes and holds the lock files that do not exist yet too.
    assert_eq!(hold_cargo_locks(t.path(), true).unwrap().len(), 3);
    assert!(t.path().join(".cargo-build-lock").is_file());
    let held = fs::File::open(&lock).unwrap();
    held.lock().unwrap();
    for create in [false, true] {
        let err = hold_cargo_locks(t.path(), create).unwrap_err().to_string();
        assert!(err.contains("is locked"), "{err}");
    }
}

#[cfg(unix)]
#[test]
fn a_lock_path_that_is_a_symlink_is_refused_and_no_file_appears_outside() {
    let t = tempfile::tempdir().unwrap();
    let profile = t.path().join("debug");
    fs::create_dir(&profile).unwrap();
    let outside = t.path().join("outside");
    std::os::unix::fs::symlink(&outside, profile.join(".cargo-lock")).unwrap();
    for create in [false, true] {
        let err = hold_cargo_locks(&profile, create).unwrap_err().to_string();
        assert!(err.contains("is a symlink"), "{err}");
    }
    assert!(fs::symlink_metadata(&outside).is_err());
    assert!(!profile.join(".cargo-build-lock").exists());
}

#[test]
fn args_and_age_parse() {
    let s = |v: &[&str]| v.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    let a = parse_args(&s(&["/t", "--profile", "release", "--max-age-hours", "12"])).unwrap();
    let want = Args {
        target: "/t".into(),
        profile: "release".into(),
        hours: Some(12),
        delete: false,
    };
    assert_eq!(a, want);
    assert!(parse_args(&s(&["/t", "--delete"])).unwrap().delete);
    for bad in [
        &["--delete"][..],
        &["/t", "/u"],
        &["/t", "--profile", "../x"],
        &["/t", "--profile", "a/b"],
        &["/t", "--max-age-hours", "1.5"],
        &["/t", "--what"],
    ] {
        assert!(parse_args(&s(bad)).is_err(), "{bad:?}");
    }
    let def = Some(DEFAULT_MAX_AGE_HOURS);
    assert_eq!(max_age_hours(None, None), (def, None));
    assert_eq!(
        max_age_hours(Some(6), Some(OsStr::new("9"))),
        (Some(6), None)
    );
    assert_eq!(max_age_hours(None, Some(OsStr::new("9"))), (Some(9), None));
    assert_eq!(max_age_hours(Some(0), None), (None, None));
    let (hours, warning) = max_age_hours(None, Some(OsStr::new("x")));
    assert_eq!(hours, def);
    assert!(warning.unwrap().contains(AGE_ENV));
}

#[test]
fn run_refuses_a_missing_target_or_profile() {
    let t = tempfile::tempdir().unwrap();
    let missing = t.path().join("nope").display().to_string();
    assert!(run(&[missing]).is_err());
    let no_profile = t.path().display().to_string();
    assert!(run(&[no_profile]).is_err());
}

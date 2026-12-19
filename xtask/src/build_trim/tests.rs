use super::*;
use std::fs::FileTimes;

const HOUR: Duration = Duration::from_secs(3600);

fn first_archive_save(target: &Path, count: u32) {
    let debug = target.join("debug");
    fs::create_dir_all(debug.join("incremental")).unwrap();
    let mut names = String::new();
    for n in 1..=count {
        let package = if n == 1 { "xtask" } else { "dep" };
        let unit = format!("{package}-{}", h(n));
        let dir = debug.join("build").join(package).join(h(n));
        let fp = dir.join("fingerprint");
        fs::create_dir_all(&fp).unwrap();
        fs::create_dir(dir.join("out")).unwrap();
        if n == 1 {
            fs::write(fp.join("bin-xtask.json"), "{}").unwrap();
        }
        names.push_str(&unit);
        names.push('\n');
    }
    let list = target.join("units");
    fs::write(&list, format!("{names}count={count}\n")).unwrap();
    run_with(
        &[
            target.display().to_string(),
            "--archive-units".into(),
            list.display().to_string(),
            "--delete".into(),
        ],
        &output_only(1),
    )
    .unwrap();
}

// Both generations are absent from the list. Only ordinary limits keep the newer one.
fn assert_first_save_falls_back(profile: &str, count: u32) {
    let t = build_folder();
    let dir = t.path().join(profile);
    let now = SystemTime::now();
    let old = Spec::lib("other", 900).write(&dir, now, 2 * HOUR);
    let new = Spec::lib("other", 901).write(&dir, now, HOUR);
    first_archive_save(t.path(), count);
    assert!(!t.path().join(".archive-count-v1").exists());
    assert!(none_exist(&old));
    assert!(all_exist(&new));
}

#[test]
fn archive_trim_first_save_rejects_one_below_the_seed_boundary() {
    assert_first_save_falls_back("debug", 688);
}

#[test]
fn archive_trim_valid_list_with_release_profile_uses_ordinary_limits() {
    assert_first_save_falls_back("release", 689);
}

#[test]
fn archive_trim_first_save_accepts_the_seed_boundary_without_lowering_it() {
    let t = build_folder();
    first_archive_save(t.path(), 689);
    assert_eq!(
        fs::read_to_string(t.path().join(".archive-count-v1")).unwrap(),
        "861"
    );
}

#[test]
fn archive_trim_first_full_save_raises_the_seed() {
    let t = build_folder();
    first_archive_save(t.path(), 863);
    assert_eq!(
        fs::read_to_string(t.path().join(".archive-count-v1")).unwrap(),
        "863"
    );
}

#[test]
fn archive_trim_preserves_the_running_binary_and_only_the_observed_units() {
    let folder = build_folder();
    let target = folder.path();
    let debug = target.join("debug");
    let marker = target.join(".archive-count-v1");
    // No count file on the first save: exercise the measured 861-unit seed.
    let list = target.join("units");
    let args = [
        target.display().to_string(),
        "--archive-units".into(),
        list.display().to_string(),
        "--delete".into(),
    ];
    for name in [".fingerprint", "build", "deps", "examples"] {
        fs::create_dir_all(debug.join(name)).unwrap();
    }
    let mut names = Vec::new();
    for i in 1..=5 {
        let name = format!("xtask-{}", h(i));
        let fp = debug.join(".fingerprint").join(&name);
        fs::create_dir(&fp).unwrap();
        fs::write(
            fp.join(if i == 1 {
                "bin-xtask.json"
            } else {
                "lib-other.json"
            }),
            "{}",
        )
        .unwrap();
        fs::write(debug.join("deps").join(&name), "binary").unwrap();
        fs::write(debug.join(format!("deps/{name}.d")), "info").unwrap();
        fs::create_dir_all(debug.join(format!("build/{name}/out"))).unwrap();
        fs::write(debug.join(format!("examples/{name}")), "example").unwrap();
        names.push(name);
    }
    fs::hard_link(debug.join("deps").join(&names[0]), debug.join("xtask")).unwrap();
    let four = names[..4].join("\n");
    fs::write(&list, format!("{four}\ncount=4\n")).unwrap();
    run(target, &args).unwrap();
    assert!(!marker.exists());
    assert!(debug.join("deps").join(&names[4]).exists());
    fs::write(&marker, "4").unwrap();
    fs::write(&list, format!("{}\ncount=5\n", names.join("\n"))).unwrap();
    run(target, &args).unwrap();
    assert_eq!(fs::read_to_string(&marker).unwrap(), "5");
    fs::remove_file(&list).unwrap();
    // Even a plausible partial list must leave every unit and the reference intact.
    for bad in [
        None,
        Some(String::new()),
        Some(format!("{}\ncount=3\n", names[..3].join("\n"))),
        Some(format!("{four}\ncount=5\n")),
        Some(format!("{four}\n{}\ncount=5\n", names[0])),
        Some(format!("{four}\nunknown-{}\ncount=5\n", h(9))),
        Some(format!("{}\ncount=4\n", names[1..].join("\n"))),
        Some(format!("{four}\nnot-a-hash\ncount=5\n")),
        Some(format!("{four}\n")),
    ] {
        if let Some(text) = bad {
            fs::write(&list, text).unwrap();
        }
        run(target, &args).unwrap();
        assert_eq!(fs::read_dir(debug.join(".fingerprint")).unwrap().count(), 5);
        assert_eq!(fs::read_to_string(&marker).unwrap(), "5");
    }
    fs::write(list, format!("{four}\ncount=4\n")).unwrap();
    let mut invalid = args.clone();
    invalid[3] = "--unexpected".into();
    assert!(run(target, &invalid).is_err());
    run(target, &args[..3]).unwrap();
    assert!(debug.join("deps").join(&names[4]).exists());
    run(target, &args).unwrap();
    for (i, name) in names.iter().enumerate() {
        for path in [
            format!(".fingerprint/{name}"),
            format!("build/{name}/out"),
            format!("deps/{name}"),
            format!("deps/{name}.d"),
            format!("examples/{name}"),
        ] {
            assert_eq!(debug.join(&path).exists(), i < 4, "{path}");
        }
    }
    assert_eq!(fs::read_to_string(debug.join("xtask")).unwrap(), "binary");
    assert_eq!(fs::read_to_string(marker).unwrap().trim(), "5");
}

#[test]
fn archive_trim_refusal_still_bounds_every_profile() {
    let t = build_folder();
    let now = SystemTime::now();
    // First a missing list in debug alone; then an unexpected second profile.
    for profile in ["debug", "release"] {
        let dir = t.path().join(profile);
        let new = Spec::lib("a", 1).write(&dir, now, HOUR);
        let old = Spec::lib("a", 2).write(&dir, now, 2 * HOUR);
        run_with(
            &[
                t.path().display().to_string(),
                "--archive-units".into(),
                t.path().join("missing").display().to_string(),
                "--delete".into(),
            ],
            &output_only(1),
        )
        .unwrap();
        assert!(all_exist(&new));
        assert!(none_exist(&old));
    }
}

#[cfg(unix)]
#[test]
fn archive_empty_output_placeholder_is_not_a_prune_candidate() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let t = build_folder();
    let debug = t.path().join("debug");
    let package = debug.join("build/dep");
    let empty = package.join(h(1)).join("out");
    fs::create_dir_all(&empty).unwrap();
    let scan = || object_prune::plan(&debug, HOUR, SystemTime::now());
    let plan = scan();
    assert_eq!(plan.nested_unknown, 0);
    assert!(plan.units.is_empty());
    assert_eq!(object_prune::delete(&plan).removed, 0);
    assert!(empty.is_dir());

    let placeholder = |n| {
        let dir = package.join(h(n));
        fs::create_dir_all(dir.join("out")).unwrap();
        dir
    };
    fs::write(placeholder(2).join("out/artifact"), "").unwrap();
    fs::write(placeholder(3).join("other"), "").unwrap();
    symlink(&empty, placeholder(4).join("out/link")).unwrap();
    fs::create_dir(package.join(h(5))).unwrap();
    symlink(&empty, package.join(h(5)).join("out")).unwrap();
    symlink(package.join(h(1)), package.join(h(6))).unwrap();
    assert_eq!(scan().nested_unknown, 5);

    let out = placeholder(7).join("out");
    let permissions = out.metadata().unwrap().permissions();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = fs::read_dir(&out).is_err();
    let plan = scan();
    fs::set_permissions(&out, permissions).unwrap();
    // A privileged process can still read a mode-000 directory.
    assert_eq!(plan.nested_unknown, if unreadable { 6 } else { 5 });
}

#[cfg(unix)]
#[test]
fn archive_trim_validates_every_nested_unit_before_removing_whole_folders() {
    let t = build_folder();
    let target = t.path();
    let build = target.join("debug/build");
    let file = target.join("units");
    let marker = target.join(".archive-count-v1");
    fs::write(&marker, "7").unwrap();
    let sentinel = target.join("outside");
    fs::write(&sentinel, "safe").unwrap();
    let mut names = Vec::new();
    let mut dirs = Vec::new();
    for (n, pkg, record, output) in [
        (1, "xtask", "bin-xtask", "xtask"),
        (
            2,
            "my-sys",
            "build-script-build-script-build",
            "build_script_build",
        ),
        (
            3,
            "my-sys",
            "run-build-script-build-script-build",
            "generated.rs",
        ),
        (
            4,
            "my-derive",
            "lib-my_derive",
            "libmy_derive-0000000000000004.so",
        ),
        (5, "dep", "lib-dep", "libdep-0000000000000005.rlib"),
        (6, "xtask", "test-bin-xtask", "xtask-0000000000000006"),
        (7, "my-sys", "run-build-script-build-script-build", "old.rs"),
    ] {
        let dir = build.join(pkg).join(h(n));
        fs::create_dir_all(dir.join("fingerprint")).unwrap();
        fs::write(dir.join(format!("fingerprint/{record}.json")), "{}").unwrap();
        fs::create_dir(dir.join("out")).unwrap();
        fs::write(dir.join("out").join(output), "data").unwrap();
        if record.starts_with("run-") {
            fs::create_dir(dir.join("run")).unwrap();
            std::os::unix::fs::symlink(&sentinel, dir.join("out/link")).unwrap();
        }
        names.push(format!("{pkg}-{}", h(n)));
        dirs.push(dir);
    }
    let trim = |list: &str| {
        fs::write(&file, list).unwrap();
        run_with(
            &[
                target.display().to_string(),
                "--archive-units".into(),
                file.display().to_string(),
                "--delete".into(),
            ],
            &output_only(3),
        )
        .unwrap();
    };
    let valid = format!("{}\ncount=6\n", names[..6].join("\n"));
    for bad in [
        format!("{}\ncount=5\n", names[..5].join("\n")),
        valid.replace("dep-", "wrong-"),
        valid.replace(&h(5), &h(9)),
        valid.replace(&names[0], &names[6]),
    ] {
        trim(&bad);
        assert!(dirs.iter().all(|d| d.exists()), "{bad}");
    }
    let incomplete = build.join("dep").join(h(8));
    std::os::unix::fs::symlink(&dirs[4], &incomplete).unwrap();
    trim(&valid);
    assert!(dirs[6].exists());
    fs::remove_file(&incomplete).unwrap();
    fs::create_dir_all(incomplete.join("fingerprint")).unwrap();
    trim(&valid);
    assert!(dirs[6].exists());
    fs::create_dir(incomplete.join("out")).unwrap();
    let empty = build.join("dep").join(h(9)).join("out");
    fs::create_dir_all(&empty).unwrap();
    trim(&valid);
    assert!(empty.is_dir());
    assert!(dirs[..6].iter().all(|d| d.join("out").is_dir()));
    assert!(dirs[2].join("run").is_dir());
    assert!(!dirs[6].exists());
    assert!(!incomplete.exists());
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "safe");
    assert_eq!(fs::read_to_string(marker).unwrap(), "7");
}

#[cfg(unix)]
#[test]
fn archive_trim_keeps_both_script_units_and_the_dashed_proc_macro() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let mut binary = Spec::new("xtask", "bin-xtask".into(), 1);
    binary.outputs.push(format!("xtask-{}", h(1)));
    let mut proc_macro = Spec::lib("my-derive", 4);
    proc_macro.outputs = vec![
        format!("libmy_derive-{}.so", h(4)),
        format!("my_derive-{}.d", h(4)),
    ];
    let keep = [
        binary,
        Spec::build_script("my-sys", 2),
        Spec::script_run("my-sys", 3).deps(&[2]),
        proc_macro,
    ];
    let mut list = String::new();
    for spec in &keep {
        spec.write(&debug, now, HOUR);
        list.push_str(&format!("{}-{}\n", spec.pkg, spec.hash));
    }
    let stale = Spec::script_run("my-sys", 5).write(&debug, now, HOUR);
    let sentinel = t.path().join("outside");
    fs::write(&sentinel, "safe").unwrap();
    for n in [3, 5] {
        std::os::unix::fs::symlink(
            &sentinel,
            debug.join(format!("build/my-sys-{}/out/link", h(n))),
        )
        .unwrap();
    }
    let file = t.path().join("units");
    fs::write(&file, format!("{list}count=4\n")).unwrap();
    fs::write(t.path().join(".archive-count-v1"), "4").unwrap();
    run_with(
        &[
            t.path().display().to_string(),
            "--archive-units".into(),
            file.display().to_string(),
            "--delete".into(),
        ],
        &output_only(3),
    )
    .unwrap();
    for spec in keep {
        assert!(all_exist(&spec.paths(&debug)));
    }
    assert!(none_exist(&stale));
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "safe");
}

/// The hash of unit `n`: 16 lowercase hex digits.
fn h(n: u32) -> String {
    format!("{n:016x}")
}

/// Writes `len` bytes at `path`, written `written` before `now` and read `read` before it.
fn file_at(path: &Path, len: usize, now: SystemTime, written: Duration, read: Duration) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
    let f = fs::File::options().write(true).open(path).unwrap();
    let times = FileTimes::new()
        .set_modified(now - written)
        .set_accessed(now - read);
    f.set_times(times).unwrap();
}

/// Writes `len` bytes at `path`, read and written `age` before `now`.
fn file(path: &Path, len: usize, now: SystemTime, age: Duration) {
    file_at(path, len, now, age, age);
}

/// A temp folder that holds cargo's mark, as a build folder does; removed when the test ends.
fn build_folder() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join(BUILD_FOLDER_MARK), "{}").unwrap();
    t
}

/// One unit as cargo writes it: a fingerprint folder with one record, its stored hash, and its
/// output in `deps/` and `build/`.
#[derive(Clone)]
struct Spec {
    pkg: String,
    record: String,
    hash: String,
    features: String,
    profile: u64,
    path: u64,
    rustc: u64,
    /// The fingerprint hash cargo stores for the unit.
    own: u64,
    /// The fingerprint hashes of the units it was built on.
    deps: Vec<u64>,
    /// File names in `deps/`.
    outputs: Vec<String>,
    /// Files in its `build/<pkg>-<hash>/` folder.
    build: Vec<String>,
}

impl Spec {
    fn new(pkg: &str, record: String, n: u32) -> Self {
        Spec {
            pkg: pkg.to_owned(),
            record,
            hash: h(n),
            features: "[\"default\"]".to_owned(),
            profile: 1,
            path: 1,
            rustc: 1,
            own: u64::from(n),
            deps: Vec::new(),
            outputs: Vec::new(),
            build: Vec::new(),
        }
    }

    /// Library unit `n` of `pkg`: its hash is `h(n)` and its stored fingerprint hash `n`.
    fn lib(pkg: &str, n: u32) -> Self {
        let k = pkg.replace('-', "_");
        let mut s = Spec::new(pkg, format!("lib-{k}"), n);
        let hash = &s.hash;
        s.outputs = vec![
            format!("lib{k}-{hash}.rlib"),
            format!("lib{k}-{hash}.rmeta"),
            format!("{k}-{hash}.d"),
        ];
        s
    }

    /// The integration test `name` of `pkg`: its executable is named by the test file.
    fn test(pkg: &str, name: &str, n: u32) -> Self {
        let mut s = Spec::new(pkg, format!("test-integration-test-{name}"), n);
        s.outputs = vec![format!("{name}-{}", s.hash), format!("{name}-{}.d", s.hash)];
        s
    }

    /// `pkg`'s compiled build script.
    fn build_script(pkg: &str, n: u32) -> Self {
        let mut s = Spec::new(pkg, "build-script-build-script-build".to_owned(), n);
        s.build = vec!["build-script-build".to_owned()];
        s
    }

    /// A run of `pkg`'s build script: cargo records no features, target, profile or path for it.
    fn script_run(pkg: &str, n: u32) -> Self {
        let mut s = Spec::new(pkg, "run-build-script-build-script-build".to_owned(), n);
        (s.features, s.profile, s.path) = (String::new(), 0, 0);
        s.build = vec!["output".to_owned(), "out/gen.rs".to_owned()];
        s
    }

    /// A doc build of `pkg`: a fingerprint only, its output in the build folder's `doc/`.
    fn doc(pkg: &str, n: u32) -> Self {
        Spec::new(pkg, format!("doc-lib-{pkg}"), n)
    }

    fn features(mut self, f: &str) -> Self {
        self.features = f.to_owned();
        self
    }

    fn profile(mut self, p: u64) -> Self {
        self.profile = p;
        self
    }

    fn path(mut self, p: u64) -> Self {
        self.path = p;
        self
    }

    fn rustc(mut self, r: u64) -> Self {
        self.rustc = r;
        self
    }

    fn deps(mut self, d: &[u64]) -> Self {
        self.deps = d.to_vec();
        self
    }

    fn own(mut self, o: u64) -> Self {
        self.own = o;
        self
    }

    fn fingerprint(&self, profile: &Path) -> PathBuf {
        profile.join(format!(".fingerprint/{}-{}", self.pkg, self.hash))
    }

    /// Every file of the unit in `profile`.
    fn paths(&self, profile: &Path) -> Vec<PathBuf> {
        let fp = self.fingerprint(profile);
        let mut out = vec![
            fp.join(format!("{}.json", self.record)),
            fp.join(&self.record),
            fp.join("invoked.timestamp"),
        ];
        out.extend(self.outputs.iter().map(|o| profile.join("deps").join(o)));
        let build = profile.join(format!("build/{}-{}", self.pkg, self.hash));
        out.extend(self.build.iter().map(|b| build.join(b)));
        out
    }

    /// Writes the unit into `profile`, every file written `written` and read `read` before
    /// `now`, and returns its files.
    fn write_at(
        &self,
        profile: &Path,
        now: SystemTime,
        written: Duration,
        read: Duration,
    ) -> Vec<PathBuf> {
        let deps: Vec<String> = self
            .deps
            .iter()
            .map(|d| format!("[1,\"dep\",false,{d}]"))
            .collect();
        let record = format!(
            "{{\"rustc\":{},\"features\":{:?},\"target\":7,\"profile\":{},\"path\":{},\
             \"deps\":[{}],\"local\":[{{\"CheckDepInfo\":{{\"dep_info\":\"{}-{}\"}}}}],\
             \"rustflags\":[],\"config\":0,\"compile_kind\":0}}",
            self.rustc,
            self.features,
            self.profile,
            self.path,
            deps.join(","),
            self.pkg,
            self.hash
        );
        let paths = self.paths(profile);
        for p in &paths {
            file_at(p, 100, now, written, read);
        }
        fs::write(&paths[0], record).unwrap();
        // Cargo stores the hex of the hash's little-endian bytes.
        fs::write(&paths[1], format!("{:016x}", self.own.swap_bytes())).unwrap();
        for p in &paths[..2] {
            let f = fs::File::options().write(true).open(p).unwrap();
            let times = FileTimes::new()
                .set_modified(now - written)
                .set_accessed(now - read);
            f.set_times(times).unwrap();
        }
        paths
    }

    fn write_nested(&self, profile: &Path, now: SystemTime, age: Duration) -> PathBuf {
        assert!(self.build.is_empty());
        self.write(profile, now, age);
        let dir = profile.join("build").join(&self.pkg).join(&self.hash);
        let out = dir.join("out");
        fs::create_dir_all(&out).unwrap();
        fs::rename(self.fingerprint(profile), dir.join("fingerprint")).unwrap();
        for name in &self.outputs {
            fs::rename(profile.join("deps").join(name), out.join(name)).unwrap();
        }
        dir
    }

    fn write(&self, profile: &Path, now: SystemTime, age: Duration) -> Vec<PathBuf> {
        self.write_at(profile, now, age, age)
    }
}

fn all_exist(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| p.exists())
}

fn none_exist(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| fs::symlink_metadata(p).is_err())
}

/// Only the build-output limit, keeping `keep`.
fn output_only(keep: usize) -> Limits {
    Limits {
        max_age_hours: None,
        cap_bytes: None,
        keep: Some(keep),
    }
}

#[cfg(target_os = "macos")]
fn marked_prune_base(root: &Path) -> PathBuf {
    let folder = root.join("hylla-build-wt-prune");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(BUILD_FOLDER_MARK), "{}").unwrap();
    fs::write(
        folder.join(crate::build_empty::OWNER_MARKER),
        r#"{"worktree":"/wt-prune"}"#,
    )
    .unwrap();
    folder
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_refuses_unsafe_bases_before_it_takes_a_cargo_lock() {
    for case in [
        "base link",
        "foreign marker",
        "/wt-prune/.",
        "//wt-prune",
        "/wt-prune/",
        "/other/../wt-prune",
        "non-file cargo mark",
        "main",
        "volume root",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let base = marked_prune_base(&root);
        let target = match case {
            "base link" => {
                let other = root.join("other");
                fs::rename(&base, &other).unwrap();
                std::os::unix::fs::symlink(other, &base).unwrap();
                base
            }
            "foreign marker" => {
                fs::write(
                    base.join(crate::build_empty::OWNER_MARKER),
                    r#"{"worktree":"/wt-other"}"#,
                )
                .unwrap();
                base
            }
            lane if lane.starts_with('/') => base,
            "non-file cargo mark" => {
                fs::remove_file(base.join(BUILD_FOLDER_MARK)).unwrap();
                fs::create_dir(base.join(BUILD_FOLDER_MARK)).unwrap();
                base
            }
            "main" => {
                let main = root.join("hylla-build-main");
                fs::rename(base, &main).unwrap();
                main
            }
            _ => root.clone(),
        };
        let old = Spec::lib("old", 1).write(&target.join("debug"), SystemTime::now(), 30 * HOUR);
        let result = crate::lane_cleanup::guarded_policy(
            &root,
            &root,
            std::slice::from_ref(&target),
            crate::lane_cleanup::Policy::Prune(Path::new(if case.starts_with('/') {
                case
            } else {
                "/wt-prune"
            })),
            || Ok(()),
        );
        if case.starts_with('/') {
            assert!(
                result
                    .as_ref()
                    .unwrap_err()
                    .to_string()
                    .contains("lane path is not canonical"),
                "{case}: {result:?}"
            );
        }
        assert_eq!(
            crate::lane_cleanup::exit_verdict(result).unwrap(),
            77,
            "{case}"
        );
        assert!(all_exist(&old), "{case}");
        assert!(!target.join("debug/.cargo-lock").exists(), "{case}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_skips_an_absent_or_owned_unbuilt_base() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = root.join("hylla-build-wt-prune");
    let check = || {
        crate::lane_cleanup::exit_verdict(crate::lane_cleanup::guarded_policy(
            &root,
            &root,
            std::slice::from_ref(&folder),
            crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
            || Ok(()),
        ))
        .unwrap()
    };
    assert_eq!(check(), 0, "absent base");
    assert!(!folder.exists());
    marked_prune_base(&root);
    fs::remove_file(folder.join(BUILD_FOLDER_MARK)).unwrap();
    assert_eq!(check(), 0, "owned base without cargo output");
    fs::remove_file(folder.join(crate::build_empty::OWNER_MARKER)).unwrap();
    assert_eq!(check(), 77, "existing base without owner");
    assert!(!folder.join("debug").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_skips_a_missing_debug_profile_but_refuses_a_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = marked_prune_base(&root);
    let prune = || {
        crate::lane_cleanup::guarded_policy(
            &root,
            &root,
            std::slice::from_ref(&folder),
            crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
            || Ok(()),
        )
    };
    assert_eq!(prune().unwrap(), 0);
    assert!(!folder.join("debug").exists());
    std::os::unix::fs::symlink(&root, folder.join("debug")).unwrap();
    assert!(prune().is_err());
    assert!(!root.join(".cargo-lock").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_refuses_an_incomplete_scan_before_deleting_any_unit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = marked_prune_base(&root);
    let debug = folder.join("debug");
    let old = Spec::lib("old", 1).write(&debug, SystemTime::now(), 25 * HOUR);
    fs::write(debug.join("build"), b"not a directory").unwrap();
    let result = crate::lane_cleanup::guarded_policy(
        &root,
        &root,
        std::slice::from_ref(&folder),
        crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
        || Ok(()),
    );
    assert!(result.is_err(), "an incomplete scan must fail: {result:?}");
    assert!(all_exist(&old));
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_reports_unreadable_units_and_partial_removal() {
    use std::os::unix::fs::PermissionsExt as _;
    for partial in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let folder = marked_prune_base(&root);
        let debug = folder.join("debug");
        let unit = Spec::lib("old", 1);
        let paths = unit.write(&debug, SystemTime::now(), 30 * HOUR);
        let protected = if partial {
            debug.join("deps")
        } else {
            unit.fingerprint(&debug)
        };
        let original = fs::metadata(&protected).unwrap().permissions();
        fs::set_permissions(
            &protected,
            fs::Permissions::from_mode(if partial { 0o555 } else { 0o000 }),
        )
        .unwrap();
        let result = crate::lane_cleanup::guarded_policy(
            &root,
            &root,
            std::slice::from_ref(&folder),
            crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
            || Ok(()),
        );
        fs::set_permissions(&protected, original).unwrap();
        let error = result.unwrap_err().to_string();
        if partial {
            assert!(
                error.contains("prune incomplete") && !unit.fingerprint(&debug).exists(),
                "{error}"
            );
            assert!(paths.last().unwrap().exists());
        } else {
            assert!(all_exist(&paths), "{error}");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn recent_cross_build_protects_old_host_units() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = marked_prune_base(&root);
    let now = SystemTime::now();
    let old = Spec::lib("host", 1).write(&folder.join("debug"), now, 30 * HOUR);
    let cross = Spec::lib("cross", 2).write(&folder.join("aarch64-apple-ios/debug"), now, HOUR);
    let result = crate::lane_cleanup::guarded_policy(
        &root,
        &root,
        std::slice::from_ref(&folder),
        crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
        || Ok(()),
    );
    assert_eq!(result.unwrap(), 0);
    assert!(all_exist(&old), "cross build used the host profile");
    assert!(all_exist(&cross));
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_prune_keeps_a_held_build_and_removes_only_unused_day_old_units() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = marked_prune_base(&root);
    let debug = folder.join("debug");
    let now = SystemTime::now();
    let old = Spec::lib("old", 1).write(&debug, now, 25 * HOUR);
    let fresh = Spec::lib("fresh", 2).write(&debug, now, 23 * HOUR);
    let lock = fs::File::create(debug.join(".cargo-lock")).unwrap();
    lock.try_lock().unwrap();
    let prune = || {
        crate::lane_cleanup::guarded_policy(
            &root,
            &root,
            std::slice::from_ref(&folder),
            crate::lane_cleanup::Policy::Prune(Path::new("/wt-prune")),
            || Ok(()),
        )
    };
    assert_eq!(prune().unwrap(), 0, "a held lane is skipped successfully");
    assert!(all_exist(&old) && all_exist(&fresh));
    drop(lock);
    assert_eq!(prune().unwrap(), 0);
    assert!(
        all_exist(&old) && all_exist(&fresh),
        "a fresh write protects the whole lane"
    );
    Spec::lib("fresh", 2).write_at(&debug, now, 25 * HOUR, HOUR);
    let open = fs::File::open(&old[0]).unwrap();
    assert_eq!(prune().unwrap(), 0);
    assert!(all_exist(&old), "open output protects the whole lane");
    drop(open);
    let stamp = debug.join("unrelated-output");
    let set_stamp = |time| {
        fs::File::create(&stamp)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time).set_accessed(time))
            .unwrap();
    };
    set_stamp(now + HOUR);
    assert_eq!(prune().unwrap(), 0);
    assert!(
        all_exist(&old),
        "a future write anywhere in debug protects it"
    );
    set_stamp(SystemTime::UNIX_EPOCH);
    assert_eq!(prune().unwrap(), 0);
    assert!(none_exist(&old) && all_exist(&fresh));
}

#[cfg(target_os = "macos")]
// One process per test: a sibling thread's child can inherit the locked descriptor.
#[test]
fn scoped_policies_trim_then_empty_only_the_selected_build() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let folder = root.join("hylla-build-wt-policy");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(BUILD_FOLDER_MARK), "{}").unwrap();
    let marker = folder.join(".hylla-build-owner");
    fs::write(&marker, "{}").unwrap();
    let sentinel = root.join("unselected");
    fs::write(&sentinel, "keep").unwrap();
    let now = SystemTime::now();
    let debug = folder.join("debug");
    let old = Spec::lib("example", 1).write(&debug, now, 2 * HOUR);
    let newest = Spec::lib("example", 2).write(&debug, now, HOUR);
    for empty in [false, true] {
        let run = |allow| {
            crate::lane_cleanup::guarded_policy(
                &root,
                &root,
                std::slice::from_ref(&folder),
                if empty {
                    crate::lane_cleanup::Policy::Empty
                } else {
                    crate::lane_cleanup::Policy::Trim
                },
                || {
                    assert!(matches!(
                        fs::File::open(&root)?.try_lock(),
                        Err(fs::TryLockError::WouldBlock)
                    ));
                    anyhow::ensure!(allow, "scope refused");
                    Ok(())
                },
            )
        };
        assert!(run(false).is_err());
        assert!(all_exist(&newest));
        if !empty {
            assert!(all_exist(&old));
        }
        let code = run(true).unwrap();
        assert_eq!(code, 0);
        assert!(none_exist(&old));
        if empty {
            assert!(none_exist(&newest));
        } else {
            assert!(all_exist(&newest));
        }
        assert!(marker.is_file() && sentinel.is_file());
    }
}

fn hashes(plan: &OutputPlan) -> Vec<&str> {
    plan.remove.iter().map(|r| r.hash.as_str()).collect()
}

#[test]
fn the_newest_k_units_of_a_group_by_write_time_stay_and_older_ones_go() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    // Each unit has other dependencies and another compiler, as after merges of main and a
    // toolchain move: they are still one group. Unit 1 is written longest ago but read just now:
    // read time must not save it.
    let units: Vec<Vec<PathBuf>> = (1..=5)
        .map(|n| {
            let written = (10 - n) * HOUR;
            let read = if n == 1 { Duration::ZERO } else { written };
            let spec = Spec::lib("foo-pkg", n)
                .rustc(u64::from(n))
                .deps(&[u64::from(100 + n)]);
            spec.write_at(&debug, now, written, read)
        })
        .collect();
    let plan = plan_output(&debug, 3, None);
    assert_eq!(hashes(&plan), [h(1), h(2)]);
    assert!(
        plan.remove
            .iter()
            .all(|r| r.package == "foo-pkg" && r.label == "lib-foo_pkg")
    );
    assert_eq!(plan.groups, 1);
    let out = trim_folder(t.path(), &output_only(3), now, true, None);
    assert!(none_exist(&units[0]) && none_exist(&units[1]), "{out:?}");
    for kept in &units[2..] {
        assert!(all_exist(kept), "{out:?}");
    }
    let removed = "build output: debug: removed 2 older units, 0.0 GiB";
    assert!(out.contains(&removed.to_owned()), "{out:?}");
    let named = format!(
        "build output: debug: older foo-pkg lib-foo_pkg {} 0.0 GiB",
        h(1)
    );
    assert!(out.contains(&named), "{out:?}");
}

#[test]
fn a_group_with_k_or_fewer_units_and_an_old_single_dependency_are_untouched() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let mut all = Vec::new();
    for n in 1..=3 {
        all.extend(
            Spec::lib("bar", n)
                .deps(&[u64::from(n)])
                .write(&debug, now, n * HOUR),
        );
    }
    // An outside crate built once, long ago, that every build still uses: the case that broke
    // "oldest first" by read time.
    all.extend(Spec::lib("serde", 9).write(&debug, now, 400 * HOUR));
    let plan = plan_output(&debug, 3, None);
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    let out = trim_folder(t.path(), &output_only(3), now, true, None);
    assert!(all_exist(&all), "{out:?}");
    let none = "build output: debug: removed 0 older units, 0.0 GiB";
    assert!(out.contains(&none.to_owned()), "{out:?}");
}

#[test]
fn a_units_fingerprint_build_and_deps_entries_go_together() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let with_build = |n| {
        let mut s = Spec::lib("foo", n);
        s.build = vec!["out/gen.rs".to_owned()];
        s
    };
    let old = with_build(1).write(&debug, now, 5 * HOUR);
    let new = with_build(2).write(&debug, now, HOUR);
    let plan = plan_output(&debug, 1, None);
    let gone: Vec<&Unit> = plan.removed_units().collect();
    assert_eq!(gone.len(), 1);
    let folders: Vec<&str> = gone[0]
        .entries
        .iter()
        .map(|e| e.parent().unwrap().file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(folders.len(), 5, "{folders:?}");
    assert_eq!(&folders[..2], [".fingerprint", "build"]);
    assert!(folders[2..].iter().all(|f| *f == "deps"));
    trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(none_exist(&old));
    assert!(!debug.join(format!(".fingerprint/foo-{}", h(1))).exists());
    assert!(!debug.join(format!("build/foo-{}", h(1))).exists());
    assert!(all_exist(&new));
}

#[test]
fn unknown_shapes_and_unread_records_are_kept_and_counted_and_doc_units_are_ranked() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let old = 100 * HOUR;
    let mut all = Vec::new();
    for s in [
        "deps/hylla-build",
        "deps/foo-0123456789ABCDEF.rlib",
        "build/plain.txt",
    ] {
        let p = debug.join(s);
        file(&p, 10, now, old);
        all.push(p);
    }
    // Four units of foo, each with a file of an unknown extension, so none is ranked.
    for n in 1..=4 {
        all.extend(Spec::lib("foo", n).write(&debug, now, n * HOUR));
        let p = debug.join(format!("deps/libfoo-{}.weird", h(n)));
        file(&p, 10, now, n * HOUR);
        all.push(p);
    }
    // A fingerprint that is a file, not a folder.
    let flat = debug.join(format!(".fingerprint/foo-{}", h(7)));
    file(&flat, 10, now, old);
    // Output with no fingerprint.
    let bare = debug.join(format!("deps/libfoo-{}.rlib", h(8)));
    file(&bare, 10, now, old);
    // A fingerprint folder with no record, and one whose record is no JSON this knows.
    let empty = Spec::lib("foo", 9);
    let empty_paths = empty.write(&debug, now, old);
    fs::remove_file(&empty_paths[0]).unwrap();
    let odd = Spec::lib("foo", 10);
    let odd_paths = odd.write(&debug, now, old);
    fs::write(&odd_paths[0], "{\"rustc\":1}").unwrap();
    // Three old doc builds of one package, of one age: a fingerprint each, nothing else. They
    // are one group, so the first by hash stays and the other two go.
    let docs: Vec<Vec<PathBuf>> = (11..=13)
        .map(|n| Spec::doc("foo", n).write(&debug, now, old))
        .collect();
    all.extend(docs[0].iter().cloned());
    all.extend([flat, bare]);
    all.extend(empty_paths[1..].iter().cloned());
    all.extend(odd_paths);
    let plan = plan_output(&debug, 1, None);
    assert_eq!(hashes(&plan), [h(13), h(12)]);
    assert_eq!(plan.unknown.len(), 8, "{:?}", plan.unknown);
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(all_exist(&all), "{out:?}");
    assert!(none_exist(&docs[1]) && none_exist(&docs[2]), "{out:?}");
    let line = "build output: debug: kept 3 entries with no unit hash";
    assert!(out.contains(&line.to_owned()), "{line}: {out:?}");
    let unknown = "build output: debug: kept 8 units of unknown shape";
    let said = out.iter().find(|l| l.starts_with(unknown));
    assert!(
        said.is_some_and(
            |l| l.ends_with("those whose records can be read keep what they were built on")
        ),
        "{out:?}"
    );
}

#[test]
fn doc_units_rank_like_others_and_only_kept_ones_keep_what_they_were_built_on() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    // Three check builds of one library, and two doc builds, each built on one of them.
    let check = |n: u32| Spec::lib("foo", n).profile(2).deps(&[u64::from(100 + n)]);
    let c1 = check(1).write(&debug, now, 5 * HOUR);
    let c2 = check(2).write(&debug, now, 4 * HOUR);
    let c3 = check(3).write(&debug, now, 3 * HOUR);
    let d1 = Spec::doc("foo", 11)
        .deps(&[1])
        .write(&debug, now, 10 * HOUR);
    let d2 = Spec::doc("foo", 12).deps(&[2]).write(&debug, now, HOUR);
    let plan = plan_output(&debug, 1, None);
    let mut gone = hashes(&plan);
    gone.sort_unstable();
    assert_eq!(gone, [h(1), h(11)]);
    assert_eq!((plan.groups, plan.needed), (2, 1));
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(none_exist(&c1) && none_exist(&d1), "{out:?}");
    for kept in [&c2, &c3, &d2] {
        assert!(all_exist(kept), "{out:?}");
    }
}

#[test]
fn a_unit_whose_stored_hash_is_empty_or_missing_is_ranked_and_a_garbled_one_is_kept() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let foo: Vec<Vec<PathBuf>> = (1..=4)
        .map(|n| Spec::lib("foo", n).deps(&[u64::from(100 + n)]))
        .zip([6, 5, 4, 3])
        .map(|(s, age)| s.write(&debug, now, age * HOUR))
        .collect();
    // Cargo empties a unit's stored hash before it rebuilds the unit, and a build that stops
    // there leaves it empty; it reads a missing one as dirty. Both older builds of bar are ranked
    // and go, and keep nothing they were built on.
    let empty = Spec::lib("bar", 50)
        .deps(&[1])
        .write(&debug, now, 10 * HOUR);
    fs::write(&empty[1], "").unwrap();
    let f = fs::File::options().write(true).open(&empty[1]).unwrap();
    f.set_modified(now - 10 * HOUR).unwrap();
    let missing = Spec::lib("bar", 51).deps(&[2]).write(&debug, now, 9 * HOUR);
    fs::remove_file(&missing[1]).unwrap();
    let newer = Spec::lib("bar", 52).write(&debug, now, HOUR);
    // A stored hash that is there but no hash keeps its unit, unranked, and the unit keeps
    // nothing it was built on.
    let garbled = Spec::lib("baz", 60)
        .deps(&[3])
        .write(&debug, now, 10 * HOUR);
    fs::write(&garbled[1], "not a hash").unwrap();
    let plan = plan_output(&debug, 1, None);
    let mut gone = hashes(&plan);
    gone.sort_unstable();
    assert_eq!(gone, [h(1), h(2), h(3), h(50), h(51)]);
    assert_eq!(plan.unknown.len(), 1, "{:?}", plan.unknown);
    assert!(
        plan.unknown[0].contains("holds no fingerprint hash this can read"),
        "{:?}",
        plan.unknown
    );
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(none_exist(&empty) && none_exist(&missing), "{out:?}");
    assert!(all_exist(&newer) && all_exist(&garbled), "{out:?}");
    assert!(
        foo[..3].iter().all(|u| none_exist(u)) && all_exist(&foo[3]),
        "{out:?}"
    );
}

#[test]
fn a_kept_unit_of_unknown_shape_keeps_what_it_was_built_on() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let foo: Vec<Vec<PathBuf>> = (1..=3)
        .map(|n| Spec::lib("foo", n).deps(&[u64::from(100 + n)]))
        .zip([5, 4, 3])
        .map(|(s, age)| s.write(&debug, now, age * HOUR))
        .collect();
    // A test executable with a file of a shape this does not know: kept, unranked, and foo's
    // oldest, which it was built on, stays.
    let odd = Spec::test("app", "cli", 20)
        .deps(&[1])
        .write(&debug, now, 10 * HOUR);
    let weird = debug.join(format!("deps/cli-{}.weird", h(20)));
    file(&weird, 10, now, 10 * HOUR);
    // Rustc's note of a long type name, left by a failed compile, is of a known shape: the older
    // of two other builds of the test is ranked and goes with it.
    let older = Spec::test("app", "cli", 21)
        .deps(&[2])
        .write(&debug, now, 9 * HOUR);
    let note = debug.join(format!("deps/cli-{}.long-type-1234567890.txt", h(21)));
    file(&note, 10, now, 9 * HOUR);
    let newer = Spec::test("app", "cli", 22).write(&debug, now, HOUR);
    let plan = plan_output(&debug, 1, None);
    let mut gone = hashes(&plan);
    gone.sort_unstable();
    assert_eq!(gone, [h(2), h(21)]);
    assert_eq!(plan.unknown.len(), 1, "{:?}", plan.unknown);
    assert_eq!(plan.needed, 1);
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(
        all_exist(&odd) && weird.exists() && all_exist(&newer),
        "{out:?}"
    );
    assert!(none_exist(&older) && none_exist(&[note]), "{out:?}");
    assert!(
        all_exist(&foo[0]) && none_exist(&foo[1]) && all_exist(&foo[2]),
        "{out:?}"
    );
}

#[test]
fn nested_examples_rank_with_their_outputs_and_release_old_dependencies() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let nested = |spec: Spec, age| spec.write_nested(&debug, now, age * HOUR);
    let mut old = vec![nested(Spec::lib("foo", 1), 5)];
    let mut fresh = vec![nested(Spec::lib("foo", 2), 4)];
    for (record, n) in [("example-demo", 10), ("test-example-demo", 20)] {
        let example = |n, dep| {
            let mut spec = Spec::new("app", record.into(), n).deps(&[dep]);
            spec.outputs.push("demo".into());
            spec
        };
        old.push(nested(example(n, 1), 3));
        fresh.push(nested(example(n + 1, 2), 2));
    }
    let copy = debug.join("examples/demo");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, "final").unwrap();
    let lines = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(old.iter().all(|p| !p.exists()), "{lines:?}");
    assert!(all_exist(&fresh));
    assert_eq!(fs::read_to_string(copy).unwrap(), "final");
}

#[test]
fn an_example_unit_is_kept_and_counted_and_keeps_what_it_was_built_on() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let foo: Vec<Vec<PathBuf>> = (1..=2)
        .map(|n| Spec::lib("foo", n).deps(&[u64::from(100 + n)]))
        .zip([5, 4])
        .map(|(s, age)| s.write(&debug, now, age * HOUR))
        .collect();
    // Builds of an example and a test build of it: a fingerprint each in this folder, their
    // output in examples/, which this does not read. Ranked, two of the three would go.
    let examples: Vec<Vec<PathBuf>> = [
        ("example-kanban_demo", 30, 10),
        ("example-kanban_demo", 31, 9),
        ("test-example-kanban_demo", 32, 8),
    ]
    .into_iter()
    .map(|(record, n, age)| {
        Spec::new("app", record.to_owned(), n)
            .deps(&[1])
            .write(&debug, now, age * HOUR)
    })
    .collect();
    let plan = plan_output(&debug, 1, None);
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    assert_eq!(plan.unknown.len(), 3, "{:?}", plan.unknown);
    assert!(plan.unknown.iter().all(|w| w.contains("is of an example")));
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(examples.iter().all(|u| all_exist(u)), "{out:?}");
    assert!(foo.iter().all(|u| all_exist(u)), "{out:?}");
}

#[test]
fn apply_turns_the_size_limit_off_at_the_start_and_keeps_what_the_run_wrote_at_its_end() {
    let now = SystemTime::now();
    let limits = Limits {
        max_age_hours: None,
        cap_bytes: Some(0),
        keep: Some(1),
    };
    let folder = || {
        let t = build_folder();
        let debug = t.path().join("debug");
        let units: Vec<Vec<PathBuf>> = (1..=3)
            .map(|n| {
                Spec::lib("foo", n)
                    .deps(&[u64::from(n)])
                    .write(&debug, now, n * HOUR)
            })
            .collect();
        let inc = debug.join("incremental/foo-1/s-1/dep-graph.bin");
        file(&inc, 100, now, HOUR);
        (t, units, inc)
    };
    let (t, units, inc) = folder();
    let out = apply_with(&[t.path().to_path_buf()], &limits, Phase::Start);
    assert!(inc.exists(), "{out:?}");
    assert!(all_exist(&units[0]) && none_exist(&units[1]) && none_exist(&units[2]));
    let (t, units, inc) = folder();
    let since = now - 150 * Duration::from_secs(60);
    let out = apply_with(&[t.path().to_path_buf()], &limits, Phase::End { since });
    assert!(!inc.exists(), "{out:?}");
    assert!(all_exist(&units[0]) && all_exist(&units[1]) && none_exist(&units[2]));
}

#[test]
fn every_unit_that_stored_a_hash_a_kept_unit_was_built_on_stays() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    // Two runs of one build script with byte-identical records store one hash, as cargo's runs
    // of crc32fast's script do; a third run is the newest.
    let r1 = Spec::script_run("serde", 31)
        .own(50)
        .write(&debug, now, 4 * HOUR);
    let r2 = Spec::script_run("serde", 32)
        .own(50)
        .write(&debug, now, 3 * HOUR);
    let r3 = Spec::script_run("serde", 33)
        .own(51)
        .write(&debug, now, HOUR);
    let lib = Spec::lib("serde", 41).deps(&[50]).write(&debug, now, HOUR);
    let plan = plan_output(&debug, 1, None);
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    assert_eq!(plan.needed, 2);
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    for kept in [&r1, &r2, &r3, &lib] {
        assert!(all_exist(kept), "{out:?}");
    }
}

#[test]
fn scan_error_prevents_legacy_retirement() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    Spec::doc("new", 1).write_nested(&p, now, HOUR);
    let old = Spec::script_run("old", 2).write(&p, now, 4 * HOUR);
    fs::write(p.join("deps"), b"not a directory").unwrap();
    let lines = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(
        lines.iter().any(|s| s.contains("deps is not a folder")),
        "{lines:?}"
    );
    assert!(all_exist(&old));
}

#[test]
fn no_migration_line_if_every_candidate_is_needed() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    Spec::lib("new", 1).deps(&[2]).write_nested(&p, now, HOUR);
    let old = Spec::lib("needed", 2).write(&p, now, 4 * HOUR);
    let lines = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(all_exist(&old));
    assert!(
        !lines.iter().any(|s| s.contains("old layout:")),
        "{lines:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_example_file_or_directory_keeps_the_legacy_unit() {
    for directory in [true, false] {
        let t = build_folder();
        let p = t.path().join("debug");
        let now = SystemTime::now();
        Spec::lib("new", 1).write_nested(&p, now, HOUR);
        let old = Spec::new("app", "example-demo".into(), 2).write(&p, now, 4 * HOUR);
        let outside = tempfile::tempdir().unwrap();
        let name = format!("demo-{}", h(2));
        let precious = outside.path().join(&name);
        file(&precious, 8, now, 3 * HOUR);
        let examples = p.join("examples");
        if directory {
            std::os::unix::fs::symlink(outside.path(), &examples).unwrap();
        } else {
            fs::create_dir(&examples).unwrap();
            std::os::unix::fs::symlink(&precious, examples.join(&name)).unwrap();
        }
        let lines = trim_folder(t.path(), &output_only(1), now, true, None);
        assert!(
            all_exist(&old) && precious.exists() && examples.join(name).exists(),
            "{lines:?}"
        );
    }
}

#[test]
fn only_matching_regular_legacy_example_outputs_retire_with_their_unit() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    Spec::lib("new", 1).write_nested(&p, now, 2 * HOUR);
    let mut old = Spec::new("app", "example-demo".into(), 2).write(&p, now, 4 * HOUR);
    let mut kept = Spec::new("app", "test-example-demo".into(), 3).write(&p, now, 4 * HOUR);
    let examples = p.join("examples");
    for name in [
        format!("demo-{}", h(2)),
        format!("libdemo-{}.rmeta", h(2)),
        format!("demo-{}.a.rcgu.o", h(2)),
    ] {
        let path = examples.join(name);
        file(&path, 4, now, 3 * HOUR);
        old.push(path);
    }
    for name in [
        "demo".into(),
        format!("demo-{}.d", h(3)),
        format!("other-{}", h(2)),
        format!("demo-{}", h(9)),
    ] {
        let path = examples.join(name);
        file(&path, 4, now, HOUR);
        kept.push(path);
    }
    let lines = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(none_exist(&old) && all_exist(&kept), "{lines:?}");
}

#[test]
fn confirmed_profile_retires_old_only_groups_and_counts_bytes_but_keeps_final_copies() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    let live = Spec::lib("live", 1).write_nested(&p, now, HOUR);
    let mut old = Spec::lib("gone", 2).write(&p, now, 4 * HOUR);
    let large = fs::File::options().write(true).open(&old[3]).unwrap();
    large.set_len(1 << 30).unwrap();
    large.set_modified(now - 4 * HOUR).unwrap();
    drop(large);
    old.extend(Spec::script_run("gen", 3).write(&p, now, 3 * HOUR));
    old.extend(Spec::new("app", "example-demo".into(), 4).write(&p, now, 2 * HOUR));
    let copies = [p.join("app"), p.join("examples/demo")];
    for path in &copies {
        file(path, 5, now, 2 * HOUR);
    }
    for (delete, verb) in [(false, "would remove"), (true, "removed")] {
        let lines = trim_folder(t.path(), &output_only(3), now, delete, None);
        assert!(
            lines.contains(&format!(
                "build output: debug: {verb} 3 older units, 1.0 GiB"
            )),
            "{lines:?}"
        );
        assert!(lines.contains(&format!(
            "build output: debug: {verb} old layout: 3 units, 1.0 GiB"
        )));
        assert!(if delete {
            none_exist(&old)
        } else {
            all_exist(&old)
        });
        assert!(live.exists() && all_exist(&copies));
    }
}

#[test]
fn legacy_write_after_oldest_complete_nested_unit_is_kept_and_counted() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    Spec::lib("one", 1).write_nested(&p, now, 4 * HOUR);
    Spec::lib("two", 2).write_nested(&p, now, HOUR);
    let late = Spec::lib("foo", 3).write(&p, now, 6 * HOUR);
    file(&late[3], 20, now, 2 * HOUR);
    let old = Spec::lib("foo", 4).write(&p, now, 5 * HOUR);
    let lines = trim_folder(t.path(), &output_only(3), now, true, None);
    assert!(
        lines.contains(
            &"build output: debug: kept 1 old-layout units written after the first new unit".into()
        ),
        "{lines:?}"
    );
    assert!(all_exist(&late) && none_exist(&old));
}

#[cfg(unix)]
#[test]
fn migration_protects_linked_ambiguous_needed_and_fresh_units() {
    let t = build_folder();
    let p = t.path().join("debug");
    let now = SystemTime::now();
    Spec::lib("new", 1).deps(&[2]).write_nested(&p, now, HOUR);
    let mut kept = Spec::lib("needed", 2).write(&p, now, 8 * HOUR);
    kept.extend(Spec::lib("fresh", 3).write(&p, now, 2 * HOUR));
    kept.extend(Spec::lib("linked", 4).write(&p, now, 7 * HOUR));
    let link = p.join(format!("deps/liblinked-{}.so", h(4)));
    std::os::unix::fs::symlink(&kept[0], &link).unwrap();
    kept.push(link);
    kept.extend(Spec::lib("ambiguous", 5).write(&p, now, 6 * HOUR));
    let other = p.join(format!("build/unrelated-{}/output", h(5)));
    file(&other, 3, now, 6 * HOUR);
    kept.push(other);
    let gone = Spec::lib("gone", 6).write(&p, now, 5 * HOUR);
    let lines = trim_folder(t.path(), &output_only(1), now, true, Some(now - 3 * HOUR));
    assert!(all_exist(&kept), "{lines:?}");
    assert!(none_exist(&gone));
}

#[test]
fn never_built_under_new_layout_keeps_legacy_ranking_even_with_new_host() {
    let t = build_folder();
    let now = SystemTime::now();
    Spec::lib("host", 1).write_nested(&t.path().join("debug"), now, HOUR);
    for name in [
        "release",
        "aarch64-apple-ios/debug",
        "llvm-cov-target/debug",
    ] {
        let p = t.path().join(name);
        let old = Spec::lib("foo", 2).write(&p, now, 4 * HOUR);
        let latest = Spec::lib("foo", 3).write(&p, now, 3 * HOUR);
        let partial = Spec::lib("other", 4).write_nested(&p, now, HOUR);
        fs::remove_file(partial.join("fingerprint/lib-other")).unwrap();
        trim_folder(t.path(), &output_only(3), now, true, None);
        assert!(all_exist(&old) && all_exist(&latest));
        trim_folder(t.path(), &output_only(1), now, true, None);
        assert!(none_exist(&old) && all_exist(&latest));
    }
}

#[test]
fn nested_ranking_keeps_the_latest_nested_unit_late_legacy_write_and_unreadable_record() {
    let t = build_folder();
    let profile = t.path().join("debug");
    let now = SystemTime::now();
    let fresh = Spec::lib("foo", 3).write(&profile, now, HOUR);
    let old = Spec::lib("foo", 1).write_nested(&profile, now, 48 * HOUR);
    let unreadable = Spec::lib("foo", 2).write_nested(&profile, now, 72 * HOUR);
    let latest = Spec::lib("foo", 4).write_nested(&profile, now, 24 * HOUR);
    fs::write(unreadable.join("fingerprint/lib-foo.json"), b"not json").unwrap();
    let lines = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(!old.exists(), "{lines:?}");
    assert!(all_exist(&fresh));
    assert!(latest.exists());
    assert!(unreadable.join("fingerprint/lib-foo.json").is_file());
    assert!(
        lines
            .iter()
            .any(|line| line.contains("kept 1 units of unknown shape")),
        "{lines:?}"
    );
}

#[test]
fn trim_skips_a_new_layout_profile_with_a_shared_cargo_lock() {
    for profile in ["debug", "aarch64-apple-ios/debug"] {
        for name in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
            let t = build_folder();
            let p = t.path().join(profile);
            fs::create_dir_all(&p).unwrap();
            let lock_path = p.join(name);
            let holder = fs::File::create(&lock_path).unwrap();
            holder.try_lock_shared().unwrap();
            let artifact = p.join("build/example/0123456789abcdef/out/example");
            for output_exists in [false, true] {
                if output_exists {
                    fs::create_dir_all(artifact.parent().unwrap()).unwrap();
                    fs::write(&artifact, b"live").unwrap();
                }
                let lines = trim_folder(t.path(), &output_only(1), SystemTime::now(), true, None);
                assert!(
                    lines
                        .iter()
                        .any(|s| s.contains("skipped") && s.contains(lock_path.to_str().unwrap())),
                    "{profile}/{name}, output={output_exists}: {lines:?}"
                );
                if output_exists {
                    assert_eq!(fs::read(&artifact).unwrap(), b"live");
                }
            }
        }
    }
}

#[test]
fn a_cross_build_keeps_the_host_units_it_was_built_on() {
    let t = build_folder();
    let host = t.path().join("debug");
    let cross = t.path().join("aarch64-apple-ios/debug");
    let now = SystemTime::now();
    // Three builds of a proc-macro in the host folder; the cross build's library was built on the
    // oldest.
    let pm: Vec<Vec<PathBuf>> = (1..=3)
        .map(|n| Spec::lib("derive", n).deps(&[u64::from(100 + n)]))
        .zip([5, 4, 3])
        .map(|(s, age)| s.write(&host, now, age * HOUR))
        .collect();
    let app = Spec::lib("app", 10).deps(&[1]).write(&cross, now, HOUR);
    // The host never looks into a cross build's folder: a host unit built on a hash only a
    // cross unit stored keeps nothing there.
    let x = Spec::lib("x", 20).deps(&[30]).write(&host, now, HOUR);
    let y_old = Spec::lib("y", 30).write(&cross, now, 6 * HOUR);
    let y_new = Spec::lib("y", 31).write(&cross, now, HOUR);
    let profiles = profile_dirs(t.path());
    assert_eq!(profiles, [cross.clone(), host.clone()]);
    let plans = plan_outputs(&profiles, 1, None);
    assert_eq!(hashes(&plans[0]), [h(30)]);
    assert_eq!(hashes(&plans[1]), [h(2)]);
    assert_eq!((plans[0].needed, plans[1].needed), (0, 1));
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(all_exist(&pm[0]) && all_exist(&pm[2]), "{out:?}");
    assert!(none_exist(&pm[1]) && none_exist(&y_old), "{out:?}");
    for kept in [&app, &x, &y_new] {
        assert!(all_exist(kept), "{out:?}");
    }
    let line = "build output: debug: kept 1 older units a unit that stays was built on";
    assert!(out.contains(&line.to_owned()), "{out:?}");
}

#[cfg(unix)]
#[test]
fn a_symlinked_profile_folder_is_never_followed() {
    let t = build_folder();
    let outside = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let mut theirs = Vec::new();
    for n in 1..=3 {
        let s = Spec::lib("foo", n).deps(&[u64::from(n)]);
        theirs.extend(s.write(&outside.path().join("debug"), now, n * HOUR));
    }
    // One level down, as `debug`, and two levels down, as a cross build's `<target>/debug`.
    std::os::unix::fs::symlink(outside.path().join("debug"), t.path().join("debug")).unwrap();
    fs::create_dir_all(t.path().join("aarch64-apple-ios")).unwrap();
    let deep = t.path().join("aarch64-apple-ios/debug");
    std::os::unix::fs::symlink(outside.path().join("debug"), &deep).unwrap();
    assert!(profile_dirs(t.path()).is_empty());
    let limits = Limits {
        max_age_hours: Some(1),
        cap_bytes: Some(0),
        keep: Some(1),
    };
    let out = trim_folder(t.path(), &limits, now + 200 * HOUR, true, None);
    assert!(all_exist(&theirs), "{out:?}");
    assert!(fs::symlink_metadata(&deep).is_ok());
    assert!(!outside.path().join("debug/.cargo-lock").exists());
}

#[cfg(unix)]
#[test]
fn a_symlinked_deps_entry_is_never_followed_or_removed() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let outside = tempfile::tempdir().unwrap();
    let precious = outside.path().join("precious.rlib");
    fs::write(&precious, b"keep").unwrap();
    let now = SystemTime::now();
    let units: Vec<Vec<PathBuf>> = (1..=3)
        .map(|n| {
            Spec::lib("foo", n)
                .deps(&[u64::from(n)])
                .write(&debug, now, (4 - n) * HOUR)
        })
        .collect();
    // The oldest unit's library is a symlink to a file outside the build folder.
    let link = debug.join(format!("deps/libfoo-{}.rlib", h(1)));
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&precious, &link).unwrap();
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(none_exist(&units[1]), "{out:?}");
    let rest: Vec<&PathBuf> = units[0].iter().filter(|p| **p != link).collect();
    assert!(
        rest.iter().all(|p| fs::symlink_metadata(p).is_err()),
        "{out:?}"
    );
    assert!(all_exist(&units[2]), "{out:?}");
    assert!(fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()));
    assert_eq!(fs::read(&precious).unwrap(), b"keep");
    let skipped = format!("warning: build output: skipped symlink {}", link.display());
    assert!(out.contains(&skipped), "{out:?}");
}

#[test]
fn builds_of_other_versions_features_targets_and_modes_never_compete() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let specs = [
        // Two versions of one package: their source paths differ.
        Spec::lib("hashbrown", 1).path(10),
        Spec::lib("hashbrown", 2).path(20),
        // Two feature sets of one package, and its build script.
        Spec::lib("serde", 3).features("[\"std\"]"),
        Spec::lib("serde", 4).features("[\"alloc\", \"std\"]"),
        Spec::build_script("serde", 5),
        // Two packages with a test file of the same name: one executable stem, two packages.
        Spec::test("hylla-cli", "cli", 6),
        Spec::test("hylla-mcp", "cli", 7),
        // A build and a check of one library: their profile records differ.
        Spec::lib("foo", 8),
        Spec::lib("foo", 9).profile(2),
    ];
    let mut all = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        let age = u32::try_from(i + 1).unwrap() * HOUR;
        all.extend(s.write(&debug, now, age));
    }
    let plan = plan_output(&debug, 1, None);
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    assert_eq!(plan.groups, specs.len());
    trim_folder(t.path(), &output_only(1), now, true, None);
    assert!(all_exist(&all));
}

#[test]
fn a_unit_a_kept_unit_was_built_on_stays() {
    // The hash a real gate unit stored, against the dependency hash its dependent recorded.
    assert_eq!(
        stored_hash("82b60fbef541074c\n"),
        Some(5_478_419_995_430_991_490)
    );
    assert_eq!(stored_hash("82b60fbef541074"), None);
    assert_eq!(stored_hash("zzb60fbef541074c"), None);
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    // Two compiled build scripts and three runs of them: each group's members differ only in
    // what they were built on, as the runs of one script for two feature sets do.
    let c1 = Spec::build_script("serde", 21).write(&debug, now, 3 * HOUR);
    let c2 = Spec::build_script("serde", 22).write(&debug, now, HOUR);
    let r1 = Spec::script_run("serde", 31)
        .deps(&[21])
        .write(&debug, now, 4 * HOUR);
    let r2 = Spec::script_run("serde", 32)
        .deps(&[22])
        .write(&debug, now, HOUR);
    let r3 = Spec::script_run("serde", 33)
        .deps(&[22])
        .write(&debug, now, 2 * HOUR);
    let l1 = Spec::lib("serde", 41)
        .features("[\"a\"]")
        .deps(&[31])
        .write(&debug, now, HOUR);
    let l2 = Spec::lib("serde", 42)
        .features("[\"b\"]")
        .deps(&[32])
        .write(&debug, now, HOUR);
    let plan = plan_output(&debug, 1, None);
    assert_eq!(hashes(&plan), [h(33)]);
    assert_eq!(plan.needed, 2);
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    for kept in [&c1, &c2, &r1, &r2, &l1, &l2] {
        assert!(all_exist(kept), "{out:?}");
    }
    assert!(none_exist(&r3), "{out:?}");
    let line = "build output: debug: kept 2 older units a unit that stays was built on";
    assert!(out.contains(&line.to_owned()), "{out:?}");
}

#[test]
fn a_unit_written_during_the_run_is_kept_at_its_end() {
    let t = build_folder();
    let debug = t.path().join("debug");
    let now = SystemTime::now();
    let units: Vec<Vec<PathBuf>> = (1..=4)
        .map(|n| {
            Spec::lib("foo", n)
                .deps(&[u64::from(n)])
                .write(&debug, now, n * HOUR)
        })
        .collect();
    assert_eq!(plan_output(&debug, 1, None).remove.len(), 3);
    let start = now - 150 * Duration::from_secs(60);
    let plan = plan_output(&debug, 1, Some(start));
    assert_eq!(hashes(&plan), [h(4), h(3)]);
    assert_eq!(plan.fresh, 1);
    let out = trim_folder(t.path(), &output_only(1), now, true, Some(start));
    assert!(all_exist(&units[0]) && all_exist(&units[1]), "{out:?}");
    assert!(none_exist(&units[2]) && none_exist(&units[3]), "{out:?}");
    let line = "build output: debug: kept 1 older units written during this run";
    assert!(out.contains(&line.to_owned()), "{out:?}");
}

#[cfg(unix)]
#[test]
fn a_folder_a_build_holds_is_skipped_with_a_line_and_nothing_goes() {
    let t = build_folder();
    let debug = t.path().join("debug");
    // Later than the folders the test makes, so the age prune sees them as unused.
    let now = SystemTime::now() + 200 * HOUR;
    let units: Vec<Vec<PathBuf>> = (1..=3)
        .map(|n| {
            Spec::lib("foo", n)
                .deps(&[u64::from(n)])
                .write(&debug, now, n * HOUR)
        })
        .collect();
    let inc = debug.join("incremental/foo-1/s-1/dep-graph.bin");
    file(&inc, 100, now, 100 * HOUR);
    let lock = debug.join(".cargo-lock");
    fs::write(&lock, b"").unwrap();
    let held = fs::File::open(&lock).unwrap();
    held.lock().unwrap();
    let limits = Limits {
        max_age_hours: Some(1),
        cap_bytes: Some(0),
        keep: Some(1),
    };
    let out = trim_folder(t.path(), &limits, now, true, None);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with(&format!("build trim: skipped {}", t.path().display())));
    assert!(out[0].contains("is locked"), "{out:?}");
    assert!(units.iter().all(|u| all_exist(u)) && inc.exists());
    drop(held);
    let out = trim_folder(t.path(), &limits, now, true, None);
    assert!(out[0].starts_with("build trim: "), "{out:?}");
    assert!(!inc.exists(), "{out:?}");
    assert!(all_exist(&units[0]));
    assert!(none_exist(&units[1]) && none_exist(&units[2]));
    // A lock file the folder lacked is made and held, so a build that would make it waits.
    assert!(debug.join(".cargo-build-lock").is_file());
}

#[test]
fn a_dry_run_removes_nothing_and_says_what_it_would_remove() {
    let t = build_folder();
    let debug = t.path().join("debug");
    // Later than the folders the test makes, so the age prune sees them as unused.
    let now = SystemTime::now() + 200 * HOUR;
    let units: Vec<Vec<PathBuf>> = (1..=5)
        .map(|n| {
            Spec::lib("foo", n)
                .deps(&[u64::from(n)])
                .write(&debug, now, n * HOUR)
        })
        .collect();
    let stale = debug.join("incremental/foo-1/s-1/dep-graph.bin");
    file(&stale, 100, now, 100 * HOUR);
    let big = debug.join("incremental/foo-2/s-1/dep-graph.bin");
    file(&big, 300, now, HOUR);
    // Rustc's lock file beside the session folder carries the variant's last use.
    file(&debug.join("incremental/foo-2/s-1.lock"), 0, now, HOUR);
    let limits = Limits {
        max_age_hours: Some(48),
        cap_bytes: Some(200),
        keep: Some(3),
    };
    let untouched = || units.iter().all(|u| all_exist(u)) && stale.exists() && big.exists();
    let locks = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"].map(|l| debug.join(l));
    let out = trim_folder(t.path(), &limits, now, false, None);
    assert!(untouched(), "{out:?}");
    // A dry run makes no lock file, and a folder with none is still trimmed dry.
    assert!(locks.iter().all(|l| !l.exists()), "{out:?}");
    assert_eq!(out[0], format!("build trim: {}", t.path().display()));
    let would = [
        "incremental state: would prune 1 folders unused for over 48 hours, 0.0 GiB",
        "build output: debug: would remove 2 older units, 0.0 GiB",
    ];
    for w in would {
        assert!(out.contains(&w.to_owned()), "{w}: {out:?}");
    }
    // The size limit leaves out the folder the age prune would remove, so counts no byte twice.
    let cap = out.iter().find(|l| l.contains("GiB limit")).unwrap();
    assert!(
        cap.contains("would remove 1 least recently used variants"),
        "{cap}"
    );
    // The command form is a dry run unless --delete is given; it takes no setting from the
    // environment here.
    let keep_three = output_only(3);
    run_with(&[t.path().display().to_string()], &keep_three).unwrap();
    assert!(untouched());
    let delete = [t.path().display().to_string(), "--delete".to_owned()];
    run_with(&delete, &keep_three).unwrap();
    assert!(none_exist(&units[4]) && none_exist(&units[3]));
    assert!(all_exist(&units[2]) && stale.exists());
    assert!(locks.iter().all(|l| l.is_file()));
}

#[test]
fn every_profile_folder_is_handled_on_its_own_and_a_nested_build_folder_is_not_one() {
    let t = build_folder();
    let now = SystemTime::now();
    let labels = ["debug", "release", "aarch64-apple-ios/debug"];
    let profiles = labels.map(|p| t.path().join(p));
    let lib = |n: u32| Spec::lib("foo", n).deps(&[u64::from(n)]);
    for profile in &profiles {
        for n in 1..=3 {
            lib(n).write(profile, now, n * HOUR);
        }
    }
    // A build folder of its own inside this one, as a test's nested cargo target is.
    let nested = t.path().join("protocol-test");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join(BUILD_FOLDER_MARK), "{}").unwrap();
    let mut inner = Vec::new();
    for n in 1..=3 {
        inner.extend(lib(n).write(&nested.join("debug"), now, n * HOUR));
    }
    let sorted = [&profiles[2], &profiles[0], &profiles[1]].map(PathBuf::clone);
    assert_eq!(profile_dirs(t.path()), sorted);
    let out = trim_folder(t.path(), &output_only(2), now, true, None);
    for (profile, label) in profiles.iter().zip(labels) {
        assert!(none_exist(&lib(3).paths(profile)), "{label}");
        assert!(all_exist(&lib(1).paths(profile)), "{label}");
        let line = format!("build output: {label}: removed 1 older units, 0.0 GiB");
        assert!(out.contains(&line), "{line}: {out:?}");
    }
    assert!(all_exist(&inner), "{out:?}");
}

#[test]
fn a_missing_folder_and_a_folder_cargo_never_built_in_are_one_line() {
    let t = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let gone = t.path().join("never-built");
    let out = trim_folder(&gone, &output_only(3), now, true, None);
    let line = format!(
        "build trim: {} is no folder (a symlink is refused); nothing to trim",
        gone.display()
    );
    assert_eq!(out, [line]);
    assert!(run_with(&[gone.display().to_string()], &output_only(3)).is_err());
    // A parent of build folders is none: it would pull every one below it into one trim.
    let child = t.path().join("hylla-build-a");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join(BUILD_FOLDER_MARK), "{}").unwrap();
    let mut units = Vec::new();
    for n in 1..=3 {
        let s = Spec::lib("foo", n).deps(&[u64::from(n)]);
        units.extend(s.write(&child.join("debug"), now, n * HOUR));
    }
    let out = trim_folder(t.path(), &output_only(1), now, true, None);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("holds no .rustc_info.json"), "{out:?}");
    let parent = [t.path().display().to_string(), "--delete".to_owned()];
    let err = run_with(&parent, &output_only(1)).unwrap_err().to_string();
    assert!(err.contains("no cargo build folder"), "{err}");
    assert!(all_exist(&units));
    let root = not_a_build_folder(Path::new("/")).unwrap();
    assert!(root.contains("root folder"), "{root}");
}

#[test]
fn settings_parse_like_the_others_and_the_gate_keeps_more_saved_state() {
    let s = |v: &str| Some(OsString::from(v));
    assert_eq!(keep_per_crate(None), (Some(3), None));
    assert_eq!(keep_per_crate(s("0").as_deref()), (None, None));
    assert_eq!(keep_per_crate(s(" 5 ").as_deref()), (Some(5), None));
    let (k, w) = keep_per_crate(s("x").as_deref());
    assert_eq!(k, Some(3));
    assert!(w.unwrap().contains(KEEP_ENV));
    const GIB: u64 = 1 << 30;
    let unset = |_: &str| None;
    let (lane, w) = limits_from(unset, false);
    assert!(w.is_empty());
    let want = Limits {
        max_age_hours: Some(48),
        cap_bytes: Some(15 * GIB),
        keep: Some(3),
    };
    assert_eq!(lane, want);
    assert_eq!(limits_from(unset, true).0.cap_bytes, Some(40 * GIB));
    // The saved-state size limit waits for a run's end; the other two apply at its start too.
    let start = Limits {
        cap_bytes: None,
        ..want.clone()
    };
    assert_eq!(lane.at(Phase::Start), start);
    let since = SystemTime::now();
    assert_eq!(lane.at(Phase::End { since }), want);
    let set = |name: &str| (name == incremental_cap::CAP_ENV).then(|| OsString::from("7"));
    assert_eq!(limits_from(set, true).0.cap_bytes, Some(7 * GIB));
    let a = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let t = PathBuf::from("/t");
    assert_eq!(parse_args(&a(&["/t"])).unwrap(), (t.clone(), false));
    assert_eq!(parse_args(&a(&["--delete", "/t"])).unwrap(), (t, true));
    for bad in [&[] as &[&str], &["/t", "/u"], &["/t", "--what"]] {
        assert!(parse_args(&a(bad)).is_err(), "{bad:?}");
    }
}

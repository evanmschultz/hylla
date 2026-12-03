//! The front-end files the Tauri suites run.
//!
//! Two Tauri tests start vitest on the app's own specs against the real commands they build:
//! `app/src-tauri`'s link contract runs the `desktop-link` project, `mobile/src-tauri`'s markup
//! contract the `phone-markup` project (`app/vite.config.ts`). A change to any file those specs
//! import, at any depth, changes what that Tauri suite tests. This walks the specs' static import
//! graph so the gate map routes such a file to its Tauri crate.
//!
//! The walk follows `import … from`, `export … from`, side-effect `import "…"` and `import("…")`
//! with a literal, resolving `@/` to `app/src/` and relative specifiers against the file. A bare
//! package name is outside the tree and is not followed. A specifier built at run time is not
//! seen; `the_walk_reaches_the_specs_deep_imports` holds the walk to files it must find.
//!
//! The same walk finds the real-app tier's harness: every file a real-app spec imports. With the
//! front-end files whose text calls native code ([`NATIVE_SIGNS`]), that is what the real-app
//! tier runs for a front-end change ([`real_app_reads`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::ci_job;

/// Each contract spec suffix (`app/vite.config.ts`'s project include) and the Tauri crate whose
/// suite runs those specs.
pub const CONTRACT_SPECS: &[(&str, &str)] = &[
    (".desktop-link.test.ts", "app/src-tauri/"),
    (".phone-markup.test.ts", "mobile/src-tauri/"),
];

/// The extensions an extension-less specifier may resolve to, in the bundler's order.
const EXTENSIONS: [&str; 6] = [".ts", ".tsx", ".mts", ".js", ".mjs", ".json"];

/// What vitest reads to run either contract project, beyond the specs' imports: the config that
/// declares the projects, the dependencies they run on (the lock and the manifest the config also
/// reads), and the TypeScript settings the transform takes. A change to one changes both Tauri
/// suites' result as surely as a change to a spec.
pub const CONTRACT_CONFIG: &[&str] = &[
    "app/vite.config.ts",
    "app/package.json",
    "app/pnpm-lock.yaml",
    "app/pnpm-workspace.yaml",
    "app/tsconfig.json",
];

/// Files a project's plugin swaps in for an import, so no specifier names them: each with the
/// crate whose contract project runs that plugin. `desktop-link` redirects `@tauri-apps/api/core`
/// to the phone's IPC shim (`mobileIpcRedirect` in `app/vite.config.ts`).
pub const CONTRACT_PLUGIN_SEEDS: &[(&str, &str)] =
    &[("app/src/mobile/ipc/core.ts", "app/src-tauri/")];

/// Every tracked file the contract specs import, transitively, the specs included, with the Tauri
/// crate directories whose suites run it; and [`CONTRACT_CONFIG`] for every such crate.
pub fn contract_reads(root: &Path) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let tracked: BTreeSet<String> = ci_job::git(root, &["ls-files"])?
        .context("`git ls-files` failed, so the contract specs cannot be found")?
        .lines()
        .map(str::to_owned)
        .collect();
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (suffix, crate_dir) in CONTRACT_SPECS {
        let specs: Vec<&String> = tracked
            .iter()
            .filter(|f| f.starts_with("app/src/") && f.ends_with(suffix))
            .collect();
        let mut seeds: BTreeSet<String> = specs.iter().map(|s| (*s).clone()).collect();
        seeds.extend(
            CONTRACT_PLUGIN_SEEDS
                .iter()
                .filter(|(_, d)| d == crate_dir)
                .map(|(f, _)| (*f).to_owned()),
        );
        for f in import_closure(root, &tracked, seeds)
            .into_iter()
            .chain(CONTRACT_CONFIG.iter().map(|f| (*f).to_owned()))
        {
            out.entry(f).or_default().insert((*crate_dir).to_owned());
        }
    }
    Ok(out)
}

/// `seeds` and every tracked file they import, at any depth.
fn import_closure(
    root: &Path,
    tracked: &BTreeSet<String>,
    seeds: BTreeSet<String>,
) -> BTreeSet<String> {
    let mut seen = seeds;
    let mut queue: VecDeque<String> = seen.iter().cloned().collect();
    while let Some(file) = queue.pop_front() {
        let Ok(src) = std::fs::read_to_string(root.join(&file)) else {
            continue;
        };
        for spec in specifiers(&src) {
            if let Some(hit) = resolve(&file, &spec, tracked)
                && seen.insert(hit.clone())
            {
                queue.push_back(hit);
            }
        }
    }
    seen
}

/// Text that marks a front-end file as reaching native code: a Tauri import or global, an import
/// of the app's own bridge module (`@/lib/native`, which wraps `invoke` and has no browser
/// branch), the runtime check that takes the Tauri branch, Tauri's window attributes (the drag
/// region), and the clipboard and drag-and-drop APIs the desktop's web view serves apart from a
/// browser. Plain
/// substrings, so an `import("@tauri-apps/…")` with a literal is seen; a specifier built at run
/// time is not.
pub const NATIVE_SIGNS: &[&str] = &[
    "@tauri-apps/",
    "@/lib/native",
    "__TAURI",
    "isTauriRuntime",
    "data-tauri-",
    "navigator.clipboard",
    "clipboardData",
    "ClipboardEvent",
    "dataTransfer",
    "DragEvent",
];

/// The front-end source the scan reads for [`NATIVE_SIGNS`].
pub const FRONT_END: &str = "app/src/";

/// The extensions of front-end code, which the scan reads.
pub const CODE_EXTENSIONS: &[&str] =
    &[".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// The real-app specs. Every file they import is part of their harness.
pub const REAL_APP_SPECS: &str = "app/tests/real-app/";

/// Whether the scan reads `path` for a native sign: front-end code, not a vitest spec.
pub fn scanned_for_signs(path: &str) -> bool {
    path.starts_with(FRONT_END)
        && !path.contains(".test.")
        && CODE_EXTENSIONS.iter().any(|e| path.ends_with(e))
}

/// Whether `src` holds a [`NATIVE_SIGNS`] entry.
pub fn calls_native(src: &str) -> bool {
    NATIVE_SIGNS.iter().any(|s| src.contains(s))
}

/// What the real-app tier runs for a front-end change: every tracked front-end code file whose
/// text calls native code, and every tracked file a real-app spec imports, at any depth, the
/// specs included.
pub fn real_app_reads(root: &Path) -> Result<BTreeSet<String>> {
    let tracked: BTreeSet<String> = ci_job::git(root, &["ls-files"])?
        .context("`git ls-files` failed, so the native front-end files cannot be found")?
        .lines()
        .map(str::to_owned)
        .collect();
    let mut out: BTreeSet<String> = tracked
        .iter()
        .filter(|f| scanned_for_signs(f))
        .filter(|f| std::fs::read_to_string(root.join(f)).is_ok_and(|src| calls_native(&src)))
        .cloned()
        .collect();
    let specs: BTreeSet<String> = tracked
        .iter()
        .filter(|f| f.starts_with(REAL_APP_SPECS))
        .cloned()
        .collect();
    out.extend(import_closure(root, &tracked, specs));
    Ok(out)
}

/// The front-end code files whose text at `rev` called native code, so a change that removes the
/// last call, or the file, still runs the real app. `Err` says why the base cannot be read.
pub fn native_at(root: &Path, rev: &str) -> std::result::Result<BTreeSet<String>, String> {
    let mut cmd = Command::new("git");
    cmd.args(["grep", "-l", "-I", "-F"]);
    for s in NATIVE_SIGNS {
        cmd.args(["-e", s]);
    }
    let out = cmd
        .args([rev, "--", FRONT_END])
        .current_dir(root)
        .output()
        .map_err(|e| format!("failed to spawn `git grep`: {e}"))?;
    // `git grep` exits 1 when nothing matches.
    match out.status.code() {
        Some(0) | Some(1) => {}
        _ => {
            return Err(format!(
                "`git grep` at {rev} exited with {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    let prefix = format!("{rev}:");
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .filter(|f| scanned_for_signs(f))
        .map(str::to_owned)
        .collect())
}

/// The other extensions under [`FRONT_END`]: styles, data and prose run no native call,
/// though their text may name one (the licence lists name every `@tauri-apps/` package).
pub const NOT_CODE_EXTENSIONS: &[&str] = &[".css", ".json", ".md"];

/// Files the contract walk must reach, each with the crate whose suite runs it: the specs, their
/// direct imports, an `@/` import a level down, and a JSON file outside `app/`.
const CONTRACT_CONTROLS: &[(&str, &str)] = &[
    (
        "app/src/lib/remote/desktopContract.desktop-link.test.ts",
        "app/src-tauri/",
    ),
    (
        "app/src/lib/remote/desktopContract.test-support.ts",
        "app/src-tauri/",
    ),
    ("app/src/lib/remote/rpcFrames.ts", "app/src-tauri/"),
    ("app/src/mobile/boardCache.ts", "app/src-tauri/"),
    (
        "mobile/src-tauri/defaults/phone-offline.json",
        "app/src-tauri/",
    ),
    (
        "app/src/features/kanban/markup/phoneMarkupContract.test-support.ts",
        "mobile/src-tauri/",
    ),
];

/// Files the native scan must find: the bridge, windows, drag and drop, the clipboard, and the
/// real-app harness.
const NATIVE_CONTROLS: &[&str] = &[
    "app/src/lib/hylla/transport.ts",
    "app/src/lib/hylla/client.ts",
    "app/src/lib/native.ts",
    "app/src/lib/fileDrop.ts",
    "app/src/modules/terminal/lib/terminalClipboard.ts",
    "app/src/features/kanban/CopyText.tsx",
    "app/src/components/WindowControls.tsx",
    "app/src/modules/settings/openSettingsWindow.ts",
    "app/src/modules/explorer/lib/useExplorerDnd.ts",
    // The title bar and the tabs: only the drag-region attribute marks them.
    "app/src/modules/header/Header.tsx",
    "app/src/modules/tabs/TabBar.tsx",
    // `isTauriRuntime()` takes the store plugin's branch here.
    "app/src/features/kanban/useBoardSort.ts",
    "app/src/modules/theme/ThemeProvider.tsx",
    // Only the import of the bridge module marks them.
    "app/src/modules/spaces/lib/useSpacesBoot.ts",
    "app/src/modules/source-control/useSourceControlPanel.ts",
    // The harness: the fakes that answer native commands, and a plain helper a spec imports.
    "app/src/modules/explorer/fsBoundary.test-support.ts",
    "app/src/features/attachments/attachmentBoundary.test-support.ts",
    "app/src/features/kanban/markup/desktopMarkup.test-support.ts",
    "app/src/modules/explorer/lib/searchMatch.ts",
    "app/tests/e2e/work-writes.ts",
    "app/tests/real-app/board.test.ts",
];

/// Files the native scan must leave out: native only through imports the scan does not follow,
/// a vitest spec, and data that only names a package.
const NOT_NATIVE_CONTROLS: &[&str] = &[
    "app/src/features/kanban/BoardColumns.tsx",
    "app/src/lib/hylla/transport.test.ts",
    "app/src/settings/licences.json",
];

/// What the scans above find wrong in the tree at `root`: a control the contract walk or the
/// native scan misses or wrongly finds, a front-end file that imports Tauri and is not in the
/// native scan, a front-end file of an extension named neither code nor not code, and a plugin
/// seed `app/vite.config.ts` no longer swaps in. `ci-job lint` asks it for every change that is
/// not prose, so a front-end change that breaks a scan is red in its own pull request: xtask's
/// tests do not run for a front-end change.
pub fn tree_problems(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    match contract_reads(root) {
        Ok(reads) => {
            for (file, dir) in CONTRACT_CONTROLS {
                if !reads.get(*file).is_some_and(|d| d.contains(*dir)) {
                    out.push(format!(
                        "the contract walk does not reach {file} for {dir}: {:?}",
                        reads.get(*file)
                    ));
                }
            }
            // Deeper than the specs' own imports: the walk is transitive.
            let deep = reads
                .keys()
                .filter(|f| f.starts_with("app/src/lib/"))
                .count();
            if deep <= 5 {
                out.push(format!(
                    "the contract walk reaches only {deep} app/src/lib files"
                ));
            }
            if let Some(d) = reads.get("app/src/App.tsx") {
                out.push(format!(
                    "the contract walk reaches app/src/App.tsx for {d:?}"
                ));
            }
            let both: BTreeSet<String> = CONTRACT_SPECS
                .iter()
                .map(|(_, d)| (*d).to_owned())
                .collect();
            for f in CONTRACT_CONFIG {
                if reads.get(*f) != Some(&both) {
                    out.push(format!(
                        "{f} reaches {:?}, not both Tauri crates",
                        reads.get(*f)
                    ));
                }
            }
            match std::fs::read_to_string(root.join("app/vite.config.ts")) {
                Ok(config) => {
                    for (f, dir) in CONTRACT_PLUGIN_SEEDS {
                        let rel = f.strip_prefix("app/").unwrap_or(f);
                        if !config.contains(&format!("\"{rel}\"")) {
                            out.push(format!("app/vite.config.ts no longer names {rel}"));
                        }
                        if !reads.get(*f).is_some_and(|d| d.contains(*dir)) {
                            out.push(format!("the plugin seed {f} does not reach {dir}"));
                        }
                    }
                }
                Err(e) => out.push(format!("app/vite.config.ts: {e}")),
            }
        }
        Err(e) => out.push(format!("the contract walk: {e:#}")),
    }
    match real_app_reads(root) {
        Ok(native) => {
            for f in NATIVE_CONTROLS {
                if !native.contains(*f) {
                    out.push(format!("{f} is not in the native scan"));
                }
            }
            for f in NOT_NATIVE_CONTROLS {
                if native.contains(*f) {
                    out.push(format!("{f} is in the native scan"));
                }
            }
            let found = native.iter().filter(|f| f.starts_with(FRONT_END)).count();
            if found < 100 {
                out.push(format!("only {found} front-end files found native"));
            }
            // The positive control: every front-end file `git grep` finds importing Tauri, apart
            // from vitest specs and the named non-code files, is in the scan. This filter does not
            // use the scan's own rules, so a wrong extension list or spec filter in the scan is
            // named here.
            match ci_job::git(root, &["grep", "-l", "-F", "@tauri-apps/", "--", FRONT_END]) {
                Ok(Some(grep)) => {
                    let imports: Vec<&str> = grep
                        .lines()
                        .filter(|f| {
                            !f.contains(".test.")
                                && !NOT_CODE_EXTENSIONS.iter().any(|e| f.ends_with(e))
                        })
                        .collect();
                    if imports.len() < 100 {
                        out.push(format!(
                            "only {} front-end files import Tauri",
                            imports.len()
                        ));
                    }
                    out.extend(
                        imports
                            .into_iter()
                            .filter(|f| !native.contains(*f))
                            .map(|f| format!("{f} imports Tauri and is not in the native scan")),
                    );
                }
                Ok(None) => out.push("`git grep` for Tauri imports failed".to_owned()),
                Err(e) => out.push(format!("`git grep` for Tauri imports: {e:#}")),
            }
        }
        Err(e) => out.push(format!("the native scan: {e:#}")),
    }
    // A new kind of front-end file must be named as code, which the scan reads, or as not code.
    match ci_job::git(root, &["ls-files", "--", FRONT_END]) {
        Ok(Some(files)) => out.extend(
            files
                .lines()
                .filter(|f| {
                    !CODE_EXTENSIONS
                        .iter()
                        .chain(NOT_CODE_EXTENSIONS)
                        .any(|e| f.ends_with(e))
                })
                .map(|f| {
                    format!("{f}: name its extension in CODE_EXTENSIONS or NOT_CODE_EXTENSIONS")
                }),
        ),
        Ok(None) => out.push("`git ls-files` of the front end failed".to_owned()),
        Err(e) => out.push(format!("`git ls-files` of the front end: {e:#}")),
    }
    out
}

/// The module specifiers `src` names statically.
fn specifiers(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let q = b[i];
        if q == b'"' || q == b'\'' {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && b[j] != q && b[j] != b'\n' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            let before = src[..i].trim_end();
            if before.ends_with("from") || before.ends_with("import") || before.ends_with("import(")
            {
                out.push(src[start..j.min(b.len())].to_owned());
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// The tracked file `spec`, imported from `from`, names; `None` for a package or a miss.
fn resolve(from: &str, spec: &str, tracked: &BTreeSet<String>) -> Option<String> {
    let spec = spec.split('?').next().unwrap_or(spec);
    let base: PathBuf = if let Some(rest) = spec.strip_prefix("@/") {
        Path::new("app/src").join(rest)
    } else if spec.starts_with("./") || spec.starts_with("../") {
        Path::new(from).parent()?.join(spec)
    } else {
        return None;
    };
    let norm = normalize(&base)?;
    let mut candidates = vec![norm.clone()];
    candidates.extend(EXTENSIONS.iter().map(|e| format!("{norm}{e}")));
    candidates.extend(EXTENSIONS.iter().map(|e| format!("{norm}/index{e}")));
    candidates.into_iter().find(|c| tracked.contains(c))
}

fn normalize(p: &Path) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop()?;
            }
            Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    #[test]
    fn specifiers_reads_every_static_form() {
        let src = "import a from \"./a\";\nimport { b } from '@/lib/b';\nexport * from \"../c\";\n\
                   import \"./side.css\";\nconst d = await import(\"./d\");\nconst s = \"from\";\n\
                   import type { E } from \"e-pkg\";\n";
        assert_eq!(
            specifiers(src),
            ["./a", "@/lib/b", "../c", "./side.css", "./d", "e-pkg"]
        );
    }

    /// The scans hold their controls on the real tree. `ci-job lint` asks the same question
    /// (`ci_job`'s `the_front_end_scans_hold_and_lint_asks_them`), so a front-end change that
    /// breaks a scan is red in its own pull request.
    #[test]
    fn the_tree_holds_the_scans_and_lint_asks_it() {
        assert_eq!(tree_problems(&root()), Vec::<String>::new());
    }

    /// The scans fail loudly on a tree that holds none of what they read.
    #[test]
    fn an_empty_tree_fails_every_scan() {
        let d = tempfile::tempdir().unwrap();
        let p = tree_problems(d.path());
        for scan in [
            "the contract walk: ",
            "the native scan: ",
            "`git ls-files` of the front end",
        ] {
            assert!(p.iter().any(|l| l.starts_with(scan)), "{scan}: {p:?}");
        }
    }

    /// The base side reads the text at a revision: here HEAD, against the scan of the tree.
    #[test]
    fn the_base_scan_reads_the_text_at_a_revision() {
        let root = root();
        let at = native_at(&root, "HEAD").unwrap();
        assert!(at.contains("app/src/lib/hylla/transport.ts"));
        assert!(at.contains("app/src/modules/header/Header.tsx"));
        assert!(!at.contains("app/src/features/kanban/BoardColumns.tsx"));
        assert!(!at.contains("app/src/settings/licences.json"));
        assert!(native_at(&root, "0000000000000000000000000000000000000000").is_err());
    }
}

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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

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
        let mut seen: BTreeSet<String> = specs.iter().map(|s| (*s).clone()).collect();
        seen.extend(
            CONTRACT_PLUGIN_SEEDS
                .iter()
                .filter(|(_, d)| d == crate_dir)
                .map(|(f, _)| (*f).to_owned()),
        );
        let mut queue: VecDeque<String> = seen.iter().cloned().collect();
        while let Some(file) = queue.pop_front() {
            let Ok(src) = std::fs::read_to_string(root.join(&file)) else {
                continue;
            };
            for spec in specifiers(&src) {
                if let Some(hit) = resolve(&file, &spec, &tracked)
                    && seen.insert(hit.clone())
                {
                    queue.push_back(hit);
                }
            }
        }
        for f in seen
            .into_iter()
            .chain(CONTRACT_CONFIG.iter().map(|f| (*f).to_owned()))
        {
            out.entry(f).or_default().insert((*crate_dir).to_owned());
        }
    }
    Ok(out)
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

    /// Positive controls: the walk reaches the specs, their direct imports, an `@/` import a level
    /// down, and a JSON file outside `app/`.
    #[test]
    fn the_walk_reaches_the_specs_deep_imports() {
        let reads = contract_reads(&root()).unwrap();
        let app = "app/src-tauri/";
        let mobile = "mobile/src-tauri/";
        for (file, dir) in [
            (
                "app/src/lib/remote/desktopContract.desktop-link.test.ts",
                app,
            ),
            ("app/src/lib/remote/desktopContract.test-support.ts", app),
            ("app/src/lib/remote/rpcFrames.ts", app),
            ("app/src/mobile/boardCache.ts", app),
            ("mobile/src-tauri/defaults/phone-offline.json", app),
            (
                "app/src/features/kanban/markup/phoneMarkupContract.test-support.ts",
                mobile,
            ),
        ] {
            assert!(
                reads.get(file).is_some_and(|d| d.contains(dir)),
                "{file} -> {dir}: {:?}",
                reads.get(file)
            );
        }
        // Deeper than the specs' own imports: the walk is transitive.
        let deep = reads
            .keys()
            .filter(|f| f.starts_with("app/src/lib/"))
            .count();
        assert!(deep > 5, "only {deep} app/src/lib files reached");
        assert!(
            !reads.contains_key("app/src/App.tsx"),
            "App.tsx: {:?}",
            reads.get("app/src/App.tsx")
        );
    }

    /// The config both contract projects run on reaches both crates, and each plugin seed is a
    /// file `app/vite.config.ts` still swaps in, so a renamed shim cannot leave a stale seed.
    #[test]
    fn the_contract_config_and_plugin_seeds_reach_their_crates() {
        let reads = contract_reads(&root()).unwrap();
        let both: BTreeSet<String> = CONTRACT_SPECS
            .iter()
            .map(|(_, d)| (*d).to_owned())
            .collect();
        for f in CONTRACT_CONFIG {
            assert_eq!(reads.get(*f), Some(&both), "{f}");
        }
        let config = std::fs::read_to_string(root().join("app/vite.config.ts")).unwrap();
        for (f, dir) in CONTRACT_PLUGIN_SEEDS {
            let rel = f.strip_prefix("app/").unwrap();
            assert!(
                config.contains(&format!("\"{rel}\"")),
                "vite.config.ts no longer names {rel}"
            );
            assert!(reads.get(*f).is_some_and(|d| d.contains(*dir)), "{f}");
        }
    }
}

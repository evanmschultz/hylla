//! The Kanban and Graph windows, locked against the capability files. Neither
//! side can see the other at compile time: `openFeature` builds a window whose
//! label and permissions are strings, and a missing grant surfaces only as a
//! runtime ACL toast in the shipped app.
//!
//! Two locks. The main window must hold the create permission on every desktop
//! platform. A feature window's page must reach no Tauri plugin API unless some
//! capability names that window: Tauri 2 lets a local page call app commands
//! with no capability while the app declares no app ACL manifest, but refuses
//! every plugin command, `core:*` included, to a window no capability names.
//!
//! LIMIT: the second lock proves a capability EXISTS for a window whose page
//! uses a plugin API, not that it grants the right permission for that API.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const CREATE: &str = "core:webview:allow-create-webview-window";
const DESKTOP: &[&str] = &["macOS", "windows", "linux"];

fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri sits inside app/")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Every string literal in `export type FeatureKind = …;`.
fn feature_labels() -> BTreeSet<String> {
    let src = read(&app_dir().join("src/modules/tabs/lib/useTabs.ts"));
    let decl = src
        .split("export type FeatureKind =")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .expect("useTabs.ts declares `export type FeatureKind = …;`");
    let labels: BTreeSet<String> = decl
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert!(
        !labels.is_empty(),
        "FeatureKind parsed to no labels: {decl}"
    );
    labels
}

struct Capability {
    file: String,
    windows: Vec<String>,
    platforms: Option<Vec<String>>,
    permissions: Vec<String>,
}

fn strings(v: &serde_json::Value, key: &str) -> Option<Vec<String>> {
    v.get(key).map(|a| {
        a.as_array()
            .unwrap_or_else(|| panic!("`{key}` is not an array"))
            .iter()
            .map(|s| match s {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Object(o) => o
                    .get("identifier")
                    .and_then(|i| i.as_str())
                    .unwrap_or_else(|| panic!("`{key}` entry without identifier: {s}"))
                    .to_owned(),
                other => panic!("`{key}` entry is neither string nor object: {other}"),
            })
            .collect()
    })
}

fn capabilities() -> Vec<Capability> {
    let dir = app_dir().join("src-tauri/capabilities");
    let mut caps: Vec<Capability> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| e.expect("a dir entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let v: serde_json::Value = serde_json::from_str(&read(&p))
                .unwrap_or_else(|e| panic!("parse {}: {e}", p.display()));
            let file = p
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            Capability {
                windows: strings(&v, "windows").unwrap_or_default(),
                platforms: strings(&v, "platforms"),
                permissions: strings(&v, "permissions")
                    .unwrap_or_else(|| panic!("{file} has no permissions")),
                file,
            }
        })
        .collect();
    assert!(!caps.is_empty(), "no capability files in {}", dir.display());
    caps.sort_by(|a, b| a.file.cmp(&b.file));
    caps
}

fn names_window(cap: &Capability, label: &str) -> bool {
    cap.windows.iter().any(|w| w == label || w == "*")
}

fn on_platform(cap: &Capability, platform: &str) -> bool {
    cap.platforms
        .as_ref()
        .is_none_or(|ps| ps.iter().any(|p| p == platform))
}

#[test]
fn open_feature_builds_a_window_labelled_by_feature_kind() {
    let src = read(&app_dir().join("src/modules/tabs/lib/openFeature.ts"));
    assert!(
        src.contains("new WebviewWindow(kind,"),
        "openFeature no longer labels its window by FeatureKind; re-derive which labels this lock covers"
    );
}

#[test]
fn main_window_may_create_every_feature_window_on_every_desktop_platform() {
    let caps = capabilities();
    let missing: Vec<&str> = DESKTOP
        .iter()
        .copied()
        .filter(|platform| {
            !caps.iter().any(|c| {
                names_window(c, "main")
                    && on_platform(c, platform)
                    && c.permissions.iter().any(|p| p == CREATE)
            })
        })
        .collect();
    assert!(
        missing.is_empty(),
        "main cannot open {:?}: no capability grants `{CREATE}` to window `main` on {missing:?}",
        feature_labels()
    );
}

/// Every module a page entry reaches through static and dynamic imports,
/// resolved relative or through the `@/` alias. Bare specifiers are returned
/// unresolved.
fn import_closure(entry: &Path) -> (BTreeSet<PathBuf>, BTreeSet<String>) {
    let src_root = app_dir().join("src");
    let mut seen = BTreeSet::new();
    let mut packages = BTreeSet::new();
    let mut todo = vec![entry.to_path_buf()];
    while let Some(file) = todo.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let text = read(&file);
        for spec in specifiers(&text) {
            let base = if let Some(rest) = spec.strip_prefix("@/") {
                src_root.join(rest)
            } else if spec.starts_with('.') {
                file.parent().expect("a parent").join(&spec)
            } else {
                packages.insert(spec);
                continue;
            };
            if let Some(found) = resolve(&base) {
                todo.push(found);
            }
        }
    }
    (seen, packages)
}

fn specifiers(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for marker in ["from \"", "import \"", "import(\""] {
        for part in text.split(marker).skip(1) {
            if let Some(end) = part.find('"') {
                out.push(part[..end].to_owned());
            }
        }
    }
    out
}

fn resolve(base: &Path) -> Option<PathBuf> {
    let s = base.to_string_lossy();
    if s.ends_with(".css") || s.ends_with(".svg") || s.ends_with(".png") {
        return None;
    }
    let candidates = [
        base.to_path_buf(),
        PathBuf::from(format!("{s}.ts")),
        PathBuf::from(format!("{s}.tsx")),
        base.join("index.ts"),
        base.join("index.tsx"),
    ];
    let found = candidates.into_iter().find(|p| p.is_file());
    assert!(found.is_some(), "import `{s}` resolves to no file");
    found
}

#[test]
fn a_feature_window_reaching_a_plugin_api_is_named_by_a_capability() {
    let caps = capabilities();
    let mut failures = Vec::new();
    for label in feature_labels() {
        let entry = app_dir().join(format!("src/features/{label}/main.tsx"));
        let (files, packages) = import_closure(&entry);
        assert!(
            files.len() > 1,
            "{label}: the import walk found nothing past {}",
            entry.display()
        );
        let mut plugin_uses: Vec<String> = packages
            .into_iter()
            .filter(|p| p.starts_with("@tauri-apps/") && p != "@tauri-apps/api/core")
            .collect();
        for f in &files {
            if read(f).contains("\"plugin:") {
                plugin_uses.push(format!("plugin: route in {}", f.display()));
            }
        }
        let named = caps.iter().any(|c| names_window(c, &label));
        if !plugin_uses.is_empty() && !named {
            failures.push(format!(
                "`{label}` window reaches {plugin_uses:?} but no capability names it"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

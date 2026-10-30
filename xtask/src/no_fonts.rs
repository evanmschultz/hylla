//! Fresh desktop and mobile output is the shipping authority. Source/public checks catch
//! accidental font assets early; manifest checks reject declared font-purpose dependencies.
//! This is not a decoder for arbitrary compressed, encrypted or runtime-generated payloads.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

pub fn check(root: &Path) -> Result<()> {
    let app = root.join("app");
    scan(&app.join("src"))?;
    if app.join("public").exists() {
        scan(&app.join("public"))?;
    }
    for frontend in ["app", "mobile"] {
        let path = root.join(frontend).join("package.json");
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)
            .with_context(|| format!("read frontend manifest {}", path.display()))?;
        check_manifest(&manifest).with_context(|| path.display().to_string())?;
    }
    println!("no-fonts: source, public and declared dependencies checked");
    Ok(())
}

// This list declares package families whose purpose is to supply fonts, not text renderers.
const FONT_PACKAGE_PREFIXES: &[&str] = &[
    "@fontsource",
    "@font-face/",
    "typeface-",
    "@expo-google-fonts/",
];
const FONT_PACKAGES: &[&str] = &[
    "font-awesome",
    "@fortawesome/fontawesome-free",
    "material-icons",
    "material-design-icons",
    "bootstrap-icons",
];

fn check_manifest(manifest: &serde_json::Value) -> Result<()> {
    for section in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        if let Some(deps) = manifest.get(section).and_then(|value| value.as_object()) {
            for name in deps.keys() {
                anyhow::ensure!(
                    !FONT_PACKAGES.contains(&name.as_str())
                        && !FONT_PACKAGE_PREFIXES
                            .iter()
                            .any(|prefix| name.starts_with(prefix)),
                    "no-fonts: declared font-purpose dependency {name} in {section}"
                );
            }
        }
    }
    Ok(())
}

/// Both outputs are required: a missing build is never a successful asset check.
pub fn built(root: &Path) -> Result<()> {
    for dir in ["app/dist", "app/dist-mobile"] {
        let path = root.join(dir);
        anyhow::ensure!(path.is_dir(), "no-fonts requires fresh build output: {dir}");
        scan_files(&path, None, true)?;
        let pdf_chunk = pdf_runtime_chunk(&path)?;
        scan_with_runtime(&path, Some(&pdf_chunk))?;
    }
    println!("no-fonts: desktop and mobile build assets checked");
    Ok(())
}

/// Vite records the resolved facade source of each dynamic entry, including pnpm paths.
fn pdf_runtime_chunk(output: &Path) -> Result<PathBuf> {
    let manifest_path = output.join(".vite/manifest.json");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).with_context(|| {
            format!(
                "no-fonts requires build manifest {}",
                manifest_path.display()
            )
        })?)?;
    let entries = manifest
        .as_object()
        .context("no-fonts: build manifest must be an object")?;
    let mut candidates = Vec::new();
    for (source, entry) in entries {
        let identity = source.replace('\\', "/");
        if !(identity == "node_modules/pdfjs-dist/build/pdf.mjs"
            || identity.ends_with("/node_modules/pdfjs-dist/build/pdf.mjs"))
        {
            continue;
        }
        anyhow::ensure!(
            identity.starts_with("node_modules/") && safe_relative(&identity),
            "no-fonts: unsafe pdf.js source identity {source}"
        );
        anyhow::ensure!(
            entry.get("src").and_then(|v| v.as_str()) == Some(source.as_str())
                && entry.get("isDynamicEntry").and_then(|v| v.as_bool()) == Some(true),
            "no-fonts: pdf.js manifest entry lacks resolved dynamic source identity"
        );
        let file = entry
            .get("file")
            .and_then(|v| v.as_str())
            .context("no-fonts: pdf.js manifest entry lacks emitted file")?;
        anyhow::ensure!(
            safe_relative(file) && file.ends_with(".js"),
            "no-fonts: unsafe pdf.js emitted chunk {file}"
        );
        let chunk = std::fs::canonicalize(output.join(file))?;
        anyhow::ensure!(
            chunk.starts_with(std::fs::canonicalize(output)?) && chunk.is_file(),
            "no-fonts: pdf.js emitted chunk escapes output or is not a file"
        );
        candidates.push(chunk);
    }
    anyhow::ensure!(
        candidates.len() == 1,
        "no-fonts: expected exactly one resolved pdf.js runtime chunk, found {}",
        candidates.len()
    );
    Ok(candidates.remove(0))
}

fn safe_relative(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && !value.contains(':')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(value)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn scan(root: &Path) -> Result<()> {
    scan_with_runtime(root, None)
}

fn scan_with_runtime(root: &Path, pdf_chunk: Option<&Path>) -> Result<()> {
    scan_files(root, pdf_chunk, false)
}

fn scan_files(root: &Path, pdf_chunk: Option<&Path>, assets_only: bool) -> Result<()> {
    let root_canonical = std::fs::canonicalize(root)?;
    let mut pending = vec![root.to_path_buf()];
    let mut seen = BTreeSet::new();
    while let Some(path) = pending.pop() {
        let canonical = std::fs::canonicalize(&path)
            .with_context(|| format!("read font-check path {}", path.display()))?;
        anyhow::ensure!(
            canonical.starts_with(&root_canonical),
            "no-fonts: scanned path escapes root: {}",
            path.display()
        );
        if !seen.insert(canonical.clone()) {
            continue;
        }
        if canonical.is_dir() {
            for entry in std::fs::read_dir(&canonical)? {
                let entry = entry?;
                pending.push(entry.path());
            }
        } else {
            let bytes = std::fs::read(&canonical)?;
            if let Some(reason) = font_reason(&path, &bytes, pdf_chunk == Some(canonical.as_path()))
                && (!assets_only
                    || matches!(reason, "font asset extension" | "font binary signature"))
            {
                bail!("no-fonts: {reason}: {}", path.display());
            }
        }
    }
    Ok(())
}

fn font_reason(path: &Path, bytes: &[u8], pdf_runtime: bool) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "ttc"
            | "otc"
            | "eot"
            | "pfa"
            | "pfb"
            | "pfm"
            | "afm"
            | "bdf"
            | "pcf"
            | "fon"
            | "fnt"
            | "dfont"
            | "sfd"
    ) {
        return Some("font asset extension");
    }
    if [
        b"wOFF".as_slice(),
        b"wOF2",
        b"OTTO",
        b"ttcf",
        b"\0\x01\0\0",
        b"typ1",
    ]
    .iter()
    .any(|magic| bytes.starts_with(magic))
    {
        return Some("font binary signature");
    }
    // Text formats can carry inline or remote fonts without any standalone font file.
    // Restrict this to shipped text and styles: tests and licence prose may name font APIs.
    if matches!(ext.as_str(), "css" | "html" | "svg" | "js" | "mjs" | "cjs") {
        let text = String::from_utf8_lossy(bytes);
        // Only the resolved runtime chunk may encode document-provided font bytes.
        // Keep literals and all other MIME markers visible to the rejection below.
        let text = if pdf_runtime {
            without_runtime_font_template(&text)
        } else {
            text.into_owned()
        };
        let text = text.to_ascii_lowercase();
        if matches!(ext.as_str(), "css" | "html" | "svg") && text.contains("@font-face") {
            return Some("font-face declaration");
        }
        if text.contains("data:font/")
            || text.contains("data:application/font-")
            || text.contains("data:application/x-font-")
            || text.contains("data:application/vnd.ms-fontobject")
        {
            return Some("embedded font MIME type");
        }
        if ext == "svg" && (text.contains("<font ") || text.contains("<font>")) {
            return Some("SVG font definition");
        }
    }
    None
}

fn without_runtime_font_template(text: &str) -> String {
    const PREFIX: &str = "`url(data:font/opentype;base64,${btoa(";
    const SUFFIX: &str = ")});`";
    let mut remaining = text;
    let mut checked = String::new();
    while let Some(start) = remaining.find(PREFIX) {
        checked.push_str(&remaining[..start]);
        let after = &remaining[start + PREFIX.len()..];
        let len = after
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'$')
            .count();
        let identifier = &after[..len];
        if !identifier.is_empty()
            && !identifier.as_bytes()[0].is_ascii_digit()
            && after[len..].starts_with(SUFFIX)
        {
            remaining = &after[len + SUFFIX.len()..];
        } else {
            checked.push_str(PREFIX);
            remaining = after;
        }
    }
    checked.push_str(remaining);
    checked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &str, content: &[u8], rejected: bool) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, content).unwrap();
        assert_eq!(scan(tmp.path()).is_err(), rejected, "{path}");
    }

    #[test]
    fn font_extensions_and_renamed_binaries_fail() {
        for ext in [
            "woff", "woff2", "ttf", "otf", "ttc", "otc", "eot", "pfa", "pfb", "pfm", "afm", "bdf",
            "pcf", "fon", "fnt", "dfont", "sfd", "WOFF2",
        ] {
            fixture(&format!("assets/arbitrary.{ext}"), b"fixture", true);
        }
        for magic in [
            b"wOFF".as_slice(),
            b"wOF2",
            b"OTTO",
            b"ttcf",
            b"\0\x01\0\0",
            b"typ1",
        ] {
            fixture("assets/renamed.bin", magic, true);
        }
        fixture("assets/icon.svg", b"<svg><path d='M0 0'/></svg>", false);
        fixture("assets/image.bin", b"\x89PNG\r\n", false);
    }

    #[test]
    fn inline_remote_and_svg_fonts_fail_but_system_stacks_pass() {
        for (path, bytes) in [
            (
                "style.css",
                "@FONT-FACE { src: url(https://example.invalid/type); }",
            ),
            ("bundle.js", "const a='data:font/woff2;base64,AA';"),
            ("index.html", "<style>@font-face{src:url(a)}</style>"),
            ("type.svg", "<svg><font id='custom'></font></svg>"),
        ] {
            fixture(path, bytes.as_bytes(), true);
        }
        fixture("system.css", b"body{font-family:system-ui,-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif} code{font-family:ui-monospace,monospace}", false);
        fixture("font-named.js", b"const fontFamily = 'system-ui';", false);
    }

    #[test]
    fn declared_font_dependencies_fail_without_reading_installs() {
        for section in [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ] {
            for name in [
                "@fontsource/inter",
                "@fontsource-variable/inter",
                "typeface-roboto",
                "font-awesome",
                "@fortawesome/fontawesome-free",
            ] {
                let manifest = serde_json::json!({(section): {(name): "1.0.0"}});
                assert!(check_manifest(&manifest).is_err(), "{section}: {name}");
            }
        }
        let manifest = serde_json::json!({"dependencies": {
            "font-tools": "1.0.0", "@example/font-parser": "1.0.0",
            "katex": "1.0.0", "pdfjs-dist": "1.0.0"
        }});
        assert!(check_manifest(&manifest).is_ok());
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("app/src")).unwrap();
        std::fs::create_dir_all(tmp.path().join("mobile")).unwrap();
        for frontend in ["app", "mobile"] {
            std::fs::write(
                tmp.path().join(frontend).join("package.json"),
                manifest.to_string(),
            )
            .unwrap();
        }
        assert!(check(tmp.path()).is_ok());
        for frontend in ["app", "mobile"] {
            let path = tmp.path().join(frontend).join("package.json");
            std::fs::write(&path, r#"{"dependencies":{"@fontsource/inter":"1.0.0"}}"#).unwrap();
            assert!(check(tmp.path()).is_err(), "{frontend}");
            std::fs::write(path, manifest.to_string()).unwrap();
        }
    }

    const PDF_SOURCE: &str =
        "node_modules/.pnpm/pdfjs-dist@6.3.289/node_modules/pdfjs-dist/build/pdf.mjs";
    const PDF_CHUNK: &str = "assets/pdf-changedHash.js";
    const TEMPLATE: &str = "const src=`url(data:font/opentype;base64,${btoa(documentBytes)});`;";

    fn build_fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        for output in ["app/dist", "app/dist-mobile"] {
            let dir = tmp.path().join(output);
            std::fs::create_dir_all(dir.join("assets")).unwrap();
            std::fs::create_dir_all(dir.join(".vite")).unwrap();
            std::fs::write(dir.join(PDF_CHUNK), TEMPLATE).unwrap();
            write_manifest(&dir, PDF_SOURCE, PDF_CHUNK);
        }
        tmp
    }

    fn write_manifest(dir: &Path, source: &str, file: &str) {
        let manifest = serde_json::json!({(source): {
            "src": source, "file": file, "isDynamicEntry": true
        }});
        std::fs::write(dir.join(".vite/manifest.json"), manifest.to_string()).unwrap();
    }

    #[test]
    fn source_identity_not_chunk_name_allows_changed_runtime_identifier() {
        let tmp = build_fixture();
        assert!(built(tmp.path()).is_ok());
        for name in ["pdf.min.mjs", "pdf-changedHash.js", "other.js"] {
            fixture(name, TEMPLATE.as_bytes(), true);
        }
        for identifier in ["l", "documentBytes", "_bytes$2"] {
            let tmp = build_fixture();
            for output in ["app/dist", "app/dist-mobile"] {
                std::fs::write(
                    tmp.path().join(output).join(PDF_CHUNK),
                    TEMPLATE.replace("documentBytes", identifier),
                )
                .unwrap();
            }
            assert!(built(tmp.path()).is_ok(), "{identifier}");
        }
    }

    #[test]
    fn runtime_exception_does_not_allow_literals_or_other_chunks() {
        for output in ["app/dist", "app/dist-mobile"] {
            for (file, content) in [
                ("assets/forged.js", TEMPLATE.to_string()),
                ("assets/pdf.min.mjs", TEMPLATE.to_string()),
                (
                    PDF_CHUNK,
                    "const src=`url(data:font/opentype;base64,T1RUTw==);`;".to_string(),
                ),
                (
                    PDF_CHUNK,
                    format!("{TEMPLATE} const payload='data:font/woff2;base64,AA';"),
                ),
                (PDF_CHUNK, TEMPLATE.replace("documentBytes", "'literal'")),
                (PDF_CHUNK, TEMPLATE.replace("documentBytes", "bytes.value")),
                (PDF_CHUNK, TEMPLATE.replace("documentBytes", "123")),
            ] {
                let tmp = build_fixture();
                std::fs::write(tmp.path().join(output).join(file), content).unwrap();
                assert!(built(tmp.path()).is_err(), "{output}: {file}");
            }
            // A declaration redirected to an innocent chunk cannot exempt the real one.
            let tmp = build_fixture();
            let dir = tmp.path().join(output);
            std::fs::write(dir.join("assets/forged.js"), "export {};").unwrap();
            write_manifest(&dir, PDF_SOURCE, "assets/forged.js");
            assert!(built(tmp.path()).is_err(), "{output}: forged declaration");
        }
    }

    #[test]
    fn missing_ambiguous_or_unsafe_provenance_fails() {
        for output in ["app/dist", "app/dist-mobile"] {
            for manifest in [
                serde_json::json!({}),
                serde_json::json!([]),
                serde_json::json!({(PDF_SOURCE): {"src": PDF_SOURCE, "file": PDF_CHUNK}}),
                serde_json::json!({(PDF_SOURCE): {"src": "forged", "file": PDF_CHUNK, "isDynamicEntry": true}}),
                serde_json::json!({(PDF_SOURCE): {"src": PDF_SOURCE, "file": "../outside.js", "isDynamicEntry": true}}),
                serde_json::json!({(PDF_SOURCE): {"src": PDF_SOURCE, "file": "/absolute.js", "isDynamicEntry": true}}),
                serde_json::json!({(PDF_SOURCE): {"src": PDF_SOURCE, "file": "assets/missing.js", "isDynamicEntry": true}}),
                serde_json::json!({
                    (PDF_SOURCE): {"src": PDF_SOURCE, "file": PDF_CHUNK, "isDynamicEntry": true},
                    "node_modules/pdfjs-dist/build/pdf.mjs": {"src": "node_modules/pdfjs-dist/build/pdf.mjs", "file": PDF_CHUNK, "isDynamicEntry": true}
                }),
            ] {
                let tmp = build_fixture();
                std::fs::write(
                    tmp.path().join(output).join(".vite/manifest.json"),
                    manifest.to_string(),
                )
                .unwrap();
                assert!(built(tmp.path()).is_err(), "{output}: {manifest}");
            }
            let tmp = build_fixture();
            std::fs::remove_file(tmp.path().join(output).join(".vite/manifest.json")).unwrap();
            assert!(built(tmp.path()).is_err(), "{output}: absent manifest");
        }
    }

    #[cfg(unix)]
    #[test]
    fn provenance_and_scanning_refuse_symlink_escape() {
        for output in ["app/dist", "app/dist-mobile"] {
            let tmp = build_fixture();
            let outside = tmp.path().join("outside.js");
            std::fs::write(&outside, TEMPLATE).unwrap();
            let dir = tmp.path().join(output);
            std::os::unix::fs::symlink(&outside, dir.join("assets/escaped.js")).unwrap();
            write_manifest(&dir, PDF_SOURCE, "assets/escaped.js");
            assert!(built(tmp.path()).is_err(), "{output}: declared symlink");
            write_manifest(&dir, PDF_SOURCE, PDF_CHUNK);
            assert!(built(tmp.path()).is_err(), "{output}: undeclared symlink");
        }
    }

    #[test]
    fn both_shipped_outputs_are_mandatory_and_checked() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(built(tmp.path()).is_err());
        std::fs::create_dir_all(tmp.path().join("app/dist")).unwrap();
        assert!(built(tmp.path()).is_err());
        std::fs::create_dir_all(tmp.path().join("app/dist-mobile")).unwrap();
        assert!(built(tmp.path()).is_err());
        let complete = build_fixture();
        assert!(built(complete.path()).is_ok());
        for output in ["app/dist", "app/dist-mobile"] {
            for (file, bytes) in [
                ("standard_fonts/Foxit.pfb", b"font".as_slice()),
                ("assets/renamed.bin", b"OTTO"),
                (
                    "assets/bundle.js",
                    b"const f='data:font/woff2;base64,d09GMg==';",
                ),
            ] {
                let tmp = build_fixture();
                let file = tmp.path().join(output).join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, bytes).unwrap();
                assert!(built(tmp.path()).is_err(), "{output}");
            }
        }
    }
}

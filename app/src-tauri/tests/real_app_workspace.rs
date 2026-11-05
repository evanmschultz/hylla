//! Native opt-in tests must bracket their whole body, not each app launch.

mod real_app;

fn missing_guards(source: &str) -> Vec<String> {
    let mut ignored = false;
    let mut waiting = None;
    let mut missing = Vec::new();
    let mut statement = String::new();
    for line in source.lines().map(str::trim) {
        if line.starts_with("#[ignore") {
            ignored = true;
        }
        if ignored && (line.starts_with("async fn ") || line.starts_with("fn ")) {
            let name = line
                .trim_start_matches("async ")
                .strip_prefix("fn ")
                .expect("function")
                .split('(')
                .next()
                .expect("function name")
                .to_owned();
            if !line.ends_with('{') {
                missing.push(format!("{name}: cannot locate the native test body"));
            } else {
                waiting = Some(name);
            }
            ignored = false;
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if waiting.is_some() {
            statement.push_str(line);
            if !line.contains(';') && line != "}" {
                continue;
            }
            let name = waiting.take().expect("native test name");
            let expected = format!("let _workspace = real_app::WorkspaceGuard::begin({name:?});");
            let compact = |text: &str| {
                text.chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .replace(",)", ")")
            };
            if compact(&statement) != compact(&expected) {
                missing.push(format!("{name}: first statement must be {expected}"));
            }
            statement.clear();
        }
    }
    if let Some(name) = waiting {
        missing.push(format!("{name}: native test body has no guard"));
    }
    missing
}

#[test]
fn native_opt_in_test_bodies_begin_with_the_named_workspace_guard() {
    let tests = real_app::manifest_dir().join("tests");
    let mut checked = 0;
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(tests).expect("test sources") {
        let path = entry.expect("test entry").path();
        let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !file.starts_with("real_app_") || !file.ends_with(".rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("real-app test source");
        checked += source
            .lines()
            .filter(|line| line.trim().starts_with("#[ignore"))
            .count();
        missing.extend(
            missing_guards(&source)
                .into_iter()
                .map(|why| format!("{file}: {why}")),
        );
    }
    assert!(checked > 0, "no native opt-in tests were checked");
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn the_entry_check_rejects_missing_late_or_misnamed_guards() {
    let prefix = "#[tokio::test]\n#[ignore = \"native\"]\nasync fn native_test() {\n";
    let guard = "let _workspace = real_app::WorkspaceGuard::begin(\"native_test\");";
    assert!(missing_guards(&format!("{prefix}{guard}\n}}\n")).is_empty());
    for body in [
        "}",
        "let app = launch();",
        "let _workspace = real_app::WorkspaceGuard::begin(\"another_test\");",
    ] {
        assert!(!missing_guards(&format!("{prefix}{body}\n{guard}\n}}\n")).is_empty());
    }
    assert!(missing_guards("#[test]\nfn pure_unit_test() {\nassert!(true);\n}").is_empty());
}

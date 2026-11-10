use serde::Deserialize;

pub(super) struct DeclaredSkip {
    pub spec: &'static str,
    pub case: &'static str,
    pub card: &'static str,
}

pub(super) const DECLARED: &[DeclaredSkip] = &[DeclaredSkip {
    spec: "tests/real-app/atpicker.test.ts",
    case: "@ picks a recipient and [[ links one kind at a time, on the real desktop app Edit > Undo that brings back a pick's @name edited off brings back its recipient and its link, and the send carries both",
    card: "atpicker-undo-takes-two-2026-11-03",
}];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    success: bool,
    num_total_tests: usize,
    num_passed_tests: usize,
    num_failed_tests: usize,
    num_pending_tests: usize,
    num_todo_tests: usize,
    num_failed_test_suites: usize,
    test_results: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    name: String,
    status: String,
    message: String,
    assertion_results: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    full_name: String,
    status: String,
    failure_messages: Vec<String>,
}

pub(super) fn validate(
    text: &str,
    specs: &[String],
    declared: &[DeclaredSkip],
) -> Result<Vec<String>, String> {
    let report: Report = serde_json::from_str(text).map_err(|e| format!("vitest report: {e}"))?;
    if !report.success
        || report.num_total_tests == 0
        || report.num_failed_tests != 0
        || report.num_todo_tests != 0
        || report.num_failed_test_suites != 0
    {
        return Err("specs must run without failures or todos".into());
    }
    let relevant: Vec<_> = declared
        .iter()
        .filter(|d| specs.iter().any(|s| s == d.spec))
        .collect();
    let mut seen = vec![false; relevant.len()];
    let mut passed = 0;
    let mut skipped = 0;
    let mut notes = Vec::new();
    for spec in specs {
        let files: Vec<_> = report
            .test_results
            .iter()
            .filter(|f| std::path::Path::new(&f.name).ends_with(spec))
            .collect();
        if files.len() != 1 {
            return Err(format!("{spec}: expected exactly one spec report"));
        }
        let file = files[0];
        if file.status != "passed" || !file.message.is_empty() {
            return Err(format!("{spec}: failed spec report"));
        }
        for case in &file.assertion_results {
            if !case.failure_messages.is_empty() {
                return Err(format!("{}: failure messages", case.full_name));
            }
            let entry = relevant
                .iter()
                .position(|d| d.spec == spec && d.case == case.full_name);
            match case.status.as_str() {
                "passed" if entry.is_none() => passed += 1,
                "skipped" | "pending" if entry.is_some() => {
                    let i = entry.unwrap();
                    if seen[i] {
                        return Err(format!("{}: duplicate declared skip", case.full_name));
                    }
                    seen[i] = true;
                    skipped += 1;
                    notes.push(format!(
                        "DECLARED SKIP: {spec}: {} — card {}",
                        case.full_name, relevant[i].card
                    ));
                }
                _ => {
                    return Err(format!(
                        "{}: unlisted skip, stale declaration or failed case ({})",
                        case.full_name, case.status
                    ))
                }
            }
        }
    }
    if seen.iter().any(|v| !v) {
        return Err("a declared skip did not occur".into());
    }
    if report.test_results.len() != specs.len()
        || passed != report.num_passed_tests
        || skipped != report.num_pending_tests
        || passed + skipped != report.num_total_tests
    {
        return Err("inconsistent spec counts".into());
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report(status: &str) -> String {
        serde_json::json!({"success":true,"numTotalTests":1,"numPassedTests":usize::from(status == "passed"),"numFailedTests":0,"numPendingTests":usize::from(status == "pending"),"numTodoTests":0,"numFailedTestSuites":0,"testResults":[{"name":"/app/spec.ts","status":"passed","message":"","assertionResults":[{"fullName":"suite case","status":status,"failureMessages":[]}]}]}).to_string()
    }
    fn declaration() -> [DeclaredSkip; 1] {
        [DeclaredSkip {
            spec: "spec.ts",
            case: "suite case",
            card: "owed-card",
        }]
    }
    #[test]
    fn an_unlisted_skip_fails() {
        assert!(validate(&report("pending"), &["spec.ts".into()], &[]).is_err());
    }
    #[test]
    fn a_listed_skip_passes_and_names_its_card() {
        let notes = validate(&report("pending"), &["spec.ts".into()], &declaration()).unwrap();
        assert_eq!(
            notes,
            ["DECLARED SKIP: spec.ts: suite case — card owed-card"]
        );
    }
    #[test]
    fn a_stale_entry_fails() {
        assert!(validate(&report("passed"), &["spec.ts".into()], &declaration()).is_err());
    }
    #[test]
    fn an_empty_list_requires_every_case_to_pass() {
        assert!(validate(&report("passed"), &["spec.ts".into()], &[])
            .unwrap()
            .is_empty());
    }
}

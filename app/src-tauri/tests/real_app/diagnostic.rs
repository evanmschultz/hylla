use serde::Deserialize;

pub(super) fn case_args(case: Option<&str>) -> Vec<String> {
    let Some(case) = case else {
        return Vec::new();
    };
    let mut pattern = String::from("^");
    for ch in case.chars() {
        if r"\^$.*+?()[]{}|".contains(ch) {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('$');
    vec!["--testNamePattern".into(), pattern]
}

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
    exited_ok: bool,
    text: &str,
    spec: &str,
    expected: &str,
) -> Result<(), String> {
    if !exited_ok {
        return Err("vitest exited unsuccessfully".into());
    }
    let report: Report = serde_json::from_str(text).map_err(|e| format!("vitest report: {e}"))?;
    if !report.success
        || report.num_failed_tests != 0
        || report.num_failed_test_suites != 0
        || report.num_passed_tests != 1
        || report.num_todo_tests != 0
    {
        return Err("diagnostic needs exactly one pass and no failures or todos".into());
    }
    if report.test_results.len() != 1 {
        return Err("diagnostic needs exactly one spec report".into());
    }
    let file = &report.test_results[0];
    if !std::path::Path::new(&file.name).ends_with(spec)
        || file.status != "passed"
        || !file.message.is_empty()
        || report.num_total_tests != file.assertion_results.len()
    {
        return Err("wrong, failed, or inconsistent spec report".into());
    }
    let mut passed = 0;
    let mut skipped = 0;
    for case in &file.assertion_results {
        if !case.failure_messages.is_empty() {
            return Err("case reports a failure".into());
        }
        match case.status.as_str() {
            "passed" if case.full_name == expected => passed += 1,
            "skipped" | "pending" if case.full_name != expected => skipped += 1,
            _ => {
                return Err(format!(
                    "unexpected case result: {} ({})",
                    case.full_name, case.status
                ));
            }
        }
    }
    if passed != 1 || skipped != report.num_pending_tests {
        return Err("diagnostic did not select and pass exactly the expected case".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{case_args, validate};

    #[test]
    fn diagnostic_report_filter_is_exact_and_ordinary_runs_are_unfiltered() {
        assert!(case_args(None).is_empty());
        assert_eq!(
            case_args(Some(r"a\^$.*+?()[]{}|z")),
            vec!["--testNamePattern", r"^a\\\^\$\.\*\+\?\(\)\[\]\{\}\|z$"]
        );
    }
    use serde_json::{json, Value};

    const SPEC: &str = "tests/real-app/links.test.ts";
    const CASE: &str = "suite Show N more";

    fn report() -> Value {
        json!({
            "success": true, "numTotalTests": 2, "numPassedTests": 1,
            "numFailedTests": 0, "numPendingTests": 1, "numTodoTests": 0,
            "numFailedTestSuites": 0,
            "testResults": [{
                "name": format!("/app/{SPEC}"), "status": "passed", "message": "",
                "assertionResults": [
                    {"fullName": CASE, "status": "passed", "failureMessages": []},
                    {"fullName": "suite other", "status": "skipped", "failureMessages": []}
                ]
            }]
        })
    }

    fn rejects(change: impl FnOnce(&mut Value)) {
        let mut value = report();
        change(&mut value);
        assert!(validate(true, &value.to_string(), SPEC, CASE).is_err());
    }

    #[test]
    fn diagnostic_report_accepts_one_exact_pass_and_filtered_siblings() {
        assert!(validate(true, &report().to_string(), SPEC, CASE).is_ok());
    }

    #[test]
    fn diagnostic_report_rejects_malformed_or_missing_fields() {
        for text in ["{", "null", "{}"] {
            assert!(validate(true, text, SPEC, CASE).is_err());
        }
        rejects(|r| {
            r.as_object_mut().unwrap().remove("numFailedTests");
        });
        rejects(|r| r["numPassedTests"] = json!("1"));
    }

    #[test]
    fn diagnostic_report_rejects_wrong_case_or_spec() {
        rejects(|r| r["testResults"][0]["assertionResults"][0]["fullName"] = json!("other"));
        rejects(|r| r["testResults"][0]["name"] = json!("/app/not-links.test.ts"));
    }

    #[test]
    fn diagnostic_report_rejects_zero_missing_and_all_skipped() {
        rejects(|r| {
            r["numPassedTests"] = json!(0);
        });
        rejects(|r| {
            r["testResults"] = json!([]);
        });
        rejects(|r| {
            r["testResults"][0]["assertionResults"] = json!([]);
        });
        rejects(|r| {
            r["numPassedTests"] = json!(0);
            r["numPendingTests"] = json!(2);
            r["testResults"][0]["assertionResults"][0]["status"] = json!("skipped");
        });
        rejects(|r| r["testResults"][0]["assertionResults"][0]["status"] = json!("skipped"));
    }

    #[test]
    fn diagnostic_report_rejects_multiple_selected_cases() {
        rejects(|r| {
            r["numPassedTests"] = json!(2);
        });
        rejects(|r| {
            r["testResults"][0]["assertionResults"][1] =
                r["testResults"][0]["assertionResults"][0].clone();
        });
        rejects(|r| r["testResults"][0]["assertionResults"][1]["status"] = json!("passed"));
        for reported_passes in [1, 2] {
            let mut value = report();
            value["numPassedTests"] = json!(reported_passes);
            value["numPendingTests"] = json!(0);
            value["testResults"][0]["assertionResults"][1] =
                value["testResults"][0]["assertionResults"][0].clone();
            let error = validate(true, &value.to_string(), SPEC, CASE).unwrap_err();
            if reported_passes == 1 {
                assert_eq!(
                    error,
                    "diagnostic did not select and pass exactly the expected case"
                );
            }
        }
    }

    #[test]
    fn diagnostic_report_rejects_failures_and_inconsistent_counts() {
        assert!(validate(false, &report().to_string(), SPEC, CASE).is_err());
        rejects(|r| r["success"] = json!(false));
        rejects(|r| r["numFailedTests"] = json!(1));
        rejects(|r| r["numFailedTestSuites"] = json!(1));
        rejects(|r| r["testResults"][0]["status"] = json!("failed"));
        rejects(|r| r["testResults"][0]["assertionResults"][0]["status"] = json!("failed"));
        rejects(|r| {
            r["testResults"][0]["assertionResults"][0]["failureMessages"] = json!(["error"])
        });
        rejects(|r| r["numPendingTests"] = json!(0));
        rejects(|r| r["numTotalTests"] = json!(1));
    }
}

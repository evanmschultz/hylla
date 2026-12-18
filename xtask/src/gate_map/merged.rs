//! Read the hosted workflow's plan-code guard for the gate map's reach tests.

use anyhow::{Context, Result, bail};

/// Read the anchored `plan_code` pattern as whole paths and folder prefixes.
pub(super) fn plan_code(workflow: &str) -> Result<Vec<String>> {
    let mut code = String::new();
    let mut set = false;
    for l in workflow.lines().map(str::trim) {
        if !["plan_code=", "plan_code+=", "plan_code["]
            .iter()
            .any(|a| l.contains(a))
        {
            continue;
        }
        let (first, rest) = match (
            l.strip_prefix("plan_code='"),
            l.strip_prefix("plan_code+='"),
        ) {
            (Some(rest), _) => (true, rest),
            (_, Some(rest)) => (false, rest),
            _ => bail!("plan_code: a line sets it in a form not read here: {l}"),
        };
        let piece = rest
            .strip_suffix('\'')
            .filter(|p| !p.contains('\''))
            .with_context(|| format!("plan_code: a line sets it in a form not read here: {l}"))?;
        if first == set {
            bail!("plan_code: one plan_code='…' must come first, then only plan_code+='…': {l}");
        }
        set = true;
        code.push_str(piece);
    }
    let alternation = code
        .strip_prefix("^(")
        .and_then(|c| c.strip_suffix(')'))
        .with_context(|| format!("plan_code is no ^(…) alternation: {code:?}"))?;
    alternation
        .split('|')
        .map(|piece| {
            let plain = piece.replace("\\.", ".");
            let body = plain.strip_suffix('$').unwrap_or(&plain);
            let shaped = (piece.ends_with('$') || piece.ends_with('/'))
                && !body.is_empty()
                && body
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
                && !piece.replace("\\.", "").contains('.')
                && !(piece.ends_with('$') && body.ends_with('/'));
            if !shaped {
                bail!("plan_code: {piece} is neither a whole file nor a folder");
            }
            Ok(body.to_owned())
        })
        .collect()
}

#[test]
fn the_plans_own_code_is_read_from_the_workflow() {
    let root = crate::workspace_root().unwrap();
    let yml = std::fs::read_to_string(root.join(super::HOSTED_GATE_WORKFLOW)).unwrap();
    let pieces = plan_code(&yml).unwrap();
    for (path, own) in [
        (".github/workflows/nightly.yml", true),
        ("scripts/ci/scope.sh", true),
        (".cargo/config.toml", false),
        ("xtask/src/gate_map.rs", false),
        ("xtask/src/gate_map/hosted_reach.rs", false),
        ("xtask/src/gate_map.rs.orig", false),
        ("a/.github/x", false),
        ("crates/hylla-core/src/lib.rs", false),
    ] {
        let matches = pieces.iter().any(|piece| {
            if piece.ends_with('/') {
                path.starts_with(piece.as_str())
            } else {
                path == piece.as_str()
            }
        });
        assert_eq!(matches, own, "{path}");
    }
    assert_eq!(
        plan_code("plan_code='^(a/|b\\.rs$'\n  plan_code+='|c\\.rs$)'").unwrap(),
        ["a/", "b.rs", "c.rs"]
    );
    for bad in [
        "plan_code='^(a\\.rs$|b.rs$)'",
        "plan_code='^(a\\.rs)'",
        "plan_code='^(xtask/.*$)'",
        "plan_code='(a\\.rs$)'",
        "plan_code='^(xtask/$)'",
        "plan_code='^(a\\.rs$'\nplan_code+=\"|b\\.rs$)\"",
        "plan_code='^(a\\.rs$'\nplan_code=\"$plan_code|b\\.rs$)\"",
        "plan_code='^(a\\.rs$)'\nplan_code='^(b\\.rs$)'",
        "plan_code+='^(a\\.rs$)'",
        "plan_code='^(a\\.rs$'\nx=1; plan_code+='|b\\.rs$)'",
        "plan_code='^(a\\.rs$'\nplan_code+='|b'\"\\.rs$)\"",
        "no pattern here",
    ] {
        assert!(plan_code(bad).is_err(), "{bad}");
    }
}

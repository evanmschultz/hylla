/// An Actions job alone could be running on someone's own desktop.
pub fn activate_for_drag(actions: Option<&str>, runner: Option<&str>) -> bool {
    actions == Some("true") && runner == Some("github-hosted")
}

#[cfg(test)]
mod tests {
    use super::activate_for_drag;

    #[test]
    fn only_github_hosted_actions_activate_the_window() {
        assert!(activate_for_drag(Some("true"), Some("github-hosted")));
        for (actions, runner) in [
            (None, None),
            (None, Some("github-hosted")),
            (Some("false"), Some("github-hosted")),
            (Some("true"), None),
            (Some("true"), Some("self-hosted")),
            (Some("true"), Some("unknown")),
        ] {
            assert!(
                !activate_for_drag(actions, runner),
                "{actions:?} {runner:?}"
            );
        }
    }
}

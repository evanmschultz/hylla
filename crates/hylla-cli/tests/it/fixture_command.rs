use crate::settings_rows;

#[test]
fn a_fixture_command_excludes_the_login_shell_unless_the_test_supplies_one() {
    let shell = std::ffi::OsStr::new("SHELL");
    for mut command in [
        settings_rows::fixture_command("fixture-binary"),
        settings_rows::command_without_login_shell("fixture-binary"),
    ] {
        assert_eq!(
            command.get_envs().find(|(key, _)| *key == shell),
            Some((shell, None))
        );
        command.env(shell, "fixture-shell");
        assert_eq!(
            command.get_envs().find(|(key, _)| *key == shell),
            Some((shell, Some(std::ffi::OsStr::new("fixture-shell"))))
        );
    }
}

#[test]
fn a_fixture_command_keeps_its_executable_and_arguments() {
    let mut command = settings_rows::fixture_command("fixture-binary");
    command.arg("serve");
    assert_eq!(command.get_program(), "fixture-binary");
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["serve"]);
}

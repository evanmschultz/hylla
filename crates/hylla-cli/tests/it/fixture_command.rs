use crate::settings_rows;

#[test]
fn a_fixture_command_keeps_its_executable_and_arguments() {
    let mut command = settings_rows::fixture_command("fixture-binary");
    command.arg("serve");
    assert_eq!(command.get_program(), "fixture-binary");
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["serve"]);
}

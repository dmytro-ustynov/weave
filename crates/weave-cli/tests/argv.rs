use std::process::Command;

#[test]
fn combined_command_shows_split_mcp_args_on_stderr() {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .arg("mcp --scenarios-dir private-folder --profiles-dir profiles --headed")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(!error.contains("private-folder"));
    let (_, example) = error.split_once("args = ").expect("split args example");
    let args: Vec<String> = serde_json::from_str(example).unwrap();
    assert_eq!(
        args,
        [
            "mcp",
            "--scenarios-dir",
            "My Scenarios",
            "--profiles-dir",
            "My Profiles",
            "--headed"
        ]
    );
    let help = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
}

#[test]
fn first_option_can_contain_a_path_with_spaces() {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(["--profiles-dir=My Profiles", "mcp", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
}

#[test]
fn cleanup_confirmation_requires_the_preview_token() {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args([
            "profile",
            "clean",
            "example",
            "--categories",
            "cache",
            "--confirm",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--preview-token"));
}

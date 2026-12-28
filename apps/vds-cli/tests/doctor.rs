use std::process::Command;

#[test]
fn usage_errors_keep_the_cli_exit_code() {
    for args in [
        &["doctor", "--json", "--bogus"][..],
        &["doctor", "--config", "--json"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_vds-cli"))
            .args(args)
            .output()
            .expect("run doctor");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("error:"));
    }
}

#[test]
fn version_and_subcommand_help_succeed_with_focused_output() {
    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_vds-cli"))
            .arg(flag)
            .output()
            .expect("run version");
        assert!(output.status.success());
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(env!("CARGO_PKG_VERSION")), "{stdout}");
    }

    for (args, expected) in [
        (&["doctor", "--help"][..], "vds-cli doctor"),
        (&["scenario", "--help"][..], "vds-cli scenario"),
        (&["scenario", "run", "--help"][..], "vds-cli scenario"),
        (&["device-package", "--help"][..], "vds-cli device-package"),
        (&["import", "--help"][..], "vds-cli import"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_vds-cli"))
            .args(args)
            .output()
            .expect("run help");
        assert!(output.status.success(), "args: {args:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(expected), "{args:?}: {stdout}");
    }
}

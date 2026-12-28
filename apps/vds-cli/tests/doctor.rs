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

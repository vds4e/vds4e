//! Exit codes, output streams and server requests of the built binary.

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpListener,
    path::PathBuf,
    process::{Command, Output},
    thread::JoinHandle,
};

use serde_json::{Value, json};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vds-cli"))
        .args(args)
        .output()
        .expect("run vds-cli")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn command_groups_without_a_command_print_help_and_succeed() {
    for (args, expected) in [
        (&[][..], "vds-cli doctor"),
        (&["scenario"][..], "Usage: vds-cli scenario"),
        (&["device-package"][..], "Usage: vds-cli device-package"),
        (&["package"][..], "Usage: vds-cli device-package"),
        (&["import"][..], "Usage: vds-cli import"),
        (&["adapter"][..], "Usage: vds-cli adapter"),
    ] {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert!(text(&output.stdout).contains(expected), "{args:?}");
    }
}

#[test]
fn validate_reports_json_for_valid_and_invalid_packages() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples/generic-i2c-register");
    let output = cli(&["package", "validate", "--json", package.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["valid"], true);
    assert_eq!(document["runtime_validated"], true);
    assert_eq!(document["id"], "generic-i2c-register");

    let output = cli(&["package", "validate", "/nonexistent-package", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["valid"], false);
    assert!(document["error"].is_string());
    assert!(text(&output.stderr).starts_with("error: "));
}

/// Answers one request with the given status and body, and returns the request.
fn answer_once(status: u16, body: Value) -> (String, JoinHandle<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).unwrap(), 0);
        }
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        let mut request = vec![0; length];
        reader.read_exact(&mut request).unwrap();
        let body = body.to_string();
        write!(
            reader.get_mut(),
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        (head, String::from_utf8(request).unwrap())
    });
    (address, server)
}

#[test]
fn adapter_requests_reach_the_server_without_an_origin() {
    let created = json!({ "id": "i2c90", "bus_type": "i2c", "state": "unloaded" });
    for (args, request_line, body) in [
        (
            &["create", "i2c90", "--bus", "I2C", "--bus-number", "90"][..],
            "POST /api/v1/adapters HTTP/1.1",
            Some(json!({ "id": "i2c90", "name": "i2c90", "bus_type": "i2c", "bus_number": 90 })),
        ),
        (
            &["bind", "i2c90", "sensor", "--endpoint", "0x48"][..],
            "POST /api/v1/adapters/i2c90/bindings HTTP/1.1",
            Some(json!({ "device_id": "sensor", "endpoint": 72 })),
        ),
        (
            &["unbind", "i2c90", "a/b"][..],
            "DELETE /api/v1/adapters/i2c90/bindings/a%2Fb HTTP/1.1",
            None,
        ),
        (
            &["load", "i2c90"][..],
            "POST /api/v1/adapters/i2c90/load HTTP/1.1",
            None,
        ),
        (
            &["unload", "i2c90"][..],
            "POST /api/v1/adapters/i2c90/unload HTTP/1.1",
            None,
        ),
    ] {
        let (address, server) = answer_once(200, created.clone());
        let mut line = vec!["adapter", "--server", &address];
        line.extend(args);
        let output = cli(&line);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let (head, sent) = server.join().unwrap();
        assert_eq!(head.lines().next(), Some(request_line));
        assert!(!head.to_ascii_lowercase().contains("\norigin:"), "{head}");
        assert_eq!(serde_json::from_str::<Value>(&sent).ok(), body);
    }
}

#[test]
fn adapter_failures_show_the_server_message() {
    let (address, server) = answer_once(
        409,
        json!({ "code": "adapter_conflict", "message": "adapter 'a' already exists" }),
    );
    let output = cli(&[
        "adapter",
        "create",
        "a",
        "--bus",
        "gpio",
        "--line-count",
        "4",
        "--server",
        &address,
    ]);
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        text(&output.stderr),
        "error: adapter 'a' already exists (adapter_conflict)\n"
    );

    let (address, server) = answer_once(
        200,
        json!({ "id": "a", "state": "error", "error": "helper exited" }),
    );
    let output = cli(&["adapter", "load", "a", "--json", "--server", &address]);
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stdout).contains("\"state\":\"error\""));
    assert_eq!(text(&output.stderr), "error: helper exited\n");
}

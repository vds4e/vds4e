//! Exit codes and server requests of the built binary.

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
fn validate_reports_json_for_valid_and_invalid_packages() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples/generic-i2c-register");
    let output = cli(&["package", "validate", "--json", package.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["valid"], true);

    let output = cli(&["package", "validate", "/nonexistent-package", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["valid"], false);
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
fn adapter_commands_send_their_requests_and_fail_when_the_load_fails() {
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

    let (address, server) = answer_once(
        200,
        json!({ "id": "i2c90", "state": "error", "error": "helper exited" }),
    );
    let output = cli(&["adapter", "load", "i2c90", "--server", &address]);
    let (head, _) = server.join().unwrap();
    assert!(head.starts_with("POST /api/v1/adapters/i2c90/load "));
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("helper exited"));
}

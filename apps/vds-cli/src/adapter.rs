//! Host adapter management through the control API of a running server.

use std::{path::PathBuf, process::Command as Process};

use clap::{Subcommand, builder::NonEmptyStringValueParser};
use serde_json::{Map, Value, json};
use vds_core::config::ServerConfig;

use crate::{
    config::{SYSTEM_CONFIG_PATH, resolve_config_path},
    http::{Response, request},
};

/// Seconds a request may take. Loading can wait for the operating system's
/// authorization prompt.
const REQUEST_TIMEOUT_SECONDS: &str = "300";

#[derive(Debug, clap::Args)]
pub struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
    /// Server address [default: the control address in the server configuration]
    #[arg(long, global = true, value_name = "URL", value_parser = parse_server)]
    server: Option<String>,
    /// Server configuration to take the address from [default: config/vds-server.yaml, then
    /// /etc/vds4e/vds-server.yaml]
    #[arg(long, global = true, value_name = "PATH", conflicts_with = "server")]
    config: Option<PathBuf>,
    /// Print the server's JSON answer
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the adapters and their device bindings
    List,
    /// Create an adapter
    Create {
        /// Adapter ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        id: String,
        /// Bus type
        #[arg(long, ignore_case = true, value_parser = ["spi", "i2c", "gpio", "uart", "ethernet"])]
        bus: String,
        /// Display name [default: the ID]
        #[arg(long)]
        name: Option<String>,
        /// Linux bus number, required except for GPIO: 90 gives /dev/i2c-90
        #[arg(long, value_name = "N")]
        bus_number: Option<u16>,
        /// Number of GPIO lines, required for GPIO
        #[arg(long, value_name = "N")]
        line_count: Option<u16>,
        /// Highest clock frequency, for SPI and I2C
        #[arg(long, value_name = "HZ")]
        max_frequency_hz: Option<u32>,
    },
    /// Attach a device to an adapter
    Bind {
        /// Adapter ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        adapter: String,
        /// Device ID
        device: String,
        /// SPI chip select or I2C address, decimal or 0x hexadecimal
        #[arg(long, value_name = "N", default_value = "0", value_parser = parse_endpoint)]
        endpoint: u16,
    },
    /// Detach a device from an adapter
    Unbind {
        /// Adapter ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        adapter: String,
        /// Device ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        device: String,
    },
    /// Create the Linux device of an adapter
    Load {
        /// Adapter ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        id: String,
    },
    /// Remove the Linux device of an adapter
    Unload {
        /// Adapter ID
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        id: String,
    },
}

/// One control API call.
struct Call {
    method: &'static str,
    path: String,
    body: Option<Value>,
}

impl Call {
    fn new(method: &'static str, path: &str) -> Self {
        Self {
            method,
            path: format!("/api/v1/adapters{path}"),
            body: None,
        }
    }

    fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }

    /// Sends the request and returns the JSON answer or the server's message.
    fn send(&self, server: &str) -> Result<Value, String> {
        // `--disable` comes first: a user's curl configuration could add headers,
        // and the server refuses requests that look like another website's.
        let mut command = Process::new("curl");
        command
            .args(["--disable", "--silent", "--show-error", "--globoff"])
            .args(["--path-as-is", "--proto", "=http,https", "--noproxy", "*"])
            .args(["--max-time", REQUEST_TIMEOUT_SECONDS])
            .args(["--request", self.method]);
        if let Some(body) = &self.body {
            command
                .args(["--header", "Content-Type: application/json", "--data-raw"])
                .arg(body.to_string());
        }
        let response = request(&mut command, &format!("{server}{}", self.path), None)
            .map_err(|error| format!("no answer from the server at {server}: {error}"))?;
        parse_response(&response).map_err(|error| match error {
            Some(message) => message,
            None => format!(
                "{server} did not answer like a VDS4E server: {}",
                response.excerpt()
            ),
        })
    }
}

/// The JSON answer, the server's error message, or `None` for anything else.
fn parse_response(response: &Response) -> Result<Value, Option<String>> {
    let document = serde_json::from_slice::<Value>(&response.body).ok();
    if (200..300).contains(&response.status) {
        return document.ok_or(None);
    }
    let document = document.ok_or(None)?;
    let message = document["message"].as_str().ok_or(None)?;
    Err(Some(match document["code"].as_str() {
        Some(code) => format!("{message} ({code})"),
        None => message.to_owned(),
    }))
}

/// Runs an adapter command.
///
/// # Errors
/// Returns the server's message, or the reason why it could not be asked.
pub fn run(arguments: &Arguments) -> Result<(), String> {
    let Some(command) = &arguments.command else {
        crate::print_group_help("adapter");
        return Ok(());
    };
    let server = match &arguments.server {
        Some(server) => server.clone(),
        None => configured_server(arguments.config.as_deref())?,
    };
    let answer = call(command).send(&server)?;
    if arguments.json {
        crate::print_json(&answer)?;
    } else {
        print!("{}", describe(command, &answer));
    }
    // A load can be answered with an adapter that is in the error state.
    match (command, answer["error"].as_str()) {
        (Command::Load { .. }, Some(error)) => Err(error.to_owned()),
        _ => Ok(()),
    }
}

fn configured_server(config: Option<&std::path::Path>) -> Result<String, String> {
    let path = resolve_config_path(
        config,
        std::path::Path::new("."),
        std::path::Path::new(SYSTEM_CONFIG_PATH),
    )
    .map_err(|error| format!("{error} or --server URL"))?;
    let config = ServerConfig::load(&path).map_err(|error| error.to_string())?;
    parse_server(&config.server.control_address)
}

fn call(command: &Command) -> Call {
    match command {
        Command::List => Call::new("GET", ""),
        Command::Create {
            id,
            bus,
            name,
            bus_number,
            line_count,
            max_frequency_hz,
        } => {
            let mut body = Map::new();
            body.insert("id".to_owned(), json!(id));
            body.insert("name".to_owned(), json!(name.as_ref().unwrap_or(id)));
            body.insert("bus_type".to_owned(), json!(bus.to_ascii_lowercase()));
            for (key, value) in [
                ("bus_number", bus_number.map(u32::from)),
                ("line_count", line_count.map(u32::from)),
                ("max_frequency_hz", *max_frequency_hz),
            ] {
                if let Some(value) = value {
                    body.insert(key.to_owned(), json!(value));
                }
            }
            Call::new("POST", "").body(Value::Object(body))
        }
        Command::Bind {
            adapter,
            device,
            endpoint,
        } => Call::new("POST", &format!("/{}/bindings", path_segment(adapter)))
            .body(json!({ "device_id": device, "endpoint": endpoint })),
        Command::Unbind { adapter, device } => Call::new(
            "DELETE",
            &format!(
                "/{}/bindings/{}",
                path_segment(adapter),
                path_segment(device)
            ),
        ),
        Command::Load { id } => Call::new("POST", &format!("/{}/load", path_segment(id))),
        Command::Unload { id } => Call::new("POST", &format!("/{}/unload", path_segment(id))),
    }
}

/// The answer in words, one line per adapter or binding.
fn describe(command: &Command, answer: &Value) -> String {
    match command {
        Command::List => {
            let mut text = format!(
                "{:<20} {:<9} {:>6} {:<9} {:<16} DEVICES\n",
                "ADAPTER", "BUS", "NUMBER", "STATE", "PATH"
            );
            for adapter in answer.as_array().into_iter().flatten() {
                let number = if adapter["bus_type"] == "gpio" {
                    "-".to_owned()
                } else {
                    adapter["bus_number"].to_string()
                };
                let devices = bindings(adapter)
                    .map(|binding| {
                        let device = field(binding, "device_id");
                        let endpoint = binding["endpoint"].as_u64().unwrap_or(0);
                        match field(adapter, "bus_type") {
                            "i2c" => format!("{device}@{endpoint:#04x}"),
                            "spi" => format!("{device}@{endpoint}"),
                            _ => device.to_owned(),
                        }
                    })
                    .collect::<Vec<_>>();
                // Shorter than the API's wording, to keep one word per column.
                let state = match field(adapter, "state") {
                    "unloaded" if adapter["restore_pending"] == true => "pending",
                    state => state,
                };
                let row = format!(
                    "{:<20} {:<9} {number:>6} {state:<9} {:<16} {}",
                    field(adapter, "id"),
                    field(adapter, "bus_type"),
                    field(adapter, "device_path"),
                    devices.join(", ")
                );
                text.push_str(row.trim_end());
                text.push('\n');
            }
            text
        }
        Command::Create { id, .. } => {
            format!("created adapter {id} ({})\n", field(answer, "bus_type"))
        }
        Command::Bind {
            adapter, device, ..
        } => format!("bound {device} to adapter {adapter}\n"),
        Command::Unbind { adapter, device } => {
            format!("unbound {device} from adapter {adapter}\n")
        }
        Command::Load { id } => {
            let mut text = format!("adapter {id}: {}\n", field(answer, "state"));
            let mut paths = bindings(answer)
                .map(|binding| field(binding, "device_path"))
                .chain([field(answer, "device_path")])
                .filter(|path| !matches!(*path, "" | "-"))
                .collect::<Vec<_>>();
            paths.sort_unstable();
            paths.dedup();
            for path in paths {
                text.push_str(path);
                text.push('\n');
            }
            text
        }
        Command::Unload { id } => format!("adapter {id}: {}\n", field(answer, "state")),
    }
}

fn bindings(adapter: &Value) -> impl Iterator<Item = &Value> {
    adapter["bindings"].as_array().into_iter().flatten()
}

fn field<'a>(document: &'a Value, key: &str) -> &'a str {
    document[key].as_str().unwrap_or("-")
}

/// Percent-encodes everything but unreserved URL characters.
fn path_segment(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Accepts a URL or `HOST:PORT` and returns the URL without a trailing slash.
fn parse_server(value: &str) -> Result<String, String> {
    let url = if value.contains("://") {
        value.to_owned()
    } else {
        format!("http://{value}")
    };
    let host = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .ok_or("expected an http:// or https:// address")?;
    if host.is_empty() || host.starts_with(['/', ':']) || host.contains(['?', '#', ' ']) {
        return Err("expected an address such as http://127.0.0.1:8090".to_owned());
    }
    Ok(url.trim_end_matches('/').to_owned())
}

fn parse_endpoint(value: &str) -> Result<u16, String> {
    value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map_or_else(|| value.parse(), |digits| u16::from_str_radix(digits, 16))
        .map_err(|_| "expected 0 to 65535, or 0x0 to 0xFFFF".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_endpoints_are_normalized() {
        assert_eq!(
            parse_server("127.0.0.1:8090").as_deref(),
            Ok("http://127.0.0.1:8090")
        );
        assert_eq!(
            parse_server("https://vds.example.com/").as_deref(),
            Ok("https://vds.example.com")
        );
        for value in ["", "http://", "file:///etc/passwd", "ftp://host", ":80"] {
            assert!(parse_server(value).is_err(), "{value}");
        }
        assert_eq!(parse_endpoint("0x48"), Ok(72));
        assert_eq!(parse_endpoint("72"), Ok(72));
        assert!(parse_endpoint("48h").is_err());
        assert_eq!(path_segment("a/../b c"), "a%2F..%2Fb%20c");
    }

    #[test]
    fn the_list_shows_each_endpoint_as_the_bus_writes_it() {
        let adapter = |bus: &str, endpoint| {
            json!({
                "id": bus, "bus_type": bus, "bus_number": 9, "state": "unloaded",
                "device_path": null,
                "bindings": [{ "device_id": "dev", "endpoint": endpoint }],
            })
        };
        let answer = json!([adapter("i2c", 0x48), adapter("spi", 1), adapter("uart", 0)]);
        let text = describe(&Command::List, &answer);
        let devices = text
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().last())
            .collect::<Vec<_>>();
        assert_eq!(devices, ["dev@0x48", "dev@1", "dev"]);
    }

    #[test]
    fn the_list_marks_adapters_that_wait_for_their_restore() {
        let adapter = |state: &str, restore_pending: Value| {
            json!({
                "id": "uart0", "bus_type": "uart", "bus_number": 0, "state": state,
                "restore_pending": restore_pending, "device_path": null, "bindings": [],
            })
        };
        // An older server does not send the field.
        let answer = json!([
            adapter("unloaded", json!(true)),
            adapter("unloaded", json!(false)),
            adapter("unloaded", Value::Null),
            adapter("loaded", json!(false)),
        ]);
        let text = describe(&Command::List, &answer);
        let states = text
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().nth(3))
            .collect::<Vec<_>>();
        assert_eq!(states, ["pending", "unloaded", "unloaded", "loaded"]);
    }

    #[test]
    fn errors_carry_the_server_message() {
        let response = |status, body: &str| Response {
            status,
            body: body.as_bytes().to_vec(),
        };
        assert_eq!(
            parse_response(&response(
                404,
                r#"{"code":"adapter_not_found","message":"adapter 'x' was not found"}"#
            )),
            Err(Some(
                "adapter 'x' was not found (adapter_not_found)".to_owned()
            ))
        );
        assert_eq!(parse_response(&response(200, "<html>")), Err(None));
        assert_eq!(parse_response(&response(502, "bad gateway")), Err(None));
        assert_eq!(parse_response(&response(200, "[]")), Ok(json!([])));
    }
}

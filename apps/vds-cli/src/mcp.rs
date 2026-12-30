//! `vds-cli mcp`: Model Context Protocol (MCP) stdio server.

use clap::Args;
use vds_mcp::{DEFAULT_SERVER_URL, McpConfig, events::DEFAULT_EVENT_BUFFER_CAPACITY, run_stdio};

#[derive(Debug, Args)]
pub struct Arguments {
    #[arg(
        long,
        value_name = "URL",
        help = "Base URL of a running vds-server control plane [default: $VDS4E_SERVER_URL or http://127.0.0.1:8080]"
    )]
    pub server_url: Option<String>,
    /// Disable all state-mutating tools
    #[arg(long)]
    pub read_only: bool,
    /// Allow loading privileged host adapters (SPI, I2C, GPIO, Ethernet)
    #[arg(long)]
    pub allow_privileged_adapters: bool,
    /// Maximum number of events retained in the in-memory ring buffer
    #[arg(long, value_name = "N", default_value_t = DEFAULT_EVENT_BUFFER_CAPACITY, value_parser = parse_buffer_capacity)]
    pub event_buffer: usize,
}

fn parse_buffer_capacity(raw: &str) -> Result<usize, String> {
    let value: usize = raw
        .parse()
        .map_err(|_| format!("invalid integer '{raw}'"))?;
    if (1..=100_000).contains(&value) {
        Ok(value)
    } else {
        Err("value must be between 1 and 100000".to_owned())
    }
}

/// Runs the MCP server over stdio until stdin closes.
///
/// # Errors
/// Returns an error if the server URL is invalid or stdio fails.
pub async fn run(arguments: &Arguments) -> Result<(), String> {
    let server_url = arguments
        .server_url
        .clone()
        .or_else(|| std::env::var("VDS4E_SERVER_URL").ok())
        .unwrap_or_else(|| DEFAULT_SERVER_URL.to_owned());
    let config = McpConfig {
        server_url,
        read_only: arguments.read_only,
        allow_privileged_adapters: arguments.allow_privileged_adapters,
        event_buffer_capacity: arguments.event_buffer,
    };
    run_stdio(config).await
}

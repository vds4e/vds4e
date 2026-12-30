use std::process::ExitCode;

use clap::Parser;
use vds_mcp::{DEFAULT_SERVER_URL, McpConfig, events::DEFAULT_EVENT_BUFFER_CAPACITY, run_stdio};

/// Model Context Protocol (MCP) stdio server for VDS4E.
#[derive(Debug, Parser)]
#[command(name = "vds-mcp", version)]
struct Arguments {
    #[arg(
        long,
        help = "Base URL of a running vds-server control plane [default: $VDS4E_SERVER_URL or http://127.0.0.1:8080]"
    )]
    server_url: Option<String>,
    /// Disable all state-mutating tools
    #[arg(long)]
    read_only: bool,
    /// Allow loading privileged host adapters (SPI, I2C, GPIO, Ethernet)
    #[arg(long)]
    allow_privileged_adapters: bool,
    /// Maximum number of events retained in the in-memory ring buffer
    #[arg(long, default_value_t = DEFAULT_EVENT_BUFFER_CAPACITY, value_parser = parse_buffer_capacity)]
    event_buffer: usize,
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

#[tokio::main]
async fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();

    let args = Arguments::parse();
    let server_url = args
        .server_url
        .or_else(|| std::env::var("VDS4E_SERVER_URL").ok())
        .unwrap_or_else(|| DEFAULT_SERVER_URL.to_owned());
    let config = McpConfig {
        server_url,
        read_only: args.read_only,
        allow_privileged_adapters: args.allow_privileged_adapters,
        event_buffer_capacity: args.event_buffer,
    };

    match run_stdio(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

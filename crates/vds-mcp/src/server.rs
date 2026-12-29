//! Core MCP request dispatcher and stdio transport loop.

use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    sync::watch,
};

use crate::{
    events::{DEFAULT_EVENT_BUFFER_CAPACITY, EventBuffer, spawn_subscriber},
    http_client::ControlClient,
    prompts,
    protocol::{
        INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, JsonRpcRequest,
        JsonRpcResponse, METHOD_NOT_FOUND, PARSE_ERROR, ServerCapabilities,
        negotiate_protocol_version,
    },
    resources, tools,
};

pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8080";

/// Runtime configuration for the VDS4E MCP server.
#[derive(Debug, Clone)]
pub struct McpConfig {
    pub server_url: String,
    pub read_only: bool,
    pub allow_privileged_adapters: bool,
    pub event_buffer_capacity: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_owned(),
            read_only: false,
            allow_privileged_adapters: false,
            event_buffer_capacity: DEFAULT_EVENT_BUFFER_CAPACITY,
        }
    }
}

/// Stateful VDS4E MCP server instance.
pub struct McpServer {
    config: McpConfig,
    client: ControlClient,
    events: Arc<EventBuffer>,
}

impl McpServer {
    /// Creates a new MCP server handle.
    ///
    /// # Errors
    /// Returns an error when `config.server_url` is not a valid `http://` URL.
    pub fn new(config: McpConfig) -> Result<Self, String> {
        let client = ControlClient::new(&config.server_url).map_err(|err| err.to_string())?;
        let events = EventBuffer::new(config.event_buffer_capacity);
        Ok(Self {
            config,
            client,
            events,
        })
    }

    /// Returns the underlying control-plane HTTP client.
    #[must_use]
    pub fn client(&self) -> &ControlClient {
        &self.client
    }

    /// Returns the shared WebSocket event ring buffer.
    #[must_use]
    pub fn events(&self) -> Arc<EventBuffer> {
        Arc::clone(&self.events)
    }

    /// Handles one parsed JSON-RPC request or notification.
    ///
    /// Returns `None` for notifications (requests without an `id`).
    pub async fn handle_request(&self, request: JsonRpcRequest) -> Option<JsonRpcResponse> {
        if request.jsonrpc != JSONRPC_VERSION {
            let id = request.id.unwrap_or(Value::Null);
            return Some(JsonRpcResponse::err(
                id,
                INVALID_REQUEST,
                "jsonrpc must be '2.0'",
                None,
            ));
        }

        let id = request.id?;

        let params = request.params.unwrap_or(Value::Null);
        let response = match request.method.as_str() {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Value::as_str);
                let version = negotiate_protocol_version(requested);
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": ServerCapabilities::default(),
                        "serverInfo": {
                            "name": "vds4e-mcp",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                        "instructions": "Control and inspect VDS4E virtual Embedded Linux peripherals (SPI, I2C, GPIO, UART, Ethernet). Offline tools (vds_validate_package, vds_run_headless_scenario, vds_import_dts, vds_import_svd) work even when vds-server is not running."
                    }),
                )
            }
            "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tools::list(&self.config) })),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(JsonRpcResponse::err(
                        id,
                        INVALID_PARAMS,
                        "tools/call requires string 'name'",
                        None,
                    ));
                };
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_else(Map::new);
                let result =
                    tools::call(name, &args, &self.config, &self.client, &self.events).await;
                match serde_json::to_value(result) {
                    Ok(value) => JsonRpcResponse::ok(id, value),
                    Err(err) => JsonRpcResponse::err(id, INTERNAL_ERROR, err.to_string(), None),
                }
            }
            "resources/list" => {
                JsonRpcResponse::ok(id, json!({ "resources": resources::list() }))
            }
            "resources/templates/list" => {
                JsonRpcResponse::ok(id, json!({ "resourceTemplates": resources::templates() }))
            }
            "resources/read" => {
                let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                    return Some(JsonRpcResponse::err(
                        id,
                        INVALID_PARAMS,
                        "resources/read requires string 'uri'",
                        None,
                    ));
                };
                match resources::read(&self.client, uri).await {
                    Ok(value) => JsonRpcResponse::ok(id, value),
                    Err(err) => JsonRpcResponse::err(id, INVALID_PARAMS, err, None),
                }
            }
            "prompts/list" => JsonRpcResponse::ok(id, json!({ "prompts": prompts::list() })),
            "prompts/get" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(JsonRpcResponse::err(
                        id,
                        INVALID_PARAMS,
                        "prompts/get requires string 'name'",
                        None,
                    ));
                };
                let args = params.get("arguments").and_then(Value::as_object);
                match prompts::get(name, args) {
                    Ok(value) => JsonRpcResponse::ok(id, value),
                    Err(err) => JsonRpcResponse::err(id, INVALID_PARAMS, err, None),
                }
            }
            other => JsonRpcResponse::err(
                id,
                METHOD_NOT_FOUND,
                format!("method not found: {other}"),
                None,
            ),
        };
        Some(response)
    }
}

/// Runs the MCP server over standard input and output (newline-delimited JSON-RPC).
///
/// Logs and diagnostics must never be written to stdout.
///
/// # Errors
/// Returns an error if the configuration is invalid or stdio fails.
pub async fn run_stdio(config: McpConfig) -> Result<(), String> {
    let server = McpServer::new(config)?;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let subscriber = spawn_subscriber(
        server.client().endpoint().clone(),
        server.events(),
        shutdown_rx,
    );

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|err| format!("failed to read stdin: {err}"))?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(request) => server.handle_request(request).await,
            Err(err) => Some(JsonRpcResponse::err(
                Value::Null,
                PARSE_ERROR,
                format!("invalid JSON: {err}"),
                None,
            )),
        };
        if let Some(response) = response {
            let mut serialized =
                serde_json::to_string(&response).map_err(|err| err.to_string())?;
            serialized.push('\n');
            stdout
                .write_all(serialized.as_bytes())
                .await
                .map_err(|err| format!("failed to write stdout: {err}"))?;
            stdout
                .flush()
                .await
                .map_err(|err| format!("failed to flush stdout: {err}"))?;
        }
    }

    let _ = shutdown_tx.send(true);
    let _ = subscriber.await;
    Ok(())
}

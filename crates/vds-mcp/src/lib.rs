//! # VDS4E MCP Server (`vds-mcp`)
//!
//! Exposes VDS4E's control plane, WebSocket event stream, schemas, and offline
//! authoring tools through the Model Context Protocol (MCP) over `stdio`.

pub mod events;
pub mod http_client;
pub mod offline;
pub mod prompts;
pub mod protocol;
pub mod resources;
pub mod schemas;
pub mod server;
pub mod tools;

pub use server::{DEFAULT_SERVER_URL, McpConfig, McpServer, run_stdio};

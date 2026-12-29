//! Embedded VDS4E JSON schemas exposed as MCP resources.

use serde::Serialize;

/// Metadata for an embedded JSON schema.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SchemaEntry {
    pub name: &'static str,
    pub description: &'static str,
    pub uri: &'static str,
    #[serde(skip)]
    pub content: &'static str,
}

pub const SCHEMAS: &[SchemaEntry] = &[
    SchemaEntry {
        name: "device-model",
        description: "JSON schema for VDS4E declarative device models (model/device.yaml)",
        uri: "vds://schemas/device-model",
        content: include_str!("../../../schemas/device-model.schema.json"),
    },
    SchemaEntry {
        name: "device-package",
        description: "JSON schema for VDS4E device package manifests (device-package.yaml)",
        uri: "vds://schemas/device-package",
        content: include_str!("../../../schemas/device-package.schema.json"),
    },
    SchemaEntry {
        name: "scenario",
        description: "JSON schema for VDS4E headless and live test scenarios",
        uri: "vds://schemas/scenario",
        content: include_str!("../../../schemas/scenario.schema.json"),
    },
    SchemaEntry {
        name: "server-config",
        description: "JSON schema for VDS4E server configuration (vds-server.yaml)",
        uri: "vds://schemas/server-config",
        content: include_str!("../../../schemas/server-config.schema.json"),
    },
    SchemaEntry {
        name: "topology",
        description: "JSON schema for VDS4E cross-device signal topology (topology.yaml)",
        uri: "vds://schemas/topology",
        content: include_str!("../../../schemas/topology.schema.json"),
    },
];

/// Looks up an embedded schema by resource URI.
#[must_use]
pub fn find_by_uri(uri: &str) -> Option<&'static SchemaEntry> {
    SCHEMAS.iter().find(|entry| entry.uri == uri)
}

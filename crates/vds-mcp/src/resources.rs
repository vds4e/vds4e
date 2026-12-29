//! MCP resources (`vds://...`) and resource templates.

use serde_json::{Value, json};

use crate::{
    http_client::{ControlClient, encode_component},
    protocol::{ResourceDefinition, ResourceTemplate},
    schemas,
};

/// Returns all static resources exposed by VDS4E MCP.
#[must_use]
pub fn list() -> Vec<ResourceDefinition> {
    let mut items = vec![
        ResourceDefinition {
            uri: "vds://devices".to_owned(),
            name: "Runtime devices".to_owned(),
            description: "Current virtual device instances registered in vds-server".to_owned(),
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "vds://adapters".to_owned(),
            name: "Host adapters".to_owned(),
            description: "Configured Linux host adapters, bindings, endpoints, and status"
                .to_owned(),
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "vds://topology".to_owned(),
            name: "Board topology".to_owned(),
            description: "Cross-device signal connections (e.g. DRDY/IRQ to GPIO lines)".to_owned(),
            mime_type: "application/json",
        },
    ];
    for entry in schemas::SCHEMAS {
        items.push(ResourceDefinition {
            uri: entry.uri.to_owned(),
            name: format!("Schema: {}", entry.name),
            description: entry.description.to_owned(),
            mime_type: "application/json",
        });
    }
    items
}

/// Returns resource templates exposed by VDS4E MCP.
#[must_use]
pub fn templates() -> Vec<ResourceTemplate> {
    vec![ResourceTemplate {
        uri_template: "vds://devices/{id}/registers",
        name: "Device registers",
        description: "Live register metadata, bitfields, and current values for a runtime device",
        mime_type: "application/json",
    }]
}

/// Reads a single resource URI.
///
/// # Errors
/// Returns an error string when the URI is unknown or `vds-server` fails.
pub async fn read(client: &ControlClient, uri: &str) -> Result<Value, String> {
    if let Some(schema) = schemas::find_by_uri(uri) {
        return Ok(json!({
            "contents": [{
                "uri": schema.uri,
                "mimeType": "application/json",
                "text": schema.content,
            }]
        }));
    }

    let payload = match uri {
        "vds://devices" => client
            .get("/api/v1/devices")
            .await
            .map_err(|err| err.to_string())?,
        "vds://adapters" => client
            .get("/api/v1/adapters")
            .await
            .map_err(|err| err.to_string())?,
        "vds://topology" => client
            .get("/api/v1/topology")
            .await
            .map_err(|err| err.to_string())?,
        other => {
            if let Some(device_id) = other
                .strip_prefix("vds://devices/")
                .and_then(|rest| rest.strip_suffix("/registers"))
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                let path = format!("/api/v1/devices/{}/registers", encode_component(device_id));
                client.get(&path).await.map_err(|err| err.to_string())?
            } else {
                return Err(format!("unknown resource URI: {other}"));
            }
        }
    };

    let text = serde_json::to_string_pretty(&payload).map_err(|err| err.to_string())?;
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": text,
        }]
    }))
}

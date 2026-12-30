//! MCP tool definitions and dispatchers for VDS4E.

use std::{path::Path, time::Duration};

use serde_json::{Map, Value, json};

use crate::{
    events::EventBuffer,
    http_client::{ControlClient, encode_component},
    offline,
    protocol::{CallToolResult, ToolAnnotations, ToolDefinition},
    server::McpConfig,
};

const MUTATING_TOOLS: &[&str] = &[
    "vds_create_device",
    "vds_write_register",
    "vds_reset_device",
    "vds_set_fault",
    "vds_apply_flow",
    "vds_adapter_manage",
    "vds_adapter_load",
    "vds_run_scenario",
];

fn all_tools() -> Vec<ToolDefinition> {
    vec![
        // --- Read-only live inspection tools ---
        ToolDefinition {
            name: "vds_health",
            description: "Check vds-server health, event store status, host telemetry, and virtual clock.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_list_devices",
            description: "List active runtime virtual devices and loaded device model templates.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_get_device",
            description: "Inspect one runtime virtual device including commands, state, and behavior flow.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Runtime device ID" }
                },
                "required": ["device_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_get_registers",
            description: "Read register metadata, bitfields, current values, and write_event triggers for a device.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Runtime device ID" }
                },
                "required": ["device_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_list_adapters",
            description: "List configured Linux host adapters, bindings, endpoints (/dev/*), and error state.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_list_faults",
            description: "List all runtime fault definitions across virtual devices and whether each is enabled.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_get_topology",
            description: "Inspect the attached cross-device signal topology (e.g. DRDY/IRQ to GPIO lines).",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_get_telemetry",
            description: "Fetch 60-second transaction-derived bus telemetry per runtime device.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_query_events",
            description: "Query recent domain events buffered from /api/v1/events (transactions, register R/W, state transitions, faults).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Optional device ID filter" },
                    "event_type": { "type": "string", "description": "Optional event_type filter (e.g. transaction_completed, register_write, fault_triggered)" },
                    "since_event_id": { "type": "integer", "minimum": 0, "description": "Return only events with event_id strictly greater than this cursor" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Maximum events to return (default 50, max 500)" }
                },
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_list_packages",
            description: "List installed device packages and any load errors.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_list_scenarios",
            description: "List configured test scenarios available on vds-server.",
            input_schema: empty_schema(),
            annotations: ToolAnnotations::read_only(),
        },
        // --- Control live tools ---
        ToolDefinition {
            name: "vds_create_device",
            description: "Create a new runtime virtual device instance from a loaded template.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "template_id": { "type": "string", "description": "Loaded device template ID" },
                    "device_id": { "type": "string", "description": "New runtime device ID" }
                },
                "required": ["template_id", "device_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, false),
        },
        ToolDefinition {
            name: "vds_write_register",
            description: "Write a register value through the VDS4E control plane.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Runtime device ID" },
                    "address": { "type": "integer", "minimum": 0, "description": "Decimal register address" },
                    "value": { "type": "integer", "minimum": 0, "description": "Register value to write" }
                },
                "required": ["device_id", "address", "value"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, true),
        },
        ToolDefinition {
            name: "vds_reset_device",
            description: "Reset a runtime virtual device to its initial register and state-machine values.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Runtime device ID" }
                },
                "required": ["device_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, true),
        },
        ToolDefinition {
            name: "vds_set_fault",
            description: "Enable or disable a declared fault definition on a runtime device.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "fault_id": { "type": "string", "description": "Fault definition ID" },
                    "enabled": { "type": "boolean", "description": "true to enable, false to disable" },
                    "device_id": { "type": "string", "description": "Optional device ID when multiple devices declare the same fault_id" }
                },
                "required": ["fault_id", "enabled"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, true),
        },
        ToolDefinition {
            name: "vds_apply_flow",
            description: "Hot-apply a behavior flow JSON object to a running device, or revert to the packaged flow when remove=true.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Runtime device ID" },
                    "flow": { "type": "object", "description": "Behavior flow document (required unless remove=true)" },
                    "remove": { "type": "boolean", "default": false, "description": "Set true to drop the applied flow and restore the packaged one" }
                },
                "required": ["device_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, true),
        },
        ToolDefinition {
            name: "vds_adapter_manage",
            description: "Create, delete, bind, unbind, or unload a host adapter. Use vds_adapter_load to load an endpoint.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["create", "delete", "bind", "unbind", "unload"]
                    },
                    "adapter_id": { "type": "string", "description": "Adapter ID" },
                    "name": { "type": "string", "description": "Display name (for create)" },
                    "bus_type": {
                        "type": "string",
                        "enum": ["spi", "i2c", "gpio", "uart", "ethernet"],
                        "description": "Bus type (for create)"
                    },
                    "bus_number": { "type": "integer", "minimum": 0, "description": "Bus number (for create, non-GPIO)" },
                    "line_count": { "type": "integer", "minimum": 1, "maximum": 1024, "description": "GPIO line count (for create, GPIO only)" },
                    "device_id": { "type": "string", "description": "Runtime device ID (for bind/unbind)" },
                    "endpoint": { "type": "integer", "minimum": 0, "description": "Chip select or decimal I2C address (for bind)" }
                },
                "required": ["action", "adapter_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(true, false),
        },
        ToolDefinition {
            name: "vds_adapter_load",
            description: "Load a host adapter's Linux endpoint. UART PTY works by default; SPI/I2C/GPIO/Ethernet require --allow-privileged-adapters.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "adapter_id": { "type": "string", "description": "Adapter ID to load" }
                },
                "required": ["adapter_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, true),
        },
        ToolDefinition {
            name: "vds_run_scenario",
            description: "Run a scenario on vds-server using isolated virtual clock and device instances.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scenario_id": { "type": "string", "description": "Scenario ID" },
                    "scenario_body": { "type": "object", "description": "Optional inline scenario JSON document (ID must match scenario_id)" },
                    "revision": { "type": "integer", "minimum": 1, "default": 1 },
                    "wait": { "type": "boolean", "default": true, "description": "Wait for completion and return the full result" },
                    "timeout_ms": { "type": "integer", "minimum": 100, "maximum": 120_000, "default": 30_000 }
                },
                "required": ["scenario_id"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::mutating(false, false),
        },
        // --- Offline authoring tools ---
        ToolDefinition {
            name: "vds_validate_package",
            description: "Offline: validate a local device package directory (manifest, model, behavior flow, and runtime instantiation).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the device package directory" }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_run_headless_scenario",
            description: "Offline: run a YAML scenario file headlessly with a manual virtual clock and return JSON results plus coverage.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scenario_path": { "type": "string", "description": "Path to the scenario YAML file" },
                    "config_path": { "type": "string", "description": "Optional path to vds-server.yaml" }
                },
                "required": ["scenario_path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_import_dts",
            description: "Offline: parse a Linux Device Tree source (.dts) file and return a virtual board draft preview.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "source_path": { "type": "string", "description": "Path to the .dts file" },
                    "include_disabled": { "type": "boolean", "default": false, "description": "Include nodes whose status is not 'okay'" }
                },
                "required": ["source_path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolDefinition {
            name: "vds_import_svd",
            description: "Offline: parse a CMSIS-SVD (.svd) file and preview drafted I2C register device models as YAML.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "source_path": { "type": "string", "description": "Path to the .svd file" },
                    "peripherals": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of peripheral names to draft (default: all draftable)"
                    }
                },
                "required": ["source_path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations::read_only(),
        },
    ]
}

/// Lists tools visible under the active server configuration.
#[must_use]
pub fn list(config: &McpConfig) -> Vec<ToolDefinition> {
    all_tools()
        .into_iter()
        .filter(|tool| !(config.read_only && MUTATING_TOOLS.contains(&tool.name)))
        .collect()
}

/// Executes one MCP tool call.
#[allow(clippy::too_many_lines)]
pub async fn call(
    name: &str,
    args: &Map<String, Value>,
    config: &McpConfig,
    client: &ControlClient,
    events: &EventBuffer,
) -> CallToolResult {
    if config.read_only && MUTATING_TOOLS.contains(&name) {
        return CallToolResult::error(
            "read_only_mode",
            format!("tool '{name}' is disabled because the MCP server is running with --read-only"),
        );
    }

    match name {
        "vds_health" => {
            match tokio::try_join!(client.get("/api/v1/health"), client.get("/api/v1/clock")) {
                Ok((health, clock)) => CallToolResult::json(json!({
                    "health": health,
                    "clock": clock,
                })),
                Err(err) => CallToolResult::error(err.code(), err.to_string()),
            }
        }
        "vds_list_devices" => match tokio::try_join!(
            client.get("/api/v1/devices"),
            client.get("/api/v1/device-models")
        ) {
            Ok((devices, models)) => CallToolResult::json(json!({
                "devices": devices,
                "device_models": models,
            })),
            Err(err) => CallToolResult::error(err.code(), err.to_string()),
        },
        "vds_get_device" => handle_get_device(client, args).await,
        "vds_get_registers" => {
            let Some(device_id) = req_str(args, "device_id") else {
                return missing_param("device_id");
            };
            let path = format!("/api/v1/devices/{}/registers", encode_component(device_id));
            get_json(client, &path).await
        }
        "vds_list_adapters" => get_json(client, "/api/v1/adapters").await,
        "vds_list_faults" => get_json(client, "/api/v1/faults").await,
        "vds_get_topology" => get_json(client, "/api/v1/topology").await,
        "vds_get_telemetry" => get_json(client, "/api/v1/telemetry/buses").await,
        "vds_query_events" => {
            let device_id = opt_str(args, "device_id");
            let event_type = opt_str(args, "event_type");
            let since = args.get("since_event_id").and_then(Value::as_u64);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .and_then(|val| usize::try_from(val).ok());
            CallToolResult::json(events.query(device_id, event_type, since, limit))
        }
        "vds_list_packages" => get_json(client, "/api/v1/device-packages").await,
        "vds_list_scenarios" => get_json(client, "/api/v1/scenarios").await,
        "vds_create_device" => {
            let (Some(template_id), Some(device_id)) =
                (req_str(args, "template_id"), req_str(args, "device_id"))
            else {
                return CallToolResult::error(
                    "invalid_params",
                    "both 'template_id' and 'device_id' are required",
                );
            };
            let body = json!({ "template_id": template_id, "device_id": device_id });
            match client.post("/api/v1/devices", Some(&body)).await {
                Ok(value) => CallToolResult::json(value),
                Err(err) => CallToolResult::error(err.code(), err.to_string()),
            }
        }
        "vds_write_register" => {
            let Some(device_id) = req_str(args, "device_id") else {
                return missing_param("device_id");
            };
            let (Some(address), Some(value)) = (
                args.get("address").and_then(Value::as_u64),
                args.get("value").and_then(Value::as_u64),
            ) else {
                return CallToolResult::error(
                    "invalid_params",
                    "both integer 'address' and 'value' are required",
                );
            };
            let path = format!(
                "/api/v1/devices/{}/registers/{address}",
                encode_component(device_id)
            );
            let body = json!({ "value": value });
            match client.post(&path, Some(&body)).await {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error(err.code(), err.to_string()),
            }
        }
        "vds_reset_device" => {
            let Some(device_id) = req_str(args, "device_id") else {
                return missing_param("device_id");
            };
            let path = format!("/api/v1/devices/{}/reset", encode_component(device_id));
            match client.post(&path, None).await {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error(err.code(), err.to_string()),
            }
        }
        "vds_set_fault" => handle_set_fault(client, args).await,
        "vds_apply_flow" => handle_apply_flow(client, args).await,
        "vds_adapter_manage" => handle_adapter_manage(client, args).await,
        "vds_adapter_load" => handle_adapter_load(client, config, args).await,
        "vds_run_scenario" => handle_run_scenario(client, args).await,
        "vds_validate_package" => {
            let Some(path) = req_str(args, "path") else {
                return missing_param("path");
            };
            match offline::validate_package(Path::new(path)) {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error("invalid_package", err),
            }
        }
        "vds_run_headless_scenario" => {
            let Some(scenario_path) = req_str(args, "scenario_path") else {
                return missing_param("scenario_path");
            };
            let config_path = opt_str(args, "config_path").map(Path::new);
            match offline::run_headless_scenario(Path::new(scenario_path), config_path) {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error("scenario_failed", err),
            }
        }
        "vds_import_dts" => {
            let Some(source_path) = req_str(args, "source_path") else {
                return missing_param("source_path");
            };
            let include_disabled = args
                .get("include_disabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match offline::import_dts(Path::new(source_path), include_disabled) {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error("import_dts_failed", err),
            }
        }
        "vds_import_svd" => {
            let Some(source_path) = req_str(args, "source_path") else {
                return missing_param("source_path");
            };
            let peripherals: Vec<String> = args
                .get("peripherals")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            match offline::import_svd(Path::new(source_path), &peripherals) {
                Ok(result) => CallToolResult::json(result),
                Err(err) => CallToolResult::error("import_svd_failed", err),
            }
        }
        other => CallToolResult::error("unknown_tool", format!("unknown tool '{other}'")),
    }
}

async fn handle_get_device(client: &ControlClient, args: &Map<String, Value>) -> CallToolResult {
    let Some(device_id) = req_str(args, "device_id") else {
        return missing_param("device_id");
    };
    let encoded = encode_component(device_id);
    let device = match client.get(&format!("/api/v1/devices/{encoded}")).await {
        Ok(value) => value,
        Err(err) => return CallToolResult::error(err.code(), err.to_string()),
    };
    let commands = client
        .get(&format!("/api/v1/devices/{encoded}/commands"))
        .await
        .ok();
    let state = client
        .get(&format!("/api/v1/devices/{encoded}/state"))
        .await
        .ok();
    let flow = client
        .get(&format!("/api/v1/devices/{encoded}/flow"))
        .await
        .ok();
    CallToolResult::json(json!({
        "device": device,
        "commands": commands,
        "state": state,
        "flow": flow,
    }))
}

async fn handle_set_fault(client: &ControlClient, args: &Map<String, Value>) -> CallToolResult {
    let Some(fault_id) = req_str(args, "fault_id") else {
        return missing_param("fault_id");
    };
    let Some(enabled) = args.get("enabled").and_then(Value::as_bool) else {
        return missing_param("enabled");
    };
    let action = if enabled { "enable" } else { "disable" };
    let mut path = format!("/api/v1/faults/{}/{action}", encode_component(fault_id));
    if let Some(device_id) = opt_str(args, "device_id") {
        path.push_str("?device_id=");
        path.push_str(&encode_component(device_id));
    }
    match client.post(&path, None).await {
        Ok(_) => CallToolResult::json(json!({
            "fault_id": fault_id,
            "device_id": opt_str(args, "device_id"),
            "enabled": enabled,
        })),
        Err(err) => CallToolResult::error(err.code(), err.to_string()),
    }
}

async fn handle_apply_flow(client: &ControlClient, args: &Map<String, Value>) -> CallToolResult {
    let Some(device_id) = req_str(args, "device_id") else {
        return missing_param("device_id");
    };
    let remove = args.get("remove").and_then(Value::as_bool).unwrap_or(false);
    let path = format!("/api/v1/devices/{}/flow", encode_component(device_id));
    if remove {
        return match client.delete(&path).await {
            Ok(result) => CallToolResult::json(json!({
                "device_id": device_id,
                "removed": true,
                "response": result,
            })),
            Err(err) => CallToolResult::error(err.code(), err.to_string()),
        };
    }
    let Some(flow) = args.get("flow") else {
        return missing_param("flow");
    };
    match client.put(&path, Some(flow)).await {
        Ok(result) => CallToolResult::json(result),
        Err(err) => CallToolResult::error(err.code(), err.to_string()),
    }
}

async fn handle_adapter_manage(
    client: &ControlClient,
    args: &Map<String, Value>,
) -> CallToolResult {
    let Some(action) = req_str(args, "action") else {
        return missing_param("action");
    };
    let Some(adapter_id) = req_str(args, "adapter_id") else {
        return missing_param("adapter_id");
    };
    let encoded = encode_component(adapter_id);

    let outcome = match action {
        "create" => {
            let Some(bus_type) = req_str(args, "bus_type") else {
                return missing_param("bus_type");
            };
            let name = opt_str(args, "name").unwrap_or(adapter_id);
            let mut body = json!({
                "id": adapter_id,
                "name": name,
                "bus_type": bus_type,
            });
            if bus_type == "gpio" {
                let Some(line_count) = args.get("line_count").and_then(Value::as_u64) else {
                    return missing_param("line_count");
                };
                body["line_count"] = json!(line_count);
            } else {
                let Some(bus_number) = args.get("bus_number").and_then(Value::as_u64) else {
                    return missing_param("bus_number");
                };
                body["bus_number"] = json!(bus_number);
            }
            client.post("/api/v1/adapters", Some(&body)).await
        }
        "delete" => client.delete(&format!("/api/v1/adapters/{encoded}")).await,
        "bind" => {
            let Some(device_id) = req_str(args, "device_id") else {
                return missing_param("device_id");
            };
            let endpoint = args.get("endpoint").and_then(Value::as_u64).unwrap_or(0);
            let body = json!({ "device_id": device_id, "endpoint": endpoint });
            client
                .post(&format!("/api/v1/adapters/{encoded}/bindings"), Some(&body))
                .await
        }
        "unbind" => {
            let Some(device_id) = req_str(args, "device_id") else {
                return missing_param("device_id");
            };
            client
                .delete(&format!(
                    "/api/v1/adapters/{encoded}/bindings/{}",
                    encode_component(device_id)
                ))
                .await
        }
        "unload" => {
            client
                .post(&format!("/api/v1/adapters/{encoded}/unload"), None)
                .await
        }
        other => {
            return CallToolResult::error(
                "invalid_params",
                format!(
                    "unknown adapter action '{other}'; expected create, delete, bind, unbind, or unload"
                ),
            );
        }
    };

    match outcome {
        Ok(value) => CallToolResult::json(value),
        Err(err) => CallToolResult::error(err.code(), err.to_string()),
    }
}

async fn handle_adapter_load(
    client: &ControlClient,
    config: &McpConfig,
    args: &Map<String, Value>,
) -> CallToolResult {
    let Some(adapter_id) = req_str(args, "adapter_id") else {
        return missing_param("adapter_id");
    };
    let adapters = match client.get("/api/v1/adapters").await {
        Ok(value) => value,
        Err(err) => return CallToolResult::error(err.code(), err.to_string()),
    };
    let Some(adapter) = adapters.as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(adapter_id))
    }) else {
        return CallToolResult::error(
            "adapter_not_found",
            format!("adapter '{adapter_id}' was not found"),
        );
    };
    let bus_type = adapter
        .get("bus_type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if bus_type != "uart" && !config.allow_privileged_adapters {
        return CallToolResult::error(
            "privileged_adapter_blocked",
            format!(
                "loading '{bus_type}' adapter '{adapter_id}' requires host privileges and is disabled by default; restart MCP with --allow-privileged-adapters to allow it"
            ),
        );
    }
    let path = format!("/api/v1/adapters/{}/load", encode_component(adapter_id));
    match client.post(&path, None).await {
        Ok(value) => CallToolResult::json(value),
        Err(err) => CallToolResult::error(err.code(), err.to_string()),
    }
}

async fn handle_run_scenario(client: &ControlClient, args: &Map<String, Value>) -> CallToolResult {
    let Some(scenario_id) = req_str(args, "scenario_id") else {
        return missing_param("scenario_id");
    };
    let revision = args.get("revision").and_then(Value::as_u64).unwrap_or(1);
    let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(true);
    let timeout_ms = args
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(30_000)
        .clamp(100, 120_000);
    let path = format!(
        "/api/v1/scenarios/{}/run?revision={revision}",
        encode_component(scenario_id)
    );
    let run = match client.post(&path, args.get("scenario_body")).await {
        Ok(value) => value,
        Err(err) => return CallToolResult::error(err.code(), err.to_string()),
    };
    if !wait {
        return CallToolResult::json(run);
    }
    let Some(run_id) = run.get("run_id").and_then(Value::as_str).map(str::to_owned) else {
        return CallToolResult::json(run);
    };
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let run_path = format!("/api/v1/runs/{}", encode_component(&run_id));
    loop {
        let status_obj = match client.get(&run_path).await {
            Ok(value) => value,
            Err(err) => return CallToolResult::error(err.code(), err.to_string()),
        };
        let status = status_obj
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if matches!(status, "passed" | "failed" | "cancelled" | "timed_out") {
            let result = client
                .get(&format!("{run_path}/result"))
                .await
                .unwrap_or(Value::Null);
            return CallToolResult::json(json!({
                "run": status_obj,
                "result": result,
            }));
        }
        if tokio::time::Instant::now() >= deadline {
            return CallToolResult::json(json!({
                "run": status_obj,
                "timed_out_waiting": true,
            }));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn get_json(client: &ControlClient, path: &str) -> CallToolResult {
    match client.get(path).await {
        Ok(value) => CallToolResult::json(value),
        Err(err) => CallToolResult::error(err.code(), err.to_string()),
    }
}

fn empty_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

fn req_str<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|val| !val.trim().is_empty())
}

fn opt_str<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|val| !val.trim().is_empty())
}

fn missing_param(name: &str) -> CallToolResult {
    CallToolResult::error(
        "invalid_params",
        format!("required parameter '{name}' is missing or invalid"),
    )
}

//! Reusable MCP prompt workflows for embedded debugging and authoring.

use serde_json::{Map, Value, json};

use crate::protocol::{PromptArgument, PromptDefinition};

/// Returns all prompts exposed by VDS4E MCP.
#[must_use]
pub fn list() -> Vec<PromptDefinition> {
    vec![
        PromptDefinition {
            name: "debug-bus-issue",
            description: "Investigate SPI, I2C, GPIO, UART, or Ethernet issues on a VDS4E virtual device",
            arguments: vec![PromptArgument {
                name: "device_id",
                description: "Target runtime device ID to inspect (optional)",
                required: false,
            }],
        },
        PromptDefinition {
            name: "author-device-package",
            description: "Draft and validate a declarative VDS4E device package from a datasheet, DTS, or SVD",
            arguments: vec![
                PromptArgument {
                    name: "bus",
                    description: "Target bus: spi, i2c, gpio, uart, or ethernet (optional)",
                    required: false,
                },
                PromptArgument {
                    name: "part_name",
                    description: "Component or sensor part name (optional)",
                    required: false,
                },
            ],
        },
        PromptDefinition {
            name: "fault-resilience-test",
            description: "Inject a fault into a VDS4E device, verify application recovery, and disable the fault",
            arguments: vec![
                PromptArgument {
                    name: "device_id",
                    description: "Target runtime device ID (optional)",
                    required: false,
                },
                PromptArgument {
                    name: "fault_id",
                    description: "Fault definition ID to inject (optional)",
                    required: false,
                },
            ],
        },
    ]
}

/// Renders one prompt by name with optional arguments.
///
/// # Errors
/// Returns an error when the prompt name is unknown.
pub fn get(name: &str, arguments: Option<&Map<String, Value>>) -> Result<Value, String> {
    let arg = |key: &str| {
        arguments
            .and_then(|map| map.get(key))
            .and_then(Value::as_str)
            .filter(|val| !val.trim().is_empty())
    };

    match name {
        "debug-bus-issue" => {
            let target = arg("device_id").unwrap_or("<target device>");
            Ok(json!({
                "description": "Diagnose a virtual peripheral communication issue",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!(
                            "Diagnose the bus issue on VDS4E device `{target}`:\n\
                             1. Call `vds_health` and `vds_list_adapters` to confirm the server and host adapter endpoint are loaded.\n\
                             2. Call `vds_get_device` and `vds_get_registers` for `{target}` to inspect state, commands, and register bitfields.\n\
                             3. Call `vds_query_events` filtered to `{target}` to inspect recent transactions, register writes, state transitions, and faults.\n\
                             4. Summarize the root cause (address/mode mismatch, missing write_event trigger, active fault, or wrong register bit) and suggest the minimal fix."
                        )
                    }
                }]
            }))
        }
        "author-device-package" => {
            let bus = arg("bus").unwrap_or("i2c");
            let part = arg("part_name").unwrap_or("<part name>");
            Ok(json!({
                "description": "Author and validate a declarative VDS4E device package",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!(
                            "Create a declarative VDS4E device package for `{part}` on bus `{bus}`:\n\
                             1. Read `vds://schemas/device-package` and `vds://schemas/device-model` to match the exact schema.\n\
                             2. If a `.dts` or `.svd` file is available, preview it first with `vds_import_dts` or `vds_import_svd`.\n\
                             3. Write `device-package.yaml` and `model/device.yaml` (plus optional behavior flow and scenario YAML).\n\
                             4. Run `vds_validate_package` and fix any issues until `valid` and `runtime_validated` are both `true`."
                        )
                    }
                }]
            }))
        }
        "fault-resilience-test" => {
            let device = arg("device_id").unwrap_or("<device_id>");
            let fault = arg("fault_id").unwrap_or("<fault_id>");
            Ok(json!({
                "description": "Run a fault-injection resilience test",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!(
                            "Test fault resilience on VDS4E device `{device}` using fault `{fault}`:\n\
                             1. Call `vds_list_faults` to confirm the fault ID, trigger, and action.\n\
                             2. Enable the fault with `vds_set_fault` (`enabled: true`).\n\
                             3. Run the scenario (`vds_run_scenario`) or guide me to run the application under test, then inspect `vds_query_events` for `fault_triggered`.\n\
                             4. Disable the fault (`enabled: false`), reset the device if needed (`vds_reset_device`), and verify recovery."
                        )
                    }
                }]
            }))
        }
        other => Err(format!("unknown prompt: {other}")),
    }
}

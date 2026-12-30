//! Offline authoring, validation, import, and headless scenario tools.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use vds_core::{
    clock::ManualClock,
    config::ServerConfig,
    device_package::{DeviceBusKind, DevicePackage},
};
use vds_importer::{SvdDevice, export_model_yaml, import_dts_file};
use vds_scenario::{RegistryRuntime, ScenarioDocument, ScenarioExecutor};

const DEFAULT_CONFIG_PATH: &str = "config/vds-server.yaml";
const SYSTEM_CONFIG_PATH: &str = "/etc/vds4e/vds-server.yaml";

const fn has_runtime(bus: DeviceBusKind) -> bool {
    matches!(
        bus,
        DeviceBusKind::Spi
            | DeviceBusKind::I2c
            | DeviceBusKind::Gpio
            | DeviceBusKind::Uart
            | DeviceBusKind::Ethernet
    )
}

/// Validates a local device package directory (manifest, runtime model, flow,
/// and driver instantiation).
///
/// # Errors
/// Returns an error message explaining why the package is invalid.
pub fn validate_package(path: &Path) -> Result<Value, String> {
    let package = DevicePackage::load(path).map_err(|error| error.to_string())?;
    let manifest = package.manifest();
    let bus = manifest.spec.bus.kind;
    let runtime_validated = has_runtime(bus);
    if runtime_validated {
        load_runtime_model(&package)?;
    }
    let scenarios = package
        .scenario_paths()
        .map_err(|error| error.to_string())?
        .len();
    let behavior_flow = package
        .behavior_flow_path()
        .map(|flow_path| flow_path.display().to_string());
    Ok(json!({
        "schema_version": 1,
        "valid": true,
        "id": manifest.metadata.id,
        "version": manifest.metadata.version,
        "bus": bus.as_str(),
        "driver": manifest.spec.runtime.driver,
        "model": package.model_path().display().to_string(),
        "runtime_validated": runtime_validated,
        "scenarios": scenarios,
        "behavior_flow": behavior_flow,
    }))
}

fn load_runtime_model(package: &DevicePackage) -> Result<(), String> {
    let mut model =
        vds_importer::DeviceModel::load(package.model_path()).map_err(|error| error.to_string())?;
    if let Some(flow_path) = package.behavior_flow_path() {
        let yaml = fs::read_to_string(&flow_path).map_err(|error| {
            format!(
                "failed to read behavior flow '{}': {error}",
                flow_path.display()
            )
        })?;
        model
            .apply_behavior_flow(&yaml, package.root())
            .map_err(|error| error.to_string())?;
    }
    let manifest = package.manifest();
    if manifest.metadata.id != model.device.id {
        return Err(format!(
            "device package '{}' metadata.id does not match model device.id '{}'",
            manifest.metadata.id, model.device.id
        ));
    }
    if manifest.spec.bus.kind.as_str() != model.device.bus {
        return Err(format!(
            "device package '{}' declares bus '{}' but its model declares '{}'",
            manifest.metadata.id,
            manifest.spec.bus.kind.as_str(),
            model.device.bus
        ));
    }
    if manifest.spec.runtime.driver != model.device.model {
        return Err(format!(
            "device package '{}' declares runtime driver '{}' but its model declares '{}'",
            manifest.metadata.id, manifest.spec.runtime.driver, model.device.model
        ));
    }
    let clock = Arc::new(ManualClock::default());
    match model.device.bus.as_str() {
        "ethernet" => model.into_ethernet_device().map(|_| ()),
        "gpio" => model.into_gpio_device().map(|_| ()),
        "i2c" if model.device.model == "at24c-eeprom" => {
            model.into_at24c_device_with_clock(clock).map(|_| ())
        }
        "i2c" => model.into_i2c_device_with_clock(clock).map(|_| ()),
        "uart" => model.into_uart_device().map(|_| ()),
        _ => model.into_spi_device_with_clock(clock).map(|_| ()),
    }
    .map_err(|error| error.to_string())
}

/// Runs a YAML scenario headlessly with a manual virtual clock.
///
/// # Errors
/// Returns an error if the scenario or server config cannot be loaded.
pub fn run_headless_scenario(
    scenario_path: &Path,
    config_path: Option<&Path>,
) -> Result<Value, String> {
    let yaml = fs::read_to_string(scenario_path).map_err(|error| {
        format!(
            "failed to read scenario '{}': {error}",
            scenario_path.display()
        )
    })?;
    let document = ScenarioDocument::from_yaml(&yaml).map_err(|error| error.to_string())?;
    let resolved_config = resolve_config_path(config_path)?;
    let config = ServerConfig::load(&resolved_config).map_err(|error| error.to_string())?;
    let clock = Arc::new(ManualClock::default());
    let registry = vds_server::load_registry_with_clock(&config, clock.clone())
        .map_err(|error| error.to_string())?;
    let coverage = vds_server::load_coverage_targets(&config).map_err(|error| error.to_string())?;
    let runtime = RegistryRuntime::new(Arc::new(registry), clock);
    let result = ScenarioExecutor::new(runtime)
        .with_coverage(Arc::new(coverage))
        .run(&document);
    let coverage_summary: Vec<Value> = result
        .coverage
        .iter()
        .flat_map(|cov| cov.devices.iter())
        .map(|device| {
            let metrics: serde_json::Map<String, Value> = device
                .metrics()
                .iter()
                .map(|(name, metric)| {
                    (
                        (*name).to_owned(),
                        json!({
                            "covered": metric.covered,
                            "total": metric.total,
                        }),
                    )
                })
                .collect();
            json!({
                "device_id": device.device_id,
                "metrics": metrics,
            })
        })
        .collect();
    let result_json = serde_json::to_value(&result).map_err(|error| error.to_string())?;
    Ok(json!({
        "config_path": resolved_config.display().to_string(),
        "status": result_json.get("status").cloned().unwrap_or(Value::Null),
        "coverage_summary": coverage_summary,
        "result": result_json,
    }))
}

fn resolve_config_path(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    let local = Path::new(DEFAULT_CONFIG_PATH);
    if local.is_file() {
        return Ok(local.to_path_buf());
    }
    let system = Path::new(SYSTEM_CONFIG_PATH);
    if system.is_file() {
        return Ok(system.to_path_buf());
    }
    Err(format!(
        "no server config found; pass config_path or create {DEFAULT_CONFIG_PATH}"
    ))
}

/// Parses a Device Tree source file and returns a virtual board draft preview.
///
/// # Errors
/// Returns an error if the DTS file cannot be read or parsed.
pub fn import_dts(source_path: &Path, include_disabled: bool) -> Result<Value, String> {
    let draft = import_dts_file(source_path)
        .map_err(|error| format!("failed to import '{}': {error}", source_path.display()))?;
    let mut devices = Vec::new();
    let mut skipped = Vec::new();
    for device in &draft.devices {
        if !include_disabled && device.status != "okay" && !device.status.is_empty() {
            skipped.push(json!({
                "id": device.id,
                "status": device.status,
                "reason": "status is not okay",
            }));
            continue;
        }
        devices.push(device);
    }
    Ok(json!({
        "board": draft.name,
        "bus_count": draft.buses.len(),
        "device_count": devices.len(),
        "skipped_count": skipped.len(),
        "buses": draft.buses,
        "devices": devices,
        "skipped": skipped,
    }))
}

/// Parses a CMSIS-SVD file and returns peripheral summaries and YAML model
/// previews without modifying the filesystem.
///
/// # Errors
/// Returns an error if the SVD file cannot be read or parsed, or if a named
/// peripheral does not exist.
pub fn import_svd(source_path: &Path, peripherals: &[String]) -> Result<Value, String> {
    let device = SvdDevice::from_file(source_path)
        .map_err(|error| format!("failed to import '{}': {error}", source_path.display()))?;
    let mut drafts = Vec::new();
    let mut skipped = Vec::new();

    if peripherals.is_empty() {
        for peripheral in &device.peripherals {
            match peripheral.to_device_model("i2c") {
                Ok(model) => {
                    let yaml_preview = export_model_yaml(&model).unwrap_or_default();
                    drafts.push(json!({
                        "peripheral": peripheral.name,
                        "group": peripheral.group_name,
                        "base_address": format!("0x{:x}", peripheral.base_address),
                        "register_count": peripheral.registers.len(),
                        "model_id": model.device.id,
                        "yaml_preview": yaml_preview,
                    }));
                }
                Err(reason) => skipped.push(json!({
                    "peripheral": peripheral.name,
                    "reason": reason.to_string(),
                })),
            }
        }
    } else {
        for name in peripherals {
            let Some(peripheral) = device
                .peripherals
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(name))
            else {
                return Err(format!(
                    "peripheral '{name}' was not found in '{}'",
                    source_path.display()
                ));
            };
            let model = peripheral
                .to_device_model("i2c")
                .map_err(|error| format!("peripheral '{name}' cannot be drafted: {error}"))?;
            let yaml_preview = export_model_yaml(&model).unwrap_or_default();
            drafts.push(json!({
                "peripheral": peripheral.name,
                "group": peripheral.group_name,
                "base_address": format!("0x{:x}", peripheral.base_address),
                "register_count": peripheral.registers.len(),
                "model_id": model.device.id,
                "yaml_preview": yaml_preview,
            }));
        }
    }

    Ok(json!({
        "device": device.name,
        "draft_count": drafts.len(),
        "skipped_count": skipped.len(),
        "drafts": drafts,
        "skipped": skipped,
    }))
}

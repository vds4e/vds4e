//! `device-package validate`: manifest, runtime model and behavior flow.

use std::{fs, path::Path, sync::Arc};

use serde::Serialize;
use vds_core::{
    clock::ManualClock,
    device_package::{DeviceBusKind, DevicePackage},
};

/// Whether the server has a runtime for the bus. A package for another bus can
/// be described, but the server refuses to load it.
pub const fn has_runtime(bus: DeviceBusKind) -> bool {
    match bus {
        DeviceBusKind::Spi
        | DeviceBusKind::I2c
        | DeviceBusKind::Gpio
        | DeviceBusKind::Uart
        | DeviceBusKind::Ethernet => true,
        DeviceBusKind::Can | DeviceBusKind::Usb | DeviceBusKind::Custom => false,
    }
}

/// Warns that a package for this bus cannot be used yet.
pub fn warn_without_runtime(bus: DeviceBusKind) {
    if !has_runtime(bus) {
        eprintln!(
            "warning: VDS4E has no {} runtime yet; the server cannot load this package",
            bus.as_str()
        );
    }
}

#[derive(Debug, Serialize)]
struct Validation {
    id: String,
    version: String,
    bus: &'static str,
    driver: String,
    model: String,
    runtime_validated: bool,
    scenarios: usize,
    behavior_flow: Option<String>,
}

/// Validates a package and prints the result.
///
/// # Errors
/// Returns the first problem found. With `json` it is also part of the document
/// on standard output.
pub fn run(path: &Path, json: bool) -> Result<(), String> {
    let result = check(path);
    if json {
        let mut document = match &result {
            Ok(validation) => {
                serde_json::to_value(validation).map_err(|error| error.to_string())?
            }
            Err(error) => serde_json::json!({ "error": error }),
        };
        document["schema_version"] = 1.into();
        document["valid"] = result.is_ok().into();
        crate::print_json(&document)?;
        return result.map(drop);
    }
    let Validation {
        id,
        version,
        bus,
        driver,
        model,
        runtime_validated,
        scenarios,
        behavior_flow,
    } = result?;
    println!("valid DevicePackage: {id} {version} ({bus}, driver {driver})");
    if runtime_validated {
        println!("model: {model} (runtime validated)");
    } else {
        println!("model: {model} (manifest only; no built-in runtime validator for {bus})");
    }
    println!("scenarios: {scenarios}");
    println!(
        "behavior flow: {}",
        behavior_flow.as_deref().unwrap_or("none")
    );
    Ok(())
}

fn check(path: &Path) -> Result<Validation, String> {
    let package = DevicePackage::load(path).map_err(|error| error.to_string())?;
    let manifest = package.manifest();
    let bus = manifest.spec.bus.kind;
    if has_runtime(bus) {
        load_runtime_model(&package)?;
    }
    warn_without_runtime(bus);
    Ok(Validation {
        id: manifest.metadata.id.clone(),
        version: manifest.metadata.version.clone(),
        bus: bus.as_str(),
        driver: manifest.spec.runtime.driver.clone(),
        model: package.model_path().display().to_string(),
        runtime_validated: has_runtime(bus),
        scenarios: package
            .scenario_paths()
            .map_err(|error| error.to_string())?
            .len(),
        behavior_flow: package
            .behavior_flow_path()
            .map(|path| path.display().to_string()),
    })
}

/// Loads the package's runtime device model (and optional behavior flow),
/// verifies manifest-to-model agreement, and instantiates the runtime driver.
///
/// # Errors
/// Returns the reason why the server would refuse the package.
pub fn load_runtime_model(package: &DevicePackage) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{args::NewArguments, scaffold};

    #[test]
    fn validate_rejects_package_with_invalid_runtime_model() {
        let dir = std::env::temp_dir().join(format!(
            "vds4e-device-package-invalid-model-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        scaffold::run(&NewArguments {
            path: dir.clone(),
            id: "broken-spi".to_owned(),
            name: "Broken SPI".to_owned(),
            bus: DeviceBusKind::Spi,
        })
        .expect("scaffold");
        // Manifest remains valid, but runtime model violates schema (empty commands for SPI).
        fs::write(
            dir.join("model/device.yaml"),
            "schema_version: 1\ndevice:\n  id: broken-spi\n  name: Broken SPI\n  bus: spi\n  model: generic-spi-command\n  commands: []\n",
        )
        .expect("overwrite model");
        assert!(
            DevicePackage::load(&dir).is_ok(),
            "manifest should remain valid"
        );
        let err = check(&dir).unwrap_err();
        assert!(
            !err.is_empty(),
            "validate must fail when runtime model is invalid"
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn every_bundled_package_is_valid() {
        let examples =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../device-models/examples");
        for entry in fs::read_dir(examples).unwrap() {
            let path = entry.unwrap().path();
            if path.join("device-package.yaml").is_file() {
                let validation = check(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
                assert!(validation.runtime_validated, "{path:?}");
            }
        }
    }
}

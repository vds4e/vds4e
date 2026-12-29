//! `device-package new`: package layout and starter models.

use std::fs;

use vds_core::device_package::{DeviceBusKind, DevicePackage};

use crate::{args::NewArguments, validate};

/// Creates a package that `device-package validate` accepts.
///
/// # Errors
/// Returns an error if the directory exists, a file cannot be written, or the
/// arguments do not form a valid package. A failed package is not left behind.
pub fn run(arguments: &NewArguments) -> Result<(), String> {
    let model = scaffold_model_yaml(arguments)?;
    if arguments.path.symlink_metadata().is_ok() {
        return Err(format!(
            "target package directory '{}' already exists",
            arguments.path.display()
        ));
    }
    let created = write_device_package(arguments, &model).and_then(|()| {
        let package = DevicePackage::load(&arguments.path).map_err(|error| error.to_string())?;
        if validate::has_runtime(arguments.bus) {
            validate::load_runtime_model(&package)?;
        }
        Ok(())
    });
    if let Err(error) = created {
        let _ = fs::remove_dir_all(&arguments.path);
        return Err(error);
    }
    println!("created {}", arguments.path.display());
    println!(
        "next: vds-cli device-package validate {}",
        arguments.path.display()
    );
    validate::warn_without_runtime(arguments.bus);
    Ok(())
}

/// Generates a schema-valid starter `model/device.yaml` for the requested bus.
fn scaffold_model_yaml(arguments: &NewArguments) -> Result<String, String> {
    let quoted_name = serde_json::to_string(&arguments.name).map_err(|error| error.to_string())?;
    // Quoted, so that an ID such as `123` stays a string.
    let id = serde_json::to_string(&arguments.id).map_err(|error| error.to_string())?;
    let bus = arguments.bus.as_str();
    let driver = package_driver(arguments.bus);
    let body = match arguments.bus {
        DeviceBusKind::Spi => {
            "  spi:\n    mode: 0\n    transfer_bits: 8\n  commands:\n    - name: PING\n      opcode: 0x00\n      response: [0x00]\n"
        }
        DeviceBusKind::I2c => {
            "  i2c:\n    register_address_bytes: 1\n    auto_increment: true\n  commands: []\n  registers:\n    - name: DEVICE_ID\n      address: 0x00\n      width_bits: 8\n      reset_value: 0x00\n      access: ro\n"
        }
        DeviceBusKind::Gpio => {
            "  gpio:\n    lines:\n      - offset: 0\n        name: GPIO0\n        direction: input\n  commands: []\n"
        }
        DeviceBusKind::Ethernet => {
            "  ethernet:\n    mac: \"02:56:44:53:00:01\"\n    ipv4: \"192.0.2.2\"\n  commands: []\n"
        }
        DeviceBusKind::Uart => {
            "  uart:\n    baud_rate: 115200\n    data_bits: 8\n    stop_bits: 1\n    parity: none\n    responses:\n      - request: [80, 73, 78, 71, 13, 10]\n        response: [80, 79, 78, 71, 13, 10]\n  commands: []\n"
        }
        DeviceBusKind::Can | DeviceBusKind::Usb | DeviceBusKind::Custom => "  commands: []\n",
    };
    Ok(format!(
        "# Implement the {bus} runtime model contract for this package.\nschema_version: 1\ndevice:\n  id: {id}\n  name: {quoted_name}\n  bus: {bus}\n  model: {driver}\n{body}"
    ))
}

/// Runtime driver the scaffold declares for a bus.
const fn package_driver(bus: DeviceBusKind) -> &'static str {
    match bus {
        DeviceBusKind::Spi => "generic-spi-command",
        DeviceBusKind::I2c => "generic-i2c-register",
        DeviceBusKind::Gpio => "generic-gpio-bank",
        DeviceBusKind::Ethernet => "generic-ethernet-host",
        DeviceBusKind::Uart => "generic-uart-responder",
        DeviceBusKind::Can => "generic-can-node",
        DeviceBusKind::Usb => "generic-usb-function",
        DeviceBusKind::Custom => "custom-runtime",
    }
}

/// Writes the package layout, manifest, README and the given model YAML.
///
/// # Errors
/// Returns an error if the directory exists or a file cannot be written.
pub fn write_device_package(arguments: &NewArguments, model: &str) -> Result<(), String> {
    if arguments.path.exists() {
        return Err(format!(
            "target package directory '{}' already exists",
            arguments.path.display()
        ));
    }
    for directory in ["model", "flows", "scenarios", "fixtures", "docs", "assets"] {
        fs::create_dir_all(arguments.path.join(directory))
            .map_err(|error| format!("failed to create package directory: {error}"))?;
    }
    let quoted_id = serde_json::to_string(&arguments.id).map_err(|error| error.to_string())?;
    let quoted_name = serde_json::to_string(&arguments.name).map_err(|error| error.to_string())?;
    let manifest = format!(
        "api_version: vds4e.dev/v1alpha1\nkind: DevicePackage\nmetadata:\n  id: {}\n  display_name: {}\n  version: 0.1.0\n  description: \"\"\n  license: Apache-2.0\n  authors: []\n  tags: [{}]\nspec:\n  bus:\n    type: {}\n    options: {{}}\n  runtime:\n    driver: {}\n    model: model/device.yaml\n  validation:\n    scenarios: scenarios\n    fixtures: fixtures\n  documentation: docs\n  assets: assets\n  extensions: {{}}\n",
        quoted_id,
        quoted_name,
        arguments.bus.as_str(),
        arguments.bus.as_str(),
        package_driver(arguments.bus)
    );
    fs::write(arguments.path.join("device-package.yaml"), manifest)
        .map_err(|error| format!("failed to write package manifest: {error}"))?;
    fs::write(arguments.path.join("model/device.yaml"), model)
        .map_err(|error| format!("failed to write model template: {error}"))?;
    fs::write(
        arguments.path.join("README.md"),
        format!(
            "# {}\n\nPortable VDS4E {} device package.\n",
            arguments.name,
            arguments.bus.as_str().to_uppercase()
        ),
    )
    .map_err(|error| format!("failed to write package README: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaffolds_a_valid_package_for_every_supported_bus() {
        let parent = std::env::temp_dir().join(format!(
            "vds4e-device-package-scaffold-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&parent);
        for bus in [
            DeviceBusKind::Spi,
            DeviceBusKind::I2c,
            DeviceBusKind::Gpio,
            DeviceBusKind::Ethernet,
            DeviceBusKind::Uart,
            DeviceBusKind::Can,
            DeviceBusKind::Usb,
            DeviceBusKind::Custom,
        ] {
            let id = format!("example-{}", bus.as_str());
            let path = parent.join(bus.as_str());
            run(&NewArguments {
                path: path.clone(),
                id: id.clone(),
                name: format!("Example {}", bus.as_str()),
                bus,
            })
            .expect("scaffold");
            let package = DevicePackage::load(&path).expect("generated package");
            assert_eq!(package.manifest().metadata.id, id);
            assert_eq!(package.manifest().spec.bus.kind, bus);
            crate::validate::run(&path, false).expect("scaffolded package must validate cleanly");
            if matches!(
                bus,
                DeviceBusKind::Spi
                    | DeviceBusKind::I2c
                    | DeviceBusKind::Gpio
                    | DeviceBusKind::Ethernet
                    | DeviceBusKind::Uart
            ) {
                let model = vds_importer::DeviceModel::load(package.model_path())
                    .expect("runtime model must load cleanly");
                assert_eq!(model.device.id, id);
                assert_eq!(model.device.bus, bus.as_str());
                assert_eq!(model.device.model, package.manifest().spec.runtime.driver);
            }
        }
        fs::remove_dir_all(parent).expect("cleanup");
    }

    #[test]
    fn rejected_arguments_leave_nothing_behind() {
        let path = std::env::temp_dir().join(format!("vds4e-scaffold-bad-{}", std::process::id()));
        for (id, name) in [("Bad Id", "Name"), ("good-id", "")] {
            let error = run(&NewArguments {
                path: path.clone(),
                id: id.to_owned(),
                name: name.to_owned(),
                bus: DeviceBusKind::Spi,
            })
            .unwrap_err();
            assert!(error.contains("/metadata/"), "{error}");
            assert!(!path.exists());
        }
    }

    #[test]
    fn an_id_that_looks_like_a_number_stays_text() {
        let path = std::env::temp_dir().join(format!("vds4e-scaffold-num-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        run(&NewArguments {
            path: path.clone(),
            id: "123".to_owned(),
            name: "Numeric".to_owned(),
            bus: DeviceBusKind::I2c,
        })
        .unwrap();
        fs::remove_dir_all(path).unwrap();
    }
}

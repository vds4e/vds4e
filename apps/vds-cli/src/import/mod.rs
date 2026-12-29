//! Drafts device packages from hardware descriptions.

use std::{collections::BTreeSet, fs, path::Path};

use vds_core::device_package::DeviceBusKind;

use crate::{args::NewArguments, scaffold::write_device_package};

pub mod dts;
pub mod svd;

/// Creates the output directory, or accepts an empty one.
///
/// # Errors
/// Returns an error if the directory holds files or cannot be created.
fn prepare_output(output: &Path) -> Result<(), String> {
    if output
        .read_dir()
        .is_ok_and(|mut entries| entries.next().is_some())
    {
        return Err(format!(
            "output directory '{}' is not empty",
            output.display()
        ));
    }
    fs::create_dir_all(output)
        .map_err(|error| format!("failed to create output directory: {error}"))
}

/// A package ID not used yet; on collision the `qualifier` is prefixed.
pub fn unique_package_id(used: &mut BTreeSet<String>, raw: &str, qualifier: &str) -> String {
    let mut id = package_id(raw);
    if used.contains(&id) {
        id = package_id(&format!("{qualifier}-{raw}"));
    }
    let base = id.clone();
    let mut suffix = 2;
    while used.contains(&id) {
        id = format!("{base}-{suffix}");
        suffix += 1;
    }
    used.insert(id.clone());
    id
}

/// Writes a package around a generated model.
///
/// # Errors
/// Returns an error if the model or a file cannot be written.
pub fn write_draft_package(
    output: &Path,
    id: &str,
    name: &str,
    bus: DeviceBusKind,
    header: &str,
    model: &vds_importer::DeviceModel,
) -> Result<(), String> {
    let yaml = vds_importer::export_model_yaml(model).map_err(|error| error.to_string())?;
    write_device_package(
        &NewArguments {
            path: output.join(id),
            id: id.to_owned(),
            name: name.to_owned(),
            bus,
        },
        &format!("{header}{yaml}"),
    )
}

/// Lower-case package ID allowed by the manifest schema (`^[a-z0-9][a-z0-9-]*$`).
fn package_id(raw: &str) -> String {
    let mut id = String::new();
    for character in raw.chars() {
        if character.is_ascii_alphanumeric() {
            id.push(character.to_ascii_lowercase());
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = id.trim_end_matches('-').to_owned();
    if id.is_empty() {
        "device".to_owned()
    } else {
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_ids_follow_the_manifest_pattern() {
        assert_eq!(package_id("BME280_76"), "bme280-76");
        assert_eq!(package_id("--x..y--"), "x-y");
        assert_eq!(package_id("__"), "device");
    }
}

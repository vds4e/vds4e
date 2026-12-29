//! Device-package manifests, discovery, installation, and validation.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};

const DEVICE_PACKAGE_SCHEMA: &str = include_str!("../../../schemas/device-package.schema.json");
const MANIFEST_FILE: &str = "device-package.yaml";
const EXAMPLE_MARKER_FILE: &str = ".vds4e-managed-example";
static EXAMPLE_INSTALL_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageManifest {
    pub api_version: String,
    pub kind: String,
    pub metadata: DevicePackageMetadata,
    pub spec: DevicePackageSpec,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageMetadata {
    pub id: String,
    pub display_name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageSpec {
    pub bus: DevicePackageBus,
    pub runtime: DevicePackageRuntime,
    #[serde(default)]
    pub authoring: DevicePackageAuthoring,
    #[serde(default)]
    pub validation: DevicePackageValidation,
    pub documentation: Option<PathBuf>,
    pub assets: Option<PathBuf>,
    #[serde(default)]
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageBus {
    #[serde(rename = "type")]
    pub kind: DeviceBusKind,
    pub profile: Option<String>,
    #[serde(default)]
    pub options: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceBusKind {
    Spi,
    I2c,
    Gpio,
    Ethernet,
    Uart,
    Can,
    Usb,
    Custom,
}

impl DeviceBusKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spi => "spi",
            Self::I2c => "i2c",
            Self::Gpio => "gpio",
            Self::Ethernet => "ethernet",
            Self::Uart => "uart",
            Self::Can => "can",
            Self::Usb => "usb",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageRuntime {
    pub driver: String,
    pub model: PathBuf,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageAuthoring {
    pub behavior_flow: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePackageValidation {
    pub scenarios: Option<PathBuf>,
    pub fixtures: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct DevicePackage {
    root: PathBuf,
    manifest: DevicePackageManifest,
}

impl DevicePackage {
    /// Loads and validates a portable package manifest and its declared paths.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid manifests, unsafe paths, or missing required
    /// package resources.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, DevicePackageError> {
        let root = root.as_ref().to_path_buf();
        let manifest_path = root.join(MANIFEST_FILE);
        let yaml =
            fs::read_to_string(&manifest_path).map_err(|source| DevicePackageError::Read {
                path: manifest_path.clone(),
                source,
            })?;
        let yaml_value: serde_yaml::Value = serde_yaml::from_str(&yaml)?;
        let instance = serde_json::to_value(yaml_value)?;
        let schema: serde_json::Value = serde_json::from_str(DEVICE_PACKAGE_SCHEMA)
            .map_err(|error| DevicePackageError::Schema(error.to_string()))?;
        let validator = jsonschema::validator_for(&schema)
            .map_err(|error| DevicePackageError::Schema(error.to_string()))?;
        let errors = validator
            .iter_errors(&instance)
            .map(|error| format!("- {}: {}", error.instance_path(), error))
            .collect::<Vec<_>>();
        if !errors.is_empty() {
            return Err(DevicePackageError::Validation(errors.join("\n")));
        }
        let manifest: DevicePackageManifest = serde_json::from_value(instance)?;
        let package = Self { root, manifest };
        package.validate_path(&package.manifest.spec.runtime.model, true)?;
        if let Some(path) = &package.manifest.spec.authoring.behavior_flow {
            package.validate_path(path, true)?;
        }
        for path in [
            package.manifest.spec.validation.scenarios.as_ref(),
            package.manifest.spec.validation.fixtures.as_ref(),
            package.manifest.spec.documentation.as_ref(),
            package.manifest.spec.assets.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            package.validate_path(path, false)?;
        }
        Ok(package)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub const fn manifest(&self) -> &DevicePackageManifest {
        &self.manifest
    }

    #[must_use]
    pub fn model_path(&self) -> PathBuf {
        self.root.join(&self.manifest.spec.runtime.model)
    }

    #[must_use]
    pub fn behavior_flow_path(&self) -> Option<PathBuf> {
        self.manifest
            .spec
            .authoring
            .behavior_flow
            .as_ref()
            .map(|path| self.root.join(path))
    }

    /// Returns package scenario documents in stable lexical order.
    ///
    /// # Errors
    ///
    /// Returns an error when the declared scenario directory cannot be read.
    pub fn scenario_paths(&self) -> Result<Vec<PathBuf>, DevicePackageError> {
        let Some(relative) = &self.manifest.spec.validation.scenarios else {
            return Ok(Vec::new());
        };
        let directory = self.root.join(relative);
        let entries = fs::read_dir(&directory).map_err(|source| DevicePackageError::Read {
            path: directory.clone(),
            source,
        })?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| DevicePackageError::Read {
                path: directory.clone(),
                source,
            })?;
            let path = entry.path();
            if !matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("yaml" | "yml")
            ) {
                continue;
            }
            let relative = path
                .strip_prefix(&self.root)
                .map_err(|_| DevicePackageError::UnsafePath(path.clone()))?;
            self.validate_path(relative, true)?;
            paths.push(path);
        }
        paths.sort();
        Ok(paths)
    }

    fn validate_path(&self, relative: &Path, file: bool) -> Result<(), DevicePackageError> {
        if relative.is_absolute()
            || relative
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(DevicePackageError::UnsafePath(relative.to_path_buf()));
        }
        let path = self.root.join(relative);
        let valid = if file { path.is_file() } else { path.is_dir() };
        if !valid {
            return Err(DevicePackageError::MissingResource(path));
        }
        let canonical_root =
            fs::canonicalize(&self.root).map_err(|source| DevicePackageError::Read {
                path: self.root.clone(),
                source,
            })?;
        let canonical_path =
            fs::canonicalize(&path).map_err(|source| DevicePackageError::Read {
                path: path.clone(),
                source,
            })?;
        if !canonical_path.starts_with(canonical_root) {
            return Err(DevicePackageError::UnsafePath(relative.to_path_buf()));
        }
        Ok(())
    }
}

/// Makes a repository example available in the per-user package store and
/// returns the directory to load. Non-example paths are returned unchanged.
///
/// The store slot is written only when it is free or holds a copy this function
/// made and nobody changed since. Anything else there belongs to the user: it
/// is left untouched and `root` itself is returned (ADR 0015).
///
/// # Errors
/// Returns an error when the package cannot be inspected or copied.
pub fn install_example_package(root: &Path) -> crate::Result<PathBuf> {
    if !is_example_package(root) {
        return Ok(root.to_path_buf());
    }
    let package = DevicePackage::load(root)?;
    let store = device_store_root()?;
    install_example_package_into(root, &package, &store)
}

/// Validates and installs a package directory into the per-user device store.
///
/// # Errors
/// Returns an error when the package is invalid, already installed, or cannot
/// be copied into the store.
pub fn install_device_package(root: &Path) -> crate::Result<PathBuf> {
    install_device_package_into(root, &device_store_root()?)
}

/// Validates and installs a package directory into the given device store.
/// The package appears in the store completely or not at all.
///
/// # Errors
/// Returns an error when the package is invalid, already installed, or cannot
/// be copied into the store.
pub fn install_device_package_into(root: &Path, store: &Path) -> crate::Result<PathBuf> {
    let package = DevicePackage::load(root)?;
    let target = store.join(&package.manifest().metadata.id);
    let already_installed = || {
        install_error(
            root,
            &target,
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a package with the same ID is already installed",
            ),
        )
    };
    if target.symlink_metadata().is_ok() {
        return Err(already_installed());
    }
    let staging = stage_package(root, store, &package.manifest().metadata.id)?;
    fs::rename(&staging, &target).map_err(|source| {
        let _ = fs::remove_dir_all(&staging);
        // Lost a race against another installation of the same ID.
        if target.join(MANIFEST_FILE).is_file() {
            already_installed()
        } else {
            install_error(root, &target, source)
        }
    })?;
    Ok(target)
}

fn install_error(source_path: &Path, target: &Path, source: std::io::Error) -> crate::Error {
    crate::Error::DevicePackageInstall {
        source_path: source_path.to_path_buf(),
        target_path: target.to_path_buf(),
        source,
    }
}

/// Copies a package into a new directory beside the store, so that a rename can
/// publish it in one step. A provenance marker in the source is not carried
/// over: only the copy made here may claim to be managed.
fn stage_package(root: &Path, store: &Path, id: &str) -> crate::Result<PathBuf> {
    fs::create_dir_all(store).map_err(|source| install_error(root, store, source))?;
    let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let staging = store
        .parent()
        .unwrap_or(store)
        .join(format!(".{id}-{}-{sequence}.staging", std::process::id()));
    fs::create_dir_all(&staging).map_err(|source| install_error(root, &staging, source))?;
    let copied = copy_package_tree(root, &staging, root, &staging).and_then(|()| {
        match fs::remove_file(staging.join(EXAMPLE_MARKER_FILE)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(install_error(root, &staging, error))
            }
            _ => Ok(()),
        }
    });
    if let Err(error) = copied {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    Ok(staging)
}

/// Uninstalls a package from the per-user device store.
///
/// # Errors
/// Returns an error when the package is not installed or cannot be removed.
pub fn uninstall_device_package(id: &str) -> crate::Result<PathBuf> {
    Ok(remove_from_store(&device_store_root()?, id)?)
}

/// Removes an installed package from the given device store.
///
/// # Errors
/// Returns [`DevicePackageError::Uninstall`] when the package is not installed
/// or cannot be removed; its I/O error kind tells the two apart.
pub fn uninstall_device_package_from(store: &Path, id: &str) -> crate::Result<PathBuf> {
    Ok(remove_from_store(store, id)?)
}

fn remove_from_store(store: &Path, id: &str) -> Result<PathBuf, DevicePackageError> {
    let target = store.join(id);
    // The ID can come from an HTTP path: only a direct child of the store that
    // holds a package manifest may ever be removed.
    let mut components = Path::new(id).components();
    let is_plain_name = matches!(components.next(), Some(Component::Normal(name)) if name == id)
        && components.next().is_none();
    let removed = if is_plain_name && target.join(MANIFEST_FILE).is_file() {
        fs::remove_dir_all(&target)
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("device package '{id}' is not installed in the store"),
        ))
    };
    match removed {
        Ok(()) => Ok(target),
        Err(source) => Err(DevicePackageError::Uninstall {
            path: target,
            source,
        }),
    }
}

/// A store entry that could not be loaded as a package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidDevicePackage {
    /// Directory name inside the store.
    pub directory: String,
    pub error: String,
}

/// Content of a device store: the usable packages and the broken entries.
#[derive(Debug, Default)]
pub struct DeviceStore {
    pub packages: Vec<DevicePackage>,
    pub invalid: Vec<InvalidDevicePackage>,
}

/// Reads a device store. A broken entry is reported instead of hiding the
/// others; a missing store is empty.
///
/// # Errors
/// Returns an error when the store directory itself cannot be read.
pub fn scan_device_store(store: &Path) -> crate::Result<DeviceStore> {
    let failed = |source| install_error(store, store, source);
    let mut scanned = DeviceStore::default();
    if !store.exists() {
        return Ok(scanned);
    }
    let mut directories = Vec::new();
    for entry in fs::read_dir(store).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        if !hidden && entry.path().is_dir() {
            directories.push(entry.path());
        }
    }
    directories.sort();
    for path in directories {
        match DevicePackage::load(&path) {
            Ok(package) => scanned.packages.push(package),
            Err(error) => scanned.invalid.push(InvalidDevicePackage {
                directory: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                error: error.to_string(),
            }),
        }
    }
    scanned.packages.sort_by(|left, right| {
        left.manifest()
            .metadata
            .id
            .cmp(&right.manifest().metadata.id)
    });
    Ok(scanned)
}

fn install_example_package_into(
    root: &Path,
    package: &DevicePackage,
    store: &Path,
) -> crate::Result<PathBuf> {
    let _install_guard = EXAMPLE_INSTALL_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let id = &package.manifest().metadata.id;
    let target = store.join(id);
    let failed = |source| install_error(root, &target, source);
    let marker = example_source_marker(root).map_err(failed)?;

    let mut replace = false;
    if target.symlink_metadata().is_ok() {
        // An empty directory holds nothing to protect.
        if fs::remove_dir(&target).is_err() {
            match fs::read_to_string(target.join(EXAMPLE_MARKER_FILE)) {
                Ok(installed) if !modified_since_install(&target, &installed) => {
                    if installed.starts_with(&marker) && DevicePackage::load(&target).is_ok() {
                        return Ok(target);
                    }
                    replace = true;
                }
                _ => {
                    if content_digest(root).ok() != content_digest(&target).ok() {
                        warn_once(format!(
                            "'{}' differs from the configured example and was not written by \
                             VDS4E or was edited since; leaving it untouched and loading '{}'",
                            target.display(),
                            root.display()
                        ));
                    }
                    return Ok(root.to_path_buf());
                }
            }
        }
    }

    let staging = stage_package(root, store, id)?;
    let published = content_digest(&staging)
        .and_then(|digest| {
            fs::write(
                staging.join(EXAMPLE_MARKER_FILE),
                format!("{marker}content={digest}\n"),
            )
        })
        .and_then(|()| {
            if replace {
                fs::remove_dir_all(&target)?;
            }
            fs::rename(&staging, &target)
        });
    published.map_err(|source| {
        let _ = fs::remove_dir_all(&staging);
        failed(source)
    })?;
    Ok(target)
}

/// Whether a managed copy was changed after VDS4E wrote it. Markers without a
/// content digest (written by earlier versions) fall back to file times.
fn modified_since_install(target: &Path, marker: &str) -> bool {
    if let Some(recorded) = marker
        .lines()
        .find_map(|line| line.strip_prefix("content="))
    {
        return content_digest(target).ok().as_deref() != Some(recorded);
    }
    let written = fs::metadata(target.join(EXAMPLE_MARKER_FILE)).and_then(|file| file.modified());
    let (Ok(written), Ok(newest)) = (written, newest_modified_ns(target)) else {
        return true;
    };
    let written = written.duration_since(UNIX_EPOCH).unwrap_or_default();
    newest > written.as_nanos()
}

/// FNV-1a over relative paths and file contents, ignoring the marker itself.
/// It detects edits; it is not a security boundary.
fn content_digest(root: &Path) -> std::io::Result<String> {
    fn feed(hash: &mut u64, bytes: &[u8]) {
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn walk(root: &Path, directory: &Path, hash: &mut u64) -> std::io::Result<()> {
        let mut paths = fs::read_dir(directory)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if relative == Path::new(EXAMPLE_MARKER_FILE) {
                continue;
            }
            feed(hash, relative.as_os_str().as_encoded_bytes());
            let kind = fs::symlink_metadata(&path)?.file_type();
            if kind.is_dir() {
                walk(root, &path, hash)?;
            } else if kind.is_file() {
                feed(hash, &fs::read(&path)?);
            } else {
                feed(hash, b"special file");
            }
        }
        Ok(())
    }
    let mut hash = 0xcbf2_9ce4_8422_2325;
    walk(root, root, &mut hash)?;
    Ok(format!("{hash:016x}"))
}

/// Configurations are resolved more than once per start; say it once.
fn warn_once(message: String) {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !seen.contains(&message) {
        eprintln!("warning: {message}");
        seen.push(message);
    }
}

fn newest_modified_ns(path: &Path) -> std::io::Result<u128> {
    let metadata = fs::symlink_metadata(path)?;
    let mut newest = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            newest = newest.max(newest_modified_ns(&entry?.path())?);
        }
    }
    Ok(newest)
}

fn example_source_marker(root: &Path) -> std::io::Result<String> {
    Ok(format!(
        "source={}\nmodified_ns={}\n",
        root.display(),
        newest_modified_ns(root)?
    ))
}

/// The per-user device store: `VDS4E_DEVICE_STORE`, else `~/vds4e/devices`.
///
/// # Errors
/// Returns an error when neither the variable nor `HOME` is set.
pub fn device_store_root() -> crate::Result<PathBuf> {
    if let Some(path) = std::env::var_os("VDS4E_DEVICE_STORE") {
        return Ok(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME").ok_or_else(|| crate::Error::DevicePackageInstall {
        source_path: PathBuf::from("device-models/examples"),
        target_path: PathBuf::from("~/vds4e/devices"),
        source: std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "HOME is not set and VDS4E_DEVICE_STORE was not provided",
        ),
    })?;
    Ok(PathBuf::from(home).join("vds4e/devices"))
}

fn is_example_package(root: &Path) -> bool {
    let components = root.components().collect::<Vec<_>>();
    components
        .windows(2)
        .any(|pair| pair[0].as_os_str() == "device-models" && pair[1].as_os_str() == "examples")
}

fn copy_package_tree(
    source: &Path,
    target: &Path,
    source_root: &Path,
    target_root: &Path,
) -> crate::Result<()> {
    for entry in fs::read_dir(source).map_err(|source| crate::Error::DevicePackageInstall {
        source_path: source_root.to_path_buf(),
        target_path: target_root.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| crate::Error::DevicePackageInstall {
            source_path: source_root.to_path_buf(),
            target_path: target_root.to_path_buf(),
            source,
        })?;
        let destination = target.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|source| crate::Error::DevicePackageInstall {
                source_path: source_root.to_path_buf(),
                target_path: target_root.to_path_buf(),
                source,
            })?;
        if !kind.is_dir() && !kind.is_file() {
            // Following a link would copy files from outside the package.
            return Err(crate::Error::DevicePackageInstall {
                source_path: entry.path(),
                target_path: target_root.to_path_buf(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "device packages may contain only regular files and directories",
                ),
            });
        }
        if kind.is_dir() {
            fs::create_dir_all(&destination).map_err(|source| {
                crate::Error::DevicePackageInstall {
                    source_path: source_root.to_path_buf(),
                    target_path: target_root.to_path_buf(),
                    source,
                }
            })?;
            copy_package_tree(&entry.path(), &destination, source_root, target_root)?;
        } else {
            fs::copy(entry.path(), &destination).map_err(|source| {
                crate::Error::DevicePackageInstall {
                    source_path: source_root.to_path_buf(),
                    target_path: target_root.to_path_buf(),
                    source,
                }
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        DeviceBusKind, DevicePackage, install_example_package_into, remove_from_store,
        uninstall_device_package_from,
    };

    #[test]
    fn loads_reference_package_and_resolves_declared_resources() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../device-models/examples/micron-mt25ql256aba8esf-0sit");
        let package = DevicePackage::load(root).expect("reference package should be valid");

        assert_eq!(package.manifest().spec.bus.kind, DeviceBusKind::Spi);
        assert!(package.model_path().ends_with("model/device.yaml"));
        assert!(
            package
                .behavior_flow_path()
                .expect("behavior flow")
                .ends_with("flows/behavior.yaml")
        );
        assert_eq!(package.scenario_paths().expect("scenarios").len(), 4);
    }

    #[test]
    fn rejects_paths_that_escape_the_package() {
        let root = std::env::temp_dir().join(format!(
            "vds4e-unsafe-device-package-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("model")).expect("package directory");
        std::fs::write(root.join("model/device.yaml"), "placeholder").expect("model");
        std::fs::write(
            root.join("device-package.yaml"),
            r"api_version: vds4e.dev/v1alpha1
kind: DevicePackage
metadata:
  id: unsafe
  display_name: Unsafe
  version: 0.1.0
spec:
  bus:
    type: gpio
  runtime:
    driver: generic-gpio-bank
    model: ../outside.yaml
",
        )
        .expect("manifest");

        let error = DevicePackage::load(&root).expect_err("escaping path must fail");
        assert!(error.to_string().contains("must stay inside"));
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn installs_an_example_copy_into_the_device_store() {
        let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../device-models/examples/micron-mt25ql256aba8esf-0sit");
        let package = DevicePackage::load(&source).expect("reference package");
        let store =
            std::env::temp_dir().join(format!("vds4e-device-store-test-{}", std::process::id()));
        if store.exists() {
            std::fs::remove_dir_all(&store).expect("clean old store");
        }
        let installed = install_example_package_into(&source, &package, &store)
            .expect("example should install");
        assert!(installed.join("device-package.yaml").is_file());
        assert!(installed.join(".vds4e-managed-example").is_file());
        assert_eq!(
            DevicePackage::load(&installed)
                .expect("installed package should validate")
                .manifest()
                .metadata
                .id,
            "micron-mt25ql256aba8esf-0sit"
        );
        std::fs::remove_dir_all(store).expect("cleanup");
    }

    /// A writable copy of the SPI example inside a `device-models/examples`
    /// tree, plus an empty store.
    fn sandbox(label: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("vds4e-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("store");
        let example = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../device-models/examples/generic-spidev");
        super::install_device_package_into(&example, &root.join("seed")).expect("copy example");
        let source = root.join("device-models/examples/generic-spidev");
        std::fs::create_dir_all(root.join("device-models/examples")).expect("directories");
        std::fs::rename(root.join("seed/generic-spidev"), &source).expect("move example");
        (root, source, store)
    }

    fn set_version(package: &std::path::Path, version: &str) {
        let manifest = package.join("device-package.yaml");
        let yaml = std::fs::read_to_string(&manifest).expect("manifest");
        std::fs::write(manifest, yaml.replace("1.0.0", version)).expect("write manifest");
    }

    fn startup(source: &std::path::Path, store: &std::path::Path) -> std::path::PathBuf {
        let package = DevicePackage::load(source).expect("example");
        install_example_package_into(source, &package, store).expect("startup")
    }

    fn version(package: &std::path::Path) -> String {
        DevicePackage::load(package)
            .expect("package")
            .manifest()
            .metadata
            .version
            .clone()
    }

    #[test]
    fn startup_leaves_an_installed_package_alone() {
        // Bundled install: same content. Pulled install: another version.
        for (label, installed_version) in [("same", "1.0.0"), ("other", "1.0.1")] {
            let (root, source, store) = sandbox(&format!("reinstall-{label}"));
            let pulled = root.join("pulled");
            super::install_device_package_into(&source, &pulled).expect("copy");
            set_version(&pulled.join("generic-spidev"), installed_version);
            let installed =
                super::install_device_package_into(&pulled.join("generic-spidev"), &store)
                    .expect("registry install");

            assert_eq!(startup(&source, &store), source);
            assert_eq!(version(&installed), installed_version);
            assert!(!installed.join(".vds4e-managed-example").exists());
            std::fs::remove_dir_all(root).expect("cleanup");
        }
    }

    #[test]
    fn startup_never_overwrites_an_edited_copy() {
        for legacy in [false, true] {
            let (root, source, store) = sandbox(&format!("edited-{legacy}"));
            let installed = startup(&source, &store);
            if legacy {
                // Earlier versions recorded no content digest.
                let marker = installed.join(".vds4e-managed-example");
                let text = std::fs::read_to_string(&marker).expect("marker");
                let head = text.split("content=").next().expect("head").to_owned();
                std::fs::write(marker, head).expect("legacy marker");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::fs::write(installed.join("docs/notes.md"), "mine").expect("edit");
            set_version(&source, "1.1.0");

            assert_eq!(startup(&source, &store), source, "legacy: {legacy}");
            assert_eq!(version(&installed), "1.0.0");
            assert!(installed.join("docs/notes.md").is_file());
            std::fs::remove_dir_all(root).expect("cleanup");
        }
    }

    #[test]
    fn startup_refreshes_an_untouched_managed_copy() {
        for legacy in [false, true] {
            let (root, source, store) = sandbox(&format!("refresh-{legacy}"));
            let installed = startup(&source, &store);
            if legacy {
                let marker = installed.join(".vds4e-managed-example");
                let text = std::fs::read_to_string(&marker).expect("marker");
                let head = text.split("content=").next().expect("head").to_owned();
                std::fs::write(marker, head).expect("legacy marker");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            set_version(&source, "1.1.0");

            assert_eq!(startup(&source, &store), installed, "legacy: {legacy}");
            assert_eq!(version(&installed), "1.1.0");
            std::fs::remove_dir_all(root).expect("cleanup");
        }
    }

    #[test]
    fn a_failed_installation_leaves_nothing_behind() {
        let (root, source, store) = sandbox("atomic");
        std::os::unix::fs::symlink("/etc/hostname", source.join("docs/link")).expect("link");
        assert!(super::install_device_package_into(&source, &store).is_err());
        assert_eq!(std::fs::read_dir(&store).expect("store").count(), 0);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn a_broken_store_entry_does_not_hide_the_others() {
        let (root, source, store) = sandbox("broken");
        super::install_device_package_into(&source, &store).expect("install");
        std::fs::create_dir_all(store.join("broken")).expect("directory");
        std::fs::write(store.join("broken/device-package.yaml"), "nonsense").expect("manifest");

        let scanned = super::scan_device_store(&store).expect("scan");
        assert_eq!(scanned.packages.len(), 1);
        assert_eq!(scanned.invalid.len(), 1);
        assert_eq!(scanned.invalid[0].directory, "broken");
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn uninstall_removes_only_installed_packages() {
        let root = std::env::temp_dir().join(format!("vds4e-uninstall-{}", std::process::id()));
        let store = root.join("store");
        let package = store.join("test-dummy-package");
        let outside = root.join("outside");
        for directory in [&package, &outside] {
            std::fs::create_dir_all(directory).expect("create directory");
            std::fs::write(directory.join("device-package.yaml"), "{}").expect("write manifest");
        }
        std::fs::create_dir_all(store.join("not-a-package")).expect("create directory");

        for id in [
            "missing",
            "not-a-package",
            "",
            ".",
            "..",
            "../outside",
            "test-dummy-package/",
        ] {
            assert!(uninstall_device_package_from(&store, id).is_err(), "{id}");
        }
        let absolute = outside.to_str().expect("UTF-8 path");
        assert!(uninstall_device_package_from(&store, absolute).is_err());
        assert!(outside.is_dir() && package.is_dir());
        let error = remove_from_store(&store, "missing").expect_err("not installed");
        assert_eq!(
            error.to_string(),
            format!(
                "failed to uninstall device package '{}': device package 'missing' is not installed in the store",
                store.join("missing").display()
            )
        );

        uninstall_device_package_from(&store, "test-dummy-package").expect("uninstall");
        assert!(!package.exists());
        std::fs::remove_dir_all(root).expect("cleanup");
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DevicePackageError {
    #[error("failed to uninstall device package '{path}': {source}")]
    Uninstall {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to read device package resource '{path}': {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("device package manifest is not valid YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("device package manifest has an incompatible shape: {0}")]
    Shape(#[from] serde_json::Error),
    #[error("embedded device package schema is invalid: {0}")]
    Schema(String),
    #[error("device package failed schema validation:\n{0}")]
    Validation(String),
    #[error("device package path must stay inside the package: '{0}'")]
    UnsafePath(PathBuf),
    #[error("device package resource does not exist or has the wrong type: '{0}'")]
    MissingResource(PathBuf),
}

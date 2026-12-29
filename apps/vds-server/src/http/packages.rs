//! HTTP endpoints for device-package discovery and installation.

use super::*;
use vds_core::device_package::{
    DevicePackageError, DeviceStore, device_store_root, install_device_package_into,
    scan_device_store, uninstall_device_package_from,
};

const MAX_PACKAGE_FILES: usize = 1_024;
const MAX_PACKAGE_BYTES: usize = 32 * 1024 * 1024;
/// Package images can be SVG files from third parties. Opened directly, such a file
/// is a document on the control origin: it must not run scripts or load anything.
const IMAGE_CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; frame-ancestors 'none'; sandbox";
/// HTTP body ceiling: base64 inflates by 4/3, plus JSON framing for up to 1024 paths.
pub(super) const IMPORT_BODY_LIMIT_BYTES: usize = MAX_PACKAGE_BYTES / 3 * 4 + 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportPackageRequest {
    files: Vec<ImportPackageFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportPackageFile {
    path: PathBuf,
    content_base64: String,
}

#[derive(Serialize)]
pub(super) struct ImportedPackage {
    id: String,
    name: String,
    version: String,
    bus: String,
    image_url: Option<String>,
    /// Why this store entry cannot be used; absent for a usable package.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl ImportedPackage {
    fn describe(package: &DevicePackage, error: Option<String>) -> Self {
        let manifest = package.manifest();
        let id = manifest.metadata.id.clone();
        Self {
            image_url: package_image(package).map(|_| image_url(&id)),
            id,
            name: manifest.metadata.display_name.clone(),
            version: manifest.metadata.version.clone(),
            bus: manifest.spec.bus.kind.as_str().to_owned(),
            error,
        }
    }
}

/// Where device packages are stored and fetched from.
#[derive(Clone, Debug)]
pub struct PackageEnvironment {
    /// Device store; `None` when neither `VDS4E_DEVICE_STORE` nor `HOME` is set.
    pub store: Option<PathBuf>,
    /// The `vds-cli` used to pull from a registry.
    pub cli: PathBuf,
    /// Directories of packages shipped with VDS4E, which save a download.
    pub bundled_roots: Vec<PathBuf>,
}

impl Default for PackageEnvironment {
    fn default() -> Self {
        Self {
            store: device_store_root().ok(),
            cli: sibling_cli(),
            bundled_roots: [
                "device-models/examples",
                "/usr/local/share/vds4e/device-models",
                "/usr/share/vds4e/device-models",
            ]
            .map(PathBuf::from)
            .to_vec(),
        }
    }
}

fn image_url(id: &str) -> String {
    format!("/api/v1/device-packages/{id}/image")
}

/// What runtime devices are created from.
pub(super) struct DeviceTemplate {
    pub(super) model: DeviceModel,
    /// The behavior flow the model runs.
    pub(super) flow: Option<serde_json::Value>,
    /// Whether `flow` was applied by the user instead of packaged.
    pub(super) flow_applied: bool,
    /// Package directory; file nodes of a flow are resolved below it.
    root: PathBuf,
    image: Option<(PathBuf, &'static str)>,
}

pub(super) type TemplateMap = HashMap<String, Arc<DeviceTemplate>>;

impl DeviceTemplate {
    pub(super) fn load(package: &DevicePackage) -> Result<Self, String> {
        let model_path = package.model_path();
        let model = crate::load_package_runtime_model(package).map_err(|error| {
            format!(
                "invalid device package runtime '{}': {error}",
                model_path.display()
            )
        })?;
        crate::validate_device_package_model(package, &model)?;
        let flow = package
            .behavior_flow_path()
            .map(|path| {
                let invalid = |error: &dyn std::fmt::Display| {
                    format!("invalid flow '{}': {error}", path.display())
                };
                let yaml = fs::read_to_string(&path).map_err(|error| invalid(&error))?;
                let yaml: serde_yaml::Value =
                    serde_yaml::from_str(&yaml).map_err(|error| invalid(&error))?;
                serde_json::to_value(yaml).map_err(|error| invalid(&error))
            })
            .transpose()?;
        Ok(Self {
            image: package_image(package),
            model,
            flow,
            flow_applied: false,
            root: package.root().to_path_buf(),
        })
    }

    /// The same device running another behavior flow.
    pub(super) fn with_flow(&self, flow: serde_json::Value) -> Result<Self, ModelError> {
        let mut model = self.model.clone();
        // JSON is YAML; the compiler reads one format.
        model.apply_behavior_flow(&flow.to_string(), &self.root)?;
        Ok(Self {
            image: self.image.clone(),
            model,
            flow: Some(flow),
            flow_applied: true,
            root: self.root.clone(),
        })
    }

    /// Creates a runtime device with this template's model and flow.
    pub(super) fn build(
        &self,
        device_id: &str,
        clock: &Arc<dyn SimulatorClock>,
    ) -> Result<Arc<dyn Device>, ModelError> {
        let mut model = self.model.clone();
        device_id.clone_into(&mut model.device.id);
        crate::build_device(model, clock)
    }

    /// Also the package ID: validation requires the two to match.
    pub(super) fn id(&self) -> &str {
        &self.model.device.id
    }

    pub(super) fn image_url(&self) -> Option<String> {
        self.image.as_ref().map(|_| image_url(self.id()))
    }
}

fn scan_store(state: &ApiState) -> ApiResult<DeviceStore> {
    let Some(store) = &state.packages.store else {
        return Ok(DeviceStore::default());
    };
    scan_device_store(store)
        .map_err(|error| ApiError::internal("device_package_list_failed", error.to_string()))
}

fn store_path(state: &ApiState) -> ApiResult<PathBuf> {
    state.packages.store.clone().ok_or_else(|| {
        ApiError::internal(
            "device_store_unavailable",
            "HOME is not set and VDS4E_DEVICE_STORE was not provided".to_owned(),
        )
    })
}

/// Configured templates plus every usable installed package. Reading the store
/// each time also picks up installations made with `vds-cli`. Broken entries
/// are reported by the package list, not here.
pub(super) fn template_catalog(state: &ApiState) -> TemplateMap {
    let mut templates = (*state.configured_templates).clone();
    match scan_store(state) {
        Ok(scanned) => {
            for package in scanned.packages {
                if !templates.contains_key(&package.manifest().metadata.id)
                    && let Ok(template) = DeviceTemplate::load(&package)
                {
                    templates.insert(template.id().to_owned(), Arc::new(template));
                }
            }
        }
        Err(error) => tracing::warn!(error = error.message, "device store is unreadable"),
    }
    templates
}

pub(super) async fn device_packages(
    State(state): State<ApiState>,
) -> ApiResult<Json<Vec<ImportedPackage>>> {
    let scanned = scan_store(&state)?;
    let mut listed = scanned
        .packages
        .iter()
        .map(|package| ImportedPackage::describe(package, DeviceTemplate::load(package).err()))
        .collect::<Vec<_>>();
    listed.extend(scanned.invalid.into_iter().map(|entry| ImportedPackage {
        id: entry.directory.clone(),
        name: entry.directory,
        version: String::new(),
        bus: String::new(),
        image_url: None,
        error: Some(entry.error),
    }));
    Ok(Json(listed))
}

pub(super) fn package_image(package: &DevicePackage) -> Option<(PathBuf, &'static str)> {
    let assets = package.manifest().spec.assets.as_ref()?;
    let directory = package.root().join(assets);
    let mut candidates = fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path();
            let mime = match path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("png") => "image/png",
                Some("jpg" | "jpeg") => "image/jpeg",
                Some("webp") => "image/webp",
                Some("svg") => "image/svg+xml",
                _ => return None,
            };
            Some((path, mime))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| left.0.cmp(&right.0));
    candidates.into_iter().next()
}

pub(super) async fn device_package_image(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let (path, content_type) = scan_store(&state)?
        .packages
        .iter()
        .find(|package| package.manifest().metadata.id == id)
        .and_then(package_image)
        .or_else(|| {
            state
                .configured_templates
                .get(&id)
                .and_then(|template| template.image.clone())
        })
        .ok_or_else(|| {
            ApiError::not_found(
                "device_package_image_not_found",
                format!("device package '{id}' has no image asset"),
            )
        })?;
    let bytes = fs::read(&path).map_err(|error| {
        ApiError::internal(
            "device_package_image_read_failed",
            format!("failed to read '{}': {error}", path.display()),
        )
    })?;
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(
            header::CONTENT_SECURITY_POLICY,
            IMAGE_CONTENT_SECURITY_POLICY,
        )
        .body(axum::body::Body::from(bytes))
        .map_err(|error| ApiError::internal("device_package_image_failed", error.to_string()))
}

pub(super) struct TemporaryPackage(PathBuf);

impl Drop for TemporaryPackage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) async fn import_device_package(
    State(state): State<ApiState>,
    Json(request): Json<ImportPackageRequest>,
) -> ApiResult<(StatusCode, Json<ImportedPackage>)> {
    if request.files.is_empty() || request.files.len() > MAX_PACKAGE_FILES {
        return Err(ApiError::bad_request(
            "device_package_file_count_invalid",
            format!("a package must contain between 1 and {MAX_PACKAGE_FILES} files"),
        ));
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| ApiError::internal("device_package_clock_failed", error.to_string()))?
        .as_nanos();
    let temporary = TemporaryPackage(std::env::temp_dir().join(format!(
        "vds4e-package-import-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&temporary.0)
        .map_err(|error| ApiError::internal("device_package_stage_failed", error.to_string()))?;

    let mut total_bytes = 0_usize;
    let mut seen_paths = std::collections::HashSet::new();
    for file in request.files {
        if file.path.is_absolute()
            || file.path.as_os_str().is_empty()
            || file
                .path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(ApiError::bad_request(
                "device_package_path_invalid",
                format!("package path '{}' is not safe", file.path.display()),
            ));
        }
        if !seen_paths.insert(file.path.clone()) {
            return Err(ApiError::bad_request(
                "device_package_path_duplicate",
                format!(
                    "package path '{}' appears more than once",
                    file.path.display()
                ),
            ));
        }
        let content = BASE64.decode(file.content_base64).map_err(|_| {
            ApiError::bad_request(
                "device_package_content_invalid",
                format!("package file '{}' is not valid base64", file.path.display()),
            )
        })?;
        total_bytes = total_bytes.saturating_add(content.len());
        if total_bytes > MAX_PACKAGE_BYTES {
            return Err(ApiError::bad_request(
                "device_package_too_large",
                format!("package exceeds the {MAX_PACKAGE_BYTES} byte limit"),
            ));
        }
        let destination = temporary.0.join(&file.path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                ApiError::internal("device_package_stage_failed", error.to_string())
            })?;
        }
        fs::write(&destination, content).map_err(|error| {
            ApiError::internal("device_package_stage_failed", error.to_string())
        })?;
    }

    let package = DevicePackage::load(&temporary.0)
        .map_err(|error| ApiError::bad_request("device_package_invalid", error.to_string()))?;
    check_runtime(&package)?;
    let installed = install(&state, &temporary.0)?;
    Ok((StatusCode::CREATED, Json(installed)))
}

/// Refuses a package whose model the runtime cannot load.
fn check_runtime(package: &DevicePackage) -> ApiResult<()> {
    let model = crate::load_package_runtime_model(package).map_err(|error| {
        ApiError::bad_request("device_package_runtime_invalid", error.to_string())
    })?;
    crate::validate_device_package_model(package, &model)
        .map_err(|error| ApiError::bad_request("device_package_contract_invalid", error))
}

fn already_installed(message: String) -> ApiError {
    ApiError::conflict("device_package_already_installed", message)
}

fn install(state: &ApiState, source: &FsPath) -> ApiResult<ImportedPackage> {
    let failed = |error: String| ApiError::internal("device_package_install_failed", error);
    let installed = install_device_package_into(source, &store_path(state)?).map_err(|error| {
        if io_kind(&error) == Some(std::io::ErrorKind::AlreadyExists) {
            already_installed(error.to_string())
        } else {
            failed(error.to_string())
        }
    })?;
    let package = DevicePackage::load(installed).map_err(|error| failed(error.to_string()))?;
    Ok(ImportedPackage::describe(&package, None))
}

fn io_kind(error: &vds_core::Error) -> Option<std::io::ErrorKind> {
    match error {
        vds_core::Error::DevicePackageInstall { source, .. }
        | vds_core::Error::DevicePackage(DevicePackageError::Uninstall { source, .. }) => {
            Some(source.kind())
        }
        _ => None,
    }
}

pub(super) async fn delete_device_package(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let _packages = state
        .package_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut instances = state
        .device_instances
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|(_, template)| template.id() == id)
        .map(|(device, _)| device.clone())
        .collect::<Vec<_>>();
    if instances.is_empty() && state.registry.virtual_time_ns(&id).is_ok() {
        instances.push(id.clone());
    }
    if !instances.is_empty() {
        instances.sort();
        return Err(ApiError::conflict(
            "device_package_in_use",
            format!(
                "device package '{id}' is in use by device(s): {}",
                instances.join(", ")
            ),
        ));
    }

    uninstall_device_package_from(&store_path(&state)?, &id).map_err(|error| {
        if io_kind(&error) == Some(std::io::ErrorKind::NotFound) {
            ApiError::not_found(
                "device_package_not_found",
                format!("device package '{id}' is not installed in the device store"),
            )
        } else {
            ApiError::internal("device_package_uninstall_failed", error.to_string())
        }
    })?;

    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Deserialize, Clone, Debug, Eq, PartialEq)]
pub(super) struct RegistryPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub bus: String,
    pub description: String,
    pub image: String,
}

pub(super) fn official_registry_packages() -> Vec<RegistryPackage> {
    vec![
        RegistryPackage {
            id: "atmel-at24c128".to_owned(),
            name: "Atmel AT24C128".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "i2c".to_owned(),
            description: "Atmel AT24C128 128-Kbit I2C Serial EEPROM".to_owned(),
            image: "ghcr.io/vds4e/vds4e-atmel-at24c128:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "atmel-at24c256".to_owned(),
            name: "Atmel AT24C256".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "i2c".to_owned(),
            description: "Atmel AT24C256 256-Kbit I2C Serial EEPROM".to_owned(),
            image: "ghcr.io/vds4e/vds4e-atmel-at24c256:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "bosch-bme280".to_owned(),
            name: "Bosch BME280".to_owned(),
            version: "0.2.0".to_owned(),
            bus: "i2c".to_owned(),
            description: "BME280 I2C register model with a fixed measurement sample".to_owned(),
            image: "ghcr.io/vds4e/vds4e-bosch-bme280:0.2.0".to_owned(),
        },
        RegistryPackage {
            id: "ethernet-icmp-host".to_owned(),
            name: "Ethernet ICMP Host".to_owned(),
            version: "0.1.0".to_owned(),
            bus: "ethernet".to_owned(),
            description: "Ethernet virtual host responding to ICMP Echo requests (ping)".to_owned(),
            image: "ghcr.io/vds4e/vds4e-ethernet-icmp-host:0.1.0".to_owned(),
        },
        RegistryPackage {
            id: "generic-gpio-bank-32".to_owned(),
            name: "Generic 32-line GPIO Bank".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "gpio".to_owned(),
            description:
                "32-line virtual GPIO bank with input and output lines for gpio-sim and libgpiod"
                    .to_owned(),
            image: "ghcr.io/vds4e/vds4e-generic-gpio-bank-32:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "generic-i2c-register".to_owned(),
            name: "Generic I2C Register Device".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "i2c".to_owned(),
            description: "Generic 8-bit addressing I2C register bank for testing i2cget / i2cset"
                .to_owned(),
            image: "ghcr.io/vds4e/vds4e-generic-i2c-register:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "generic-spidev".to_owned(),
            name: "Generic SPI Device".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "spi".to_owned(),
            description: "Generic SPI command target with fixed responses for transport testing"
                .to_owned(),
            image: "ghcr.io/vds4e/vds4e-generic-spidev:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "generic-uart-responder".to_owned(),
            name: "Generic UART Responder".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "uart".to_owned(),
            description: "UART responder with fixed replies (PING and AT) over a PTY terminal"
                .to_owned(),
            image: "ghcr.io/vds4e/vds4e-generic-uart-responder:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "i2c-sensor-drdy".to_owned(),
            name: "I2C Sensor with DRDY Output".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "i2c".to_owned(),
            description: "Example I2C register sensor with a data-ready (DRDY) signal output"
                .to_owned(),
            image: "ghcr.io/vds4e/vds4e-i2c-sensor-drdy:1.0.0".to_owned(),
        },
        RegistryPackage {
            id: "micron-mt25ql256aba8esf-0sit".to_owned(),
            name: "Micron MT25QL256ABA8ESF-0SIT".to_owned(),
            version: "0.1.0".to_owned(),
            bus: "spi".to_owned(),
            description:
                "Micron 256-Mbit NOR Flash with Standard, Dual, Quad I/O and 4-byte addressing"
                    .to_owned(),
            image: "ghcr.io/vds4e/vds4e-micron-mt25ql256aba8esf-0sit:0.1.0".to_owned(),
        },
        RegistryPackage {
            id: "spi-sensor-drdy".to_owned(),
            name: "SPI Sensor with DRDY Output".to_owned(),
            version: "1.0.0".to_owned(),
            bus: "spi".to_owned(),
            description: "Example SPI sensor with a data-ready (DRDY) signal output".to_owned(),
            image: "ghcr.io/vds4e/vds4e-spi-sensor-drdy:1.0.0".to_owned(),
        },
    ]
}

pub(super) async fn registry_packages() -> ApiResult<Json<Vec<RegistryPackage>>> {
    Ok(Json(official_registry_packages()))
}

#[derive(Deserialize)]
pub(super) struct InstallRegistryRequest {
    pub image: String,
}

/// The `vds-cli` shipped next to this server, so versions cannot diverge.
fn sibling_cli() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|server| Some(server.parent()?.join("vds-cli")))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("vds-cli"))
}

/// The bundled directory holding exactly this ID and version, if any.
fn bundled_package(roots: &[PathBuf], wanted: &RegistryPackage) -> Option<PathBuf> {
    roots
        .iter()
        .filter_map(|root| fs::read_dir(root).ok())
        .flat_map(|entries| entries.filter_map(Result::ok))
        .map(|entry| entry.path())
        .find(|path| {
            DevicePackage::load(path).is_ok_and(|package| {
                let metadata = &package.manifest().metadata;
                metadata.id == wanted.id && metadata.version == wanted.version
            })
        })
}

/// Longest pull failure reason returned to an API client.
const MAX_REASON_CHARS: usize = 300;

/// Condenses the CLI's error output into a bounded reason without credentials.
fn public_reason(stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stderr).into_owned();
    for name in ["VDS_REGISTRY_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(secret) = std::env::var(name)
            && !secret.trim().is_empty()
        {
            text = text.replace(secret.trim(), "<redacted>");
        }
    }
    let mut after_scheme = false;
    let words = text
        .split_whitespace()
        .map(|word| {
            let secret = after_scheme
                || ["ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "eyJ"]
                    .iter()
                    .any(|prefix| word.contains(prefix));
            after_scheme = matches!(word, "Bearer" | "Basic");
            if secret { "<redacted>" } else { word }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() {
        return "vds-cli reported no reason".to_owned();
    }
    words.chars().take(MAX_REASON_CHARS).collect()
}

/// Pulls `image` into a temporary directory that lives as long as the guard.
async fn pull(cli: PathBuf, image: &str) -> ApiResult<TemporaryPackage> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| ApiError::internal("device_package_clock_failed", error.to_string()))?
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("vds4e-pull-{}-{nonce}", std::process::id()));
    fs::create_dir(&directory)
        .map_err(|error| ApiError::internal("device_package_stage_failed", error.to_string()))?;
    let pulled = TemporaryPackage(directory);
    let mut command = std::process::Command::new(cli);
    command
        .args(["package", "pull", image, "--output"])
        .arg(&pulled.0);
    let failed = |reason: String| {
        ApiError::bad_request(
            "package_pull_failed",
            format!("failed to pull package '{image}': {reason}"),
        )
    };
    let output = tokio::task::spawn_blocking(move || command.output())
        .await
        .map_err(|error| failed(error.to_string()))?
        .map_err(|error| failed(format!("cannot run vds-cli: {error}")))?;
    if !output.status.success() {
        return Err(failed(public_reason(&output.stderr)));
    }
    Ok(pulled)
}

pub(super) async fn install_registry_package(
    State(state): State<ApiState>,
    Json(request): Json<InstallRegistryRequest>,
) -> ApiResult<(StatusCode, Json<ImportedPackage>)> {
    // Only catalog references: anything else would let an API client choose the
    // host this server downloads from.
    let image = request.image.trim();
    let official = official_registry_packages()
        .into_iter()
        .find(|package| package.image == image)
        .ok_or_else(|| {
            ApiError::bad_request(
                "package_reference_invalid",
                format!("'{image}' is not in the official package catalog"),
            )
        })?;
    if store_path(&state)?
        .join(&official.id)
        .symlink_metadata()
        .is_ok()
    {
        return Err(already_installed(format!(
            "device package '{}' is already installed; uninstall it first",
            official.id
        )));
    }

    // Keeps a pulled copy alive until it is installed.
    let mut pulled = None;
    let package_dir = match bundled_package(&state.packages.bundled_roots, &official) {
        Some(directory) => directory,
        None => pulled
            .insert(pull(state.packages.cli.clone(), &official.image).await?)
            .0
            .clone(),
    };
    let package = DevicePackage::load(&package_dir)
        .map_err(|error| ApiError::bad_request("device_package_invalid", error.to_string()))?;
    let metadata = &package.manifest().metadata;
    if metadata.id != official.id || metadata.version != official.version {
        return Err(ApiError::bad_request(
            "device_package_mismatch",
            format!(
                "'{image}' contains '{}' {}, not the package the catalog lists",
                metadata.id, metadata.version
            ),
        ));
    }
    check_runtime(&package)?;
    let installed = install(&state, &package_dir)?;
    Ok((StatusCode::CREATED, Json(installed)))
}

#[cfg(test)]
mod tests {
    use super::public_reason;

    #[test]
    fn pull_reasons_are_bounded_and_free_of_credentials() {
        let reason = public_reason(
            b"error: denied for ghp_abc123\nAuthorization: Bearer opaque-value {\"token\":\"eyJhbGc\"}",
        );
        assert!(
            reason.starts_with("error: denied for <redacted>"),
            "{reason}"
        );
        for secret in ["ghp_", "opaque-value", "eyJ"] {
            assert!(!reason.contains(secret), "{reason}");
        }
        assert_eq!(public_reason(&[b'x'; 10_000]).len(), 300);
        assert!(!public_reason(b"  \n").is_empty());
    }
}

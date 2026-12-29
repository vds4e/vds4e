//! HTTP control-plane state, routing, and shared API responses.

mod adapters;
mod host_telemetry;
mod runs;
mod telemetry;

mod packages;
pub use packages::PackageEnvironment;
use packages::{
    DeviceTemplate, IMPORT_BODY_LIMIT_BYTES, TemplateMap, delete_device_package,
    device_package_image, device_packages, import_device_package, install_registry_package,
    registry_packages, template_catalog,
};
mod adapter_routes;
use adapter_routes::{
    adapters, attach_adapter_device, create_adapter, detach_adapter_device, load_adapter,
    unload_adapter,
};
mod devices;
use devices::{
    create_device, device, device_commands, device_state, device_templates, devices, registers,
    reset_device, write_register,
};
mod flows;
use flows::{apply_device_flow, device_flow, remove_applied_flow};
mod scenarios;
use scenarios::{cancel_run, run, run_result, run_result_junit, run_scenario, scenario, scenarios};
mod faults;
use faults::{disable_fault, enable_fault, faults};
mod events;
use events::events;
mod topology;
use topology::topology;
mod origin_guard;
pub use origin_guard::AllowedOrigins;

use std::{
    collections::HashMap,
    fs,
    path::{Component, Path as FsPath, PathBuf},
    sync::{Arc, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use vds_core::{
    clock::SimulatorClock,
    config::ServerConfig,
    device::Device,
    device_package::DevicePackage,
    registry::{DeviceRegistry, DeviceSnapshot},
};
use vds_device_model::{DeviceModel, ModelError};
use vds_events::{EventBus, EventDraft, EventPayload, PersistenceStatus};
use vds_scenario::{JUnitReportMetadata, ScenarioDocument, ScenarioResult, to_junit_xml};

pub use adapters::{
    AdapterBinding, AdapterDriver, AdapterError, AdapterManager, AdapterSnapshot, AdapterState,
    DriverReadiness,
};
pub use runs::{RunManager, RunRecord, RunStatus};

#[derive(Clone)]
pub struct ApiState {
    pub registry: Arc<DeviceRegistry>,
    pub events: Arc<EventBus>,
    pub scenarios: Arc<HashMap<String, ScenarioDocument>>,
    pub runs: Arc<RunManager>,
    pub adapters: Arc<AdapterManager>,
    pub config: ServerConfig,
    /// Templates of the configured packages; installed ones are read on demand.
    configured_templates: Arc<TemplateMap>,
    /// Template each runtime device was created from, by device ID.
    device_instances: Arc<RwLock<TemplateMap>>,
    /// Keeps a package from being removed while a device is created from it.
    package_lock: Arc<std::sync::Mutex<()>>,
    packages: Arc<PackageEnvironment>,
    /// Where applied behavior flows are kept; `None` keeps them in memory only.
    applied_flows: Option<flows::AppliedFlows>,
    clock: Arc<dyn SimulatorClock>,
    host_telemetry: Arc<std::sync::Mutex<host_telemetry::HostTelemetrySampler>>,
    web_root: Option<PathBuf>,
    allowed_origins: AllowedOrigins,
}

impl ApiState {
    pub(crate) fn new_persistent(
        config: ServerConfig,
        registry: Arc<DeviceRegistry>,
        events: Arc<EventBus>,
        clock: Arc<dyn SimulatorClock>,
    ) -> Result<Self, String> {
        let mut state = Self::new(config, registry, events, clock)?;
        state.adapters = Arc::new(
            AdapterManager::system(&state.config)
                .map_err(|error| format!("adapter state: {error}"))?,
        );
        state.applied_flows = flows::AppliedFlows::from_environment();
        flows::restore_applied_flows(&state);
        Ok(state)
    }

    /// Creates API state and loads configured scenario documents.
    ///
    /// # Errors
    /// Returns an error when a scenario file cannot be read or parsed, or when
    /// `VDS4E_ALLOWED_ORIGINS` is invalid.
    pub fn new(
        config: ServerConfig,
        registry: Arc<DeviceRegistry>,
        events: Arc<EventBus>,
        clock: Arc<dyn SimulatorClock>,
    ) -> Result<Self, String> {
        let mut scenarios = HashMap::new();
        for path in config
            .resolved_scenarios()
            .map_err(|error| error.to_string())?
        {
            let yaml = fs::read_to_string(&path).map_err(|error| {
                format!("failed to read scenario '{}': {error}", path.display())
            })?;
            let scenario = ScenarioDocument::from_yaml(&yaml)
                .map_err(|error| format!("invalid scenario '{}': {error}", path.display()))?;
            let id = scenario.scenario.id.clone();
            if scenarios.insert(id.clone(), scenario).is_some() {
                return Err(format!("duplicate scenario id '{id}'"));
            }
        }
        let mut templates = TemplateMap::new();
        for package in config
            .resolved_device_packages()
            .map_err(|error| error.to_string())?
        {
            let template = DeviceTemplate::load(&package)?;
            templates
                .entry(template.id().to_owned())
                .or_insert_with(|| Arc::new(template));
        }
        Ok(Self {
            registry,
            events,
            scenarios: Arc::new(scenarios),
            runs: Arc::new(RunManager::default()),
            adapters: Arc::new(AdapterManager::system_ephemeral(&config)),
            config,
            device_instances: Arc::new(RwLock::new(templates.clone())),
            configured_templates: Arc::new(templates),
            package_lock: Arc::default(),
            packages: Arc::new(PackageEnvironment::default()),
            applied_flows: None,
            clock,
            host_telemetry: Arc::new(std::sync::Mutex::new(
                host_telemetry::HostTelemetrySampler::new(),
            )),
            web_root: discover_web_root(),
            allowed_origins: AllowedOrigins::from_environment()?,
        })
    }

    /// Replaces where device packages are stored and fetched from.
    #[must_use]
    pub fn with_package_environment(mut self, environment: PackageEnvironment) -> Self {
        self.packages = Arc::new(environment);
        self
    }

    /// Replaces the names and origins accepted besides localhost and IP addresses.
    #[must_use]
    pub fn with_allowed_origins(mut self, allowed: AllowedOrigins) -> Self {
        self.allowed_origins = allowed;
        self
    }
}

pub fn router(state: ApiState) -> Router {
    let guard = middleware::from_fn_with_state(state.allowed_origins.clone(), origin_guard::guard);
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/clock", get(clock))
        .route("/api/v1/devices", get(devices).post(create_device))
        .route("/api/v1/device-models", get(device_templates))
        .route("/api/v1/device-packages", get(device_packages))
        .route(
            "/api/v1/device-packages/{id}",
            delete(delete_device_package),
        )
        .route(
            "/api/v1/device-packages/{id}/image",
            get(device_package_image),
        )
        .route(
            "/api/v1/device-packages/import",
            post(import_device_package).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT_BYTES)),
        )
        .route("/api/v1/registry/packages", get(registry_packages))
        .route("/api/v1/registry/install", post(install_registry_package))
        .route("/api/v1/adapters", get(adapters).post(create_adapter))
        .route("/api/v1/adapters/{id}/load", post(load_adapter))
        .route("/api/v1/adapters/{id}/unload", post(unload_adapter))
        .route(
            "/api/v1/adapters/{id}/bindings",
            post(attach_adapter_device),
        )
        .route(
            "/api/v1/adapters/{id}/bindings/{device_id}",
            delete(detach_adapter_device),
        )
        .route("/api/v1/devices/{id}", get(device))
        .route("/api/v1/devices/{id}/commands", get(device_commands))
        .route(
            "/api/v1/devices/{id}/flow",
            get(device_flow)
                .put(apply_device_flow)
                .delete(remove_applied_flow),
        )
        .route("/api/v1/devices/{id}/registers", get(registers))
        .route(
            "/api/v1/devices/{id}/registers/{address}",
            post(write_register),
        )
        .route("/api/v1/devices/{id}/state", get(device_state))
        .route("/api/v1/devices/{id}/reset", post(reset_device))
        .route("/api/v1/scenarios", get(scenarios))
        .route("/api/v1/scenarios/{id}", get(scenario))
        .route("/api/v1/scenarios/{id}/run", post(run_scenario))
        .route("/api/v1/runs/{run_id}", get(run))
        .route("/api/v1/runs/{run_id}/cancel", post(cancel_run))
        .route("/api/v1/runs/{run_id}/result", get(run_result))
        .route("/api/v1/runs/{run_id}/result/junit", get(run_result_junit))
        .route("/api/v1/topology", get(topology))
        .route("/api/v1/faults", get(faults))
        .route("/api/v1/faults/{id}/enable", post(enable_fault))
        .route("/api/v1/faults/{id}/disable", post(disable_fault))
        .route("/api/v1/telemetry/buses", get(telemetry::bus_telemetry))
        .route("/api/v1/events", get(events))
        .fallback(serve_web)
        // Last, so that it covers every route above and the fallback.
        .layer(guard)
        .with_state(state)
}

fn discover_web_root() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VDS4E_WEB_ROOT").map(PathBuf::from) {
        return path.join("index.html").is_file().then_some(path);
    }
    [
        PathBuf::from("build/web"),
        PathBuf::from("/usr/local/share/vds4e/web"),
        PathBuf::from("/usr/share/vds4e/web"),
    ]
    .into_iter()
    .find(|path| path.join("index.html").is_file())
}

fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

async fn serve_web(State(state): State<ApiState>, uri: Uri) -> Response {
    if is_api_path(uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(root) = state.web_root.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(relative) = safe_web_path(uri.path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let requested = root.join(&relative);
    let selected = if relative.as_os_str().is_empty() {
        root.join("index.html")
    } else if tokio::fs::metadata(&requested)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        requested
    } else if relative.extension().is_none() {
        root.join("index.html")
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match tokio::fs::read(&selected).await {
        Ok(bytes) => {
            let cache_control = if uri.path().starts_with("/assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, web_content_type(&selected))
                .header(header::CACHE_CONTROL, cache_control)
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn safe_web_path(path: &str) -> Option<PathBuf> {
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some(PathBuf::new());
    }
    let path = PathBuf::from(trimmed);
    path.components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then_some(path)
}

fn web_content_type(path: &FsPath) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    system: host_telemetry::SystemMetrics,
    event_store: EventStoreHealth,
}

/// Counters since the server started. Lost writes do not change `status`,
/// because the simulator and the live event stream keep working.
#[derive(Serialize)]
struct EventStoreHealth {
    enabled: bool,
    degraded: bool,
    dropped_events: u64,
    failed_batches: u64,
}

impl From<PersistenceStatus> for EventStoreHealth {
    fn from(status: PersistenceStatus) -> Self {
        Self {
            enabled: status.enabled,
            degraded: status.degraded(),
            dropped_events: status.dropped_events,
            failed_batches: status.failed_batches,
        }
    }
}

async fn health(State(state): State<ApiState>) -> Json<Health> {
    let system = state
        .host_telemetry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sample();
    Json(Health {
        status: "ok",
        system,
        event_store: state.events.persistence_status().into(),
    })
}

#[derive(Serialize)]
struct ClockSnapshot {
    virtual_time_ns: u64,
}

async fn clock(State(state): State<ApiState>) -> Json<ClockSnapshot> {
    Json(ClockSnapshot {
        virtual_time_ns: state.clock.now_ns(),
    })
}

type ApiResult<T> = Result<T, ApiError>;
#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}
impl ApiError {
    fn bad_request(code: &'static str, message: String) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message,
        }
    }
    fn not_found(code: &'static str, message: String) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message,
        }
    }
    fn conflict(code: &'static str, message: String) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message,
        }
    }
    fn internal(code: &'static str, message: String) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code,
            message,
        }
    }
    fn adapter(error: AdapterError) -> Self {
        let (status, code, message) = match error {
            AdapterError::NotFound(message) => {
                (StatusCode::NOT_FOUND, "adapter_not_found", message)
            }
            AdapterError::Duplicate(message) => {
                (StatusCode::CONFLICT, "adapter_id_conflict", message)
            }
            AdapterError::Invalid(message) => (StatusCode::BAD_REQUEST, "adapter_invalid", message),
            AdapterError::Conflict(message) => (StatusCode::CONFLICT, "adapter_conflict", message),
            AdapterError::AuthorizationRequired(message) => (
                StatusCode::FORBIDDEN,
                "adapter_authorization_required",
                message,
            ),
            AdapterError::DriverUnavailable(message) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "adapter_driver_unavailable",
                message,
            ),
            AdapterError::Process(message) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "adapter_process_failed",
                message,
            ),
            AdapterError::Persistence(message) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "adapter_persistence_failed",
                message,
            ),
        };
        Self {
            status,
            code,
            message,
        }
    }
    fn device(error: vds_core::device::DeviceError) -> Self {
        let status = if matches!(error, vds_core::device::DeviceError::NotFound(_)) {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::BAD_REQUEST
        };
        let code = error.code();
        let message = error.to_string();
        drop(error);
        Self {
            status,
            code,
            message,
        }
    }
}
#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                code: self.code,
                message: self.message,
            }),
        )
            .into_response()
    }
}

#[cfg(test)]
mod web_asset_tests {
    use super::{safe_web_path, web_content_type};
    use std::path::Path;

    #[test]
    fn web_paths_reject_parent_traversal() {
        assert!(safe_web_path("/assets/app.js").is_some());
        assert!(safe_web_path("/devices/example").is_some());
        assert!(safe_web_path("/../etc/passwd").is_none());
        assert!(safe_web_path("/assets/../secret").is_none());
    }

    #[test]
    fn web_content_types_cover_vite_assets() {
        assert_eq!(
            web_content_type(Path::new("index.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            web_content_type(Path::new("assets/app.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            web_content_type(Path::new("assets/app.css")),
            "text/css; charset=utf-8"
        );
        assert_eq!(
            web_content_type(Path::new("assets/logo.svg")),
            "image/svg+xml"
        );
    }
}

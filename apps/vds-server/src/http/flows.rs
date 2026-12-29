//! Applying behavior flows to running devices.
//!
//! An applied flow is kept beside the adapter state, not in the device package:
//! packages can be read-only and are replaced by updates.

use std::{
    fs, io,
    path::{Path as FsPath, PathBuf},
};

use super::{
    ApiError, ApiResult, ApiState, Arc, DeviceTemplate, EventDraft, EventPayload, Json, Path,
    State, StatusCode,
    devices::{instance_template, valid_device_id},
    template_catalog,
};

const APPLIED_MARKER: &str = "applied";

/// Directory of applied flows, one JSON document per device ID.
#[derive(Clone, Debug)]
pub(super) struct AppliedFlows(PathBuf);

impl AppliedFlows {
    /// `VDS4E_FLOW_STATE`, else `~/.vds4e/flows`.
    pub(super) fn from_environment() -> Option<Self> {
        std::env::var_os("VDS4E_FLOW_STATE")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".vds4e/flows"))
            })
            .map(Self)
    }

    pub(super) fn at(directory: PathBuf) -> Self {
        Self(directory)
    }

    fn path(&self, device_id: &str) -> io::Result<PathBuf> {
        if valid_device_id(device_id) {
            Ok(self.0.join(format!("{device_id}.json")))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("device id '{device_id}' cannot name a file"),
            ))
        }
    }

    fn load(&self, device_id: &str) -> io::Result<Option<serde_json::Value>> {
        match fs::read(self.path(device_id)?) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn save(&self, device_id: &str, flow: &serde_json::Value) -> io::Result<()> {
        let path = self.path(device_id)?;
        fs::create_dir_all(&self.0)?;
        let staging = path.with_extension("json.tmp");
        fs::write(&staging, serde_json::to_vec_pretty(flow)?)?;
        fs::rename(staging, path)
    }

    fn remove(&self, device_id: &str) -> io::Result<()> {
        match fs::remove_file(self.path(device_id)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Runs the flows applied in earlier sessions. A flow that no longer fits its
/// device is reported and the packaged behavior stays.
pub(super) fn restore_applied_flows(state: &ApiState) {
    let Some(store) = &state.applied_flows else {
        return;
    };
    for (id, template) in state.configured_templates.iter() {
        let result = match store.load(id) {
            Ok(None) => continue,
            Ok(Some(flow)) => template
                .with_flow(flow)
                .map_err(|error| error.to_string())
                .and_then(|template| {
                    run_template(state, id, Arc::new(template)).map_err(|error| error.message)
                }),
            Err(error) => Err(error.to_string()),
        };
        match result {
            Ok(()) => tracing::info!(
                component = "devices",
                device_id = id,
                "applied flow restored"
            ),
            Err(error) => tracing::warn!(
                component = "devices",
                device_id = id,
                error,
                "applied flow could not be restored; the packaged behavior runs"
            ),
        }
    }
}

pub(super) async fn device_flow(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let template = instance_template(&state, &id)?;
    let mut flow = template.flow.clone().ok_or_else(|| {
        ApiError::not_found(
            "device_flow_not_found",
            format!("device '{id}' does not run a behavior flow"),
        )
    })?;
    if let Some(device_id) = flow.pointer_mut("/metadata/behavior/device_id") {
        *device_id = serde_json::Value::String(id);
    }
    if template.flow_applied
        && let Some(metadata) = flow
            .pointer_mut("/metadata")
            .and_then(serde_json::Value::as_object_mut)
    {
        metadata.insert(APPLIED_MARKER.to_owned(), true.into());
    }
    Ok(Json(flow))
}

/// Validates a flow, keeps it for the next start and restarts the device with it.
pub(super) async fn apply_device_flow(
    State(state): State<ApiState>,
    Path(id): Path<String>,
    Json(mut flow): Json<serde_json::Value>,
) -> ApiResult<StatusCode> {
    let _packages = state
        .package_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(metadata) = flow
        .pointer_mut("/metadata")
        .and_then(serde_json::Value::as_object_mut)
    {
        metadata.remove(APPLIED_MARKER);
    }
    let template = instance_template(&state, &id)?
        .with_flow(flow.clone())
        .map_err(|error| ApiError::bad_request("invalid_device_flow", error.to_string()))?;
    // Building also checks the registers and values the flow names.
    build(&state, &id, &template)?;
    if let Some(store) = persistent_store(&state, &id) {
        store
            .save(&id, &flow)
            .map_err(|error| storage_error(&error))?;
    }
    run_template(&state, &id, Arc::new(template))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Drops the applied flow and restarts the device with its packaged behavior.
pub(super) async fn remove_applied_flow(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let _packages = state
        .package_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let current = instance_template(&state, &id)?;
    if !current.flow_applied {
        return Err(ApiError::not_found(
            "applied_flow_not_found",
            format!("device '{id}' runs its packaged behavior"),
        ));
    }
    let packaged = template_catalog(&state)
        .remove(current.id())
        .ok_or_else(|| {
            ApiError::not_found(
                "device_template_not_found",
                format!("device package '{}' is no longer installed", current.id()),
            )
        })?;
    build(&state, &id, &packaged)?;
    if let Some(store) = persistent_store(&state, &id) {
        store.remove(&id).map_err(|error| storage_error(&error))?;
    }
    run_template(&state, &id, packaged)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Devices created through the API end with the server, and so do their flows.
fn persistent_store<'a>(state: &'a ApiState, id: &str) -> Option<&'a AppliedFlows> {
    state
        .applied_flows
        .as_ref()
        .filter(|_| state.configured_templates.contains_key(id))
}

fn storage_error(error: &io::Error) -> ApiError {
    ApiError::internal(
        "device_flow_storage_failed",
        format!("the applied flow could not be stored: {error}"),
    )
}

fn build(
    state: &ApiState,
    id: &str,
    template: &DeviceTemplate,
) -> ApiResult<Arc<dyn super::Device>> {
    template
        .build(id, &state.clock)
        .map_err(|error| ApiError::bad_request("invalid_device_flow", error.to_string()))
}

fn run_template(state: &ApiState, id: &str, template: Arc<DeviceTemplate>) -> ApiResult<()> {
    let device = build(state, id, &template)?;
    let virtual_time_ns = device.virtual_time_ns();
    state.registry.replace(device).map_err(ApiError::device)?;
    state
        .device_instances
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id.to_owned(), template);
    let _ = state.events.publish(EventDraft {
        virtual_time_ns,
        device_id: Some(id.to_owned()),
        scenario_run_id: None,
        payload: EventPayload::DeviceReset {
            result: "success".to_owned(),
        },
    });
    Ok(())
}

impl ApiState {
    /// Keeps applied flows in `directory` and runs the ones already there.
    #[must_use]
    pub fn with_applied_flows(mut self, directory: &FsPath) -> Self {
        self.applied_flows = Some(AppliedFlows::at(directory.to_path_buf()));
        restore_applied_flows(&self);
        self
    }
}

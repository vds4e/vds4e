//! HTTP endpoints for device fault inspection and control.

use super::{
    ApiError, ApiResult, ApiState, Deserialize, Json, Path, Query, Serialize, State, StatusCode,
};

#[derive(Serialize)]
pub(super) struct FaultDto {
    id: String,
    device_id: String,
    enabled: bool,
    priority: i32,
    persistent: bool,
    trigger: String,
    action: String,
}

/// Selects one of several devices that have the same fault.
#[derive(Deserialize)]
pub(super) struct FaultTarget {
    device_id: Option<String>,
}

pub(super) async fn faults(State(state): State<ApiState>) -> ApiResult<Json<Vec<FaultDto>>> {
    Ok(Json(
        state
            .registry
            .fault_snapshots()
            .map_err(ApiError::device)?
            .into_iter()
            .map(|item| FaultDto {
                id: item.fault.id,
                device_id: item.device_id,
                enabled: item.fault.enabled,
                priority: item.fault.priority,
                persistent: item.fault.persistent,
                trigger: item.fault.trigger.to_owned(),
                action: item.fault.action.to_owned(),
            })
            .collect(),
    ))
}
pub(super) async fn enable_fault(
    State(state): State<ApiState>,
    Path(id): Path<String>,
    Query(target): Query<FaultTarget>,
) -> ApiResult<StatusCode> {
    set_fault(&state, &target, &id, true)?;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn disable_fault(
    State(state): State<ApiState>,
    Path(id): Path<String>,
    Query(target): Query<FaultTarget>,
) -> ApiResult<StatusCode> {
    set_fault(&state, &target, &id, false)?;
    Ok(StatusCode::NO_CONTENT)
}
fn set_fault(state: &ApiState, target: &FaultTarget, id: &str, enabled: bool) -> ApiResult<()> {
    match state
        .registry
        .set_fault_enabled(target.device_id.as_deref(), id, enabled)
        .map_err(ApiError::device)?
    {
        1 => Ok(()),
        0 => Err(ApiError::not_found(
            "fault_not_found",
            format!("fault '{id}' was not found"),
        )),
        count => Err(ApiError::conflict(
            "fault_ambiguous",
            format!("fault '{id}' matched {count} devices; select one with device_id"),
        )),
    }
}

//! Applying behavior flows to running devices through the control API.

use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig, registry::DeviceRegistry};
use vds_events::EventBus;
use vds_server::{
    http::{ApiState, router},
    load_registry_with_clock,
};

const DEVICE: &str = "bosch-bme280";
const FLOW_URI: &str = "/api/v1/devices/bosch-bme280/flow";

struct Bench {
    state: ApiState,
    registry: Arc<DeviceRegistry>,
    clock: Arc<ManualClock>,
    app: Router,
}

/// Directory of applied flows that is removed when the test ends.
struct FlowDirectory(PathBuf);

impl FlowDirectory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("vds4e-flows-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join(format!("{DEVICE}.json"))
    }
}

impl Drop for FlowDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(directory: &FlowDirectory) -> Bench {
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples")
        .canonicalize()
        .unwrap();
    let config = ServerConfig::from_yaml(&format!(
        r"
schema_version: 1
server: {{ control_address: '127.0.0.1:0' }}
data_plane: {{ unix_socket: /tmp/vds4e-flow-test.sock }}
observability: {{ log_level: info }}
device_packages: ['{0}/bosch-bme280', '{0}/generic-gpio-bank']
",
        examples.display()
    ))
    .unwrap();
    let clock = Arc::new(ManualClock::default());
    let registry = Arc::new(load_registry_with_clock(&config, clock.clone()).unwrap());
    let state = ApiState::new(
        config,
        Arc::clone(&registry),
        Arc::new(EventBus::default()),
        clock.clone(),
    )
    .unwrap()
    .with_applied_flows(&directory.0);
    Bench {
        app: router(state.clone()),
        state,
        registry,
        clock,
    }
}

impl Bench {
    async fn request(&self, method: &str, uri: &str, body: Option<&Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    fn temperature_msb(&self) -> u64 {
        self.registry.read_register(DEVICE, "temp_msb").unwrap()
    }

    fn state(&self) -> Option<String> {
        self.registry.current_state(DEVICE).unwrap()
    }

    fn advance_one_second(&self) {
        self.clock.advance(Duration::from_secs(1)).unwrap();
        self.registry.run_due_events().unwrap();
    }
}

fn state_node(kind: &str, name: &str, temperature_msb: u8) -> Value {
    json!({
        "id": name,
        "kind": format!("device_behavior.{kind}"),
        "position": { "x": 0, "y": 0 },
        "data": {
            "label": name, "state_name": name,
            "entry_actions": [{
                "kind": "set_register", "register": "temp_msb",
                "value": format!("0x{temperature_msb:02X}"), "allow_read_only_internal": true
            }]
        }
    })
}

/// Goes from `cold` to `warm` after one second.
fn warming_flow() -> Value {
    json!({
        "schema_version": 1,
        "flow": {
            "id": "warming", "name": "Warming", "kind": "device_behavior", "revision": 3,
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        },
        "nodes": [state_node("initial_state", "cold", 0x10), state_node("state", "warm", 0x20)],
        "edges": [{
            "id": "warm-up", "kind": "device_behavior.transition",
            "source": "cold", "target": "warm",
            "data": { "trigger_type": "event", "trigger": "tick", "delay_value": 1, "delay_unit": "s" }
        }],
        "viewport": { "x": 0, "y": 0, "zoom": 1 },
        "metadata": { "behavior": { "device_id": DEVICE }, "applied": true }
    })
}

#[tokio::test]
async fn applied_flow_runs_at_once_and_survives_a_restart() {
    let directory = FlowDirectory::new("restart");
    let bench = start(&directory);
    let packaged_msb = bench.temperature_msb();

    let (status, body) = bench.request("PUT", FLOW_URI, Some(&warming_flow())).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(bench.state().as_deref(), Some("cold"));
    assert_eq!(bench.temperature_msb(), 0x10);
    bench.advance_one_second();
    assert_eq!(bench.state().as_deref(), Some("warm"));
    assert_eq!(bench.temperature_msb(), 0x20);

    let (_, flow) = bench.request("GET", FLOW_URI, None).await;
    assert_eq!(flow["flow"]["id"], "warming");
    assert_eq!(flow["metadata"]["applied"], true);
    let stored: Value = serde_json::from_slice(&std::fs::read(directory.file()).unwrap()).unwrap();
    assert!(stored["metadata"].get("applied").is_none());

    let restarted = start(&directory);
    assert_eq!(restarted.state().as_deref(), Some("cold"));

    let (status, _) = restarted.request("DELETE", FLOW_URI, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(restarted.temperature_msb(), packaged_msb);
    assert!(!directory.file().exists());
    let (status, body) = restarted.request("DELETE", FLOW_URI, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "applied_flow_not_found");
}

#[tokio::test]
async fn rejected_flow_leaves_the_running_device_alone() {
    let directory = FlowDirectory::new("rejected");
    let bench = start(&directory);
    bench.request("PUT", FLOW_URI, Some(&warming_flow())).await;
    bench.advance_one_second();

    let mut unknown_register = warming_flow();
    unknown_register["nodes"][0]["data"]["entry_actions"][0]["register"] = json!("missing");
    for invalid in [unknown_register, json!({ "nodes": [] })] {
        let (status, body) = bench.request("PUT", FLOW_URI, Some(&invalid)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalid_device_flow");
    }

    assert_eq!(bench.state().as_deref(), Some("warm"));
    let stored = std::fs::read_to_string(directory.file()).unwrap();
    assert!(!stored.contains("missing"));
}

#[tokio::test]
async fn only_devices_that_execute_flows_accept_one() {
    let directory = FlowDirectory::new("unsupported");
    let bench = start(&directory);
    let gpio = bench.registry.snapshots().unwrap();
    let gpio = &gpio.iter().find(|device| device.bus == "gpio").unwrap().id;

    let uri = format!("/api/v1/devices/{gpio}/flow");
    let (status, body) = bench.request("PUT", &uri, Some(&warming_flow())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_device_flow");
    let (status, _) = bench
        .request("PUT", "/api/v1/devices/unknown/flow", Some(&warming_flow()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!directory.0.exists());
}

#[tokio::test]
async fn flow_of_a_created_device_is_not_stored() {
    let directory = FlowDirectory::new("created");
    let bench = start(&directory);
    let created = json!({ "template_id": DEVICE, "device_id": "second" });
    bench
        .request("POST", "/api/v1/devices", Some(&created))
        .await;

    let uri = "/api/v1/devices/second/flow";
    let (status, _) = bench.request("PUT", uri, Some(&warming_flow())).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        bench.registry.current_state("second").unwrap().as_deref(),
        Some("cold")
    );
    assert_ne!(bench.state().as_deref(), Some("cold"));
    assert!(!directory.0.exists());
    let (status, _) = bench.request("DELETE", uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn unusable_stored_flow_does_not_stop_the_server() {
    let directory = FlowDirectory::new("unusable");
    std::fs::create_dir_all(&directory.0).unwrap();
    std::fs::write(directory.file(), "{ truncated").unwrap();

    let bench = start(&directory);

    assert_ne!(bench.state().as_deref(), Some("cold"));
    assert!(
        bench
            .state
            .registry
            .read_register(DEVICE, "temp_msb")
            .is_ok()
    );
}

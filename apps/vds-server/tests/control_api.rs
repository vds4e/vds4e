use std::{fs, path::Path, sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use futures_util::StreamExt;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig};
use vds_events::{EventBus, EventDraft, EventPayload};
use vds_server::{
    http::{
        AdapterDriver, AdapterError, AdapterManager, AdapterSnapshot, ApiState, DriverReadiness,
        router,
    },
    load_registry_with_clock,
};

const FLASH: &str = "micron-mt25ql256aba8esf-0sit";

struct FakeAdapterDriver;

impl AdapterDriver for FakeAdapterDriver {
    fn readiness(&self) -> DriverReadiness {
        DriverReadiness::Ready
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if adapter.bus_type == "gpio" {
            Ok(vec![3000])
        } else {
            Ok((2000_u32..)
                .zip(adapter.bindings.iter())
                .map(|(pid, _)| pid)
                .collect())
        }
    }

    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        (adapter.bus_type == "gpio").then(|| "/dev/gpiochip4".to_owned())
    }

    fn attach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &vds_server::http::AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Ok(2999)
    }

    fn detach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &vds_server::http::AdapterBinding,
    ) -> Result<u32, AdapterError> {
        let position = adapter
            .bindings
            .iter()
            .position(|existing| existing.device_id == binding.device_id)
            .unwrap();
        Ok(adapter.daemon_pids[position])
    }

    fn unload(&self, _adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        Ok(())
    }
}

fn config() -> ServerConfig {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let package = root
        .join("device-models/examples/micron-mt25ql256aba8esf-0sit")
        .canonicalize()
        .unwrap();
    let gpio_package = root
        .join("device-models/examples/generic-gpio-bank")
        .canonicalize()
        .unwrap();
    ServerConfig::from_yaml(&format!(
        r"
schema_version: 1
server: {{ control_address: '127.0.0.1:0' }}
data_plane: {{ unix_socket: /tmp/vds4e-control-test.sock }}
observability: {{ log_level: info }}
device_packages: ['{}', '{}']
",
        package.display(),
        gpio_package.display()
    ))
    .unwrap()
}

fn state() -> ApiState {
    let config = config();
    let clock = Arc::new(ManualClock::default());
    let registry = load_registry_with_clock(&config, clock.clone()).unwrap();
    ApiState::new(
        config,
        Arc::new(registry),
        Arc::new(EventBus::default()),
        clock,
    )
    .unwrap()
}

fn state_with_fake_adapters() -> ApiState {
    let mut state = state();
    state.adapters = Arc::new(AdapterManager::new(Arc::new(FakeAdapterDriver)));
    state
}

async fn json_request(
    app: axum::Router,
    method: &str,
    uri: &str,
) -> (StatusCode, serde_json::Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

async fn json_request_with_body(
    app: axum::Router,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn faults_can_be_enabled_and_devices_created_written_and_reset() {
    let app = router(state());
    let fault = "/api/v1/faults/mt25ql_page_program_timeout/enable";
    let (status, _) = json_request(app.clone(), "POST", fault).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, faults) = json_request(app.clone(), "GET", "/api/v1/faults").await;
    let mut faults = faults.as_array().unwrap().iter();
    assert!(faults.any(|fault| fault["enabled"] == true));

    let request =
        |template: &str, id: &str| serde_json::json!({ "template_id": template, "device_id": id });
    let create = async |template: &str, id: &str| {
        json_request_with_body(
            app.clone(),
            "POST",
            "/api/v1/devices",
            request(template, id),
        )
        .await
    };
    let (status, created) = create(FLASH, "flash-1").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["bus"], "spi");
    assert_eq!(created["package_id"], FLASH);
    for (template, id, code) in [
        (FLASH, "flash-1", "device_id_conflict"),
        ("missing", "flash-2", "device_template_not_found"),
        (FLASH, "invalid id", "invalid_device_id"),
    ] {
        assert_eq!(create(template, id).await.1["code"], code);
    }
    let (_, devices) = json_request(app.clone(), "GET", "/api/v1/devices").await;
    assert_eq!(devices.as_array().unwrap().len(), 3);

    let writable = async |device: &str| {
        let uri = format!("/api/v1/devices/{device}/registers");
        let (_, registers) = json_request(app.clone(), "GET", &uri).await;
        let mut registers = registers.as_array().unwrap().iter();
        registers
            .find(|register| register["access"] == "rw")
            .unwrap()
            .clone()
    };
    let initial = writable("flash-1").await;
    let (status, _) = json_request_with_body(
        app.clone(),
        "POST",
        &format!("/api/v1/devices/flash-1/registers/{}", initial["address"]),
        serde_json::json!({ "value": 0x5A }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(writable("flash-1").await["value"], 0x5A);
    assert_eq!(writable(FLASH).await, initial, "instances are independent");
    let (status, _) = json_request(app.clone(), "POST", "/api/v1/devices/flash-1/reset").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(writable("flash-1").await, initial);
}

#[tokio::test]
async fn adapter_api_manages_spi_bindings_and_lifecycle() {
    let app = router(state_with_fake_adapters());
    let (status, adapters) = json_request(app.clone(), "GET", "/api/v1/adapters").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(adapters[0]["id"], "spi0");
    assert_eq!(adapters[0]["readiness"], "ready");

    let (status, attached) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/adapters/spi0/bindings",
        serde_json::json!({ "device_id": FLASH, "endpoint": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(attached["bindings"][0]["device_path"], "/dev/spidev0.0");

    let (status, loaded) = json_request(app.clone(), "POST", "/api/v1/adapters/spi0/load").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(loaded["state"], "loaded");
    assert_eq!(loaded["daemon_pids"][0], 2000);

    let (status, conflict) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/adapters/spi0/bindings",
        serde_json::json!({ "device_id": FLASH, "endpoint": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "adapter_conflict");

    let (status, _) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/devices",
        serde_json::json!({ "template_id": FLASH, "device_id": "hot-device" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, hot_attached) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/adapters/spi0/bindings",
        serde_json::json!({ "device_id": "hot-device", "endpoint": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hot_attached["state"], "loaded");
    assert_eq!(hot_attached["daemon_pids"][1], 2999);

    let (status, hot_detached) = json_request(
        app.clone(),
        "DELETE",
        "/api/v1/adapters/spi0/bindings/hot-device",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hot_detached["state"], "loaded");
    assert_eq!(hot_detached["bindings"].as_array().unwrap().len(), 1);

    let (status, unloaded) =
        json_request(app.clone(), "POST", "/api/v1/adapters/spi0/unload").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unloaded["state"], "unloaded");

    let (status, detached) = json_request(
        app,
        "DELETE",
        "/api/v1/adapters/spi0/bindings/micron-mt25ql256aba8esf-0sit",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(detached["bindings"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn adapter_api_creates_a_gpio_adapter_with_the_line_names_of_its_bank() {
    let app = router(state_with_fake_adapters());
    let (status, created) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/adapters",
        serde_json::json!({
            "id": "gpio0",
            "name": "GPIO 0",
            "bus_type": "gpio",
            "line_count": 32
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["driver"], "gpio-sim");
    assert_eq!(created["line_count"], 32);
    assert!(created["bindings"].as_array().unwrap().is_empty());

    let (status, attached) = json_request_with_body(
        app.clone(),
        "POST",
        "/api/v1/adapters/gpio0/bindings",
        serde_json::json!({ "device_id": "generic-gpio-bank-32", "endpoint": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(attached["bindings"][0]["device_path"], "/dev/gpiochipX");
    assert_eq!(attached["bindings"][0]["line_names"][0], "GPIO0");
    assert_eq!(attached["bindings"][0]["line_names"][31], "GPIO31");

    let (status, loaded) = json_request(app, "POST", "/api/v1/adapters/gpio0/load").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(loaded["state"], "loaded");
    assert_eq!(loaded["device_path"], "/dev/gpiochip4");
    assert_eq!(loaded["daemon_pids"][0], 3000);
}

#[tokio::test]
async fn bus_telemetry_is_derived_from_typed_transaction_events() {
    let state = state();
    let events = Arc::clone(&state.events);
    let publish = |virtual_time_ns, payload| {
        let _ = events.publish(EventDraft {
            virtual_time_ns,
            device_id: Some(FLASH.to_owned()),
            scenario_run_id: None,
            payload,
        });
    };
    let started = |id, request: &[u8]| EventPayload::TransactionStarted {
        transaction_id: Some(id),
        request: request.to_vec(),
        gpio_output_lines: None,
    };
    publish(1_000, started(42, &[0x9f, 0, 0, 0]));
    publish(
        3_500,
        EventPayload::TransactionCompleted {
            transaction_id: Some(42),
            response: vec![0x20, 0xBA, 0x19],
            result: "success".to_owned(),
            error_code: None,
        },
    );
    publish(4_000, started(43, &[0x05, 0]));

    let app = router(state);
    let (status, telemetry) = json_request(app, "GET", "/api/v1/telemetry/buses").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(telemetry["window_seconds"], 60);
    let bus = telemetry["buses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bus| bus["device_id"] == FLASH)
        .expect("Micron SPI telemetry");
    assert_eq!(bus["bus_type"], "spi");
    assert_eq!(bus["transactions_total"], 1);
    assert_eq!(bus["in_flight"], 1);
    assert_eq!(bus["latency"]["virtual_avg_ns"], 2500.0);
    assert!(bus["throughput"]["tx_bytes_per_second"].as_f64().unwrap() > 0.0);
}

fn reset_event(result: &str) -> EventDraft {
    EventDraft {
        virtual_time_ns: 1,
        device_id: None,
        scenario_run_id: None,
        payload: EventPayload::DeviceReset {
            result: result.into(),
        },
    }
}

/// Waits for an accepted run to pass and returns its ID.
async fn passed_run(app: &axum::Router, (status, run): (StatusCode, serde_json::Value)) -> String {
    assert_eq!(status, StatusCode::ACCEPTED);
    let run_id = run["run_id"].as_str().unwrap();
    for _ in 0..500 {
        let (_, run) = json_request(app.clone(), "GET", &format!("/api/v1/runs/{run_id}")).await;
        if run["status"] == "passed" {
            return run_id.to_owned();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("scenario run did not pass");
}

#[tokio::test]
async fn packaged_and_edited_scenarios_run_and_their_results_can_be_downloaded() {
    let app = router(state());
    let packaged = "/api/v1/scenarios/mt25ql256-read-jedec-id/run";
    let run_id = passed_run(&app, json_request(app.clone(), "POST", packaged).await).await;
    let uri = format!("/api/v1/runs/{run_id}/result");
    let (_, result) = json_request(app.clone(), "GET", &uri).await;
    assert_eq!(result["status"], "passed");
    let coverage = &result["coverage"]["devices"][0];
    assert_eq!(coverage["commands"]["covered"], 1);

    // The scenario editor sends its definition with the request.
    let definition = serde_json::json!({
        "schema_version": 1,
        "scenario": { "id": "visual_reset", "name": "Visual Reset", "timeout_ms": 1000 },
        "steps": [{ "id": "reset", "action": "reset_device", "device": FLASH }]
    });
    let edited = "/api/v1/scenarios/visual_reset/run?revision=7";
    let started = json_request_with_body(app.clone(), "POST", edited, definition).await;
    let run_id = passed_run(&app, started).await;
    let uri = format!("/api/v1/runs/{run_id}/result/junit");
    let request = Request::get(uri).body(Body::empty()).unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let xml = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let xml = String::from_utf8_lossy(&xml);
    assert!(xml.contains("<testsuite name=\"visual_reset\" tests=\"1\""));
    assert!(xml.contains("name=\"vds4e.scenario_revision\" value=\"7\""));
}

#[tokio::test]
async fn health_reports_events_that_the_store_dropped() {
    let directory = std::env::temp_dir().join(format!("vds4e-health-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("events.sqlite3");
    // Both buses assign ID 1, so the store refuses the second write.
    let other = EventBus::persistent(&path, 8, 8).unwrap();
    let mut state = state();
    state.events = Arc::new(EventBus::persistent(&path, 8, 8).unwrap());
    let _ = other.publish(reset_event("first"));
    drop(other);
    let events = Arc::clone(&state.events);
    let app = router(state);
    let _ = events.publish(reset_event("second"));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while events.persistence_status().dropped_events == 0 {
        assert!(std::time::Instant::now() < deadline, "write did not fail");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (status, health) = json_request(app, "GET", "/api/v1/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["event_store"]["degraded"], true);
    assert_eq!(health["event_store"]["dropped_events"], 1);
    drop(events);
    fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn websocket_reports_a_restart_that_the_cursor_cannot_show() {
    let mut state = state();
    state.events = Arc::new(EventBus::new(4, 8));
    let events = Arc::clone(&state.events);
    for _ in 0..10 {
        let _ = events.publish(reset_event("new run"));
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    // The first two messages for a query, with event batches cut down to their IDs.
    let start = async |query: String| {
        let url = format!("ws://{address}/api/v1/events?{query}");
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let mut messages = Vec::new();
        while messages.len() < 2 {
            let message = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
            let Ok(Some(Ok(Message::Text(text)))) = message else {
                break;
            };
            messages.push(match serde_json::from_str(&text).unwrap() {
                serde_json::Value::Array(batch) => batch
                    .iter()
                    .map(|event| event["event_id"].clone())
                    .collect(),
                other => other,
            });
        }
        serde_json::Value::Array(messages)
    };
    let stream_id = events.stream_id();
    let hello = serde_json::json!({ "event_stream": { "stream_id": stream_id } });
    let restart = |after_event_id: u64| {
        serde_json::json!([
            { "resync_required": {
                "after_event_id": after_event_id,
                "resume_event_id": 7,
                "stream_id": stream_id,
            } },
            [7, 8, 9, 10]
        ])
    };

    // The new IDs have passed the cursor, which can also be below the oldest event.
    assert_eq!(
        start("after_event_id=8&stream_id=old".into()).await,
        restart(8)
    );
    assert_eq!(
        start("after_event_id=2&stream_id=old".into()).await,
        restart(2)
    );
    assert_eq!(
        start("after_event_id=50&stream_id=".into()).await,
        restart(50)
    );

    assert_eq!(
        start("stream_id=".into()).await,
        serde_json::json!([hello, [7, 8, 9, 10]])
    );
    assert_eq!(
        start(format!("after_event_id=8&stream_id={stream_id}")).await,
        serde_json::json!([hello, [9, 10]])
    );
    assert_eq!(
        start(format!("after_event_id=2&stream_id={stream_id}")).await,
        serde_json::json!([
            hello,
            { "resync_required": { "after_event_id": 2, "resume_event_id": 7 } }
        ])
    );

    // A client that does not name a stream gets no new message or field.
    assert_eq!(
        start("after_event_id=8".into()).await,
        serde_json::json!([[9, 10]])
    );
    assert_eq!(
        start("after_event_id=50".into()).await,
        serde_json::json!([
            { "resync_required": { "after_event_id": 50, "resume_event_id": 7 } },
            [7, 8, 9, 10]
        ])
    );
    server.abort();
}

#[tokio::test]
async fn websocket_reports_a_gap_between_the_events_around_it() {
    let mut state = state();
    state.events = Arc::new(EventBus::new(4, 2));
    let events = Arc::clone(&state.events);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    // The replayed first event opens a batch, which the burst then overruns.
    let _ = events.publish(reset_event("first"));
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/events"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    for _ in 0..50 {
        let _ = events.publish(reset_event("burst"));
    }
    let mut received = Vec::new();
    while received.last() != Some(&serde_json::json!(51)) {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .expect("the server sends a message")
            .unwrap()
            .unwrap();
        let Message::Text(text) = message else {
            panic!("expected a text message");
        };
        match serde_json::from_str(&text).unwrap() {
            serde_json::Value::Array(batch) => {
                received.extend(batch.iter().map(|event| event["event_id"].clone()));
            }
            notice => received.push(notice["resync_required"].clone()),
        }
    }
    assert_eq!(
        serde_json::Value::Array(received),
        serde_json::json!([1, { "after_event_id": 1, "resume_event_id": 48 }, 48, 49, 50, 51])
    );
    server.abort();
}

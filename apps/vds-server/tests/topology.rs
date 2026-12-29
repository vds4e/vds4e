//! End-to-end cross-device signal flow: sensor DRDY -> GPIO line -> read-clear.

use std::{fs, path::Path, sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig, device::SpiWireConfig};
use vds_events::{EventBus, EventPayload};
use vds_server::{
    http::{ApiState, router},
    load_registry_with_clock,
};

const SENSOR: &str = "spi-sensor-drdy";
const BANK: &str = "generic-gpio-bank-32";

async fn connections(state: &ApiState) -> Value {
    let request = Request::get("/api/v1/topology")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let topology: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(topology["attached"], true);
    topology["connections"].clone()
}

/// Writes a topology file and returns it with a configuration that uses it.
fn configured(label: &str, connections: &str) -> (std::path::PathBuf, ServerConfig) {
    let path = std::env::temp_dir().join(format!(
        "vds4e-topology-{label}-{}.yaml",
        std::process::id()
    ));
    fs::write(
        &path,
        format!("schema_version: 1\nconnections:\n{connections}"),
    )
    .unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples")
        .canonicalize()
        .unwrap();
    let config = ServerConfig::from_yaml(&format!(
        r"
schema_version: 1
server: {{ control_address: '127.0.0.1:0' }}
data_plane: {{ unix_socket: /tmp/vds4e-topology-test.sock }}
observability: {{ log_level: info }}
topology: '{}'
device_packages: ['{1}/spi-sensor-drdy', '{1}/generic-gpio-bank']
",
        path.display(),
        examples.display(),
    ))
    .unwrap();
    (path, config)
}

#[test]
fn invalid_topologies_fail_registry_loading() {
    for (label, from, line) in [
        ("host-driven", format!("{SENSOR}.drdy"), "GPIO0"),
        ("unknown-signal", format!("{SENSOR}.missing"), "GPIO16"),
        ("unknown-device", "ghost0.drdy".to_owned(), "GPIO16"),
    ] {
        let connection = format!("  - {{ from: {from}, to: {BANK}.{line} }}\n");
        let (path, config) = configured(label, &connection);
        let result = load_registry_with_clock(&config, Arc::new(ManualClock::default()));
        assert!(result.is_err(), "{label} must be rejected");
        let _ = fs::remove_file(path);
    }
}

#[tokio::test]
async fn drdy_reaches_the_gpio_lines_and_reading_the_sample_clears_it() {
    let (path, config) = configured(
        "drdy",
        &format!(
            "  - {{ from: {SENSOR}.drdy, to: {BANK}.GPIO16 }}\n  - {{ from: {SENSOR}.drdy, to: {BANK}.GPIO17, delay_ns: 500000 }}\n"
        ),
    );
    let clock = Arc::new(ManualClock::default());
    let registry = Arc::new(load_registry_with_clock(&config, clock.clone()).unwrap());
    let events = Arc::new(EventBus::default());
    vds_server::publish_signal_events(&registry, Arc::clone(&events), None);
    let state = ApiState::new(
        config,
        Arc::clone(&registry),
        Arc::clone(&events),
        clock.clone(),
    )
    .unwrap();
    let spi = |tx: &[u8]| {
        let transfer = registry.transfer_spi(SENSOR, tx, 0, SpiWireConfig::default());
        transfer.unwrap().response
    };
    // The levels of GPIO16 and GPIO17 that the host sees.
    let lines = || {
        let levels = registry.exchange_gpio(BANK, &[false; 32]).unwrap();
        [levels[16], levels[17]]
    };
    let advance = |microseconds| {
        clock.advance(Duration::from_micros(microseconds)).unwrap();
        registry.run_due_events().unwrap();
    };

    spi(&[0x10]); // START_CONVERSION
    advance(999);
    assert_eq!(lines(), [false, false]);
    advance(1);
    assert_eq!(lines(), [true, false], "the second wire has a delay");
    let shown = connections(&state).await;
    assert_eq!(shown[0]["from"], format!("{SENSOR}.drdy"));
    assert_eq!(shown[0]["to"], format!("{BANK}.GPIO16"));
    assert_eq!(shown[0]["level"], true);
    assert_eq!(
        shown[1]["pending"],
        json!([{ "due_ns": 1_500_000, "value": true }])
    );
    advance(499);
    assert_eq!(lines(), [true, false]);
    advance(1);
    assert_eq!(lines(), [true, true]);

    assert_eq!(spi(&[0x20]), [0x80, 0x00, 0x12, 0x34]); // READ_SAMPLE
    assert_eq!(lines(), [false, true]);
    advance(500);
    assert_eq!(lines(), [false, false]);
    spi(&[0x10]);
    advance(1_000);
    assert_eq!(lines(), [true, false], "a new conversion raises DRDY again");

    let first_line = format!("{BANK}.GPIO16");
    let steps = events
        .events_after(0)
        .into_iter()
        .filter_map(|event| match &event.payload {
            EventPayload::SignalChanged {
                phase,
                target,
                value,
                ..
            } if *target == first_line => Some((phase.clone(), *value, event.timestamp_virtual_ns)),
            _ => None,
        })
        .take(4)
        .collect::<Vec<_>>();
    let step = |phase: &str, value, time| (phase.to_owned(), value, time);
    assert_eq!(
        steps,
        [
            step("emitted", true, 1_000_000),
            step("delivered", true, 1_000_000),
            step("emitted", false, 1_500_000),
            step("delivered", false, 1_500_000),
        ]
    );
    let _ = fs::remove_file(path);
}

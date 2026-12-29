//! The built-in catalog must stay consistent with the bundled packages.

use std::{path::PathBuf, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig, device_package::DevicePackage};
use vds_events::EventBus;
use vds_server::{
    http::{ApiState, router},
    load_registry_with_clock,
};

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[tokio::test]
async fn catalog_matches_the_bundled_packages() {
    // Reached through a link, so nothing is copied into the per-user store.
    let configured = std::env::temp_dir().join(format!("vds4e-catalog-{}", std::process::id()));
    let _ = std::fs::remove_file(&configured);
    std::os::unix::fs::symlink(
        repository().join("device-models/examples/generic-spidev"),
        &configured,
    )
    .unwrap();
    let config = ServerConfig::from_yaml(&format!(
        "schema_version: 1\nserver: {{ control_address: '127.0.0.1:0' }}\ndata_plane: {{ unix_socket: /tmp/vds4e-catalog.sock }}\nobservability: {{ log_level: info }}\ndevice_packages: ['{}']\n",
        configured.display()
    ))
    .unwrap();
    let clock = Arc::new(ManualClock::default());
    let registry = load_registry_with_clock(&config, clock.clone()).unwrap();
    let state = ApiState::new(
        config,
        Arc::new(registry),
        Arc::new(EventBus::new(8, 8)),
        clock,
    )
    .unwrap();
    let response = router(state)
        .oneshot(
            Request::get("/api/v1/registry/packages")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let catalog: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    std::fs::remove_file(configured).unwrap();

    let mut listed = catalog
        .iter()
        .map(|entry| {
            ["id", "name", "version", "bus"]
                .map(|key| entry[key].as_str().unwrap().to_owned())
                .to_vec()
        })
        .collect::<Vec<_>>();
    listed.sort();
    let mut bundled = std::fs::read_dir(repository().join("device-models/examples"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| {
            let package = DevicePackage::load(path).unwrap();
            let manifest = package.manifest();
            vec![
                manifest.metadata.id.clone(),
                manifest.metadata.display_name.clone(),
                manifest.metadata.version.clone(),
                manifest.spec.bus.kind.as_str().to_owned(),
            ]
        })
        .collect::<Vec<_>>();
    bundled.sort();
    assert_eq!(listed, bundled);
    for entry in &catalog {
        assert_eq!(
            entry["image"].as_str().unwrap(),
            format!(
                "ghcr.io/vds4e/vds4e-{}:{}",
                entry["id"].as_str().unwrap(),
                entry["version"].as_str().unwrap()
            )
        );
    }
}

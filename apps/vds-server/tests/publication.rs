//! Release automation and the built-in catalog must stay consistent with the
//! bundled packages.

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

fn workflow(name: &str) -> serde_yaml::Value {
    let path = repository().join(".github/workflows").join(name);
    serde_yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Package publication is experimental: it is started on its own, and its
/// failure must not fail a Debian release.
#[test]
fn device_packages_are_published_separately_from_the_release() {
    let publish = workflow("publish-device-packages.yml");
    assert!(publish["on"].get("workflow_dispatch").is_some());
    assert_eq!(
        publish["jobs"]["publish-packages"]["permissions"]["packages"],
        "write"
    );

    let release = workflow("release.yml");
    assert!(release["permissions"].get("packages").is_none());
    assert!(release["permissions"]["contents"] != "write");
    for job in release["jobs"].as_mapping().unwrap().values() {
        assert!(job["permissions"].get("packages").is_none());
        assert!(job.get("uses").is_none(), "a job calls another workflow");
    }

    let steps = publish["jobs"]["publish-packages"]["steps"]
        .as_sequence()
        .unwrap();
    assert!(
        steps.iter().any(|step| step["run"]
            .as_str()
            .is_some_and(|run| run.contains("scripts/publish-all-packages.sh"))),
        "the workflow and the script must share one publication path"
    );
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

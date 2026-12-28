//! Installed packages as device templates, and installation from the catalog.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::{Value, json};
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig};
use vds_events::EventBus;
use vds_server::{
    http::{ApiState, PackageEnvironment, router},
    load_registry_with_clock,
};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!("vds4e-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn environment(&self) -> PackageEnvironment {
        PackageEnvironment {
            store: Some(self.0.join("store")),
            cli: self.0.join("no-cli"),
            bundled_roots: Vec::new(),
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../device-models/examples")
}

/// A freshly started server with one configured package.
fn server(environment: PackageEnvironment) -> Router {
    // Reached through a link, so startup does not treat it as a repository
    // example and copy it into the per-user store.
    let configured = environment
        .store
        .as_ref()
        .unwrap()
        .with_file_name("configured");
    if configured.symlink_metadata().is_err() {
        std::os::unix::fs::symlink(examples().join("generic-spidev"), &configured).unwrap();
    }
    let config = ServerConfig::from_yaml(&format!(
        "schema_version: 1\nserver: {{ control_address: '127.0.0.1:0' }}\ndata_plane: {{ unix_socket: /tmp/vds4e-templates.sock }}\nobservability: {{ log_level: info }}\ndevice_packages: ['{}']\n",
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
    .unwrap()
    .with_package_environment(environment);
    router(state)
}

/// An import request for the I2C example, renamed to `id`.
fn import_request(id: &str) -> Value {
    let source = examples().join("generic-i2c-register");
    let renamed = |path: &str, from: &str, to: &str| {
        let text = fs::read_to_string(source.join(path)).unwrap();
        assert!(text.contains(from), "{path}");
        json!({ "path": path, "content_base64": BASE64.encode(text.replace(from, to)) })
    };
    let mut files = vec![
        renamed(
            "device-package.yaml",
            "id: generic-i2c-register",
            &format!("id: {id}"),
        ),
        renamed(
            "model/device.yaml",
            "id: generic-i2c-register",
            &format!("id: {id}"),
        ),
    ];
    // The example has no image; declare one.
    let manifest = BASE64
        .decode(files[0]["content_base64"].as_str().unwrap())
        .unwrap();
    let manifest = String::from_utf8(manifest).unwrap() + "  assets: assets\n";
    files[0]["content_base64"] = BASE64.encode(manifest).into();
    for directory in ["docs", "assets"] {
        files.push(json!({ "path": format!("{directory}/README.md"), "content_base64": "" }));
    }
    files.push(json!({ "path": "assets/board.svg", "content_base64": BASE64.encode("<svg/>") }));
    json!({ "files": files })
}

async fn templates(app: &Router) -> Vec<String> {
    let (status, body) = send(app, "GET", "/api/v1/device-models", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body.as_array()
        .unwrap()
        .iter()
        .map(|template| template["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn installed_packages_are_templates_until_uninstalled() {
    let sandbox = Sandbox::new("lifecycle");
    let app = server(sandbox.environment());
    assert_eq!(templates(&app).await, ["generic-spidev"]);

    let import = "/api/v1/device-packages/import";
    let (status, body) = send(&app, "POST", import, import_request("imported-i2c")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = send(&app, "POST", import, import_request("imported-i2c")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(templates(&app).await, ["generic-spidev", "imported-i2c"]);

    let create = json!({ "template_id": "imported-i2c", "device_id": "sensor-a" });
    let (status, body) = send(&app, "POST", "/api/v1/devices", create.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let image = body["image_url"].as_str().unwrap().to_owned();
    let (status, _) = send(&app, "GET", &image, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        &app,
        "GET",
        "/api/v1/devices/sensor-a/commands",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The device has another ID than its package; it still blocks removal.
    let uninstall = "/api/v1/device-packages/imported-i2c";
    let (status, body) = send(&app, "DELETE", uninstall, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["message"].as_str().unwrap().contains("sensor-a"));

    // After a restart the package is still installed and has no instance.
    let app = server(sandbox.environment());
    assert_eq!(templates(&app).await, ["generic-spidev", "imported-i2c"]);
    let (status, body) = send(&app, "DELETE", uninstall, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(templates(&app).await, ["generic-spidev"]);
    let (status, _) = send(&app, "POST", "/api/v1/devices", create).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, "DELETE", uninstall, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = send(
        &app,
        "DELETE",
        "/api/v1/device-packages/generic-spidev",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[tokio::test]
async fn a_broken_store_entry_is_reported_and_removable() {
    let sandbox = Sandbox::new("broken-entry");
    let app = server(sandbox.environment());
    let (status, _) = send(
        &app,
        "POST",
        "/api/v1/device-packages/import",
        import_request("usable"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let broken = sandbox.0.join("store/broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("device-package.yaml"), "nonsense").unwrap();

    let app = server(sandbox.environment());
    assert_eq!(templates(&app).await, ["generic-spidev", "usable"]);
    let (status, listed) = send(&app, "GET", "/api/v1/device-packages", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], "usable");
    assert!(listed[0].get("error").is_none());
    assert_eq!(listed[1]["id"], "broken");
    assert!(listed[1]["error"].as_str().is_some());

    let (status, _) = send(
        &app,
        "DELETE",
        "/api/v1/device-packages/broken",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

async fn install(app: &Router, id: &str, version: &str) -> (StatusCode, Value) {
    let image = format!("ghcr.io/vds4e/vds4e-{id}:{version}");
    send(
        app,
        "POST",
        "/api/v1/registry/install",
        json!({ "image": image }),
    )
    .await
}

#[tokio::test]
async fn bundled_install_finds_the_package_by_id_and_needs_no_download() {
    let sandbox = Sandbox::new("bundled");
    let mut environment = sandbox.environment();
    environment.bundled_roots = vec![examples()];
    let app = server(environment);
    // Its directory is `generic-gpio-bank`, not the package ID.
    let (status, body) = install(&app, "generic-gpio-bank-32", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(
        templates(&app)
            .await
            .contains(&"generic-gpio-bank-32".to_owned())
    );
    let (status, body) = install(&app, "generic-gpio-bank-32", "1.0.0").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

/// Stands in for `vds-cli package pull IMAGE --output DIR`.
fn stub_cli(sandbox: &Sandbox, name: &str, body: &str) -> PathBuf {
    let path = sandbox.0.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn pulled_install_is_checked_and_failures_carry_a_safe_reason() {
    let sandbox = Sandbox::new("pulled");
    let copy = format!(
        "cp -r '{}/.' \"$5\"",
        examples().join("generic-i2c-register").display()
    );
    let with_cli = |name: &str, body: &str| {
        let mut environment = sandbox.environment();
        environment.cli = stub_cli(&sandbox, name, body);
        server(environment)
    };

    let failing = with_cli(
        "failing",
        "echo 'error: manifest unknown; Authorization: Bearer s3cr3t-value' >&2; exit 1",
    );
    let (status, body) = install(&failing, "generic-i2c-register", "1.0.0").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("manifest unknown"), "{message}");
    assert!(!message.contains("s3cr3t"), "{message}");

    let pulling = with_cli("pulling", &copy);
    let (status, body) = install(&pulling, "atmel-at24c128", "1.0.0").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "device_package_mismatch", "{body}");
    let (status, body) = install(&pulling, "generic-i2c-register", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(
        templates(&pulling)
            .await
            .contains(&"generic-i2c-register".to_owned())
    );
}

async fn send(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(body)
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

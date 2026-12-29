//! Host and Origin checks in front of the control API.

use std::{path::Path, sync::Arc};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, HeaderValue, Request, StatusCode, header},
};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{Error, Message, client::IntoClientRequest};
use tower::ServiceExt;
use vds_core::{clock::ManualClock, config::ServerConfig};
use vds_events::{EventBus, EventDraft, EventPayload};
use vds_server::{
    http::{AllowedOrigins, ApiState, router},
    load_registry_with_clock,
};

const DEVICE: &str = "atmel-at24c128";
const RESET_URI: &str = "/api/v1/devices/atmel-at24c128/reset";
const FLOW_URI: &str = "/api/v1/devices/atmel-at24c128/flow";
const FOREIGN: &str = "http://evil.example";

fn state(allowed: &str) -> ApiState {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples")
        .join(DEVICE)
        .canonicalize()
        .unwrap();
    let config = ServerConfig::from_yaml(&format!(
        r"
schema_version: 1
server: {{ control_address: '127.0.0.1:0' }}
data_plane: {{ unix_socket: /tmp/vds4e-origin-guard-test.sock }}
observability: {{ log_level: info }}
device_packages: ['{}']
",
        package.display()
    ))
    .unwrap();
    let clock = Arc::new(ManualClock::default());
    let registry = Arc::new(load_registry_with_clock(&config, clock.clone()).unwrap());
    ApiState::new(config, registry, Arc::new(EventBus::default()), clock)
        .unwrap()
        .with_allowed_origins(AllowedOrigins::parse(allowed).unwrap())
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, usize::MAX).await.unwrap();
    (parts.status, parts.headers, bytes.to_vec())
}

#[tokio::test]
async fn foreign_pages_and_rebinding_hosts_are_refused_on_every_route() {
    let app = router(state(""));
    for (method, uri) in [
        ("POST", RESET_URI),
        ("PUT", FLOW_URI),
        ("DELETE", FLOW_URI),
        ("POST", "/api/v1/adapters/spi/load"),
        ("DELETE", "/api/v1/device-packages/any"),
        ("GET", "/api/v1/devices"),
        ("POST", "/api/v1/no-such-route"),
    ] {
        for origin in [FOREIGN, "null", "http://localhost:3000"] {
            let (status, _, body) = send(
                &app,
                method,
                uri,
                &[("host", "localhost:8080"), ("origin", origin)],
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} {origin}");
            let error: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(error["code"], "origin_not_allowed");
        }
    }
    for uri in ["/api/v1/devices", "/api/v1/events", "/", "/assets/app.js"] {
        let (status, _, _) = send(&app, "GET", uri, &[("host", "evil.example:8080")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }

    let app = router(state("box.lan"));
    for (host, origin, allowed) in [
        ("localhost:8080", "http://localhost:8080", true),
        ("box.lan:8080", "http://box.lan:8080", true),
        ("box.lan:8080", FOREIGN, false),
    ] {
        let headers = [("host", host), ("origin", origin)];
        let (status, _, _) = send(&app, "POST", RESET_URI, &headers).await;
        assert_eq!(status.is_success(), allowed, "{host} {origin}");
    }
}

#[tokio::test]
async fn event_websocket_is_refused_for_foreign_pages() {
    let state = state("");
    let events = Arc::clone(&state.events);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    let connect = |host: String, origin: Option<String>| async move {
        let mut request = format!("ws://{address}/api/v1/events")
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert(header::HOST, HeaderValue::try_from(host).unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, HeaderValue::try_from(origin).unwrap());
        }
        tokio_tungstenite::connect_async(request).await
    };

    for (host, origin) in [
        (address.to_string(), Some(FOREIGN.to_owned())),
        (address.to_string(), Some("null".to_owned())),
        ("evil.example".to_owned(), Some(FOREIGN.to_owned())),
        ("evil.example".to_owned(), None),
    ] {
        match connect(host.clone(), origin.clone()).await {
            Err(Error::Http(response)) => {
                assert_eq!(response.status().as_u16(), 403, "{host} {origin:?}");
            }
            other => panic!("{host} {origin:?}: {other:?}"),
        }
    }

    let _ = events.publish(EventDraft {
        virtual_time_ns: 1,
        device_id: None,
        scenario_run_id: None,
        payload: EventPayload::DeviceReset {
            result: "ok".into(),
        },
    });
    for origin in [None, Some(format!("http://{address}"))] {
        let (mut socket, _) = connect(address.to_string(), origin).await.unwrap();
        let message = socket.next().await.unwrap().unwrap();
        assert!(matches!(message, Message::Text(_)), "{message:?}");
    }
    server.abort();
}

#[tokio::test]
async fn package_images_cannot_run_as_documents() {
    let app = router(state(""));
    let uri = format!("/api/v1/device-packages/{DEVICE}/image");
    let (status, headers, _) = send(&app, "GET", &uri, &[("host", "localhost")]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.contains("default-src 'none'"), "{policy}");
    assert!(policy.contains("sandbox"), "{policy}");
    assert!(!policy.contains("script-src"), "{policy}");
}

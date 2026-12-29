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

async fn reset(app: &Router, host: &str, origin: Option<&str>) -> StatusCode {
    let mut headers = vec![("host", host)];
    headers.extend(origin.map(|origin| ("origin", origin)));
    send(app, "POST", RESET_URI, &headers).await.0
}

#[tokio::test]
async fn foreign_origin_is_refused_on_every_state_changing_method() {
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
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("VDS4E_ALLOWED_ORIGINS"), "{message}");
        }
    }
}

#[tokio::test]
async fn flow_endpoints_reach_their_handlers_from_the_same_origin() {
    let app = router(state(""));
    for method in ["PUT", "DELETE"] {
        for headers in [
            &[
                ("host", "localhost:8080"),
                ("origin", "http://localhost:8080"),
            ][..],
            &[("host", "localhost:8080")][..],
        ] {
            let (status, _, _) = send(&app, method, FLOW_URI, headers).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{method} {headers:?}");
        }
    }
}

#[tokio::test]
async fn rebinding_host_is_refused_for_the_api_and_static_files() {
    let app = router(state(""));
    for uri in ["/api/v1/devices", "/api/v1/events", "/", "/assets/app.js"] {
        let (status, _, body) = send(&app, "GET", uri, &[("host", "evil.example:8080")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        let error: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(error["code"], "host_not_allowed");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("VDS4E_ALLOWED_ORIGINS=evil.example"),
            "{message}"
        );
    }
    assert_eq!(
        reset(&app, "evil.example:8080", Some("http://evil.example:8080")).await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn same_origin_and_programs_without_origin_are_accepted() {
    let app = router(state(""));
    for host in [
        "localhost:8080",
        "ui.localhost:8080",
        "127.0.0.1:8080",
        "[::1]:8080",
    ] {
        let origin = format!("http://{host}");
        for origin in [None, Some(origin.as_str())] {
            assert!(
                reset(&app, host, origin).await.is_success(),
                "{host} {origin:?}"
            );
        }
    }
    let (status, _, _) = send(&app, "POST", RESET_URI, &[]).await;
    assert!(status.is_success());
}

/// The development UI proxies `/api` and keeps the browser's Host, so the port in
/// Host and Origin is the UI port, whatever port the control API listens on.
#[tokio::test]
async fn development_proxy_requests_are_accepted_only_with_the_browser_host() {
    let app = router(state(""));
    for ui in ["127.0.0.1:4174", "192.168.1.5:4174", "[fd00::5]:4200"] {
        let origin = format!("http://{ui}");
        assert!(reset(&app, ui, Some(&origin)).await.is_success(), "{ui}");
        assert_eq!(reset(&app, ui, Some(FOREIGN)).await, StatusCode::FORBIDDEN);
        for control in ["127.0.0.1:8080", "127.0.0.1:18080"] {
            assert_eq!(
                reset(&app, control, Some(&origin)).await,
                StatusCode::FORBIDDEN
            );
        }
    }
}

#[tokio::test]
async fn cross_site_request_without_origin_is_refused() {
    let app = router(state(""));
    let (status, _, body) = send(
        &app,
        "GET",
        "/api/v1/registry/packages",
        &[("host", "localhost"), ("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let error: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(error["code"], "cross_site_request");
}

#[tokio::test]
async fn allow_list_opens_only_the_listed_names_and_origins() {
    let app = router(state("box.lan,https://vds.example.com"));
    for (host, origin) in [
        ("box.lan:8080", "http://box.lan:8080"),
        ("vds.example.com", "https://vds.example.com"),
        ("127.0.0.1:8080", "https://vds.example.com"),
    ] {
        assert!(
            reset(&app, host, Some(origin)).await.is_success(),
            "{host} {origin}"
        );
    }
    for (host, origin) in [
        ("box.lan:8080", FOREIGN),
        ("evil.example", FOREIGN),
        ("127.0.0.1:8080", "http://vds.example.com"),
    ] {
        assert_eq!(
            reset(&app, host, Some(origin)).await,
            StatusCode::FORBIDDEN,
            "{host} {origin}"
        );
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

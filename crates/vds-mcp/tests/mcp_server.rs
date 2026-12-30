use std::{fs, path::PathBuf, sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::watch};
use vds_core::{clock::ManualClock, config::ServerConfig};
use vds_events::EventBus;
use vds_mcp::{McpConfig, McpServer, events::spawn_subscriber, protocol::JsonRpcRequest};
use vds_server::{
    http::{ApiState, router},
    load_registry_with_clock,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn req(id: u64, method: &str, params: Value) -> JsonRpcRequest {
    JsonRpcRequest {
        jsonrpc: "2.0".to_owned(),
        id: Some(json!(id)),
        method: method.to_owned(),
        params: Some(params),
    }
}

async fn call_tool(server: &McpServer, id: u64, name: &str, arguments: Value) -> Value {
    let response = server
        .handle_request(req(
            id,
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
        ))
        .await
        .expect("response expected");
    assert!(
        response.error.is_none(),
        "unexpected JSON-RPC error: {response:?}"
    );
    response.result.expect("result present")
}

async fn start_test_server() -> (String, tokio::task::JoinHandle<()>) {
    let root = workspace_root();
    let flash = root
        .join("device-models/examples/micron-mt25ql256aba8esf-0sit")
        .canonicalize()
        .expect("flash package");
    let bme280 = root
        .join("device-models/examples/bosch-bme280")
        .canonicalize()
        .expect("bme280 package");

    let config = ServerConfig::from_yaml(&format!(
        r"
schema_version: 1
server: {{ control_address: '127.0.0.1:0' }}
data_plane: {{ unix_socket: /tmp/vds4e-mcp-test.sock }}
observability: {{ log_level: info }}
device_packages: ['{}', '{}']
",
        flash.display(),
        bme280.display(),
    ))
    .expect("server config");

    let clock = Arc::new(ManualClock::default());
    let registry = Arc::new(load_registry_with_clock(&config, clock.clone()).expect("registry"));
    let events = Arc::new(EventBus::new(256, 64));
    let state = ApiState::new(config, registry, events, clock).expect("api state");
    let app = router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn handshake_readonly_schemas_prompts_and_offline_tools() {
    let server = McpServer::new(McpConfig {
        server_url: "http://127.0.0.1:1".to_owned(),
        read_only: true,
        allow_privileged_adapters: false,
        event_buffer_capacity: 128,
    })
    .expect("mcp server");

    // Initialize negotiation
    let init = server
        .handle_request(req(
            1,
            "initialize",
            json!({ "protocolVersion": "2024-11-05" }),
        ))
        .await
        .expect("init response")
        .result
        .expect("init result");
    assert_eq!(init["protocolVersion"], "2024-11-05");
    assert_eq!(init["serverInfo"]["name"], "vds4e-mcp");

    // Notifications produce no response
    let notif = server
        .handle_request(JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: None,
            method: "notifications/initialized".to_owned(),
            params: None,
        })
        .await;
    assert!(notif.is_none());

    // Read-only omits mutating tools
    let listed = server
        .handle_request(req(2, "tools/list", json!({})))
        .await
        .expect("tools/list")
        .result
        .expect("result");
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"vds_health"));
    assert!(names.contains(&"vds_validate_package"));
    assert!(!names.contains(&"vds_write_register"));
    assert!(!names.contains(&"vds_adapter_load"));

    // Direct call to mutating tool is rejected in read-only mode
    let blocked = call_tool(
        &server,
        3,
        "vds_write_register",
        json!({ "device_id": "bosch-bme280", "address": 0, "value": 1 }),
    )
    .await;
    assert_eq!(blocked["isError"], true);
    assert_eq!(
        blocked["structuredContent"]["error"]["code"],
        "read_only_mode"
    );

    // Embedded schema resource
    let schema = server
        .handle_request(req(
            4,
            "resources/read",
            json!({ "uri": "vds://schemas/device-model" }),
        ))
        .await
        .expect("schema response")
        .result
        .expect("schema result");
    assert!(
        schema["contents"][0]["text"]
            .as_str()
            .expect("schema text")
            .contains("schema_version")
    );

    // Prompt rendering
    let prompt = server
        .handle_request(req(
            5,
            "prompts/get",
            json!({
                "name": "debug-bus-issue",
                "arguments": { "device_id": "bosch-bme280" }
            }),
        ))
        .await
        .expect("prompt response")
        .result
        .expect("prompt result");
    assert!(
        prompt["messages"][0]["content"]["text"]
            .as_str()
            .expect("prompt text")
            .contains("bosch-bme280")
    );

    // Offline package validation
    let bme280_dir = workspace_root().join("device-models/examples/bosch-bme280");
    let validated = call_tool(
        &server,
        6,
        "vds_validate_package",
        json!({ "path": bme280_dir.display().to_string() }),
    )
    .await;
    assert_eq!(validated["isError"], false, "{validated}");
    assert_eq!(validated["structuredContent"]["valid"], true);
    assert_eq!(validated["structuredContent"]["runtime_validated"], true);

    // Offline headless scenario
    let temp_dir = std::env::temp_dir().join(format!("vds4e-mcp-headless-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).expect("temp dir");
    let flash_dir = workspace_root().join("device-models/examples/micron-mt25ql256aba8esf-0sit");
    let cfg_path = temp_dir.join("vds-server.yaml");
    fs::write(
        &cfg_path,
        format!(
            "schema_version: 1\nserver: {{ control_address: '127.0.0.1:0' }}\ndata_plane: {{ unix_socket: /tmp/vds4e-mcp-headless.sock }}\nobservability: {{ log_level: info }}\ndevice_packages: ['{}']\n",
            flash_dir.display()
        ),
    )
    .expect("write config");
    let scenario_result = call_tool(
        &server,
        7,
        "vds_run_headless_scenario",
        json!({
            "scenario_path": flash_dir.join("scenarios/01-read-jedec-id.yaml").display().to_string(),
            "config_path": cfg_path.display().to_string(),
        }),
    )
    .await;
    let _ = fs::remove_dir_all(&temp_dir);
    assert_eq!(scenario_result["isError"], false, "{scenario_result}");
    assert_eq!(scenario_result["structuredContent"]["status"], "passed");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn live_server_tools_events_and_privilege_guard() {
    let (base_url, server_handle) = start_test_server().await;
    let mcp = McpServer::new(McpConfig {
        server_url: base_url,
        read_only: false,
        allow_privileged_adapters: false,
        event_buffer_capacity: 256,
    })
    .expect("mcp");

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let sub_handle = spawn_subscriber(mcp.client().endpoint().clone(), mcp.events(), shutdown_rx);

    // Wait briefly for WebSocket subscriber to attach.
    for _ in 0..20 {
        let state = mcp.events().query(None, None, None, Some(1));
        if state["connected"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let health = call_tool(&mcp, 1, "vds_health", json!({})).await;
    assert_eq!(health["isError"], false, "{health}");
    assert_eq!(health["structuredContent"]["health"]["status"], "ok");

    let devices = call_tool(&mcp, 2, "vds_list_devices", json!({})).await;
    assert_eq!(devices["isError"], false, "{devices}");
    let device_ids: Vec<&str> = devices["structuredContent"]["devices"]
        .as_array()
        .expect("devices array")
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    assert!(device_ids.contains(&"bosch-bme280"));

    let regs = call_tool(
        &mcp,
        3,
        "vds_get_registers",
        json!({ "device_id": "bosch-bme280" }),
    )
    .await;
    assert_eq!(regs["isError"], false, "{regs}");

    // Write a register (ctrl_meas 0xF4 = 244) and confirm WS ring buffer records it.
    let write = call_tool(
        &mcp,
        4,
        "vds_write_register",
        json!({ "device_id": "bosch-bme280", "address": 244, "value": 0x27 }),
    )
    .await;
    assert_eq!(write["isError"], false, "{write}");

    let mut saw_write = false;
    for _ in 0..30 {
        let events = call_tool(
            &mcp,
            5,
            "vds_query_events",
            json!({ "device_id": "bosch-bme280", "event_type": "register_write", "limit": 10 }),
        )
        .await;
        if events["structuredContent"]["returned_count"]
            .as_u64()
            .unwrap_or(0)
            >= 1
        {
            saw_write = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        saw_write,
        "expected WebSocket ring buffer to capture register_write"
    );

    let faults = call_tool(&mcp, 6, "vds_list_faults", json!({})).await;
    assert_eq!(faults["isError"], false, "{faults}");

    // Privileged adapter guard: create an I2C adapter and ensure load is blocked.
    let create = call_tool(
        &mcp,
        7,
        "vds_adapter_manage",
        json!({
            "action": "create",
            "adapter_id": "i2c99",
            "bus_type": "i2c",
            "bus_number": 99
        }),
    )
    .await;
    assert_eq!(create["isError"], false, "{create}");

    let load_blocked = call_tool(
        &mcp,
        8,
        "vds_adapter_load",
        json!({ "adapter_id": "i2c99" }),
    )
    .await;
    assert_eq!(load_blocked["isError"], true);
    assert_eq!(
        load_blocked["structuredContent"]["error"]["code"],
        "privileged_adapter_blocked"
    );

    // Run live scenario with wait=true.
    let run = call_tool(
        &mcp,
        9,
        "vds_run_scenario",
        json!({ "scenario_id": "mt25ql256-read-jedec-id", "wait": true }),
    )
    .await;
    assert_eq!(run["isError"], false, "{run}");
    assert_eq!(run["structuredContent"]["run"]["status"], "passed");

    let _ = shutdown_tx.send(true);
    let _ = sub_handle.await;
    server_handle.abort();
}

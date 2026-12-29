//! SPI transfers over the Unix socket of the real server binary.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use tokio::net::UnixStream;
use vds_protocol::{
    framing::{read_message, write_message},
    v1::{
        ClientRequest, ErrorCode, SpiLaneWidth, SpiTransferRate, SpiTransferRequest, SpiWireConfig,
        client_request, server_response,
    },
};

struct TestServer {
    child: Child,
    root: PathBuf,
}

impl TestServer {
    async fn start(edit_model: impl FnOnce(String) -> String) -> Self {
        let root = std::env::temp_dir().join(format!("vds4e-slice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["package/model", "package/docs"] {
            fs::create_dir_all(root.join(directory)).unwrap();
        }
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spi-flash");
        let manifest = "device-package.yaml";
        fs::copy(fixture.join(manifest), root.join("package").join(manifest)).unwrap();
        let model = fs::read_to_string(fixture.join("model/device.yaml")).unwrap();
        fs::write(root.join("package/model/device.yaml"), edit_model(model)).unwrap();
        let config = root.join("server.yaml");
        fs::write(
            &config,
            format!(
                "schema_version: 1\nserver: {{ control_address: '127.0.0.1:0' }}\ndata_plane: {{ unix_socket: '{0}/data.sock' }}\nobservability: {{ log_level: info }}\ndevice_packages: ['{0}/package']\n",
                root.display()
            ),
        )
        .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_vds-server"))
            .arg("--config")
            .arg(config)
            .env("HOME", &root)
            .env("VDS4E_DEVICE_STORE", root.join("devices"))
            .env("VDS4E_ADAPTER_STATE", root.join("adapters.json"))
            .env("VDS4E_FLOW_STATE", root.join("flows"))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let server = Self { child, root };
        for _ in 0..500 {
            if server.root.join("data.sock").exists() {
                return server;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("server socket was not created");
    }

    async fn transfer(&self, tx: &[u8]) -> Result<Vec<u8>, ErrorCode> {
        let mut stream = UnixStream::connect(self.root.join("data.sock"))
            .await
            .unwrap();
        let request = ClientRequest {
            request_id: 41,
            payload: Some(client_request::Payload::SpiTransfer(SpiTransferRequest {
                device_id: "spi-flash-0".to_owned(),
                tx: tx.to_vec(),
                wire: Some(SpiWireConfig {
                    mode: 0,
                    bits_per_word: 8,
                    max_speed_hz: 0,
                    command_width: SpiLaneWidth::Single as i32,
                    address_width: SpiLaneWidth::Single as i32,
                    data_width: SpiLaneWidth::Single as i32,
                    rate: SpiTransferRate::Str as i32,
                    dummy_cycles: 0,
                    lsb_first: false,
                }),
                rx_length: 0,
            })),
        };
        write_message(&mut stream, &request).await.unwrap();
        let response: vds_protocol::v1::ServerResponse = read_message(&mut stream).await.unwrap();
        assert_eq!(response.request_id, 41);
        match response.result {
            Some(server_response::Result::SpiTransfer(spi)) => Ok(spi.rx),
            Some(server_response::Result::Error(error)) => Err(error.code()),
            other => panic!("unexpected response {other:?}"),
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn commands_registers_errors_and_faults_reach_the_client() {
    let server = TestServer::start(|model| {
        model
            .replace("delay_us: 5000", "delay_us: 0")
            .replace("latency_us: 10000", "latency_us: 0")
            .replace("enabled: false", "enabled: true")
            .replace("trigger: always", "trigger: { operation_count: 1 }")
    })
    .await;

    assert_eq!(server.transfer(&[0x9F]).await, Err(ErrorCode::FaultTimeout));
    assert_eq!(server.transfer(&[0x9F]).await, Ok(vec![0xEF, 0x40, 0x18]));

    assert_eq!(server.transfer(&[0x03, 0x01]).await, Ok(vec![0x12]));
    assert_eq!(server.transfer(&[0x02, 0x01, 0x5A]).await, Ok(Vec::new()));
    assert_eq!(server.transfer(&[0x03, 0x01]).await, Ok(vec![0x5A]));

    for (tx, code) in [
        (&[0x00][..], ErrorCode::UnknownOpcode),
        (&[0x02, 0x00, 0x55], ErrorCode::RegisterWriteNotAllowed),
        (&[0x03, 0x03], ErrorCode::RegisterReadNotAllowed),
        (&[0x03, 0x7F], ErrorCode::RegisterUnknownAddress),
        (&[0x03], ErrorCode::InvalidRequest),
    ] {
        assert_eq!(server.transfer(tx).await, Err(code), "{tx:02X?}");
    }
}

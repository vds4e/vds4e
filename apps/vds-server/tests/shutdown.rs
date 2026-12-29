//! Starts the real server binary and checks how it stops, and what it reports
//! about adapter helpers that end by themselves.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

static NEXT_DIRECTORY: AtomicU32 = AtomicU32::new(0);

/// Reports a path that exists on every Linux host and stops on SIGTERM. Like the
/// real helpers, the fake ones also end when the server is gone.
const RUNNING_HELPER: &str =
    "trap 'exit 0' TERM\necho /dev/pts/ptmx\nwhile kill -0 $PPID; do sleep 0.05; done\n";
/// Never finishes its startup, like a helper behind an authorization prompt.
const HANGING_HELPER: &str = "while kill -0 $PPID; do sleep 0.05; done\n";

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "vds4e-shutdown-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("home")).unwrap();
        let package = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../device-models/examples/generic-uart-responder")
            .canonicalize()
            .unwrap();
        fs::write(
            root.join("server.yaml"),
            format!(
                "schema_version: 1\nserver:\n  control_address: 127.0.0.1:0\ndata_plane:\n  unix_socket: {}\nobservability:\n  log_level: info\ndevice_packages:\n  - {}\n",
                root.join("data.sock").display(),
                package.display()
            ),
        )
        .unwrap();
        fs::write(
            root.join("adapters.json"),
            r#"{"version":1,"adapters":[{"id":"uart0","name":"UART 0","bus_type":"uart","bus_number":0,"line_count":null,"load_on_startup":true,"bindings":[{"device_id":"generic-uart-responder","endpoint":0,"line_names":[]}]}]}"#,
        )
        .unwrap();
        Self(root)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Written by a child process: a descriptor of this process could leak into
    /// a concurrently started program and make the script busy.
    fn fake_helper(&self, script: &str) -> PathBuf {
        let path = self.path("helper.sh");
        let status = Command::new("/bin/sh")
            .args([
                "-c",
                "printf '#!/bin/sh\\n%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                "sh",
            ])
            .arg(script)
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        path
    }

    fn server_command(&self, helper: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vds-server"));
        command
            .arg("--config")
            .arg(self.path("server.yaml"))
            .env("HOME", self.path("home"))
            .env("VDS4E_DEVICE_STORE", self.path("devices"))
            .env("VDS4E_ADAPTER_STATE", self.path("adapters.json"))
            .env("VDS4E_FLOW_STATE", self.path("flows"))
            .env("VDS4E_UART_PTY_EXECUTABLE", helper)
            .env_remove("VDS4E_ALLOWED_ORIGINS")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn loads_uart_on_startup(&self) -> bool {
        let state: Value =
            serde_json::from_slice(&fs::read(self.path("adapters.json")).unwrap()).unwrap();
        state["adapters"][0]["load_on_startup"] == true
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn start(workspace: &Workspace, helper: &Path) -> Self {
        let mut child = workspace
            .server_command(helper)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let log = BufReader::new(child.stdout.take().unwrap());
        let (sender, address) = mpsc::channel();
        // Keeps reading, so the server never blocks on its log.
        thread::spawn(move || {
            for line in log.lines().map_while(Result::ok) {
                let Ok(entry) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let fields = &entry["fields"];
                if fields["component"] == "control_plane"
                    && let Some(address) = fields["control_address"].as_str()
                {
                    let _ = sender.send(address.to_owned());
                }
            }
        });
        let address = address.recv_timeout(Duration::from_secs(30));
        let mut server = Self {
            child,
            address: String::new(),
        };
        server.address = address.expect("server should listen");
        server
    }

    fn request(&self, method: &str, path: &str) -> (u16, Value) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            self.address
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).unwrap())
    }

    fn uart_in_state(&self, state: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, adapters) = self.request("GET", "/api/v1/adapters");
            if adapters[0]["state"] == state {
                return adapters[0].clone();
            }
            assert!(Instant::now() < deadline, "no state '{state}': {adapters}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn signal(&self, name: &str) {
        signal(name, u64::from(self.child.id()));
    }

    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "server should stop");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn signal(name: &str, pid: u64) {
    let status = Command::new("/bin/kill")
        .args([format!("-{name}"), pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

fn helper_pid(adapter: &Value) -> u64 {
    adapter["daemon_pids"][0].as_u64().expect("helper PID")
}

fn is_running(pid: u64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// The real UART helper when it is built, otherwise the fake one.
fn uart_helper(workspace: &Workspace) -> PathBuf {
    let built =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/adapters/uart-pty/vds4e-uart-pty");
    built.canonicalize().unwrap_or_else(|_| {
        // Written directly, because the test harness hides eprintln! output.
        let _ = writeln!(
            std::io::stderr(),
            "NOTE: {} is not built; this test uses a fake UART helper",
            built.display()
        );
        workspace.fake_helper(RUNNING_HELPER)
    })
}

fn check_stop_and_restore(workspace: &Workspace, helper: &Path, signal_name: &str) {
    let mut server = Server::start(workspace, helper);
    let pid = helper_pid(&server.uart_in_state("loaded"));
    assert!(is_running(pid));
    assert!(workspace.path("data.sock").exists());

    server.signal(signal_name);
    assert_eq!(server.wait().code(), Some(0), "{signal_name}");
    assert!(!workspace.path("data.sock").exists());
    assert!(!is_running(pid));
    assert!(workspace.loads_uart_on_startup());

    let restarted = Server::start(workspace, helper);
    assert_ne!(helper_pid(&restarted.uart_in_state("loaded")), pid);
}

#[test]
fn sigterm_stops_the_helper_and_the_next_start_loads_it_again() {
    let workspace = Workspace::new();
    let helper = uart_helper(&workspace);
    check_stop_and_restore(&workspace, &helper, "TERM");
}

#[test]
fn sigint_stops_like_sigterm() {
    let workspace = Workspace::new();
    let helper = workspace.fake_helper(RUNNING_HELPER);
    check_stop_and_restore(&workspace, &helper, "INT");
}

#[test]
fn a_second_signal_does_not_cut_the_helper_cleanup_short() {
    let workspace = Workspace::new();
    let marker = workspace.path("cleaned-up");
    let helper = workspace.fake_helper(&format!(
        "trap 'sleep 1; touch {}; exit 0' TERM\necho /dev/pts/ptmx\nwhile kill -0 $PPID; do sleep 0.05; done\n",
        marker.display()
    ));
    let mut server = Server::start(&workspace, &helper);
    server.uart_in_state("loaded");
    server.signal("TERM");
    thread::sleep(Duration::from_millis(300));
    server.signal("TERM");
    server.signal("INT");
    assert_eq!(server.wait().code(), Some(0));
    assert!(marker.exists());
}

#[test]
fn the_control_port_stays_taken_until_the_helpers_have_stopped() {
    let workspace = Workspace::new();
    let helper = workspace.fake_helper(
        "trap 'sleep 2; exit 0' TERM\necho /dev/pts/ptmx\nwhile kill -0 $PPID; do sleep 0.05; done\n",
    );
    let mut server = Server::start(&workspace, &helper);
    server.uart_in_state("loaded");
    server.signal("TERM");
    thread::sleep(Duration::from_millis(300));

    let second = workspace
        .server_command(&helper)
        .args(["--control-address", &server.address])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut second = Server {
        child: second,
        address: String::new(),
    };
    // 75: the control address is used by another program.
    assert_eq!(second.wait().code(), Some(75));
    let (status, _) = server.request("GET", "/api/v1/health");
    assert_eq!(status, 200);
    assert_eq!(server.wait().code(), Some(0));
    assert!(!workspace.path("data.sock").exists());
}

#[test]
fn the_api_answers_and_sigterm_works_while_an_adapter_is_still_starting() {
    let workspace = Workspace::new();
    let helper = workspace.fake_helper(HANGING_HELPER);
    let mut server = Server::start(&workspace, &helper);
    server.uart_in_state("loading");
    let (status, _) = server.request("GET", "/api/v1/health");
    assert_eq!(status, 200);

    server.signal("TERM");
    assert_eq!(server.wait().code(), Some(0));
    assert!(!workspace.path("data.sock").exists());
    assert!(workspace.loads_uart_on_startup());
}

#[test]
fn a_killed_helper_is_reported_and_the_adapter_loads_again() {
    let workspace = Workspace::new();
    let helper = uart_helper(&workspace);
    let server = Server::start(&workspace, &helper);
    let pid = helper_pid(&server.uart_in_state("loaded"));

    signal("KILL", pid);
    let failed = server.uart_in_state("error");
    assert_eq!(failed["daemon_pids"], serde_json::json!([]));
    assert_eq!(failed["device_path"], Value::Null);
    assert_eq!(failed["bindings"][0]["device_path"], "/dev/pts/X");
    assert!(failed["error"].as_str().unwrap().contains("signal: 9"));
    assert!(workspace.loads_uart_on_startup());

    let (status, loaded) = server.request("POST", "/api/v1/adapters/uart0/load");
    assert_eq!(status, 200, "{loaded}");
    assert_eq!(loaded["state"], "loaded");

    signal("KILL", helper_pid(&loaded));
    server.uart_in_state("error");
    let (status, unloaded) = server.request("POST", "/api/v1/adapters/uart0/unload");
    assert_eq!(status, 200, "{unloaded}");
    assert_eq!(unloaded["state"], "unloaded");
    assert!(!workspace.loads_uart_on_startup());
}

#[test]
fn check_config_rejects_an_invalid_origin_list() {
    let workspace = Workspace::new();
    let check = |origins: &str| {
        workspace
            .server_command(Path::new("/nonexistent"))
            .arg("--check-config")
            .env("VDS4E_ALLOWED_ORIGINS", origins)
            .output()
            .unwrap()
    };
    assert!(check("vds.example.com").status.success());
    let rejected = check("https://");
    assert!(!rejected.status.success());
    let log = String::from_utf8_lossy(&rejected.stdout).into_owned();
    assert!(log.contains("VDS4E_ALLOWED_ORIGINS"), "{log}");
}

//! Host-adapter lifecycle, persistence, and native driver management.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use vds_core::config::ServerConfig;

static STATE_WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterState {
    Unloaded,
    Loading,
    Loaded,
    Unloading,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverReadiness {
    Ready,
    AuthorizationRequired,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AdapterBinding {
    pub device_id: String,
    pub endpoint: u16,
    pub device_path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub line_names: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AdapterSnapshot {
    pub id: String,
    pub name: String,
    pub bus_type: String,
    pub driver: String,
    pub state: AdapterState,
    /// Unloaded for now; the server still loads it as part of its startup.
    pub restore_pending: bool,
    pub readiness: DriverReadiness,
    pub bus_number: u16,
    pub line_count: Option<u16>,
    pub max_frequency_hz: Option<u32>,
    pub device_path: Option<String>,
    pub bindings: Vec<AdapterBinding>,
    pub daemon_pids: Vec<u32>,
    pub error: Option<String>,
}

impl AdapterSnapshot {
    fn spi(id: String, name: String, bus_number: u16, max_frequency_hz: Option<u32>) -> Self {
        Self {
            id,
            name,
            bus_type: "spi".to_owned(),
            driver: "cuse".to_owned(),
            state: AdapterState::Unloaded,
            restore_pending: false,
            readiness: DriverReadiness::Unavailable,
            bus_number,
            line_count: None,
            max_frequency_hz,
            device_path: None,
            bindings: Vec::new(),
            daemon_pids: Vec::new(),
            error: None,
        }
    }

    fn gpio(id: String, name: String, line_count: u16) -> Self {
        Self {
            id,
            name,
            bus_type: "gpio".to_owned(),
            driver: "gpio-sim".to_owned(),
            state: AdapterState::Unloaded,
            restore_pending: false,
            readiness: DriverReadiness::Unavailable,
            bus_number: 0,
            line_count: Some(line_count),
            max_frequency_hz: None,
            device_path: None,
            bindings: Vec::new(),
            daemon_pids: Vec::new(),
            error: None,
        }
    }

    fn i2c(id: String, name: String, bus_number: u16, max_frequency_hz: Option<u32>) -> Self {
        Self {
            id,
            name,
            bus_type: "i2c".to_owned(),
            driver: "cuse".to_owned(),
            state: AdapterState::Unloaded,
            restore_pending: false,
            readiness: DriverReadiness::Unavailable,
            bus_number,
            line_count: None,
            max_frequency_hz,
            device_path: None,
            bindings: Vec::new(),
            daemon_pids: Vec::new(),
            error: None,
        }
    }

    fn uart(id: String, name: String, port_number: u16) -> Self {
        Self {
            id,
            name,
            bus_type: "uart".to_owned(),
            driver: "pty".to_owned(),
            state: AdapterState::Unloaded,
            restore_pending: false,
            readiness: DriverReadiness::Unavailable,
            bus_number: port_number,
            line_count: None,
            max_frequency_hz: None,
            device_path: None,
            bindings: Vec::new(),
            daemon_pids: Vec::new(),
            error: None,
        }
    }
    fn ethernet(id: String, name: String, number: u16) -> Self {
        Self {
            id,
            name,
            bus_type: "ethernet".to_owned(),
            driver: "tap".to_owned(),
            state: AdapterState::Unloaded,
            restore_pending: false,
            readiness: DriverReadiness::Unavailable,
            bus_number: number,
            line_count: None,
            max_frequency_hz: None,
            device_path: None,
            bindings: Vec::new(),
            daemon_pids: Vec::new(),
            error: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdapterError {
    NotFound(String),
    Duplicate(String),
    Invalid(String),
    Conflict(String),
    AuthorizationRequired(String),
    DriverUnavailable(String),
    Process(String),
    Persistence(String),
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(message)
            | Self::Duplicate(message)
            | Self::Invalid(message)
            | Self::Conflict(message)
            | Self::AuthorizationRequired(message)
            | Self::DriverUnavailable(message)
            | Self::Process(message)
            | Self::Persistence(message) => formatter.write_str(message),
        }
    }
}

pub trait AdapterDriver: Send + Sync {
    fn readiness(&self) -> DriverReadiness;
    fn readiness_for(&self, _adapter: &AdapterSnapshot) -> DriverReadiness {
        self.readiness()
    }
    fn loaded_device_path(&self, _adapter: &AdapterSnapshot) -> Option<String> {
        None
    }
    /// Starts all endpoint processes for an adapter.
    ///
    /// # Errors
    /// Returns an error when authorization, driver startup, or process creation fails.
    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError>;
    /// Starts one endpoint while its adapter remains loaded.
    ///
    /// # Errors
    /// Returns an error when the endpoint process cannot be started.
    fn attach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        let mut endpoint = adapter.clone();
        endpoint.bindings = vec![binding.clone()];
        self.load(&endpoint)?.into_iter().next().ok_or_else(|| {
            AdapterError::Process("endpoint started without a process ID".to_owned())
        })
    }
    /// Stops one endpoint while the other adapter endpoints remain loaded.
    ///
    /// # Errors
    /// Returns an error when the endpoint process cannot be stopped.
    fn detach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
    ) -> Result<u32, AdapterError>;
    /// Stops all endpoint processes owned by an adapter.
    ///
    /// # Errors
    /// Returns an error when the managed processes cannot be stopped.
    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError>;
    /// Reports helpers of a loaded adapter that ended without being asked to.
    fn helper_failure(&self, _adapter: &AdapterSnapshot) -> Option<HelperFailure> {
        None
    }
    /// PIDs of the adapter's helpers that run now, in any adapter state.
    fn running_pids(&self, _adapter: &AdapterSnapshot) -> Vec<u32> {
        Vec::new()
    }
    /// Removes what a failed adapter left behind, so that it can be loaded again.
    ///
    /// # Errors
    /// Returns an error when a remaining helper cannot be stopped.
    fn discard_failed(&self, _adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        Ok(())
    }
    /// Stops every helper before the server exits, in bounded time and without
    /// asking for authorization. Later loads are refused.
    fn shutdown(&self) {}
}

/// Helpers of a loaded adapter that ended without being asked to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperFailure {
    pub message: String,
    /// Helpers of the same adapter that still run.
    pub running_pids: Vec<u32>,
}

/// Time a helper gets after SIGTERM before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(10);
/// Time a starting helper gets to finish its startup before the server stops it.
/// A GPIO helper that is interrupted earlier leaves its kernel device behind.
const STARTUP_GRACE: Duration = Duration::from_secs(3);
/// Time a killed helper gets to disappear.
const KILL_GRACE: Duration = Duration::from_secs(2);
/// Time a helper gets to exit by itself after it failed to start.
const FAILED_START_GRACE: Duration = Duration::from_secs(1);
const HELPER_POLL_INTERVAL: Duration = Duration::from_millis(20);
const STDERR_TAIL_LINES: usize = 5;

/// Logs a helper's stderr and keeps its last lines for error messages.
struct StderrTail {
    lines: Arc<Mutex<VecDeque<String>>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl StderrTail {
    fn follow(stderr: Option<ChildStderr>, adapter_id: String, helper: String) -> Self {
        let lines = Arc::new(Mutex::new(VecDeque::new()));
        let tail = Arc::clone(&lines);
        let reader = stderr.and_then(|stderr| {
            thread::Builder::new()
                .name("vds4e-helper-log".to_owned())
                .spawn(move || {
                    for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                        let line = String::from_utf8_lossy(&line).trim().to_owned();
                        if line.is_empty() {
                            continue;
                        }
                        tracing::warn!(adapter_id = %adapter_id, helper = %helper, message = %line, "adapter helper message");
                        let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
                        if tail.len() == STDERR_TAIL_LINES {
                            tail.pop_front();
                        }
                        tail.push_back(line);
                    }
                })
                .ok()
        });
        Self { lines, reader }
    }

    /// Last lines of an exited helper. The wait is short because a process
    /// started by the helper can keep the pipe open.
    fn text(&self) -> String {
        let deadline = Instant::now() + Duration::from_millis(200);
        while self
            .reader
            .as_ref()
            .is_some_and(|reader| !reader.is_finished())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        let lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        lines.iter().cloned().collect::<Vec<_>>().join("; ")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HelperPhase {
    Starting,
    Running,
    Stopping,
}

struct Helper {
    child: Child,
    /// Names the helper in messages, for example `UART PTY helper`.
    label: &'static str,
    device_id: String,
    device_path: Option<String>,
    /// Started through sudo or pkexec, so the server may not signal it.
    privileged: bool,
    phase: HelperPhase,
    stderr: StderrTail,
}

impl Helper {
    fn exit_status(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    fn describe_exit(&self, status: ExitStatus) -> String {
        let detail = self.stderr.text();
        let separator = if detail.is_empty() { "" } else { ": " };
        format!(
            "{} for '{}' stopped unexpectedly ({status}){separator}{detail}",
            self.label, self.device_id
        )
    }
}

struct HelperSpec<'a> {
    adapter_id: &'a str,
    label: &'static str,
    device_id: &'a str,
    privileged: bool,
}

#[derive(Default)]
struct HelperTable {
    shutting_down: bool,
    by_adapter: HashMap<String, Vec<Helper>>,
}

/// Every helper process of the server, from its start to its confirmed end.
///
/// The lock is only held for short steps, never while waiting for a helper or
/// for authorization, so it may be taken while the adapter lock is held.
#[derive(Default)]
struct Helpers {
    table: Mutex<HelperTable>,
}

impl Helpers {
    fn lock(&self) -> MutexGuard<'_, HelperTable> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn shutdown_error() -> AdapterError {
        AdapterError::Conflict("the server is shutting down".to_owned())
    }

    /// A command that runs through sudo or pkexec. Refused during shutdown,
    /// which must never open an authorization prompt.
    fn elevated_command(
        &self,
        program: impl AsRef<std::ffi::OsStr>,
    ) -> Result<Command, AdapterError> {
        if self.lock().shutting_down {
            return Err(Self::shutdown_error());
        }
        SystemCuseDriver::elevated_command(program)
    }

    /// Starts a helper and registers it at once, so that a shutdown during its
    /// startup finds it.
    fn spawn(
        &self,
        spec: &HelperSpec<'_>,
        mut command: Command,
    ) -> Result<(u32, Option<ChildStdout>), AdapterError> {
        command.stdin(Stdio::null()).stderr(Stdio::piped());
        let mut table = self.lock();
        if table.shutting_down {
            return Err(Self::shutdown_error());
        }
        let mut child = spawn_from_lasting_thread(command).map_err(|error| {
            AdapterError::Process(format!("failed to start {}: {error}", spec.label))
        })?;
        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = StderrTail::follow(
            child.stderr.take(),
            spec.adapter_id.to_owned(),
            spec.label.to_owned(),
        );
        table
            .by_adapter
            .entry(spec.adapter_id.to_owned())
            .or_default()
            .push(Helper {
                child,
                label: spec.label,
                device_id: spec.device_id.to_owned(),
                device_path: None,
                privileged: spec.privileged,
                phase: HelperPhase::Starting,
                stderr,
            });
        Ok((pid, stdout))
    }

    /// Starts a helper that prints its device path as the first line of stdout.
    fn spawn_with_path(
        &self,
        spec: &HelperSpec<'_>,
        mut command: Command,
    ) -> Result<(u32, String), AdapterError> {
        command.stdout(Stdio::piped());
        let (pid, stdout) = self.spawn(spec, command)?;
        let mut path = String::new();
        if let Some(stdout) = stdout {
            // A read error leaves the path empty, which the caller rejects.
            let _ = BufReader::new(stdout).read_line(&mut path);
        }
        Ok((pid, path.trim().to_owned()))
    }

    fn mark_running(&self, adapter_id: &str, pid: u32, device_path: Option<String>) {
        let mut table = self.lock();
        if let Some(helper) = table
            .by_adapter
            .get_mut(adapter_id)
            .and_then(|helpers| helpers.iter_mut().find(|helper| helper.child.id() == pid))
        {
            helper.phase = HelperPhase::Running;
            helper.device_path = device_path;
        }
    }

    fn has_exited(&self, adapter_id: &str, pid: u32) -> bool {
        self.lock()
            .by_adapter
            .get_mut(adapter_id)
            .and_then(|helpers| helpers.iter_mut().find(|helper| helper.child.id() == pid))
            .is_none_or(|helper| helper.exit_status().is_some())
    }

    fn device_path(&self, adapter_id: &str) -> Option<String> {
        self.lock()
            .by_adapter
            .get(adapter_id)?
            .iter()
            .find_map(|helper| helper.device_path.clone())
    }

    fn pid_for_device(&self, adapter_id: &str, device_id: &str) -> Option<u32> {
        self.lock()
            .by_adapter
            .get(adapter_id)?
            .iter()
            .find(|helper| helper.device_id == device_id)
            .map(|helper| helper.child.id())
    }

    fn failure(&self, adapter_id: &str) -> Option<HelperFailure> {
        let mut table = self.lock();
        if table.shutting_down {
            return None;
        }
        let mut messages = Vec::new();
        let mut running_pids = Vec::new();
        for helper in table.by_adapter.get_mut(adapter_id)? {
            match helper.exit_status() {
                None => running_pids.push(helper.child.id()),
                Some(status) if helper.phase == HelperPhase::Running => {
                    messages.push(helper.describe_exit(status));
                }
                Some(_) => {}
            }
        }
        (!messages.is_empty()).then(|| HelperFailure {
            message: messages.join("; "),
            running_pids,
        })
    }

    fn running_pids(&self, adapter_id: &str) -> Vec<u32> {
        let mut table = self.lock();
        let helpers = table.by_adapter.get_mut(adapter_id);
        helpers
            .into_iter()
            .flatten()
            .filter_map(|helper| {
                let running = helper.exit_status().is_none();
                running.then(|| helper.child.id())
            })
            .collect()
    }

    /// Collects a helper that did not start: its exit status, if it ended by
    /// itself, and its last messages.
    fn abandon(&self, adapter_id: &str, pid: u32) -> (Option<ExitStatus>, String) {
        let deadline = Instant::now() + FAILED_START_GRACE;
        while !self.has_exited(adapter_id, pid) && Instant::now() < deadline {
            thread::sleep(HELPER_POLL_INTERVAL);
        }
        let exited = self.has_exited(adapter_id, pid);
        let mut stopped = self.stop(adapter_id, Some(pid)).unwrap_or_default();
        stopped.pop().map_or_else(
            || (None, String::new()),
            |mut helper| {
                let status = helper.exit_status().filter(|_| exited);
                (status, helper.stderr.text())
            },
        )
    }

    /// Stops all helpers of an adapter, or one of them, and forgets them once
    /// they have ended. A helper that could not be stopped stays registered, so
    /// the unload can be retried.
    fn stop(&self, adapter_id: &str, only: Option<u32>) -> Result<Vec<Helper>, AdapterError> {
        let selected = |helper: &Helper| only.is_none_or(|pid| helper.child.id() == pid);
        let mut plain = Vec::new();
        let mut privileged = Vec::new();
        if let Some(helpers) = self.lock().by_adapter.get_mut(adapter_id) {
            for helper in helpers.iter_mut().filter(|helper| selected(helper)) {
                helper.phase = HelperPhase::Stopping;
                if helper.exit_status().is_some() {
                    continue;
                }
                if helper.privileged {
                    privileged.push(helper.child.id());
                } else {
                    plain.push(helper.child.id());
                }
            }
            // The lock keeps the exited helpers unreaped, so no PID is reused.
            send_sigterm(&plain);
        }
        let result = self
            .stop_privileged(&privileged)
            .and_then(|()| self.collect_stopped(adapter_id, &selected));
        if result.is_err()
            && let Some(helpers) = self.lock().by_adapter.get_mut(adapter_id)
        {
            for helper in helpers.iter_mut().filter(|helper| selected(helper)) {
                helper.phase = HelperPhase::Running;
            }
        }
        result
    }

    fn stop_privileged(&self, pids: &[u32]) -> Result<(), AdapterError> {
        for pid in pids {
            let status = self
                .elevated_command("/bin/kill")?
                .arg("-TERM")
                .arg(pid.to_string())
                .status()
                .map_err(|error| {
                    AdapterError::Process(format!(
                        "failed to request authorization to stop an adapter helper: {error}"
                    ))
                })?;
            if !status.success() {
                return Err(AdapterError::AuthorizationRequired(
                    "operating-system authorization was cancelled while stopping an adapter helper"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn collect_stopped(
        &self,
        adapter_id: &str,
        selected: &dyn Fn(&Helper) -> bool,
    ) -> Result<Vec<Helper>, AdapterError> {
        let started = Instant::now();
        loop {
            {
                let mut table = self.lock();
                let Some(helpers) = table.by_adapter.get_mut(adapter_id) else {
                    return Ok(Vec::new());
                };
                let mut waiting = false;
                for helper in helpers.iter_mut().filter(|helper| selected(helper)) {
                    if helper.exit_status().is_none() {
                        waiting = true;
                        if !helper.privileged && started.elapsed() >= STOP_GRACE {
                            let _ = helper.child.kill();
                        }
                    }
                }
                if !waiting {
                    let (stopped, kept) = std::mem::take(helpers)
                        .into_iter()
                        .partition(|helper| selected(helper));
                    *helpers = kept;
                    if helpers.is_empty() {
                        table.by_adapter.remove(adapter_id);
                    }
                    return Ok(stopped);
                }
            }
            if started.elapsed() >= STOP_GRACE + KILL_GRACE {
                return Err(AdapterError::Process(
                    "adapter helper did not stop in time".to_owned(),
                ));
            }
            thread::sleep(HELPER_POLL_INTERVAL);
        }
    }

    /// Stops every helper: SIGTERM, then SIGKILL after `grace`.
    ///
    /// Helpers started through sudo or pkexec are not waited for. They exit by
    /// themselves when the server process or its data plane is gone. SIGTERM
    /// still reaches a pkexec that shows its prompt, because it runs as the user.
    fn shutdown(&self, grace: Duration) {
        let started = Instant::now();
        let mut signalled = HashSet::new();
        self.lock().shutting_down = true;
        loop {
            let elapsed = started.elapsed();
            let mut waiting = false;
            {
                let mut table = self.lock();
                let mut pids = Vec::new();
                for helper in table.by_adapter.values_mut().flatten() {
                    if helper.exit_status().is_some() {
                        continue;
                    }
                    let interruptible = helper.privileged
                        || helper.phase != HelperPhase::Starting
                        || elapsed >= STARTUP_GRACE.min(grace);
                    if interruptible && signalled.insert(helper.child.id()) {
                        pids.push(helper.child.id());
                    }
                    if !helper.privileged {
                        waiting = true;
                        if elapsed >= grace {
                            tracing::warn!(
                                helper = helper.label,
                                device_id = %helper.device_id,
                                "adapter helper ignored SIGTERM and is killed"
                            );
                            let _ = helper.child.kill();
                        }
                    }
                }
                send_sigterm(&pids);
            }
            if !waiting || elapsed >= grace + KILL_GRACE {
                return;
            }
            thread::sleep(HELPER_POLL_INTERVAL);
        }
    }
}

/// Returns whether every process accepted the signal.
fn send_sigterm(pids: &[u32]) -> bool {
    if pids.is_empty() {
        return true;
    }
    let result = Command::new("/bin/kill")
        .arg("-TERM")
        .args(pids.iter().map(ToString::to_string))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match result {
        Ok(status) => status.success(),
        Err(error) => {
            tracing::warn!(%error, "cannot send SIGTERM to adapter helpers");
            false
        }
    }
}

/// Starts a process from a thread that lives as long as the server.
///
/// The CUSE helpers ask the kernel for SIGTERM when their parent ends, and the
/// kernel means the thread that started them. A thread of the async runtime's
/// blocking pool ends after a few idle seconds and would take them along.
fn spawn_from_lasting_thread(command: Command) -> std::io::Result<Child> {
    type Request = (Command, mpsc::Sender<std::io::Result<Child>>);
    static SPAWNER: OnceLock<Option<mpsc::Sender<Request>>> = OnceLock::new();

    let unavailable = || std::io::Error::other("the helper start thread is unavailable");
    let spawner = SPAWNER
        .get_or_init(|| {
            let (sender, requests) = mpsc::channel::<Request>();
            thread::Builder::new()
                .name("vds4e-helper-start".to_owned())
                .spawn(move || {
                    for (mut command, reply) in requests {
                        let _ = reply.send(command.spawn());
                    }
                })
                .ok()
                .map(|_| sender)
        })
        .as_ref()
        .ok_or_else(unavailable)?;
    let (reply, result) = mpsc::channel();
    spawner.send((command, reply)).map_err(|_| unavailable())?;
    result.recv().map_err(|_| unavailable())?
}

pub struct SystemAdapterDriver {
    helpers: Arc<Helpers>,
    spi: SystemCuseDriver,
    i2c: SystemI2cCuseDriver,
    gpio: SystemGpioSimDriver,
    uart: SystemUartPtyDriver,
    ethernet: SystemEthernetTapDriver,
}

impl SystemAdapterDriver {
    fn from_config(config: &ServerConfig) -> Self {
        let helpers = Arc::new(Helpers::default());
        Self {
            spi: SystemCuseDriver::from_config(config, Arc::clone(&helpers)),
            i2c: SystemI2cCuseDriver::from_config(config, Arc::clone(&helpers)),
            gpio: SystemGpioSimDriver::from_config(config, Arc::clone(&helpers)),
            uart: SystemUartPtyDriver::from_config(config, Arc::clone(&helpers)),
            ethernet: SystemEthernetTapDriver::from_config(config, Arc::clone(&helpers)),
            helpers,
        }
    }

    fn driver(&self, adapter: &AdapterSnapshot) -> Result<&dyn AdapterDriver, AdapterError> {
        match adapter.bus_type.as_str() {
            "spi" => Ok(&self.spi),
            "i2c" => Ok(&self.i2c),
            "gpio" => Ok(&self.gpio),
            "uart" => Ok(&self.uart),
            "ethernet" => Ok(&self.ethernet),
            bus => Err(AdapterError::DriverUnavailable(format!(
                "no host adapter driver is registered for bus '{bus}'"
            ))),
        }
    }
}

pub struct SystemUartPtyDriver {
    executable: PathBuf,
    socket_path: PathBuf,
    helpers: Arc<Helpers>,
}

/// Starts TAP daemons. Kernel `CAP_NET_ADMIN` checks occur in the helper.
pub struct SystemEthernetTapDriver {
    executable: PathBuf,
    socket_path: PathBuf,
    helpers: Arc<Helpers>,
}

impl SystemEthernetTapDriver {
    fn from_config(config: &ServerConfig, helpers: Arc<Helpers>) -> Self {
        let executable = std::env::var_os("VDS4E_ETHERNET_TAP_EXECUTABLE").map_or_else(
            || {
                [
                    PathBuf::from("build/adapters/ethernet-tap/vds4e-ethernet-tap"),
                    PathBuf::from("/usr/local/bin/vds4e-ethernet-tap"),
                    PathBuf::from("/usr/bin/vds4e-ethernet-tap"),
                ]
                .into_iter()
                .find(|path| path.is_file())
                .unwrap_or_else(|| PathBuf::from("build/adapters/ethernet-tap/vds4e-ethernet-tap"))
            },
            PathBuf::from,
        );
        Self {
            executable,
            socket_path: config.data_plane.unix_socket.clone(),
            helpers,
        }
    }
}

impl AdapterDriver for SystemEthernetTapDriver {
    fn readiness(&self) -> DriverReadiness {
        if !self.executable.is_file() {
            DriverReadiness::Unavailable
        } else if fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find(|line| line.starts_with("CapEff:"))
                    .and_then(|line| line.split_whitespace().nth(1))
                    .and_then(|value| u64::from_str_radix(value, 16).ok())
            })
            .is_some_and(|bits| bits & (1 << 12) != 0)
        {
            DriverReadiness::Ready
        } else {
            DriverReadiness::AuthorizationRequired
        }
    }
    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        self.helpers.device_path(&adapter.id)
    }
    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::DriverUnavailable(format!(
                "Ethernet TAP executable '{}' is unavailable",
                self.executable.display()
            )));
        }
        let binding = adapter.bindings.first().ok_or_else(|| {
            AdapterError::Conflict(
                "attach an Ethernet device before loading its TAP adapter".to_owned(),
            )
        })?;
        let privileged = self.readiness() == DriverReadiness::AuthorizationRequired;
        let executable = self
            .executable
            .canonicalize()
            .map_err(|error| AdapterError::DriverUnavailable(error.to_string()))?;
        let mut command = if privileged {
            self.helpers.elevated_command(&executable)?
        } else {
            Command::new(&executable)
        };
        command
            .arg("--device-id")
            .arg(&binding.device_id)
            .arg("--socket")
            .arg(&self.socket_path)
            .arg("--ifname")
            .arg(format!("vds{}", adapter.bus_number))
            .arg("--parent-pid")
            .arg(std::process::id().to_string());
        let spec = HelperSpec {
            adapter_id: &adapter.id,
            label: "Ethernet TAP helper",
            device_id: &binding.device_id,
            privileged,
        };
        let (pid, name) = self.helpers.spawn_with_path(&spec, command)?;
        if name != format!("vds{}", adapter.bus_number) {
            let (_, stderr) = self.helpers.abandon(&adapter.id, pid);
            return Err(tap_startup_error(&stderr));
        }
        self.helpers.mark_running(&adapter.id, pid, Some(name));
        Ok(vec![pid])
    }
    fn attach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload Ethernet TAP before changing its binding".to_owned(),
        ))
    }
    fn detach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload Ethernet TAP before changing its binding".to_owned(),
        ))
    }
    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None).map(drop)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.unload(adapter)
    }
}

/// The CUSE helper changes the owner of its node, so it must never find a foreign one there.
/// The helper of a server that just stopped exits a moment later, so its node gets time to go.
fn refuse_existing_node(path: &str) -> Result<(), AdapterError> {
    if node_disappears(path) {
        return Ok(());
    }
    Err(AdapterError::Conflict(format!(
        "'{path}' already exists; it may be a host I2C bus, so choose another bus number"
    )))
}

/// Waits a moment for the node of a helper that is just ending.
fn node_disappears(path: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Path::new(path).exists() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

fn cuse_startup_error(helper: &str, exit: &(Option<ExitStatus>, String)) -> AdapterError {
    let (status, stderr) = exit;
    let status = status.map_or_else(String::new, |status| format!(" with {status}"));
    let separator = if stderr.is_empty() { "" } else { ": " };
    AdapterError::Process(format!(
        "{helper} exited during startup{status}{separator}{stderr}"
    ))
}

/// The helper's own message decides whether privileges are the problem.
fn tap_startup_error(stderr: &str) -> AdapterError {
    if stderr.is_empty() || stderr.contains("not permitted") || stderr.contains("denied") {
        AdapterError::AuthorizationRequired(format!(
            "Ethernet TAP interface was not created; check /dev/net/tun and CAP_NET_ADMIN{}",
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            }
        ))
    } else {
        AdapterError::Process(format!("Ethernet TAP helper failed to start: {stderr}"))
    }
}

impl SystemUartPtyDriver {
    fn from_config(config: &ServerConfig, helpers: Arc<Helpers>) -> Self {
        let executable = std::env::var_os("VDS4E_UART_PTY_EXECUTABLE").map_or_else(
            || {
                [
                    PathBuf::from("build/adapters/uart-pty/vds4e-uart-pty"),
                    PathBuf::from("/usr/local/bin/vds4e-uart-pty"),
                    PathBuf::from("/usr/bin/vds4e-uart-pty"),
                ]
                .into_iter()
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| PathBuf::from("build/adapters/uart-pty/vds4e-uart-pty"))
            },
            PathBuf::from,
        );
        Self {
            executable,
            socket_path: config.data_plane.unix_socket.clone(),
            helpers,
        }
    }
}

impl AdapterDriver for SystemUartPtyDriver {
    fn readiness(&self) -> DriverReadiness {
        if self.executable.is_file() {
            DriverReadiness::Ready
        } else {
            DriverReadiness::Unavailable
        }
    }

    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        self.helpers.device_path(&adapter.id)
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::DriverUnavailable(format!(
                "UART PTY executable '{}' is unavailable",
                self.executable.display()
            )));
        }
        let binding = adapter.bindings.first().ok_or_else(|| {
            AdapterError::Conflict("attach a UART device before loading the adapter".to_owned())
        })?;
        let mut command = Command::new(&self.executable);
        command
            .arg("--device-id")
            .arg(&binding.device_id)
            .arg("--socket")
            .arg(&self.socket_path)
            .arg("--parent-pid")
            .arg(std::process::id().to_string());
        let spec = HelperSpec {
            adapter_id: &adapter.id,
            label: "UART PTY helper",
            device_id: &binding.device_id,
            privileged: false,
        };
        let (pid, path) = self.helpers.spawn_with_path(&spec, command)?;
        if !path.starts_with("/dev/pts/") || !Path::new(&path).exists() {
            let (_, stderr) = self.helpers.abandon(&adapter.id, pid);
            return Err(AdapterError::Process(format!(
                "UART PTY adapter did not report a valid slave path{}",
                if stderr.is_empty() {
                    String::new()
                } else {
                    format!(": {stderr}")
                }
            )));
        }
        self.helpers.mark_running(&adapter.id, pid, Some(path));
        Ok(vec![pid])
    }

    fn attach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload the UART adapter before changing its binding".to_owned(),
        ))
    }

    fn detach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload the UART adapter before changing its binding".to_owned(),
        ))
    }

    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None).map(drop)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.unload(adapter)
    }
}

impl AdapterDriver for SystemAdapterDriver {
    fn readiness(&self) -> DriverReadiness {
        DriverReadiness::Ready
    }

    fn readiness_for(&self, adapter: &AdapterSnapshot) -> DriverReadiness {
        self.driver(adapter)
            .map_or(DriverReadiness::Unavailable, AdapterDriver::readiness)
    }

    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        self.driver(adapter)
            .ok()
            .and_then(|driver| driver.loaded_device_path(adapter))
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        self.driver(adapter)?.load(adapter)
    }

    fn attach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        self.driver(adapter)?.attach_endpoint(adapter, binding)
    }

    fn detach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        self.driver(adapter)?.detach_endpoint(adapter, binding)
    }

    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.driver(adapter)?.unload(adapter)
    }

    fn helper_failure(&self, adapter: &AdapterSnapshot) -> Option<HelperFailure> {
        self.helpers.failure(&adapter.id)
    }

    fn running_pids(&self, adapter: &AdapterSnapshot) -> Vec<u32> {
        self.helpers.running_pids(&adapter.id)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.driver(adapter)?.discard_failed(adapter)
    }

    fn shutdown(&self) {
        self.helpers.shutdown(STOP_GRACE);
    }
}

pub struct SystemCuseDriver {
    executable: PathBuf,
    socket_path: PathBuf,
    helpers: Arc<Helpers>,
}

impl SystemCuseDriver {
    fn from_config(config: &ServerConfig, helpers: Arc<Helpers>) -> Self {
        let executable = std::env::var_os("VDS4E_SPI_CUSE_EXECUTABLE").map_or_else(
            || {
                [
                    PathBuf::from("build/adapters/spi-cuse/vds4e-spi-cuse"),
                    PathBuf::from("/usr/local/bin/vds4e-spi-cuse"),
                    PathBuf::from("/usr/bin/vds4e-spi-cuse"),
                ]
                .into_iter()
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| PathBuf::from("build/adapters/spi-cuse/vds4e-spi-cuse"))
            },
            PathBuf::from,
        );
        Self {
            executable,
            socket_path: config.data_plane.unix_socket.clone(),
            helpers,
        }
    }

    fn cuse_accessible() -> bool {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/cuse")
            .is_ok()
    }

    fn uses_sudo_authorization() -> bool {
        std::env::var("VDS4E_ADAPTER_AUTH").is_ok_and(|value| value == "sudo")
    }

    fn authorization_program() -> Result<&'static str, AdapterError> {
        let program = if Self::uses_sudo_authorization() {
            "/usr/bin/sudo"
        } else {
            "/usr/bin/pkexec"
        };
        if !Path::new(program).is_file() {
            return Err(AdapterError::AuthorizationRequired(format!(
                "authorization program '{program}' is unavailable"
            )));
        }
        Ok(program)
    }

    fn elevated_command(program: impl AsRef<std::ffi::OsStr>) -> Result<Command, AdapterError> {
        let mut command = Command::new(Self::authorization_program()?);
        if Self::uses_sudo_authorization() {
            // run.sh obtains the credential once with `sudo -v`; helpers must
            // never prompt independently from the server process.
            command.arg("-n");
        }
        command.arg(program);
        Ok(command)
    }

    fn stop_spawned(&self, adapter: &AdapterSnapshot, spawned: &[u32]) {
        for pid in spawned {
            let _ = self.helpers.stop(&adapter.id, Some(*pid));
        }
    }

    fn process_argument(arguments: &[String], option: &str) -> Option<String> {
        arguments
            .windows(2)
            .find(|pair| pair[0] == option)
            .map(|pair| pair[1].clone())
    }

    fn matching_daemon_pids(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        // Without an executable no process can be recognized as its helper.
        let Ok(executable) = self.executable.canonicalize() else {
            return Ok(Vec::new());
        };
        let expected_names = adapter
            .bindings
            .iter()
            .map(|binding| format!("spidev{}.{}", adapter.bus_number, binding.endpoint))
            .collect::<Vec<_>>();
        let mut matches = Vec::new();
        let processes = fs::read_dir("/proc").map_err(|error| {
            AdapterError::Process(format!("failed to inspect host processes: {error}"))
        })?;
        for process in processes.flatten() {
            let Some(pid) = process
                .file_name()
                .to_str()
                .and_then(|value| value.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(command_line) = fs::read(process.path().join("cmdline")) else {
                continue;
            };
            let arguments = command_line
                .split(|byte| *byte == 0)
                .filter(|argument| !argument.is_empty())
                .map(|argument| String::from_utf8_lossy(argument).into_owned())
                .collect::<Vec<_>>();
            let Some(program) = arguments.first() else {
                continue;
            };
            if Path::new(program).canonicalize().ok().as_ref() != Some(&executable) {
                continue;
            }
            let name = Self::process_argument(&arguments, "--name");
            let socket = Self::process_argument(&arguments, "--socket");
            if name.is_some_and(|value| expected_names.contains(&value))
                && socket.as_deref() == self.socket_path.to_str()
            {
                matches.push(pid);
            }
        }
        Ok(matches)
    }

    /// Stops helpers of this data plane that an earlier server left behind.
    ///
    /// Only processes count. A device node that remains without such a helper
    /// belongs to someone else: it is not touched and does not block the unload.
    fn stop_orphaned_endpoints(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        for pid in self.matching_daemon_pids(adapter)? {
            if send_sigterm(&[pid]) {
                continue;
            }
            let status = self
                .helpers
                .elevated_command("/bin/kill")?
                .arg("-TERM")
                .arg(pid.to_string())
                .status()
                .map_err(|error| {
                    AdapterError::Process(format!(
                        "failed to request stale endpoint shutdown authorization: {error}"
                    ))
                })?;
            // The process may have ended by itself meanwhile.
            if !status.success() && self.matching_daemon_pids(adapter)?.contains(&pid) {
                return Err(AdapterError::AuthorizationRequired(format!(
                    "operating-system authorization was cancelled while stopping stale endpoint process {pid}"
                )));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.matching_daemon_pids(adapter)?.is_empty() {
            if Instant::now() >= deadline {
                return Err(AdapterError::Process(
                    "a stale CUSE endpoint process did not stop".to_owned(),
                ));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn authorize_cuse(helpers: &Helpers) -> Result<(), AdapterError> {
        let status = helpers
            .elevated_command("/usr/sbin/modprobe")?
            .arg("cuse")
            .status()
            .map_err(|error| {
                AdapterError::Process(format!(
                    "failed to start operating-system authorization: {error}"
                ))
            })?;
        if !status.success() {
            return Err(AdapterError::AuthorizationRequired(
                "operating-system authorization was cancelled or denied".to_owned(),
            ));
        }
        Ok(())
    }

    fn spawn_endpoint(
        &self,
        executable: &Path,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
        privileged: bool,
    ) -> Result<u32, AdapterError> {
        let device_name = format!("spidev{}.{}", adapter.bus_number, binding.endpoint);
        let mut command = if privileged {
            self.helpers.elevated_command(executable)?
        } else {
            Command::new(executable)
        };
        command
            .arg("--name")
            .arg(device_name)
            .arg("--device-id")
            .arg(&binding.device_id)
            .arg("--socket")
            .arg(&self.socket_path)
            .arg("--parent-pid")
            .arg(std::process::id().to_string())
            .stdout(Stdio::null());
        let spec = HelperSpec {
            adapter_id: &adapter.id,
            label: "SPI CUSE helper",
            device_id: &binding.device_id,
            privileged,
        };
        self.helpers.spawn(&spec, command).map(|(pid, _)| pid)
    }

    fn wait_for_endpoints(
        &self,
        adapter: &AdapterSnapshot,
        spawned: &[u32],
    ) -> Result<(), AdapterError> {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            for pid in spawned {
                if self.helpers.has_exited(&adapter.id, *pid) {
                    let exit = self.helpers.abandon(&adapter.id, *pid);
                    return Err(cuse_startup_error("CUSE endpoint", &exit));
                }
            }
            if adapter
                .bindings
                .iter()
                .all(|binding| Path::new(&binding.device_path).exists())
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(AdapterError::Process(
                    "timed out waiting for CUSE endpoint creation".to_owned(),
                ));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

impl AdapterDriver for SystemCuseDriver {
    fn readiness(&self) -> DriverReadiness {
        if !self.executable.is_file() {
            return DriverReadiness::Unavailable;
        }
        if !Path::new("/dev/cuse").exists() || !Self::cuse_accessible() {
            return DriverReadiness::AuthorizationRequired;
        }
        DriverReadiness::Ready
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::DriverUnavailable(format!(
                "CUSE adapter executable '{}' is unavailable",
                self.executable.display()
            )));
        }
        if !Path::new("/dev/cuse").exists() {
            Self::authorize_cuse(&self.helpers)?;
        }
        let privileged = !Self::cuse_accessible();
        if !Path::new("/dev/cuse").exists() {
            return Err(AdapterError::DriverUnavailable(
                "the CUSE kernel device did not appear after authorization".to_owned(),
            ));
        }
        if privileged {
            Self::authorization_program()?;
        }
        let executable = self.executable.canonicalize().map_err(|error| {
            AdapterError::DriverUnavailable(format!(
                "failed to resolve CUSE adapter executable '{}': {error}",
                self.executable.display()
            ))
        })?;
        if let Some(binding) = adapter
            .bindings
            .iter()
            .find(|binding| !node_disappears(&binding.device_path))
        {
            return Err(AdapterError::Conflict(format!(
                "endpoint '{}' already exists; reset the adapter to stop its stale VDS CUSE daemon",
                binding.device_path
            )));
        }
        let mut spawned = Vec::new();
        for binding in &adapter.bindings {
            match self.spawn_endpoint(&executable, adapter, binding, privileged) {
                Ok(pid) => spawned.push(pid),
                Err(error) => {
                    self.stop_spawned(adapter, &spawned);
                    return Err(error);
                }
            }
        }
        if let Err(error) = self.wait_for_endpoints(adapter, &spawned) {
            self.stop_spawned(adapter, &spawned);
            return Err(error);
        }
        for pid in &spawned {
            self.helpers.mark_running(&adapter.id, *pid, None);
        }
        Ok(spawned)
    }

    fn detach_endpoint(
        &self,
        adapter: &AdapterSnapshot,
        binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        let pid = self
            .helpers
            .pid_for_device(&adapter.id, &binding.device_id)
            .ok_or_else(|| {
                AdapterError::Process(format!(
                    "device '{}' has no managed endpoint process",
                    binding.device_id
                ))
            })?;
        self.helpers.stop(&adapter.id, Some(pid))?;
        let mut endpoint = adapter.clone();
        endpoint.bindings = vec![binding.clone()];
        self.stop_orphaned_endpoints(&endpoint)?;
        Ok(pid)
    }

    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None)?;
        self.stop_orphaned_endpoints(adapter)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None).map(drop)
    }
}

pub struct SystemI2cCuseDriver {
    executable: PathBuf,
    socket_path: PathBuf,
    helpers: Arc<Helpers>,
}

impl SystemI2cCuseDriver {
    fn from_config(config: &ServerConfig, helpers: Arc<Helpers>) -> Self {
        let executable = std::env::var_os("VDS4E_I2C_CUSE_EXECUTABLE").map_or_else(
            || {
                [
                    PathBuf::from("build/adapters/i2c-cuse/vds4e-i2c-cuse"),
                    PathBuf::from("/usr/local/bin/vds4e-i2c-cuse"),
                    PathBuf::from("/usr/bin/vds4e-i2c-cuse"),
                ]
                .into_iter()
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| PathBuf::from("build/adapters/i2c-cuse/vds4e-i2c-cuse"))
            },
            PathBuf::from,
        );
        Self {
            executable,
            socket_path: config.data_plane.unix_socket.clone(),
            helpers,
        }
    }

    fn bus_path(adapter: &AdapterSnapshot) -> String {
        format!("/dev/i2c-{}", adapter.bus_number)
    }
}

impl AdapterDriver for SystemI2cCuseDriver {
    fn readiness(&self) -> DriverReadiness {
        if !self.executable.is_file() {
            return DriverReadiness::Unavailable;
        }
        if !Path::new("/dev/cuse").exists() || !SystemCuseDriver::cuse_accessible() {
            return DriverReadiness::AuthorizationRequired;
        }
        DriverReadiness::Ready
    }

    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        self.helpers.device_path(&adapter.id)
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::DriverUnavailable(format!(
                "I2C CUSE executable '{}' is unavailable",
                self.executable.display()
            )));
        }
        let path = Self::bus_path(adapter);
        refuse_existing_node(&path)?;
        if !Path::new("/dev/cuse").exists() {
            SystemCuseDriver::authorize_cuse(&self.helpers)?;
        }
        let privileged = !SystemCuseDriver::cuse_accessible();
        let executable = self.executable.canonicalize().map_err(|error| {
            AdapterError::DriverUnavailable(format!(
                "failed to resolve I2C CUSE executable: {error}"
            ))
        })?;
        let mut command = if privileged {
            self.helpers.elevated_command(&executable)?
        } else {
            Command::new(&executable)
        };
        command
            .arg("--name")
            .arg(format!("i2c-{}", adapter.bus_number))
            .arg("--socket")
            .arg(&self.socket_path)
            .arg("--parent-pid")
            .arg(std::process::id().to_string());
        for binding in &adapter.bindings {
            command
                .arg("--binding")
                .arg(format!("{:#x}={}", binding.endpoint, binding.device_id));
        }
        command.stdout(Stdio::null());
        let spec = HelperSpec {
            adapter_id: &adapter.id,
            label: "I2C CUSE helper",
            device_id: &adapter.id,
            privileged,
        };
        let (pid, _) = self.helpers.spawn(&spec, command)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        while !Path::new(&path).exists() {
            if self.helpers.has_exited(&adapter.id, pid) {
                let exit = self.helpers.abandon(&adapter.id, pid);
                return Err(cuse_startup_error("I2C CUSE adapter", &exit));
            }
            if Instant::now() >= deadline {
                let _ = self.helpers.stop(&adapter.id, Some(pid));
                return Err(AdapterError::Process(format!(
                    "timed out waiting for '{path}'"
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }
        self.helpers.mark_running(&adapter.id, pid, Some(path));
        Ok(vec![pid])
    }

    fn attach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload the I2C adapter before changing address bindings".to_owned(),
        ))
    }

    fn detach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Conflict(
            "unload the I2C adapter before changing address bindings".to_owned(),
        ))
    }

    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None).map(drop)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.unload(adapter)
    }
}

pub struct SystemGpioSimDriver {
    executable: PathBuf,
    configfs_root: PathBuf,
    socket_path: PathBuf,
    helpers: Arc<Helpers>,
}

impl SystemGpioSimDriver {
    fn from_config(config: &ServerConfig, helpers: Arc<Helpers>) -> Self {
        let executable = std::env::var_os("VDS4E_GPIO_SIM_EXECUTABLE").map_or_else(
            || {
                [
                    PathBuf::from("build/adapters/gpio-sim/vds4e-gpio-sim"),
                    PathBuf::from("/usr/local/bin/vds4e-gpio-sim"),
                    PathBuf::from("/usr/bin/vds4e-gpio-sim"),
                ]
                .into_iter()
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| PathBuf::from("build/adapters/gpio-sim/vds4e-gpio-sim"))
            },
            PathBuf::from,
        );
        let configfs_root = std::env::var_os("VDS4E_GPIO_SIM_CONFIGFS").map_or_else(
            || PathBuf::from("/sys/kernel/config/gpio-sim"),
            PathBuf::from,
        );
        Self {
            executable,
            configfs_root,
            socket_path: config.data_plane.unix_socket.clone(),
            helpers,
        }
    }

    fn configfs_accessible(&self) -> bool {
        let effective_uid = fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find(|line| line.starts_with("Uid:"))
                    .and_then(|line| line.split_whitespace().nth(2))
                    .and_then(|value| value.parse::<u32>().ok())
            });
        self.configfs_root.is_dir() && effective_uid == Some(0)
    }

    fn authorize_gpio_sim(&self) -> Result<(), AdapterError> {
        if self.configfs_root.exists() {
            return Ok(());
        }
        let modprobe = ["/usr/sbin/modprobe", "/sbin/modprobe"]
            .into_iter()
            .find(|candidate| Path::new(candidate).is_file())
            .ok_or_else(|| {
                AdapterError::DriverUnavailable(
                    "modprobe is unavailable; load the gpio-sim kernel module manually".to_owned(),
                )
            })?;
        let status = self
            .helpers
            .elevated_command(modprobe)?
            .arg("gpio-sim")
            .status()
            .map_err(|error| {
                AdapterError::Process(format!(
                    "failed to request gpio-sim module authorization: {error}"
                ))
            })?;
        if !status.success() {
            return Err(AdapterError::AuthorizationRequired(
                "operating-system authorization was cancelled while loading gpio-sim".to_owned(),
            ));
        }
        Ok(())
    }

    /// Name of the configfs directory that belongs to an adapter.
    fn chip_name(adapter: &AdapterSnapshot) -> String {
        format!("vds4e-{}", adapter.id.replace('.', "-"))
    }
}

impl AdapterDriver for SystemGpioSimDriver {
    fn readiness(&self) -> DriverReadiness {
        if !self.executable.is_file() {
            return DriverReadiness::Unavailable;
        }
        if self.configfs_accessible() {
            DriverReadiness::Ready
        } else {
            DriverReadiness::AuthorizationRequired
        }
    }

    fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
        self.helpers.device_path(&adapter.id)
    }

    fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
        if !self.executable.is_file() {
            return Err(AdapterError::DriverUnavailable(format!(
                "GPIO simulator executable '{}' is unavailable",
                self.executable.display()
            )));
        }
        self.authorize_gpio_sim()?;
        let privileged = !self.configfs_accessible();
        if privileged {
            SystemCuseDriver::authorization_program()?;
        }
        let executable = self.executable.canonicalize().map_err(|error| {
            AdapterError::DriverUnavailable(format!(
                "failed to resolve GPIO simulator executable '{}': {error}",
                self.executable.display()
            ))
        })?;
        let line_count = adapter.line_count.ok_or_else(|| {
            AdapterError::Invalid("GPIO adapter line_count is missing".to_owned())
        })?;
        let binding = adapter.bindings.first().ok_or_else(|| {
            AdapterError::Invalid(
                "attach one GPIO runtime device before loading the adapter".to_owned(),
            )
        })?;
        let mut command = if privileged {
            self.helpers.elevated_command(&executable)?
        } else {
            Command::new(&executable)
        };
        command
            .arg("--name")
            .arg(Self::chip_name(adapter))
            .arg("--label")
            .arg(&adapter.name)
            .arg("--lines")
            .arg(line_count.to_string())
            .arg("--configfs-root")
            .arg(&self.configfs_root)
            .arg("--device-id")
            .arg(&binding.device_id)
            .arg("--socket")
            .arg(&self.socket_path);
        for line_name in &binding.line_names {
            command.arg("--line-name").arg(line_name);
        }
        let spec = HelperSpec {
            adapter_id: &adapter.id,
            label: "GPIO simulator helper",
            device_id: &binding.device_id,
            privileged,
        };
        let (pid, device_path) = self.helpers.spawn_with_path(&spec, command)?;
        if !device_path.starts_with("/dev/gpiochip") {
            let (status, stderr) = self.helpers.abandon(&adapter.id, pid);
            let status = status.map_or_else(String::new, |status| format!(" ({status})"));
            let separator = if stderr.is_empty() { "" } else { ": " };
            return Err(AdapterError::Process(format!(
                "GPIO simulator did not create a gpiochip device{status}{separator}{stderr}"
            )));
        }
        self.helpers
            .mark_running(&adapter.id, pid, Some(device_path));
        Ok(vec![pid])
    }

    fn detach_endpoint(
        &self,
        _adapter: &AdapterSnapshot,
        _binding: &AdapterBinding,
    ) -> Result<u32, AdapterError> {
        Err(AdapterError::Invalid(
            "unload the GPIO adapter before detaching its runtime device".to_owned(),
        ))
    }

    fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.helpers.stop(&adapter.id, None).map(drop)
    }

    fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
        self.unload(adapter)
    }
}

pub struct AdapterManager {
    adapters: Mutex<HashMap<String, AdapterSnapshot>>,
    driver: Arc<dyn AdapterDriver>,
    state_path: Option<PathBuf>,
    /// Locked after `adapters` where both are needed.
    load_on_startup: Mutex<HashSet<String>>,
    /// Held from the snapshot to the rename, so the newest state is written last.
    /// Locked before the other two.
    persist_lock: Mutex<()>,
    shutting_down: AtomicBool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PersistedAdapterTopology {
    version: u32,
    adapters: Vec<PersistedAdapter>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PersistedAdapter {
    id: String,
    name: String,
    bus_type: String,
    bus_number: u16,
    line_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_frequency_hz: Option<u32>,
    load_on_startup: bool,
    bindings: Vec<PersistedBinding>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PersistedBinding {
    device_id: String,
    endpoint: u16,
    line_names: Vec<String>,
}

impl AdapterManager {
    #[must_use]
    pub fn new(driver: Arc<dyn AdapterDriver>) -> Self {
        let mut adapter = AdapterSnapshot::spi("spi0".to_owned(), "SPI 0".to_owned(), 0, None);
        adapter.readiness = driver.readiness_for(&adapter);
        Self {
            adapters: Mutex::new(HashMap::from([(adapter.id.clone(), adapter)])),
            driver,
            state_path: None,
            load_on_startup: Mutex::new(HashSet::new()),
            persist_lock: Mutex::new(()),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// Creates the system adapter manager and restores its persisted topology.
    ///
    /// # Errors
    /// Returns an error when the topology store cannot be read or validated.
    pub fn system(config: &ServerConfig) -> Result<Self, AdapterError> {
        let driver: Arc<dyn AdapterDriver> = Arc::new(SystemAdapterDriver::from_config(config));
        let state_path = adapter_state_path()?;
        Self::persistent(driver, state_path)
    }

    #[must_use]
    pub fn system_ephemeral(config: &ServerConfig) -> Self {
        Self::new(Arc::new(SystemAdapterDriver::from_config(config)))
    }

    #[allow(clippy::too_many_lines)]
    fn persistent(
        driver: Arc<dyn AdapterDriver>,
        state_path: PathBuf,
    ) -> Result<Self, AdapterError> {
        let Some(topology) = read_topology(&state_path)? else {
            let mut manager = Self::new(driver);
            manager.state_path = Some(state_path);
            return Ok(manager);
        };
        if topology.version != 1 {
            return Err(AdapterError::Persistence(format!(
                "adapter topology '{}' uses unsupported version {}",
                state_path.display(),
                topology.version
            )));
        }
        let mut adapters = HashMap::new();
        let mut load_on_startup = HashSet::new();
        let mut assigned_buses = HashSet::new();
        let mut assigned_devices = HashSet::new();
        for persisted in topology.adapters {
            if !valid_id(&persisted.id) {
                return Err(AdapterError::Persistence(format!(
                    "persisted adapter id '{}' is invalid",
                    persisted.id
                )));
            }
            if matches!(
                persisted.bus_type.as_str(),
                "spi" | "i2c" | "uart" | "ethernet"
            ) && !assigned_buses.insert((persisted.bus_type.clone(), persisted.bus_number))
            {
                return Err(AdapterError::Persistence(format!(
                    "persisted {} bus number {} is assigned more than once",
                    persisted.bus_type.to_uppercase(),
                    persisted.bus_number
                )));
            }
            let mut adapter = match persisted.bus_type.as_str() {
                "spi" => AdapterSnapshot::spi(
                    persisted.id.clone(),
                    persisted.name,
                    persisted.bus_number,
                    persisted.max_frequency_hz,
                ),
                "i2c" => AdapterSnapshot::i2c(
                    persisted.id.clone(),
                    persisted.name,
                    persisted.bus_number,
                    persisted.max_frequency_hz,
                ),
                "gpio" => AdapterSnapshot::gpio(
                    persisted.id.clone(),
                    persisted.name,
                    persisted.line_count.filter(|count| (1..=1024).contains(count)).ok_or_else(|| {
                        AdapterError::Persistence(format!(
                            "persisted GPIO adapter '{}' must have a line_count between 1 and 1024",
                            persisted.id
                        ))
                    })?,
                ),
                "uart" => AdapterSnapshot::uart(
                    persisted.id.clone(),
                    persisted.name,
                    persisted.bus_number,
                ),
                "ethernet" => AdapterSnapshot::ethernet(
                    persisted.id.clone(), persisted.name, persisted.bus_number,
                ),
                bus => {
                    return Err(AdapterError::Persistence(format!(
                        "persisted adapter '{}' uses unsupported bus '{bus}'",
                        persisted.id
                    )));
                }
            };
            let mut assigned_endpoints = HashSet::new();
            for binding in &persisted.bindings {
                if binding.device_id.is_empty() {
                    return Err(AdapterError::Persistence(format!(
                        "persisted adapter '{}' has a binding with an empty device ID",
                        persisted.id
                    )));
                }
                if !assigned_devices.insert(binding.device_id.clone()) {
                    return Err(AdapterError::Persistence(format!(
                        "persisted device '{}' is attached more than once",
                        binding.device_id
                    )));
                }
                if !assigned_endpoints.insert(binding.endpoint) {
                    return Err(AdapterError::Persistence(format!(
                        "persisted adapter '{}' assigns endpoint {:#x} more than once",
                        persisted.id, binding.endpoint
                    )));
                }
                if persisted.bus_type == "i2c" && binding.endpoint > 0x3ff {
                    return Err(AdapterError::Persistence(format!(
                        "persisted I2C adapter '{}' has invalid address {:#x}",
                        persisted.id, binding.endpoint
                    )));
                }
                if persisted.bus_type == "gpio"
                    && (binding.endpoint != 0
                        || Some(binding.line_names.len()) != persisted.line_count.map(usize::from))
                {
                    return Err(AdapterError::Persistence(format!(
                        "persisted GPIO binding for '{}' does not match its line count",
                        persisted.id
                    )));
                }
            }
            if persisted.bus_type == "gpio" && persisted.bindings.len() > 1 {
                return Err(AdapterError::Persistence(format!(
                    "persisted GPIO adapter '{}' has more than one device binding",
                    persisted.id
                )));
            }
            if matches!(persisted.bus_type.as_str(), "uart" | "ethernet")
                && (persisted.bindings.len() > 1
                    || persisted
                        .bindings
                        .iter()
                        .any(|binding| binding.endpoint != 0))
            {
                return Err(AdapterError::Persistence(format!(
                    "persisted UART/Ethernet adapter '{}' must have at most one binding at endpoint zero",
                    persisted.id
                )));
            }
            adapter.bindings = persisted
                .bindings
                .into_iter()
                .map(|binding| AdapterBinding {
                    device_path: unloaded_device_path(&adapter, binding.endpoint),
                    device_id: binding.device_id,
                    endpoint: binding.endpoint,
                    line_names: binding.line_names,
                })
                .collect();
            adapter.bindings.sort_by_key(|binding| binding.endpoint);
            adapter.readiness = driver.readiness_for(&adapter);
            if persisted.load_on_startup {
                load_on_startup.insert(adapter.id.clone());
            }
            if adapters.insert(adapter.id.clone(), adapter).is_some() {
                return Err(AdapterError::Persistence(
                    "persisted adapter topology contains duplicate IDs".to_owned(),
                ));
            }
        }
        Ok(Self {
            adapters: Mutex::new(adapters),
            driver,
            state_path: Some(state_path),
            load_on_startup: Mutex::new(load_on_startup),
            persist_lock: Mutex::new(()),
            shutting_down: AtomicBool::new(false),
        })
    }

    fn persist(&self) -> Result<(), AdapterError> {
        let Some(state_path) = self.state_path.as_ref() else {
            return Ok(());
        };
        let _writer = self
            .persist_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (mut adapters, load_on_startup) = {
            let adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let load_on_startup = self.load_on_startup.lock().map_err(|_| {
                AdapterError::Process("adapter restore lock is poisoned".to_owned())
            })?;
            let snapshots = adapters.values().cloned().collect::<Vec<_>>();
            (snapshots, load_on_startup.clone())
        };
        adapters.sort_by(|left, right| left.id.cmp(&right.id));
        let topology = PersistedAdapterTopology {
            version: 1,
            adapters: adapters
                .into_iter()
                .map(|adapter| PersistedAdapter {
                    load_on_startup: load_on_startup.contains(&adapter.id),
                    id: adapter.id,
                    name: adapter.name,
                    bus_type: adapter.bus_type,
                    bus_number: adapter.bus_number,
                    line_count: adapter.line_count,
                    max_frequency_hz: adapter.max_frequency_hz,
                    bindings: adapter
                        .bindings
                        .into_iter()
                        .map(|binding| PersistedBinding {
                            device_id: binding.device_id,
                            endpoint: binding.endpoint,
                            line_names: binding.line_names,
                        })
                        .collect(),
                })
                .collect(),
        };
        write_topology(state_path, &topology)
    }

    fn set_load_on_startup(&self, adapter_id: &str, load: bool) -> Result<(), AdapterError> {
        let mut adapters = self
            .load_on_startup
            .lock()
            .map_err(|_| AdapterError::Process("adapter restore lock is poisoned".to_owned()))?;
        if load {
            adapters.insert(adapter_id.to_owned());
        } else {
            adapters.remove(adapter_id);
        }
        Ok(())
    }

    /// Only an adapter whose restore has not begun is unloaded and marked at the
    /// same time. Callers hold the adapter lock.
    fn waits_for_restore(&self, adapter: &AdapterSnapshot) -> bool {
        adapter.state == AdapterState::Unloaded
            && self
                .load_on_startup
                .lock()
                .is_ok_and(|adapters| adapters.contains(&adapter.id))
    }

    /// The adapter as clients see it. Callers hold the adapter lock.
    fn snapshot(&self, adapter: &AdapterSnapshot) -> AdapterSnapshot {
        AdapterSnapshot {
            restore_pending: self.waits_for_restore(adapter),
            ..adapter.clone()
        }
    }

    /// Reloads adapters that were loaded when the previous server stopped.
    ///
    /// Requests are served meanwhile. An adapter that a request loaded, failed to
    /// load or unloaded before its turn is left as it is and not returned.
    pub fn restore_loaded(&self) -> Vec<(String, Result<AdapterSnapshot, AdapterError>)> {
        let adapter_ids = self.load_on_startup.lock().map_or_else(
            |_| Vec::new(),
            |adapters| {
                let mut adapters = adapters.iter().cloned().collect::<Vec<_>>();
                adapters.sort();
                adapters
            },
        );
        adapter_ids
            .into_iter()
            .take_while(|_| !self.shutting_down.load(Ordering::SeqCst))
            .filter_map(|adapter_id| {
                let result = self.load_unless_changed(&adapter_id, true).transpose()?;
                Some((adapter_id, result))
            })
            .collect()
    }

    /// Stops every adapter helper before the server exits.
    ///
    /// The persisted topology does not change, so the next server start loads
    /// the same adapters again. Blocks for a bounded time.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.driver.shutdown();
    }

    /// Marks a loaded adapter as failed when one of its helpers has ended.
    ///
    /// Callers hold the adapter lock, so this never sees a load or unload that
    /// is still in progress.
    fn refresh(&self, adapter: &mut AdapterSnapshot) {
        if adapter.state != AdapterState::Loaded {
            return;
        }
        let Some(failure) = self.driver.helper_failure(adapter) else {
            return;
        };
        tracing::warn!(adapter_id = %adapter.id, error = %failure.message, "adapter helper ended");
        adapter.state = AdapterState::Error;
        adapter.error = Some(failure.message);
        adapter.daemon_pids = failure.running_pids;
        clear_device_paths(adapter);
    }

    /// Returns deterministic adapter snapshots with current driver readiness.
    ///
    /// An adapter whose helper ended by itself is reported in the error state.
    ///
    /// # Errors
    /// Returns an error when adapter state cannot be locked.
    pub fn list(&self) -> Result<Vec<AdapterSnapshot>, AdapterError> {
        let mut snapshots = self
            .adapters
            .lock()
            .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?
            .values_mut()
            .map(|adapter| {
                self.refresh(adapter);
                self.snapshot(adapter)
            })
            .collect::<Vec<_>>();
        for adapter in &mut snapshots {
            adapter.readiness = self.driver.readiness_for(adapter);
            if adapter.state == AdapterState::Loaded {
                adapter.device_path = self.driver.loaded_device_path(adapter);
            }
        }
        snapshots.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(snapshots)
    }

    /// Creates an unloaded logical SPI adapter.
    ///
    /// # Errors
    /// Returns an error for invalid IDs or duplicate bus assignments.
    pub fn create_spi(
        &self,
        id: String,
        name: String,
        bus_number: u16,
        max_frequency_hz: Option<u32>,
    ) -> Result<AdapterSnapshot, AdapterError> {
        if !valid_id(&id) {
            return Err(AdapterError::Invalid(
                "adapter id must contain 1-64 letters, numbers, '.', '_' or '-' and start with a letter or number".to_owned(),
            ));
        }
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.contains_key(&id) {
                return Err(AdapterError::Duplicate(format!(
                    "adapter '{id}' already exists"
                )));
            }
            if adapters
                .values()
                .any(|adapter| adapter.bus_type == "spi" && adapter.bus_number == bus_number)
            {
                return Err(AdapterError::Conflict(format!(
                    "SPI bus number {bus_number} is already assigned"
                )));
            }
            if max_frequency_hz == Some(0) {
                return Err(AdapterError::Invalid(
                    "SPI maximum frequency must be greater than zero".to_owned(),
                ));
            }
            let mut adapter = AdapterSnapshot::spi(id.clone(), name, bus_number, max_frequency_hz);
            adapter.readiness = self.driver.readiness_for(&adapter);
            adapters.insert(id, adapter.clone());
            adapter
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Creates an unloaded logical GPIO controller backed by kernel gpio-sim.
    ///
    /// # Errors
    /// Returns an error for invalid IDs, duplicate adapters, or invalid line counts.
    pub fn create_gpio(
        &self,
        id: String,
        name: String,
        line_count: u16,
    ) -> Result<AdapterSnapshot, AdapterError> {
        if !valid_id(&id) {
            return Err(AdapterError::Invalid(
                "adapter id must contain 1-64 letters, numbers, '.', '_' or '-' and start with a letter or number".to_owned(),
            ));
        }
        if line_count == 0 || line_count > 1024 {
            return Err(AdapterError::Invalid(
                "GPIO line count must be between 1 and 1024".to_owned(),
            ));
        }
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.contains_key(&id) {
                return Err(AdapterError::Duplicate(format!(
                    "adapter '{id}' already exists"
                )));
            }
            let mut adapter = AdapterSnapshot::gpio(id.clone(), name, line_count);
            adapter.readiness = self.driver.readiness_for(&adapter);
            adapters.insert(id, adapter.clone());
            adapter
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Creates an unloaded logical Linux I2C controller.
    ///
    /// # Errors
    /// Returns an error for invalid IDs or duplicate I2C bus assignments.
    pub fn create_i2c(
        &self,
        id: String,
        name: String,
        bus_number: u16,
        max_frequency_hz: Option<u32>,
    ) -> Result<AdapterSnapshot, AdapterError> {
        if !valid_id(&id) {
            return Err(AdapterError::Invalid(
                "adapter id must contain 1-64 letters, numbers, '.', '_' or '-' and start with a letter or number".to_owned(),
            ));
        }
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.contains_key(&id) {
                return Err(AdapterError::Duplicate(format!(
                    "adapter '{id}' already exists"
                )));
            }
            if adapters
                .values()
                .any(|adapter| adapter.bus_type == "i2c" && adapter.bus_number == bus_number)
            {
                return Err(AdapterError::Conflict(format!(
                    "I2C bus number {bus_number} is already assigned"
                )));
            }
            if max_frequency_hz == Some(0) {
                return Err(AdapterError::Invalid(
                    "I2C maximum frequency must be greater than zero".to_owned(),
                ));
            }
            let mut adapter = AdapterSnapshot::i2c(id.clone(), name, bus_number, max_frequency_hz);
            adapter.readiness = self.driver.readiness_for(&adapter);
            adapters.insert(id, adapter.clone());
            adapter
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Creates an unloaded logical UART port backed by a pseudoterminal.
    ///
    /// # Errors
    /// Returns an error for invalid IDs or duplicate UART port assignments.
    pub fn create_uart(
        &self,
        id: String,
        name: String,
        port_number: u16,
    ) -> Result<AdapterSnapshot, AdapterError> {
        if !valid_id(&id) {
            return Err(AdapterError::Invalid(
                "adapter id must contain 1-64 letters, numbers, '.', '_' or '-' and start with a letter or number".to_owned(),
            ));
        }
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.contains_key(&id) {
                return Err(AdapterError::Duplicate(format!(
                    "adapter '{id}' already exists"
                )));
            }
            if adapters
                .values()
                .any(|adapter| adapter.bus_type == "uart" && adapter.bus_number == port_number)
            {
                return Err(AdapterError::Conflict(format!(
                    "UART port number {port_number} is already assigned"
                )));
            }
            let mut adapter = AdapterSnapshot::uart(id.clone(), name, port_number);
            adapter.readiness = self.driver.readiness_for(&adapter);
            adapters.insert(id, adapter.clone());
            adapter
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Creates an Ethernet TAP adapter that binds one virtual host.
    ///
    /// # Errors
    /// Returns an error when the id is invalid, the bus number is above 9999,
    /// the id or TAP interface is already assigned, or the adapter list cannot
    /// be persisted.
    pub fn create_ethernet(
        &self,
        id: String,
        name: String,
        bus_number: u16,
    ) -> Result<AdapterSnapshot, AdapterError> {
        if !valid_id(&id) {
            return Err(AdapterError::Invalid(
                "invalid Ethernet adapter id".to_owned(),
            ));
        }
        if bus_number > 9999 {
            return Err(AdapterError::Invalid(
                "Ethernet bus number must be 0..9999".to_owned(),
            ));
        }
        let snapshot = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.contains_key(&id) {
                return Err(AdapterError::Duplicate(format!(
                    "adapter '{id}' already exists"
                )));
            }
            if adapters
                .values()
                .any(|item| item.bus_type == "ethernet" && item.bus_number == bus_number)
            {
                return Err(AdapterError::Conflict(format!(
                    "Ethernet TAP vds{bus_number} is already assigned"
                )));
            }
            let mut snapshot = AdapterSnapshot::ethernet(id.clone(), name, bus_number);
            snapshot.readiness = self.driver.readiness_for(&snapshot);
            adapters.insert(id, snapshot.clone());
            snapshot
        };
        self.persist()?;
        Ok(snapshot)
    }

    /// Attaches one runtime device to a unique adapter endpoint.
    ///
    /// # Errors
    /// Returns an error when the device/endpoint is already assigned or topology is transitioning.
    pub fn attach(
        &self,
        adapter_id: &str,
        device_id: String,
        endpoint: u16,
    ) -> Result<AdapterSnapshot, AdapterError> {
        self.attach_with_line_names(adapter_id, device_id, endpoint, Vec::new())
    }

    /// Attaches one declarative GPIO bank and its line metadata.
    ///
    /// # Errors
    /// Returns an error when the GPIO width differs from the adapter.
    pub fn attach_gpio(
        &self,
        adapter_id: &str,
        device_id: String,
        line_names: Vec<String>,
    ) -> Result<AdapterSnapshot, AdapterError> {
        let expected = self
            .adapters
            .lock()
            .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?
            .get(adapter_id)
            .ok_or_else(|| AdapterError::NotFound(format!("adapter '{adapter_id}' was not found")))?
            .line_count;
        if expected != u16::try_from(line_names.len()).ok() {
            return Err(AdapterError::Invalid(format!(
                "GPIO adapter expects {} lines but device '{}' declares {}",
                expected.unwrap_or(0),
                device_id,
                line_names.len()
            )));
        }
        self.attach_with_line_names(adapter_id, device_id, 0, line_names)
    }

    fn attach_with_line_names(
        &self,
        adapter_id: &str,
        device_id: String,
        endpoint: u16,
        line_names: Vec<String>,
    ) -> Result<AdapterSnapshot, AdapterError> {
        let (snapshot, binding) = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            if adapters.values().any(|adapter| {
                adapter
                    .bindings
                    .iter()
                    .any(|binding| binding.device_id == device_id)
            }) {
                return Err(AdapterError::Conflict(format!(
                    "device '{device_id}' is already attached to an adapter"
                )));
            }
            let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            self.refresh(adapter);
            validate_new_binding(adapter, endpoint)?;
            (
                adapter.clone(),
                AdapterBinding {
                    device_id,
                    endpoint,
                    device_path: unloaded_device_path(adapter, endpoint),
                    line_names,
                },
            )
        };
        let pid = if snapshot.state == AdapterState::Loaded {
            Some(self.driver.attach_endpoint(&snapshot, &binding)?)
        } else {
            None
        };
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            let position = adapter
                .bindings
                .partition_point(|existing| existing.endpoint < binding.endpoint);
            adapter.bindings.insert(position, binding);
            if let Some(pid) = pid {
                // Another endpoint may have ended meanwhile, so fewer PIDs than bindings.
                let position = position.min(adapter.daemon_pids.len());
                adapter.daemon_pids.insert(position, pid);
            }
            if adapter.state != AdapterState::Error {
                adapter.error = None;
            }
            self.snapshot(adapter)
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Detaches a runtime device and hot-stops its endpoint when loaded.
    ///
    /// # Errors
    /// Returns an error when the adapter/binding is absent or topology is transitioning.
    pub fn detach(
        &self,
        adapter_id: &str,
        device_id: &str,
    ) -> Result<AdapterSnapshot, AdapterError> {
        let (snapshot, binding) = {
            let adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let adapter = adapters.get(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            require_stable_topology(adapter)?;
            if adapter.bus_type == "i2c" && adapter.state == AdapterState::Loaded {
                return Err(AdapterError::Conflict(
                    "unload the I2C adapter before changing address bindings".to_owned(),
                ));
            }
            if adapter.bus_type == "gpio" && adapter.state == AdapterState::Loaded {
                return Err(AdapterError::Conflict(
                    "unload the GPIO adapter before changing its runtime binding".to_owned(),
                ));
            }
            if matches!(adapter.bus_type.as_str(), "uart" | "ethernet")
                && adapter.state == AdapterState::Loaded
            {
                return Err(AdapterError::Conflict(
                    "unload the UART or Ethernet adapter before changing its runtime binding"
                        .to_owned(),
                ));
            }
            let binding = adapter
                .bindings
                .iter()
                .find(|binding| binding.device_id == device_id)
                .cloned()
                .ok_or_else(|| {
                    AdapterError::NotFound(format!(
                        "device '{device_id}' is not attached to adapter '{adapter_id}'"
                    ))
                })?;
            (adapter.clone(), binding)
        };
        let stopped_pid = if snapshot.state == AdapterState::Loaded {
            Some(self.driver.detach_endpoint(&snapshot, &binding)?)
        } else {
            None
        };
        let adapter = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            adapter
                .bindings
                .retain(|existing| existing.device_id != device_id);
            if let Some(pid) = stopped_pid {
                adapter.daemon_pids.retain(|existing| *existing != pid);
            }
            if adapter.bindings.is_empty() && adapter.state == AdapterState::Loaded {
                adapter.state = AdapterState::Unloaded;
            }
            if adapter.state != AdapterState::Error {
                adapter.error = None;
            }
            if adapter.bindings.is_empty() {
                self.set_load_on_startup(adapter_id, false)?;
            }
            self.snapshot(adapter)
        };
        self.persist()?;
        Ok(adapter)
    }

    /// Loads all configured endpoints through the adapter driver.
    ///
    /// A failed adapter can be loaded again without unloading it first.
    ///
    /// # Errors
    /// Returns an error when no devices are attached or driver startup fails.
    pub fn load(&self, adapter_id: &str) -> Result<AdapterSnapshot, AdapterError> {
        self.load_unless_changed(adapter_id, false)?
            .ok_or_else(|| AdapterError::Process(format!("adapter '{adapter_id}' was not loaded")))
    }

    /// Loads an adapter. With `restoring`, returns `None` when the adapter no
    /// longer waits for its restore.
    fn load_unless_changed(
        &self,
        adapter_id: &str,
        restoring: bool,
    ) -> Result<Option<AdapterSnapshot>, AdapterError> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(Helpers::shutdown_error());
        }
        let (snapshot, failed_before) = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            if restoring && !self.waits_for_restore(adapter) {
                return Ok(None);
            }
            self.refresh(adapter);
            let failed_before = adapter.state == AdapterState::Error;
            if !failed_before {
                require_unloaded(adapter)?;
            }
            if adapter.bus_type != "gpio" && adapter.bindings.is_empty() {
                // Its turn has passed, so it does not wait any more.
                if restoring {
                    self.set_load_on_startup(adapter_id, false)?;
                }
                return Err(AdapterError::Conflict(
                    "attach at least one device before loading the adapter".to_owned(),
                ));
            }
            self.set_load_on_startup(adapter_id, true)?;
            adapter.state = AdapterState::Loading;
            adapter.error = None;
            (adapter.clone(), failed_before)
        };
        let discarded = if failed_before {
            self.driver.discard_failed(&snapshot)
        } else {
            Ok(())
        };
        let result = match discarded.and_then(|()| self.driver.load(&snapshot)) {
            Ok(pids) => self.finish_load(adapter_id, AdapterState::Loaded, pids, None),
            Err(error) => {
                let _ = self.finish_load(
                    adapter_id,
                    AdapterState::Error,
                    self.driver.running_pids(&snapshot),
                    Some(error.to_string()),
                );
                Err(error)
            }
        };
        match (result, self.persist()) {
            (Ok(adapter), Ok(())) => Ok(Some(adapter)),
            (Ok(_), Err(error)) | (Err(error), _) => Err(error),
        }
    }

    fn finish_load(
        &self,
        adapter_id: &str,
        state: AdapterState,
        pids: Vec<u32>,
        error: Option<String>,
    ) -> Result<AdapterSnapshot, AdapterError> {
        let mut adapters = self
            .adapters
            .lock()
            .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
        let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
            AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
        })?;
        adapter.state = state;
        adapter.daemon_pids = pids;
        adapter.error = error;
        adapter.readiness = self.driver.readiness_for(adapter);
        clear_device_paths(adapter);
        if state == AdapterState::Loaded {
            adapter.device_path = self.driver.loaded_device_path(adapter);
        }
        if matches!(adapter.bus_type.as_str(), "gpio" | "uart" | "ethernet")
            && let (Some(binding), Some(device_path)) =
                (adapter.bindings.first_mut(), adapter.device_path.as_ref())
        {
            binding.device_path.clone_from(device_path);
        }
        Ok(adapter.clone())
    }

    /// Unloads all endpoint processes managed by an adapter. An adapter that still
    /// waits for its restore at startup is not loaded any more.
    ///
    /// # Errors
    /// Returns an error when the adapter is not loaded or process shutdown fails.
    pub fn unload(&self, adapter_id: &str) -> Result<AdapterSnapshot, AdapterError> {
        let (snapshot, restore_cancelled) = {
            let mut adapters = self
                .adapters
                .lock()
                .map_err(|_| AdapterError::Process("adapter state lock is poisoned".to_owned()))?;
            let adapter = adapters.get_mut(adapter_id).ok_or_else(|| {
                AdapterError::NotFound(format!("adapter '{adapter_id}' was not found"))
            })?;
            let restore_cancelled = self.waits_for_restore(adapter);
            if restore_cancelled {
                self.set_load_on_startup(adapter_id, false)?;
            } else if matches!(adapter.state, AdapterState::Loaded | AdapterState::Error) {
                adapter.state = AdapterState::Unloading;
            } else {
                return Err(AdapterError::Conflict(format!(
                    "adapter '{adapter_id}' is not loaded"
                )));
            }
            (adapter.clone(), restore_cancelled)
        };
        if restore_cancelled {
            self.persist()?;
            return Ok(snapshot);
        }
        let result = match self.driver.unload(&snapshot) {
            Ok(()) => {
                self.set_load_on_startup(adapter_id, false)?;
                self.finish_load(adapter_id, AdapterState::Unloaded, Vec::new(), None)
            }
            Err(error) => {
                let mut adapters = self.adapters.lock().map_err(|_| {
                    AdapterError::Process("adapter state lock is poisoned".to_owned())
                })?;
                if let Some(adapter) = adapters.get_mut(adapter_id) {
                    adapter.state = AdapterState::Error;
                    adapter.error = Some(error.to_string());
                    adapter.daemon_pids = self.driver.running_pids(adapter);
                }
                Err(error)
            }
        };
        match (result, self.persist()) {
            (Ok(adapter), Ok(())) => Ok(adapter),
            (Ok(_), Err(error)) | (Err(error), _) => Err(error),
        }
    }
}

/// Device path of a binding while its adapter is not loaded.
fn unloaded_device_path(adapter: &AdapterSnapshot, endpoint: u16) -> String {
    match adapter.bus_type.as_str() {
        "gpio" => "/dev/gpiochipX".to_owned(),
        "i2c" => format!("/dev/i2c-{}", adapter.bus_number),
        "uart" => "/dev/pts/X".to_owned(),
        "ethernet" => format!("vds{}", adapter.bus_number),
        _ => format!("/dev/spidev{}.{endpoint}", adapter.bus_number),
    }
}

fn clear_device_paths(adapter: &mut AdapterSnapshot) {
    adapter.device_path = None;
    for index in 0..adapter.bindings.len() {
        let endpoint = adapter.bindings[index].endpoint;
        adapter.bindings[index].device_path = unloaded_device_path(adapter, endpoint);
    }
}

fn adapter_state_path() -> Result<PathBuf, AdapterError> {
    if let Some(path) = std::env::var_os("VDS4E_ADAPTER_STATE") {
        return Ok(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME").ok_or_else(|| {
        AdapterError::Persistence(
            "HOME is not set and VDS4E_ADAPTER_STATE was not provided".to_owned(),
        )
    })?;
    Ok(PathBuf::from(home).join(".vds4e/adapters.json"))
}

fn read_topology(path: &Path) -> Result<Option<PersistedAdapterTopology>, AdapterError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AdapterError::Persistence(format!(
                "failed to read adapter topology '{}': {error}",
                path.display()
            )));
        }
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        AdapterError::Persistence(format!(
            "failed to parse adapter topology '{}': {error}",
            path.display()
        ))
    })
}

fn write_topology(path: &Path, topology: &PersistedAdapterTopology) -> Result<(), AdapterError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            AdapterError::Persistence(format!(
                "failed to create adapter topology directory '{}': {error}",
                parent.display()
            ))
        })?;
    }
    let mut bytes = serde_json::to_vec_pretty(topology).map_err(|error| {
        AdapterError::Persistence(format!("failed to serialize adapter topology: {error}"))
    })?;
    bytes.push(b'\n');
    let temporary = path.with_extension(format!(
        "json.{}.{}.tmp",
        std::process::id(),
        STATE_WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporary, bytes).map_err(|error| {
        AdapterError::Persistence(format!(
            "failed to write adapter topology staging file '{}': {error}",
            temporary.display()
        ))
    })?;
    fs::rename(&temporary, path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        AdapterError::Persistence(format!(
            "failed to replace adapter topology '{}': {error}",
            path.display()
        ))
    })
}

fn require_unloaded(adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
    if adapter.state != AdapterState::Unloaded {
        return Err(AdapterError::Conflict(format!(
            "adapter '{}' must be unloaded before changing topology",
            adapter.id
        )));
    }
    Ok(())
}

fn require_stable_topology(adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
    if !matches!(adapter.state, AdapterState::Unloaded | AdapterState::Loaded) {
        return Err(AdapterError::Conflict(format!(
            "adapter '{}' cannot change topology while it is {}",
            adapter.id,
            if adapter.state == AdapterState::Error {
                "failed; unload it first"
            } else {
                "transitioning"
            }
        )));
    }
    Ok(())
}

fn validate_new_binding(adapter: &AdapterSnapshot, endpoint: u16) -> Result<(), AdapterError> {
    require_stable_topology(adapter)?;
    if adapter.state == AdapterState::Loaded {
        let message = match adapter.bus_type.as_str() {
            "i2c" => Some("unload the I2C adapter before changing address bindings"),
            "gpio" => Some("unload the GPIO adapter before changing its runtime binding"),
            "uart" => Some("unload the UART adapter before changing its runtime binding"),
            "ethernet" => Some("unload the Ethernet TAP adapter before changing its binding"),
            _ => None,
        };
        if let Some(message) = message {
            return Err(AdapterError::Conflict(message.to_owned()));
        }
    }
    if adapter
        .bindings
        .iter()
        .any(|binding| binding.endpoint == endpoint)
    {
        let endpoint_name = if adapter.bus_type == "i2c" {
            "I2C address"
        } else {
            "chip-select"
        };
        return Err(AdapterError::Conflict(format!(
            "{endpoint_name} {endpoint:#x} is already occupied"
        )));
    }
    if adapter.bus_type == "i2c" && endpoint > 0x3ff {
        return Err(AdapterError::Invalid(
            "I2C addresses must be between 0x00 and 0x3ff".to_owned(),
        ));
    }
    if adapter.bus_type == "gpio" && !adapter.bindings.is_empty() {
        return Err(AdapterError::Conflict(
            "a GPIO adapter can bind exactly one GPIO bank device".to_owned(),
        ));
    }
    if matches!(adapter.bus_type.as_str(), "uart" | "ethernet")
        && (endpoint != 0 || !adapter.bindings.is_empty())
    {
        return Err(AdapterError::Conflict(
            "UART and Ethernet adapters bind one device at endpoint zero".to_owned(),
        ));
    }
    Ok(())
}

fn valid_id(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    value.len() <= 64
        && first.is_ascii_alphanumeric()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64 as TestAtomicU64, Ordering as TestOrdering};

    use super::*;

    static NEXT_STATE_FILE: TestAtomicU64 = TestAtomicU64::new(0);

    fn temporary_state_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "vds4e-adapters-{}-{}.json",
            std::process::id(),
            NEXT_STATE_FILE.fetch_add(1, TestOrdering::Relaxed)
        ))
    }

    struct FakeDriver;

    impl AdapterDriver for FakeDriver {
        fn readiness(&self) -> DriverReadiness {
            DriverReadiness::Ready
        }

        fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
            if adapter.bus_type == "gpio" {
                Ok(vec![2000])
            } else if adapter.bus_type == "i2c" {
                Ok(vec![3000])
            } else {
                Ok((1000_u32..)
                    .zip(adapter.bindings.iter())
                    .map(|(pid, _)| pid)
                    .collect())
            }
        }

        fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
            match adapter.bus_type.as_str() {
                "gpio" => Some("/dev/gpiochip7".to_owned()),
                "i2c" => Some(format!("/dev/i2c-{}", adapter.bus_number)),
                "uart" => Some("/dev/pts/7".to_owned()),
                _ => None,
            }
        }

        fn attach_endpoint(
            &self,
            _adapter: &AdapterSnapshot,
            _binding: &AdapterBinding,
        ) -> Result<u32, AdapterError> {
            Ok(1002)
        }

        fn detach_endpoint(
            &self,
            adapter: &AdapterSnapshot,
            binding: &AdapterBinding,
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

    #[test]
    fn tap_startup_errors_name_the_real_cause() {
        for denied in ["", "TUNSETIFF: Operation not permitted"] {
            assert!(matches!(
                tap_startup_error(denied),
                AdapterError::AuthorizationRequired(_)
            ));
        }
        let error = tap_startup_error("could not connect to VDS4E Unix socket");
        assert!(
            matches!(&error, AdapterError::Process(message) if message.contains("Unix socket"))
        );
    }

    #[test]
    fn i2c_never_takes_over_an_existing_device_node() {
        let mut adapter = AdapterSnapshot::spi("i2c0".to_owned(), "I2C 0".to_owned(), 0, None);
        // Any path that exists on the test host stands in for a host I2C bus.
        let error = refuse_existing_node("/dev/null").expect_err("node exists");
        assert!(matches!(error, AdapterError::Conflict(_)));
        adapter.bus_number = u16::MAX;
        assert!(refuse_existing_node(&SystemI2cCuseDriver::bus_path(&adapter)).is_ok());
    }

    #[test]
    fn i2c_waits_for_the_node_of_a_stopped_server() {
        let node = std::env::temp_dir().join(format!("vds4e-old-node-{}", std::process::id()));
        std::fs::write(&node, "").unwrap();
        let stopping = node.clone();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            std::fs::remove_file(stopping).unwrap();
        });

        assert!(refuse_existing_node(node.to_str().unwrap()).is_ok());
        helper.join().unwrap();
    }

    fn start(helpers: &Helpers, adapter_id: &str, script: &str, privileged: bool) -> u32 {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(script);
        let spec = HelperSpec {
            adapter_id,
            label: "test helper",
            device_id: "device-0",
            privileged,
        };
        let (pid, _) = helpers.spawn(&spec, command).expect("helper starts");
        pid
    }

    /// Starts a helper and waits until its shell has run the setup commands.
    fn start_running(helpers: &Helpers, adapter_id: &str, setup: &str) -> u32 {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("{setup}; echo ready; while :; do sleep 0.05; done"));
        let spec = HelperSpec {
            adapter_id,
            label: "test helper",
            device_id: "device-0",
            privileged: false,
        };
        let (pid, line) = helpers.spawn_with_path(&spec, command).expect("starts");
        assert_eq!(line, "ready");
        helpers.mark_running(adapter_id, pid, None);
        pid
    }

    fn wait_for_exit(helpers: &Helpers, adapter_id: &str, pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !helpers.has_exited(adapter_id, pid) {
            assert!(Instant::now() < deadline, "helper {pid} still runs");
            thread::sleep(HELPER_POLL_INTERVAL);
        }
    }

    fn exit_code(helpers: &Helpers, adapter_id: &str) -> Option<i32> {
        helpers.lock().by_adapter.get_mut(adapter_id).unwrap()[0]
            .exit_status()
            .expect("helper has exited")
            .code()
    }

    /// Runs one real process per binding, for any bus type.
    #[derive(Default)]
    struct ProcessDriver {
        helpers: Helpers,
        /// Stands in for a denied authorization to stop a helper.
        refuse_stop: AtomicBool,
    }

    impl AdapterDriver for ProcessDriver {
        fn readiness(&self) -> DriverReadiness {
            DriverReadiness::Ready
        }

        fn loaded_device_path(&self, adapter: &AdapterSnapshot) -> Option<String> {
            self.helpers.device_path(&adapter.id)
        }

        fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
            let mut pids = Vec::new();
            for binding in &adapter.bindings {
                let mut command = Command::new("/bin/sh");
                command
                    .arg("-c")
                    .arg("echo 'last words' >&2; echo /dev/loaded; exec sleep 60");
                let spec = HelperSpec {
                    adapter_id: &adapter.id,
                    label: "test helper",
                    device_id: &binding.device_id,
                    privileged: false,
                };
                let (pid, path) = self.helpers.spawn_with_path(&spec, command)?;
                let path = (adapter.bus_type != "spi").then_some(path);
                self.helpers.mark_running(&adapter.id, pid, path);
                pids.push(pid);
            }
            Ok(pids)
        }

        fn detach_endpoint(
            &self,
            adapter: &AdapterSnapshot,
            binding: &AdapterBinding,
        ) -> Result<u32, AdapterError> {
            let pid = self
                .helpers
                .pid_for_device(&adapter.id, &binding.device_id)
                .expect("helper");
            self.helpers.stop(&adapter.id, Some(pid)).map(|_| pid)
        }

        fn unload(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
            if self.refuse_stop.load(Ordering::SeqCst) {
                return Err(AdapterError::AuthorizationRequired("denied".to_owned()));
            }
            self.helpers.stop(&adapter.id, None).map(drop)
        }

        fn helper_failure(&self, adapter: &AdapterSnapshot) -> Option<HelperFailure> {
            self.helpers.failure(&adapter.id)
        }

        fn running_pids(&self, adapter: &AdapterSnapshot) -> Vec<u32> {
            self.helpers.running_pids(&adapter.id)
        }

        fn discard_failed(&self, adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
            self.unload(adapter)
        }

        fn shutdown(&self) {
            self.helpers.shutdown(STOP_GRACE);
        }
    }

    fn kill_helper(driver: &ProcessDriver, adapter_id: &str, pid: u32) {
        let killed = Command::new("/bin/kill")
            .arg("-KILL")
            .arg(pid.to_string())
            .status()
            .expect("kill");
        assert!(killed.success());
        wait_for_exit(&driver.helpers, adapter_id, pid);
    }

    fn find(manager: &AdapterManager, id: &str) -> AdapterSnapshot {
        let adapters = manager.list().expect("list");
        adapters
            .into_iter()
            .find(|adapter| adapter.id == id)
            .expect("adapter")
    }

    #[test]
    fn a_dead_helper_is_reported_and_its_adapter_can_be_used_again() {
        let driver = Arc::new(ProcessDriver::default());
        let manager = AdapterManager::new(driver.clone());
        manager
            .create_i2c("i2c7".to_owned(), "I2C".to_owned(), 7, None)
            .unwrap();
        manager
            .create_gpio("gpio7".to_owned(), "GPIO".to_owned(), 1)
            .unwrap();
        manager
            .create_uart("uart7".to_owned(), "UART".to_owned(), 7)
            .unwrap();
        manager
            .create_ethernet("tap7".to_owned(), "TAP".to_owned(), 7)
            .unwrap();
        manager.attach("i2c7", "sensor".to_owned(), 0x50).unwrap();
        manager
            .attach_gpio("gpio7", "bank".to_owned(), vec!["IRQ".to_owned()])
            .unwrap();
        manager.attach("uart7", "serial".to_owned(), 0).unwrap();
        manager.attach("tap7", "host".to_owned(), 0).unwrap();

        for (id, unloaded_path) in [
            ("i2c7", "/dev/i2c-7"),
            ("gpio7", "/dev/gpiochipX"),
            ("uart7", "/dev/pts/X"),
            ("tap7", "vds7"),
        ] {
            let loaded = manager.load(id).unwrap();
            assert_eq!(loaded.device_path.as_deref(), Some("/dev/loaded"), "{id}");
            assert_eq!(find(&manager, id).state, AdapterState::Loaded, "{id}");

            kill_helper(&driver, id, loaded.daemon_pids[0]);
            let failed = find(&manager, id);
            assert_eq!(failed.state, AdapterState::Error, "{id}");
            let error = failed.error.expect("error");
            assert!(error.contains("signal: 9"), "{error}");
            assert!(error.contains("last words"), "{error}");
            assert!(failed.daemon_pids.is_empty(), "{id}");
            assert_eq!(failed.device_path, None, "{id}");
            assert_eq!(failed.bindings[0].device_path, unloaded_path);

            let reloaded = manager.load(id).unwrap();
            assert_eq!(reloaded.state, AdapterState::Loaded, "{id}");
            assert_eq!(reloaded.error, None, "{id}");

            // Not listed in between: the unload meets the dead helper itself.
            kill_helper(&driver, id, reloaded.daemon_pids[0]);
            let unloaded = manager.unload(id).unwrap();
            assert_eq!(unloaded.state, AdapterState::Unloaded, "{id}");
            assert_eq!(unloaded.bindings[0].device_path, unloaded_path);
        }
        assert!(driver.helpers.lock().by_adapter.is_empty());
    }

    #[test]
    fn one_dead_spi_endpoint_leaves_the_others_running_until_the_reload() {
        let driver = Arc::new(ProcessDriver::default());
        let manager = AdapterManager::new(driver.clone());
        manager.attach("spi0", "flash".to_owned(), 0).unwrap();
        manager.attach("spi0", "adc".to_owned(), 1).unwrap();
        let loaded = manager.load("spi0").unwrap();
        let [flash, adc] = loaded.daemon_pids[..] else {
            panic!("two helpers expected");
        };

        kill_helper(&driver, "spi0", flash);
        let failed = find(&manager, "spi0");
        assert_eq!(failed.state, AdapterState::Error);
        assert_eq!(failed.daemon_pids, [adc]);
        assert!(failed.error.unwrap().contains("'flash'"));
        assert!(matches!(
            manager.attach("spi0", "third".to_owned(), 2),
            Err(AdapterError::Conflict(message)) if message.contains("unload it first")
        ));

        let reloaded = manager.load("spi0").unwrap();
        assert_eq!(reloaded.daemon_pids.len(), 2);
        assert!(!reloaded.daemon_pids.contains(&adc));
        let detached = manager.detach("spi0", "adc").unwrap();
        assert_eq!(detached.state, AdapterState::Loaded);
        assert_eq!(find(&manager, "spi0").state, AdapterState::Loaded);
        manager.unload("spi0").unwrap();
        assert!(driver.helpers.lock().by_adapter.is_empty());
    }

    #[test]
    fn a_helper_that_cannot_be_stopped_stays_listed() {
        let driver = Arc::new(ProcessDriver::default());
        let manager = AdapterManager::new(driver.clone());
        manager.attach("spi0", "flash".to_owned(), 0).unwrap();
        let pids = manager.load("spi0").unwrap().daemon_pids;

        driver.refuse_stop.store(true, Ordering::SeqCst);
        manager.unload("spi0").unwrap_err();
        assert_eq!(find(&manager, "spi0").daemon_pids, pids);
        manager.load("spi0").unwrap_err();
        let failed = find(&manager, "spi0");
        assert_eq!(failed.state, AdapterState::Error);
        assert_eq!(failed.daemon_pids, pids);

        driver.refuse_stop.store(false, Ordering::SeqCst);
        manager.unload("spi0").unwrap();
    }

    /// The load of `uart0` waits for the gate; others finish at once.
    struct GatedDriver {
        gate: Mutex<mpsc::Receiver<()>>,
        loads: Mutex<Vec<String>>,
    }

    impl AdapterDriver for GatedDriver {
        fn readiness(&self) -> DriverReadiness {
            DriverReadiness::Ready
        }

        fn load(&self, adapter: &AdapterSnapshot) -> Result<Vec<u32>, AdapterError> {
            self.loads.lock().unwrap().push(adapter.id.clone());
            if adapter.id == "uart0" {
                self.gate.lock().unwrap().recv().unwrap();
            }
            Ok(vec![1])
        }

        fn detach_endpoint(
            &self,
            _adapter: &AdapterSnapshot,
            _binding: &AdapterBinding,
        ) -> Result<u32, AdapterError> {
            Ok(1)
        }

        fn unload(&self, _adapter: &AdapterSnapshot) -> Result<(), AdapterError> {
            Ok(())
        }
    }

    /// Runs `action` while the restore of `uart0` hangs and `uart1` waits for
    /// its turn. Returns how often `uart1` was loaded.
    fn act_during_restore(action: impl FnOnce(&AdapterManager)) -> usize {
        let state_path = temporary_state_path();
        let saved = AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        for (number, id) in ["uart0", "uart1"].into_iter().enumerate() {
            let number = u16::try_from(number).unwrap();
            saved
                .create_uart(id.to_owned(), id.to_owned(), number)
                .unwrap();
            saved.attach(id, format!("device-{number}"), 0).unwrap();
            saved.load(id).unwrap();
        }

        let (open, gate) = mpsc::channel();
        let driver = Arc::new(GatedDriver {
            gate: Mutex::new(gate),
            loads: Mutex::default(),
        });
        let manager = AdapterManager::persistent(driver.clone(), state_path.clone()).unwrap();
        thread::scope(|scope| {
            // Dropped when `action` panics, so the restore cannot wait forever.
            let open = open;
            scope.spawn(|| manager.restore_loaded());
            while find(&manager, "uart0").state != AdapterState::Loading {
                thread::sleep(HELPER_POLL_INTERVAL);
            }
            action(&manager);
            open.send(()).unwrap();
        });
        assert_eq!(find(&manager, "uart0").state, AdapterState::Loaded);
        assert_eq!(find(&manager, "uart1").state, AdapterState::Unloaded);
        let persisted = read_topology(&state_path).unwrap().unwrap();
        for adapter in persisted.adapters {
            assert_eq!(adapter.load_on_startup, adapter.id == "uart0");
        }
        fs::remove_file(state_path).unwrap();
        let loads = driver.loads.lock().unwrap();
        loads.iter().filter(|id| *id == "uart1").count()
    }

    #[test]
    fn a_waiting_adapter_is_reported_until_its_restore_is_settled() {
        let json = |adapter: &AdapterSnapshot| serde_json::to_value(adapter).unwrap();
        act_during_restore(|manager| {
            let waiting = json(&find(manager, "uart1"));
            assert_eq!(waiting["state"], "unloaded");
            assert_eq!(waiting["restore_pending"], true);
            let loading = json(&find(manager, "uart0"));
            assert_eq!(loading["state"], "loading");
            assert_eq!(loading["restore_pending"], false);

            let cancelled = json(&manager.unload("uart1").unwrap());
            assert_eq!(cancelled["restore_pending"], false);
            assert_eq!(json(&find(manager, "uart1"))["restore_pending"], false);
        });
    }

    #[test]
    fn an_adapter_that_cannot_be_restored_does_not_wait_forever() {
        let state_path = temporary_state_path();
        fs::write(
            &state_path,
            r#"{"version": 1, "adapters": [{
                "id": "uart0", "name": "UART", "bus_type": "uart", "bus_number": 0,
                "line_count": null, "load_on_startup": true, "bindings": []
            }]}"#,
        )
        .unwrap();
        let manager = AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        assert!(find(&manager, "uart0").restore_pending);
        assert!(manager.restore_loaded()[0].1.is_err());
        assert!(!find(&manager, "uart0").restore_pending);
        let attached = manager.attach("uart0", "device".to_owned(), 0).unwrap();
        assert!(!attached.restore_pending);
        fs::remove_file(state_path).unwrap();
    }

    #[test]
    fn restore_skips_an_adapter_that_was_unloaded_meanwhile() {
        let loads = act_during_restore(|manager| {
            manager.load("uart1").unwrap();
            manager.unload("uart1").unwrap();
        });
        assert_eq!(loads, 1);
    }

    #[test]
    fn unloading_a_waiting_adapter_cancels_its_restore() {
        let loads = act_during_restore(|manager| {
            let unloaded = manager.unload("uart1").expect("restore is cancelled");
            assert_eq!(unloaded.state, AdapterState::Unloaded);
            assert!(matches!(
                manager.unload("uart1"),
                Err(AdapterError::Conflict(_))
            ));
        });
        assert_eq!(loads, 0);
    }

    #[test]
    fn detaching_the_device_of_a_waiting_adapter_cancels_its_restore() {
        let loads = act_during_restore(|manager| {
            manager.detach("uart1", "device-1").unwrap();
        });
        assert_eq!(loads, 0);
    }

    #[test]
    fn parallel_changes_leave_the_newest_state_on_disk() {
        let state_path = temporary_state_path();
        let manager = AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        for round in 0..150_u16 {
            thread::scope(|scope| {
                for index in 0..6 {
                    let manager = &manager;
                    let number = round * 6 + index;
                    scope.spawn(move || {
                        manager
                            .create_uart(format!("uart{number}"), "UART".to_owned(), number)
                            .unwrap();
                    });
                }
            });
            let on_disk = read_topology(&state_path).unwrap().unwrap().adapters.len();
            assert_eq!(on_disk, manager.list().unwrap().len(), "round {round}");
        }
        fs::remove_file(state_path).unwrap();
    }

    fn spi_driver(executable: &str) -> SystemCuseDriver {
        SystemCuseDriver {
            executable: PathBuf::from(executable),
            socket_path: PathBuf::from("/nonexistent/vds4e-test.sock"),
            helpers: Arc::default(),
        }
    }

    #[test]
    fn unloading_an_spi_adapter_stops_helpers_of_an_earlier_server() {
        let driver = spi_driver("/bin/sh");
        let start = |name: &str| {
            Command::new("/bin/sh")
                .args(["-c", "while :; do sleep 0.05; done", "sh", "--name", name])
                .arg("--socket")
                .arg(&driver.socket_path)
                .spawn()
                .unwrap()
        };
        let mut adapter = AdapterSnapshot::spi("spi0".to_owned(), "SPI".to_owned(), 60_001, None);
        adapter.bindings = vec![AdapterBinding {
            device_id: "flash".to_owned(),
            endpoint: 0,
            device_path: "/dev/spidev60001.0".to_owned(),
            line_names: Vec::new(),
        }];
        let mut orphan = start("spidev60001.0");
        let mut other = start("spidev60001.1");
        while driver.matching_daemon_pids(&adapter).unwrap() != [orphan.id()] {
            thread::sleep(HELPER_POLL_INTERVAL);
        }
        driver.unload(&adapter).unwrap();
        assert!(orphan.try_wait().unwrap().is_some());
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn a_failed_spi_adapter_can_always_be_unloaded() {
        let node = temporary_state_path();
        fs::write(&node, "foreign").unwrap();
        let mut adapter = AdapterSnapshot::spi("spi0".to_owned(), "SPI".to_owned(), 60_000, None);
        adapter.bindings = vec![AdapterBinding {
            device_id: "flash".to_owned(),
            endpoint: 0,
            device_path: node.to_str().unwrap().to_owned(),
            line_names: Vec::new(),
        }];
        for executable in ["/nonexistent/vds4e-spi-cuse", "/bin/sh"] {
            let started = Instant::now();
            spi_driver(executable).unload(&adapter).expect(executable);
            assert!(started.elapsed() < Duration::from_secs(1));
        }
        assert_eq!(fs::read_to_string(&node).unwrap(), "foreign");
        fs::remove_file(node).unwrap();
    }

    #[test]
    fn shutdown_stops_helpers_and_keeps_load_on_startup() {
        let state_path = temporary_state_path();
        let driver = Arc::new(ProcessDriver::default());
        let manager = AdapterManager::persistent(driver.clone(), state_path.clone()).unwrap();
        manager.attach("spi0", "flash".to_owned(), 0).unwrap();
        let pid = manager.load("spi0").unwrap().daemon_pids[0];

        manager.shutdown();
        assert!(driver.helpers.has_exited("spi0", pid));
        assert!(matches!(
            manager.load("spi0"),
            Err(AdapterError::Conflict(message)) if message.contains("shutting down")
        ));
        assert!(manager.restore_loaded().is_empty());
        let persisted = fs::read_to_string(&state_path).unwrap();
        assert!(persisted.contains("\"load_on_startup\": true"));
        fs::remove_file(state_path).unwrap();
    }

    #[test]
    fn shutdown_asks_first_and_kills_a_helper_that_does_not_listen() {
        let helpers = Helpers::default();
        start_running(&helpers, "polite", "trap 'exit 7' TERM");
        start_running(&helpers, "deaf", "trap '' TERM");
        let started = Instant::now();
        helpers.shutdown(Duration::from_secs(1));
        assert!(started.elapsed() < Duration::from_secs(1) + KILL_GRACE);
        assert_eq!(exit_code(&helpers, "polite"), Some(7));
        assert_eq!(exit_code(&helpers, "deaf"), None);
    }

    #[test]
    fn shutdown_lets_a_starting_helper_finish_its_startup() {
        let helpers = Helpers::default();
        // Stands in for a helper that creates a kernel device before it can
        // handle SIGTERM.
        start(
            &helpers,
            "gpio0",
            "sleep 0.5; trap 'exit 7' TERM; while :; do sleep 0.05; done",
            false,
        );
        helpers.shutdown(STOP_GRACE);
        assert_eq!(exit_code(&helpers, "gpio0"), Some(7));
    }

    #[test]
    fn shutdown_neither_waits_for_privileged_helpers_nor_asks_for_authorization() {
        let helpers = Helpers::default();
        start(&helpers, "spi0", "trap '' TERM; sleep 5", true);
        let started = Instant::now();
        helpers.shutdown(STOP_GRACE);
        assert!(started.elapsed() < Duration::from_secs(2));
        let error = helpers.elevated_command("/bin/true").unwrap_err();
        assert_eq!(error, Helpers::shutdown_error());
        assert!(helpers.stop("spi0", None).is_err());

        for helper in helpers.lock().by_adapter.values_mut().flatten() {
            helper.child.kill().unwrap();
            helper.child.wait().unwrap();
        }
    }

    #[test]
    fn helpers_outlive_the_thread_that_loaded_them() {
        let helpers = Helpers::default();
        let pid = thread::scope(|scope| {
            scope
                .spawn(|| {
                    // The CUSE helpers request the same signal with prctl.
                    let mut command = Command::new("setpriv");
                    command.args(["--pdeathsig", "TERM", "sh", "-c"]);
                    command.arg("echo ready; exec sleep 60");
                    let spec = HelperSpec {
                        adapter_id: "spi0",
                        label: "test helper",
                        device_id: "flash",
                        privileged: false,
                    };
                    let (pid, line) = helpers.spawn_with_path(&spec, command).expect("starts");
                    assert_eq!(line, "ready");
                    pid
                })
                .join()
                .unwrap()
        });
        thread::sleep(Duration::from_millis(300));
        assert!(!helpers.has_exited("spi0", pid));
        helpers.stop("spi0", None).unwrap();
    }

    #[test]
    fn manages_multiple_spi_endpoints_and_lifecycle() {
        let manager = AdapterManager::new(Arc::new(FakeDriver));
        manager.attach("spi0", "flash-0".to_owned(), 0).unwrap();
        manager.attach("spi0", "adc-0".to_owned(), 1).unwrap();

        let loaded = manager.load("spi0").unwrap();
        assert_eq!(loaded.state, AdapterState::Loaded);
        assert_eq!(loaded.bindings.len(), 2);
        assert_eq!(loaded.daemon_pids, vec![1000, 1001]);
        let hot_attached = manager.attach("spi0", "other".to_owned(), 2).unwrap();
        assert_eq!(hot_attached.state, AdapterState::Loaded);
        assert_eq!(hot_attached.bindings.len(), 3);
        assert_eq!(hot_attached.daemon_pids, vec![1000, 1001, 1002]);

        let hot_detached = manager.detach("spi0", "other").unwrap();
        assert_eq!(hot_detached.state, AdapterState::Loaded);
        assert_eq!(hot_detached.bindings.len(), 2);
        assert_eq!(hot_detached.daemon_pids, vec![1000, 1001]);

        let unloaded = manager.unload("spi0").unwrap();
        assert_eq!(unloaded.state, AdapterState::Unloaded);
        assert!(unloaded.daemon_pids.is_empty());
    }

    #[test]
    fn prevents_duplicate_device_and_endpoint_bindings() {
        let manager = AdapterManager::new(Arc::new(FakeDriver));
        manager.attach("spi0", "flash-0".to_owned(), 0).unwrap();
        assert!(matches!(
            manager.attach("spi0", "flash-0".to_owned(), 1),
            Err(AdapterError::Conflict(_))
        ));
        assert!(matches!(
            manager.attach("spi0", "adc-0".to_owned(), 0),
            Err(AdapterError::Conflict(_))
        ));
    }

    #[test]
    fn loads_gpio_adapter_without_device_bindings() {
        let manager = AdapterManager::new(Arc::new(FakeDriver));
        let created = manager
            .create_gpio("gpio0".to_owned(), "GPIO 0".to_owned(), 32)
            .unwrap();
        assert_eq!(created.driver, "gpio-sim");
        assert_eq!(created.line_count, Some(32));
        assert!(created.bindings.is_empty());

        manager
            .attach_gpio(
                "gpio0",
                "gpio-bank".to_owned(),
                (0..32).map(|offset| format!("GPIO{offset}")).collect(),
            )
            .unwrap();
        let loaded = manager.load("gpio0").unwrap();
        assert_eq!(loaded.state, AdapterState::Loaded);
        assert_eq!(loaded.daemon_pids, vec![2000]);
        assert_eq!(loaded.device_path.as_deref(), Some("/dev/gpiochip7"));
    }

    #[test]
    fn manages_one_uart_device_on_a_dynamic_pty_path() {
        let manager = AdapterManager::new(Arc::new(FakeDriver));
        let created = manager
            .create_uart("uart0".to_owned(), "UART 0".to_owned(), 0)
            .unwrap();
        assert_eq!(created.driver, "pty");
        manager.attach("uart0", "serial-0".to_owned(), 0).unwrap();

        let loaded = manager.load("uart0").unwrap();
        assert_eq!(loaded.device_path.as_deref(), Some("/dev/pts/7"));
        assert_eq!(loaded.bindings[0].device_path, "/dev/pts/7");
        assert!(matches!(
            manager.attach("uart0", "serial-1".to_owned(), 1),
            Err(AdapterError::Conflict(_))
        ));
    }

    #[test]
    fn manages_i2c_address_bindings_as_one_bus_daemon() {
        let manager = AdapterManager::new(Arc::new(FakeDriver));
        manager
            .create_i2c("i2c0".to_owned(), "I2C 0".to_owned(), 0, None)
            .unwrap();
        let attached = manager.attach("i2c0", "sensor".to_owned(), 0x50).unwrap();
        assert_eq!(attached.bindings[0].device_path, "/dev/i2c-0");
        let loaded = manager.load("i2c0").unwrap();
        assert_eq!(loaded.daemon_pids, [3000]);
        assert_eq!(loaded.device_path.as_deref(), Some("/dev/i2c-0"));
        assert!(matches!(
            manager.attach("i2c0", "other".to_owned(), 0x51),
            Err(AdapterError::Conflict(_))
        ));
    }

    #[test]
    fn persists_topology_and_restores_loaded_adapters() {
        let state_path = temporary_state_path();
        let manager = AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        manager
            .create_gpio("gpio0".to_owned(), "GPIO 0".to_owned(), 4)
            .unwrap();
        manager
            .attach_gpio(
                "gpio0",
                "gpio-bank".to_owned(),
                vec![
                    "RESET".to_owned(),
                    "READY".to_owned(),
                    "IRQ".to_owned(),
                    "POWER".to_owned(),
                ],
            )
            .unwrap();
        manager.load("gpio0").unwrap();

        let persisted = fs::read_to_string(&state_path).unwrap();
        assert!(persisted.contains("\"load_on_startup\": true"));
        assert!(!persisted.contains("daemon_pids"));
        assert!(!persisted.contains("device_path"));
        drop(manager);

        let restored =
            AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        let before_load = restored
            .list()
            .unwrap()
            .into_iter()
            .find(|adapter| adapter.id == "gpio0")
            .unwrap();
        assert_eq!(before_load.state, AdapterState::Unloaded);
        assert_eq!(before_load.bindings[0].device_path, "/dev/gpiochipX");
        assert!(before_load.daemon_pids.is_empty());

        let results = restored.restore_loaded();
        assert_eq!(results.len(), 1);
        let loaded = results.into_iter().next().unwrap().1.unwrap();
        assert_eq!(loaded.state, AdapterState::Loaded);
        assert_eq!(loaded.device_path.as_deref(), Some("/dev/gpiochip7"));
        assert_eq!(loaded.bindings[0].device_path, "/dev/gpiochip7");

        restored.unload("gpio0").unwrap();
        drop(restored);
        let unloaded =
            AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone()).unwrap();
        assert!(unloaded.restore_loaded().is_empty());

        fs::remove_file(state_path).unwrap();
    }

    #[test]
    fn rejects_invalid_persisted_topology() {
        let state_path = temporary_state_path();
        fs::write(
            &state_path,
            r#"{
                "version": 1,
                "adapters": [{
                    "id": "gpio0",
                    "name": "GPIO 0",
                    "bus_type": "gpio",
                    "bus_number": 0,
                    "line_count": 2,
                    "load_on_startup": false,
                    "bindings": [{
                        "device_id": "gpio-bank",
                        "endpoint": 0,
                        "line_names": ["ONLY_ONE"]
                    }]
                }]
            }"#,
        )
        .unwrap();

        let result = AdapterManager::persistent(Arc::new(FakeDriver), state_path.clone());
        assert!(matches!(result, Err(AdapterError::Persistence(_))));

        fs::remove_file(state_path).unwrap();
    }
}

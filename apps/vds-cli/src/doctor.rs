//! Read-only diagnostics for the server and its Linux host adapters.

use std::{
    env, fs, io,
    os::unix::fs::{FileTypeExt as _, MetadataExt as _},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

use serde::Serialize;
use vds_core::{config::ServerConfig, device_package::DevicePackage, topology::Topology};

const DEFAULT_CONFIG: &str = crate::DEFAULT_CONFIG_PATH;
const SYSTEM_CONFIG: &str = crate::SYSTEM_CONFIG_PATH;
const STORE_FIX: &str = "Set VDS4E_DEVICE_STORE to a directory the server user can read and write, with a writable parent.";

#[derive(Debug)]
pub(super) struct Arguments {
    json: bool,
    config: Option<PathBuf>,
}

impl Arguments {
    pub(super) fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Self>, String> {
        let mut json = false;
        let mut config = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--json" => json = true,
                "--config" => {
                    let path = args
                        .next()
                        .filter(|path| !path.is_empty() && !path.starts_with("--"))
                        .map(PathBuf::from)
                        .ok_or_else(|| "--config requires a path".to_owned())?;
                    config = Some(path);
                }
                "--help" | "-h" => return Ok(None),
                _ => return Err(format!("unknown doctor argument: {arg}")),
            }
        }
        Ok(Some(Self { json, config }))
    }
}

/// Map absolute host paths and relative server paths independently so tests
/// can supply a fake filesystem and environment without changing the process.
struct Host {
    root: PathBuf,
    cwd: PathBuf,
    variable: fn(&str) -> Option<std::ffi::OsString>,
    os: &'static str,
    arch: &'static str,
}

impl Host {
    fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        path.strip_prefix("/")
            .map_or_else(|_| self.cwd.join(path), |relative| self.root.join(relative))
    }

    fn variable_path(&self, name: &str) -> Option<PathBuf> {
        (self.variable)(name).map(PathBuf::from)
    }

    fn read(&self, path: impl AsRef<Path>) -> io::Result<String> {
        fs::read_to_string(self.path(path))
    }

    fn command(&self, path: &str) -> Command {
        let mut command = Command::new(self.path(path));
        command.current_dir(&self.cwd).stdin(Stdio::null());
        command
    }

    // GNU test checks access for the current effective credentials, including
    // ACLs and mount flags. No write or execute trial is performed.
    fn access(&self, path: &Path, flags: &[&str]) -> io::Result<bool> {
        for flag in flags {
            let status = self
                .command("/usr/bin/test")
                .arg(flag)
                .arg(self.path(path))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            match status.code() {
                Some(0) => {}
                Some(1) => return Ok(false),
                _ => {
                    return Err(io::Error::other(format!(
                        "access probe exited with {status}"
                    )));
                }
            }
        }
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ok,
    Warning,
    Missing,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Readiness {
    Ready,
    NeedsAction,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Overall {
    Ready,
    Degraded,
    Blocked,
}

#[derive(Debug, Serialize)]
struct Check {
    id: &'static str,
    title: &'static str,
    status: Status,
    required: bool,
    detail: String,
    fix: Option<String>,
    #[serde(skip)]
    needs_elevation: bool,
}

impl Check {
    fn new(
        id: &'static str,
        title: &'static str,
        status: Status,
        detail: impl Into<String>,
        fix: &str,
    ) -> Self {
        Self {
            id,
            title,
            status,
            required: false,
            detail: detail.into(),
            fix: (status != Status::Ok).then(|| fix.to_owned()),
            needs_elevation: false,
        }
    }

    fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    fn elevated(mut self) -> Self {
        self.needs_elevation = true;
        self
    }
}

#[derive(Debug, Serialize)]
struct Bus {
    id: &'static str,
    status: Readiness,
    checks: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u32,
    status: Overall,
    checks: Vec<Check>,
    buses: Vec<Bus>,
}

pub(super) fn run(args: &Arguments) -> ExitCode {
    let host = Host {
        root: PathBuf::from("/"),
        cwd: env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        variable: |name| env::var_os(name),
        os: env::consts::OS,
        arch: env::consts::ARCH,
    };
    let report = inspect(&host, args.config.as_deref());
    if args.json {
        match serde_json::to_string(&report) {
            Ok(json) => println!("{json}"),
            Err(error) => {
                eprintln!("error: could not serialize doctor report: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        println!("VDS4E doctor: {}", overall_label(report.status));
        for check in &report.checks {
            let required = if check.required { " (required)" } else { "" };
            println!(
                "  {:7} {}{required}: {}",
                status_label(check.status),
                check.title,
                check.detail
            );
            if let Some(fix) = &check.fix {
                println!("          Fix: {fix}");
            }
        }
        println!("Buses:");
        for bus in &report.buses {
            let status = match bus.status {
                Readiness::Ready => "ready",
                Readiness::NeedsAction => "needs_action",
                Readiness::Unavailable => "unavailable",
            };
            println!("  {}: {status} ({})", bus.id, bus.checks.join(", "));
        }
    }
    if report.status == Overall::Blocked {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Ok => "ok",
        Status::Warning => "warning",
        Status::Missing => "missing",
        Status::Unknown => "unknown",
    }
}

fn overall_label(status: Overall) -> &'static str {
    match status {
        Overall::Ready => "ready",
        Overall::Degraded => "degraded",
        Overall::Blocked => "blocked",
    }
}

fn inspect(host: &Host, config: Option<&Path>) -> Report {
    let (runtime, needs_store) = runtime_config(host, config);
    let proc_status = host.read("/proc/self/status");
    let mounts = host.read("/proc/self/mountinfo");
    let mut checks = vec![
        Check::new(
            "os",
            "Operating system",
            if host.os == "linux" {
                Status::Ok
            } else {
                Status::Missing
            },
            format!("CLI target OS is {}.", host.os),
            "Run VDS4E on a Linux host.",
        )
        .required(true),
        Check::new(
            "architecture",
            "Architecture",
            if host.arch == "x86_64" {
                Status::Ok
            } else {
                Status::Warning
            },
            format!("CLI target architecture is {}.", host.arch),
            "Use an x86_64 Linux workstation and an x86_64 Yocto target sysroot for native application testing.",
        ),
    ];
    checks.extend([
        cuse(host),
        fuse3(host),
        adapter(
            host,
            "i2c_adapter",
            "I2C adapter",
            "i2c-cuse",
            "VDS4E_I2C_CUSE_EXECUTABLE",
        ),
        adapter(
            host,
            "spi_adapter",
            "SPI adapter",
            "spi-cuse",
            "VDS4E_SPI_CUSE_EXECUTABLE",
        ),
        gpio_sim(host),
        configfs(host, mounts.as_deref(), proc_status.as_deref().ok()),
        adapter(
            host,
            "gpio_adapter",
            "GPIO adapter",
            "gpio-sim",
            "VDS4E_GPIO_SIM_EXECUTABLE",
        ),
        pty(host, mounts.as_deref()),
        adapter(
            host,
            "uart_adapter",
            "UART adapter",
            "uart-pty",
            "VDS4E_UART_PTY_EXECUTABLE",
        ),
        tun(host, proc_status.as_deref().ok()),
        adapter(
            host,
            "ethernet_adapter",
            "Ethernet adapter",
            "ethernet-tap",
            "VDS4E_ETHERNET_TAP_EXECUTABLE",
        ),
        elevation(host),
        runtime,
        device_store(host, needs_store),
    ]);
    let buses = [
        ("spi", &["os", "cuse", "fuse3", "spi_adapter"][..]),
        ("i2c", &["os", "cuse", "fuse3", "i2c_adapter"][..]),
        ("gpio", &["os", "gpio_sim", "configfs", "gpio_adapter"][..]),
        ("uart", &["os", "pty", "uart_adapter"][..]),
        ("ethernet", &["os", "tun", "ethernet_adapter"][..]),
    ]
    .into_iter()
    .map(|(id, ids)| bus(id, ids, &checks))
    .collect();
    let status = if checks
        .iter()
        .any(|check| check.required && check.status != Status::Ok)
    {
        Overall::Blocked
    } else if checks.iter().any(|check| check.status != Status::Ok) {
        Overall::Degraded
    } else {
        Overall::Ready
    };
    Report {
        schema_version: 1,
        status,
        checks,
        buses,
    }
}

fn bus(id: &'static str, ids: &[&'static str], checks: &[Check]) -> Bus {
    let mut ids = ids.to_vec();
    if checks
        .iter()
        .any(|check| ids.contains(&check.id) && check.needs_elevation)
    {
        ids.push("elevation");
    }
    let statuses = checks.iter().filter(|check| ids.contains(&check.id));
    let status = if statuses
        .clone()
        .any(|check| check.status == Status::Missing)
    {
        Readiness::Unavailable
    } else if statuses.clone().any(|check| check.status != Status::Ok) {
        Readiness::NeedsAction
    } else {
        Readiness::Ready
    };
    Bus {
        id,
        status,
        checks: ids,
    }
}

fn adapter(
    host: &Host,
    id: &'static str,
    title: &'static str,
    directory: &str,
    var: &str,
) -> Check {
    let name = format!("vds4e-{directory}");
    let build = PathBuf::from(format!("build/adapters/{directory}/{name}"));
    let candidates = [
        build.clone(),
        Path::new("/usr/local/bin").join(&name),
        Path::new("/usr/bin").join(&name),
    ];
    let (selected, lookup) = if let Some(path) = host.variable_path(var) {
        (path, format!("{var} override"))
    } else {
        let selected = candidates.iter().find(|path| host.path(path).is_file());
        (
            selected.cloned().unwrap_or(build),
            format!(
                "searched {}",
                candidates
                    .each_ref()
                    .map(|path| path.display().to_string())
                    .join(", ")
            ),
        )
    };
    let fix = format!("Build or install {name}, or set {var} to its executable path.");
    let (status, result) = executable(host, &selected);
    Check::new(
        id,
        title,
        status,
        format!("{} ({lookup}): {result}.", selected.display()),
        &fix,
    )
}

fn executable(host: &Host, path: &Path) -> (Status, String) {
    match fs::metadata(host.path(path)) {
        Ok(meta) if meta.is_file() => match host.access(path, &["-x"]) {
            Ok(true) => (Status::Ok, "regular file with execute access".to_owned()),
            Ok(false) => (
                Status::Missing,
                "file has no execute access for this user".to_owned(),
            ),
            Err(error) => (
                Status::Unknown,
                format!("could not check execute access: {error}"),
            ),
        },
        Ok(_) => (Status::Missing, "not a regular file".to_owned()),
        Err(error) => (file_error_status(&error), error.to_string()),
    }
}

fn file_error_status(error: &io::Error) -> Status {
    if error.kind() == io::ErrorKind::NotFound {
        Status::Missing
    } else {
        Status::Unknown
    }
}

fn elevation(host: &Host) -> Check {
    let (selected, alternate, fix) = if (host.variable)("VDS4E_ADAPTER_AUTH").as_deref()
        == Some("sudo".as_ref())
    {
        (
            "/usr/bin/sudo",
            "/usr/bin/pkexec",
            "Install sudo at /usr/bin/sudo and arrange a noninteractive credential, or unset VDS4E_ADAPTER_AUTH to use pkexec.",
        )
    } else {
        (
            "/usr/bin/pkexec",
            "/usr/bin/sudo",
            "Install pkexec at /usr/bin/pkexec, or set VDS4E_ADAPTER_AUTH=sudo and arrange a noninteractive credential.",
        )
    };
    let (status, result) = executable(host, Path::new(selected));
    let (_, other) = executable(host, Path::new(alternate));
    Check::new(
        "elevation",
        "Adapter authorization",
        status,
        format!(
            "Server selects {selected}: {result}. Alternate {alternate}: {other}. Authorization policy and credentials were not tested."
        ),
        fix,
    )
}

fn fuse3(host: &Host) -> Check {
    let tool = ["/usr/sbin/ldconfig", "/sbin/ldconfig"]
        .into_iter()
        .find(|path| host.path(path).is_file());
    let (status, detail) = match tool {
        Some(tool) => match host.command(tool).arg("-p").output() {
            Ok(output) if output.status.success() => {
                let found = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|line| {
                        let (entry, path) = line.split_once(" => ")?;
                        (entry.split_whitespace().next() == Some("libfuse3.so.3")
                            && host.path(path).is_file())
                        .then(|| path.to_owned())
                    });
                found.map_or_else(
                    || {
                        (
                            Status::Missing,
                            format!("{tool} -p listed no existing libfuse3.so.3 file."),
                        )
                    },
                    |path| {
                        (
                            Status::Ok,
                            format!("{tool} -p listed libfuse3.so.3 at {path}."),
                        )
                    },
                )
            }
            Ok(output) => (
                Status::Unknown,
                format!("{tool} -p exited with {}.", output.status),
            ),
            Err(error) => (
                Status::Unknown,
                format!("Could not run {tool} -p: {error}."),
            ),
        },
        None => (
            Status::Unknown,
            "No ldconfig at /usr/sbin/ldconfig or /sbin/ldconfig to inspect the loader cache."
                .to_owned(),
        ),
    };
    Check::new(
        "fuse3",
        "FUSE3 runtime library",
        status,
        detail,
        "Install your distribution's libfuse3 runtime package (libfuse3-dev also supplies build files on Debian/Ubuntu).",
    )
}

fn module(host: &Host, name: &str) -> (Status, String) {
    let sys_path = format!("/sys/module/{}", name.replace('-', "_"));
    if host.path(&sys_path).is_dir() {
        return (Status::Ok, format!("{sys_path} exists"));
    }
    let release = match host.read("/proc/sys/kernel/osrelease") {
        Ok(release) => release,
        Err(error) => {
            return (
                Status::Unknown,
                format!("could not read kernel release: {error}"),
            );
        }
    };
    let inventory = Path::new("/lib/modules").join(release.trim());
    let matches_name = |entry: &str| {
        Path::new(entry)
            .file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| {
                file.split('.')
                    .next()
                    .is_some_and(|stem| stem.replace('_', "-") == name)
            })
    };
    let dependencies = host.read(inventory.join("modules.dep"));
    if let Ok(entries) = &dependencies
        && let Some(path) = entries
            .lines()
            .filter_map(|line| line.split_once(':').map(|(path, _)| path))
            .find(|path| matches_name(path) && host.path(inventory.join(path)).is_file())
    {
        return (
            Status::Warning,
            format!(
                "{} is installed but {sys_path} is absent",
                inventory.join(path).display()
            ),
        );
    }
    let builtins = host.read(inventory.join("modules.builtin"));
    if builtins
        .as_ref()
        .is_ok_and(|entries| entries.lines().any(matches_name))
    {
        return (
            Status::Warning,
            format!(
                "{} lists built-in {name}, but {sys_path} is absent",
                inventory.join("modules.builtin").display()
            ),
        );
    }
    let status = if dependencies.is_ok() && builtins.is_ok() {
        Status::Missing
    } else {
        Status::Unknown
    };
    (
        status,
        format!(
            "no live {sys_path} directory or verified {name} entry in {}/modules.dep or modules.builtin",
            inventory.display()
        ),
    )
}

fn misc_minor(host: &Host, name: &str) -> io::Result<u64> {
    let misc = host.read("/proc/misc").map_err(io::Error::other)?;
    misc.lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let minor = fields.next()?.parse::<u64>().ok()?;
            (fields.next()? == name).then_some(minor)
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{name} is not registered in /proc/misc"),
            )
        })
}

fn misc_module(host: &Host, name: &str) -> (Status, String) {
    misc_minor(host, name).map_or_else(
        |_| module(host, name),
        |minor| {
            (
                Status::Ok,
                format!("/proc/misc registers {name} as 10:{minor}"),
            )
        },
    )
}

// Opening a stale misc-device node can request kernel module autoloading.
// Check registration, the node's device number and effective access instead.
fn misc_access(host: &Host, path: &str, name: &str) -> io::Result<()> {
    let node = fs::metadata(host.path(path))?;
    let minor = misc_minor(host, name)?;
    // Linux encodes misc device numbers using major 10 and a low-byte minor.
    if minor > 255 || !node.file_type().is_char_device() || node.rdev() != (10 << 8) | minor {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("wrong device type or number for {name} (10:{minor})"),
        ));
    }
    if !host
        .access(Path::new(path), &["-r", "-w"])
        .map_err(io::Error::other)?
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "effective read/write access denied",
        ));
    }
    Ok(())
}

fn open_ptmx(host: &Host) -> io::Result<()> {
    let path = host.path("/dev/ptmx");
    let node = fs::metadata(&path)?;
    if !node.file_type().is_char_device() || node.rdev() != (5 << 8) | 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected the PTY multiplexer (5:2)",
        ));
    }
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map(drop)
}

fn cuse(host: &Host) -> Check {
    const FIX: &str =
        "Load CUSE with sudo modprobe cuse and make /dev/cuse available to the server.";
    let error = match misc_access(host, "/dev/cuse", "cuse") {
        Ok(()) => {
            return Check::new(
                "cuse",
                "CUSE kernel device",
                Status::Ok,
                "/dev/cuse matches the CUSE registration in /proc/misc and permits read/write access.",
                "",
            );
        }
        Err(error) => error,
    };
    // Distributions create the node at boot, before the module is loaded.
    if error.kind() == io::ErrorKind::NotFound {
        let (status, evidence) = misc_module(host, "cuse");
        let loader = modprobe_lookup(host, &["/usr/sbin/modprobe"]);
        let status = if status == Status::Ok {
            Status::Warning
        } else {
            status
        };
        return Check::new("cuse", "CUSE kernel device", status, format!("/dev/cuse is not usable ({error}); {evidence}. {loader}"),
            if status == Status::Missing {
                "Install or boot a Linux kernel with CUSE support, then load it with sudo modprobe cuse."
            } else { FIX }).elevated();
    }
    device_access_failure(
        "cuse",
        "CUSE kernel device",
        "/dev/cuse",
        &error,
        "Allow read/write access to /dev/cuse through host device policy or configure adapter authorization.",
    )
}

fn device_access_failure(
    id: &'static str,
    title: &'static str,
    path: &str,
    error: &io::Error,
    fix: &str,
) -> Check {
    let status = match error.kind() {
        io::ErrorKind::InvalidData => Status::Missing,
        io::ErrorKind::PermissionDenied => Status::Warning,
        _ => Status::Unknown,
    };
    let check = Check::new(
        id,
        title,
        status,
        format!("Read/write check of {path} failed: {error}."),
        fix,
    );
    if status == Status::Warning && id != "pty" {
        check.elevated()
    } else {
        check
    }
}

fn gpio_root(host: &Host) -> PathBuf {
    host.variable_path("VDS4E_GPIO_SIM_CONFIGFS")
        .unwrap_or_else(|| PathBuf::from("/sys/kernel/config/gpio-sim"))
}

fn modprobe_lookup(host: &Host, candidates: &[&str]) -> String {
    let found = candidates.iter().find(|path| host.path(path).is_file());
    found.map_or_else(
        || {
            format!(
                "Server found no module loader at {}.",
                candidates.join(" or ")
            )
        },
        |path| format!("Server's module loader path exists at {path}."),
    )
}

fn gpio_sim(host: &Host) -> Check {
    let root = gpio_root(host);
    let (status, evidence) = module(host, "gpio-sim");
    let server_loads_module = root.as_os_str().is_empty() || !host.path(&root).exists();
    let mut detail = format!(
        "{evidence}; server expects the GPIO subsystem at {}.",
        root.display()
    );
    if server_loads_module {
        detail.push(' ');
        detail.push_str(&modprobe_lookup(
            host,
            &["/usr/sbin/modprobe", "/sbin/modprobe"],
        ));
    }
    let check = Check::new(
        "gpio_sim",
        "GPIO simulation kernel module",
        status,
        detail,
        if status == Status::Missing {
            "Install or boot a Linux kernel with gpio-sim support, then load it with sudo modprobe gpio-sim."
        } else {
            "Load GPIO simulation with sudo modprobe gpio-sim."
        },
    );
    if server_loads_module {
        check.elevated()
    } else {
        check
    }
}

fn mount_path(field: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt as _;

    let mut bytes = Vec::new();
    let mut remaining = field.as_bytes();
    while let [first, rest @ ..] = remaining {
        if let [
            b'\\',
            a @ b'0'..=b'3',
            b @ b'0'..=b'7',
            c @ b'0'..=b'7',
            tail @ ..,
        ] = remaining
        {
            bytes.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
            remaining = tail;
        } else {
            bytes.push(*first);
            remaining = rest;
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

fn mount_for<'a>(mounts: &'a str, path: &Path) -> Option<(&'a str, &'a str)> {
    mounts
        .lines()
        .filter_map(|line| {
            let (fields, filesystem) = line.split_once(" - ")?;
            let mut fields = fields.split_whitespace().skip(4);
            let mount = mount_path(fields.next()?);
            let options = fields.next()?;
            let kind = filesystem.split_whitespace().next()?;
            path.starts_with(&mount)
                .then(|| (mount.components().count(), kind, options))
        })
        .max_by_key(|(depth, _, _)| *depth)
        .map(|(_, kind, options)| (kind, options))
}

fn process_field<'a>(status: Option<&'a str>, key: &str, column: usize) -> Option<&'a str> {
    status?
        .lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_whitespace()
        .nth(column)
}

fn configfs(host: &Host, mounts: Result<&str, &io::Error>, status: Option<&str>) -> Check {
    let root = gpio_root(host);
    let fix = "Mount configfs read/write (sudo mount -t configfs configfs /sys/kernel/config), load gpio-sim, and check VDS4E_GPIO_SIM_CONFIGFS.";
    let actual = host
        .path(&root)
        .canonicalize()
        .unwrap_or_else(|_| host.path(&root));
    let (state, detail) = match mounts {
        Err(error) => (
            Status::Unknown,
            format!("Could not read /proc/self/mountinfo: {error}."),
        ),
        Ok(entries) => match mount_for(entries, &actual) {
            Some(("configfs", options)) if options.split(',').any(|option| option == "ro") => (
                Status::Warning,
                "The containing configfs mount is read-only.".to_owned(),
            ),
            Some(("configfs", _)) if root.as_os_str().is_empty() || !host.path(&root).is_dir() => (
                Status::Warning,
                "Configfs is mounted but the GPIO subsystem directory is absent or inaccessible."
                    .to_owned(),
            ),
            Some(("configfs", _)) => return configfs_access(host, &root, status),
            _ => (
                Status::Warning,
                "No configfs mount contains this path according to /proc/self/mountinfo."
                    .to_owned(),
            ),
        },
    };
    Check::new(
        "configfs",
        "GPIO configfs",
        state,
        format!("{}: {detail}", root.display()),
        fix,
    )
}

fn configfs_access(host: &Host, root: &Path, status: Option<&str>) -> Check {
    let uid = process_field(status, "Uid:", 1).and_then(|uid| uid.parse::<u32>().ok());
    let access = host.access(root, &["-r", "-w", "-x"]);
    let (state, detail) = match (uid, access) {
        (Some(0), Ok(true)) => (Status::Ok, "configfs directory allows read/write/search and the server's effective-UID rule is satisfied".to_owned()),
        (Some(0), Ok(false)) => (Status::Warning, "configfs directory lacks read/write/search access even with effective UID 0".to_owned()),
        (Some(uid), Ok(allowed)) => (Status::Warning, format!("server requires adapter elevation for effective UID {uid}; read/write/search access for this user: {allowed}")),
        (_, Err(error)) => (Status::Unknown, format!("could not check configfs directory access: {error}")),
        (None, Ok(_)) => (Status::Unknown, "could not determine effective UID from /proc/self/status".to_owned()),
    };
    let check = Check::new(
        "configfs",
        "GPIO configfs",
        state,
        format!("{}: {detail}.", root.display()),
        "Use a writable gpio-sim configfs mount and configure adapter authorization for a non-root server.",
    );
    if uid.is_some_and(|uid| uid != 0) {
        check.elevated()
    } else {
        check
    }
}

fn pty(host: &Host, mounts: Result<&str, &io::Error>) -> Check {
    const FIX: &str =
        "Expose a writable devpts mount at /dev/pts and a usable /dev/ptmx for the server.";
    let (status, detail) = match mounts {
        Err(error) => (
            Status::Unknown,
            format!("Could not read /proc/self/mountinfo: {error}."),
        ),
        Ok(entries) => match mount_for(entries, Path::new("/dev/pts")) {
            Some(("devpts", options)) if options.split(',').any(|option| option == "ro") => (
                Status::Warning,
                "The /dev/pts mount is read-only.".to_owned(),
            ),
            Some(("devpts", _)) => match open_ptmx(host) {
                Ok(()) => (
                    Status::Ok,
                    "Found devpts at /dev/pts and opened and closed a transient /dev/ptmx master."
                        .to_owned(),
                ),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    (Status::Missing, "/dev/ptmx is absent.".to_owned())
                }
                Err(error) => {
                    return device_access_failure(
                        "pty",
                        "Pseudoterminals",
                        "/dev/ptmx",
                        &error,
                        FIX,
                    );
                }
            },
            _ => (
                Status::Missing,
                "No devpts mount at /dev/pts in /proc/self/mountinfo.".to_owned(),
            ),
        },
    };
    Check::new("pty", "Pseudoterminals", status, detail, FIX)
}

fn tun(host: &Host, status: Option<&str>) -> Check {
    let error = match misc_access(host, "/dev/net/tun", "tun") {
        Ok(()) => {
            let caps = process_field(status, "CapEff:", 0)
                .and_then(|value| u64::from_str_radix(value, 16).ok());
            let (state, evidence) = match caps {
                Some(bits) if bits & (1 << 12) != 0 => {
                    (Status::Ok, "effective CAP_NET_ADMIN is set")
                }
                Some(_) => (
                    Status::Warning,
                    "effective CAP_NET_ADMIN is clear; the server will use elevation",
                ),
                None => (
                    Status::Unknown,
                    "could not read effective CAP_NET_ADMIN; the server will use elevation",
                ),
            };
            let check = Check::new(
                "tun",
                "TUN/TAP kernel device",
                state,
                format!(
                    "/dev/net/tun matches the TUN registration in /proc/misc and permits read/write access; {evidence} (/proc/self/status)."
                ),
                "Configure adapter authorization or give the server effective CAP_NET_ADMIN in its network namespace.",
            );
            return if state == Status::Ok {
                check
            } else {
                check.elevated()
            };
        }
        Err(error) => error,
    };
    if error.kind() == io::ErrorKind::NotFound {
        let (state, evidence) = misc_module(host, "tun");
        return Check::new(
            "tun",
            "TUN/TAP kernel device",
            if state == Status::Ok {
                Status::Warning
            } else {
                state
            },
            format!("/dev/net/tun is not usable ({error}); {evidence}."),
            "Enable TUN/TAP in the host kernel (sudo modprobe tun when modular) and expose /dev/net/tun to the server.",
        );
    }
    let mut check = device_access_failure(
        "tun",
        "TUN/TAP kernel device",
        "/dev/net/tun",
        &error,
        "Allow the server or its authorized TAP helper read/write access to /dev/net/tun.",
    );
    if process_field(status, "CapEff:", 0)
        .and_then(|value| u64::from_str_radix(value, 16).ok())
        .is_some_and(|bits| bits & (1 << 12) != 0)
    {
        // The server starts the helper directly when CAP_NET_ADMIN is set.
        check.needs_elevation = false;
    }
    check
}

fn resolve_config(host: &Host, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    if host.path(DEFAULT_CONFIG).is_file() {
        return Some(PathBuf::from(DEFAULT_CONFIG));
    }
    if host.path(SYSTEM_CONFIG).is_file() {
        return Some(PathBuf::from(SYSTEM_CONFIG));
    }
    None
}

fn runtime_config(host: &Host, explicit: Option<&Path>) -> (Check, bool) {
    let Some(path) = resolve_config(host, explicit) else {
        return (
            Check::new(
                "runtime_config",
                "Runtime configuration",
                Status::Missing,
                format!("Neither {DEFAULT_CONFIG} nor {SYSTEM_CONFIG} was found."),
                "Run from the project directory, install the packaged configuration at /etc/vds4e/vds-server.yaml, or pass --config PATH.",
            )
            .required(true),
            false,
        );
    };
    let (status, detail, needs_store) = match fs::metadata(host.path(&path)) {
        Ok(meta) if meta.is_file() => match ServerConfig::load(host.path(&path)) {
            Ok(config) => {
                let needs_store = config.device_packages.iter().any(|path| {
                    let mut components = path.components();
                    let mut previous = components.next();
                    components.any(|current| {
                        let example = previous
                            .is_some_and(|part| part.as_os_str() == "device-models")
                            && current.as_os_str() == "examples";
                        previous = Some(current);
                        example
                    })
                });
                let resources = config
                    .device_packages
                    .iter()
                    .try_for_each(|package| {
                        DevicePackage::load(host.path(package))
                            .map(|_| ())
                            .map_err(|error| error.to_string())
                    })
                    .and_then(|()| {
                        config.topology.as_ref().map_or(Ok(()), |topology| {
                            Topology::load(host.path(topology))
                                .map(|_| ())
                                .map_err(|error| error.to_string())
                        })
                    });
                let (status, detail) = match resources {
                    Ok(()) => (
                        Status::Ok,
                        format!(
                            "Server schema, {} package manifest(s) and declared paths{} validated.",
                            config.device_packages.len(),
                            if config.topology.is_some() {
                                ", and topology document"
                            } else {
                                ""
                            }
                        ),
                    ),
                    Err(error) => (Status::Missing, error),
                };
                (status, detail, needs_store)
            }
            Err(error) => (Status::Missing, error.to_string(), false),
        },
        Ok(_) => (
            Status::Missing,
            "Expected a regular configuration file.".to_owned(),
            false,
        ),
        Err(error) => (file_error_status(&error), error.to_string(), false),
    };
    (Check::new("runtime_config", "Runtime configuration", status, format!("{}: {detail}", path.display()),
        "Run from the project directory or pass --config PATH to a valid server configuration and fix the reported inputs.").required(true), needs_store)
}

fn directory_access(host: &Host, path: &Path, flags: &[&str]) -> Result<(), (Status, String)> {
    match fs::metadata(host.path(path)) {
        Ok(meta) if meta.is_dir() => match host.access(path, flags) {
            Ok(true) => Ok(()),
            Ok(false) => Err((
                Status::Missing,
                format!(
                    "{} fails the directory access check ({})",
                    path.display(),
                    flags.join(" ")
                ),
            )),
            Err(error) => Err((
                Status::Unknown,
                format!("Could not check access to {}: {error}", path.display()),
            )),
        },
        Ok(_) => Err((
            Status::Missing,
            format!("{} is not a directory", path.display()),
        )),
        Err(error) => Err((
            file_error_status(&error),
            format!("{}: {error}", path.display()),
        )),
    }
}

fn store_access(host: &Host, store: &Path) -> Result<String, (Status, String)> {
    if store.as_os_str().is_empty() {
        return Err((Status::Missing, "Device store path is empty".to_owned()));
    }
    let mut exists = false;
    for (index, path) in store.ancestors().enumerate() {
        let path = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        match fs::symlink_metadata(host.path(path)) {
            Ok(_) if index == 0 => {
                directory_access(host, path, &["-r", "-w", "-x"])?;
                exists = true;
            }
            Ok(_) => {
                // Repository example installation stages beside the store.
                directory_access(host, path, &["-w", "-x"])?;
                return Ok(if exists {
                    format!(
                        "{} permits read/write/search; staging parent {} permits write/search",
                        store.display(),
                        path.display()
                    )
                } else {
                    format!(
                        "{} is absent; closest existing parent {} permits write/search",
                        store.display(),
                        path.display()
                    )
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err((
                    file_error_status(&error),
                    format!("{}: {error}", path.display()),
                ));
            }
        }
    }
    Ok(format!("{} permits read/write/search", store.display()))
}

fn device_store(host: &Host, required: bool) -> Check {
    let store = host.variable_path("VDS4E_DEVICE_STORE").or_else(|| {
        host.variable_path("HOME")
            .map(|home| home.join("vds4e/devices"))
    });
    let result = store.as_ref().map_or_else(
        || {
            Err((
                Status::Missing,
                "Set HOME or VDS4E_DEVICE_STORE to resolve the store path".to_owned(),
            ))
        },
        |path| store_access(host, path),
    );
    let context = if required {
        "Selected config uses repository examples."
    } else {
        "No repository example installation was identified in the selected config."
    };
    let (status, evidence) = match result {
        Ok(detail) => (Status::Ok, detail),
        Err(failure) => failure,
    };
    Check::new(
        "device_store",
        "Device package store",
        status,
        format!("{evidence}. {context}"),
        STORE_FIX,
    )
    .required(required)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const CONFIG: &str = r"
schema_version: 1
server:
  control_address: 127.0.0.1:8080
data_plane:
  unix_socket: /tmp/vds4e.sock
observability:
  log_level: info
device_packages: [package]
";

    struct FakeHost(Host);

    impl FakeHost {
        fn new() -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let root = env::temp_dir().join(format!(
                "vds-cli-doctor-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).expect("create fake root");
            Self(Host {
                cwd: root.join("project"),
                root,
                os: "linux",
                arch: "x86_64",
                variable: |_| None,
            })
        }

        fn write(&self, path: &str, content: &str) {
            let path = self.0.path(path);
            fs::create_dir_all(path.parent().expect("fake file parent")).expect("create fake dirs");
            fs::write(path, content).expect("write fixture");
        }
    }

    impl Drop for FakeHost {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0.root).expect("remove fake root");
        }
    }

    #[test]
    fn detects_installed_unloaded_modules_without_running_modprobe() {
        let fake = FakeHost::new();
        fake.write("/proc/sys/kernel/osrelease", "test\n");
        fake.write(
            "/lib/modules/test/modules.dep",
            "kernel/cuse.ko.zst:\nkernel/gpio-sim.ko:\n",
        );
        fake.write("/lib/modules/test/modules.builtin", "");
        fake.write("/lib/modules/test/kernel/cuse.ko.zst", "");
        fake.write("/lib/modules/test/kernel/gpio-sim.ko", "");
        let cuse = cuse(&fake.0);
        assert_eq!(cuse.status, Status::Warning);
        assert!(cuse.detail.contains("kernel/cuse.ko.zst"));
        assert!(cuse.fix.expect("module fix").contains("modprobe cuse"));
        fake.write("/dev/cuse", "");
        fake.write("/proc/misc", "229 fuse\n");
        let stale_node = super::cuse(&fake.0);
        assert_eq!(stale_node.status, Status::Warning);
        assert!(
            stale_node
                .fix
                .expect("module fix")
                .contains("modprobe cuse")
        );
        assert_eq!(gpio_sim(&fake.0).status, Status::Warning);
        assert_eq!(module(&fake.0, "tun").0, Status::Missing);
        fake.write("/sys/module/gpio_sim/initstate", "live");
        assert_eq!(gpio_sim(&fake.0).status, Status::Ok);
    }

    #[test]
    fn helper_selection_uses_server_precedence_and_override() {
        let mut fake = FakeHost::new();
        fake.write("/usr/bin/vds4e-spi-cuse", "");
        fake.write("/usr/local/bin/vds4e-spi-cuse", "");
        fake.write("build/adapters/spi-cuse/vds4e-spi-cuse", "");
        let find = |host: &Host| {
            adapter(
                host,
                "spi_adapter",
                "SPI adapter",
                "spi-cuse",
                "VDS4E_SPI_CUSE_EXECUTABLE",
            )
        };
        assert!(find(&fake.0).detail.starts_with("build/adapters/"));
        fs::remove_file(fake.0.path("build/adapters/spi-cuse/vds4e-spi-cuse"))
            .expect("remove local candidate");
        assert!(find(&fake.0).detail.starts_with("/usr/local/bin/"));
        fake.0.variable = |name| match name {
            "VDS4E_SPI_CUSE_EXECUTABLE" => Some("missing-override".into()),
            "VDS4E_ADAPTER_AUTH" => Some("sudo".into()),
            _ => None,
        };
        let selected = find(&fake.0);
        assert_eq!(selected.status, Status::Missing);
        assert!(
            selected
                .detail
                .starts_with("missing-override (VDS4E_SPI_CUSE_EXECUTABLE override)")
        );
        assert!(
            elevation(&fake.0)
                .detail
                .starts_with("Server selects /usr/bin/sudo")
        );
    }

    #[test]
    fn optional_gaps_degrade_and_required_gaps_block() {
        let fake = FakeHost::new();
        fake.write(DEFAULT_CONFIG, CONFIG);
        fake.write(
            "package/device-package.yaml",
            include_str!(
                "../../../device-models/examples/generic-uart-responder/device-package.yaml"
            ),
        );
        fake.write("package/model/device.yaml", "");
        fs::create_dir(fake.0.path("package/docs"))
            .expect("create package documentation directory");
        let report = inspect(&fake.0, Some(Path::new(DEFAULT_CONFIG)));
        assert_eq!(report.status, Overall::Degraded);
        assert_eq!(
            report
                .checks
                .iter()
                .find(|check| check.id == "runtime_config")
                .expect("runtime config check")
                .status,
            Status::Ok
        );
        assert_eq!(
            report.checks.iter().filter(|check| check.required).count(),
            2
        );
        assert_eq!(
            inspect(&fake.0, Some(Path::new("absent.yaml"))).status,
            Overall::Blocked
        );
        let examples = CONFIG.replace(
            "device_packages: [package]",
            "device_packages: [device-models/examples/foo]",
        );
        fake.write(DEFAULT_CONFIG, &examples);
        let report = inspect(&fake.0, Some(Path::new(DEFAULT_CONFIG)));
        let store = report.checks.last().expect("device store check");
        assert!(store.required);
        assert_eq!(store.status, Status::Missing);
        assert!(!fake.0.path("vds4e/devices").exists());
    }

    #[test]
    fn falls_back_to_system_config_when_local_config_is_absent() {
        let fake = FakeHost::new();
        fake.write(
            "package/device-package.yaml",
            include_str!(
                "../../../device-models/examples/generic-uart-responder/device-package.yaml"
            ),
        );
        fake.write("package/model/device.yaml", "");
        fs::create_dir(fake.0.path("package/docs"))
            .expect("create package documentation directory");

        // Neither local nor packaged config exists -> blocked with clear message.
        let missing = inspect(&fake.0, None);
        assert_eq!(missing.status, Overall::Blocked);
        let missing_check = missing
            .checks
            .iter()
            .find(|check| check.id == "runtime_config")
            .expect("runtime config check");
        assert_eq!(missing_check.status, Status::Missing);
        assert!(missing_check.detail.contains(DEFAULT_CONFIG));
        assert!(missing_check.detail.contains(SYSTEM_CONFIG));

        // Only packaged /etc/vds4e/vds-server.yaml exists -> falls back cleanly.
        fake.write(SYSTEM_CONFIG, CONFIG);
        let packaged = inspect(&fake.0, None);
        let packaged_check = packaged
            .checks
            .iter()
            .find(|check| check.id == "runtime_config")
            .expect("runtime config check");
        assert_eq!(packaged_check.status, Status::Ok);
        assert!(packaged_check.detail.starts_with(SYSTEM_CONFIG));

        // Local config/vds-server.yaml takes precedence when both exist.
        fake.write(DEFAULT_CONFIG, CONFIG);
        let local = inspect(&fake.0, None);
        let local_check = local
            .checks
            .iter()
            .find(|check| check.id == "runtime_config")
            .expect("runtime config check");
        assert_eq!(local_check.status, Status::Ok);
        assert!(local_check.detail.starts_with(DEFAULT_CONFIG));
    }

    #[test]
    fn escalation_only_decides_a_bus_when_its_probe_requires_it() {
        let ready = Check::new("tun", "TUN", Status::Ok, "ready", "");
        let denied = Check::new("tun", "TUN", Status::Warning, "needs privilege", "fix").elevated();
        let missing = || Check::new("elevation", "Elevation", Status::Missing, "absent", "fix");
        assert_eq!(
            bus("ethernet", &["tun"], &[ready, missing()]).status,
            Readiness::Ready
        );
        let bus = bus("ethernet", &["tun"], &[denied, missing()]);
        assert_eq!(bus.checks, ["tun", "elevation"]);
        assert_eq!(bus.status, Readiness::Unavailable);
    }

    #[test]
    fn finds_the_topmost_mount_and_decodes_escaped_paths() {
        let entries = "1 0 0:1 / / rw - ext4 /dev/disk rw\n\
                       2 1 0:2 / /dev/pts ro - devpts devpts rw\n\
                       3 1 0:3 / /dev/pts rw - devpts devpts rw\n\
                       4 1 0:4 / /custom\\040config ro - configfs configfs ro";
        assert_eq!(
            mount_for(entries, Path::new("/dev/pts")),
            Some(("devpts", "rw"))
        );
        assert_eq!(
            mount_for(entries, Path::new("/custom config/gpio-sim")),
            Some(("configfs", "ro"))
        );
    }
    #[test]
    fn blocked_json_is_a_single_versioned_object_with_stable_ids() {
        let fake = FakeHost::new();
        let report = inspect(&fake.0, Some(Path::new("absent.yaml")));
        let stdout = serde_json::to_string(&report).expect("serialize report");
        let json: serde_json::Value =
            serde_json::from_str(&stdout).expect("one JSON object on stdout");
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["status"], "blocked");
        let checks = json["checks"].as_array().expect("checks array");
        let ids = checks
            .iter()
            .map(|check| check["id"].as_str().expect("check ID"))
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            [
                "os",
                "architecture",
                "cuse",
                "fuse3",
                "i2c_adapter",
                "spi_adapter",
                "gpio_sim",
                "configfs",
                "gpio_adapter",
                "pty",
                "uart_adapter",
                "tun",
                "ethernet_adapter",
                "elevation",
                "runtime_config",
                "device_store",
            ]
        );
        for check in checks {
            assert_eq!(check.as_object().expect("check object").len(), 6);
            assert!(check["title"].is_string());
            assert!(check["detail"].is_string());
            assert!(check["required"].is_boolean());
            if check["status"] == "ok" {
                assert!(check["fix"].is_null());
            } else {
                assert!(check["fix"].is_string());
            }
        }
        let buses = json["buses"].as_array().expect("buses array");
        assert_eq!(
            buses
                .iter()
                .map(|bus| bus["id"].as_str().expect("bus ID"))
                .collect::<Vec<_>>(),
            ["spi", "i2c", "gpio", "uart", "ethernet"]
        );
        for bus in buses {
            for check in bus["checks"].as_array().expect("bus decision inputs") {
                assert!(ids.contains(&check.as_str().expect("check ID")));
            }
        }
    }
}

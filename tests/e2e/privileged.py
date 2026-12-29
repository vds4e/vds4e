#!/usr/bin/env python3
"""Checks the device nodes of a root server: owner, lifetime, recovery and restart.

usage: sudo tests/e2e/privileged.py [--bin-dir DIR] [--user NAME] [--fail-on-skip]

--bin-dir DIR    use built programs, for example /usr/bin, instead of building them
--user NAME      unprivileged user that owns the nodes (default: the user of sudo)
--fail-on-skip   also return 1 when a check was skipped

The server runs like the packaged unit, but in its own network namespace and with
all files in a temporary directory. Exit: 0 passed, 1 failed, 2 could not run.
"""
import argparse
import ctypes
import grp
import json
import os
import pwd
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
CONFIGFS = Path("/sys/kernel/config/gpio-sim")
API = "http://127.0.0.1:18080/api/v1"
HELPERS = {"SPI_CUSE": "vds4e-spi-cuse", "I2C_CUSE": "vds4e-i2c-cuse", "GPIO_SIM": "vds4e-gpio-sim",
           "UART_PTY": "vds4e-uart-pty", "ETHERNET_TAP": "vds4e-ethernet-tap"}
PACKAGES = {"i2c": "bosch-bme280", "spi": "generic-spidev", "gpio": "generic-gpio-bank",
            "uart": "generic-uart-responder", "ethernet": "ethernet-icmp-host"}
DEVICES = PACKAGES | {"gpio": "generic-gpio-bank-32"}
NOBODY = 65534
results = {"PASS": 0, "FAIL": 0, "SKIP": 0}


class Skip(Exception):
    """The check cannot run here."""


def check(name, function, *arguments):
    status, detail = "PASS", ""
    try:
        function(*arguments)
    except Skip as reason:
        status, detail = "SKIP", f": {reason}"
    except Exception as error:  # one broken check must not hide the others
        status, detail = "FAIL", f": {error}"
    results[status] += 1
    print(f"{status}  {name}{detail}", flush=True)
    return status == "PASS"


def expect(condition, message):
    if not condition:
        raise AssertionError(message)


def wait_for(condition, seconds, what):
    deadline = time.monotonic() + seconds
    while not condition():
        expect(time.monotonic() < deadline, f"timed out waiting for {what}")
        time.sleep(0.1)


def run(command, user=None, data=None):
    """Runs a program as root, or as (uid, gid, groups), and returns its output."""
    if shutil.which(str(command[0])) is None:
        raise Skip(f"{command[0]} is not installed")
    identity = {} if user is None else dict(zip(("user", "group", "extra_groups"), user))
    done = subprocess.run([str(part) for part in command], input=data, timeout=30, cwd="/",
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **identity)
    output = done.stdout.decode("latin-1").strip()
    expect(done.returncode == 0, f"{command[0]} returned {done.returncode}: {output}")
    return output


def api(path, body=None, method="POST"):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(API + path, data, {"content-type": "application/json"}, method=method)
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise RuntimeError(error.read().decode(errors="replace")) from error


class Bench:
    def __init__(self):
        self.work = self.server = self.numbers = None
        self.modules = []
        self.name = f"e2e-{os.getpid()}"
        self.chip_dir = None

    def prepare(self, bin_dir, user):
        self.work = Path(tempfile.mkdtemp(prefix="vds4e-e2e-"))
        self.work.chmod(0o755)  # other users run the copied tools
        (self.work / "bin").mkdir(mode=0o755)
        for name in ("vds-server", "bme280_read", "uart_ping", *HELPERS.values()):
            shutil.copy(bin_dir / name, self.work / "bin")
            (self.work / "bin" / name).chmod(0o755)
        packages = "".join(f"  - {REPO}/device-models/examples/{name}\n" for name in PACKAGES.values())
        (self.work / "server.yaml").write_text(
            "schema_version: 1\nserver: { control_address: '127.0.0.1:18080' }\n"
            f"data_plane: {{ unix_socket: {self.work}/vds4e.sock }}\nobservability: {{ log_level: info }}\n"
            f"event_store: {{ enabled: true }}\ndevice_packages:\n{packages}")
        home = self.work / "home"
        home.mkdir(mode=0o700)
        # A clean environment: SUDO_UID would take precedence over VDS4E_DEVICE_UID.
        self.environment = {
            "PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "HOME": str(home), "VDS4E_DEVICE_UID": str(user.pw_uid),
            "VDS4E_DEVICE_STORE": str(home / "devices"), "VDS4E_ADAPTER_STATE": str(home / "adapters.json"),
            "VDS4E_FLOW_STATE": str(home / "flows"),
            **{f"VDS4E_{key}_EXECUTABLE": str(self.work / "bin" / name) for key, name in HELPERS.items()}}
        self.numbers = next(n for n in range(90, 1000) if not any(
            os.path.lexists(path) for path in (f"/dev/i2c-{n}", f"/dev/spidev{n}.0")))

    def module(self, name, marker):
        """Loads a kernel module if needed; it is unloaded again at the end."""
        if not marker.exists():
            done = subprocess.run(["modprobe", name], capture_output=True, text=True)
            if done.returncode != 0:
                return f"no kernel module {name}"
            self.modules.append(name)
        return None if marker.exists() else f"{marker} is missing"

    def start(self):
        with open(self.work / "server.log", "ab") as log:
            self.server = subprocess.Popen(
                [self.work / "bin/vds-server", "--config", self.work / "server.yaml"], env=self.environment,
                cwd=self.work / "home", stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)

        def ready():
            expect(self.server.poll() is None, "the server ended during its start")
            try:
                return api("/health", method="GET")
            except (OSError, RuntimeError):
                return False
        wait_for(ready, 20, "the server")

    def restart(self, signal_number, buses):
        self.server.send_signal(signal_number)
        self.server.wait(30)
        self.start()
        wait_for(lambda: all(self.adapter(bus)["state"] in ("loaded", "error") for bus in buses), 60, "the adapters")

    def adapter(self, bus):
        return next(item for item in api("/adapters", method="GET") if item["id"] == f"{self.name}-{bus}")

    def load(self, bus):
        adapter = f"{self.name}-{bus}"
        if bus == "gpio":
            chip_dir = CONFIGFS / f"vds4e-{adapter}"
            expect(not chip_dir.exists(), f"{chip_dir} already exists")
            self.chip_dir = chip_dir
        size = {"line_count": 32} if bus == "gpio" else {"bus_number": self.numbers}
        api("/adapters", {"id": adapter, "name": f"E2E {bus}", "bus_type": bus, **size})
        api(f"/adapters/{adapter}/bindings", {"device_id": DEVICES[bus], "endpoint": 0x76 if bus == "i2c" else 0})
        api(f"/adapters/{adapter}/load")

    def path(self, bus):
        adapter = self.adapter(bus)
        expect(adapter["state"] == "loaded", f"adapter is {adapter['state']}: {adapter['error']}")
        return adapter["bindings"][0]["device_path"]

    def use(self, bus, user):
        """Exchanges data with the virtual device through standard programs."""
        path = self.path(bus)
        if bus == "i2c":  # the example starts a forced-mode measurement
            output, wanted = run([self.work / "bin/bme280_read", path, "0x76"], user), "Temperature: 25.08 degC"
        elif bus == "spi":
            output = run(["spi-pipe", "-d", path, "-b", "4", "-n", "1"], user, b"\xa0\0\0\0")
            wanted = "\xde\xad\xbe\xef"
        elif bus == "gpio":
            chip = ["-c", path] if "(libgpiod) v2" in run(["gpioget", "--version"]) else [path]
            output, wanted = run(["gpioget", *chip, "16"], user), ""
        elif bus == "uart":
            output, wanted = run([self.work / "bin/uart_ping", path], user), "PONG"
        else:
            run(["ip", "address", "replace", "192.0.2.1/24", "dev", path])
            run(["ip", "link", "set", path, "up"])
            output, wanted = run(["ping", "-c", "3", "-i", "0.3", "-W", "2", "192.0.2.2"]), " 0% packet loss"
        expect(wanted in output, f"unexpected output: {output!r}")

    def refuses(self, bus):
        path = self.path(bus)
        done = subprocess.run(["dd", f"if={path}", "count=0"], capture_output=True, text=True,
                              user=NOBODY, group=NOBODY, extra_groups=[], env={"LC_ALL": "C"})
        expect("Permission denied" in done.stderr, f"another user can open {path}")

    def owned_by(self, bus, uid, gid):
        status = os.stat(self.path(bus))
        found = (stat.S_ISCHR(status.st_mode), status.st_uid, status.st_gid, oct(status.st_mode & 0o777))
        expect(found == (True, uid, gid, "0o660"), f"found {found}")

    def recover(self, bus, user):
        for pid in self.adapter(bus)["daemon_pids"]:
            os.kill(pid, signal.SIGKILL)
        wait_for(lambda: self.adapter(bus)["state"] == "error", 10, "the error state")
        if bus == "gpio":
            expect(self.chip_dir.exists(), "nothing was left to recover")
        api(f"/adapters/{self.name}-{bus}/load")
        self.use(bus, user)

    def unload(self, bus):
        path = self.path(bus)
        pids = self.adapter(bus)["daemon_pids"]
        api(f"/adapters/{self.name}-{bus}/unload")
        node = Path("/sys/class/net", path) if bus == "ethernet" else Path(path)
        wait_for(lambda: not node.exists(), 5, f"the end of {path}")
        expect(not any(Path(f"/proc/{pid}").exists() for pid in pids), "a helper still runs")
        expect(bus != "gpio" or not self.chip_dir.exists(), f"{self.chip_dir} is left")

    def helpers(self):
        """Processes started from the private directory, also those of a killed server."""
        found = []
        for process in Path("/proc").glob("[0-9]*"):
            try:
                if os.readlink(process / "exe").startswith(f"{self.work}/bin/"):
                    found.append(int(process.name))
            except OSError:
                pass
        return found

    def clean(self):
        if self.work is None:
            return
        if self.server is not None and self.server.poll() is None:
            self.server.terminate()
            try:
                self.server.wait(30)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait()
        for number in (signal.SIGTERM, signal.SIGKILL):
            for pid in self.helpers():
                try:
                    os.kill(pid, number)
                except ProcessLookupError:
                    pass
            deadline = time.monotonic() + 3
            while self.helpers() and time.monotonic() < deadline:
                time.sleep(0.1)
        if self.chip_dir is not None and self.chip_dir.exists():  # left by a killed GPIO helper
            (self.chip_dir / "live").write_text("0")
            for directory, _, _ in os.walk(self.chip_dir, topdown=False):
                os.rmdir(directory)
        for name in reversed(self.modules):
            if subprocess.run(["rmmod", name], capture_output=True).returncode != 0:
                print(f"note: kernel module {name} is in use and stays loaded")
        shutil.rmtree(self.work)


def run_checks(bench, user):
    owner = (user.pw_uid, user.pw_gid, [])  # without groups, so only the node owner counts
    try:
        group = grp.getgrnam("vds4e").gr_gid
    except KeyError:
        group = None
    missing = {"i2c": bench.module("cuse", Path("/sys/class/misc/cuse")),
               "gpio": bench.module("gpio-sim", CONFIGFS), "uart": None}
    missing["spi"] = missing["i2c"]
    missing["ethernet"] = None if Path("/dev/net/tun").exists() else "no /dev/net/tun"
    run(["ip", "link", "set", "lo", "up"])
    bench.start()

    loaded = []
    for bus in ("i2c", "spi", "gpio", "uart", "ethernet"):
        def load(bus=bus):
            if missing[bus]:
                raise Skip(missing[bus])
            bench.load(bus)
        if check(f"{bus}: load through the API", load):
            loaded.append(bus)
    loaded_at = time.monotonic()
    nodes = [bus for bus in loaded if bus != "ethernet"]  # a TAP interface has no owner

    for bus in nodes:
        check(f"{bus}: owner and mode 0660", bench.owned_by, bus, user.pw_uid, user.pw_gid if group is None else group)
        check(f"{bus}: {user.pw_name} uses the node without sudo", bench.use, bus, owner)
        check(f"{bus}: another user is refused", bench.refuses, bus)

        def member(bus=bus):
            if group is None:
                raise Skip("the group vds4e does not exist")
            bench.use(bus, (NOBODY, NOBODY, [group]))
        check(f"{bus}: a member of vds4e uses the node", member)
    time.sleep(max(0, loaded_at + 20 - time.monotonic()))
    for bus in loaded:
        check(f"{bus}: usable 20 s after loading", bench.use, bus, owner)
    for bus in loaded:
        check(f"{bus}: load again after kill -9 of the helper", bench.recover, bus, owner)
    for title, number in (("restart", signal.SIGTERM), ("restart after kill -9 of the server", signal.SIGKILL)):
        if check(f"server: {title}", bench.restart, number, loaded):
            for bus in loaded:
                check(f"{bus}: usable after the {title}", bench.use, bus, owner)
    # What sudo and pkexec set for run.sh; their prompts are not covered.
    del bench.environment["VDS4E_DEVICE_UID"]
    for variable in ("SUDO_UID", "PKEXEC_UID"):
        bench.environment[variable] = str(user.pw_uid)
        if check(f"server: restart with {variable}", bench.restart, signal.SIGTERM, loaded):
            for bus in nodes:
                check(f"{bus}: owner from {variable}", bench.owned_by, bus, user.pw_uid, user.pw_gid)
        del bench.environment[variable]
    for bus in loaded:
        check(f"{bus}: unload leaves nothing behind", bench.unload, bus)


def build(user):
    """Builds as the user, so that no file of the repository belongs to root."""
    work = REPO / "build/e2e-privileged"
    environment = {"PATH": f"{user.pw_dir}/.cargo/bin:/usr/local/bin:/usr/bin:/bin",
                   "HOME": user.pw_dir, "WORK": str(work), "SKIP_SPIDEV_TEST": "1"}
    subprocess.run([REPO / "tests/e2e/drdy/build-binaries.sh"], check=True, env=environment, cwd=REPO,
                   user=user.pw_uid, group=user.pw_gid, extra_groups=os.getgrouplist(user.pw_name, user.pw_gid))
    return work / "bin"


def interrupt(number, _frame):
    ignore_signals()  # the cleanup must not be interrupted
    raise KeyboardInterrupt(signal.Signals(number).name)


def ignore_signals():
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, signal.SIG_IGN)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--user", default=os.environ.get("SUDO_USER"))
    parser.add_argument("--fail-on-skip", action="store_true")
    options = parser.parse_args()
    if os.geteuid() != 0:
        parser.exit(2, "run this script with sudo\n")
    try:
        user = pwd.getpwnam(options.user or "root")
    except KeyError:
        parser.error(f"no user {options.user}")
    if user.pw_uid == 0:
        parser.error("name an unprivileged user with --user")

    bench = Bench()
    status = 2
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, interrupt)
    try:
        bin_dir = options.bin_dir or build(user)
        # A private network: no port or interface can clash with the host.
        if ctypes.CDLL(None, use_errno=True).unshare(0x40000000) != 0:  # CLONE_NEWNET
            raise OSError(ctypes.get_errno(), "cannot create a network namespace")
        bench.prepare(bin_dir, user)
        run_checks(bench, user)
        status = 1 if results["FAIL"] or (options.fail_on_skip and results["SKIP"]) else 0
    except KeyboardInterrupt as reason:
        print(f"\ninterrupted by {reason}")
        status = 130
    except Exception as error:
        print(f"cannot run the checks: {error}")
    finally:
        ignore_signals()
        if status in (1, 2) and bench.work and (bench.work / "server.log").exists():
            log = (bench.work / "server.log").read_text(errors="replace").splitlines()
            print("last warnings of the server:", *[line for line in log if '"INFO"' not in line][-15:], sep="\n  ")
        bench.clean()
    print("  ".join(f"{name} {count}" for name, count in results.items()))
    return status


if __name__ == "__main__":
    sys.exit(main())

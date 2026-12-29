"""Tests how run.sh takes over from the packaged service, with stub commands."""

import fcntl
import os
import pathlib
import pty
import shutil
import signal
import subprocess
import tempfile
import termios
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SYSTEMCTL = """#!/bin/sh
case "$1" in
  show) if [ -e "$STATE/active" ]; then echo active; else echo inactive; fi ;;
  stop) echo stop >> "$STATE/calls"; rm "$STATE/active"; sleep "$STOP_SECONDS" ;;
  start) echo start >> "$STATE/calls"; : > "$STATE/active" ;;
esac
"""
# As with real authorization, nothing may ask for it after the start.
SUDO = """#!/bin/sh
[ "$1" != -v ] || exit 0
[ "$1" != modprobe ] || exit 0
[ ! -e "$STATE/calls" ] || { echo "late sudo" >> "$STATE/calls"; exit 1; }
exec "$@"
"""
# Like dev.sh: a server inherits the lock and ends shortly after the script.
DEV = """#!/bin/bash
exec 9>"$TMPDIR/vds4e-dev-$UID.lock"
flock -n 9 || exit 9
trap 'exit 130' INT TERM
(trap '' INT TERM HUP; tail --pid=$$ -s 0.1 -f /dev/null; sleep 0.5; echo "server ended" >> "$STATE/calls") &
echo "dev ${VDS_WEB_PORT:-default} ${VDS_CONTROL_PORT:-default}" >> "$STATE/calls"
[ -z "$WAIT" ] || { sleep 30 9>&- & wait $!; }
exit 3
"""
TAKEOVER = ["stop", "dev 8090 8091", "server ended", "start"]


class Workspace(unittest.TestCase):
    def setUp(self):
        self.directory = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.directory)
        shutil.copy(ROOT / "run.sh", self.directory)
        for name, text in {"systemctl": SYSTEMCTL, "sudo": SUDO, "dev.sh": DEV}.items():
            path = self.directory / name
            path.write_text(text)
            path.chmod(0o755)
        self.config = self.directory / "service.yaml"
        self.config.write_text("server:\n  control_address: 127.0.0.1:8090\n")

    def start(self, terminal=None, **variables):
        environment = {k: v for k, v in os.environ.items() if not k.startswith("VDS")}
        environment |= {
            "PATH": f"{self.directory}:{os.environ['PATH']}",
            "STATE": str(self.directory),
            "TMPDIR": str(self.directory),
            "VDS4E_SERVICE_CONFIG": str(self.config),
            "STOP_SECONDS": "0",
            "WAIT": "",
        }

        def attach():
            if terminal is not None:
                fcntl.ioctl(terminal, termios.TIOCSCTTY, 0)

        output = subprocess.DEVNULL if terminal is None else terminal
        return subprocess.Popen(
            [self.directory / "run.sh"],
            env=environment | variables,
            stdin=output,
            stdout=output,
            stderr=output,
            start_new_session=True,
            preexec_fn=attach,
        )

    def calls(self):
        path = self.directory / "calls"
        return path.read_text().splitlines() if path.exists() else []

    def wait_for(self, call):
        deadline = time.monotonic() + 15
        while call not in self.calls():
            self.assertLess(time.monotonic(), deadline, self.calls())
            time.sleep(0.01)

    def activate(self):
        (self.directory / "active").touch()

    def assert_taken_over(self):
        self.wait_for("start")
        self.assertEqual(self.calls(), TAKEOVER)

    def test_the_service_starts_again_after_the_workspace(self):
        self.activate()
        self.assertEqual(self.start().wait(15), 3)
        self.assert_taken_over()

    def test_ctrl_c_and_its_repetition(self):
        self.activate()
        process = self.start(WAIT="1")
        self.wait_for("dev 8090 8091")
        for _ in range(2):
            os.killpg(process.pid, signal.SIGINT)
        self.assertEqual(process.wait(15), 130)
        self.assert_taken_over()

    def test_a_signal_to_the_script_ends_the_workspace(self):
        for number in (signal.SIGTERM, signal.SIGKILL):
            with self.subTest(number):
                (self.directory / "calls").unlink(missing_ok=True)
                self.activate()
                process = self.start(WAIT="1")
                self.wait_for("dev 8090 8091")
                process.send_signal(number)
                process.wait(15)
                self.assert_taken_over()

    def test_a_closed_terminal(self):
        self.activate()
        master, terminal = pty.openpty()
        process = self.start(terminal=terminal, WAIT="1")
        os.close(terminal)
        self.wait_for("dev 8090 8091")
        os.close(master)
        process.wait(15)
        self.assert_taken_over()

    def test_an_interrupted_stop_is_undone(self):
        self.activate()
        process = self.start(STOP_SECONDS="5")
        self.wait_for("stop")
        os.killpg(process.pid, signal.SIGINT)
        process.wait(15)
        self.wait_for("start")
        self.assertEqual(self.calls(), ["stop", "start"])

    def test_a_stopped_service_stays_stopped(self):
        self.assertEqual(self.start().wait(15), 3)
        self.wait_for("server ended")
        time.sleep(0.5)
        self.assertEqual(self.calls(), ["dev 8090 8091", "server ended"])

    def test_the_port_can_be_chosen_and_has_a_default(self):
        self.assertEqual(self.start(VDS_CONTROL_PORT="9000").wait(15), 3)
        self.wait_for("server ended")
        self.config.unlink()
        self.assertEqual(self.start().wait(15), 3)
        self.wait_for("dev default default")
        deadline = time.monotonic() + 15
        while self.calls().count("server ended") < 2:
            self.assertLess(time.monotonic(), deadline)
            time.sleep(0.01)
        self.assertEqual(self.calls()[::2], ["dev 8090 9000", "dev default default"])


if __name__ == "__main__":
    unittest.main()

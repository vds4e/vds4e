"""Tests how run.sh takes over from the packaged service, with stub commands."""

import fcntl
import os
import pathlib
import pty
import shutil
import subprocess
import tempfile
import termios
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SYSTEMCTL = """#!/bin/sh
case "$1" in
  show) if [ -e "$STATE/active" ]; then echo active; else echo inactive; fi ;;
  stop) echo stop >> "$STATE/calls"; rm "$STATE/active" ;;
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
echo "dev $VDS_WEB_PORT $VDS_CONTROL_PORT" >> "$STATE/calls"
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
        (self.directory / "active").touch()

    def start(self, terminal=subprocess.DEVNULL, **variables):
        environment = {k: v for k, v in os.environ.items() if not k.startswith("VDS")}
        environment |= {
            "PATH": f"{self.directory}:{os.environ['PATH']}",
            "STATE": str(self.directory),
            "TMPDIR": str(self.directory),
            "VDS4E_SERVICE_CONFIG": str(self.config),
            "WAIT": "",
        }

        def attach():
            if terminal != subprocess.DEVNULL:
                fcntl.ioctl(terminal, termios.TIOCSCTTY, 0)

        return subprocess.Popen(
            [self.directory / "run.sh"],
            env=environment | variables,
            stdin=terminal,
            stdout=terminal,
            stderr=terminal,
            start_new_session=True,
            preexec_fn=attach,
        )

    def wait_for(self, *calls):
        path = self.directory / "calls"
        deadline = time.monotonic() + 15
        while (found := path.read_text().splitlines() if path.exists() else []) != list(calls):
            self.assertLess(time.monotonic(), deadline, found)
            time.sleep(0.01)

    def test_the_service_starts_again_after_the_workspace(self):
        self.assertEqual(self.start().wait(15), 3)
        self.wait_for(*TAKEOVER)

    def test_a_closed_terminal(self):
        master, terminal = pty.openpty()
        process = self.start(terminal, WAIT="1")
        os.close(terminal)
        self.wait_for(*TAKEOVER[:2])
        os.close(master)
        process.wait(15)
        self.wait_for(*TAKEOVER)


if __name__ == "__main__":
    unittest.main()

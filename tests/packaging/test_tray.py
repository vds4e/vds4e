#!/usr/bin/env python3
"""Tests the tray's logic with stubbed GTK modules, so no display is needed."""

import importlib.util
from importlib.machinery import SourceFileLoader
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest import mock

TRAY = Path(__file__).resolve().parents[2] / "packaging/debian/vds4e-tray"
SUDO = ["/usr/bin/sudo", "-n", "-k"]
SYSTEMCTL = ["/usr/bin/systemctl", "--no-pager"]


def load_tray():
    gi = types.ModuleType("gi")
    gi.require_version = lambda _name, _version: None
    repository = types.ModuleType("gi.repository")
    repository.AyatanaAppIndicator3 = mock.MagicMock()
    repository.Gio = mock.MagicMock()
    repository.GLib = mock.MagicMock()
    repository.GLib.Error = type("Error", (Exception,), {})
    repository.Gtk = mock.MagicMock()
    # Tray derives from this class.
    repository.Gtk.Application = type("Application", (), {"__init__": lambda self, **_options: None})
    loader = SourceFileLoader("vds4e_tray", str(TRAY))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    with mock.patch.dict(sys.modules, {"gi": gi, "gi.repository": repository}), \
            mock.patch.object(sys, "dont_write_bytecode", True):
        loader.exec_module(module)
    return module


tray = load_tray()


class WorkbenchUrl(unittest.TestCase):
    def url(self, text):
        with tempfile.TemporaryDirectory() as directory:
            config = Path(directory) / "vds-server.yaml"
            config.write_text(text, encoding="utf-8")
            with mock.patch.object(tray, "CONFIG", config):
                return tray.workbench_url()

    def test_addresses(self):
        for address, expected in {
            "127.0.0.1:8080": "http://127.0.0.1:8080/",
            "192.168.1.5:9000": "http://192.168.1.5:9000/",
            "0.0.0.0:8090": "http://127.0.0.1:8090/",
            "[::]:8080": "http://[::1]:8080/",
            "[fd00::5]:8080": "http://[fd00::5]:8080/",
        }.items():
            with self.subTest(address=address):
                self.assertEqual(self.url(f"server: {{ control_address: '{address}' }}"), expected)

    def test_default_address(self):
        self.assertEqual(self.url("schema_version: 1"), "http://127.0.0.1:8080/")

    def test_invalid_addresses(self):
        for address in ("127.0.0.1:0", "127.0.0.1:65536", "127.0.0.1", "example.com:80", "127.0.0.1:x"):
            with self.subTest(address=address), self.assertRaises(ValueError):
                self.url(f"server: {{ control_address: '{address}' }}")


class ServiceProperties(unittest.TestCase):
    def test_parses_systemctl_output(self):
        self.assertEqual(
            tray.service_properties("LoadState=loaded\nActiveState=active\nnoise\nX=a=b\n"),
            {"LoadState": "loaded", "ActiveState": "active", "X": "a=b"},
        )
        self.assertEqual(tray.service_properties(""), {})


class Systemctl(unittest.TestCase):
    def commands(self, arguments, authorized):
        """Returns the commands run when the sudo rule is present or absent."""
        commands = []

        def run_command(command, callback):
            commands.append(command)
            if "-l" in command:
                callback(authorized, "", "")

        with mock.patch.object(tray, "run_command", run_command):
            tray.systemctl(arguments, lambda *_result: None)
        return commands

    def test_status_never_uses_sudo(self):
        self.assertEqual(
            self.commands(tray.STATUS_ARGUMENTS, True),
            [[*SYSTEMCTL, *tray.STATUS_ARGUMENTS, "vds4e.service"]],
        )

    def test_actions_use_the_authorized_command(self):
        rule = TRAY.with_name("vds4e-tray-authorize").read_text(encoding="utf-8")
        for action in ("start", "stop", "restart"):
            command = [*SYSTEMCTL, action, "vds4e.service"]
            with self.subTest(action=action):
                self.assertEqual(
                    self.commands([action], True),
                    [[*SUDO, "-l", "--", *command], [*SUDO, "--", *command]],
                )
                # sudo compares the whole command line with the rule.
                self.assertIn(" ".join(command), rule)

    def test_actions_fall_back_to_the_desktop_prompt(self):
        self.assertEqual(
            self.commands(["stop"], False)[1:], [[*SYSTEMCTL, "stop", "vds4e.service"]]
        )


class StatusLabel(unittest.TestCase):
    def label(self, success, output):
        application = tray.Tray()
        application.render_status = mock.Mock()
        application.status_read(success, output, "")
        application.render_status.assert_called_once()
        return application.state, application.render_status.call_args.args[0]

    def test_labels(self):
        for success, output, expected in (
            (True, "LoadState=loaded\nActiveState=active\nSubState=running", ("active", "Running")),
            (True, "LoadState=loaded\nActiveState=failed\nSubState=failed", ("failed", "Failed")),
            (True, "LoadState=loaded\nActiveState=activating\nSubState=auto-restart", ("activating", "Restarting")),
            (True, "LoadState=loaded\nActiveState=other", ("other", "Unknown")),
            (True, "LoadState=not-found\nActiveState=inactive", ("not-found", "Unavailable")),
            (False, "", ("unknown", "Unavailable")),
        ):
            with self.subTest(output=output):
                self.assertEqual(self.label(success, output), expected)


if __name__ == "__main__":
    unittest.main()

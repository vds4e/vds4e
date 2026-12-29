#!/usr/bin/env python3
"""Tests the tray's logic with stubbed GTK modules, so no display is needed."""

import importlib.util
from importlib.machinery import SourceFileLoader
from pathlib import Path
import sys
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

    def test_only_authorized_actions_use_sudo(self):
        self.assertEqual(
            self.commands(tray.STATUS_ARGUMENTS, True),
            [[*SYSTEMCTL, *tray.STATUS_ARGUMENTS, "vds4e.service"]],
        )
        rule = TRAY.with_name("vds4e-tray-authorize").read_text(encoding="utf-8")
        for action in ("start", "stop", "restart"):
            command = [*SYSTEMCTL, action, "vds4e.service"]
            check = [*SUDO, "-l", "--", *command]
            self.assertEqual(self.commands([action], True), [check, [*SUDO, "--", *command]])
            # Without the rule, systemctl itself asks on the desktop.
            self.assertEqual(self.commands([action], False), [check, command])
            # sudo compares the whole command line with the rule.
            self.assertIn(" ".join(command), rule)


if __name__ == "__main__":
    unittest.main()

"""Tests for check_docs.py and device_docs.py.

Run: python3 -m unittest discover -s tools/docs
"""

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_docs  # noqa: E402
import device_docs  # noqa: E402


def write(root: Path, name: str, text: str) -> None:
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def quietly(function, *arguments):
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        return function(*arguments)


class TreeTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)


class CheckDocsTest(TreeTest):
    def messages(self):
        return [str(finding) for finding in check_docs.check(self.root)[0]]

    def test_reports_links_images_and_anchors_with_lines(self):
        write(self.root, "a.md", "# A\n[ok](b.md#title)\n[bad](none.md)\n![i](none.png)\n"
                                 "[anchor](b.md#nope)\n<img src=\"gone.svg\">\n")
        write(self.root, "b.md", "# Title\n")
        self.assertEqual(self.messages(), [
            "a.md:3: broken link: none.md",
            "a.md:4: missing image: none.png",
            "a.md:5: bad link anchor: b.md#nope",
            "a.md:6: missing image: gone.svg",
        ])


class DeviceDocsTest(TreeTest):
    def setUp(self):
        super().setUp()
        self.package = self.root / "device-models/examples/x"
        write(self.package, "device-package.yaml", """
metadata: { id: x, display_name: X, version: 1.0.0 }
spec:
  bus: { type: i2c, options: { default_address: 0x50 } }
  runtime: { driver: generic-i2c-register, model: model/device.yaml }
""")
        registers = "\n".join(
            f"    - {{ name: cal_{i}, address: {i}, width_bits: 8, reset_value: {i}, access: ro }}"
            for i in range(40))
        write(self.package, "model/device.yaml", f"""
device:
  id: x
  registers:
{registers}
  faults:
    - {{ id: f, target: {{ command: i2c_read }}, trigger: {{ first_n: 1 }}, action: {{ type: drop }} }}
""")

    def run_tool(self, *flags):
        return quietly(device_docs.main, ["--root", str(self.root), *flags])

    def test_preserves_hand_written_text_and_detects_drift(self):
        readme = self.package / "README.md"
        readme.write_text(f"# X\n\nbefore\n\n{device_docs.BEGIN}\nold\n{device_docs.END}\n\nafter\n")
        self.assertEqual(self.run_tool("--check"), 1)
        self.assertIn("old", readme.read_text())
        self.assertEqual(self.run_tool(), 0)
        text = readme.read_text()
        self.assertTrue(text.startswith("# X\n\nbefore\n\n"))
        self.assertTrue(text.endswith(f"{device_docs.END}\n\nafter\n"))
        self.assertIn("`cal_0` to `cal_39` (40)", text)
        self.assertIn("first_n 1", text)
        self.assertEqual(self.run_tool("--check"), 0)


if __name__ == "__main__":
    unittest.main()

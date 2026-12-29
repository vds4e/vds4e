#!/usr/bin/env bash
# Tests the Debian packaging without root and without changing the host.
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
for test in authorize maintainer-scripts; do
    bash "$root/tests/packaging/$test.sh"
done
python3 "$root/tests/packaging/test_tray.py"
python3 "$root/tests/packaging/test_workspace.py"

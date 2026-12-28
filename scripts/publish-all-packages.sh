#!/usr/bin/env bash
# Publishes every bundled example package. Safe to rerun: a version that is
# already published is skipped, and `vds-cli` refuses to replace it with
# different content.
#
# usage: scripts/publish-all-packages.sh [owner]   (default owner: vds4e)
#
# VDS4E_REGISTRY replaces ghcr.io (for a test registry), VDS4E_CLI an existing
# vds-cli binary.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

owner="${1:-vds4e}"
owner="${owner,,}" # registry paths are lower case
registry="${VDS4E_REGISTRY:-ghcr.io}"

# vds-cli reads the token from the environment or .env; it is never passed as an
# argument, where other local users could see it.
if [ "$registry" = ghcr.io ] && [ -z "${VDS_REGISTRY_TOKEN:-${GITHUB_TOKEN:-}}" ] &&
    ! grep -qsE '^(VDS_REGISTRY_TOKEN|GITHUB_TOKEN|CR_PAT)=.' .env; then
    echo "error: set GITHUB_TOKEN to a token with the write:packages scope" >&2
    exit 1
fi

if [ -z "${VDS4E_CLI:-}" ]; then
    cargo build --locked -p vds-cli
    VDS4E_CLI=build/rust/debug/vds-cli
fi

for package in device-models/examples/*/; do
    # The manifest is read by the same parser that loads packages:
    # "valid DevicePackage: <id> <version> (<bus>, driver <driver>)"
    summary=$("$VDS4E_CLI" device-package validate "$package")
    read -r _ _ id version _ <<<"$summary"
    "$VDS4E_CLI" device-package push "$package" \
        --target "${registry}/${owner}/vds4e-${id}:${version}"
done

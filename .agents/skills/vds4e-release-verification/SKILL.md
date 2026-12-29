---
name: vds4e-release-verification
description: Build the VDS4E Debian package from the working tree and verify structure, dependencies, binaries, configuration, packaged device models and their scenarios, web UI and checksum, without publishing. Use before a release, after packaging or install changes, or when asked whether the package is releasable.
---

# VDS4E: release verification

This never publishes: no tag, push, release or registry upload. `release.yml` also runs on a push to `main` that changes `.github/release-version`, and that run tags and publishes. Process: [Releases](../../../docs/guides/releases.md).

## Build

For a release, use the version from `[workspace.package]` in `Cargo.toml`.
For a local upgrade test, use a distinct Debian package version that sorts
after the installed version and before the next release. Record both the Debian
version and the embedded workspace version.

```shell
./configure
./build.sh
./packaging/debian/build-deb.sh <version>
```

Record the source commit and whether the tree was dirty.

## Inspect

```shell
work=$(mktemp -d)
dpkg-deb --info dist/vds4e_<version>_amd64.deb
dpkg-deb --contents dist/vds4e_<version>_amd64.deb
dpkg-deb -x dist/vds4e_<version>_amd64.deb "$work/root"
```

- **Control:** version, architecture, dependencies, conffiles.
- **Layout:** compare with `install`, `packaging/debian/build-deb.sh` and the smoke test in `.github/workflows/release.yml`. No build output, local path, `runtime-data` content or private file.
- **Dependencies:** run `ldd` on every ELF file under `usr/bin` (examples included) and map each library to `Depends` with `dpkg -S` (on merged-`/usr` hosts try both `/lib` and `/usr/lib` paths). A library present on the build host hides a missing dependency.
- **Executables:** run each extracted binary (`--help`, or its usage message).

## Exercise the packaged content

The packaged configuration uses installed paths. Work on a copy that points into the extraction, with scratch state:

```shell
export HOME="$work/home" VDS4E_DEVICE_STORE="$work/store"; mkdir -p "$HOME"
sed "s#/usr/share/vds4e#$work/root/usr/share/vds4e#g" \
  "$work/root/etc/vds4e/vds-server.yaml" > "$work/server.yaml"
"$work/root/usr/bin/vds-server" --config "$work/server.yaml" --check-config
```

1. Add every directory in `usr/share/vds4e/device-models/` to that copy's `device_packages` (the default configuration omits some) and check it again.
2. Run **every** packaged scenario with the packaged `vds-cli scenario run`, including BME280. Validation alone does not prove them.
3. Set a free `control_address` and a scratch `unix_socket`, start the packaged server with `VDS4E_WEB_ROOT="$work/root/usr/share/vds4e/web"`, request `/api/v1/health`, `/` and `/devices`, then stop it by PID.

## Checksum

The `.sha256` file must name the bare file. Copy the package and checksum into a new empty directory and run `sha256sum --check <package>.sha256` there, then exercise the checksum
parsing block from [Installing a release](../../../docs/guides/installation.md#download-and-install-the-package-manually)
against the same two files.

## GHCR status

Packages are published by a separate, manual workflow; its failure does not affect the Debian release. Read the last run with `gh run list -w publish-device-packages.yml`. Without a token, compare the answer of `https://ghcr.io/token?scope=repository:vds4e/vds4e-<id>:pull&service=ghcr.io` with that for a name that cannot exist: a token means public, `UNAUTHORIZED` suggests an existing private package, `DENIED` is also the answer for a missing one. Causes and the fix for "denied write access": [Releases](../../../docs/guides/releases.md#device-packages).

## Limits and report

Extraction does not test maintainer scripts, the systemd unit, installation on a clean system or upgrade. Test those in a disposable VM, container or chroot for each supported base, including an upgrade from the published version with an edited `/etc/vds4e/vds-server.yaml`; else list them as not verified. Never extract with `dpkg-deb -x` onto a root filesystem: it replaces the `/lib` link. Report: package name and size, checksum result, one row per check, and a release / no-release recommendation with blockers.

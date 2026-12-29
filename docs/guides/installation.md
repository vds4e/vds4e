# Install a VDS4E release

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

VDS4E publishes an `amd64` Debian package for Ubuntu 22.04, Ubuntu 24.04,
Debian 12, and derivatives that identify one of those bases in
`/etc/os-release`. The package needs glibc 2.35 or later, `libgcc-s1`, and
`libfuse3-3`. APT resolves the complete dependencies declared by each release. Use the [source build](../../README.md#from-source) on other
systems, including Debian 13 and Ubuntu releases that ship `libfuse3-4` in
place of `libfuse3-3`.

## Installer script

Install the latest release:

```sh
curl -fsSL https://vds4e.dev/install.sh | bash
```

The address redirects to `scripts/install.sh` in this repository. To review the
script and preview the installation first, run it from a checkout:

```sh
less scripts/install.sh
bash scripts/install.sh --dry-run
bash scripts/install.sh
```

The installer uses Bash, curl, coreutils, dpkg, and APT. It uses sudo for APT
when run as a non-root user. It selects the latest stable GitHub release by
default and verifies the downloaded package before calling APT. If GitHub
rate-limits the release lookup, retry later or specify a published tag with
`--version`.

Only the latest release keeps its package files. To name the version explicitly,
run:

```sh
bash scripts/install.sh --version v0.3.0
```

| Option | Effect |
| --- | --- |
| `--version VERSION` | Select a release such as `0.3.0` or `v0.3.0`. |
| `--yes` | Skip confirmation. Use this for unattended installs. |
| `--dry-run` | Download and verify the package, simulate the APT transaction, and print the privileged commands without running them. The temporary package path is removed when the script exits. |
| `--verbose` | Show download URLs, APT simulation output, and commands. |
| `--no-color` | Disable color. Setting `NO_COLOR` to any value, including an empty string, also disables it. Redirected diagnostics use plain text. |
| `--help` | Show usage and exit codes. |

The installer prompts on the controlling terminal. In CI without a terminal,
use `--yes` for an actual installation or `--dry-run` for a preview.
Unattended installation needs root or an existing sudo policy that permits
the APT commands without a password. Re-running an already installed release
succeeds without prompting. Requests for older releases are refused.

## Download and install the package manually

Choose a tag on [GitHub Releases](https://github.com/vds4e/vds4e/releases).
Use the same version for the package and its checksum. The following example
uses Bash and accepts a bare filename or a path in the checksum file.

```bash
(
  set -euo pipefail
  export LC_ALL=C
  version=0.3.0
  asset="vds4e_${version}_amd64.deb"
  url="https://github.com/vds4e/vds4e/releases/download/v$version"
  for file in "$asset" "$asset.sha256"; do
    curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fSL -o "$file" "$url/$file"
  done

  pattern='^([0-9A-Fa-f]{64})[[:blank:]]+(\*)?([^[:blank:][:cntrl:]][^[:cntrl:]]*)$'
  if IFS= read -r -d '' entry < "$asset.sha256"; then
    printf 'Invalid checksum file\n' >&2
    exit 1
  fi
  entry=${entry%$'\n'}
  if [[ ! $entry =~ $pattern ]] || [[ ${BASH_REMATCH[3]##*/} != "$asset" ]]; then
    printf 'Expected exactly one checksum for %s\n' "$asset" >&2
    exit 1
  fi
  printf '%s  %s\n' "${BASH_REMATCH[1],,}" "$asset" | sha256sum --check

  sudo apt-get -o Dpkg::Options::=--force-confdef \
    -o Dpkg::Options::=--force-confold install "./$asset"
  vds4e --check-config
)
```

## Run, upgrade, and uninstall

Run `vds4e` and open [the web workbench](http://127.0.0.1:8080/). If another
program uses port 8080, run `vds4e --control-address 127.0.0.1:8090` instead.
If `vds-cli --help` lists `doctor`, run `vds-cli doctor` for host readiness
checks. To opt into systemd service startup, run
`sudo systemctl enable --now vds4e`.

### Use the devices of the service

The service runs as root, but its device nodes belong to the user who installed
the package with `sudo`. You can run applications against them without `sudo`
right away. To let another user do so, add them to the `vds4e` system group; they
must log out and in again:

```sh
sudo usermod -aG vds4e USER
```

See [device-node permissions](spi.md#device-node-permissions). An upgrade
restarts a running service.

### Desktop service indicator

The upcoming Debian package includes **VDS4E Tray**. On a desktop with
AppIndicator or StatusNotifier support, it appears in the notification area at
login. The installer script also opens it after installation when run from your
graphical session. You can reopen it from the application menu after quitting.
GNOME Shell desktops may require the AppIndicator extension.

The menu reports the state of the systemd service and offers **Open Workbench**,
**Start Service**, **Stop Service**, **Restart Service**, and **Quit**.
System service actions can prompt for administrator authentication. An
administrator can authorize a desktop account once for password-free start,
stop and restart of this service:

```sh
sudo /usr/sbin/vds4e-tray-authorize "$(id -un)"
```

**Quit** stops the service and closes the tray application. To disable automatic
tray startup, turn off **VDS4E Tray** in your desktop's startup settings. To
disable it for all users, delete `/etc/xdg/autostart/vds4e-tray.desktop`; upgrades
do not restore it.

### Upgrading and uninstalling

To upgrade, rerun the installer with the latest stable release or a newer
explicit version. APT refreshes indexes only when its initial simulation
cannot resolve dependencies. The installer keeps modified
`/etc/vds4e/vds-server.yaml` and validates the configuration after installing
an upgrade or a fresh package. If dpkg writes a replacement, review it at
`/etc/vds4e/vds-server.yaml.dpkg-dist`. The package restarts a running service
to use the new binaries. If it does not come back, correct the configuration and
run `sudo systemctl start vds4e`. If a
source installation shadows the package in `PATH`, use `/usr/bin/vds4e` to
launch the packaged server.

Use `sudo apt-get remove vds4e` to uninstall while retaining the dpkg
conffiles. Use `sudo apt-get purge vds4e` if you also want to remove that
configuration and `/etc/default/vds4e`. Both keep the `vds4e` group, because its numeric ID could
otherwise be given to a new group while a session of a former member still holds
it. To delete the group, run `sudo groupdel vds4e` and log out its members.

The installer never loads kernel modules, enables or starts services, sends
telemetry, or edits your VDS4E configuration. It downloads from GitHub and
uses APT to install the verified package and resolve dependencies.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success, already installed, or dry run completed. |
| 1 | Unexpected local failure. |
| 2 | Invalid arguments. |
| 3 | Missing prerequisite. |
| 4 | Unsupported operating system or architecture. |
| 5 | Release lookup or download failure. |
| 6 | Invalid checksum or package metadata. |
| 7 | Confirmation declined or unavailable. |
| 8 | Downgrade refused. |
| 9 | Package status or APT operation failed. |
| 10 | The package installed, but the configuration did not validate. |
| 130 / 143 | Interrupted / terminated by signal. |

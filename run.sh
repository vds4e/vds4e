#!/usr/bin/env bash

# VDS4E development workspace launcher.
#
# Usage:
#   ./run.sh
#   VDS_WEB_PORT=4200 ./run.sh
#   VDS_WEB_HOST=127.0.0.1 ./run.sh  # Restrict access to this machine.
#
# A running vds4e service is stopped first and started again at the end.

set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ADAPTER_AUTH="${VDS4E_ADAPTER_AUTH:-sudo}"

if [[ ! -x "$ROOT_DIR/dev.sh" ]]; then
  echo "Cannot start VDS4E: dev.sh is missing or is not executable." >&2
  exit 1
fi

case "$ADAPTER_AUTH" in
  sudo)
    if ! command -v sudo >/dev/null 2>&1; then
      echo "Cannot start VDS4E with one-time adapter authorization: sudo is unavailable." >&2
      exit 1
    fi
    echo "Authorize VDS4E adapter helpers once for this development session..."
    sudo -v
    sudo modprobe cuse 2>/dev/null || true
    sudo modprobe gpio-sim 2>/dev/null || true
    export VDS4E_ADAPTER_AUTH=sudo
    ;;
  pkexec)
    export VDS4E_ADAPTER_AUTH=pkexec
    ;;
  *)
    echo "Unsupported VDS4E_ADAPTER_AUTH value: $ADAPTER_AUTH (use sudo or pkexec)." >&2
    exit 1
    ;;
esac

# The packaged service uses the same data socket and device names, so it stops
# while the workspace runs. Its port is then free for the workspace.
SERVICE=vds4e.service
SERVICE_CONFIG="${VDS4E_SERVICE_CONFIG:-/etc/vds4e/vds-server.yaml}"
DATA_SOCKET=/tmp/vds4e.sock

# The Web UI takes the address of the service. It forwards the API, which listens
# on the next port.
if [[ -r "$SERVICE_CONFIG" ]]; then
  service_port="$(sed -nE 's/^[[:space:]]*control_address:.*:([0-9]+)["'"'"']?[[:space:]]*(#.*)?$/\1/p' "$SERVICE_CONFIG" | head -n 1)"
  if [[ -n "$service_port" ]]; then
    export VDS_WEB_PORT="${VDS_WEB_PORT:-$service_port}"
    export VDS_CONTROL_PORT="${VDS_CONTROL_PORT:-$((service_port + 1))}"
  fi
fi

# Starts the service again after the workspace has ended. It runs as root in its
# own session, so it needs no password at the end and survives a closed terminal.
# The server and dev.sh hold the lock file open as long as they run.
RESTORE_SERVICE='
  tail --pid="$1" -s 0.2 -f /dev/null
  if [ -e "$2" ]; then exec 9<"$2"; flock 9; fi
  systemctl start "$3"
'
service_state="$(systemctl show --property=ActiveState --value "$SERVICE" 2>/dev/null || true)"
case "$service_state" in
  active | activating | reloading)
    echo "Stopping $SERVICE. It starts again when this workspace ends."
    # dev.sh replaces this script below and keeps its process ID. The watcher
    # starts first, so an interrupted stop is undone as well.
    "$ADAPTER_AUTH" sh -c '
      setsid --fork sh -c "$1" vds4e-restore "$2" "$3" "$4" </dev/null >/dev/null 2>&1 &&
        systemctl stop "$4"
    ' vds4e-stop "$RESTORE_SERVICE" "$$" "${TMPDIR:-/tmp}/vds4e-dev-${UID}.lock" "$SERVICE"
    ;;
esac

# Older releases leave a socket of root behind, which only root can replace.
if [[ -S "$DATA_SOCKET" && ! -O "$DATA_SOCKET" ]] &&
  listeners="$(ss -Hlx "src = $DATA_SOCKET" 2>/dev/null)" && [[ -z "$listeners" ]]; then
  "$ADAPTER_AUTH" rm -f -- "$DATA_SOCKET"
fi

exec "$ROOT_DIR/dev.sh" "$@"

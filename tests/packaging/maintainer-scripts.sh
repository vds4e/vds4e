#!/usr/bin/env bash
# Builds a package from placeholder files and checks its metadata and scripts.
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    exit 1
}

tree="$tmp/tree"
mkdir -p "$tree/build/.state" "$tree/config" "$tmp/bin"
cp -R "$root/packaging" "$tree/"
cp "$root/config/topology.example.yaml" "$tree/config/"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE" "$tree/"
touch "$tree/build/.state/.built"
cat > "$tree/install" <<'STUB'
#!/bin/sh
install -D -m 0644 /dev/null "$DESTDIR$PREFIX/share/vds4e/vds-server.example.yaml"
STUB
chmod +x "$tree/install"
ARCH=amd64 "$tree/packaging/debian/build-deb.sh" 1.0.0 >/dev/null
deb="$tree/dist/vds4e_1.0.0_amd64.deb"
dpkg-deb --control "$deb" "$tmp/control"

# Every file under /etc keeps local changes across upgrades.
dpkg-deb --contents "$deb" | awk '$1 ~ /^-/ && $6 ~ /^\.\/etc\// {print substr($6, 2)}' |
    sort > "$tmp/etc-files"
sort "$tmp/control/conffiles" | diff "$tmp/etc-files" - || fail 'conffiles does not match /etc'
grep -qx /etc/xdg/autostart/vds4e-tray.desktop "$tmp/control/conffiles" ||
    fail 'the autostart entry is not a conffile'

# Stubs replace every command that could change the host.
cat > "$tmp/bin/getent" <<'STUB'
#!/bin/sh
[ "$*" = 'group vds4e' ] && [ -e "$STATE/group" ]
STUB
cat > "$tmp/bin/groupadd" <<'STUB'
#!/bin/sh
echo "groupadd $*" >> "$STATE/calls"
: > "$STATE/group"
STUB
cat > "$tmp/bin/refuse" <<'STUB'
#!/bin/sh
echo "$(basename "$0") $*" >> "$STATE/calls"
STUB
for tool in usermod gpasswd adduser addgroup delgroup groupdel; do
    cp "$tmp/bin/refuse" "$tmp/bin/$tool"
done
cat > "$tmp/bin/systemctl" <<'STUB'
#!/bin/sh
echo "$*" >> "$STATE/systemctl"
STUB
chmod +x "$tmp/bin/"*
export STATE="$tmp/state" DPKG_ROOT="$tmp/root"
mkdir "$STATE"
unset SUDO_UID PKEXEC_UID
settings="$DPKG_ROOT/etc/default/vds4e"

run() { # run <script> <arguments...>
    : > "$STATE/calls"
    : > "$STATE/systemctl"
    PATH="$tmp/bin:$PATH" sh "$tmp/control/$1" "${@:2}" || fail "$* failed"
}

run postinst configure
[[ $(cat "$STATE/calls") == 'groupadd --system vds4e' ]] || fail 'the first installation must only create the group'
run postinst configure 0.9.0
[[ ! -s $STATE/calls ]] || fail 'an upgrade must keep the existing group'
grep -qx 'try-restart vds4e.service' "$STATE/systemctl" || fail 'an upgrade must restart a running service'
[[ ! -e $settings ]] || fail 'an installation by root must not choose a user'
SUDO_UID='1; id' run postinst configure
[[ ! -e $settings ]] || fail 'an invalid user ID must be ignored'
SUDO_UID=1000 run postinst configure
grep -qx VDS4E_DEVICE_UID=1000 "$settings" || fail 'the installing user must own the devices'
SUDO_UID=1001 run postinst configure 1.0.0
grep -qx VDS4E_DEVICE_UID=1000 "$settings" || fail 'an upgrade must keep the chosen user'
grep -qxF 'EnvironmentFile=-/etc/default/vds4e' "$root/packaging/debian/vds4e.service" ||
    fail 'the service must read the chosen user'
run postrm remove
[[ -e $settings ]] || fail 'remove must keep the chosen user'
run postrm purge
[[ ! -e $settings ]] || fail 'purge must delete the settings'
for action in remove purge; do
    run postrm "$action"
    [[ ! -s $STATE/calls && -e $STATE/group ]] || fail "$action must keep the group"
done
printf 'Debian metadata and maintainer scripts: passed\n'

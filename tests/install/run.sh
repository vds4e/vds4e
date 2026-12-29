#!/usr/bin/env bash
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
installer="$root/scripts/install.sh"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/bin" "$tmp/assets" "$tmp/package" "$tmp/package/DEBIAN"

for tool in curl sudo apt-get dpkg-query dpkg uname mktemp systemctl vds4e; do
    ln -s "$root/tests/install/stub.sh" "$tmp/bin/$tool"
done
export PATH="$tmp/bin:$PATH" FIXTURE_BIN="$tmp/bin"
# The installer prefers packaged tools in /usr/bin. Intercept them even when the
# test runner already has the package installed.
vds4e() { "$FIXTURE_BIN/vds4e" "$@"; }
vds-cli() { return 1; }
export -f vds4e vds-cli
export FIXTURE_ASSETS="$tmp/assets" FIXTURE_LOG="$tmp/calls"
export VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/os-release"

cat > "$VDS4E_INSTALL_TEST_OS_RELEASE" <<'OS'
ID=ubuntu
VERSION_ID="22.04"
OS
cat > "$tmp/ubuntu-derivative" <<'OS'
ID=linuxmint
ID_LIKE="ubuntu debian"
VERSION_ID="22"
UBUNTU_CODENAME=noble
DEBIAN_CODENAME=trixie
OS

make_deb() {
    local release=$1 package=${2:-vds4e} version=${3:-$1} arch=${4:-amd64}
    local asset="vds4e_${release}_amd64.deb"
    cat > "$tmp/package/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Architecture: $arch
Maintainer: Installer Fixture <test@example.invalid>
Depends: libc6 (>= 2.35), libgcc-s1, libfuse3-3
Description: VDS4E installer fixture
CONTROL
    dpkg-deb --root-owner-group --build "$tmp/package" "$FIXTURE_ASSETS/$asset" >/dev/null
    (cd "$FIXTURE_ASSETS" && sha256sum "$asset" > "$asset.sha256")
}

make_deb 0.1.2
make_deb 0.2.0
make_deb 1.0.0 unexpected
make_deb 1.0.1 vds4e 1.0.2
make_deb 1.0.2 vds4e 1.0.2 arm64
asset=vds4e_0.1.2_amd64.deb
checksum="$FIXTURE_ASSETS/$asset.sha256"
read -r digest _ < "$checksum"
printf '%s  /release/build/dist/%s\n' "$digest" "$asset" > "$checksum"

count=0
fail() {
    printf 'FAIL %s\n' "$*" >&2
    cat "$tmp/output" "$FIXTURE_LOG" >&2
    exit 1
}

reset_logs() {
    : > "$FIXTURE_LOG"
    : > "$FIXTURE_LOG.dirs"
    rm -f -- "$FIXTURE_LOG.updated"
}

assert_clean() {
    local dir
    while IFS= read -r dir; do
        [[ ! -e $dir ]] || fail "Temporary directory survived: $dir"
    done < "$FIXTURE_LOG.dirs"
    if grep -E -q '^Unexpected script input' "$FIXTURE_LOG"; then
        fail 'A child consumed script stdin'
    fi
}

check_case() {
    local expected=$1 title=$2 status=$3
    [[ $status == "$expected" ]] || fail "$title (expected exit $expected, got $status)"
    assert_clean
    count=$((count + 1))
    printf 'ok %02d - %s\n' "$count" "$title"
}

run_case() {
    local expected=$1 title=$2 status=0
    shift 2
    reset_logs
    # Detach from the test runner's terminal even when launched interactively.
    setsid --wait bash "$installer" "$@" >"$tmp/output" 2>&1 || status=$?
    check_case "$expected" "$title" "$status"
}

contains() {
    grep -Fq -- "$1" "$tmp/output" || fail "Missing output: $1"
}

logged() {
    grep -E -q -- "$1" "$FIXTURE_LOG" || fail "Missing call: $1"
}

no_privileged() {
    if grep -E -q '^(sudo |apt-get (update|-y))' "$FIXTURE_LOG"; then
        fail 'Unexpected privileged APT call'
    fi
}

run_case 0 'A fresh install verifies the release file and keeps the configuration' --yes
contains 'Verified vds4e_0.1.2_amd64.deb'
logged '^apt-get -y --no-remove .*--force-confdef .*--force-confold install /tmp/'
logged '^vds4e --check-config$'
if (( EUID != 0 )); then
    logged '^sudo --non-interactive DEBIAN_FRONTEND=noninteractive apt-get -y '
fi
FIXTURE_INSTALLED=0.1.2 run_case 0 'The same version is a no-op without confirmation'
no_privileged
FIXTURE_INSTALLED=0.1.2 FIXTURE_ACTIVE=1 \
    run_case 0 'An upgrade reports that the service restarts' --yes --version v0.2.0
contains 'restart the running service'
logged '^apt-get -y '
FIXTURE_INSTALLED=0.2.0 run_case 8 'A downgrade is refused' --yes --version 0.1.2
no_privileged

for invalid in '../1.2.3' 'v1.2.3/extra' $'1.2.3\n'; do
    run_case 2 "Rejects version $(printf '%q' "$invalid")" --version "$invalid"
    [[ ! -s $FIXTURE_LOG ]] || fail 'Invalid version reached a child process'
done
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/older" run_case 4 'Ubuntu 20.04 is unsupported' --yes
no_privileged
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/ubuntu-derivative" run_case 0 'Ubuntu Noble derivative' --dry-run
no_privileged
FIXTURE_DPKG_ARCH=i386 run_case 4 'Non-amd64 dpkg architecture is unsupported' --yes
no_privileged

# A package that cannot be verified is never installed.
valid="$digest  $asset"
for line in "$(printf '%064d' 0)  $asset" "bad  $asset" "$valid"$'\n'"$valid" "$digest  other.deb"; do
    printf '%s\n' "$line" > "$checksum"
    run_case 6 "Rejects checksum file $(printf '%q' "$line")" --yes
    no_privileged
done
printf '%s\n' "$valid" > "$checksum"
for version in 1.0.0 1.0.1 1.0.2; do
    run_case 6 "Package metadata mismatch in $version" --yes --version "$version"
    no_privileged
done

run_case 7 'A noninteractive install requires --yes'
no_privileged
FIXTURE_NEEDS_UPDATE=1 run_case 0 'Updates APT only when dependencies need it' --yes
logged '^apt-get update$'
logged '^apt-get -y '
FIXTURE_APT_FAIL=100 run_case 9 'APT install failure cleans up' --yes
FIXTURE_CONFIG_FAIL=1 run_case 10 'An invalid configuration after the install is reported' --yes
contains 'package is installed'
FIXTURE_TERM=1 run_case 143 'TERM cleans up the download directory' --yes

status=0
reset_logs
printf -v tty_command 'cat %q | bash' "$installer"
printf 'yes\n' | script -qefc "$tty_command" /dev/null >"$tmp/output" 2>&1 || status=$?
check_case 0 'A piped install confirms through the controlling terminal' "$status"
contains 'Install VDS4E 0.1.2 with APT? [y/N]'
logged '^apt-get -y '

# Sample the stream and check every byte near the final call.
reset_logs
size=$(wc -c < "$installer")
for offset in $(seq 0 997 "$size") $(seq $((size - 32)) $((size - 1))); do
    head -c "$offset" "$installer" | bash -s -- --yes >"$tmp/output" 2>&1 || :
    [[ ! -s $FIXTURE_LOG ]] || fail "Truncated script executed at byte $offset"
done
check_case 0 'A truncated download never runs a command' 0

printf 'PASS %d installer cases\n' "$count"

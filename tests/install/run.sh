#!/usr/bin/env bash
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
installer="$root/scripts/install.sh"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/bin" "$tmp/assets" "$tmp/package" "$tmp/package/DEBIAN"

for tool in curl sudo apt-get dpkg-query dpkg uname mktemp systemctl vds4e vds-cli; do
    ln -s "$root/tests/install/stub.sh" "$tmp/bin/$tool"
done
export PATH="$tmp/bin:$PATH" FIXTURE_BIN="$tmp/bin"
# The installer prefers packaged tools in /usr/bin. Intercept these two
# commands even when the test runner already has the package installed.
vds4e() { "$FIXTURE_BIN/vds4e" "$@"; }
vds-cli() { "$FIXTURE_BIN/vds-cli" "$@"; }
export -f vds4e vds-cli
export FIXTURE_ASSETS="$tmp/assets" FIXTURE_LOG="$tmp/calls"
export VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/os-release"
unset NO_COLOR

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
cat > "$tmp/debian-derivative" <<'OS'
ID=example
ID_LIKE='debian'
DEBIAN_CODENAME=bookworm
OS
cat > "$tmp/new-derivative" <<'OS'
ID=example
ID_LIKE='ubuntu debian'
UBUNTU_CODENAME=questing
DEBIAN_CODENAME=bookworm
OS
cat > "$tmp/unsupported" <<'OS'
ID=debian
VERSION_ID=13
OS
cat > "$tmp/older" <<'OS'
ID=ubuntu
VERSION_ID="20.04"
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

omits() {
    if grep -Fq -- "$1" "$tmp/output"; then
        fail "Unexpected output: $1"
    fi
}

logged() {
    grep -E -q -- "$1" "$FIXTURE_LOG" || fail "Missing call: $1"
}

no_privileged() {
    if grep -E -q '^(sudo |apt-get (update|-y))' "$FIXTURE_LOG"; then
        fail 'Unexpected privileged APT call'
    fi
}

run_case 0 'Help works without prerequisites' --help
contains 'Exit codes'
[[ ! -s $FIXTURE_LOG ]] || fail 'Help ran a child process'
run_case 0 'Fresh install accepts the absolute-path release checksum' --yes
contains 'Verified vds4e_0.1.2_amd64.deb'
contains 'http://127.0.0.1:8080/'
contains 'vds-server.yaml.dpkg-dist'
omits 'vds-cli doctor'
logged '^apt-get -y --no-remove .*--force-confdef .*--force-confold install /tmp/'
logged '^vds4e --check-config$'
if (( EUID != 0 )); then
    logged '^sudo --non-interactive DEBIAN_FRONTEND=noninteractive apt-get -y '
fi
[[ ! -e $FIXTURE_LOG.updated ]] || fail 'APT refreshed unnecessarily'

FIXTURE_INSTALLED=0.1.2 run_case 0 'Same version is a no-op without confirmation'
contains 'already installed'
no_privileged
omits 'Verified'
FIXTURE_INSTALLED=0.1.2 FIXTURE_ACTIVE=1 FIXTURE_DOCTOR=1 VDS4E_CONFIG=/other.yaml \
    run_case 0 'Upgrade reports active service and detects doctor' --yes --version v0.2.0
contains 'restart the running service'
contains 'vds-cli doctor'
logged '^systemctl is-active --quiet vds4e.service$'
FIXTURE_INSTALLED=0.2.0 run_case 8 'Downgrade is refused' --yes --version 0.1.2
contains 'newer than'
no_privileged

run_case 0 'Explicit numeric version bypasses latest lookup' --version 0.2.0 --dry-run
if grep -E -q '/releases/latest' "$FIXTURE_LOG"; then fail 'Explicit version queried latest'; fi
contains 'vds4e_0.2.0_amd64.deb'
no_privileged
for invalid in '' 'vv1.2.3' '1.2' '01.2.3' '1.2.3-rc.1' '../1.2.3' 'v1.2.3/extra' $'1.2.3\n'; do
    run_case 2 "Rejects version $(printf '%q' "$invalid")" --version "$invalid"
    [[ ! -s $FIXTURE_LOG ]] || fail 'Invalid version reached a child process'
done
run_case 2 'Missing version value' --version
run_case 2 'Unknown option' --trust-me
FIXTURE_LATEST_URL=https://github.com/vds4e/vds4e/releases/tag/v1.2.3-rc.1 \
    run_case 5 'Rejects a prerelease tag in the latest redirect' --dry-run

VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/unsupported" run_case 4 'Debian 13 is unsupported' --dry-run
contains 'Build from source'
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/older" run_case 4 'Ubuntu 20.04 is unsupported' --dry-run
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/ubuntu-derivative" run_case 0 'Ubuntu Noble derivative' --dry-run
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/debian-derivative" run_case 0 'Debian Bookworm derivative' --dry-run
VDS4E_INSTALL_TEST_OS_RELEASE="$tmp/new-derivative" run_case 4 'Unsupported Ubuntu derivative' --dry-run
FIXTURE_MACHINE=aarch64 run_case 4 'Non-x86 kernel is unsupported' --dry-run
FIXTURE_DPKG_ARCH=i386 run_case 4 'Non-amd64 dpkg architecture is unsupported' --dry-run

mv -- "$FIXTURE_ASSETS/vds4e_0.2.0_amd64.deb" "$tmp/saved.deb"
run_case 5 'Missing package asset' --dry-run --version 0.2.0
contains 'HTTP 404'
mv -- "$tmp/saved.deb" "$FIXTURE_ASSETS/vds4e_0.2.0_amd64.deb"
FIXTURE_HTTP=503 run_case 5 'HTTP failure on release lookup' --dry-run
contains 'HTTP 503'
FIXTURE_HTTP=429 run_case 5 'Explains GitHub rate limits' --dry-run
contains 'rate limiting'

printf '%064d  %s\n' 0 "$asset" > "$checksum"
run_case 6 'Checksum mismatch' --yes
contains 'SHA-256 mismatch'
no_privileged
printf 'bad  %s\n' "$asset" > "$checksum"
run_case 6 'Malformed checksum' --yes
contains 'Invalid checksum file'
no_privileged
printf '%s  %s\n\n' "$digest" "$asset" > "$checksum"
run_case 6 'Multiple checksum lines including a blank line' --yes
no_privileged
printf '%s  %s\n%s  %s\n' "$digest" "$asset" "$digest" "$asset" > "$checksum"
run_case 6 'Multiple valid checksum entries' --yes
no_privileged
printf '%s  other.deb\n' "$digest" > "$checksum"
run_case 6 'Checksum names a different asset' --yes
contains 'different asset'
no_privileged
printf '%s  %s\0\n' "$digest" "$asset" > "$checksum"
run_case 6 'Checksum contains a NUL byte' --yes
no_privileged
printf '%s *%s' "${digest^^}" "$asset" > "$checksum"
run_case 0 'Accepts uppercase binary-mode checksum with no final newline' --dry-run
no_privileged
printf '%s  %s\n' "$digest" "$asset" > "$checksum"

for version in 1.0.0 1.0.1 1.0.2; do
    run_case 6 "Package metadata mismatch in $version" --yes --version "$version"
    contains 'Unexpected metadata'
    no_privileged
done
run_case 7 'Noninteractive install requires --yes'
contains 'No controlling terminal'
no_privileged
FIXTURE_NEEDS_UPDATE=1 run_case 0 'Dry run prints update and install without privilege' --dry-run
contains 'apt-get update'
contains 'apt-get -y --no-remove'
no_privileged
FIXTURE_NEEDS_UPDATE=1 run_case 0 'Updates APT only when dependencies need it' --yes
logged '^apt-get update$'
logged '^apt-get -y '
[[ $(grep -E -c '^apt-get --simulate ' "$FIXTURE_LOG") == 2 ]] || fail 'APT did not rerun simulation'
FIXTURE_BAD_PLAN=1 run_case 9 'Unrelated APT errors do not trigger refresh' --yes
no_privileged
FIXTURE_APT_FAIL=100 run_case 9 'APT install failure cleans up' --yes
contains 'APT install failed'
FIXTURE_CONFIG_FAIL=1 run_case 10 'Post-install config failure reports installed package' --yes
contains 'package is installed'
contains 'failed validation'
logged '^apt-get -y '
omits 'http://127.0.0.1:8080/'
FIXTURE_TERM=1 run_case 143 'TERM cleans up the download directory' --yes

status=0
reset_logs
setsid --wait bash -c 'cat "$1" | bash -s -- --version v0.2.0 --yes' _ "$installer" \
    >"$tmp/output" 2>&1 || status=$?
check_case 0 'Piped installation preserves script stdin and arguments' "$status"
logged '^apt-get -y '
logged '^vds4e --check-config$'

reset_logs
status=0
printf -v tty_command 'cat %q | bash' "$installer"
printf 'yes\n' | script -qefc "$tty_command" /dev/null >"$tmp/output" 2>&1 || status=$?
check_case 0 'A piped install confirms through the controlling terminal' "$status"
contains 'Install VDS4E 0.1.2 with APT? [y/N]'
logged '^apt-get -y '
if (( EUID != 0 )); then
    logged '^sudo DEBIAN_FRONTEND=noninteractive apt-get -y '
fi

reset_logs
size=$(wc -c < "$installer")
# Sample throughout the stream and check every byte near the call and closing brace.
for ((offset = 0; offset < size; offset += 101)); do
    head -c "$offset" "$installer" | bash -s -- --yes >"$tmp/output" 2>&1 || :
    [[ ! -s $FIXTURE_LOG ]] || fail "Truncated script executed at byte $offset"
done
for ((offset = size - 32; offset < size; offset++)); do
    head -c "$offset" "$installer" | bash -s -- --yes >"$tmp/output" 2>&1 || :
    [[ ! -s $FIXTURE_LOG ]] || fail "Truncated script executed at byte $offset"
done
check_case 0 'Truncated downloads never reach child commands at sampled offsets' 0

printf -v tty_command 'bash %q' "$installer"
reset_logs
status=0
script -qefc "$tty_command --unknown" /dev/null </dev/null >"$tmp/output" 2>&1 || status=$?
check_case 2 'TTY diagnostic uses color by default' "$status"
contains $'\033[31m'
reset_logs
status=0
NO_COLOR='' script -qefc "$tty_command --unknown" /dev/null </dev/null >"$tmp/output" 2>&1 || status=$?
check_case 2 'NO_COLOR disables TTY color, including an empty value' "$status"
omits $'\033['
reset_logs
status=0
script -qefc "$tty_command --no-color --unknown" /dev/null </dev/null >"$tmp/output" 2>&1 || status=$?
check_case 2 '--no-color disables TTY color' "$status"
omits $'\033['
run_case 2 'Redirected diagnostics have no color' --unknown
omits $'\033['

printf 'PASS %d installer cases\n' "$count"

#!/usr/bin/env bash
# vds4e-tray-authorize runs as root, so it takes no path override. The test runs
# a copy whose fixed paths point into a temporary directory, with a stub for id.
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
source_script="$root/packaging/debian/vds4e-tray-authorize"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/bin" "$tmp/sudoers.d"

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    exit 1
}

make_copy() { # make_copy <visudo path>
    sed -e "s#/etc/sudoers\.d/#$tmp/sudoers.d/#g" -e "s#/usr/sbin/visudo#$1#g" \
        "$source_script" > "$tmp/authorize"
    if grep -Eq '/etc/|/var/' "$tmp/authorize"; then
        fail 'the copy still refers to a host path'
    fi
}

cat > "$tmp/bin/id" <<'STUB'
#!/bin/sh
case "$*" in
    -u) echo "$CALLER_UID" ;;
    '-u -- alice' | '-u -- _svc-1') echo 1000 ;;
    '-u -- root' | '-u -- toor') echo 0 ;;
    *) echo "id: no such user" >&2; exit 1 ;;
esac
STUB
cat > "$tmp/bin/failing-visudo" <<'STUB'
#!/bin/sh
exit 1
STUB
cat > "$tmp/bin/interrupted-visudo" <<'STUB'
#!/bin/sh
kill -TERM "$PPID"
STUB
chmod +x "$tmp/bin/"*

authorize() {
    CALLER_UID=${CALLER_UID:-0} PATH="$tmp/bin:$PATH" sh "$tmp/authorize" "$@" >"$tmp/output" 2>&1
}

expect_nothing_written() {
    local left
    left=$(find "$tmp/sudoers.d" -mindepth 1)
    [[ -z $left ]] || fail "$1 left $left"
}

reject() { # reject <description> <arguments...>
    local description=$1 status=0
    shift
    authorize "$@" || status=$?
    [[ $status -eq 2 ]] || fail "$description exited with $status: $(cat "$tmp/output")"
    expect_nothing_written "$description"
}

make_copy /usr/sbin/visudo
CALLER_UID=1000 reject 'a caller without root' alice
reject 'a missing name'
reject 'two names' alice alice
reject 'an unknown account' nobody-here
reject 'root' root
reject 'a second account with user ID 0' toor
for name in '' ALL Alice alicé 1000 -u '#1000' %sudo 'alice ALL' 'alice,root' \
    'alice;id' ../alice alice/x alice.x 'alice*' $'alice\nroot' 'alice$'; do
    reject "the malformed name '$name'" "$name"
done

for name in alice _svc-1; do
    authorize "$name" || fail "$name was refused: $(cat "$tmp/output")"
    rule="$tmp/sudoers.d/99-vds4e-tray-$name"
    /usr/sbin/visudo -cf "$rule" >/dev/null || fail "visudo rejects the rule for $name"
    [[ $(stat -c %a "$rule") == 440 ]] || fail "$rule has the wrong mode"
    systemctl='/usr/bin/systemctl --no-pager'
    expected="$name ALL=(root) NOPASSWD: NOSETENV: $systemctl start vds4e.service, $systemctl stop vds4e.service, $systemctl restart vds4e.service"
    [[ $(grep -v '^#' "$rule") == "$expected" ]] || fail "unexpected rule for $name"
done
[[ $(find "$tmp/sudoers.d" -mindepth 1 | wc -l) -eq 2 ]] || fail 'a temporary rule was left behind'
authorize alice || fail 'authorizing twice failed'
[[ $(find "$tmp/sudoers.d" -mindepth 1 | wc -l) -eq 2 ]] || fail 'authorizing twice left another file'

rm -f -- "$tmp/sudoers.d/"*
for visudo in failing interrupted missing; do
    make_copy "$tmp/bin/$visudo-visudo"
    if authorize alice; then
        fail "a $visudo visudo was ignored"
    fi
    expect_nothing_written "a $visudo visudo"
done
printf 'vds4e-tray-authorize: passed\n'

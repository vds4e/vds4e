#!/usr/bin/env bash
# Runs the steps of .github/workflows/ci.yml and docs.yml locally and prints one summary table.
# usage: check.sh [--changed] [--rust] [--web] [--native] [--asan] [--docs] [--installer] [--quality]
#   --changed auto-selects only the scopes affected by uncommitted/staged changes (fast bounded check)
#   --native  adapters and C examples, normal build only
#   --asan    --native plus the ASan/UBSan adapter variant
#   --quality static engineering quality & anti-slop guardrails
# Scopes run one after another: web tests time out under a parallel cargo build.
set -u
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel) || exit 2
cd "$repo" || exit 2

want_rust=0 want_web=0 want_native=0 want_asan=0 want_docs=0 want_installer=0 want_quality=0 want_changed=0
[ $# -eq 0 ] && want_rust=1 want_web=1 want_native=1 want_asan=1 want_docs=1 want_installer=1 want_quality=1
for a in "$@"; do
  case "$a" in
    --changed) want_changed=1 ;;
    --rust) want_rust=1 ;; --web) want_web=1 ;; --native) want_native=1 ;;
    --asan) want_native=1 want_asan=1 ;; --docs) want_docs=1 ;;
    --installer) want_installer=1 ;; --quality) want_quality=1 ;;
    -h|--help) sed -n '2,8s/^# //p' "$0"; exit 0 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done

if [ $want_changed -eq 1 ]; then
  changed_files=$(git status --porcelain | awk '{print $NF}')
  want_quality=1
  while IFS= read -r f; do
    [ -z "$f" ] && continue
    case "$f" in
      crates/*|apps/vds-server/*|apps/vds-cli/*|config/*|schemas/*|Cargo.*) want_rust=1 ;;
      .github/workflows/*) want_rust=1 ;; # tests/publication.rs reads the workflows
      apps/vds-web/*) want_web=1 ;;
      examples/*) want_native=1 ;;
      adapters/*/*.c|adapters/*/*.h|adapters/*/CMakeLists.txt) want_native=1; want_asan=1 ;;
      scripts/install.sh|tests/install/*) want_installer=1 ;;
      device-models/*) want_rust=1; want_docs=1 ;;
      docs/*|tools/docs/*|*.md) want_docs=1 ;;
    esac
  done <<< "$changed_files"
fi

logs=$(mktemp -d "${TMPDIR:-/tmp}/vds4e-check.XXXXXX") || exit 2
results=()
fail=0
step() { # step <name> <command...>
  local name=$1; shift
  local log
  log="$logs/$(printf '%s' "$name" | tr ' /' '__').log"
  if "$@" >"$log" 2>&1; then results+=("PASS  $name"); else results+=("FAIL  $name  ($log)"); fail=1; fi
}

adapter() { # adapter <name> <build dir> <extra C and linker flags>
  cmake -S "adapters/$1" -B "$2" -DCMAKE_BUILD_TYPE=Debug \
    -DCMAKE_C_FLAGS="$3" -DCMAKE_EXE_LINKER_FLAGS="$3" &&
    cmake --build "$2" --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-2}" &&
    ASAN_OPTIONS=detect_leaks=1 UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1 \
      ctest --test-dir "$2" --output-on-failure
}

quality_guardrails() {
  python3 - <<'PY'
import json, pathlib, re, sys, yaml

errors = []
root = pathlib.Path(".")

# 1. Validate GitHub workflow YAML syntax.
for wf in sorted((root / ".github/workflows").glob("*.yml")):
    try:
        yaml.safe_load(wf.read_text())
    except Exception as exc:
        errors.append(f"{wf}: invalid YAML: {exc}")

# 2. Web UI design-token discipline: no hardcoded hex colors in CSS outside tokens.css.
for css in sorted((root / "apps/vds-web/src").rglob("*.css")):
    if css.name == "tokens.css":
        continue
    for lineno, line in enumerate(css.read_text().splitlines(), 1):
        if re.search(r"#[0-9a-fA-F]{3,8}\b", line):
            errors.append(f"{css}:{lineno}: hardcoded hex color outside tokens.css")

# 3. No silent `.catch(() => [])` error swallowing in Web UI production source.
for ts in sorted((root / "apps/vds-web/src").rglob("*.ts*")):
    if ".test." in ts.name:
        continue
    for lineno, line in enumerate(ts.read_text().splitlines(), 1):
        if re.search(r"\.catch\(\s*\(\s*\)\s*=>\s*\[\s*\]\s*\)", line):
            errors.append(f"{ts}:{lineno}: silent API error swallowing (.catch(() => []))")

# 4. No third-party unverified distributor JPEGs in device-models/examples.
for jpg in sorted((root / "device-models/examples").rglob("*.jpg")):
    errors.append(f"{jpg}: unverified JPEG asset in bundled device-models")

# 5. One version: the Web UI shows the one in package.json.
versions = {
    "Cargo.toml": re.search(r'\[workspace\.package\][^\[]*?^version = "([^"]+)"', (root / "Cargo.toml").read_text(), re.M | re.S)[1],
    "apps/vds-web/package.json": json.loads((root / "apps/vds-web/package.json").read_text())["version"],
    "apps/vds-web/package-lock.json": json.loads((root / "apps/vds-web/package-lock.json").read_text())["version"],
    ".github/release-version": (root / ".github/release-version").read_text().strip(),
}
if len(set(versions.values())) != 1:
    errors.append(f"versions differ: {versions}")

if errors:
    for err in errors:
        print(f"ERROR: {err}", file=sys.stderr)
    sys.exit(1)
print("Static quality guardrails passed.")
PY
}

if [ $want_quality -eq 1 ]; then
  step "quality guardrails" quality_guardrails
fi

if [ $want_rust -eq 1 ]; then
  step "cargo fmt" cargo fmt --all --check
  step "cargo clippy" cargo clippy --workspace --all-targets -- -D warnings
  # A scratch store, as on a CI runner: the user's installed packages stay untouched.
  step "cargo test" env VDS4E_DEVICE_STORE="$logs/rust-test-store" cargo test --workspace --locked
  step "check-config" env VDS4E_DEVICE_STORE="$logs/device-store" \
    cargo run --locked -q -p vds-server -- --config config/vds-server.yaml --check-config
fi

if [ $want_web -eq 1 ]; then
  step "npm ci" npm --prefix apps/vds-web ci
  for s in lint typecheck test:run build; do step "web $s" npm --prefix apps/vds-web run "$s"; done
fi

if [ $want_native -eq 1 ]; then
  variants="default"
  [ $want_asan -eq 1 ] && variants="default asan-ubsan"
  # The adapter list is read from the workflow so that it cannot drift.
  adapters=$(sed -n 's/.*for adapter in \(.*\); do/\1/p' .github/workflows/ci.yml)
  [ -n "$adapters" ] || step "adapter list in ci.yml" false
  for v in $variants; do
    flags=""
    [ "$v" = asan-ubsan ] && flags="-fsanitize=address,undefined -fno-omit-frame-pointer -g"
    for ad in $adapters; do
      step "$v $ad" adapter "$ad" "$logs/build-$v-$ad" "$flags"
    done
  done
  # -B rebuilds binaries left over from earlier runs; CI starts from a clean checkout.
  step "example at24c256" make -B -C examples/atmel-at24c256-embedded
  step "example mt25ql256" make -B -C examples/micron-mt25ql256-embedded
  step "example bme280" make -B -C examples/bosch-bme280-embedded check
  step "example uart_ping" gcc -O2 -Wall -Wextra -Wpedantic -std=c11 -D_DEFAULT_SOURCE \
    examples/generic-uart-embedded/uart_ping.c -o "$logs/uart_ping"
fi

if [ $want_installer -eq 1 ]; then
  if command -v shellcheck >/dev/null 2>&1; then
    step "installer lint" shellcheck --severity=warning scripts/install.sh tests/install/*.sh
  else
    results+=("SKIP  installer lint  (shellcheck not installed locally; enforced in CI)")
  fi
  step "installer tests" bash tests/install/run.sh
fi

if [ $want_docs -eq 1 ]; then
  step "docs tool tests" python3 -m unittest discover -s tools/docs
  step "docs links" python3 tools/docs/check_docs.py
  step "docs device tables" python3 tools/docs/device_docs.py --check
fi

printf '%s\n' "${results[@]}"
echo "logs: $logs"
exit $fail

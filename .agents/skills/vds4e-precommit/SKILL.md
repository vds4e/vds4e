---
name: vds4e-precommit
description: Run the VDS4E CI checks locally (Rust fmt, clippy, tests, config check, web lint, typecheck, test and build, native adapters and C examples, documentation checks) and report one PASS/FAIL table. Use right before a requested commit, or when asked whether CI will pass.
---

# VDS4E: CI checks before a commit

When to validate is set by [AGENTS.md](../../../AGENTS.md#test-execution-cadence). The steps are those of `.github/workflows/ci.yml` and `docs.yml`; when a workflow changes, change [check.sh](check.sh) in the same commit.

1. Pick the scope from `git status --short`:

   | Changed | Flag |
   | --- | --- |
   | `crates/`, `apps/vds-server`, `apps/vds-cli`, `config/`, `schemas/` | `--rust` |
   | `apps/vds-web` | `--web` |
   | `examples/` | `--native` |
   | `adapters/` C code | `--asan` |
   | `scripts/install.sh`, `tests/install/` | `--installer` |
   | Markdown, `docs/`, `device-models/`, `tools/docs/` | `--docs` |

   `device-models/` also needs `--rust`. Before a commit that spans areas, or when unsure, use no flag.
2. Run `.agents/skills/vds4e-precommit/check.sh [flags]` from anywhere in the checkout. A full run takes minutes. On a busy host, set `CARGO_BUILD_JOBS` and
   `VITEST_MAX_WORKERS` to limit Rust and web concurrency. Keep the scopes sequential.
3. For each FAIL, open its log and name the file, line and rule.
4. Fix, re-run only the failed scope, then report the table and what was not run.

## Failure patterns

- Clippy is pedantic: missing `# Errors` / `# Panics` sections, lossy casts, `unwrap()` in library code, identifiers without backticks in doc comments. Do not add `#[allow]` unless the code is right and the lint wrong; say why.
- A web test timeout: run that file alone (`npm --prefix apps/vds-web run test:run -- <file>`). If it passes alone, report both results; if it times out again, or keeps recurring, investigate it as a defect instead of blaming load.
- The toolchain is pinned in `rust-toolchain.toml`; `device_docs.py` needs PyYAML and the installer lint requires ShellCheck.

Not covered: the root build (`./configure`, `./build.sh`), and the privileged ABI tests, which run only on request ([vds4e-adapter-validation](../vds4e-adapter-validation/SKILL.md)). CI does not build the GPIO example, so a change there needs the root build.

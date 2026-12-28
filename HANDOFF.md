# VDS4E Engineering Handoff

Persistent session state for fast resumption without re-scanning the repository.
Update this file at the end of every wave or sprint.

## Current state (Sprint 2 — local, unpushed)

- **Main repository (`vds4e`):** Sprint 1 (6 commits) + Sprint 2 Wave 1 integrated and validated locally on `main`. No push, tag, or release performed.
- **Sibling repositories updated locally (unpushed):**
  - `VDS4E-website`: outdated URLs fixed (`vds4e/vds4e`), verified workbench captures applied, AI-slop visuals/copy removed, `/privacy` converted to prose, `/download` contradictions fixed, `/enterprise` reframed, SEO (`og-image.png`, `favicon.png`, sitemap, WCAG AA `--site-dim`) fixed, `libgpiod-dev` added to source build guide.
  - `.github/profile/README.md`: corrected to `Apache-2.0`, `gpio-sim` (configfs), and accurate shipped capabilities.
  - `adapters/README.md`: corrected `gpio-cuse` → `gpio-sim`.
  - `registry/README.md` & `registry/catalog.json`: aligned with all 11 bundled device packages in `vds4e/device-models/examples/`.
- **Preserved worktrees:** All Sprint 1 worktrees under `../vds4e-worktrees/` remain untouched.

## Verified locally

- `vds4e/.agents/skills/vds4e-precommit/check.sh`:
  - `quality guardrails` (`--quality`): PASS
  - Rust (`cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, `--check-config`): PASS
  - Web UI (`npm ci`, `lint`, `typecheck`, `test:run` 42 files / 167 tests, `build`): PASS
  - Native adapters (`spi-cuse`, `i2c-cuse`, `gpio-sim`, `uart-pty`, `ethernet-tap` — both `default` and `asan-ubsan` with LeakSanitizer): PASS
  - C examples (`at24c256`, `mt25ql256`, `bme280`, `uart_ping`): PASS
  - Installer offline tests (`tests/install/run.sh`): PASS
  - Docs (`unittest`, `check_docs.py`, `device_docs.py --check`): PASS
- Debian package (`vds4e_0.1.2_amd64.deb`): built, `ldd`/`dpkg -S` deps verified, all 13 binaries checked, all 10 packaged scenarios passed, packaged server HTTP smoke test (`/api/v1/health`, `/`, `/devices`) passed, `.sha256` verified.
- `VDS4E-website/apps/vds-website`: `docs:prepare`, `check:links`, `lint`, `typecheck`, `test` (14/14), `build`: PASS.
- Independent cross-agent review (`vds4e-review`): PASS after resolving ADR 0013–0015 header sync and `getting-started.md` `libgpiod-dev` note.

## Open blockers & next steps for `v0.2.0` release cut

1. **Clean Ubuntu 22.04 & 24.04 APT install/upgrade:** Automated in `.github/workflows/ci.yml` (`debian-apt-matrix` job), not executable locally because `docker.service` is disabled and `NoNewPrivs=1` prevents `sudo`/`apt-get`/`chroot`. Verify on the first GitHub Actions run (especially `libgpiod2` resolution on `ubuntu:24.04`).
2. **ShellCheck lint:** Not installed locally; enforced in GitHub Actions `installer` job (`shellcheck --severity=warning scripts/install.sh tests/install/*.sh`).
3. **Final `v0.2.0` cut (when authorized to publish):**
   - Bump `[workspace.package].version` in `Cargo.toml`, `apps/vds-web/package.json`, and `.github/release-version` from `0.1.2` to `0.2.0` in one final release commit (kept at `0.1.2` now so pushing `main` does not prematurely trigger `release.yml`).
   - Do not advertise `get.vds4e.dev` until DNS/hosting for the redirect is live.

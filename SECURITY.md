# Security Policy

## Supported versions

VDS4E is pre-1.0; only the latest commit on the
[default branch](https://github.com/vds4e/vds4e/tree/main) is supported.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub's "Report a
vulnerability" feature (Security tab) on
https://github.com/vds4e/vds4e. Do not open
public issues for security problems. Expect an initial response within a
few days.

## Security notes

- The control API has no authentication. The server binds to loopback by
  default and refuses a non-loopback `control_address` unless started with
  `--allow-remote`. Use that only on trusted networks or behind authentication
  you provide.
- The development Web UI started by `./run.sh` or `./dev.sh` listens on all
  network interfaces and forwards requests to the control API. Set
  `VDS_WEB_HOST=127.0.0.1` to restrict it to the local machine.
- Host adapters (CUSE, gpio-sim configfs, TAP) need elevated privileges to
  create device nodes and interfaces. Run them only in development
  environments.

---

[Home](README.md) · [Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md)

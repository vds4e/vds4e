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
- The server refuses requests that other websites send through your browser
  (HTTP 403). The `Host` header must be `localhost`, a `*.localhost` name or an
  IP address, which also stops DNS rebinding. An `Origin` header on an `/api`
  request, including the event WebSocket, must match `Host`. Clients that send no
  `Origin`, such as `curl`, are accepted. This is not authentication: any program
  that can reach the port can use the API.
- To use a DNS name or a proxy, list the names and origins in
  `VDS4E_ALLOWED_ORIGINS`, separated by commas. A name such as `vds-host.lan`
  allows `http://vds-host.lan` on any port. An HTTPS proxy needs its full origin,
  such as `https://vds.example.com`. Wildcards are not supported, and the server
  does not start with an invalid entry. For the packaged service, set it with
  `sudo systemctl edit vds4e`:

  ```ini
  [Service]
  Environment=VDS4E_ALLOWED_ORIGINS=https://vds.example.com
  ```

  Configure the proxy to forward the original `Host` header. A proxy that
  replaces it hides DNS rebinding from the server.
- Images from device packages are served with a Content Security Policy that
  blocks scripts and external content, because an SVG file can contain both.
- The development Web UI started by `./run.sh` or `./dev.sh` listens on all
  network interfaces and forwards requests to the control API. Set
  `VDS_WEB_HOST=127.0.0.1` to restrict it to the local machine. It forwards the
  browser's `Host` and `Origin`, so the same checks apply, and it accepts the
  names in `VDS4E_ALLOWED_ORIGINS`.
- Host adapters (CUSE, gpio-sim configfs, TAP) need elevated privileges to
  create device nodes and interfaces. Run them only in development
  environments.

---

[Home](README.md) · [Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md)

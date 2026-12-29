#!/usr/bin/env node
"use strict";

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

function findOnPath(name) {
  const pathEnv = process.env.PATH || "";
  const dirs = pathEnv.split(path.delimiter).filter(Boolean);
  const exts = process.platform === "win32" ? [".exe", ".cmd", ".bat", ""] : [""];

  for (const dir of dirs) {
    for (const ext of exts) {
      const candidate = path.join(dir, name + ext);
      try {
        fs.accessSync(candidate, fs.constants.X_OK);
        if (fs.statSync(candidate).isFile()) {
          return candidate;
        }
      } catch {
        // Keep searching PATH.
      }
    }
  }
  return null;
}

function resolveTarget(userArgs) {
  if (process.env.VDS4E_MCP_BIN) {
    return { command: process.env.VDS4E_MCP_BIN, args: userArgs };
  }
  const vdsMcp = findOnPath("vds-mcp");
  if (vdsMcp) {
    return { command: vdsMcp, args: userArgs };
  }
  const vdsCli = findOnPath("vds-cli");
  if (vdsCli) {
    return { command: vdsCli, args: ["mcp", ...userArgs] };
  }
  return null;
}

const target = resolveTarget(process.argv.slice(2));
if (!target) {
  process.stderr.write(
    "vds-mcp launcher could not find 'vds-mcp' or 'vds-cli' on PATH. " +
      "Install VDS4E on Linux with: curl -fsSL https://vds4e.dev/install.sh | bash " +
      "(or run the container image: docker run -i --rm --network=host ghcr.io/vds4e/vds4e-mcp). " +
      "Alternatively, set VDS4E_MCP_BIN to the path of a vds-mcp binary.\n"
  );
  process.exit(1);
}

const child = spawn(target.command, target.args, { stdio: "inherit" });

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    if (!child.killed) {
      child.kill(signal);
    }
  });
}

child.on("error", (err) => {
  process.stderr.write(`failed to launch ${target.command}: ${err.message}\n`);
  process.exit(1);
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code ?? 1);
});

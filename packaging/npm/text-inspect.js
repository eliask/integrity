#!/usr/bin/env node
// Runs the text-inspect binary from the platform package that npm installed beside this one.
// npm picks that package by its os and cpu fields, so nothing runs or downloads at install time.
"use strict";

const { spawnSync } = require("node:child_process");
const { optionalDependencies } = require("../package.json");

const platform = `${process.platform}-${process.arch}`;
const name = Object.keys(optionalDependencies).find((dependency) =>
  dependency.endsWith(`text-inspect-${platform}`),
);
if (name === undefined) {
  console.error(
    `text-inspect has no binary for ${platform}. Packages exist for: ${Object.keys(optionalDependencies).join(", ")}.`,
  );
  process.exit(1);
}

let binary;
try {
  binary = require.resolve(`${name}/bin/text-inspect${process.platform === "win32" ? ".exe" : ""}`);
} catch {
  console.error(
    `npm did not install ${name}, which holds the text-inspect binary for ${platform}. ` +
      "Install again without --omit=optional or --no-optional.",
  );
  process.exit(1);
}

const result = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  console.error(`text-inspect: cannot run ${binary}: ${result.error.message}`);
  process.exit(1);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
}
process.exit(result.status);

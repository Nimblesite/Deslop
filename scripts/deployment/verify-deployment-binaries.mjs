import { existsSync, readFileSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";

import { assertExecutable, assertPlainVersion, runBinary } from "../lib/binary-verify.mjs";
import { currentPlatform, executableName } from "../release/vsix-platforms.mjs";

const manifestPath = resolveArg(process.argv[2] ?? "shipwright.json");
const binDir = resolveArg(process.argv[3] ?? "target/release");
const platform = process.argv[4] ?? currentPlatform();
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));

for (const component of executableComponents(manifest)) verifyComponent(component);

console.log(`Verified deployment binaries in ${binDir} for ${platform}`);

function verifyComponent(component) {
  const binaryPath = join(binDir, executableName(component.binaryName, platform));
  if (!existsSync(binaryPath)) throw new Error(`Missing ${component.id} at ${binaryPath}`);
  assertExecutable(binaryPath, platform);
  assertPlainVersion(binaryPath, component);
  assertJsonVersion(binaryPath, component);
}

function assertJsonVersion(binaryPath, component) {
  const value = JSON.parse(runBinary(binaryPath, ["--version", "--json"]));
  assertEqual(value.manifestVersion, 1, `${component.id}.manifestVersion`);
  assertEqual(value.name, component.id, `${component.id}.name`);
  assertEqual(value.version, component.expectedVersion, `${component.id}.version`);
  assertEqual(value.kind, component.kind, `${component.id}.kind`);
  assertEqual(value.language, component.language, `${component.id}.language`);
  assertEqual(value.product, manifest.product.id, `${component.id}.product`);
}

function executableComponents(manifest) {
  return (manifest.components ?? [])
    .filter((component) => ["cli", "lsp", "mcp"].includes(component.kind))
    .filter((component) => component.required !== false);
}

function assertEqual(actual, expected, label) {
  if (actual !== expected) throw new Error(`${label} must be ${expected}; got ${actual}`);
}

function resolveArg(value) {
  return isAbsolute(value) ? value : resolve(value);
}


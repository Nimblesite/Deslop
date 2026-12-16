// What every packaged-binary verifier does once the artifact is extracted:
// refuse a file that cannot run, run it, and read the first line it prints.
// [DEPLOY-VSIX-PACKAGE] [DEPLOY-JETBRAINS-PACKAGE]

import { mkdtempSync, rmSync, statSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Default first-exec headroom for macOS Gatekeeper / Rosetta / load. */
export const DEFAULT_EXEC_TIMEOUT_MS = 10_000;

/**
 * The first line of `text`, with its line ending removed.
 *
 * @param {string} text a process's stdout
 * @returns {string}
 */
export function firstLine(text) {
  const end = text.indexOf("\n");
  const line = end >= 0 ? text.slice(0, end) : text;
  return line.endsWith("\r") ? line.slice(0, -1) : line;
}

/**
 * Refuses a binary that is not executable. A `win32` target or host is exempt:
 * NTFS carries no POSIX execute bit to check.
 *
 * @param {string} binaryPath the extracted executable
 * @param {string} platform the `<os>-<arch>` target being verified
 */
export function assertExecutable(binaryPath, platform) {
  if (platform.startsWith("win32") || process.platform === "win32") return;
  if ((statSync(binaryPath).mode & 0o111) === 0) {
    throw new Error(`${binaryPath} is not executable`);
  }
}

/**
 * Runs `binaryPath` with `args` and returns stdout, failing loudly on non-zero
 * exit or signal kill.
 *
 * @param {string} binaryPath
 * @param {string[]} args
 * @param {number} [timeoutMs]
 * @returns {string}
 */
export function runBinary(binaryPath, args, timeoutMs = DEFAULT_EXEC_TIMEOUT_MS) {
  const result = spawnSync(binaryPath, args, { encoding: "utf8", timeout: timeoutMs });
  if (result.status !== 0 || result.signal != null) {
    const detail =
      result.signal != null ? `killed by signal ${result.signal}` : `exit ${result.status}`;
    throw new Error(`${binaryPath} ${args.join(" ")} failed (${detail})\nstderr: ${result.stderr ?? ""}`);
  }
  return String(result.stdout);
}

/**
 * Verifies `<binary> --version` prints `<component.id> <component.expectedVersion>`.
 *
 * @param {string} binaryPath
 * @param {{ id: string, expectedVersion: string }} component
 * @param {number} [timeoutMs]
 */
export function assertPlainVersion(binaryPath, component, timeoutMs = DEFAULT_EXEC_TIMEOUT_MS) {
  const first = firstLine(runBinary(binaryPath, ["--version"], timeoutMs));
  const expected = `${component.id} ${component.expectedVersion}`;
  if (first !== expected) throw new Error(`${binaryPath} reported ${first}; expected ${expected}`);
}

/**
 * Extracts `entry` from `archive` into a throwaway temp dir, verifies the
 * execute bit and invokes `check(binaryPath)`, then cleans up.
 */
export function verifyArchivedBinary({ archive, entry, prefix, platform, check }) {
  const temp = mkdtempSync(join(tmpdir(), prefix));
  try {
    const binaryPath = archive.extract(entry, temp);
    assertExecutable(binaryPath, platform);
    check(binaryPath);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

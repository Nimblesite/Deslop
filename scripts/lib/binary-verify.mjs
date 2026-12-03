// What every packaged-binary verifier does once the artifact is extracted:
// refuse a file that cannot run, run it, and read the first line it prints.
// [DEPLOY-VSIX-PACKAGE] [DEPLOY-JETBRAINS-PACKAGE]

import { statSync } from "node:fs";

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
 * Refuses a binary that is not executable. A `win32` target is exempt: its
 * file is run from a filesystem that carries no execute bit to check.
 *
 * @param {string} binaryPath the extracted executable
 * @param {string} platform the `<os>-<arch>` target being verified
 */
export function assertExecutable(binaryPath, platform) {
  if (platform.startsWith("win32")) return;
  if ((statSync(binaryPath).mode & 0o111) === 0) {
    throw new Error(`${binaryPath} is not executable`);
  }
}

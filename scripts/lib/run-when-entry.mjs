// The entry-point guard the action scripts share. [ACTION-TESTS]
//
// Every action script exports its functions so the contract suite can import
// and drive them, and each one still runs when Node is pointed at it. The
// check that decides which of the two is happening must read the *caller's*
// module URL, so it is passed in rather than read from this file.

import { pathToFileURL } from "node:url";

/**
 * Calls `main` with the command-line arguments when `moduleUrl` is the module
 * Node was asked to run, and does nothing when the module is merely imported.
 *
 * @param {string} moduleUrl the calling module's `import.meta.url`
 * @param {(argv: string[]) => void} main the script's entry function
 */
export function runWhenEntry(moduleUrl, main) {
  if (process.argv[1] && moduleUrl === pathToFileURL(process.argv[1]).href) {
    main(process.argv.slice(2));
  }
}

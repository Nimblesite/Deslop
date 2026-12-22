// [CI-LINUX-TOOLS] [CI-LINUX-LOCAL] The dev container is the machine CI runs on,
// and `make ci-linux` runs CI's own steps there. Run with `node --test`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { mappingValues, workflowJobs } from "../actions/action-yaml.mjs";
import { repoRoot } from "../lib/repo-root.mjs";
import { BLOCKED, FAIL, inDependencyOrder, NOT_LOCAL, PASS, runJobs } from "./run-jobs.mjs";

const read = (path) => readFileSync(join(repoRoot, path), "utf8");
const CI = read(".github/workflows/ci.yml");
const CONTAINER = JSON.parse(read(".devcontainer/devcontainer.json"));
const INSTALLER = "scripts/ci/install-tools.sh";
const SETUP = ".devcontainer/setup.sh";
const TOOL_WORKFLOWS = ["ci.yml", "corpus.yml", "release.yml"];

/** What a workflow would contain if it installed a shared tool by itself. */
const PRIVATE_INSTALLS = ["typediagram@", "tool: cargo-llvm-cov", "install --locked cargo-llvm-cov", "kani-verifier", "cargo kani setup", "xvfb dbus"];

const featureVersion = (name) =>
  Object.entries(CONTAINER.features).find(([id]) => id.includes(`/features/${name}:`))?.[1].version;
const unquoted = (value) => value.replaceAll('"', "");

/** Runs a fixture workflow and returns its outcome with the log directory gone. */
function run(workflow, requested = []) {
  const directory = mkdtempSync(join(tmpdir(), "deslop-ci-linux-"));
  try {
    return runJobs(workflow, requested, directory);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

const statuses = ({ results }) => results.map(({ label, status }) => `${label}: ${status}`);

const FIXTURE = `name: Fixture
jobs:
  report:
    needs: [scores, other-os]
    runs-on: ubuntu-latest
    steps:
      - name: Report
        run: test "$PWD" != "/"
  list:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - name: List
        run: echo 'matrix={"include":[{"name":"a","spec":"x#1"},{"name":"b","spec":"y#2"}]}' >> "$GITHUB_OUTPUT"
  scores:
    needs: list
    runs-on: ubuntu-latest
    env:
      SHARED: "from the job"
    strategy:
      fail-fast: false
      matrix: \${{ fromJSON(needs.list.outputs.matrix) }}
    steps:
      - name: Score
        working-directory: scripts
        env:
          # A comment is not a variable.
          SPEC: \${{ matrix.spec }}
        run: |
          test "$SHARED" = "from the job"
          test "$CI" = true
          test -f ci/run-jobs.mjs
          case "$SPEC" in x#1 | y#2) ;; *) exit 1 ;; esac
  other-os:
    runs-on: windows-latest
    steps:
      - name: Never here
        run: exit 1
  gate:
    needs: report
    runs-on: ubuntu-latest
    steps:
      - name: Runner only
        env:
          NEEDS: \${{ toJSON(needs) }}
        run: exit 1
`;

test("[CI-LINUX-TOOLS] the container and ci.yml set up the same Rust, Node, Python and Java", () => {
  const pins = [["rust", "toolchain"], ["node", "node-version"], ["python", "python-version"], ["java", "java-version"]];
  for (const [feature, key] of pins) {
    const declared = new Set(mappingValues(CI, key).map((value) => unquoted(value).replace(".x", "")));
    assert.deepEqual([...declared], [featureVersion(feature)], `${key} in ci.yml and the ${feature} feature`);
  }
});

test("[CI-LINUX-TOOLS] every workflow installs the shared tools through the one script", () => {
  for (const name of TOOL_WORKFLOWS) {
    const workflow = read(`.github/workflows/${name}`);
    assert.ok(workflow.includes(`bash ${INSTALLER} typediagram`), `${name} installs typediagram through ${INSTALLER}`);
    for (const install of PRIVATE_INSTALLS) assert.ok(!workflow.includes(install), `${name} installs a tool by itself: ${install}`);
  }
  for (const set of ["llvm-cov", "kani", "headless"]) assert.ok(CI.includes(`bash ${INSTALLER} ${set}`), `ci.yml installs ${set}`);
  assert.ok(CONTAINER.postCreateCommand.endsWith(`bash ${SETUP}`), "the container is set up by the shared setup script");
  assert.ok(read("Makefile").includes(`bash ${INSTALLER} all`), "make setup runs the shared installer");
});

test("[CI-LINUX-TOOLS] every build folder the container mounts is handed to its user", () => {
  const folders = CONTAINER.mounts.map((mount) => mount.split(",")[1].replace("target=", "").replace("${containerWorkspaceFolder}/", ""));
  assert.ok(folders.includes("target") && folders.includes("clients/vscode/node_modules"));
  const owned = CONTAINER.postCreateCommand.split(" && ")[0].split(" ");
  assert.deepEqual(owned.slice(owned.indexOf("vscode:") + 1), folders);
});

test("[CI-LINUX-STARTUP] the container starts ready for work and runs no check", () => {
  const hooks = Object.keys(CONTAINER).filter((key) => key.endsWith("Command"));
  assert.deepEqual(hooks, ["postCreateCommand"], "only creating the container runs a command");
  const [chown, ...rest] = CONTAINER.postCreateCommand.split(" && ");
  assert.ok(chown.startsWith("sudo chown vscode: "), "the first command hands over the build folders");
  assert.deepEqual(rest, ["git config --global --add safe.directory ${containerWorkspaceFolder}", `bash ${SETUP}`]);
  const statements = read(SETUP).split("\n").filter((line) => line && !line.startsWith("#"));
  assert.deepEqual(statements, [
    `set -euo pipefail`,
    `cd "$(dirname "\${BASH_SOURCE[0]}")/.."`,
    `session_path="$PATH"`,
    `export PATH="\${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.elan/bin:$PATH"`,
    `bash scripts/ci/install-tools.sh toolchains`,
    `make setup`,
    `for tool in rustup cargo rustc rustfmt cargo-fmt cargo-clippy clippy-driver cargo-llvm-cov cargo-kani kani elan lake lean typediagram; do`,
    `  target="$(command -v "$tool")"`,
    `  [ "$(PATH="$session_path" command -v "$tool" 2>/dev/null || true)" = "$target" ] && continue`,
    `  link=(ln -sf "$target" "/usr/local/bin/$tool")`,
    `  if [ "$(id -u)" = 0 ]; then "\${link[@]}"; else sudo "\${link[@]}"; fi`,
    `done`,
  ], "the setup script installs and links tools and does nothing else");
  const lines = read("Makefile").split("\n");
  const recipe = lines.slice(lines.indexOf("setup:") + 1);
  assert.deepEqual(recipe.slice(0, recipe.indexOf("")).map((line) => line.trim()), [
    '@echo "==> Setting up development environment..."',
    "rustup component add llvm-tools-preview clippy rustfmt",
    `bash ${INSTALLER} all`,
    '@echo "==> Setup complete."',
  ], "make setup installs tools and does nothing else");
  assert.equal(CONTAINER.customizations.vscode.settings["rust-analyzer.checkOnSave"], false, "opening the project runs no Clippy");
});

test("[CI-LINUX-CLOUD] a bare machine gets the toolchains the container has", () => {
  const installer = read(INSTALLER);
  const pinned = (name) => installer.split("\n").find((line) => line.startsWith(`${name}_VERSION=`))?.split("=")[1];
  assert.equal(pinned("NODE")?.split(".")[0], featureVersion("node"));
  assert.equal(pinned("JAVA"), featureVersion("java"));
  assert.ok(installer.includes('"$REPO_ROOT/rust-toolchain.toml"'), "Rust's version is read from rust-toolchain.toml");
});

test("[CI-LINUX-CLOUD] a cloud session runs the setup script and any other machine does not", () => {
  const [{ matcher, hooks }, ...others] = JSON.parse(read(".claude/settings.json")).hooks.SessionStart;
  assert.deepEqual([matcher, hooks.length, others.length], ["startup|resume", 1, 0]);
  const directory = mkdtempSync(join(tmpdir(), "deslop-cloud-"));
  try {
    mkdirSync(join(directory, ".devcontainer"));
    writeFileSync(join(directory, SETUP), "echo installed\nexit 7\n");
    const start = (remote) => {
      const env = { PATH: process.env.PATH, CLAUDE_PROJECT_DIR: directory, ...remote };
      const { status, stdout, stderr } = spawnSync("bash", ["-c", hooks[0].command], { encoding: "utf8", env });
      return [status, stdout, stderr];
    };
    assert.deepEqual(start({}), [0, "", ""], "a local session installs nothing");
    assert.deepEqual(start({ CLAUDE_CODE_REMOTE: "true" }), [7, "", "installed\n"], "a cloud session installs and reports a failure");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("[CI-LINUX-CLOUD] the guide covers Claude, Antigravity and Codex, and Antigravity runs setup.sh automatically", () => {
  const guide = read("CLOUD-SETUP.md");
  const pasted = guide.split("```bash\n")[1].split("```")[0];
  assert.ok(pasted.startsWith("#!/bin/bash\n"));
  assert.ok(pasted.includes(`-path '*/${SETUP}'`), "it finds the setup script by its path");
  assert.ok(guide.includes("**Network access:** choose **Full**"), "every download host is reachable");
  assert.ok(guide.includes("## Google Antigravity"), "the guide documents Antigravity Remote Agents");
  assert.ok(guide.includes("## OpenAI Codex"), "the guide documents Codex Cloud");
  assert.ok(read("README.md").includes("(CLOUD-SETUP.md)"), "the README links the guide");
  assert.deepEqual(JSON.parse(read(".agents/environment.json")), { install: `bash ${SETUP}` });
});

test("[CI-LINUX-LOCAL] every job of ci.yml is read with its dependencies ahead of it", () => {
  const jobs = inDependencyOrder(workflowJobs(CI));
  const order = jobs.map(({ id }) => id);
  assert.equal(order.at(-1), "ci", "the merge gate needs every other job");
  for (const job of jobs) for (const id of job.needs) assert.ok(order.indexOf(id) < order.indexOf(job.id), `${id} before ${job.id}`);
  const stepsOf = (id) => jobs.find((job) => job.id === id).steps;
  assert.ok(stepsOf("lint").some(({ body }) => body === "make _ci-analyze"));
  assert.ok(stepsOf("rust-tests").some(({ body }) => body === "make _coverage-run"));
  assert.equal(stepsOf("site").find(({ name }) => name === "Build site").directory, "site");
  assert.equal(jobs.find(({ id }) => id === "repository-tests").env.NODE_V8_COVERAGE, "coverage/repository/raw");
});

test("[CI-LINUX-LOCAL] jobs run in order with their environment, directory and matrix", () => {
  const outcome = run(FIXTURE);
  assert.deepEqual(statuses(outcome), [
    `list / List: ${PASS}`,
    `scores / a / Score: ${PASS}`,
    `scores / b / Score: ${PASS}`,
    `report / Report: ${PASS}`,
    `gate / Runner only: ${NOT_LOCAL}`,
  ]);
  assert.equal(outcome.settled["other-os"], NOT_LOCAL);
});

test("[CI-LINUX-LOCAL] a failing step stops its job and blocks every job that needs it", () => {
  const broken = FIXTURE.replace("test -f ci/run-jobs.mjs", "test \"$SPEC\" = x#1");
  const outcome = run(broken);
  assert.deepEqual(statuses(outcome), [`list / List: ${PASS}`, `scores / a / Score: ${PASS}`, `scores / b / Score: ${FAIL}`]);
  assert.deepEqual(outcome.settled, { list: PASS, scores: FAIL, "other-os": NOT_LOCAL, report: BLOCKED, gate: BLOCKED });
});

test("[CI-LINUX-LOCAL] named jobs run alone, and an unknown or matrix-less one is refused", () => {
  assert.deepEqual(statuses(run(FIXTURE, ["report"])), [`report / Report: ${PASS}`]);
  assert.throws(() => run(FIXTURE, ["nope"]), /no job named nope/);
  assert.throws(() => run(FIXTURE, ["scores"]), /add list/);
});

test("[CI-LINUX-LOCAL] a broken pipe fails a step only when it names bash, as on GitHub", () => {
  const piped = FIXTURE.replace(`test "$PWD" != "/"`, "false | true");
  assert.equal(run(piped, ["report"]).settled.report, PASS);
  const named = piped.replace("run: false | true", "shell: bash\n        run: false | true");
  assert.equal(run(named, ["report"]).settled.report, FAIL);
});

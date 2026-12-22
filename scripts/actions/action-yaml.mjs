// The one reader of action and workflow YAML the contract suites share.
// [ACTION-TESTS]
//
// The static contract checks, the branch-executed gate proof and the release
// publish contract all need a step's shell body — the step grammar is the same
// in an action.yml and a workflow. A second copy of the block scanner
// would let them drift on exactly the steps that decide whether a guard is
// under test at all, so the scanner lives here and is imported.
//
// Hand-scanned rather than regex-matched: this repo prohibits regex over
// source and structured data, and no YAML parser sits on the repo-root
// dependency path this suite runs from.

import assert from "node:assert/strict";

/** The sequence entry that opens a composite step. */
const STEP_MARKER = "- name: ";

/** The mapping key whose value is a step's shell script. */
const RUN_KEY = "run:";

/** Block-scalar indicators that introduce a multi-line `run:` body. */
const BLOCK_SCALARS = ["|", "|-", "|+", ">", ">-", ">+"];

/** Extra indentation a block scalar's content carries over its own key. */
const BLOCK_INDENT = 2;

/**
 * Column the first non-space character of `line` sits at.
 *
 * @param {string} line
 * @returns {number}
 */
export function leadingSpaces(line) {
  return line.length - line.trimStart().length;
}

/**
 * Index one past the last line of the step opening at `start`: the next
 * sequence entry at the same or shallower indentation, or end of file.
 *
 * @param {string[]} lines
 * @param {number} start
 * @param {number} indent
 * @returns {number}
 */
function stepEnd(lines, start, indent) {
  const next = lines.findIndex(
    (line, index) => index > start && line.trimStart().startsWith("- ") && leadingSpaces(line) <= indent,
  );
  return next === -1 ? lines.length : next;
}

/**
 * The `run:` value declared between `start` and `end`, dedented to column
 * zero so bash reads it as a script, or `null` when the step runs a `uses:`
 * action instead.
 *
 * @param {string[]} lines
 * @param {number} start
 * @param {number} end
 * @returns {{line: number, body: string} | null}
 */
function runBodyWithin(lines, start, end) {
  const at = lines.findIndex(
    (line, index) => index > start && index < end && line.trimStart().startsWith(RUN_KEY),
  );
  if (at === -1) return null;
  const value = lines[at].trimStart().slice(RUN_KEY.length).trim();
  if (!BLOCK_SCALARS.includes(value)) return { line: at, body: value };
  const indent = leadingSpaces(lines[at]) + BLOCK_INDENT;
  const body = [];
  for (const line of lines.slice(at + 1, end)) {
    if (line.trim() !== "" && leadingSpaces(line) < indent) break;
    body.push(line.slice(indent));
  }
  return { line: at, body: body.join("\n") };
}

/** A scalar without the quotes YAML allows around it. */
function unquoted(value) {
  const quoted = value.length > 1 && [`"`, `'`].includes(value[0]) && value.endsWith(value[0]);
  return quoted ? value.slice(1, -1) : value;
}

/**
 * The scalar `key` holds at exactly `indent`, or an empty string.
 *
 * @param {string[]} lines
 * @param {string} key
 * @param {number} indent
 * @returns {string}
 */
function valueAt(lines, key, indent) {
  const opener = `${" ".repeat(indent)}${key}:`;
  const line = lines.find((candidate) => candidate.startsWith(opener));
  return line === undefined ? "" : unquoted(line.slice(opener.length).trim());
}

/** Lines that carry YAML: neither blank nor a comment. */
const isContent = (line) => line.trim() !== "" && !line.trimStart().startsWith("#");

/**
 * The one-line `key: value` pairs of the mapping `key` opens at `indent`.
 *
 * @param {string[]} lines
 * @param {string} key
 * @param {number} indent
 * @returns {Record<string, string>}
 */
function mappingAt(lines, key, indent) {
  const at = lines.indexOf(`${" ".repeat(indent)}${key}:`);
  if (at === -1) return {};
  const nested = lines.slice(at + 1).filter(isContent);
  const end = nested.findIndex((line) => leadingSpaces(line) <= indent);
  return Object.fromEntries((end === -1 ? nested : nested.slice(0, end)).map((line) => {
    const colon = line.indexOf(":");
    return [line.slice(0, colon).trim(), unquoted(line.slice(colon + 1).trim())];
  }));
}

/** Indentation of a job id under `jobs:`, and of the keys below it. */
const JOB_INDENT = 2;
const JOB_KEY_INDENT = 4;

/**
 * Every job of a workflow, in file order.
 *
 * @param {string} workflow the workflow source
 * @returns {{id: string, needs: string[], runsOn: string, matrix: string, env: Record<string, string>, steps: ReturnType<typeof runBodies>}[]}
 */
export function workflowJobs(workflow) {
  const lines = workflow.split("\n");
  const jobs = lines.slice(lines.indexOf("jobs:") + 1);
  const starts = jobs.flatMap((line, index) => (isContent(line) && leadingSpaces(line) === JOB_INDENT ? [index] : []));
  return starts.map((start, order) => {
    const body = jobs.slice(start + 1, starts[order + 1]);
    const needs = valueAt(body, "needs", JOB_KEY_INDENT);
    return {
      id: jobs[start].trim().slice(0, -1),
      needs: (needs.startsWith("[") ? needs.slice(1, -1) : needs).split(",").map((id) => id.trim()).filter(Boolean),
      runsOn: valueAt(body, "runs-on", JOB_KEY_INDENT),
      matrix: mappingAt(body, "strategy", JOB_KEY_INDENT).matrix ?? "",
      env: mappingAt(body, "env", JOB_KEY_INDENT),
      steps: runBodies(body.join("\n")),
    };
  });
}

/**
 * Every composite step that carries a shell body, in file order.
 *
 * @param {string} action the action.yml source
 * @returns {{name: string, line: number, body: string, env: Record<string, string>, directory: string, shell: string}[]}
 *   one entry per `run:` step, `line` being the 1-based line its `run:` key
 *   sits on; `directory` and `shell` are empty when the step names none
 */
export function runBodies(action) {
  const lines = action.split("\n");
  const steps = [];
  lines.forEach((line, index) => {
    if (!line.trimStart().startsWith(STEP_MARKER)) return;
    const end = stepEnd(lines, index, leadingSpaces(line));
    const found = runBodyWithin(lines, index, end);
    if (!found) return;
    const keys = lines.slice(index + 1, end);
    const keyIndent = leadingSpaces(line) + BLOCK_INDENT;
    steps.push({
      name: line.trimStart().slice(STEP_MARKER.length).trim(),
      line: found.line + 1,
      body: found.body,
      env: mappingAt(keys, "env", keyIndent),
      directory: valueAt(keys, "working-directory", keyIndent),
      shell: valueAt(keys, "shell", keyIndent),
    });
  });
  return steps;
}

/**
 * One named step's shell body, dedented to column zero.
 *
 * @param {string} action the action.yml source
 * @param {string} stepName the `- name:` value of the step to extract
 * @returns {string} the step's shell body
 */
export function stepBody(action, stepName) {
  const step = runBodies(action).find((candidate) => candidate.name === stepName);
  assert.ok(step, `action.yml lost its "${stepName}" run step`);
  return step.body;
}

/**
 * The remainder of every line that opens with `prefix`, in file order. The one
 * line scanner the contract suites share: collecting matrix legs, pinned
 * action refs and shell assignments are the same walk with different tails.
 *
 * @param {string} source the workflow or action YAML
 * @param {string} prefix the line opening to match, leading space ignored
 * @returns {string[]} what follows `prefix` on each matching line, untrimmed
 */
export function valuesAfter(source, prefix) {
  return source
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith(prefix))
    .map((line) => line.slice(prefix.length));
}

/**
 * Every value declared for a repeated mapping key, in file order — the build
 * matrix that names one `vsix_target:` per platform is read this way rather
 * than pattern-matched.
 *
 * @param {string} source the workflow or action YAML
 * @param {string} key the mapping key whose values to collect
 * @returns {string[]} each declared value, trimmed, empty declarations dropped
 */
export function mappingValues(source, key) {
  return valuesAfter(source, key + ":")
    .map((value) => value.trim())
    .filter((value) => value !== "");
}

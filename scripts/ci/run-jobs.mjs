#!/usr/bin/env node
// [CI-LINUX-LOCAL] Runs the Linux jobs of ci.yml on this machine.
//
// The workflow is the only list of checks: every `run:` step is read from it
// and executed with its own environment and working directory, so a step added
// to CI is run here without editing this file. As on a runner, a job stops at
// its first failing step and a job whose dependency failed does not start.
//
// Usage: node scripts/ci/run-jobs.mjs [job...]   (every Linux job by default)

import { spawnSync } from "node:child_process";
import { closeSync, mkdirSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { workflowJobs } from "../actions/action-yaml.mjs";
import { repoRoot } from "../lib/repo-root.mjs";

const WORKFLOW = ".github/workflows/ci.yml";
const LOG_DIRECTORY = join(repoRoot, "target", "ci-linux");
const LINUX_RUNNER = "ubuntu-";
const EXPRESSION_OPEN = "${{";
const EXPRESSION_CLOSE = "}}";
// GitHub adds pipefail only when a step names `shell: bash`.
const DEFAULT_BASH = ["-e"];
const NAMED_BASH = ["-eo", "pipefail"];
const MS_PER_SECOND = 1000;
const LOG_NUMBER_WIDTH = 3;

export const PASS = "PASS";
export const FAIL = "FAIL";
/** The step or job reads a value only a GitHub runner has, or needs another OS. */
export const NOT_LOCAL = "NOT LOCAL";
/** A job this one needs failed. */
export const BLOCKED = "BLOCKED";

/**
 * `text` with every `${{ name }}` replaced from `context`, or `null` when it
 * names a value this machine does not have.
 *
 * @param {string} text
 * @param {Record<string, string>} context
 * @returns {string | null}
 */
export function expand(text, context) {
  const [head, ...rest] = text.split(EXPRESSION_OPEN);
  return rest.reduce((expanded, part) => {
    const close = part.indexOf(EXPRESSION_CLOSE);
    const value = context[part.slice(0, close).trim()];
    return expanded === null || value === undefined
      ? null
      : `${expanded}${value}${part.slice(close + EXPRESSION_CLOSE.length)}`;
  }, head);
}

/** A step ready to run, or `null` when it needs a value only a runner has. */
export function localStep(job, step, context) {
  const body = expand(step.body, context);
  const env = Object.entries({ ...job.env, ...step.env }).map(([key, value]) => [key, expand(value, context)]);
  if (body === null || env.some(([, value]) => value === null)) return null;
  return { name: step.name, body, env: Object.fromEntries(env), directory: step.directory, shell: step.shell };
}

/** The jobs in an order that runs each one after every job it needs. */
export function inDependencyOrder(jobs) {
  const ordered = [];
  const visit = (job) => {
    if (ordered.includes(job)) return;
    jobs.filter(({ id }) => job.needs.includes(id)).forEach(visit);
    ordered.push(job);
  };
  jobs.forEach(visit);
  return ordered;
}

/** One context per matrix row; a job without a matrix runs once. */
function matrixContexts(job, outputs) {
  if (!job.matrix) return [{}];
  if (!outputs.matrix) throw new Error(`${job.id} reads its matrix from a job that has not run: add ${job.needs.join(" ")}`);
  return JSON.parse(outputs.matrix).include.map((row) =>
    Object.fromEntries(Object.entries(row).map(([key, value]) => [`matrix.${key}`, value])));
}

/** The `name=value` lines the steps wrote to GITHUB_OUTPUT. */
function readOutputs(path) {
  return Object.fromEntries(readFileSync(path, "utf8").split("\n").filter(Boolean).map((line) => {
    const equals = line.indexOf("=");
    return [line.slice(0, equals), line.slice(equals + 1)];
  }));
}

function runStep(step, files, log) {
  const descriptor = openSync(log, "w");
  try {
    const { status, error } = spawnSync("bash", [...(step.shell ? NAMED_BASH : DEFAULT_BASH), "-c", step.body], {
      cwd: resolve(repoRoot, step.directory),
      env: { ...process.env, CI: "true", GITHUB_OUTPUT: files.outputs, GITHUB_STEP_SUMMARY: files.summary, ...step.env },
      stdio: ["ignore", descriptor, descriptor],
    });
    if (error) writeFileSync(descriptor, `${error.message}\n`);
    return status === 0 ? PASS : FAIL;
  } finally {
    closeSync(descriptor);
  }
}

/** Runs one job for one matrix row, stopping at the first failing step. */
function runRow(job, context, files, results) {
  for (const step of job.steps) {
    const local = localStep(job, step, context);
    const label = [job.id, context["matrix.name"], step.name].filter(Boolean).join(" / ");
    const log = join(files.directory, `${String(results.length).padStart(LOG_NUMBER_WIDTH, "0")}-${job.id}.log`);
    const started = Date.now();
    const status = local ? runStep(local, files, log) : NOT_LOCAL;
    const seconds = Math.round((Date.now() - started) / MS_PER_SECOND);
    results.push({ status, label, seconds });
    console.log(`${status}  ${label}  ${seconds}s${local ? `  ${log}` : ""}`);
    if (status === FAIL) return FAIL;
  }
  return PASS;
}

function runJob(job, settled, files, results) {
  if (!job.runsOn.startsWith(LINUX_RUNNER)) return NOT_LOCAL;
  if (job.needs.some((id) => [FAIL, BLOCKED].includes(settled[id]))) return BLOCKED;
  const context = { "github.token": process.env.GITHUB_TOKEN ?? "" };
  const rows = matrixContexts(job, readOutputs(files.outputs))
    .map((row) => runRow(job, { ...context, ...row }, files, results));
  return rows.includes(FAIL) ? FAIL : PASS;
}

/** A clean log directory with the two files GitHub hands every step. */
function stepFiles(directory) {
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  const files = { directory, outputs: join(directory, "outputs"), summary: join(directory, "summary.md") };
  [files.outputs, files.summary].forEach((path) => writeFileSync(path, ""));
  return files;
}

/**
 * Runs the `requested` jobs of a workflow, or all of them when none is named.
 *
 * @param {string} workflow the workflow source
 * @param {string[]} requested
 * @param {string} logDirectory emptied first, then given one log per step
 * @returns {{settled: Record<string, string>, results: {status: string, label: string, seconds: number}[]}}
 */
export function runJobs(workflow, requested, logDirectory) {
  const jobs = inDependencyOrder(workflowJobs(workflow));
  const unknown = requested.filter((id) => !jobs.some((job) => job.id === id));
  if (unknown.length > 0) throw new Error(`the workflow has no job named ${unknown.join(", ")}`);
  const files = stepFiles(logDirectory);
  const settled = {};
  const results = [];
  for (const job of jobs.filter(({ id }) => requested.length === 0 || requested.includes(id))) {
    settled[job.id] = runJob(job, settled, files, results);
    if ([NOT_LOCAL, BLOCKED].includes(settled[job.id])) console.log(`${settled[job.id]}  ${job.id}`);
  }
  return { settled, results };
}

function main(requested) {
  const { settled, results } = runJobs(readFileSync(join(repoRoot, WORKFLOW), "utf8"), requested, LOG_DIRECTORY);
  const passed = results.filter(({ status }) => status === PASS).length;
  const failed = Object.keys(settled).filter((id) => [FAIL, BLOCKED].includes(settled[id]));
  console.log(`\n${passed} steps passed; failed or blocked jobs: ${failed.join(", ") || "none"}`);
  return failed.length > 0 || passed === 0 ? 1 : 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) process.exitCode = main(process.argv.slice(2));

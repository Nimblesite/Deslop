// [VSIX-PAIR-COMPARE] Holds the real client's `deslop/pairCompare` replies so a
// test can see what the user sees while the engine is still measuring a pair.
// The real deslop-lsp answers every request; only delivery is held.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";
import type { ReportOccurrence } from "../types/report";
import { occurrence } from "./cluster.helpers";
import { tempFile } from "./unit/temp-file.helpers";
import { PAIR_COMPARE_METHOD } from "../compare/title";
import { CLOSE_ALL_EDITORS, waitForDiff } from "./compare.helpers";

/** One compare asks the engine for exactly one verdict. */
export const ONE_VERDICT = 1;
export const ONE_CLICK = 1;
const NO_VERDICTS = 0;
const HELD_FAILURE = "pair compare failed while held";

/** The real client's pair-compare replies, held until released. */
export interface HeldVerdicts {
  /** How many verdicts the extension has asked for since holding began. */
  readonly count: () => number;
  /** Delivers every held reply and restores the client. */
  readonly release: () => void;
}

/** Options for a hold: `fail` delivers each held reply as a rejection. */
export interface HoldOptions {
  readonly fail?: boolean;
}

type SendRequest = (method: string, params: unknown) => Promise<unknown>;

/** Holds every `deslop/pairCompare` reply on `client` until `release`. */
export function holdPairVerdicts(client: LanguageClient, options: HoldOptions = {}): HeldVerdicts {
  const target = client as unknown as { sendRequest: SendRequest };
  const original: SendRequest = target.sendRequest.bind(client);
  const waiting: Array<() => void> = [];
  let asked = NO_VERDICTS;
  let released = false;
  target.sendRequest = async (method: string, params: unknown) => {
    if (method !== PAIR_COMPARE_METHOD) return await original(method, params);
    asked += 1;
    const reply = await original(method, params);
    if (!released) {
      await new Promise<void>((resolve) => {
        waiting.push(resolve);
      });
    }
    if (options.fail) throw new Error(HELD_FAILURE);
    return reply;
  };
  return {
    count: () => asked,
    release: () => {
      released = true;
      target.sendRequest = original;
      waiting.splice(0).forEach((resolve) => resolve());
    },
  };
}

/** Every open diff tab across all editor groups. */
export function openDiffTabList(): vscode.Tab[] {
  return vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => tab.input instanceof vscode.TabInputTextDiff);
}

/** How many diff tabs are open across every editor group. */
export function openDiffTabs(): number {
  return openDiffTabList().length;
}

/** Builds sequential UTF-8 byte-range occurrences for contiguous `parts` in `file`. */
export function sequentialOccurrences(file: string, parts: readonly string[]): ReportOccurrence[] {
  let start = 0;
  return parts.map((text) => {
    const end = start + Buffer.byteLength(text, "utf8");
    const range = occurrence(file, start, end);
    start = end;
    return range;
  });
}

/** Stages a temporary file holding `parts.join("")` and returns its directory, path, and byte ranges. */
export function stageSequentialFixture(
  prefix: string,
  filename: string,
  parts: readonly string[],
): { dir: string; file: string; occurrences: ReportOccurrence[] } {
  const { dir, file } = tempFile(prefix, filename);
  fs.writeFileSync(file, parts.join(""), "utf8");
  return { dir, file, occurrences: sequentialOccurrences(file, parts) };
}

/**
 * Clicks `command` `clicks` times with its verdicts held, runs `check` while
 * they are still undelivered, then releases the replies and the pending clicks.
 */
export async function whileVerdictsHeld<T>(
  client: LanguageClient,
  clicks: number,
  command: string,
  args: readonly unknown[],
  hold: HoldOptions,
  check: (verdicts: HeldVerdicts) => Promise<T>,
): Promise<T> {
  await vscode.commands.executeCommand(CLOSE_ALL_EDITORS);
  const verdicts = holdPairVerdicts(client, hold);
  const pending = Array.from({ length: clicks }, () => vscode.commands.executeCommand(command, ...args));
  try {
    return await check(verdicts);
  } finally {
    verdicts.release();
    await Promise.all(pending);
  }
}

/** Runs `command` once with its verdicts held and returns the diff it opened while they were held. */
export async function diffOpenedWhileVerdictPending(
  client: LanguageClient,
  command: string,
  ...args: unknown[]
): Promise<vscode.TabInputTextDiff> {
  return await whileVerdictsHeld(client, ONE_CLICK, command, args, {}, async (verdicts) => {
    const diff = await waitForDiff();
    assert.equal(
      verdicts.count(),
      ONE_VERDICT,
      `${command}: the engine was asked for exactly one verdict, still undelivered when the diff opened`,
    );
    return diff.input;
  });
}

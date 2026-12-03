// Shared reader for the extension manifest under test.
// Non-`.test.ts` so the Mocha glob does not load this as a suite.
//
// Every unit suite that validates a package.json contribution parses the
// manifest through this one function, so the read path (and the resolve
// from `out/test/unit` back to the extension root) exists exactly once.

import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";

/** The extension root from compiled or source unit tests. */
export function extensionRoot(): string {
  return path.resolve(__dirname, "../../..");
}

/** A minimal extension context for direct command tests. */
export function fakeExtensionContext(): vscode.ExtensionContext {
  const root = extensionRoot();
  return {
    subscriptions: { push: () => {} },
    extensionPath: root,
    extensionUri: vscode.Uri.file(root),
    extension: { packageJSON: { version: "0.0.0" } },
  } as unknown as vscode.ExtensionContext;
}

/** A `contributes.commands` entry. */
export interface CommandContribution {
  command: string;
  title: string;
}

/** A `contributes.menus` entry. */
export interface MenuContribution {
  command: string;
  when?: string;
  group?: string;
}

/** A `contributes.colors` entry. */
export interface ColorContribution {
  id: string;
  description: string;
  defaults: Record<string, string>;
}

/** A `contributes.configuration.properties` entry. Object-typed settings
 * declare their own nested `properties` and `additionalProperties`: that
 * nested schema is the contract VS Code validates a user's settings
 * against, so suites assert it rather than the prose description. */
export interface ConfigurationProperty {
  default?: unknown;
  description?: string;
  enum?: unknown[];
  type?: string;
  properties?: Record<string, ConfigurationProperty>;
  additionalProperties?: boolean;
  scope?: string;
}

/** The subset of `package.json` the unit suites assert against. */
export interface PackageContribution {
  name: string;
  publisher: string;
  keywords: string[];
  activationEvents: string[];
  contributes: {
    colors: ColorContribution[];
    commands: CommandContribution[];
    menus: Record<string, MenuContribution[]>;
    configuration: {
      properties: Record<string, ConfigurationProperty>;
    };
  };
}

/** Parses the extension's `package.json` as structured data. */
export function extensionPackage(): PackageContribution {
  const packagePath = path.join(extensionRoot(), "package.json");
  return JSON.parse(fs.readFileSync(packagePath, "utf8")) as PackageContribution;
}

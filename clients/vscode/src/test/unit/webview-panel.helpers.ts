// Shared fake VS Code WebviewPanel helper for unit tests.
// Non-`.test.ts` so Mocha does not load this as a suite.

import * as vscode from "vscode";

export interface FakeWebviewPanel<M> {
  readonly panel: vscode.WebviewPanel;
  readonly messages: M[];
  readonly fireReady: () => void;
  readonly fireMessage: (message: unknown) => void;
  readonly fireDispose: () => void;
}

/** Creates an in-memory WebviewPanel stub recording posted messages and lifecycle hooks. */
export function fakeWebviewPanel<M>(): FakeWebviewPanel<M> {
  const messages: M[] = [];
  const receivers: ((message: unknown) => void)[] = [];
  const disposers: (() => void)[] = [];
  const webview = {
    cspSource: "vscode-resource:",
    html: "",
    asWebviewUri: (uri: vscode.Uri) => uri,
    postMessage: (message: M) => {
      messages.push(message);
      return Promise.resolve(true);
    },
    onDidReceiveMessage: (handler: (message: unknown) => void) => {
      receivers.push(handler);
      return {
        dispose: () => {
          const index = receivers.indexOf(handler);
          if (index >= 0) receivers.splice(index, 1);
        },
      };
    },
  };
  const panel = {
    webview,
    reveal: () => {},
    onDidDispose: (handler: () => void) => {
      disposers.push(handler);
      return { dispose: () => {} };
    },
  } as unknown as vscode.WebviewPanel;
  return {
    panel,
    messages,
    fireReady: () => receivers.slice().forEach((handler) => handler({ kind: "ready" })),
    fireMessage: (message: unknown) => receivers.slice().forEach((handler) => handler(message)),
    fireDispose: () => disposers.slice().forEach((handler) => handler()),
  };
}

/** Stubs `vscode.window.createWebviewPanel` around `open()` and disposes cleanly after `body`. */
export function withStubbedWebviewPanel<M>(
  open: () => void,
  body: (fake: FakeWebviewPanel<M>) => void,
): void {
  const fake = fakeWebviewPanel<M>();
  const windowApi = vscode.window as unknown as { createWebviewPanel: unknown };
  const original = windowApi.createWebviewPanel;
  windowApi.createWebviewPanel = () => fake.panel;
  try {
    open();
    body(fake);
  } finally {
    fake.fireDispose();
    windowApi.createWebviewPanel = original;
  }
}

/** Returns the most recently posted message matching `kind`, if any. */
export function lastOfKind<M extends { readonly kind?: string }>(
  messages: readonly M[],
  kind: string,
): M | undefined {
  return [...messages].reverse().find((message) => message.kind === kind);
}

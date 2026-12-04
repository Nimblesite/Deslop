// Shared TS-AST parsing and walking for source-level pins. The Preact
// webviews cannot run under vscode-test (no DOM, separate esbuild bundle),
// so unit tests inspect the parsed source tree instead of executing it, and
// extension-host render paths are pinned the same way. One parser and one
// walker, reused by every source test — no per-file copies.

import * as fs from "node:fs";
import * as path from "node:path";
import * as ts from "typescript";

/** Absolute path to a file under clients/vscode/webview-ui/src. */
export function webviewUiPath(relativePath: string): string {
  return path.resolve(__dirname, "../../../webview-ui/src", relativePath);
}

/** Absolute path to a file under clients/vscode. */
export function extensionPath(relativePath: string): string {
  return path.resolve(__dirname, "../../..", relativePath);
}

/** Parses any TypeScript or TSX file into a TypeScript AST. */
export function parseTypeScriptSource(sourcePath: string, scriptKind: ts.ScriptKind): ts.SourceFile {
  const source = fs.readFileSync(sourcePath, "utf8");
  return ts.createSourceFile(sourcePath, source, ts.ScriptTarget.Latest, true, scriptKind);
}

/** Parses a webview-ui source file into a TypeScript AST. */
export function parseWebviewSource(
  relativePath: string,
  scriptKind: ts.ScriptKind = ts.ScriptKind.TSX,
): ts.SourceFile {
  return parseTypeScriptSource(webviewUiPath(relativePath), scriptKind);
}

/** Every node under `root` (inclusive) that satisfies `predicate`, in
 * source order. A type-guard `predicate` narrows the result. */
export function descendants<T extends ts.Node>(root: ts.Node, predicate: (node: ts.Node) => node is T): T[];
export function descendants(root: ts.Node, predicate: (node: ts.Node) => boolean): ts.Node[];
export function descendants(root: ts.Node, predicate: (node: ts.Node) => boolean): ts.Node[] {
  const matches: ts.Node[] = [];
  function visit(node: ts.Node): void {
    if (predicate(node)) matches.push(node);
    node.forEachChild(visit);
  }
  visit(root);
  return matches;
}

/** Whether any node under `node` (inclusive) satisfies `predicate`. */
export function hasDescendant(node: ts.Node, predicate: (node: ts.Node) => boolean): boolean {
  if (predicate(node)) return true;
  let found = false;
  node.forEachChild((child) => {
    if (!found) found = hasDescendant(child, predicate);
  });
  return found;
}

/** The tag an opening or self-closing JSX element names. */
export function jsxTagName(node: ts.JsxOpeningLikeElement): string {
  const name = node.tagName;
  return ts.isIdentifier(name) ? name.text : name.getText();
}

/** The attribute of `node` called `name`, or undefined when absent. */
export function jsxAttribute(node: ts.JsxOpeningLikeElement, name: string): ts.JsxAttribute | undefined {
  return node.attributes.properties.find(
    (attr): attr is ts.JsxAttribute => ts.isJsxAttribute(attr) && attr.name.getText() === name,
  );
}

/** Every opening or self-closing JSX element under `root` named `tag`. */
export function jsxElementsNamed(root: ts.Node, tag: string): ts.JsxOpeningLikeElement[] {
  return descendants(
    root,
    (node): node is ts.JsxOpeningLikeElement =>
      (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) && jsxTagName(node) === tag,
  );
}

/** A template literal with its holes written as `${expression}`; any other expression verbatim. */
function templateText(node: ts.Node): string {
  if (ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
  if (!ts.isTemplateExpression(node)) return node.getText();
  const parts: string[] = [node.head.text];
  for (const span of node.templateSpans) parts.push("${", span.expression.getText(), "}", span.literal.text);
  return parts.join("");
}

/** The `label` attribute of `node` as text, or undefined when it has none. */
export function jsxLabelText(node: ts.JsxOpeningLikeElement): string | undefined {
  const initializer = jsxAttribute(node, "label")?.initializer;
  if (!initializer) return undefined;
  if (ts.isStringLiteral(initializer)) return initializer.text;
  return ts.isJsxExpression(initializer) && initializer.expression
    ? templateText(initializer.expression)
    : initializer.getText();
}

/** The component the webviews badge a cluster row with. */
const CLUSTER_BADGE_COMPONENT = "ClusterBadge";

/** The `label` of every `<ClusterBadge>` under `root`: what a row shows as the cluster's identity. */
export function clusterBadgeLabelTemplates(root: ts.Node): string[] {
  return jsxElementsNamed(root, CLUSTER_BADGE_COMPONENT)
    .map(jsxLabelText)
    .filter((label): label is string => label !== undefined);
}

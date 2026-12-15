import * as path from "node:path";
import * as vscode from "vscode";

function workspaceRoot(): string | undefined {
  return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
}

export function resolveWorkspacePath(filePath: string): string {
  if (path.isAbsolute(filePath)) return filePath;
  const root = workspaceRoot();
  return root ? path.join(root, filePath) : filePath;
}

function workspaceRelative(filePath: string): string {
  const root = workspaceRoot();
  if (!root) return path.normalize(filePath);
  const relative = path.relative(root, filePath);
  const outside = relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative);
  return outside ? path.normalize(filePath) : relative;
}

/**
 * [LIVE-FILE-LOOKUP] One spelling per file, however a report or an editor
 * names it: the workspace-relative path a report carries. A report path is
 * already in that form, so an edit never resolves every finding's path.
 */
export function fileKey(filePath: string): string {
  const named = path.isAbsolute(filePath) ? workspaceRelative(filePath) : filePath;
  return named.replace(/\\/g, "/");
}

/**
 * A test for paths naming the file at `filePath`; a namesake in another folder
 * never matches. The file is resolved once, however many findings are tested.
 */
export function isFile(filePath: string): (candidate: string) => boolean {
  const key = fileKey(filePath);
  return (candidate) => fileKey(candidate) === key;
}

export function shortPath(filePath: string): string {
  const slash = Math.max(filePath.lastIndexOf("/"), filePath.lastIndexOf("\\"));
  return slash >= 0 ? filePath.slice(slash + 1) : filePath;
}

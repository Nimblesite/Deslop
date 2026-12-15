import * as path from "node:path";
import * as vscode from "vscode";

export function resolveWorkspacePath(filePath: string): string {
  if (path.isAbsolute(filePath)) return filePath;
  const root = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  return root ? path.join(root, filePath) : filePath;
}

/** [LIVE-FILE-LOOKUP] One spelling per file, however a report or an editor names it. */
export function fileKey(filePath: string): string {
  return path.normalize(resolveWorkspacePath(filePath)).replace(/\\/g, "/");
}

/** Whether both paths name one file; a namesake in another folder never matches. */
export function sameFile(left: string, right: string): boolean {
  return fileKey(left) === fileKey(right);
}

export function shortPath(filePath: string): string {
  const slash = Math.max(filePath.lastIndexOf("/"), filePath.lastIndexOf("\\"));
  return slash >= 0 ? filePath.slice(slash + 1) : filePath;
}

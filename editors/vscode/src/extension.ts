import { existsSync } from "node:fs";
import { join } from "node:path";
import { commands, type ExtensionContext, type TextDocument, Uri, window, workspace, type WorkspaceFolder } from "vscode";
import { LanguageClient } from "vscode-languageclient/node";

/** One server per workspace folder, each running that folder's own `reylo`, and one for SQL files in no folder. */
const clients = new Map<string, LanguageClient>();
const OUTSIDE = "";

export function activate(context: ExtensionContext) {
  context.subscriptions.push(
    commands.registerCommand("reylo.restart", restart),
    workspace.onDidOpenTextDocument(opened),
    workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration("reylo")) void restart();
    }),
    workspace.onDidChangeWorkspaceFolders(({ removed }) => {
      for (const folder of removed) void stop(folder.uri.toString());
    }),
  );
  workspace.textDocuments.forEach(opened);
}

export async function deactivate() {
  await Promise.all([...clients.keys()].map(stop));
}

function opened(document: TextDocument) {
  if (document.languageId !== "sql" || (document.uri.scheme !== "file" && document.uri.scheme !== "untitled")) return;
  const folder = workspace.getWorkspaceFolder(document.uri);
  const key = folder ? folder.uri.toString() : OUTSIDE;
  if (!clients.has(key)) void start(key, folder);
}

async function start(key: string, folder: WorkspaceFolder | undefined) {
  const config = workspace.getConfiguration("reylo", folder);
  const args = ["lsp"];
  const dialect = config.get<string>("dialect");
  if (dialect) args.push("--dialect", dialect);
  if (config.get<boolean>("allowUrlCommand")) args.push("--allow-url-command");
  const command = executable(config.get<string>("path"), folder);
  // npm's Windows shim is a batch file, which Node starts only through a shell.
  const shell = process.platform === "win32" && /\.(cmd|bat)$/i.test(command);
  const documentSelector = folder
    ? [{ scheme: "file", language: "sql", pattern: `${folder.uri.fsPath.replace(/\\/g, "/")}/**/*` }]
    : [{ scheme: "file", language: "sql" }, { scheme: "untitled", language: "sql" }];
  const client = new LanguageClient(`reylo-${clients.size}`, "Reylo", { command, args, options: { cwd: folder?.uri.fsPath, shell } }, { documentSelector, workspaceFolder: folder });
  clients.set(key, client);
  try {
    await client.start();
  } catch (error) {
    // Leave no failed client behind, so that a restart, or the next SQL file opened, starts it again.
    clients.delete(key);
    void window.showErrorMessage(`Reylo's language server didn't start (${command} lsp): ${(error as Error).message}. Install reylo in the project, or set reylo.path, then run "Reylo: Restart the language server".`);
  }
}

async function stop(key: string) {
  const client = clients.get(key);
  clients.delete(key);
  await client?.stop().catch(() => {});
}

async function restart() {
  await Promise.all([...clients.keys()].map(stop));
  workspace.textDocuments.forEach(opened);
}

/** The setting, else the folder's own `reylo`, so the server runs the version the project types with, else the one on PATH. */
function executable(setting: string | undefined, folder: WorkspaceFolder | undefined): string {
  if (setting) return setting;
  const bin = process.platform === "win32" ? "reylo.cmd" : "reylo";
  const local = folder && join(Uri.joinPath(folder.uri, "node_modules", ".bin").fsPath, bin);
  return local && existsSync(local) ? local : "reylo";
}

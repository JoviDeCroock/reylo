import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { commands, type ExtensionContext, type TextDocument, Uri, window, workspace, type WorkspaceFolder } from "vscode";
import { type DocumentSelector, LanguageClient } from "vscode-languageclient/node";

/**
 * Every SQL document has one owner, and each owner one server: the outermost workspace folder that
 * holds the file, running that folder's own `reylo`; else the directory of a file in no folder; else,
 * for an untitled buffer, one server for them all. Each server's selector matches exactly the
 * documents it owns, so no document reaches two servers.
 */
type Owner = { key: string; folder?: WorkspaceFolder; directory?: string; selector: DocumentSelector };

const clients = new Map<string, LanguageClient>();

export function activate(context: ExtensionContext) {
  context.subscriptions.push(
    commands.registerCommand("reylo.restart", restart),
    workspace.onDidOpenTextDocument(opened),
    workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration("reylo")) void restart();
    }),
    // A folder added or removed changes which folder is outermost, so every owner is worked out again.
    workspace.onDidChangeWorkspaceFolders(() => void restart()),
  );
  workspace.textDocuments.forEach(opened);
}

export async function deactivate() {
  await Promise.all([...clients.keys()].map(stop));
}

function opened(document: TextDocument) {
  if (document.languageId !== "sql") return;
  const owner = ownerOf(document.uri);
  if (owner && !clients.has(owner.key)) void start(owner);
}

function ownerOf(uri: Uri): Owner | undefined {
  if (uri.scheme === "untitled") return { key: "untitled", selector: [{ scheme: "untitled", language: "sql" }] };
  if (uri.scheme !== "file") return undefined;
  const folder = (workspace.workspaceFolders ?? [])
    .filter((f) => f.uri.scheme === "file" && within(uri.fsPath, f.uri.fsPath))
    .sort((a, b) => a.uri.fsPath.length - b.uri.fsPath.length)[0];
  if (folder) return { key: `folder:${folder.uri.fsPath}`, folder, selector: [{ scheme: "file", language: "sql", pattern: `${glob(folder.uri.fsPath)}/**/*` }] };
  const directory = dirname(uri.fsPath);
  return { key: `directory:${directory}`, directory, selector: [{ scheme: "file", language: "sql", pattern: `${glob(directory)}/*` }] };
}

function within(path: string, folder: string): boolean {
  const relative = path.slice(folder.length);
  return path.startsWith(folder) && (relative === "" || relative.startsWith("/") || relative.startsWith("\\") || folder.endsWith("/") || folder.endsWith("\\"));
}

/** A path as a glob that matches it alone: forward slashes, and each character a glob reads taken literally. */
function glob(path: string): string {
  return path.replace(/\\/g, "/").replace(/[*?[\]{}]/g, "[$&]");
}

async function start(owner: Owner) {
  const config = workspace.getConfiguration("reylo", owner.folder);
  const args = ["lsp"];
  const dialect = config.get<string>("dialect");
  if (dialect) args.push("--dialect", dialect);
  if (config.get<boolean>("allowUrlCommand")) args.push("--allow-url-command");
  const command = executable(config.get<string>("path"), owner.folder);
  // npm's Windows shim is a batch file, which Node starts only through cmd.exe, and cmd.exe reads a
  // path with a space as two words unless it is quoted.
  const shell = process.platform === "win32" && /\.(cmd|bat)$/i.test(command);
  const cwd = owner.folder?.uri.fsPath ?? owner.directory;
  const client = new LanguageClient("reylo", "Reylo", { command: shell ? `"${command}"` : command, args, options: { cwd, shell } }, { documentSelector: owner.selector, workspaceFolder: owner.folder });
  clients.set(owner.key, client);
  try {
    await client.start();
  } catch (error) {
    // Leave no failed client behind, so that a restart, or the next SQL file opened, starts it again.
    clients.delete(owner.key);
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
  const local = folder && join(folder.uri.fsPath, "node_modules", ".bin", bin);
  return local && existsSync(local) ? local : "reylo";
}

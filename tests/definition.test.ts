import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { ROOT, languageServer } from "./helpers.ts";

// Go-to-definition from what a `.sql` module declares opens the `.sql` file at its statement, through
// the span map the content mapper returns (src/mapper.ts), and a hover shows the file's comment and
// statement, from the doc comments the module carries (src/doc-comment.ts). The language server
// runs as an editor runs it, `tsc --lsp --stdio` with runExternalCode on, over a SQLite project, so
// no server is needed.

type Position = { line: number; character: number };
type Range = { start: Position; end: Position };

function project(): string {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "reylo-definition-")));
  writeFileSync(join(root, "package.json"), `{ "type": "module" }`);
  writeFileSync(join(root, ".env"), "DATABASE_URL=file:./app.db\n");
  const db = new DatabaseSync(join(root, "app.db"));
  db.exec("create table posts (id integer primary key, title text not null, body text)");
  db.close();
  mkdirSync(join(root, "node_modules"), { recursive: true });
  symlinkSync(ROOT, join(root, "node_modules", "reylo"));
  const compilerOptions = { target: "esnext", module: "nodenext", lib: ["esnext"], types: [], strict: true, noEmit: true, skipLibCheck: true, allowImportingTsExtensions: true, paths: { "@/*": ["./*"] } };
  writeFileSync(join(root, "tsconfig.json"), JSON.stringify({ compilerOptions, contentMappers: [{ package: "reylo" }], include: ["main.ts"] }));
  mkdirSync(join(root, "queries"));
  writeFileSync(join(root, "queries", "posts.sql"), "\n-- every post after one\nselect id, title, body\nfrom posts\nwhere id > :after\n");
  // SQLite's `@name` at the start of a line, which outside a code block TypeScript reads as a tag.
  writeFileSync(join(root, "queries", "add_post.sql"), "insert into posts (title, body)\nvalues (\n  @title,\n  @body\n)\n");
  writeFileSync(join(root, "main.ts"), `import posts from "@/queries/posts.sql";\nimport type { Row } from "@/queries/posts.sql";\nexport const query = posts;\nexport type Title = Row["title"];\nexport const sent = posts.sql;\nimport addPost from "@/queries/add_post.sql";\nexport const add = addPost;\n`);
  return root;
}

test("go-to-definition on a query and its Row opens the .sql file at its statement, on a column at its name, on its import's path at its top, and a hover shows its comment and statement", async () => {
  const root = project();
  const main = join(root, "main.ts");
  const text = readFileSync(main, "utf8");
  const at = (needle: string, offset: number): Position => {
    const before = text.slice(0, text.indexOf(needle) + offset).split("\n");
    return { line: before.length - 1, character: before.at(-1)!.length };
  };
  const lsp = languageServer(root);
  try {
    await lsp.request("initialize", { processId: process.pid, rootUri: pathToFileURL(root).href, capabilities: { textDocument: { definition: { linkSupport: true }, hover: { contentFormat: ["markdown"] } } }, initializationOptions: { runExternalCode: true } });
    lsp.notify("initialized", {});
    const uri = pathToFileURL(main).href;
    lsp.notify("textDocument/didOpen", { textDocument: { uri, languageId: "typescript", version: 1, text } });
    // The mapper analyzed the statement: the query's hover carries the row's columns.
    let hover = "";
    for (let i = 0; i < 100 && !hover.includes("title: string"); i++) {
      if (i) await new Promise((resolve) => setTimeout(resolve, 200));
      hover = (await lsp.request("textDocument/hover", { textDocument: { uri }, position: at("query = posts", 0) }))?.contents?.value ?? "";
    }
    assert.match(hover, /title: string;\s+body: string \| null;/);

    // The hover over the import shows the comment at the top of the file as prose, then the
    // statement as written; the one over its `.sql` the compiled statement, once, as its type,
    // without the comment naming the file. The doc comment's lines in the module move nothing the
    // definitions below land on.
    const hoverAt = async (position: Position): Promise<string> => (await lsp.request("textDocument/hover", { textDocument: { uri }, position }))?.contents?.value ?? "";
    const statementBlock = "```sql\nselect id, title, body\nfrom posts\nwhere id > :after\n```";
    const imported = await hoverAt(at("posts from", 0));
    assert.ok(imported.endsWith(`\nevery post after one\n\n${statementBlock}`), imported);
    // The query is declared under its file's name, which the hover over the import and over a use of it shows.
    assert.ok(imported.startsWith("```typescript\n(alias) const posts: Query<{\n    after: number;\n}, {"), imported);
    assert.ok((await hoverAt(at("= posts", 2))).startsWith("```typescript\n(alias) const posts: Query<"));
    const sent = await hoverAt(at("posts.sql;", 7));
    assert.match(sent, /^\(property\) sql: "\\n-- every post after one\\nselect id, title, body\\nfrom posts\\nwhere id > \?"$/m);
    assert.ok(!sent.includes("```sql"), sent);
    // A line of the statement that starts with `@` stays in the code block, not a tag after it.
    let added = "";
    for (let i = 0; i < 100 && !added.includes("```sql"); i++) {
      if (i) await new Promise((resolve) => setTimeout(resolve, 200));
      added = await hoverAt(at("addPost from", 0));
    }
    assert.ok(added.endsWith("\n```sql\ninsert into posts (title, body)\nvalues (\n  @title,\n  @body\n)\n```"), added);
    assert.ok(added.startsWith("```typescript\n(alias) const addPost: Query<"), added);

    // A file URI read back as its path: on Windows the server writes the drive in lowercase with its
    // colon encoded (`file:///c%3A/…`), and the system matches a path's letters without regard to case.
    const path = (uri: string) => (process.platform === "win32" ? fileURLToPath(uri).toLowerCase() : fileURLToPath(uri));
    const sql = path(pathToFileURL(join(root, "queries", "posts.sql")).href);
    // Lines 2 to 5 of the file: the comment above the statement, through `:after`. The import's path
    // opens the file at its top, where TypeScript puts a module specifier's definition itself.
    const statement: Range = { start: { line: 1, character: 0 }, end: { line: 4, character: 17 } };
    const top: Range = { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } };
    // A key of `Row` opens its column's name in the select list (src/intellisense.ts).
    const title: Range = { start: { line: 2, character: 11 }, end: { line: 2, character: 16 } };
    for (const [what, position, range] of [
      ["the import's path", at(`"@/queries/posts.sql"`, 3), top],
      ["the query", at("= posts", 3), statement],
      ["Row", at(`Row["title"]`, 1), statement],
      ["a column", at(`"title"]`, 2), title],
    ] as const) {
      const links: { targetUri: string; targetSelectionRange: Range }[] = await lsp.request("textDocument/definition", { textDocument: { uri }, position });
      assert.deepEqual(links.map((l) => [path(l.targetUri), l.targetSelectionRange]), [[sql, range]], what);
    }
  } finally {
    await lsp.close();
  }
});

test("a row's key opens and lists its column's name in the .sql file, which a rename leaves alone, and a code lens there counts its reads", async () => {
  const root = project();
  // `heading` and `total` are the statement's own names, which GROUP BY and ORDER BY name again;
  // `title` is the table's column.
  const statement = "select title as heading, count(*) as total, min(title)\nfrom posts\ngroup by heading\norder by total desc, heading\n";
  writeFileSync(join(root, "queries", "headings.sql"), statement);
  // Reylo's own `::int` is written into the statement SQLite reads as a CAST, longer than the text.
  const cast = "select :n::int as num, title as heading\nfrom posts\norder by heading\n";
  writeFileSync(join(root, "queries", "cast.sql"), cast);
  const reads = `import headings from "@/queries/headings.sql";\nimport posts from "@/queries/posts.sql";\nexport const lines = async (db: any) => (await headings.run(db)).map((r) => \`\${r.heading}: \${r.total}\`);\nexport const first = async (db: any) => (await posts.run(db, { after: 0 }))[0]?.title;\nimport type { Row as Heading } from "@/queries/headings.sql";\nexport const format = (r: Heading) => r.heading;\nimport cast from "@/queries/cast.sql";\nexport const casted = async (db: any) => (await cast.run(db, { n: 1 }))[0]?.heading;\n`;
  writeFileSync(join(root, "reads.ts"), reads);
  const tsconfig = JSON.parse(readFileSync(join(root, "tsconfig.json"), "utf8"));
  writeFileSync(join(root, "tsconfig.json"), JSON.stringify({ ...tsconfig, include: ["reads.ts"] }));
  const texts: Record<string, string> = { "reads.ts": reads, "queries/headings.sql": statement, "queries/cast.sql": cast, "queries/posts.sql": readFileSync(join(root, "queries", "posts.sql"), "utf8") };
  const uri = (file: string) => pathToFileURL(join(root, file)).href;
  const at = (file: string, needle: string, offset: number) => {
    const before = texts[file]!.slice(0, texts[file]!.indexOf(needle) + offset).split("\n");
    return { textDocument: { uri: uri(file) }, position: { line: before.length - 1, character: before.at(-1)!.length } };
  };
  // Each place as `file:line:column name`, in order.
  const named = (places: { uri?: string; targetUri?: string; range?: Range; targetSelectionRange?: Range; newText?: string }[]) =>
    places
      .map((p) => {
        const file = fileURLToPath(p.uri ?? p.targetUri!).slice(root.length + 1).replaceAll("\\", "/");
        const { start, end } = (p.range ?? p.targetSelectionRange)!;
        return `${file}:${start.line + 1}:${start.character + 1} ${texts[file]!.split("\n")[start.line]!.slice(start.character, end.character)}`;
      })
      .sort();
  const edits = (rename: { changes: Record<string, { range: Range }[]> }) => named(Object.entries(rename.changes).flatMap(([uri, edits]) => edits.map((e) => ({ uri, range: e.range }))));
  const lsp = languageServer(root, { referencesCodeLens: { enabled: true } });
  try {
    await lsp.request("initialize", { processId: process.pid, rootUri: pathToFileURL(root).href, capabilities: { workspace: { configuration: true } }, initializationOptions: { runExternalCode: true } });
    lsp.notify("initialized", {});
    for (const [file, text] of Object.entries(texts)) lsp.notify("textDocument/didOpen", { textDocument: { uri: uri(file), languageId: file.endsWith(".sql") ? "sql" : "typescript", version: 1, text } });
    let hover = "";
    for (let i = 0; i < 100 && !hover.includes("total: number"); i++) {
      if (i) await new Promise((resolve) => setTimeout(resolve, 200));
      hover = (await lsp.request("textDocument/hover", at("reads.ts", "r.total", 2)))?.contents?.value ?? "";
    }
    assert.match(hover, /total: number/);

    assert.deepEqual(named(await lsp.request("textDocument/definition", at("reads.ts", "r.total", 2))), ["queries/headings.sql:1:38 total"]);
    // The exported `Row` is the same row: its keys open the same names.
    assert.deepEqual(named(await lsp.request("textDocument/definition", at("reads.ts", "r.heading;", 2))), ["queries/headings.sql:1:17 heading"]);
    assert.deepEqual(named(await lsp.request("textDocument/definition", at("reads.ts", "?.title", 2))), ["queries/posts.sql:3:12 title"]);
    // A name after a `::type` is placed where the file writes it.
    assert.deepEqual(named(await lsp.request("textDocument/definition", at("reads.ts", "?.heading", 2))), ["queries/cast.sql:1:33 heading"]);
    assert.deepEqual(named(await lsp.request("textDocument/references", { ...at("queries/cast.sql", "order by heading", 9), context: { includeDeclaration: true } })), ["queries/cast.sql:1:33 heading", "queries/cast.sql:3:10 heading", "reads.ts:8:77 heading"]);
    // References from the name in the statement: where TypeScript reads the key, and where the
    // statement names it again.
    const references = await lsp.request("textDocument/references", { ...at("queries/headings.sql", "order by total", 9), context: { includeDeclaration: true } });
    assert.deepEqual(named(references), ["queries/headings.sql:1:38 total", "queries/headings.sql:4:10 total", "reads.ts:3:96 total"]);
    // From the statement, a name SQLite resolved to an `AS` name opens that name alone, and a keyword
    // nothing, beside a column with no place (`min(title)`).
    assert.deepEqual(named(await lsp.request("textDocument/definition", at("queries/headings.sql", "order by total", 10))), ["queries/headings.sql:1:38 total"]);
    assert.deepEqual(await lsp.request("textDocument/definition", at("queries/headings.sql", "from posts", 1)), []);
    assert.deepEqual(named(await lsp.request("textDocument/references", { ...at("queries/headings.sql", "group by heading", 9), context: { includeDeclaration: true } })), ["queries/headings.sql:1:17 heading", "queries/headings.sql:3:10 heading", "queries/headings.sql:4:22 heading", "reads.ts:3:82 heading", "reads.ts:6:41 heading"]);
    // A new name may mean another column to SQLite (a table's, which WHERE reads before an `AS`
    // name), so a rename edits no statement, from either side.
    assert.ok(edits(await lsp.request("textDocument/rename", { ...at("reads.ts", "r.heading", 2), newName: "title" })).every((edit) => edit.startsWith("reads.ts:")));
    assert.equal(await lsp.request("textDocument/prepareRename", at("queries/headings.sql", "order by total", 9)), undefined);

    const lenses: { range: Range; data: unknown }[] = await lsp.request("textDocument/codeLens", { textDocument: { uri: uri("queries/headings.sql") } });
    const counted = await Promise.all(lenses.map(async (lens) => `${named([{ uri: uri("queries/headings.sql"), range: lens.range }])[0]}: ${(await lsp.request("codeLens/resolve", lens)).command.title}`));
    // The reads through `.run()` and the statement's own: a lens counts one declaration's.
    assert.deepEqual(counted, ["queries/headings.sql:1:17 heading: 3 references", "queries/headings.sql:1:38 total: 2 references"]);
  } finally {
    await lsp.close();
  }
});

test("a project that emits declarations writes the type of a value that holds a query", () => {
  const root = project();
  writeFileSync(join(root, "emit.ts"), `import posts from "@/queries/posts.sql";\nexport const handle = posts;\n`);
  const tsconfig = JSON.parse(readFileSync(join(root, "tsconfig.json"), "utf8"));
  const compilerOptions = { ...tsconfig.compilerOptions, noEmit: false, declaration: true, emitDeclarationOnly: true, outDir: "out", rootDir: "." };
  writeFileSync(join(root, "tsconfig.emit.json"), JSON.stringify({ ...tsconfig, compilerOptions, include: ["emit.ts"] }));
  const run = spawnSync(process.execPath, [join(ROOT, "node_modules", "typescript", "bin", "tsc"), "--runExternalCode", "-p", "tsconfig.emit.json"], { cwd: root, encoding: "utf8" });
  assert.equal(run.status, 0, run.stdout + run.stderr);
  const emitted = readFileSync(join(root, "out", "emit.d.ts"), "utf8");
  assert.match(emitted, /export declare const handle: import\("reylo"\)\.Query<\{\s+after: number;/);
  // The Standard Query member is named by the module's exported type, not written out.
  assert.match(emitted, /\n\s+readonly "~standard": import\("[^"]*posts\.sql"\)\.StandardQuery;\n/);
});

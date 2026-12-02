// `reylo generate typescript`, which npm's `reylo` command runs here rather than in the binary
// (src/cli.ts): every `.sql` file the paths name, written into one TypeScript module of an export
// each. An export is the query the module a build step writes for its file defines (src/loader.ts),
// typed as the content mapper declares it (src/mapper-server.ts), so code that imports the file
// runs with no build step of Reylo's and type-checks on any TypeScript, with no content mapper.
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync, readFileSync, statSync, writeFileSync, mkdirSync } from "node:fs";
import { basename, dirname, extname, matchesGlob, relative, resolve, sep } from "node:path";
import { styleText } from "node:util";
import { Session } from "./analyze.ts";
import { leadingComment, statementAfter, docComment } from "./doc-comment.ts";
import { compiledText, DEFINE, moduleDefinition, moduleImports, moduleInputOf, moduleLibraries, type ModuleInput } from "./loader.ts";
import { moduleTypes, reyloImport } from "./module-types.ts";
import { geojsonTypesProblem, libraryProblem, PROJECT_FILE } from "./project.ts";
import type { Lexed } from "./engine.ts";
import type { Library } from "./codecs.ts";

export const GENERATE_TYPESCRIPT_USAGE = `Usage: reylo generate typescript <file.sql | directory | 'glob'> ... --out <file.ts>

Writes every .sql file's query into one TypeScript module, typed by the project's database: an
export each, named after its file in camelCase, so get_user.sql is getUser, with its parameters'
and row's types as getUser.Params and getUser.Row. Two files with one name fail. A directory is
searched for .sql files, leaving out node_modules, dist, build, out, target, coverage, hidden
directories and what git ignores in it, unless git ignores the directory itself; a glob in quotes
is expanded by Reylo. The module imports reylo's run time and needs no build step or content
mapper. Exits with 1 when any statement fails, writing nothing.`;

/** The first line of the file the generator writes, which it looks for before it writes over one. */
const MARK = "// Written by `reylo generate typescript`";

/** The directories a directory's search leaves out: dependencies and build output, as `reylo generate rust-sqlx` does (rust/reylo-build/src/files.rs). */
const SKIPPED = new Set(["node_modules", "dist", "build", "out", "target", "coverage"]);

/** Names no export may take: JavaScript's reserved words, those of strict code and modules, and `reylo`, the module's own import of the run time. The module's other imports are capitalized, as no export is. */
const RESERVED = new Set(
  "break case catch class const continue debugger default delete do else enum export extends false finally for function if import in instanceof new null return super switch this throw true try typeof var void while with yield let static implements interface package private protected public await arguments eval undefined reylo".split(" "),
);

const paint = (format: Parameters<typeof styleText>[0], text: string) => styleText(format, text);

/** A path from `base`, written with `/` on every system. */
const shown = (base: string, path: string) => relative(base, path).split(sep).join("/") || ".";

/** Runs `reylo generate typescript` with the arguments after the generator's name, and answers with the exit code. */
export async function generateTypescript(args: string[]): Promise<number> {
  if (args.includes("--help") || args.includes("-h")) {
    console.log(GENERATE_TYPESCRIPT_USAGE);
    return 0;
  }
  const inputs: string[] = [];
  let out: string | undefined;
  for (let i = 0; i < args.length; i++) {
    const arg = args[i]!;
    if (arg === "--out" || arg === "-o") {
      out = args[++i];
      if (out === undefined) return usage("--out takes a file");
    } else if (arg.startsWith("--out=")) out = arg.slice("--out=".length);
    else if (arg.startsWith("-")) return usage(`unknown option ${arg}`);
    else inputs.push(arg);
  }
  if (!inputs.length) return usage("name the .sql files, the directories or a glob to read, as 'src/**/*.sql'");
  if (out === undefined) return usage("name the file to write with --out, as --out src/queries.ts");
  if (![".ts", ".mts"].includes(extname(out))) return usage(`--out names a .ts or .mts file, not ${out}`);

  const base = process.cwd();
  const result = await generate(inputs, resolve(base, out), base);
  for (const session of Session.opened()) await session.close();
  if (!result.ok) {
    for (const line of result.errors) console.error(`${paint(["bold", "red"], "✗")} ${line}`);
    return 1;
  }
  if (result.changed) console.log(`${paint("green", "✓")} Wrote ${shown(base, result.path)}`);
  else console.log(paint("dim", `» No change to ${shown(base, result.path)}`));
  return 0;
}

function usage(message: string): number {
  console.error(`reylo generate: ${message} (reylo generate typescript --help)`);
  return 2;
}

export type Generated = { ok: true; path: string; changed: boolean } | { ok: false; errors: string[] };

/**
 * Writes the module of every `.sql` file `inputs` name, from `base`, to `out`: all of them, or
 * nothing where any file cannot be read, named or typed, with every reason, each naming its file.
 */
export async function generate(inputs: string[], out: string, base: string): Promise<Generated> {
  const found = gather(inputs, base);
  if (!Array.isArray(found)) return { ok: false, errors: found.errors };
  const errors: string[] = [];

  // Every file's export is named first, so that two files of one name fail before any is analyzed.
  const named = new Map<string, string>();
  for (const file of found) {
    const stem = file.slice(dirname(file).length + 1, -extname(file).length);
    const name = exportName(stem);
    if (name === undefined) errors.push(`${shown(base, file)}: ${JSON.stringify(stem)} is no export's name: name the file with letters, digits and underscores, starting with a letter, as get_user.sql`);
    else if (RESERVED.has(name)) errors.push(`${shown(base, file)}: ${name} is a word JavaScript reserves: rename the file`);
    else if (named.has(name)) errors.push(`${shown(base, named.get(name)!)} and ${shown(base, file)} are both the export ${name}: rename one`);
    else named.set(name, file);
  }
  if (errors.length) return { ok: false, errors };

  const queries: Query[] = [];
  for (const [name, file] of [...named].sort(([a], [b]) => (a < b ? -1 : 1))) {
    const query = await queryOf(name, file, base);
    if (Array.isArray(query)) errors.push(...query);
    else queries.push(query);
  }
  if (errors.length) return { ok: false, errors };
  const decimals = new Set(queries.flatMap((q) => q.imports.filter((i) => i.startsWith("import ReyloDecimal "))));
  if (decimals.size > 1) return { ok: false, errors: [`the queries' projects name different decimal libraries in js.codecs.decimal: generate each project's queries into a file of its own`] };
  // The module imports each codec's library, and names @types/geojson's types, from its own place,
  // which can be another package than the one the .sql files are in, beside which the build found them.
  const problems = [
    ...[...new Set(queries.flatMap((q) => q.libraries))].map((library) => libraryProblem(library, dirname(out))),
    queries.some((q) => q.geojson) ? geojsonTypesProblem(dirname(out)) : undefined,
  ].filter((problem) => problem !== undefined);
  if (problems.length) return { ok: false, errors: problems.map((problem) => `${shown(base, out)}: ${problem}`) };

  const from = inputs.map((input) => shown(dirname(out), resolve(base, input))).map((p) => (p === "." ? "its own directory" : p));
  const text = [
    `${MARK} from ${from.join(", ")}: edit the queries and run it again, never this file.`,
    `import * as reylo from "reylo/module";`,
    reyloImport(...queries.flatMap((q) => q.types)),
    ...new Set(queries.flatMap((q) => q.imports)),
    ...queries.map((q) => `\n${q.text}`),
    ``,
  ].join("\n");
  return write(out, text, shown(base, out));
}

type Query = { text: string; types: string[]; imports: string[]; libraries: Library[]; geojson: boolean };

/** One file's export: its definition and its types, with the libraries it imports; or why it cannot be written, each line naming the file. */
async function queryOf(name: string, file: string, base: string): Promise<Query | string[]> {
  const where = shown(base, file);
  let sql: string;
  try {
    sql = readFileSync(file, "utf8");
  } catch (e) {
    return [`${where}: cannot read it: ${(e as Error).message}`];
  }
  let input: ModuleInput;
  let session: Session;
  try {
    // The file runs wherever it is imported, on whichever driver, and passes every one.
    ({ input, session } = await moduleInputOf(file, sql));
  } catch (e) {
    // The build's errors start with the file's absolute path.
    const message = (e as Error).message;
    return [message.startsWith(file) ? `${where}${message.slice(file.length)}` : `${where}: ${message}`];
  }
  const { project } = session;
  let lexed: Lexed | undefined;
  try {
    lexed = await session.lex(sql);
  } catch {}
  const projectFile = project.file ? shown(base, project.file) : PROJECT_FILE;
  // The types the type check declares, and every error it would report in the file: the generated
  // module is the type check's only reading of it.
  const types = moduleTypes(sql, input.analysis, input.dialect, lexed, project.strictParams, projectFile, project.codecs, project.allowNestedArrays && input.dialect === "postgres");
  if (types.diagnostics.length) return types.diagnostics.map((d) => `${where}:${place(sql, d.start)}: ${d.message}`);
  const { imports } = moduleImports(input);
  const definition = moduleDefinition(input, { raw: JSON.stringify(input.raw), sql: JSON.stringify(compiledText(input)), params: JSON.stringify(input.params), piece: (name) => `reylo.${name}` }, true);
  const standard = [types.columns === undefined ? "" : `readonly columns: ${types.columns}`, input.analysis.ordered ? "readonly ordered: true" : ""].filter(Boolean);
  // The literal types go in the Query type directly rather than through the namespace's aliases,
  // so a hover shows the row's shape, as the content mapper declares it.
  const queryType = [
    `Query<${types.params}, ${types.row}, ${JSON.stringify(types.cardinality)}, ${JSON.stringify(input.dialect)}, ${types.queryError}> & {`,
    `  readonly source: string;`,
    ...(standard.length ? [`  readonly "~standard": { readonly query: { ${standard.join("; ")} } };`] : []),
    `}`,
  ].join("\n");
  const leading = leadingComment(sql, input.dialect);
  const notes = input.analysis.notes?.join("\n\n");
  const text = [
    `${docComment(leading.prose, statementAfter(sql, leading), notes)}export const ${name} = reylo.${DEFINE[input.dialect]}(${definition}) as ${queryType};`,
    `export declare namespace ${name} {`,
    `  type Params = ${indent(types.params)};`,
    `  type Row = ${indent(types.row)};`,
    `  type QueryError = ${indent(types.queryError)};`,
    `}`,
  ].join("\n");
  // A type names GeoJSON's only where the project's codecs say so, and outside the doc comments a
  // column's database comment writes, read in one pass with the strings as reyloImport reads them.
  const code = (t: string) => t.replace(/"(?:[^"\\]|\\.)*"|\/\*[\s\S]*?\*\//g, (m) => (m.startsWith('"') ? m : ""));
  const geojson = project.codecs.geometry !== undefined && [types.params, types.row, types.columns ?? ""].some((t) => code(t).includes(`import("geojson")`));
  return { text, types: [types.params, types.row, types.columns ?? ""], imports, libraries: [...moduleLibraries(input)], geojson };
}

/** `type` indented to sit inside the namespace, its first line where it starts. */
function indent(type: string): string {
  return type.replaceAll("\n", "\n  ");
}

/**
 * A file's stem as an export's name: its words in camelCase. Words are ASCII letters and digits,
 * which `_`, `-`, `.` and spaces separate and a capital starts (`get_user`, `get-user` and `GetUser`
 * are each `getUser`; `HTTPStatus` is `httpStatus`), as `reylo generate rust-sqlx` names a module
 * in snake_case (rust/reylo-build/src/generate.rs, `file_words`). A stem with any other character,
 * or whose name would start with a digit, has none.
 */
export function exportName(stem: string): string | undefined {
  if (!/^[A-Za-z0-9_\-. ]+$/.test(stem)) return undefined;
  const words = stem
    .split(/[_\-. ]+/)
    .filter(Boolean)
    .flatMap((part) => part.split(/(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])/))
    .map((w) => w.toLowerCase());
  const name = words.map((w, i) => (i === 0 ? w : w[0]!.toUpperCase() + w.slice(1))).join("");
  return /^[a-z]/.test(name) ? name : undefined;
}

/** The `.sql` files a path names, and those a directory's search left out because git ignores them, which a message saying none was found names. */
export type Found = { files: string[]; ignored: string[] };

/**
 * Every `.sql` file the paths `inputs` name, from `base`, sorted; or why there are none: each path
 * that cannot be read, or that git ignores every file found. As `reylo generate rust-sqlx` and
 * `reylo analyze` read them (rust/reylo-build/src/files.rs, `gather`): both are held to
 * rust/reylo-build/src/file-cases.json.
 */
export function gather(inputs: string[], base: string): string[] | { errors: string[] } {
  const files = new Set<string>();
  const ignored = new Set<string>();
  const errors: string[] = [];
  for (const input of inputs) {
    const found = sqlFiles(input, base);
    if (typeof found === "string") errors.push(found);
    else {
      for (const file of found.files) files.add(file);
      for (const file of found.ignored) ignored.add(file);
    }
  }
  if (errors.length) return { errors };
  if (!files.size) return { errors: [noneFound(inputs, [...ignored].sort(), base)] };
  return [...files].sort();
}

/** The message for paths that name no `.sql` file, which names the files git ignores among those found, since the files exist and naming one reads it. */
function noneFound(inputs: string[], ignored: string[], base: string): string {
  const under = `no .sql file under ${inputs.join(", ")}`;
  if (!ignored.length) return under;
  const listed = ignored.slice(0, 5).map((file) => shown(base, file));
  if (ignored.length > 5) listed.push(`${listed.pop()} and ${ignored.length - 5} more`);
  return `${under}: git ignores every one found (${listed.join(", ")}); name a file to read it`;
}

/**
 * The `.sql` files `path` names, from `base`: the file itself, every `.sql` file under a directory
 * (leaving out dependencies, build output, hidden directories and what git ignores below it), or
 * what a glob in quotes matches, as a shell expands it but without regard to case and passing over
 * build output, each directory it matches searched the same way; or why there are none. A path that
 * exists is itself, whatever characters it holds, as a directory named `[slug]` is.
 */
export function sqlFiles(path: string, base: string): Found | string {
  const found: Found = { files: [], ignored: [] };
  const full = resolve(base, path);
  const stat = statOf(full);
  if (stat?.isDirectory()) search(full, found);
  else if (stat) found.files.push(full);
  else if (/[*?[]/.test(path)) {
    const problem = globProblem(path);
    if (problem) return `${path} is not a glob Reylo reads: ${problem}`;
    const root = resolve(base, globRoot(path));
    const parts = path.slice(globRoot(path).length).split(SEPARATOR).filter(Boolean);
    // A glob that ends in a separator matches directories alone, as a shell's does.
    const directories = SEPARATOR.test(path.at(-1)!);
    for (const match of expand(root, parts)) {
      // A wildcard passes over what a directory's search leaves out, as `**` would otherwise reach
      // into `target/`, and over `.` and `..`.
      if (relative(root, match).split(sep).some((part) => SKIPPED.has(part) || part === "." || part === "..")) continue;
      // A link to a directory is passed over, as a directory's search passes over one, so that a directory reached by a link too is read once.
      if (linked(root, match)) continue;
      if (isDirectory(match)) search(match, found);
      else if (!directories && extname(match).toLowerCase() === ".sql") found.files.push(match);
    }
  } else return `${path} does not exist`;
  return { files: [...new Set(found.files)].sort(), ignored: [...new Set(found.ignored)].sort() };
}

/** What separates a path's components: `/`, and on Windows `\` too, as the glob crate reads them. */
const SEPARATOR = sep === "\\" ? /[/\\]/ : /\//;

const statOf = (path: string) => {
  try {
    return statSync(path);
  } catch {
    return undefined;
  }
};

const isDirectory = (path: string) => statOf(path)?.isDirectory() ?? false;

const lstatOf = (path: string) => {
  try {
    return lstatSync(path);
  } catch {
    return undefined;
  }
};

/** Whether `path`, or a directory it is in below `root`, is a link to a directory. */
function linked(root: string, path: string): boolean {
  for (let at = path; at.length > root.length && at.startsWith(root); at = dirname(at)) {
    if (lstatOf(at)?.isSymbolicLink() && isDirectory(at)) return true;
  }
  return false;
}

/**
 * What the glob of path components `parts` matches under `dir`, as the glob crate `reylo generate
 * rust-sqlx` reads one with matches it: a component with no wildcard is joined as it is, a wildcard
 * reads the directory and matches no name that starts with `.`, `**` is any number of directories,
 * and a glob that ends in `**` matches directories alone.
 */
function expand(dir: string, parts: string[]): string[] {
  const out: string[] = [];
  const children = (at: string) => {
    try {
      // What a directory's search leaves out is passed over here too, as every match under it is left out below.
      // A link to a directory is never followed, as every match through one is left out, and a link that loops would never end.
      return readdirSync(at)
        .filter((name) => !name.startsWith(".") && !SKIPPED.has(name))
        .map((name) => resolve(at, name))
        .filter((path) => !(lstatOf(path)?.isSymbolicLink() && isDirectory(path)));
    } catch {
      return [];
    }
  };
  // The paths `parts[at]` is next matched against, from `path`, as the crate's `fill_todo`.
  const fill = (path: string, at: number) => {
    const part = parts[at]!;
    if (!/[*?[]/.test(part)) {
      // A match reached through `.` or `..` is left out, as the glob crate's path keeps them.
      if (part === "." || part === "..") return;
      const next = resolve(path, part);
      if (existsSync(next)) (at + 1 === parts.length ? out.push(next) : fill(next, at + 1));
    } else for (const child of children(path)) visit(child, at);
  };
  const visit = (path: string, at: number) => {
    if (parts[at] === "**") {
      let last = at;
      while (parts[last + 1] === "**") last++;
      if (isDirectory(path)) {
        fill(path, last);
        if (last === parts.length - 1) return void out.push(path);
      } else if (last === parts.length - 1) return;
      at = last + 1;
    }
    if (!componentMatches(basename(path), parts[at]!)) return;
    if (at === parts.length - 1) out.push(path);
    else fill(path, at + 1);
  };
  if (parts.length) fill(dir, 0);
  return out;
}

/**
 * Whether the name `name` matches the glob component `part`, as the glob crate matches one without
 * regard to ASCII case: `*` is any run of characters, `?` one, `[…]` one of a set and `[!…]` one
 * outside it, a `]` first in the set being itself, and every other character itself, `{`, `(` and
 * `^` included. A range's ends are compared as code points, and without regard to case only where
 * both are ASCII letters, so that a range written backwards matches nothing.
 */
function componentMatches(name: string, part: string): boolean {
  type Token = { any: true } | { one: true } | { set: [string, string][]; negated: boolean } | { char: string };
  const p = [...part];
  const tokens: Token[] = [];
  for (let i = 0; i < p.length; i++) {
    if (p[i] === "*") tokens.push({ any: true });
    else if (p[i] === "?") tokens.push({ one: true });
    else if (p[i] === "[") {
      let j = i + 1;
      const negated = p[j] === "!";
      if (negated) j++;
      const set: [string, string][] = [];
      for (let first = true; j < p.length && (first || p[j] !== "]"); first = false) {
        if (p[j + 1] === "-" && j + 2 < p.length && p[j + 2] !== "]") (set.push([p[j]!, p[j + 2]!]), (j += 3));
        else (set.push([p[j]!, p[j]!]), j++);
      }
      tokens.push({ set, negated });
      i = j;
    } else tokens.push({ char: p[i]! });
  }
  const ascii = (c: string) => c.length === 1 && c.charCodeAt(0) < 128;
  const lower = (c: string) => (ascii(c) ? c.toLowerCase() : c);
  const same = (a: string, b: string) => a === b || (ascii(a) && ascii(b) && lower(a) === lower(b));
  const code = (c: string) => c.codePointAt(0)!;
  const inSet = (c: string, set: [string, string][]) =>
    set.some(([start, end]) => {
      if (start === end) return same(c, start);
      if (ascii(c) && /^[A-Za-z]$/.test(start) && /^[A-Za-z]$/.test(end) && code(lower(c)) >= code(lower(start)) && code(lower(c)) <= code(lower(end))) return true;
      return code(c) >= code(start) && code(c) <= code(end);
    });
  const n = [...name];
  // Each token's match from each place is worked out once, so that a run of `*` takes no longer than its name's length squared.
  const seen = new Map<number, boolean>();
  const from = (t: number, at: number): boolean => {
    const key = t * (n.length + 1) + at;
    if (!seen.has(key)) seen.set(key, step(t, at));
    return seen.get(key)!;
  };
  const step = (t: number, at: number): boolean => {
    if (t === tokens.length) return at === n.length;
    const token = tokens[t]!;
    if ("any" in token) {
      for (let k = at; k <= n.length; k++) if (from(t + 1, k)) return true;
      return false;
    }
    if (at === n.length) return false;
    const c = n[at]!;
    const ok = "one" in token || ("set" in token ? inSet(c, token.set) !== token.negated : same(c, token.char));
    return ok && from(t + 1, at + 1);
  };
  return from(0, 0);
}

/**
 * Why `path` is no glob, by the rules of the glob crate `reylo generate rust-sqlx` reads one with,
 * so that both refuse the same typos rather than match nothing: a run of more than two `*`, a `**`
 * that is not a whole path component, or a `[` that no `]` in its path component closes after a
 * character (two for `[!`).
 */
export function globProblem(path: string): string | undefined {
  const separator = (c: string | undefined) => c === undefined || SEPARATOR.test(c);
  for (let i = 0; i < path.length; i++) {
    if (path[i] === "*") {
      let stars = 1;
      while (path[i + stars] === "*") stars++;
      if (stars > 2) return "wildcards are either regular `*` or recursive `**`";
      if (stars === 2 && !(separator(path[i - 1]) && separator(path[i + 2]))) return "recursive wildcards must form a single path component";
      i += stars - 1;
    } else if (path[i] === "[") {
      const from = path[i + 1] === "!" ? i + 3 : i + 2;
      const close = from <= path.length ? path.indexOf("]", from) : -1;
      const end = path.slice(i).search(SEPARATOR);
      if (close < 0 || (end >= 0 && close > i + end)) return "invalid range pattern";
      i = close;
    }
  }
  return undefined;
}

/** The directory a glob's matches are all under: its path up to the first wildcard, with the separator that ends it where that is a root, as `/` and `C:\` are. */
function globRoot(path: string): string {
  const before = path.slice(0, path.search(/[*?[]/));
  const slash = Math.max(before.lastIndexOf("/"), sep === "\\" ? before.lastIndexOf("\\") : -1);
  if (slash < 0) return "";
  const root = before.slice(0, slash);
  return root === "" || (sep === "\\" && /^[A-Za-z]:$/.test(root)) ? path.slice(0, slash + 1) : root;
}

/**
 * Every `.sql` file under `dir` that git does not ignore, into `found`, and those it does into
 * `found.ignored`. Where git ignores `dir` itself it ignores everything under it, so a directory a
 * command names is read whole, as a file it names is. A repository inside it, a submodule or a
 * clone, is searched by its own rules, since git answers for no path inside a submodule.
 */
function search(dir: string, found: Found): void {
  const files: string[] = [];
  const nested: string[] = [];
  walk(dir, files, nested);
  let ignored = gitIgnored(dir, [...files, ...nested]);
  // Git ignores a directory that holds a tracked file only without its index.
  if (ignored.size && gitIgnored(dir, [dir], true).size) ignored = new Set();
  for (const file of files) (ignored.has(file) ? found.ignored : found.files).push(file);
  for (const repository of nested) {
    if (ignored.has(repository)) found.ignored.push(...everyFile(repository));
    else search(repository, found);
  }
}

/** Every `.sql` file under `dir`, the repositories inside it included, as `walk` reads one. */
function everyFile(dir: string): string[] {
  const files: string[] = [];
  const nested: string[] = [];
  walk(dir, files, nested);
  return [...files, ...nested.flatMap(everyFile)];
}

/**
 * Every `.sql` file under `dir` into `out`, leaving out the directories `SKIPPED` names and hidden
 * ones but `.server`, whose queries a framework keeps there; and each directory below it that is a
 * repository of its own into `nested`, unread.
 */
function walk(dir: string, out: string[], nested: string[]): void {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const path = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      if (SKIPPED.has(entry.name) || (entry.name.startsWith(".") && entry.name !== ".server")) continue;
      if (existsSync(resolve(path, ".git"))) nested.push(path);
      else walk(path, out, nested);
    } else if (entry.isFile() && extname(entry.name).toLowerCase() === ".sql") out.push(path);
  }
}

/** The paths among `paths` that git ignores, by its index too unless `noIndex`: none where git is missing, `dir` is in no repository, or git fails. */
function gitIgnored(dir: string, paths: string[], noIndex = false): Set<string> {
  if (!paths.length) return new Set();
  const r = spawnSync("git", ["-C", dir, "check-ignore", "--stdin", "-z", ...(noIndex ? ["--no-index"] : [])], { input: paths.join("\0"), encoding: "utf8", maxBuffer: 1 << 30 });
  // 0: some are ignored; 1: none is; anything else: what it wrote before it failed is no answer.
  // Git writes each path as it was given, but with `/` for `\` on Windows, which `resolve` turns back.
  return r.status === 0 ? new Set(r.stdout.split("\0").filter(Boolean).map((f) => resolve(dir, f))) : new Set();
}

/** The line and column, from 1, of a UTF-8 byte offset into `text`. */
function place(text: string, bytes: number): string {
  const before = Buffer.from(text, "utf8").subarray(0, bytes).toString("utf8");
  return `${before.split("\n").length}:${before.length - before.lastIndexOf("\n")}`;
}

/** Writes `text` to `path`, which messages call `name`, unless it already reads so; refuses to write over a file the generator did not write. */
function write(path: string, text: string, name: string): Generated {
  let old: string | undefined;
  try {
    old = readFileSync(path, "utf8");
  } catch {}
  if (old === text) return { ok: true, path, changed: false };
  if (old !== undefined && !old.startsWith(MARK)) return { ok: false, errors: [`${name} exists and reylo generate did not write it: move it, or name another file with --out`] };
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
  return { ok: true, path, changed: true };
}

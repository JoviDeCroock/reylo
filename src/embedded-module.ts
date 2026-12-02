// What Reylo's bundler plugins (src/placeholder.ts) put in place of src/embedded-migrations.ts: the project's
// migrations, which `migrate(ctx.storage)` runs on a Durable Object (src/migrate.ts), and nothing
// else of the project file, whose `direct_url` can hold a password. The migrations are those
// `reylo migrate deploy` runs, in its order: the lock's, or with no lock the files' names,
// `init.sql` first. Each object checks its own history against them before it runs any
// (src/migrate.ts), as a deploy does with no shadow database. The files are held to what a deploy
// holds them to first (`check` in engine/migrate/src/commands.rs): a file in the migrations
// directory that isn't a migration, a migration the lock doesn't list yet, one edited after it was
// locked, lines merged out of their order, and a schema.sql the lock's checksum isn't of give
// `migrate` the deploy's refusal to throw rather than migrations to run.
//
// Every bundle that imports reylo holds the placeholder, whether it calls `migrate` or not, so a
// project with no migrations gets none, and a lock that can't be read gives `migrate` its error to
// throw rather than failing a build that may never call it.
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { anyEngine, MissingEngine, type Engine } from "./engine.ts";
import { projectFileReader, type DeployFiles } from "./migrate-host.ts";
import { resolveProject } from "./project.ts";
import type { Migration } from "./migrate.ts";
import { canonical, normalized } from "./migration-text.ts";

/** Each part after its length, the first 4 bytes of the SHA-256 in hex, as `digest` writes a lock's checksums (engine/migrate/src/lock.rs). */
function digest(parts: string[]): string {
  const h = createHash("sha256");
  for (const part of parts) {
    const bytes = Buffer.from(part, "utf8");
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    h.update(length).update(bytes);
  }
  return h.digest("hex").slice(0, 8);
}

/** A lock entry's checksum, as `lock::checksum` writes it. */
export function lockChecksum(prev: string, name: string, sql: string): string {
  return digest([prev, "\n", name, "\n", canonical(normalized(sql))]);
}

/** The lock's checksum of schema.sql's text after the entry `last`, as `lock::schema_sum` writes it. */
export function schemaChecksum(last: string, sql: string): string {
  return digest(["schema\n", last, "\n", canonical(sql.replace(/\r\n/g, "\n"))]);
}

/** The version of the lock's format this reads, and older (`VERSION` in engine/migrate/src/lock.rs). */
const LOCK_VERSION = 1;

/** A lock's entry: a migration's name and its checksum. */
type LockEntry = { name: string; sum: string };

/**
 * A lock's text, read as `lock::of_text` reads it (engine/migrate/src/lock.rs), or why it doesn't
 * read: `schema`, the checksum of schema.sql, and `migrations`, each entry an object with its
 * `name` and its `checksum`, in either order, or, as locks were written up to 0.8.2, one string,
 * `<file> <checksum>`. An entry with a key it doesn't know, or with a key twice, is refused, as the
 * command line refuses it; a top-level key it doesn't know is passed over, as there. A lock whose
 * `version` is above the one it reads, which a newer Reylo wrote, is `newer`, and read no further.
 */
export function readLock(text: string): { schema?: string; entries: LockEntry[] } | { error: string } | { newer: number } {
  // A value and whether it was quoted: a quoted one as written, a plain one up to a comment.
  const quoted = (raw: string): { text: string; quoted: boolean } => {
    const v = raw.trim();
    const single = /^'((?:[^']|'')*)'(?:\s+#.*)?$/.exec(v);
    if (single) return { text: single[1]!.replace(/''/g, "'"), quoted: true };
    const double = /^"([^"\\]*)"(?:\s+#.*)?$/.exec(v);
    if (double) return { text: double[1]!, quoted: true };
    return { text: v.replace(/(^|\s+)#.*$/, ""), quoted: false };
  };
  const scalar = (raw: string) => quoted(raw).text;
  // `key: value` pairs, as a block mapping's line or a flow mapping's `{ a: b, c: d }`.
  const pair = (raw: string): [string, string] | undefined => {
    const m = /^([A-Za-z_]+):(?:\s+(.*))?$/.exec(raw.trim());
    return m ? [m[1]!, m[2] ?? ""] : undefined;
  };
  let schema: string | undefined;
  const items: { at: number; first: string; more: [number, string][] }[] = [];
  // The version first: a newer one may write the rest in a way this doesn't read. It is a version
  // only as digits with no leading zero, as `of_text` reads it; none, or YAML's null unquoted, is
  // version 1.
  const versions = [...text.matchAll(/^version:(.*)$/gm)].map((m) => quoted(m[1]!));
  if (versions.length === 1 && (versions[0]!.quoted || !["", "~", "null", "Null", "NULL"].includes(versions[0]!.text))) {
    const v = versions[0]!.text;
    if (!/^[1-9][0-9]{0,8}$/.test(v)) return { error: `\`version: ${v}\` isn't a lock's version` };
    if (Number(v) > LOCK_VERSION) return { newer: Number(v) };
  }
  // Under `migrations`, its entries; under `schema` or `version`, nothing more, since a value this
  // reads is on its key's line; under any other key, whatever it holds, passed over.
  let section: "migrations" | "value" | "other" | undefined;
  const seen = new Set<string>();
  let itemIndent: number | undefined;
  const lines = text.split(/\r?\n/);
  for (const [k, line] of lines.entries()) {
    const at = k + 1;
    if (!line.trim() || line.trim().startsWith("#")) continue;
    // A top-level key, but for an entry of `migrations` written without indentation, as YAML allows.
    if (!/^\s/.test(line) && !(section === "migrations" && line.startsWith("- "))) {
      const top = pair(line);
      if (!top) return { error: `its line ${at} doesn't parse` };
      if (seen.has(top[0])) return { error: `its line ${at} gives \`${top[0]}\` a second time` };
      seen.add(top[0]);
      section = top[0] === "migrations" ? "migrations" : top[0] === "schema" || top[0] === "version" ? "value" : "other";
      if (top[0] === "schema") schema = scalar(top[1]) || undefined;
      if (section === "migrations" && scalar(top[1]) !== "" && scalar(top[1]) !== "[]") return { error: `its line ${at} doesn't parse` };
      continue;
    }
    if (section === "other") continue;
    if (section === "value") return { error: `its line ${at} doesn't parse` };
    if (section !== "migrations") return { error: `its line ${at} doesn't parse` };
    // Every entry at the first one's indentation, and an entry's further lines deeper than it.
    const indent = line.length - line.trimStart().length;
    const item = /^\s*-\s+(.*)$/.exec(line);
    itemIndent ??= item ? indent : undefined;
    if (item && indent === itemIndent) items.push({ at, first: item[1]!, more: [] });
    else if (!item && items.length && indent > itemIndent!) items.at(-1)!.more.push([at, line]);
    else return { error: `its line ${at} doesn't parse` };
  }
  const entries: LockEntry[] = [];
  for (const { at, first, more } of items) {
    const flow = /^\{(.*)\}$/.exec(first.trim());
    const fields = flow ? flow[1]!.split(",").filter((f) => f.trim()).map((f) => [at, f] as [number, string]) : pair(first) ? [[at, first] as [number, string], ...more] : undefined;
    if (!fields) {
      // An entry as written up to 0.8.2: its name and its checksum, split by a space.
      const line = scalar(first);
      const space = line.indexOf(" ");
      if (space < 0 || more.length) return { error: `"${line}" is a migration's name and its checksum` };
      entries.push({ name: line.slice(0, space).trim(), sum: line.slice(space + 1).trim() });
      continue;
    }
    const entry: Partial<LockEntry> = {};
    for (const [line, field] of fields) {
      const kv = pair(field);
      if (!kv) return { error: `its line ${line} doesn't parse` };
      const key = kv[0] === "name" ? "name" : kv[0] === "checksum" ? "sum" : undefined;
      if (!key) return { error: `its line ${line} has \`${kv[0]}\`, which an entry doesn't have` };
      if (entry[key] !== undefined) return { error: `its line ${line} gives \`${kv[0]}\` a second time` };
      entry[key] = scalar(kv[1]);
    }
    if (!entry.name) return { error: `the entry at its line ${at} has no name` };
    if (!entry.sum) return { error: `the entry at its line ${at} has no checksum` };
    entries.push({ name: entry.name, sum: entry.sum });
  }
  return { ...(schema !== undefined && { schema }), entries };
}

/** A merge's conflict markers, by the rule of `conflicted` in engine/migrate/src/lock.rs: a line of seven or more `<` or `>` alone or before a space, which git and jj lengthen past a line in the file that starts like one. */
const CONFLICT = /^(<{7,}|>{7,})( |\r?$)/m;

/** A migration's file name, as `is_migration` reads it (engine/migrate/src/commands.rs), to which tests/migration-text.test.ts holds both. */
// The engine's `\d` is Unicode's decimal digits, so a name with those is a migration there too.
const MIGRATION = /^(init\.sql|\p{Nd}{14}_[a-z0-9_]+\.sql)$/u;

/** Whether a file of the migrations directory is a migration, by its name. */
export const isMigration = (name: string) => MIGRATION.test(name);

/** The order of two file names by their bytes, as the engine sorts them, where a plain `<` compares UTF-16 and differs past the basic plane. */
const compareNames = (a: string, b: string) => Buffer.compare(Buffer.from(a), Buffer.from(b));

/** What reads the project file: the engine, else, where none is installed, the deploy's own module, which reads it with the same code. */
async function projectEngine(): Promise<Pick<Engine, "call"> | MissingEngine> {
  const engine = await anyEngine();
  if (!(engine instanceof MissingEngine)) return engine;
  return projectFileReader().then((reader) => reader as Pick<Engine, "call">, () => engine);
}

/**
 * The refusal of a `schema.sql` beside the project file's `migrate.schema`, as every migration command
 * refuses it (`declared` in engine/cli/src/lib.rs), so that the schema has one source. A bundle runs
 * none of the key's commands, as a deploy runs none: it holds no schema to check, and the lock's
 * checksum of it is held by the commands of development and CI.
 */
function declaredBeside(project: { root: string; file: string | undefined; schemaDeclared: boolean }, schemaPath: string): string | undefined {
  if (!project.schemaDeclared || !existsSync(schemaPath)) return undefined;
  const shown = (p: string) => relative(project.root, p).split(sep).join("/");
  const file = project.file === undefined ? ".reylo.yaml" : shown(project.file);
  return `${file} sets migrate.schema, and ${shown(schemaPath)} is here too: the schema is declared in one place, so delete ${shown(schemaPath)}, or take migrate.schema out of ${file}`;
}

/** The project's migrations in the order they run, or why they can't be read; undefined for a project with none. */
export async function projectMigrations(root: string): Promise<{ list?: Migration[]; error?: string; watched: string[] }> {
  // The deploy runs on a connection its caller gives, so the project's own is never read (as in
  // `projectFiles`): a `direct_url` that runs a command doesn't run it.
  const project = resolveProject(await projectEngine(), root, process.env, { urlGiven: true });
  // The directory of Reylo's files, which `dir` names: the cache is `.cache/` inside it.
  const dir = dirname(project.cache);
  const shown = relative(project.root, dir) || ".";
  const migrationsDir = join(dir, "migrations");
  const lockPath = join(dir, "reylo.lock");
  // The lock's name before 0.8.0, refused as every migration command refuses it (`old_lock` in
  // engine/migrate/src/commands.rs): read as no lock, it would run the migrations in name order.
  const oldPath = join(dir, "reylo-lock.yaml");
  const schemaPath = join(dir, "schema.sql");
  const watched = [...(project.file ? [project.file] : []), lockPath, oldPath, migrationsDir, schemaPath];
  // A project file that couldn't be read may name another directory, whose migrations these aren't.
  if (project.unread !== undefined) return { error: project.unread, watched };
  const both = declaredBeside(project, schemaPath);
  if (both !== undefined) return { error: both, watched };
  if (!existsSync(migrationsDir)) return { watched };
  if (existsSync(oldPath)) {
    const error = existsSync(lockPath) ? `Both ${shown}/reylo-lock.yaml and ${shown}/reylo.lock are here: ${shown}/reylo.lock is the lock, and ${shown}/reylo-lock.yaml its name before 0.8.0, so keep ${shown}/reylo.lock and delete the other, with git rm ${shown}/reylo-lock.yaml, or rm ${shown}/reylo-lock.yaml in jj` : `The lock's old name is ${shown}/reylo-lock.yaml: rename it to ${shown}/reylo.lock, with git mv ${shown}/reylo-lock.yaml ${shown}/reylo.lock, or mv ${shown}/reylo-lock.yaml ${shown}/reylo.lock in jj`;
    return { error, watched };
  }
  // Every other entry but a hidden one is refused, lock or not (`stray_problem`).
  const files = readdirSync(migrationsDir).filter((f) => !f.startsWith("."));
  const strays = files.filter((f) => !MIGRATION.test(f));
  if (strays.length) {
    return { error: `${strays.length === 1 ? "Not a migration" : "Not migrations"}: ${strays.join(", ")}, in ${shown}/migrations, where a file is init.sql or <YYYYMMDDHHMMSS>_<name>.sql, the name in a-z, 0-9 and _`, watched };
  }
  const migrations = files.sort((a, b) => (a === "init.sql" ? -1 : b === "init.sql" ? 1 : compareNames(a, b)));
  let names: string[];
  if (existsSync(lockPath)) {
    const lock = readFileSync(lockPath, "utf8");
    // Two branches that each added a migration leave a merge's conflict markers in the lock.
    if (CONFLICT.test(lock)) return { error: `The lock has a merge conflict, in ${shown}/reylo.lock: keep main's lines, then run reylo migrate dev, which adds this branch's migrations back`, watched };
    const read = readLock(lock);
    if ("newer" in read) return { error: `A newer Reylo wrote ${shown}/reylo.lock: it is a lock of version ${read.newer}, and this reylo reads version ${LOCK_VERSION} and older, so upgrade reylo to read it`, watched };
    if ("error" in read) return { error: `Reylo can't read ${shown}/reylo.lock as a lock, since ${read.error}: write it again from a database that ran its migrations, with reylo migrate history pull`, watched };
    const { entries } = read;
    names = entries.map((e) => e.name);
    // Only a name among the migrations read above is one (`links` in engine/migrate/src/commands.rs).
    const missing = names.filter((n) => !migrations.includes(n));
    if (missing.length) return { error: `The lock lists ${missing.join(", ")}, which ${shown}/migrations doesn't have: write it back from a database that ran it, with reylo migrate history pull`, watched };
    // Each entry's checksum chains its file's text to the entry before it (`links` in engine/migrate/src/commands.rs).
    for (const [k, e] of entries.entries()) {
      const sql = readFileSync(join(migrationsDir, e.name), "utf8");
      const prev = k === 0 ? "" : entries[k - 1]!.sum;
      if (lockChecksum(prev, e.name, sql) === e.sum) continue;
      const moved = ["", ...entries.slice(0, Math.max(k - 1, 0)).map((p) => p.sum)].some((sum) => sum !== prev && lockChecksum(sum, e.name, sql) === e.sum);
      const error = moved ? `The lock was merged out of order at ${e.name}: keep main's lines, in main's order, then run reylo migrate dev, which adds this branch's migrations back` : `Migration ${shown}/migrations/${e.name} changed after it was locked: a database that ran the old text refuses it, so put the change in a new migration, or, if no database ran it, lock it as it now reads with reylo migrate dev`;
      return { error, watched: [...watched, ...names.map((n) => join(migrationsDir, n))] };
    }
    // A migration the lock doesn't list yet is a draft, which only development runs (`lock_problems`).
    const drafts = migrations.filter((n) => !names.includes(n));
    if (drafts.length) {
      const error = drafts.length === 1 ? `The lock doesn't list ${shown}/migrations/${drafts[0]} yet: run it in development, which locks it, with reylo migrate dev` : `The lock doesn't list ${drafts.length} migrations yet, ${drafts.join(", ")}: run them in development, which locks them, with reylo migrate dev`;
      return { error, watched: [...watched, ...migrations.map((n) => join(migrationsDir, n))] };
    }
    // The checksum of schema.sql from when the migrations last reached it, which a deploy holds it to (`stamp`).
    const schemaSum = read.schema;
    if (schemaSum !== undefined && existsSync(schemaPath) && schemaChecksum(entries.at(-1)?.sum ?? "", readFileSync(schemaPath, "utf8")) !== schemaSum) {
      return { error: `The schema changed since the lock was written, in ${shown}/schema.sql: if the schema changed, write its migration and run it with reylo migrate new <name> and reylo migrate dev; if only formatting or comments changed, check it again with reylo migrate dev`, watched: [...watched, ...names.map((n) => join(migrationsDir, n))] };
    }
  } else {
    names = migrations;
  }
  const list = names.map((name) => ({ name, sql: readFileSync(join(migrationsDir, name), "utf8") }));
  return { list, watched: [...watched, ...names.map((n) => join(migrationsDir, n))] };
}

/** The project's files a deploy reads, as they are, for `migrate(client)`: each entry of its migrations directory with a file's text (none for a directory, which the deploy names as a stray), its lock and its schema.sql; undefined for a project with no migrations directory. The deploy itself holds them to what it holds them to (src/migrate-host.ts). */
export async function projectFiles(root: string, reader?: Pick<Engine, "call">): Promise<{ files?: DeployFiles; error?: string; watched: string[] }> {
  // The deploy runs on a connection its caller gives, so the project's own is never read: a
  // `direct_url` that runs a command doesn't run it.
  const project = resolveProject(reader ?? (await projectEngine()), root, process.env, { urlGiven: true });
  const dir = dirname(project.cache);
  const migrationsDir = join(dir, "migrations");
  const lockPath = join(dir, "reylo.lock");
  const oldPath = join(dir, "reylo-lock.yaml");
  const schemaPath = join(dir, "schema.sql");
  const watched = [...(project.file ? [project.file] : []), lockPath, oldPath, migrationsDir, schemaPath];
  // A project file that couldn't be read may name another directory, whose migrations these aren't.
  if (project.unread !== undefined) return { watched, error: project.unread };
  const both = declaredBeside(project, schemaPath);
  if (both !== undefined) return { watched, error: both };
  if (!existsSync(migrationsDir)) return { watched };
  const names = readdirSync(migrationsDir).filter((name) => !name.startsWith(".")).sort(compareNames);
  // A migration's text, a link's as what it names; one that can't be read is refused, as the command
  // line refuses it. Any other entry's is left unread, its name alone for the deploy to name as a
  // stray: what it holds (a secrets file, say) is no business of a bundle that carries these.
  const files: [string, string][] = [];
  for (const name of names) {
    if (!isMigration(name)) {
      files.push([name, ""]);
      continue;
    }
    try {
      files.push([name, readFileSync(join(migrationsDir, name), "utf8")]);
    } catch (e) {
      return { watched, error: `Cannot read ${relative(project.root, join(migrationsDir, name)).split(sep).join("/")}: ${(e as Error).message}` };
    }
  }
  return {
    files: { files, ...(existsSync(lockPath) && { lock: readFileSync(lockPath, "utf8") }), ...(existsSync(schemaPath) && { schema: readFileSync(schemaPath, "utf8") }), ...(existsSync(oldPath) && { oldLock: true }), ...(project.exclude !== undefined && { exclude: project.exclude }) },
    watched: [...watched, ...names.map((name) => join(migrationsDir, name))],
  };
}

/** The module that replaces src/embedded-migrations.ts in a bundle of the project at `root`, and what the build watches. */
export async function embeddedModule(root: string): Promise<{ code: string; watched: string[]; warning?: string }> {
  try {
    const { list, error, watched } = await projectMigrations(root);
    const raw = await projectFiles(root);
    const value = error !== undefined ? { error } : list;
    return {
      code: `export const embedded = ${value === undefined ? "undefined" : JSON.stringify(value)};\nexport const files = ${raw.error !== undefined ? JSON.stringify({ error: raw.error }) : raw.files === undefined ? "undefined" : JSON.stringify(raw.files)};\n`,
      watched: [...new Set([...watched, ...raw.watched])],
    };
  } catch (e) {
    // A project whose files can't be read at all, as a `reylo/migrations` that is a file, gives
    // `migrate` the error to throw, and fails no build that never calls it.
    // The build says so too, and rebuilds once the project changes.
    const warning = `Reylo can't read the project's migrations: ${(e as Error).message}`;
    const error = JSON.stringify({ error: warning });
    return { code: `export const embedded = ${error};\nexport const files = ${error};\n`, watched: [join(root, ".reylo.yaml"), join(root, ".reylo.yml"), join(root, "reylo")], warning };
  }
}

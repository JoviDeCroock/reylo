// The SQLite the app runs on. The type check prepares each statement in Reylo's own SQLite, but
// the app runs it on its driver's, which may be older or another engine: libSQL carries SQLite
// 3.45.1, which has no `json_pretty` and takes `iif` with three arguments or more. So each statement
// is also prepared on every SQLite driver the project depends on that this Node can load, on a
// read-only connection to the same database, and a driver that refuses it fails the type check
// with that SQLite's own message. Preparing compiles the statement without running it.
//
// A driver is the project's when its package.json depends on a package that brings it: its own
// package, or one known to run the app's queries on it, as Prisma's adapter runs them on
// better-sqlite3 and Effect's libSQL client on @libsql/client. Any package that depends on a driver
// is not one of these: Nuxt Content and Keyv's SQLite store keep their own data in theirs. An app that depends on none runs on node:sqlite, unless it runs
// on Bun, whose drivers run in another runtime and are not asked, or is a workspace's root, which
// runs none of its own. One this Node cannot load (a native
// module built for another Node) or that cannot open the database (Turso's engine refuses a
// schema with an FTS5 table) is left out. sql.js and SQLite Wasm run in memory, so they are asked
// on a database of their own holding the file's schema.
//
// Cloudflare D1 is asked through the project's wrangler, which runs D1 locally: D1 refuses
// functions its SQLite has (an allowlist it applies as SQLite compiles a statement, which nothing
// lists: it refuses `pragma_function_list` too) and lacks others (FTS4, Geopoly), so the only way
// to know is to compile the statement there (src/d1-proxy.ts). A Durable Object's SQL storage
// refuses the same, so a project with SQLite-backed Durable Objects and no D1 database is asked as well.
import { fork } from "node:child_process";
import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, sep } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath, pathToFileURL } from "node:url";
import { CARRIERS, carriersOf, CLOUDFLARE, UNPACKAGED, type SqliteDriverName } from "./installed-drivers.ts";
import { packageDir } from "./project.ts";
import { statementError } from "./server-errors.ts";

export interface SqliteDriver {
  /** The package the project lists. */
  readonly name: string;
  /** SQLite's message where it refuses to prepare `sql`, whose placeholders number `params`; undefined where it prepares it. */
  refuses(sql: string, params: number): Promise<string | undefined>;
  /** The error a refusal is: "@libsql/client runs SQLite 3.45.1, which refuses this statement: …". */
  says(refusal: string): string;
  close(): Promise<void>;
}

type Require = NodeJS.Require;
/** Opens a driver on the database at `path`, from its package installed in `dir` (none for node:sqlite); `require` is the project's. */
type Open = (require: Require, path: string, dir: string | undefined) => Promise<SqliteDriver>;

/** better-sqlite3's API, which the `libsql` package and Turso's compat module copy. */
interface SyncDatabase {
  prepare(sql: string): { get(): unknown };
  close(): void;
}

/**
 * The functions of the sqlean extensions Turso Cloud loads into every connection (uuid, crypto,
 * fuzzy, math, stats, text, regexp), as libsql-ffi 0.10.0 builds them, with their table-valued
 * `generate_series` and `stats_seq`: every name their sources register, which the engine's SQLite
 * also knows (`aTurso` in engine/sqlite/csrc/reylo_sqlite.c).
 */
export const SQLEAN_FUNCTIONS: ReadonlySet<string> = new Set([
  "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "bit_length", "blake3", "btrim", "caverphone", "ceil", "ceiling", "char_length",
  "character_length", "concat", "concat_ws", "cos", "cosh", "crypto_blake3", "crypto_decode", "crypto_encode", "crypto_md5", "crypto_sha1",
  "crypto_sha256", "crypto_sha384", "crypto_sha512", "decode", "degrees", "dlevenshtein", "edit_distance", "encode", "exp", "floor", "fuzzy_caver",
  "fuzzy_damlev", "fuzzy_editdist", "fuzzy_hamming", "fuzzy_jarowin", "fuzzy_leven", "fuzzy_osadist", "fuzzy_phonetic", "fuzzy_rsoundex",
  "fuzzy_script", "fuzzy_soundex", "fuzzy_translit", "gen_random_uuid", "generate_series", "hamming", "jaro_winkler", "left", "levenshtein", "ln",
  "log", "log10", "log2", "lpad", "ltrim", "math_acos", "math_acosh", "math_asin", "math_asinh", "math_atan", "math_atan2", "math_atanh", "math_ceil",
  "math_cos", "math_cosh", "math_degrees", "math_exp", "math_floor", "math_ln", "math_log", "math_log10", "math_log2", "math_mod", "math_pi",
  "math_pow", "math_radians", "math_round", "math_sin", "math_sinh", "math_sqrt", "math_tan", "math_tanh", "math_trunc", "md5", "median", "mod",
  "octet_length", "osa_distance", "percentile", "percentile_25", "percentile_75", "percentile_90", "percentile_95", "percentile_99", "phonetic_hash",
  "pi", "pow", "power", "radians", "regexp", "regexp_capture", "regexp_like", "regexp_replace", "regexp_substr", "repeat", "reverse", "right", "rpad",
  "rsoundex", "rtrim", "script_code", "sha1", "sha256", "sha384", "sha512", "sin", "sinh", "soundex", "split_part", "sqrt", "starts_with",
  "stats_median", "stats_p25", "stats_p75", "stats_p90", "stats_p95", "stats_p99", "stats_perc", "stats_seq", "stats_stddev", "stats_stddev_pop",
  "stats_stddev_samp", "stats_var", "stats_var_pop", "stats_var_samp", "stddev", "stddev_pop", "stddev_samp", "strpos", "tan", "tanh", "text_bitsize",
  "text_casefold", "text_concat", "text_contains", "text_count", "text_has_prefix", "text_has_suffix", "text_index", "text_join", "text_last_index",
  "text_left", "text_length", "text_like", "text_lower", "text_lpad", "text_ltrim", "text_repeat", "text_replace", "text_reverse", "text_right",
  "text_rpad", "text_rtrim", "text_size", "text_slice", "text_split", "text_substring", "text_title", "text_translate", "text_trim", "text_upper",
  "translate", "translit", "trunc", "uuid4", "uuid7", "uuid7_timestamp_ms", "uuid_blob", "uuid_str", "var_pop", "var_samp", "variance"
]);

/** sqlean's aggregates, by the number of arguments each takes: every other function of `SQLEAN_FUNCTIONS` is scalar or table-valued. */
export const SQLEAN_AGGREGATES: ReadonlyMap<string, number> = new Map([
  ...["median", "percentile_25", "percentile_75", "percentile_90", "percentile_95", "percentile_99", "stddev", "stddev_pop", "stddev_samp", "variance", "var_pop", "var_samp"].map((n) => [n, 1] as const),
  ...["stats_median", "stats_p25", "stats_p75", "stats_p90", "stats_p95", "stats_p99", "stats_stddev", "stats_stddev_pop", "stats_stddev_samp", "stats_var", "stats_var_pop", "stats_var_samp"].map((n) => [n, 1] as const),
  ["percentile", 2],
  ["stats_perc", 2],
]);

/**
 * A driver over libSQL's engine, `@libsql/client` and the `libsql` package, runs a statement on a
 * local file with the SQLite it carries, which loads no extension, and on Turso Cloud, or any libSQL
 * server, with the server's, which loads sqlean's. So the check reads a call of a sqlean function
 * its SQLite lacks as a call of one it has, of the same kind, and checks the rest of the statement:
 * a scalar function as `char`, which takes any number of arguments, an aggregate as `total` or, of
 * two arguments, `group_concat`, and `stats_seq` as `generate_series`. A statement that only such a
 * call keeps from preparing is refused by neither, and fails on a local file when it runs. The
 * statement runs as written; only the check reads it so.
 */
export function withoutSqlean(sql: string, name: string): string | undefined {
  const lower = name.toLowerCase();
  const stand = lower === "stats_seq" ? "generate_series" : SQLEAN_AGGREGATES.get(lower) === 2 ? "group_concat" : SQLEAN_AGGREGATES.has(lower) ? "total" : "char";
  // Where the next thing after `at` is an opening parenthesis, past spaces and comments. SQLite's
  // whitespace is ASCII's, with a vertical tab only inside a run another space starts, and a name
  // takes `$` and every character past ASCII, so `uuid4\u00a0()` calls no `uuid4`
  // (`engine/core/src/lexical.rs`).
  const opens = (at: number): boolean => {
    let j = at;
    for (;;) {
      while (j < sql.length && (/[ \t\n\f\r\ufeff]/.test(sql[j]!) || (sql[j] === "\v" && /[ \t\n\f\r\v]/.test(sql[j - 1] ?? "")))) j++;
      if (sql.startsWith("--", j)) {
        const end = sql.indexOf("\n", j);
        if (end < 0) return false;
        j = end + 1;
      } else if (sql.startsWith("/*", j)) {
        const end = sql.indexOf("*/", j + 2);
        if (end < 0) return false;
        j = end + 2;
      } else {
        return sql[j] === "(";
      }
    }
  };
  let out = "";
  let changed = false;
  let i = 0;
  while (i < sql.length) {
    const c = sql[i]!;
    const close = c === "'" || c === '"' || c === "`" ? c : c === "[" ? "]" : undefined;
    if (close) {
      // A quote written twice inside is the quote itself; a bracket ends at the first `]`.
      let j = i + 1;
      let inner = "";
      while (j < sql.length) {
        if (sql[j] === close) {
          if (close !== "]" && sql[j + 1] === close) {
            inner += close;
            j += 2;
            continue;
          }
          break;
        }
        inner += sql[j];
        j++;
      }
      // A quoted name that is called, never a string.
      if (close !== "'" && inner.toLowerCase() === lower && opens(j + 1)) {
        out += stand;
        changed = true;
      } else {
        out += sql.slice(i, j + 1);
      }
      i = j + 1;
    } else if (sql.startsWith("--", i) || sql.startsWith("/*", i)) {
      const end = sql.startsWith("--", i) ? sql.indexOf("\n", i) : sql.indexOf("*/", i + 2) + 1;
      const j = end <= 0 ? sql.length : end + 1;
      out += sql.slice(i, j);
      i = j;
    } else if (/[A-Za-z_\u0080-\uffff]/.test(c)) {
      const word = /^[A-Za-z_\u0080-\uffff][\w$\u0080-\uffff]*/.exec(sql.slice(i))![0];
      if (word.toLowerCase() === lower && opens(i + word.length)) {
        out += stand;
        changed = true;
      } else {
        out += word;
      }
      i += word.length;
    } else {
      out += c;
      i += 1;
    }
  }
  return changed ? out : undefined;
}

/**
 * A driver that could not prepare a statement for a reason of the connection's or the file's rather
 * than the statement's: another connection's lock as it read the schema again, memory, a file it
 * cannot read. The statement is neither refused nor passed (src/analyze.ts).
 */
export class NotPrepared extends Error {}

/** A driver the project depends on that runs none of its statements: wrangler with no D1 database and no SQLite-backed Durable Object. */
class NotUsed extends Error {}

/** SQLite's primary result codes by number, for a driver that gives the number alone (node:sqlite's `errcode`, SQLite Wasm's `resultCode`). */
const RESULT_CODES = ["OK", "ERROR", "INTERNAL", "PERM", "ABORT", "BUSY", "LOCKED", "NOMEM", "READONLY", "INTERRUPT", "IOERR", "CORRUPT", "NOTFOUND", "FULL", "CANTOPEN", "PROTOCOL", "EMPTY", "SCHEMA", "TOOBIG", "CONSTRAINT", "MISMATCH", "MISUSE", "NOLFS", "AUTH", "FORMAT", "RANGE", "NOTADB"];

/**
 * A driver's error as its refusal of the statement: SQLite's message, where the result code the
 * driver gives (better-sqlite3's, libsql's and node-sqlite3's `code`, node:sqlite's `errcode` and
 * SQLite Wasm's `resultCode`, extended codes read by their primary one) is a statement's
 * (src/server-errors.ts) or where it gives none of SQLite's, as Turso's (`GenericFailure`) and
 * sql.js's. A `NotPrepared` where it is not.
 */
function refusal(e: unknown, message: string): string {
  const { code, errcode, resultCode } = e as { code?: unknown; errcode?: unknown; resultCode?: unknown };
  const number = typeof errcode === "number" ? errcode : typeof resultCode === "number" ? resultCode : undefined;
  const name = typeof code === "string" && code.startsWith("SQLITE_") ? code : number !== undefined ? `SQLITE_${RESULT_CODES[number & 0xff] ?? "ERROR"}` : undefined;
  if (name !== undefined && !statementError("sqlite", name)) throw new NotPrepared(`${message} (${name})`);
  // Node's own error, such as node:sqlite's on a database it has closed, is no SQLite's.
  if (name === undefined && typeof code === "string" && code.startsWith("ERR_")) throw new NotPrepared(`${message} (${code})`);
  return message;
}

function sync(name: string, db: SyncDatabase, server = false): SqliteDriver {
  const row = db.prepare("select sqlite_version() as v").get() as { v: string };
  return {
    name,
    says: (refusal) => `${name} runs SQLite ${row.v}, which refuses this statement: ${refusal}`,
    async refuses(sql) {
      let text = sql;
      for (;;) {
        try {
          db.prepare(text);
          return undefined;
        } catch (e) {
          const message = (e as Error).message;
          const missing = /^no such (?:function|table): (\w+)$/.exec(message)?.[1];
          const next = server && missing !== undefined && SQLEAN_FUNCTIONS.has(missing.toLowerCase()) ? withoutSqlean(text, missing) : undefined;
          if (next === undefined) return refusal(e, message);
          text = next;
        }
      }
    },
    async close() {
      db.close();
    },
  };
}

/** A database in memory, as sql.js and SQLite Wasm hold one: `prepare` throws SQLite's error where it refuses a statement. */
interface MemoryDatabase {
  exec(sql: string): void;
  prepare(sql: string): void;
  /** Defines a deterministic function `name` of any number of arguments, as a generated column or an index may call, whose result is never read. */
  stub(name: string): void;
  close(): void;
}

/**
 * A driver that holds its database in memory, asked on a database of its own (`create`) that holds
 * the schema of the file at `path`, read for each statement as D1's is and made again when it
 * changes, so the driver compiles a statement against the tables the analysis read, after a
 * migration too. A function the schema calls that the driver lacks, as one a CHECK calls, is one the
 * app registers, so it is defined as a stand-in and the table made as written. A table it still
 * can't make, as a virtual table of a module it lacks, is left out, and a statement that reads it is
 * refused with what the driver said of it, as "no such module: fts5".
 */
function inMemory(name: string, version: string, path: string, create: () => MemoryDatabase, message: (e: unknown) => string): SqliteDriver {
  const schema = new DatabaseSync(path, { readOnly: true, timeout: LOCK_WAIT });
  let db: MemoryDatabase | undefined;
  let made: string | undefined;
  // What the driver said of each table it could not make, which it says again of a statement that reads one.
  let unmade = new Map<string, unknown>();
  return {
    name,
    says: (refusal) => `${name} runs SQLite ${version}, which refuses this statement: ${refusal}`,
    async refuses(sql) {
      let rows: { type: string; name: string; sql: string }[];
      try {
        rows = schemaRows(schema);
      } catch (e) {
        throw new NotPrepared((e as Error).message);
      }
      const text = JSON.stringify(rows);
      if (db === undefined || text !== made) {
        db?.close();
        db = undefined;
        try {
          db = create();
        } catch (e) {
          throw new NotPrepared((e as Error).message);
        }
        unmade = new Map();
        for (const row of rows) {
          for (let stubbed = 0; ; stubbed++) {
            try {
              db.exec(row.sql);
              break;
            } catch (e) {
              const fn = /^no such function: ([\w$]+)$/.exec(message(e))?.[1];
              if (fn !== undefined && stubbed < 32) {
                db.stub(fn);
                continue;
              }
              if (row.type === "table") unmade.set(row.name.toLowerCase(), e);
              break;
            }
          }
        }
        made = text;
      }
      try {
        db.prepare(sql);
        return undefined;
      } catch (e) {
        const table = /^no such table: (?:main\.)?(.+)$/.exec(message(e))?.[1]?.toLowerCase();
        const cause = table === undefined ? e : (unmade.get(table) ?? e);
        return refusal(cause, message(cause));
      }
    },
    async close() {
      db?.close();
      schema.close();
    },
  };
}

/** sql.js, or its build with FTS5, `sql.js-fts5`, whose `Database` takes the same calls. */
function openSqlJs(name: string): Open {
  return async (_require, path, dir) => {
    type Database = { run(sql: string): void; exec(sql: string): { values: unknown[][] }[]; prepare(sql: string): { free(): void }; create_function(name: string, fn: (...args: unknown[]) => unknown): void; close(): void };
    const init = load(dir!, name) as (options?: object) => Promise<{ Database: new () => Database }>;
    const SQL = await init();
    const first = new SQL.Database();
    const version = String(first.exec("select sqlite_version()")[0]!.values[0]![0]);
    first.close();
    const create = (): MemoryDatabase => {
      const db = new SQL.Database();
      return {
        exec: (sql) => db.run(sql),
        prepare: (sql) => db.prepare(sql).free(),
        // sql.js takes a function's argument count from its `length`, so one is defined for each count.
        stub: (fn) => {
          for (let n = 0; n <= 16; n++) db.create_function(fn, Object.defineProperty(() => null, "length", { value: n }));
        },
        close: () => db.close(),
      };
    };
    return inMemory(name, version, path, create, (e) => (e as Error).message);
  };
}

/** The official build of SQLite to WebAssembly, whose `oo1` database runs in Node too. */
const openSqliteWasm: Open = async (_require, path, dir) => {
  type Database = { exec(sql: string): void; prepare(sql: string): { finalize(): void }; createFunction(options: { name: string; xFunc: () => null; arity: number; deterministic: boolean }): void; close(): void };
  const { default: init } = (await import(pathToFileURL(entry(dir!, "@sqlite.org/sqlite-wasm")).href)) as { default: () => Promise<{ oo1: { DB: new (name: string) => Database }; version: { libVersion: string } }> };
  const sqlite3 = await init();
  const create = (): MemoryDatabase => {
    const db = new sqlite3.oo1.DB(":memory:");
    return { exec: (sql) => db.exec(sql), prepare: (sql) => db.prepare(sql).finalize(), stub: (fn) => db.createFunction({ name: fn, xFunc: () => null, arity: -1, deterministic: true }), close: () => db.close() };
  };
  // Its message carries the result code first: "SQLITE_ERROR: sqlite3 result code 1: no such function: x".
  return inMemory("@sqlite.org/sqlite-wasm", sqlite3.version.libVersion, path, create, (e) => (e as Error).message.replace(/^SQLITE_\w+: sqlite3 result code \d+: /, ""));
};

/** node-sqlite3, or its fork `@vscode/sqlite3`, which takes the same calls. */
function openSqlite3(name: string): Open {
  return async (_require, path, dir) => {
    type Db = {
      get(sql: string, cb: (e: Error | null, row: { v: string }) => void): void;
      prepare(sql: string, cb: (e: Error | null) => void): { finalize(): void };
      close(cb: () => void): void;
    };
    const sqlite3 = load(dir!, name) as { Database: new (path: string, mode: number, cb: (e: Error | null) => void) => Db; OPEN_READONLY: number };
    const db = await new Promise<Db>((done, fail) => {
      const d: Db = new sqlite3.Database(path, sqlite3.OPEN_READONLY, (e) => (e ? fail(e) : done(d)));
    });
    const version = await new Promise<string>((done, fail) => db.get("select sqlite_version() as v", (e, row) => (e ? fail(e) : done(row.v))));
    return {
      name,
      says: (refusal) => `${name} runs SQLite ${version}, which refuses this statement: ${refusal}`,
      refuses: (sql) =>
        new Promise((done, fail) => {
          const statement = db.prepare(sql, (e) => {
            if (!e) return (statement.finalize(), done(undefined));
            // node-sqlite3 writes the result code before SQLite's message.
            try {
              done(refusal(e, e.message.replace(/^SQLITE_\w+: /, "")));
            } catch (failed) {
              fail(failed);
            }
          });
        }),
      close: () => new Promise<void>((done) => db.close(() => done())),
    };
  };
}

/**
 * The directory of the package `name` as `r` resolves it, its links resolved, so that what it
 * depends on is found beside it: through its package.json where its exports give it, as Yarn's
 * Plug'n'Play resolves it, else in a node_modules directory.
 */
function find(r: Require, name: string): string | undefined {
  try {
    return dirname(realpathSync(r.resolve(`${name}/package.json`)));
  } catch {}
  const dir = r.resolve.paths(name)?.map((p) => join(p, name)).find((d) => existsSync(join(d, "package.json")));
  return dir === undefined ? undefined : realpathSync(dir);
}

/**
 * The entry point of the package `name` installed in `dir`, as Node resolves it for Node: by its
 * name, through its exports, where that finds this copy; else by its directory, as for a package
 * with no exports installed under an alias (`"edge": "npm:sqlite3@6"`).
 */
function entry(dir: string, name: string): string {
  const require = createRequire(join(dir, "package.json"));
  try {
    const found = realpathSync(require.resolve(name));
    if (found.startsWith(dir + sep)) return found;
  } catch {}
  return require.resolve(dir);
}

/** The package `name` installed in `dir`, loaded as Node loads it. */
function load(dir: string, name: string): unknown {
  return createRequire(join(dir, "package.json"))(entry(dir, name));
}

/** A SQLite the app may run on, by the type check's name for it. */
interface Driver {
  /** The name a message gives it: its package's. */
  readonly name: string;
  /** The packages that bring it: its own first, then those that run the app's queries on it, which bring it where it resolves from them. None for a runtime's own. */
  readonly from: readonly string[];
  /** How the type check opens it, or why it can't. */
  readonly check: Open | { readonly unchecked: string };
}

/**
 * The type check's driver for each name that declares a SQLite driver (src/installed-drivers.ts),
 * every one of which has one: Cloudflare's two SQLites are asked through the project's wrangler.
 */
const ASKED = {
  "better-sqlite3": "better-sqlite3",
  "@libsql/client": "@libsql/client",
  libsql: "libsql",
  sqlite3: "sqlite3",
  "@vscode/sqlite3": "@vscode/sqlite3",
  "@tursodatabase/database": "@tursodatabase/database",
  "sql.js": "sql.js",
  "sql.js-fts5": "sql.js-fts5",
  "@sqlite.org/sqlite-wasm": "@sqlite.org/sqlite-wasm",
  d1: "wrangler",
  "durable-object": "wrangler",
  "node:sqlite": "node:sqlite",
  "bun:sqlite": "bun:sqlite",
  bun: "bun:sqlite",
  sqlite: "sqlite",
  "@libsql/client-wasm": "@libsql/client-wasm",
  "@tursodatabase/database-wasm": "@tursodatabase/database-wasm",
  "@tursodatabase/serverless": "@tursodatabase/serverless",
  "@tursodatabase/sync": "@tursodatabase/sync",
} as const satisfies Record<SqliteDriverName, string>;

/** The names the package `carrier` brings (src/installed-drivers.ts). */
function carried(carrier: string): readonly string[] {
  const brings = (CARRIERS.sqlite as Record<string, string | readonly string[]>)[carrier];
  return brings === undefined ? [] : typeof brings === "string" ? [brings] : brings;
}

/** The packages that bring the type check's driver `name`: each name `ASKED` gives it that is a package, then the packages that bring one (src/installed-drivers.ts). */
function bringing(name: string): string[] {
  const declared = Object.entries(ASKED).filter(([, asked]) => asked === name).map(([d]) => d);
  return [...declared.filter((d) => UNPACKAGED[d] === undefined), ...declared.flatMap((d) => carriersOf("sqlite", d))];
}

/**
 * Each SQLite an app may run on, in the order a message lists them: every name that declares a
 * driver the run time takes is one of these (`ASKED`).
 */
export const DRIVERS: readonly Driver[] = [
  {
    name: "better-sqlite3",
    from: bringing("better-sqlite3"),
    check: async (_require, path, dir) => {
      const Database = load(dir!, "better-sqlite3") as new (path: string, options: object) => SyncDatabase;
      return sync("better-sqlite3", new Database(path, { readonly: true, fileMustExist: true }));
    },
  },
  {
    // `@libsql/client` opens a file through the `libsql` package, its own dependency.
    name: "@libsql/client",
    from: bringing("@libsql/client"),
    check: async (_require, path, dir) => {
      const Database = createRequire(entry(dir!, "@libsql/client"))("libsql") as new (path: string, options: object) => SyncDatabase;
      return sync("@libsql/client", new Database(path, { readonly: true }), true);
    },
  },
  {
    name: "libsql",
    from: bringing("libsql"),
    check: async (_require, path, dir) => {
      const Database = load(dir!, "libsql") as new (path: string, options: object) => SyncDatabase;
      return sync("libsql", new Database(path, { readonly: true }), true);
    },
  },
  { name: "sqlite3", from: bringing("sqlite3"), check: openSqlite3("sqlite3") },
  { name: "@vscode/sqlite3", from: bringing("@vscode/sqlite3"), check: openSqlite3("@vscode/sqlite3") },
  {
    name: "@tursodatabase/database",
    from: bringing("@tursodatabase/database"),
    check: async (_require, path, dir) => {
      const { Database } = (await import(pathToFileURL(entry(dir!, "@tursodatabase/database/compat")).href)) as { Database: new (path: string, options: object) => SyncDatabase };
      return sync("@tursodatabase/database", new Database(path, { readonly: true }));
    },
  },
  { name: "sql.js", from: bringing("sql.js"), check: openSqlJs("sql.js") },
  { name: "sql.js-fts5", from: bringing("sql.js-fts5"), check: openSqlJs("sql.js-fts5") },
  { name: "@sqlite.org/sqlite-wasm", from: bringing("@sqlite.org/sqlite-wasm"), check: openSqliteWasm },
  // Cloudflare D1 and a Durable Object's SQL storage, which the project's wrangler runs locally.
  { name: "wrangler", from: ["wrangler", ...CLOUDFLARE.filter((t) => t !== "wrangler")], check: openD1 },
  { name: "node:sqlite", from: [], check: async (_require, path) => sync("node:sqlite", new DatabaseSync(path, { readOnly: true, timeout: LOCK_WAIT }) as unknown as SyncDatabase) },
  { name: "bun:sqlite", from: bringing("bun:sqlite"), check: { unchecked: "Bun's drivers run in Bun, which this Node cannot load" } },
  { name: "sqlite", from: bringing("sqlite"), check: { unchecked: "it runs on the driver it is given, which is asked as itself" } },
  { name: "@libsql/client-wasm", from: bringing("@libsql/client-wasm"), check: { unchecked: "a build for the browser, which this Node does not load" } },
  { name: "@tursodatabase/database-wasm", from: bringing("@tursodatabase/database-wasm"), check: { unchecked: "a build for the browser, which this Node does not load" } },
  { name: "@tursodatabase/serverless", from: bringing("@tursodatabase/serverless"), check: { unchecked: "it sends each statement to Turso Cloud, whose SQLite is the server's" } },
  { name: "@tursodatabase/sync", from: bringing("@tursodatabase/sync"), check: { unchecked: "it opens a database only by syncing it with Turso Cloud" } },
];

/** How long node:sqlite waits on another connection's lock, as better-sqlite3 waits by default. */
const LOCK_WAIT = 5_000;

/** node:sqlite, the SQLite of an app that depends on no driver's package and does not run on Bun. */
const NODE_SQLITE = DRIVERS.find((d) => d.name === "node:sqlite")!;

/** How long workerd may take to start before D1 is left out. */
const D1_START = 30_000;
/** The period of the timer that holds the process while the D1 child is waited on: long, since it only has to exist. */
const HOLD_INTERVAL = 1 << 30;

/** A D1 child process: the version of wrangler it runs, what it stands for, and a statement compiled there against `ddl`. */
interface D1Process {
  readonly version: string;
  /** The project's own D1 database, or the storage of its Durable Objects where it has no D1 database. */
  readonly storage: "d1" | "durable-object";
  explain(sql: string, params: number, ddl: string[]): Promise<string | undefined>;
  close(): void;
}

/**
 * The D1 child of each project, by wrangler and project directory, kept for the life of the
 * process: workerd takes a second or more to start, and a build step's session closes its
 * connection after each pause. A start that failed (a config that binds no D1 database, a workerd
 * that never started) is kept too, so it is not tried again on each connection; an edit of the
 * wrangler config (`config`) starts another child, and a child that ends after it started is
 * started again by the next connection.
 */
const d1s = new Map<string, { config: string; started: Promise<D1Process> }>();

/** The wrangler config files of the project in `dir`, as they are now: their names, sizes and times. */
function wranglerConfig(dir: string): string {
  return ["wrangler.json", "wrangler.jsonc", "wrangler.toml"]
    .map((name) => {
      try {
        const { size, mtimeMs } = statSync(join(dir, name));
        return `${name} ${size} ${mtimeMs}`;
      } catch {
        return "";
      }
    })
    .join("\0");
}

/**
 * D1 as the project's wrangler runs it locally, in a child process (src/d1-proxy.ts), given the
 * schema of the database the type check reads. A project whose wrangler config has neither a D1
 * database nor a SQLite-backed Durable Object is not asked.
 */
async function openD1(require: Require, path: string, installedAt: string | undefined): Promise<SqliteDriver> {
  const entry = installedAt === undefined ? require.resolve("wrangler") : createRequire(join(installedAt, "package.json")).resolve("wrangler");
  const dir = dirname(require.resolve("./package.json"));
  const key = `${entry}\0${dir}`;
  const config = wranglerConfig(dir);
  let held = d1s.get(key);
  if (held?.config !== config) {
    held?.started.then((d) => d.close(), () => {});
    const started = startD1(entry, dir, () => {
      if (d1s.get(key)?.started === started) d1s.delete(key);
    });
    started.catch(() => {});
    d1s.set(key, (held = { config, started }));
  }
  const d1 = await held.started;
  const schema = new DatabaseSync(path, { readOnly: true });
  return {
    name: "wrangler",
    says: (refusal) => `${d1.storage === "d1" ? "Cloudflare D1" : "A Durable Object's SQL storage"}, as wrangler ${d1.version} runs it locally, refuses this statement: ${refusal}`,
    async refuses(sql, params) {
      // The schema is read for each statement, so D1 compiles it against the tables the analysis
      // read, after a migration too.
      let ddl: string[];
      try {
        ddl = schemaDdl(schema);
      } catch {
        return undefined;
      }
      return d1.explain(sql, params, ddl);
    },
    async close() {
      schema.close();
    },
  };
}

/**
 * The schema as SQLite keeps it, in the order it was made, without SQLite's own tables, a virtual
 * table's shadow tables (its module makes them) and D1's `_cf_` tables (D1 refuses them).
 */
function schemaDdl(db: DatabaseSync): string[] {
  return schemaRows(db).filter((r) => !r.name.startsWith("_cf_")).map((r) => r.sql);
}

/** The schema as SQLite keeps it, in the order it was made, without SQLite's own tables and a virtual table's shadow tables, each statement with the name and kind of what it makes. */
function schemaRows(db: DatabaseSync): { type: string; name: string; sql: string }[] {
  return db
    .prepare(
      `select s.type, s.name, s.sql from sqlite_schema s where s.sql is not null and substr(s.name, 1, 7) <> 'sqlite_'
       and not exists (select 1 from pragma_table_list p where p.name = s.name and p.type = 'shadow') order by s.rowid`,
    )
    .all() as { type: string; name: string; sql: string }[];
}



/** Starts the D1 child of the project in `dir`; `ended` is called when it ends or fails after it started, before what waits on it is settled. */
async function startD1(entry: string, dir: string, ended: () => void): Promise<D1Process> {
  const version = wranglerVersion(entry);
  const extension = import.meta.url.slice(import.meta.url.lastIndexOf("."));
  const child = fork(fileURLToPath(new URL(`./d1-proxy${extension}`, import.meta.url)), [entry, dir], {
    stdio: ["ignore", "ignore", "ignore", "ipc"],
    env: { ...process.env, WRANGLER_SEND_METRICS: "false" },
  });
  // Neither the child nor its channel keeps this process alive, so a type check or a build ends when
  // its own work does, and the child ends with it. While the start or a statement waits on the child,
  // a timer holds the process instead: without it, a child that ended first would end this process
  // too, before its exit was seen and with the wait unsettled.
  child.unref();
  child.channel?.unref();
  let hold: ReturnType<typeof setInterval> | undefined;
  const holding = (held: boolean) => {
    if (held) hold ??= setInterval(() => {}, HOLD_INTERVAL);
    else {
      clearInterval(hold);
      hold = undefined;
    }
  };
  type Reply = { kind: "ready"; d1: boolean; storage?: D1Process["storage"] } | { kind: "explain"; id: number; error?: string };
  const pending = new Map<number, (error: string | undefined) => void>();
  let next = 0;
  // The schema D1 was last given, so it is sent again only when it changes.
  let sent: string | undefined;
  // A child that could not start, or a message sent once its channel had closed, is an `error`,
  // which ends it as its exit does.
  const gone = new Promise<never>((_, fail) => {
    child.once("exit", () => fail(new Error("D1's process ended")));
    child.once("error", (e) => fail(new Error(`D1's process ended: ${e.message}`)));
  });
  gone.catch(() => {});
  child.on("message", (m: Reply) => {
    if (m.kind !== "explain") return;
    pending.get(m.id)?.(m.error);
    pending.delete(m.id);
    if (!pending.size) holding(false);
  });
  let running = false;
  let storage: D1Process["storage"] = "d1";
  const settleAll = () => {
    for (const settle of pending.values()) settle(undefined);
    pending.clear();
    holding(false);
  };
  child.once("exit", () => {
    if (running) ended();
    settleAll();
  });
  child.on("error", () => {
    if (running) ended();
    settleAll();
    child.kill();
  });
  const stop = () => {
    if (child.connected) child.send({ kind: "close" });
    setTimeout(() => child.kill(), 2_000).unref();
  };
  holding(true);
  try {
    const timeout = new Promise<never>((_, fail) => setTimeout(() => fail(new Error("workerd did not start")), D1_START).unref());
    const ready = await Promise.race([gone, timeout, new Promise<Extract<Reply, { kind: "ready" }>>((done) => child.once("message", done))]);
    if (!ready.d1) throw new NotUsed("the wrangler config has neither a D1 database nor a SQLite-backed Durable Object");
    storage = ready.storage ?? "d1";
  } catch (e) {
    stop();
    throw e;
  } finally {
    holding(false);
  }
  running = true;
  return {
    version,
    storage,
    close: stop,
    explain: (sql, params, ddl) =>
      new Promise((done) => {
        if (!child.connected) return done(undefined);
        const id = next++;
        pending.set(id, (error) => {
          // D1 wraps SQLite's message: "D1_ERROR: no such function: x at offset 7: SQLITE_ERROR".
          const message = error?.replace(/^D1_ERROR: /, "").replace(/ at offset \d+/, "").replace(/: SQLITE_\w+$/, "");
          // A count of bindings D1 reads otherwise than the analysis is no refusal of the statement.
          done(message && !/^Wrong number of parameter bindings/.test(message) ? message : undefined);
        });
        holding(true);
        const text = JSON.stringify(ddl);
        if (text !== sent) {
          child.send({ kind: "schema", ddl });
          sent = text;
        }
        child.send({ kind: "explain", id, sql, params });
      }),
  };
}

/** The installed wrangler's version, from the package.json above its entry point. */
function wranglerVersion(entry: string): string {
  return installedVersion("wrangler", entry);
}

/** The version of the package `name` whose entry point is `entry`, from the package.json above it. */
function installedVersion(name: string, entry: string): string {
  for (let dir = dirname(entry); dirname(dir) !== dir; dir = dirname(dir)) {
    const file = join(dir, "package.json");
    if (!existsSync(file)) continue;
    const pkg = JSON.parse(readFileSync(file, "utf8")) as { name?: string; version?: string };
    if (pkg.name === name) return pkg.version ?? "";
  }
  return "";
}

/** A driver the project's statements are prepared on, and the directory its package is installed in (none for node:sqlite). */
interface Check {
  readonly driver: Driver;
  readonly dir: string | undefined;
}

/** What each project's package.json says, kept while that file is unchanged: every package it depends on, of any kind, whether the app runs on Bun, and whether it is a workspace's root. */
const manifests = new Map<string, { stamp: string; read: Manifest | undefined }>();

/** A package.json as the check reads it: each package it depends on, by name, with the name it is installed under. */
type Manifest = { declared: ReadonlyMap<string, string>; bun: boolean; workspace: boolean };

function readManifest(file: string): Manifest | undefined {
  let stamp: string;
  try {
    const { size, mtimeMs } = statSync(file);
    stamp = `${size} ${mtimeMs} ${readOr(join(dirname(file), "pnpm-workspace.yaml"))}`;
  } catch {
    return undefined;
  }
  const hit = manifests.get(file);
  if (hit?.stamp === stamp) return hit.read;
  let read: Manifest | undefined;
  try {
    const pkg = JSON.parse(readFileSync(file, "utf8")) as Record<string, Record<string, string> | undefined> & { workspaces?: unknown; engines?: Record<string, string> };
    // Each package by the name it is installed under, an alias's (`"edge": "npm:@libsql/client@0.18"`) by the package it names.
    const declared = new Map<string, string>();
    for (const kind of ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"]) {
      for (const [key, spec] of Object.entries(pkg[kind] ?? {})) {
        declared.set(key, key);
        const target = typeof spec === "string" ? /^npm:((?:@[^/@]+\/)?[^@]+)(?:@|$)/.exec(spec)?.[1] : undefined;
        if (target !== undefined && !declared.has(target)) declared.set(target, key);
      }
    }
    // Bun's types, or an engine of Bun's, say the app runs on Bun; Bun's lockfile says only that it installs with Bun.
    const bun = declared.has("@types/bun") || declared.has("bun-types") || pkg.engines?.bun !== undefined;
    const workspace = pkg.workspaces !== undefined || /^packages\s*:/m.test(readOr(join(dirname(file), "pnpm-workspace.yaml")));
    read = { declared, bun, workspace };
  } catch {}
  manifests.set(file, { stamp, read });
  return read;
}

/**
 * The drivers each statement is prepared on, with where each is installed, resolved afresh each
 * time: each a package the project's package.json depends on brings and this Node can open; else
 * node:sqlite, unless the app runs on Bun or the package is a workspace's root. `named`, the
 * project file's `js.drivers`, names them outright: each this Node can open, from its own package
 * or one that brings it, wherever either resolves from the project.
 */
function projectChecks(root: string, named?: readonly string[]): Check[] {
  const file = join(packageDir(root), "package.json");
  const require = createRequire(file);
  if (named !== undefined) {
    // A package by the name it is installed under, where the package.json aliases it (`"lite": "npm:sqlite3@6"`).
    const installed = (name: string) => readManifest(file)?.declared.get(name) ?? name;
    const asked = new Set(named.flatMap((n) => [n, ...carried(n)]).map((n) => (ASKED as Record<string, string | undefined>)[n]));
    return DRIVERS.flatMap((driver): Check[] => {
      if (!asked.has(driver.name) || typeof driver.check !== "function") return [];
      if (driver.name === "node:sqlite") return [{ driver, dir: undefined }];
      const [own] = driver.from;
      for (const from of driver.from) {
        const at = find(require, installed(from)) ?? find(require, from);
        const dir = at === undefined || from === own ? at : find(createRequire(join(at, "package.json")), own!);
        if (dir !== undefined) return [{ driver, dir }];
      }
      return [];
    });
  }
  const manifest = readManifest(file);
  if (!manifest) return [];
  const { declared } = manifest;
  const brought: Check[] = [];
  for (const driver of DRIVERS) {
    const [own, ...carriers] = driver.from;
    if (own === undefined) continue;
    if (declared.has(own)) {
      brought.push({ driver, dir: typeof driver.check === "function" ? find(require, declared.get(own)!) : undefined });
      continue;
    }
    for (const carrier of carriers.filter((c) => declared.has(c))) {
      const at = find(require, declared.get(carrier)!);
      const dir = at === undefined ? undefined : find(createRequire(join(at, "package.json")), own);
      if (dir === undefined) continue;
      brought.push({ driver, dir });
      break;
    }
  }
  if (brought.length) return brought.filter((c) => typeof c.driver.check === "function" && c.dir !== undefined);
  return nodeRuns(manifest) ? [{ driver: NODE_SQLITE, dir: undefined }] : [];
}

/** Whether an app that depends on no driver runs on node:sqlite: not on Bun, and not a workspace's root. */
function nodeRuns(manifest: Manifest): boolean {
  return !manifest.bun && !manifest.workspace;
}

function readOr(file: string): string {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
}

/** Each of the project's drivers with its installed version, or `null` where it has none: what the statements are prepared on too. node:sqlite's is this Node's SQLite. */
export function projectDriverVersions(root: string, named?: readonly string[]): [string, string | null][] {
  return projectChecks(root, named).map(({ driver, dir }) => {
    if (dir === undefined) return [driver.name, process.versions.sqlite ?? null];
    try {
      return [driver.name, (JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as { version?: string }).version ?? null];
    } catch {
      return [driver.name, null];
    }
  });
}

/** The SQLite drivers the project's statements are prepared on, by the name a message gives each. */
export function projectDrivers(root: string, named?: readonly string[]): string[] {
  return projectChecks(root, named).map((c) => c.driver.name);
}

/** Opens each of the project's drivers on the database at `path`, read-only; one that cannot load or open it is left out. */
export async function openProjectDrivers(root: string, path: string, named?: readonly string[]): Promise<SqliteDriver[]> {
  if (path === ":memory:") return [];
  const found = projectChecks(root, named);
  if (!found.length) return [];
  const require = createRequire(join(packageDir(root), "package.json"));
  const settled = await Promise.allSettled(found.map(({ driver, dir }) => (async () => (driver.check as Open)(require, path, dir))()));
  const opened = settled.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
  // Where every driver the app depends on runs none of its statements, they run on node:sqlite.
  const manifest = readManifest(join(packageDir(root), "package.json"));
  if (named === undefined && settled.every((r) => r.status === "rejected" && r.reason instanceof NotUsed) && manifest && nodeRuns(manifest)) {
    const node = await (NODE_SQLITE.check as Open)(require, path, undefined).catch(() => undefined);
    return node ? [node] : [];
  }
  return opened;
}

const utf8 = new TextEncoder();

/**
 * Where in the file a driver's refusal points: the call SQLite names ("no such function: x",
 * "wrong number of arguments to function x()", D1's "not authorized to use function: x"), else the text a syntax error is near, else the
 * statement's first word. In UTF-8 bytes, as the analysis's diagnostics are.
 */
export function placeRefusal(sql: string, message: string): { start: number; length: number } {
  const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const fn = /(?:no such function|not authorized to use function): ([\w$]+)/i.exec(message)?.[1] ?? /arguments to function ([\w$]+)\(\)/i.exec(message)?.[1];
  const near = /near "([^"]+)"/.exec(message)?.[1];
  const found = fn ? new RegExp(`\\b${escape(fn)}\\s*\\(`, "i").exec(sql) : near ? new RegExp(escape(near), "i").exec(sql) : null;
  const at = found ? { index: found.index, text: fn ?? near! } : { index: sql.search(/\S/), text: /\S+/.exec(sql)?.[0] ?? "" };
  return { start: utf8.encode(sql.slice(0, Math.max(at.index, 0))).length, length: Math.max(utf8.encode(at.text).length, 1) };
}

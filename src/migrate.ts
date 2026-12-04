// `migrate` from reylo's root: `reylo migrate deploy`, with three hosts. On a server, `await migrate()`
// runs the binary's deploy, as the command line does (src/migrate-deploy.ts, through the build-time
// half). On the app's own client, `migrate(client)` on Postgres and MySQL and `migrate(db)` on
// SQLite, it runs the same deploy, the command's Rust built to WebAssembly, on that connection
// (src/migrate-host.ts). On a Cloudflare Durable Object, whose SQLite database nothing outside the
// object can reach and whose storage runs synchronously, `migrate(ctx.storage)` runs the deploy's
// last step here: each migration the object hasn't run yet, in the order the deploy runs them,
// recorded in the history table `reylo migrate` keeps on SQLite (`history_ddl` in
// engine/migrate/src/commands.rs), so that both read the same rows. Before running any, it holds the
// history against the migrations as a deploy does with no shadow database, and refuses a history the
// migrations don't continue, inside `transactionSync`.
import { buildTime, type MigrateOptions } from "./build-time.ts";
import { embedded, files as embeddedFiles } from "./embedded-migrations.ts";
import { isServerClient, take } from "./migrate-client.ts";
import { deployModule, runOnHost, type DeployFiles } from "./migrate-host.ts";
import { sameMigration } from "./migration-text.ts";
import { warnAhead } from "./migrate-warning.ts";

/** A Durable Object's storage, `ctx.storage`, as far as `migrate` uses it. */
export type MigrationStorage = {
  readonly sql: { exec(query: string, ...bindings: any[]): { toArray(): unknown[] } };
  transactionSync<T>(closure: () => T): T;
};

/**
 * An app's own connection to a SQLite database, as far as `migrate` uses it: `exec` runs one or more
 * statements, and `prepare(sql)` gives a statement whose `all` and `run` take its values. The
 * Database of Turso's `@tursodatabase/database` answers through promises; its compat Database,
 * better-sqlite3, `node:sqlite` and `bun:sqlite` answer at once.
 */
export type MigrationConnection = {
  exec(sql: string): unknown;
  prepare(sql: string): unknown;
};

/** A migration as the bundle carries it: its file's name and its SQL as written. */
export type Migration = { readonly name: string; readonly sql: string };

const HISTORY = "__reylo_migrations";

/** What runs: a script, a query whose rows come back, one statement with its values, a transaction's ends, or the count of rows that break a foreign key. */
type Step = { exec: string } | { all: string; values?: unknown[] } | { run: string; values: unknown[] } | "begin" | "commit" | "keys";

/** The database the error messages name, where its migrations came from, and what to do about one it ran that they lack. */
type Words = { database: string; any: string; source: string; sourceOrder: string; restore: string };

const OBJECT: Words = { database: "this Durable Object", any: "an object", source: "this build", sourceOrder: "this build's order", restore: "deploy a build whose migrations include it" };

// In the order they ran, as reylo migrate reads its history (`read_history`).
const HISTORY_ROWS = `select name, sql from ${HISTORY} order by applied_at is null, applied_at, rowid, case when name = 'init.sql' then '' else name end`;

/**
 * The names of `ran`, the history, once it's held against `list`: each a migration of `list`, with
 * its text, in its order. After all of `list`, it may hold migrations `list` lacks: the database ran
 * a newer build's, and the code is an older one's, as after a rollback. Nothing is left to run, and
 * those are named in `ahead`.
 */
function heldHistory(ran: unknown[] | undefined, list: readonly Migration[], words: Words, ahead: string[] = []): Set<string> {
  // A client whose statements answer some other way, as D1's `{ results }` or sqlite3's callbacks, runs nothing.
  if (!Array.isArray(ran)) throw new TypeError("reylo: migrate takes a SQLite connection whose prepare(sql).all() gives its rows, as Turso's @tursodatabase/database, better-sqlite3, node:sqlite and bun:sqlite do");
  const listed = new Map(list.map((m) => [m.name, m]));
  ahead.length = 0;
  (ran as { name: string; sql: string }[]).forEach((row, i) => {
    const m = listed.get(row.name);
    // Only after at least one of `list`: a history that shares none of them isn't one of these migrations'.
    if (!m && list.length > 0 && i >= list.length) {
      ahead.push(row.name);
      return;
    }
    if (!m) throw new Error(`reylo: ${words.database} ran the migration ${row.name}, which ${words.source} doesn't have: ${words.restore}`);
    // As the lock compares them: comments, spacing and line endings aside (src/migration-text.ts).
    if (!sameMigration(m.sql, row.sql)) throw new Error(`reylo: the migration ${row.name} isn't the text ${words.database} ran: put the change in a new migration instead of editing one ${words.any} may have run`);
    if (list[i]?.name !== row.name) throw new Error(`reylo: ${words.database} ran ${row.name} where ${words.sourceOrder} has ${list[i]?.name ?? "nothing"} first: migrations run in the lock's order, so add a new one after those that ran`);
  });
  return new Set((ran as { name: string }[]).map((r) => r.name));
}

/**
 * The steps of a deploy's last step on SQLite: the history table made, the history held against
 * `list`, then each migration the database hasn't run, in its own transaction with its row in the
 * history table. Each step's answer comes back as the value of its `yield`: a query's rows.
 */
function* steps(list: readonly Migration[], words: Words): Generator<Step, string[], unknown[] | undefined> {
  yield { exec: `create table if not exists ${HISTORY} (name text primary key, sql text not null, applied_at text, fingerprint text, catalog text)` };
  const ahead: string[] = [];
  const done = heldHistory(yield { all: HISTORY_ROWS }, list, words, ahead);
  if (ahead.length) warnAhead(words.database, ahead);
  const applied: string[] = [];
  for (const m of list) {
    if (done.has(m.name)) continue;
    try {
      yield "begin";
    } catch (e) {
      throw new Error(`reylo: the migration ${m.name} couldn't begin its transaction on ${words.database}, and nothing of it ran: ${(e as Error).message}`, { cause: e });
    }
    // Another start of the app, on the same file, may have run migrations since the history was
    // read: held again under the transaction's lock, it still continues `list`, and names what ran.
    if (heldHistory(yield { all: HISTORY_ROWS }, list, words).has(m.name)) {
      yield "commit";
      continue;
    }
    try {
      yield { exec: m.sql };
      // As reylo migrate checks a SQLite migration's foreign keys before it commits (`run` in
      // engine/migrate/src/commands.rs): a deferred one it broke fails here, rolling back the
      // migration alone, rather than at the object's commit, which resets the object.
      const [broken = 0] = ((yield "keys") ?? []) as number[];
      if (broken) throw new Error(`${broken} rows break a foreign key after this migration`);
      // The check read every key and found each whole, so what SQLite still counts as deferred
      // violations is none: a table's drop counts its children's rows, and making it again does
      // not uncount them. Left counted, they fail the object's commit, which resets the object,
      // and with the migration's row gone too, every start runs it and resets again.
      yield { exec: "pragma defer_foreign_keys = off" };
      yield { run: `insert into ${HISTORY} (name, sql, applied_at) values (?, ?, strftime('%Y-%m-%d %H:%M:%f', 'now'))`, values: [m.name, m.sql] };
      yield "commit";
    } catch (e) {
      throw new Error(`reylo: the migration ${m.name} failed on ${words.database}, and rolled back: ${(e as Error).message}`, { cause: e });
    }
    applied.push(m.name);
  }
  return applied;
}

/**
 * Runs, on a SQLite-backed Durable Object's storage, each of `list` the database hasn't run, in
 * order, each in a transaction together with its row in the history table, and returns the names it
 * ran. A migration that fails rolls back with its row, and the error names it.
 *
 * Before it runs any, it refuses a history the bundle doesn't continue, naming the migration: one
 * the object ran that the bundle lacks, one whose text in the bundle isn't the text it ran, and
 * migrations it ran in another order than the bundle's. Migrations it ran after all of the bundle's,
 * from a newer build, are passed over with a warning, as after a rollback.
 */
export function runMigrations(storage: MigrationStorage, list: readonly Migration[]): string[] {
  const { sql } = storage;
  const run = steps(list, OBJECT);
  let next = run.next();
  // A step's answer, and the next step: a failure goes back into the steps, which name the migration.
  const answer = (step: Step): IteratorResult<Step, string[]> => {
    let rows: unknown[] | undefined;
    try {
      if (step === "keys") rows = [sql.exec("pragma foreign_key_check").toArray().length];
      else if (typeof step === "string") rows = undefined;
      else if ("exec" in step) sql.exec(step.exec);
      else if ("all" in step) rows = sql.exec(step.all, ...(step.values ?? [])).toArray();
      else sql.exec(step.run, ...step.values);
    } catch (e) {
      return run.throw(e);
    }
    return run.next(rows);
  };
  while (!next.done) {
    if (next.value !== "begin") {
      next = answer(next.value);
      continue;
    }
    // A Durable Object refuses `begin`: a transaction is a closure, which rolls back where it throws.
    // A commit that fails goes back into the steps, which wait at their `commit`, to be named.
    let last: IteratorResult<Step, string[]>;
    try {
      last = storage.transactionSync(() => {
        let inside = run.next();
        while (!inside.done && inside.value !== "commit") inside = answer(inside.value);
        return inside;
      });
    } catch (e) {
      next = run.throw(e);
      continue;
    }
    next = last.done ? last : run.next();
  }
  return next.value;
}

/** A name as SQLite quotes it. */
const isStorage = (v: unknown): v is MigrationStorage => typeof v === "object" && v !== null && typeof (v as MigrationStorage).transactionSync === "function" && typeof (v as MigrationStorage).sql?.exec === "function";

const isConnection = (v: unknown): v is MigrationConnection => typeof v === "object" && v !== null && typeof (v as MigrationConnection).exec === "function" && typeof (v as MigrationConnection).prepare === "function";

/**
 * Runs the project's migrations on a SQLite-backed Durable Object's storage, `ctx.storage`: each the
 * object hasn't run yet, in the order `reylo migrate deploy` runs them, each in a transaction with its
 * row in `__reylo_migrations`. Returns the names it ran. Call it in the object's constructor.
 *
 * Reylo's bundler plugin puts the locked migrations in the bundle. Before it runs any, it
 * throws, running nothing, where the object ran a migration the bundle lacks, has edited or orders
 * differently. One that ran migrations after all of the bundle's, as after a rollback, runs nothing
 * and starts, with a warning.
 */
export function migrate(storage: MigrationStorage): string[];
/**
 * Runs the project's migrations on the app's own connection to a SQLite database: the Database of
 * Turso's `@tursodatabase/database` or its compat Database, better-sqlite3, `node:sqlite` or
 * `bun:sqlite`. It runs `reylo migrate deploy` itself, as `migrate(client)` does, on that connection:
 * each locked migration the database hasn't run, in the lock's order, each in a transaction with its
 * row in `__reylo_migrations`. Resolves to the names it ran. Call it as the app starts, before it
 * serves requests.
 *
 * Each migration takes the database's write lock as it begins, so starts of the app on one file at
 * once run each migration once. It rejects, running nothing, where the command would: a migration the
 * lock doesn't list, one edited since the database ran it, a database changed by hand since the last
 * deploy, and on Turso's engine a migration that turns foreign keys on. The connection's foreign keys
 * are as the app had them once it ends.
 *
 * The migrations are those in the bundle, where Reylo's bundler plugin built it, else the
 * project's, from the working directory.
 */
export function migrate(db: MigrationConnection): Promise<string[]>;
/**
 * Runs the project's migrations on the app's own Postgres or MySQL client: `pg`'s Pool or Client,
 * postgres.js's `sql`, or a `mysql2` pool or connection. It runs `reylo migrate deploy` itself, the
 * command's own code built to WebAssembly, on one session of the client's, so the app needs no
 * engine in its install: each locked migration the database hasn't run, in the lock's order, each
 * with its row in `__reylo_migrations`. Resolves to the names it ran. Call it as the app starts,
 * before it serves requests.
 *
 * It holds the database's migration lock while it runs, so instances of the app starting at once
 * run each migration once. It rejects, running nothing, where the command would: a migration the
 * lock doesn't list, one edited since the database ran it, a database changed by hand since the
 * last deploy, and a connection through a transaction pooler, which can't hold the lock.
 *
 * The migrations are those in the bundle, where Reylo's bundler plugin built it, else the
 * project's, from the working directory.
 */
export function migrate(client: ServerClient): Promise<string[]>;
/**
 * Runs `reylo migrate deploy` on the project's database, or the one `url` names, as the command line
 * does, and resolves to the names of the migrations it ran. Rejects with the deploy's problems where
 * it refuses, as on a draft or a database changed by hand. It runs on Node and Bun, from the
 * project's directory.
 */
export function migrate(options?: MigrateOptions): Promise<string[]>;
export function migrate(arg?: MigrationStorage | MigrationConnection | ServerClient | MigrateOptions): string[] | Promise<string[]> {
  if (isStorage(arg)) {
    if (embedded === undefined) throw new Error("reylo: this bundle holds no migrations for migrate: build it with Reylo's bundler plugin (reylo/vite, reylo/esbuild, or rule() from reylo/webpack), in a project whose migrations are in reylo/migrations");
    if ("error" in embedded) throw new Error(`reylo: ${embedded.error}`);
    return runMigrations(arg, embedded as readonly Migration[]);
  }
  // A promise that rejects, never a throw, where the build-time half can't be loaded.
  if (isConnection(arg) || isServerClient(arg)) return Promise.resolve().then(() => deployOnClient(arg));
  // Anything else but options, as a client with no exec or prepare, would deploy to the project's database instead.
  if (arg !== undefined && (typeof arg !== "object" || arg === null || Object.keys(arg).some((key) => key !== "url"))) return Promise.reject(new TypeError("reylo: migrate takes a Durable Object's ctx.storage, an app's own SQLite connection with exec(sql) and prepare(sql), as Turso's @tursodatabase/database gives, a Postgres or MySQL client (pg, postgres.js, mysql2), or { url }"));
  return Promise.resolve(arg ?? {}).then((options) => buildTime().migrate(options));
}

/** A Postgres or MySQL client `migrate` runs the deploy on: `pg`'s Pool or Client, postgres.js's `sql`, or a `mysql2` pool or connection. */
export type ServerClient =
  | { query(...args: any[]): unknown; connect(...args: any[]): unknown }
  | { unsafe(...args: any[]): unknown; reserve(...args: any[]): unknown }
  | { query(...args: any[]): unknown; execute(...args: any[]): unknown };

/** The project's files a deploy reads: those Reylo's bundler plugin put in the bundle, else those in the project's directory. */
async function deployFiles(): Promise<DeployFiles> {
  if (embeddedFiles !== undefined) {
    if ("error" in embeddedFiles) throw new Error(`reylo: ${embeddedFiles.error}`);
    return embeddedFiles as DeployFiles;
  }
  const { files, error } = await buildTime().migrationFiles();
  if (error !== undefined || files === undefined) throw new Error(`reylo: ${error ?? "no migrations"}`);
  return files;
}

// The run under way on each client. A Postgres session holds its lock twice over, so two runs on one
// connection of the app's would both hold it: a client's runs go one after another.
const running = new WeakMap<object, Promise<unknown>>();

/** `reylo migrate deploy`, run on one session of the app's client, after any run already on it, and its outcome as `migrate` answers it. */
function deployOnClient(client: object): Promise<string[]> {
  const run = (running.get(client) ?? Promise.resolve()).catch(() => undefined).then(() => deployOn(client));
  running.set(client, run);
  return run;
}

async function deployOn(client: object): Promise<string[]> {
  // Before anything else, so that a runtime that can't compile it says so, and takes no session.
  await deployModule();
  const files = await deployFiles();
  const taken = await take(client);
  if (!taken) throw new TypeError("reylo: migrate takes a Postgres or MySQL client it can run statements on: pg's Pool or Client, postgres.js's sql, or a mysql2 pool or connection");
  let run;
  try {
    run = await runOnHost(taken.connection, files);
  } finally {
    await taken.done();
  }
  const listed = run.result?.migrations ?? [];
  const applied = listed.filter((m) => m.state === "applied").map((m) => m.name);
  if (run.code === 0 && run.result?.ahead?.length) warnAhead("this database", run.result.ahead);
  if (run.code === 0) return applied;
  // A migration that failed leads, with its error, then what the command printed before it.
  const failed = listed.find((m) => m.state === "failed");
  const lead = failed ? `reylo migrate deploy failed: ${failed.name}: ${failed.error ?? "failed"}` : "reylo migrate deploy refused:";
  const lines = run.lines.slice(run.lines.findIndex((l) => l !== ""));
  throw Object.assign(new Error([lead, ...lines].join("\n")), { problems: run.problems, applied });
}

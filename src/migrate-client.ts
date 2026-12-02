// The app's own Postgres, MySQL and SQLite clients as the connection `migrate(client)` runs its deploy on
// (src/migrate-host.ts): one session of theirs for the whole run, every value read as text, as Rust's
// `reylo::migrate!()` reads them through sqlx (rust/reylo/src/migrate.rs). A pooled session the run
// changed is closed rather than handed back, as there: a migration's `SET` would outlive the run.
// postgres.js closes no reserved session, so its settings are reset and its session locks released
// before it goes back to the pool.
// A connection the app holds itself is left as the run leaves it: its own locks and settings stay,
// the deploy sets back what it sets itself, a migration's own `SET` stays too, and a run that stops
// partway is released (src/migrate.ts).
import { HostFailure, type HostConnection, type RowSet } from "./migrate-host.ts";

/** A connection taken from the app's client, and what gives it back once the run is done. */
export type Taken = { connection: HostConnection; done(): Promise<void> };

type Any = Record<string, any>;
const has = (c: unknown, ...names: string[]): c is Any => (typeof c === "object" || typeof c === "function") && c !== null && names.every((n) => typeof (c as Any)[n] === "function");

/** Whether `c` is a client `migrate(client)` takes: `pg`'s Pool or Client, postgres.js's `sql`, or a `mysql2` pool or connection. */
export function isServerClient(c: unknown): c is object {
  return isPgPool(c) || isPgClient(c) || isPostgresJs(c) || mysql2Promise(c) !== undefined;
}

const isPgPool = (c: unknown): c is Any => has(c, "connect", "query") && typeof (c as Any).totalCount === "number";
const isPgClient = (c: unknown): c is Any => has(c, "connect", "query") && typeof (c as Any).connectionParameters === "object";
// Bun.sql has `unsafe` and `reserve` too; `commitDistributed` tells it apart.
const isPostgresJs = (c: unknown): c is Any => has(c, "unsafe", "reserve", "begin") && typeof (c as Any).commitDistributed !== "function";

/**
 * A `mysql2` pool or connection, through its promise API, as src/decode-mysql.ts reads one: the
 * callback API's objects have `promise()`, the promise API's don't. mariadb's have `batch`.
 */
function mysql2Promise(c: unknown): Any | undefined {
  if (!has(c, "query", "execute") || has(c, "batch")) return undefined;
  const client: Any = has(c, "promise") ? (c as Any).promise() : (c as Any);
  const config = client.pool?.config?.connectionConfig ?? client.connection?.config ?? client.config;
  return typeof config === "object" && config !== null && ("host" in config || "socketPath" in config) ? client : undefined;
}

/** A URL for messages and the pooler check: the user, the host, the port and the database, never the password. */
function shown(scheme: string, o: { user?: unknown; username?: unknown; host?: unknown; port?: unknown; database?: unknown; db?: unknown }): string {
  const first = (v: unknown) => (Array.isArray(v) ? v[0] : v);
  const user = first(o.user ?? o.username) ?? "";
  const host = first(o.host) ?? "localhost";
  const port = first(o.port);
  return `${scheme}://${user ? `${encodeURIComponent(String(user))}@` : ""}${host}${port !== undefined && port !== null && port !== "" ? `:${port}` : ""}/${encodeURIComponent(String(o.database ?? o.db ?? ""))}`;
}

// TextDecoder, URL and timers, which every runtime has, typed here since a project's TypeScript lib may not have them.
const globals = globalThis as unknown as {
  TextDecoder: new () => { decode(bytes: Uint8Array): string };
  URL: new (url: string) => { username: string; hostname: string; port: string; pathname: string };
  setTimeout(done: () => void, ms: number): unknown;
  clearTimeout(timer: unknown): void;
};
const decoder = new globals.TextDecoder();

/** The URL of a connection string, for `shown`, with no password; undefined where it isn't one. */
function parsed(url: unknown): { user: string; host: string; port: string; database: string } | undefined {
  if (typeof url !== "string") return undefined;
  try {
    const u = new globals.URL(url);
    return { user: decodeURIComponent(u.username), host: u.hostname, port: u.port, database: decodeURIComponent(u.pathname.slice(1)) };
  } catch {
    return undefined;
  }
}

/** pg's message, with its detail and hint after it, as the command line writes Postgres's errors. */
function pgFailure(e: unknown): HostFailure {
  const err = e as Record<string, unknown> & { message?: string; detail?: string; hint?: string; code?: string };
  let message = String(err.message ?? e);
  if (err.detail) message = `${message} (${err.detail})`;
  // The server's hint is often the way out, which a platform's own refusals give too.
  if (err.hint) message = `${message}. ${err.hint}`;
  // The objects it names: pg's error calls them `constraint` and the rest, postgres.js's `constraint_name`.
  const field = (name: string) => {
    const v = err[name] ?? err[`${name}_name`];
    return typeof v === "string" && v !== "" ? v : undefined;
  };
  const fields = { constraint: field("constraint"), schema: field("schema"), table: field("table"), column: field("column") };
  return new HostFailure(message, typeof err.code === "string" ? err.code : undefined, Object.values(fields).some((v) => v !== undefined) ? fields : undefined);
}


const text = (v: unknown): string | null => (v === null || v === undefined ? null : typeof v === "string" ? v : v instanceof Uint8Array ? decoder.decode(v) : String(v));

/** One value, made the first time it is asked for: a session, taken from the pool once the deploy first needs it, so that a URL it refuses (a pooler's) is refused before anything connects. */
function once<T>(make: () => Promise<T>): { get(): Promise<T>; made(): Promise<T> | undefined } {
  let made: Promise<T> | undefined;
  return { get: () => (made ??= make()), made: () => made };
}

/**
 * An app's own SQLite connection: `exec(sql)` runs one or more statements, and `prepare(sql)` gives a
 * statement whose `all` and `run` take its values, answering at once (better-sqlite3, `node:sqlite`,
 * `bun:sqlite`, the compat Database of Turso's `@tursodatabase/database`) or through promises (its
 * Database).
 */
export const isSqliteConnection = (c: unknown): c is Any => has(c, "exec", "prepare");

/** A real as Rust writes an `f64`, as the command line reads SQLite's: every digit, never an exponent. */
export function rustFloat(n: number): string {
  if (Number.isNaN(n)) return "NaN";
  if (!Number.isFinite(n)) return n > 0 ? "inf" : "-inf";
  if (Object.is(n, -0)) return "-0";
  const s = String(n);
  const e = s.indexOf("e");
  if (e < 0) return s;
  const sign = s.startsWith("-") ? "-" : "";
  const [whole, fraction = ""] = s.slice(sign.length, e).split(".");
  const digits = whole! + fraction;
  // Where the point falls in `digits`, counted from its start.
  const point = whole!.length + Number(s.slice(e + 1));
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

/** A SQLite value as text, as the command line reads one: an integer exactly, a real as Rust writes it, a blob's bytes as UTF-8. */
const sqliteText = (v: unknown): string | null => (typeof v === "number" ? rustFloat(v) : text(v));

/** A SQLite driver's failure, with `SQLITE_BUSY` where another connection holds the database, which the deploy waits on as on a lock. */
function sqliteFailure(e: unknown): HostFailure {
  const err = e as Record<string, unknown> & { message?: string };
  const message = String(err.message ?? e);
  // Busy is SQLite's primary code 5, under any extended one (SQLITE_BUSY_SNAPSHOT); Turso's engine says so in its message alone.
  const primary = (n: unknown) => typeof n === "number" && (n & 0xff) === 5;
  const busy = String(err.code).startsWith("SQLITE_BUSY") || primary(err.errcode) || primary(err.errno) || /database is locked|database is busy/i.test(message);
  return new HostFailure(message, busy ? "SQLITE_BUSY" : undefined);
}

/** The rows of one SQLite statement, each value as text, read as arrays so that no two columns of one name merge. */
async function sqliteRows(db: Any, sql: string, params: readonly string[] = []): Promise<RowSet> {
  const statement: Any = await db.prepare(sql);
  try {
    return await readRows(statement, params);
  } finally {
    // Closed once read: on the compat Database of Turso's engine, a statement left open that read a
    // pragma's table function (`pragma_table_info`) inside a transaction loses the transaction's
    // writes at its commit.
    await Promise.resolve()
      .then(() => (statement.close ?? statement.finalize)?.call(statement))
      .catch(() => {});
  }
}

async function readRows(statement: Any, params: readonly string[]): Promise<RowSet> {
  // A statement that returns no rows is run: better-sqlite3 and Turso's engine refuse to read one.
  if (statement.reader === false) {
    await statement.run(...params);
    return { columns: [], values: [] };
  }
  // Integers past 2^53 exactly.
  if (typeof statement.safeIntegers === "function") statement.safeIntegers(true);
  else if (typeof statement.setReadBigInts === "function") statement.setReadBigInts(true);
  let columns: string[];
  let rows: unknown[][];
  if (Array.isArray(statement.columnNames)) {
    // bun:sqlite, whose `values` gives arrays, and null for a statement that returns no rows.
    rows = ((await statement.values(...params)) ?? []) as unknown[][];
    columns = statement.columnNames;
  } else if (typeof statement.raw === "function") {
    statement.raw(true);
    rows = (await statement.all(...params)) as unknown[][];
    columns = ((await statement.columns()) as { name: string }[]).map((c) => c.name);
  } else if (typeof statement.setReturnArrays === "function") {
    statement.setReturnArrays(true);
    rows = (await statement.all(...params)) as unknown[][];
    columns = ((await statement.columns()) as { name: string }[]).map((c) => c.name);
  } else {
    const objects = (await statement.all(...params)) as Record<string, unknown>[];
    columns = objects[0] ? Object.keys(objects[0]) : [];
    rows = objects.map((o) => columns.map((c) => o[c]));
  }
  return { columns, values: rows.map((row) => row.map(sqliteText)) };
}

/** The app's own SQLite connection as the deploy's, which the run leaves as it found it: the deploy sets its foreign keys back as they were. */
async function sqliteTaken(db: Any): Promise<Taken> {
  // A transaction the app has open would be ended by the run's own, its work with it.
  if (db.inTransaction === true || db.isTransaction === true) throw new Error("reylo: the connection is inside a transaction it opened, which the deploy would end: run the migrations outside it, before the transaction begins");
  // Turso's engine, which has a function SQLite lacks; any other failure is no answer, and fails the run.
  const turso = await sqliteRows(db, "select turso_version()").then(
    () => true,
    (e: unknown) => {
      if (/no such function/i.test(String((e as Error)?.message))) return false;
      throw e;
    },
  );
  // The app's own setting, which the deploy sets back as it ends; a run that stopped partway is set back here.
  const keys = (await sqliteRows(db, "pragma foreign_keys").catch((e: unknown) => Promise.reject(sqliteFailure(e)))).values[0]?.[0];
  // The file it opened, where the driver says, for messages.
  const file = typeof db.name === "string" ? db.name : typeof db.filename === "string" ? db.filename : typeof db.location === "function" ? db.location() : undefined;
  return {
    connection: {
      dialect: "sqlite",
      url: `sqlite:${file ?? ""}`,
      turso,
      rows: async (sql) => [await sqliteRows(db, sql).catch((e: unknown) => Promise.reject(sqliteFailure(e)))],
      exec: async (sql) => void (await Promise.resolve().then(() => db.exec(sql)).catch((e: unknown) => Promise.reject(sqliteFailure(e)))),
      execWith: async (sql, params) => void (await sqliteRows(db, sql, params).catch((e: unknown) => Promise.reject(sqliteFailure(e)))),
    },
    done: async () => {
      if (keys === "0" || keys === "1") await Promise.resolve().then(() => db.exec(`pragma foreign_keys = ${keys === "1" ? "on" : "off"}`)).catch(() => {});
    },
  };
}

/** The session `migrate(client)` runs on, from the app's client; undefined where it isn't one. */
export async function take(c: unknown): Promise<Taken | undefined> {
  if (isSqliteConnection(c)) return sqliteTaken(c);
  if (isPgPool(c) || isPgClient(c)) {
    const pooled = isPgPool(c);
    // A pooled client the pool has lent emits a lost connection as an error, which with no listener
    // stops the process; the run's own query gives it instead.
    const quiet = () => {};
    const session = once<Any>(async () => {
      const client: Any = pooled ? await c.connect() : (c as Any);
      if (pooled) client.on("error", quiet);
      // The deploy hasn't been run on pg-native's client, which reads results in code of its own.
      if (client.native) {
        if (pooled) client.release();
        throw new TypeError("reylo: migrate can't run on pg's native client: pass it a client of pg's own, as new pg.Pool()");
      }
      return client;
    });
    // Every value as the server sent it: the simple protocol sends text, a boolean as `t` or `f`.
    const types = { getTypeParser: () => (v: string) => v };
    const sets = (result: Any | Any[]): RowSet[] => (Array.isArray(result) ? result : [result]).filter((r) => Array.isArray(r.fields) && r.fields.length).map((r) => ({ columns: r.fields.map((f: Any) => f.name), values: r.rows.map((row: unknown[]) => row.map(text)) }));
    // pg's Pool keeps its options as given: a client of its own, which connects to nothing until asked,
    // reads them as pg does, the environment's PGHOST and a connection string included.
    const options: Any = pooled ? (typeof (c as Any).Client === "function" ? new (c as Any).Client((c as Any).options).connectionParameters : undefined) ?? { ...((c as Any).options ?? {}), ...parsed((c as Any).options?.connectionString) } : (c as Any).connectionParameters ?? {};
    return {
      connection: {
        dialect: "postgres",
        url: shown("postgres", options),
        rows: async (sql) => sets(await (await session.get()).query({ text: sql, rowMode: "array", types }).catch((e: unknown) => Promise.reject(pgFailure(e)))),
        exec: async (sql) => void (await (await session.get()).query({ text: sql, types }).catch((e: unknown) => Promise.reject(pgFailure(e)))),
        execWith: async (sql, params) => void (await (await session.get()).query({ text: sql, values: [...params], types }).catch((e: unknown) => Promise.reject(pgFailure(e)))),
      },
      done: async () => {
        const client: Any | undefined = await session.made()?.catch(() => undefined);
        if (!client) return;
        if (!pooled) return;
        // Closed rather than handed back, and only once it has closed does the run end: a session
        // still closing when the app's next step ends it would raise its error on the pool.
        const pool = c as Any;
        await new Promise<void>((done) => {
          // At most a few seconds, whatever the pool does.
          const timer = globals.setTimeout(() => finish(), 5000);
          const finish = () => {
            globals.clearTimeout(timer);
            pool.removeListener("remove", on);
            done();
          };
          const on = (gone: unknown) => gone === client && finish();
          pool.on("remove", on);
          client.release(true);
        });
      },
    };
  }
  if (isPostgresJs(c)) {
    // postgres.js 3 throws outside any promise, which stops the process, when a statement is sent on
    // a reserved connection the server has closed, and it gets no more fixes; 4 has `stats`.
    if (!("stats" in (c as Any))) throw new TypeError("reylo: migrate runs on postgres.js 4 or later: postgres.js 3 stops the app's process when a connection closes under a reserved session, so upgrade it to run the migrations on it");
    const transform: Any = (c as Any).options?.transform ?? {};
    if (transform.column?.from || transform.row?.from) throw new TypeError("reylo: migrate can't run on a postgres.js client whose transform renames columns or changes rows, since the deploy reads its own columns by name: pass it one made without transform, as postgres(url)");
    const session = once<Any>(() => (c as Any).reserve());
    const sets = (result: Any): RowSet[] => {
      const all: Any[] = Array.isArray(result) && result.length && Array.isArray(result[0]) && "columns" in (result[0] as object) ? result : [result];
      return all.filter((r) => Array.isArray(r.columns) && r.columns.length).map((r) => ({ columns: r.columns.map((col: Any) => col.name), values: Array.from(r as unknown as ArrayLike<unknown[]>, (row) => row.map(text)) }));
    };
    const options: Any = (c as Any).options ?? {};
    // The failure that ended the session, after which nothing is sent on it again: the socket's own
    // failure, postgres.js's word that the connection closed, or an error the server ends the
    // session with, by its severity (FATAL, PANIC) and not its code.
    let lost: unknown;
    const ends = (e: unknown) => {
      const { code, errno, severity } = (e ?? {}) as { code?: unknown; errno?: unknown; severity?: unknown };
      return errno !== undefined || severity === "FATAL" || severity === "PANIC" || (typeof code === "string" && ["CONNECTION_CLOSED", "CONNECTION_ENDED", "CONNECTION_DESTROYED"].includes(code));
    };
    const use = async <T>(statement: (reserved: Any) => Promise<T>): Promise<T> => {
      if (lost !== undefined) throw pgFailure(lost);
      const reserved = await session.get();
      try {
        return await statement(reserved);
      } catch (e) {
        if (ends(e)) lost = e;
        throw pgFailure(e);
      }
    };
    return {
      connection: {
        dialect: "postgres",
        url: shown("postgres", { user: options.user, host: options.host, port: options.port, database: options.database }),
        // The simple protocol, as the command line's client sends a script: several statements in
        // one, each value as the server's text (`raw`).
        rows: (sql) => use(async (reserved) => sets(await (reserved.unsafe(sql) as Any).simple().raw())),
        exec: (sql) => use(async (reserved) => void (await (reserved.unsafe(sql) as Any).simple())),
        execWith: (sql, params) => use(async (reserved) => void (await reserved.unsafe(sql, [...params]))),
      },
      done: async () => {
        const reserved: Any | undefined = await session.made()?.catch(() => undefined);
        if (!reserved) return;
        if (lost !== undefined) return reserved.release();
        // Back to the pool as another of the app's queries would find it: no setting, and no session
        // lock a migration took, which would stop the sessions that wait for it.
        await (reserved.unsafe("reset all; select pg_advisory_unlock_all()") as Any).simple().catch(() => undefined);
        reserved.release();
      },
    };
  }
  const mysql = mysql2Promise(c);
  if (mysql) {
    const pooled = typeof mysql.getConnection === "function";
    const session = once<Any>(async () => {
      const conn: Any = pooled ? await mysql.getConnection() : mysql;
      // A transaction the app has open, which a migration's DDL would commit with its work: MySQL
      // says so in the status of its reply to any statement (SERVER_STATUS_IN_TRANS), as no table
      // of its says reliably. Refused before anything else is sent.
      // A pooled session the check refuses, or fails on, is closed here, as every pooled session the
      // run took is: the run holds no other hold on it.
      try {
        const [reply] = (await conn.query({ sql: "do 0", ...asWritten }).catch(fail)) as [{ serverStatus?: number }];
        if (((reply?.serverStatus ?? 0) & 1) !== 0) throw new HostFailure("the client's session is inside a transaction it opened, which the deploy would end: run the migrations outside it, before the transaction begins");
      } catch (e) {
        if (pooled) conn.destroy();
        throw e;
      }
      return conn;
    });
    const config: Any = mysql.pool?.config?.connectionConfig ?? mysql.connection?.config ?? mysql.config ?? {};
    // A `queryFormat` of the app's would be handed each migration's text to rewrite.
    if (typeof config.queryFormat === "function") throw new TypeError("reylo: migrate can't run on a mysql2 client with a queryFormat of its own, which would rewrite each migration's SQL: pass it one made without queryFormat");
    const fail = (e: unknown) => {
      const err = e as { sqlMessage?: string; message?: string; errno?: number };
      return Promise.reject(new HostFailure(err.sqlMessage ?? String(err.message ?? e), typeof err.errno === "number" ? String(err.errno) : undefined));
    };
    // Each value as the server's text, as mysql_async and sqlx read MySQL's text protocol. Every
    // statement goes as written, whatever the app's `namedPlaceholders`: a migration's `:name`,
    // in a comment or a string, is no placeholder of mysql2's.
    const typeCast = (field: { string(): string | null }) => field.string();
    const asWritten = { namedPlaceholders: false };
    return {
      connection: {
        dialect: "mysql",
        url: shown("mysql", config),
        rows: async (sql) => {
          // Positionally, whatever the app's own `nestTables`.
          const [rows, fields] = (await (await session.get()).query({ sql, rowsAsArray: true, nestTables: false, typeCast, ...asWritten }).catch(fail)) as [unknown[][], Any[] | undefined];
          return Array.isArray(fields) && fields.length ? [{ columns: fields.map((f) => f.name), values: rows.map((row) => row.map(text)) }] : [];
        },
        exec: async (sql) => void (await (await session.get()).query({ sql, ...asWritten }).catch(fail)),
        // Bound by the server, as the command line binds them: mysql2's own escaping doesn't follow
        // the session's sql_mode (NO_BACKSLASH_ESCAPES), which the run sets to the server's.
        execWith: async (sql, params) => {
          const conn = await session.get();
          await conn.execute({ sql, ...asWritten }, [...params]).catch((e: { errno?: number }) => (e?.errno === 1295 ? conn.query({ sql, ...asWritten }, [...params]) : Promise.reject(e))).catch(fail);
        },
      },
      done: async () => {
        const conn: Any | undefined = await session.made()?.catch(() => undefined);
        if (!conn) return;
        if (pooled) conn.destroy();
      },
    };
  }
  return undefined;
}

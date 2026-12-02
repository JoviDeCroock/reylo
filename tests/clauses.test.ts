import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { count, defineQuery, orderBy, skip, sql, take, where, type Query } from "../src/index.ts";
import { sqlModule } from "../src/loader.ts";
import { closeSessions, MODULE, mysqlDatabase, mysqlLive, pgLive, plain, postgresDatabase } from "./helpers.ts";

type Post = { id: number; title: string; points: number; author: string | null };

const SETUP = [
  "create table posts (id integer primary key, team_id integer not null, title text not null, points integer not null, author text)",
  "insert into posts values (1, 1, 'alpha', 5, 'ada'), (2, 1, 'beta', 9, null), (3, 1, 'gamma', 12, 'bob'), (4, 2, 'delta', 20, 'ada'), (5, 1, '50%_off', 7, 'cy')",
];

// The query a build step writes for `select id, title, points, author from posts where team_id = :team_id`.
function posts<D extends "postgres" | "mysql" | "sqlite">(dialect: D): Query<{ team_id: number }, Post, "many", D> {
  const statement = "select id, title, points, author from posts where team_id = :team_id";
  const placeholder = dialect === "postgres" ? "$1" : "?";
  const text = statement.replace(":team_id", placeholder);
  const at = text.indexOf(placeholder);
  return defineQuery<{ team_id: number }, Post, "many", D>({
    dialect,
    sql: statement,
    params: ["team_id"],
    text,
    order: ["team_id"],
    marks: [[at, at + placeholder.length]],
    inputs: { team_id: { type: { kind: "integer", bits: 64 } as never, kind: "int", nullable: false } },
    columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]],
    cardinality: "many",
    outer: {},
    source: "posts.sql",
  });
}

const ids = (rows: readonly Post[]) => rows.map((r) => r.id).sort((a, b) => a - b);
type Posts = Query<{ team_id: number }, Post, "many", any>;

async function checks(q: Posts, run: (q: Posts) => Promise<Post[]>, total: (q: Query<{ team_id: number }, number, "one", any>) => Promise<number>) {
  const { id, title, points, author } = q.columns;
  // A count counts the rows the filters keep, and a sort leaves it as it is.
  assert.equal(await total(q.with(count())), 4);
  assert.equal(await total(q.with(where(sql`${points} > ${7}`), count())), 2);
  assert.equal(await total(q.with(orderBy(sql`${points} desc`), where(sql`${author} is null`), where(sql`${title} like ${"b%"}`), count())), 1);
  assert.deepEqual(ids(await run(q)), [1, 2, 3, 5]);
  assert.deepEqual((await run(q.with(where(sql`${points} > ${7}`), orderBy(sql`${points} desc`)))).map((r) => r.id), [3, 2]);
  assert.deepEqual(ids(await run(q.with(where(sql`${author} is null`)))), [2]);
  // Each filter is its own condition, so one with an `or` keeps its meaning beside another.
  assert.deepEqual(ids(await run(q.with(where(sql`${points} < ${6} or ${title} = ${"gamma"}`), where(sql`${author} is not null`)))), [1, 3]);
  // A fragment inside a fragment is its SQL, its columns and values with it.
  const named = sql`${author} = ${"ada"}`;
  assert.deepEqual(ids(await run(q.with(where(sql`${named} and ${points} <= ${5}`)))), [1]);
  // The query is a value: each `.with` returns a new one, which the next adds to.
  let filtered = q.with(orderBy(sql`${id} desc`));
  const search: string | undefined = "a";
  if (search !== undefined) filtered = filtered.with(where(sql`${title} like ${`%${search}%`}`));
  filtered = filtered.with(where(sql`${points} > ${5}`));
  assert.deepEqual((await run(filtered)).map((r) => r.id), [3, 2]);
  assert.deepEqual((await run(filtered.with(take(1)))).map((r) => r.id), [3]);
  assert.equal(await total(filtered.with(count())), 2);
  assert.deepEqual(ids(await run(q)), [1, 2, 3, 5]);
  assert.deepEqual((await run(q.with(where(sql`${author} is not null`), orderBy(sql`${author} asc`), orderBy(sql`${id} desc`)))).map((r) => r.id), [1, 3, 5]);
  assert.deepEqual((await run(q.with(orderBy(sql`${id} asc`), take(2), skip(1)))).map((r) => r.id), [2, 3]);
  assert.deepEqual((await run(q.with(orderBy(sql`${id} asc`), skip(1), take(2)))).map((r) => r.id), [2, 3]);
  assert.deepEqual((await run(q.with(orderBy(sql`${id} asc`), skip(3)))).map((r) => r.id), [5]);
  assert.deepEqual((await run(q.with(orderBy(sql`${id} asc`), take(0)))).map((r) => r.id), []);
}

function refusals(q: Posts) {
  const { id, points } = q.columns;
  const filter = where(sql`${points} > ${1}`);
  assert.throws(() => q.with(where(sql`${{ [Symbol.for("reylo.column")]: "nope" } as never} = ${1}`)), /posts\.sql: A filter names the column "nope", which this query doesn't return: it returns "id", "title", "points", "author"\./);
  assert.throws(() => q.with(where(sql`${points} = ${undefined}`)), /A filter binds undefined at its value 2: give the clause only where its value is defined\./);
  assert.throws(() => q.with(take(-1)), /take\(\) takes a whole number of rows, 0 or more; got -1\./);
  assert.throws(() => q.with(take("10" as never)), /take\(\) takes a whole number of rows, 0 or more; got "10"\./);
  assert.throws(() => q.with(take(1), filter), /A filter can't come after take\(\): a query filters and sorts its rows, then pages them, then counts them, so give it before\./);
  assert.throws(() => q.with(skip(1)).with(orderBy(sql`${id}`)), /A sort can't come after skip\(\)/);
  assert.throws(() => (q.with(count()) as unknown as Posts).with(filter), /A filter can't come after count\(\)/);
  assert.throws(() => q.with(take(1), count()), /count\(\) counts the rows a query's filters keep, and takes no take\(\) or skip\(\)\./);
  const one = take(1);
  assert.throws(() => q.with(one, one), /A query takes one take\(\)\./);
  assert.throws(() => q.with(skip(1)).with(skip(2)), /A query takes one skip\(\)\./);
  // A clause given twice is two filters, each held.
  assert.match(q.with(filter, filter).sql, /where \(reylo_query\.\S+ > \S+\) and \(reylo_query\.\S+ > \S+\)$/);
}

test("clauses filter, sort, page and count a SQLite query's rows, and a filter reaches the table's index", async () => {
  const db = new DatabaseSync(":memory:");
  for (const s of SETUP) db.exec(s);
  db.exec("create index posts_team_points on posts (team_id, points)");
  const q = posts("sqlite");
  await checks(q, (v) => v.run(db, { team_id: 1 }), (c) => c.run(db, { team_id: 1 }));
  refusals(q);
  assert.deepEqual(Object.keys(q.columns), ["id", "title", "points", "author"]);
  // The file's statement runs as written, inside the query the clauses write.
  const v = q.with(where(sql`${q.columns.points} > ${7}`), orderBy(sql`${q.columns.points} asc`), take(20));
  assert.equal(v.sql, 'select * from (\nselect id, title, points, author from posts where team_id = ?\n) reylo_query where (reylo_query."points" > ?) order by reylo_query."points" asc limit ?');
  const plan = (db.prepare(`explain query plan ${v.sql}`).all(1, 7, 20) as { detail: string }[]).map((r) => r.detail);
  assert.deepEqual(plan, ["SEARCH posts USING INDEX posts_team_points (team_id=? AND points>?)"]);
  // A skip with no take pages to the end.
  assert.match(q.with(skip(2)).sql, / limit -1 offset \?$/);
  db.close();
});

test("a query takes clauses where it returns any number of rows and leaves sorting and paging to them", () => {
  const define = (statement: string, extra: object) => {
    const base = posts("sqlite");
    return defineQuery<{ team_id: number }, Post, any, "sqlite">({ dialect: "sqlite", sql: statement, params: ["team_id"], text: statement.replace(":team_id", "?"), order: ["team_id"], columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]], source: "posts.sql", ...extra }) as typeof base;
  };
  assert.throws(() => define("select id, title, points, author from posts where id = :team_id", { cardinality: "maybeOne", outer: {} }).with(take(1)), /posts\.sql: A query takes clauses where it returns a list of rows, and this statement returns one row at most\./);
  assert.throws(() => define("select id, title, points, author from posts where team_id = :team_id order by id", { cardinality: "many", outer: { order: true } }).with(take(1)), /ends with its own order by, which a query around it need not keep: leave the order by out of the file\./);
  assert.throws(() => define("select id, title, points, author from posts where team_id = :team_id limit 5", { cardinality: "many", outer: { limit: true } }).with(take(1)), /ends with its own limit: leave the limit out of the file\./);
  assert.throws(() => define("select id, title, points, author from posts where team_id = :team_id for update", { cardinality: "many", outer: { lock: true } }).with(take(1)), /locks the rows it reads/);
  assert.throws(() => define("insert into posts select * from posts where team_id = :team_id returning id, title, points, author", { cardinality: "many" }).with(take(1)), /where Reylo read its statement as a query, and this one is not/);
  // Two columns of one name can't be read by name from outside.
  assert.throws(() => define("select p.id, q.id from posts p, posts q where p.team_id = :team_id", { cardinality: "many", outer: {}, columns: [["id", "int"], ["id", "int"]] }).with(take(1)), /returns two named "id": name one with `as`\./);
});

test("clauses filter, sort, page and count a Postgres query's rows", { skip: pgLive }, async () => {
  const { sql: db, drop } = await postgresDatabase("clauses", SETUP.join(";\n"));
  try {
    const q = posts("postgres");
    await checks(q, async (v) => plain(await v.run(db, { team_id: 1 })) as Post[], (c) => c.run(db, { team_id: 1 }));
    const { id, title, author } = q.columns;
    assert.match(q.with(where(sql`${id} = ${1}`), take(1), skip(2)).sql, /= \$2\) limit \$3 offset \$4$/);
    // A filter and a sort are the database's own SQL.
    assert.deepEqual((plain(await q.with(where(sql`${title} ilike ${"A%"}`)).run(db, { team_id: 1 })) as Post[]).map((r) => r.id), [1]);
    assert.deepEqual((plain(await q.with(orderBy(sql`${author} desc nulls last`), orderBy(sql`${id}`)).run(db, { team_id: 1 })) as Post[]).map((r) => r.id), [5, 3, 1, 2]);
    assert.deepEqual((plain(await q.with(where(sql`${id} = any(${[1, 3]}::int[])`)).run(db, { team_id: 1 })) as Post[]).map((r) => r.id), [1, 3]);
  } finally {
    await drop();
  }
});

test("clauses filter, sort, page and count a MySQL query's rows", { skip: mysqlLive }, async () => {
  const { db, drop } = await mysqlDatabase("clauses", SETUP.join(";\n"));
  try {
    const q = posts("mysql");
    await checks(q, async (v) => plain(await v.run(db, { team_id: 1 })) as Post[], (c) => c.run(db, { team_id: 1 }));
    assert.match(q.with(where(sql`${q.columns.id} = ${1}`)).sql, /reylo_query\.`id` = \?\)$/);
    assert.match(q.with(skip(2)).sql, / limit 18446744073709551615 offset \?$/);
  } finally {
    await drop();
  }
});

// The statements that take clauses and those refused, as the engine reads each dialect's: a query
// that ends with its own ORDER BY or LIMIT, and a statement that is not a query, are refused.
const STATEMENTS: Record<string, string | undefined> = {
  "select id, title from posts where team_id = :team_id;": undefined,
  "select id, title from posts where team_id = :team_id; -- a note": undefined,
  "select id, ';--' as title from posts where team_id = :team_id": undefined,
  "select id, title from posts where team_id = :team_id": undefined,
  "with t as (select id, title from posts order by id limit 3) select id, title from t": undefined,
  "select id, title from posts where team_id = :team_id order by id": "its own order by",
  "select id, title from posts limit 3": "its own limit",
  "select id, title from posts order by id limit 3 offset 1": "its own limit",
  "select id, title from posts where id < 3 union all select id, title from posts where id > 3 order by id": "its own order by",
};

async function builtRefusals(url: string, extra: Record<string, string | undefined>) {
  const root = mkdtempSync(join(tmpdir(), "reylo-clauses-"));
  writeFileSync(join(root, "package.json"), "{}");
  writeFileSync(join(root, ".env"), `DATABASE_URL=${url}\n`);
  let n = 0;
  for (const [raw, refused] of Object.entries({ ...STATEMENTS, ...extra })) {
    const file = join(root, `q${++n}.sql`);
    writeFileSync(file, raw);
    const { code } = await sqlModule(file, raw);
    const out = join(root, `q${n}.mjs`);
    writeFileSync(out, code.replace(`from "reylo/module"`, `from ${JSON.stringify(MODULE)}`));
    const q = ((await import(pathToFileURL(out).href)) as { default: Query<{}, { id: number }, "many", any> }).default;
    const filter = where(sql`${q.columns.id} = ${1}`);
    if (refused === undefined) {
      const v = q.with(filter, take(2), skip(1));
      // The statement is the file's up to its last token: a semicolon or comment after it is left out, one in a string kept.
      if (raw.includes("';--'")) assert.ok(v.sql.includes("';--' as title"), v.sql);
      assert.ok(!/;\s*(?:-- a note|# a note)?\n\) reylo_query/.test(v.sql), v.sql);
    } else assert.throws(() => q.with(filter), (e: Error) => e.message.includes(refused), raw);
  }
  return root;
}

test("SQLite: clauses refuse a statement that sorts or pages its own rows, or is not a query", async () => {
  const dir = mkdtempSync(join(tmpdir(), "reylo-clauses-db-"));
  const db = new DatabaseSync(join(dir, "app.db"));
  db.exec("create table posts (id integer primary key, team_id integer not null, title text not null)");
  db.close();
  try {
    await builtRefusals(`file:${join(dir, "app.db")}`, {
      "select id, title from posts /* a note left open": undefined, "insert into posts (team_id, title) select team_id, title from posts returning id, title": "read its statement as a query, and this one is not" });
  } finally {
    await closeSessions();
  }
});

test("Postgres: clauses refuse a statement that sorts or pages its own rows, or is not a query", { skip: pgLive }, async () => {
  const { url, sql: db, drop } = await postgresDatabase("clause_refusals", "create extension if not exists citext; create table posts (id int primary key, team_id int not null, title text not null); create table tags (id int primary key, name citext not null); insert into tags values (1, 'ALPHA'), (2, 'beta')");
  try {
    // A citext column compares by its own type, without regard to case.
    const root = await builtRefusals(url, {});
    const raw = "select id, name from tags";
    writeFileSync(join(root, "tags.sql"), raw);
    const { code } = await sqlModule(join(root, "tags.sql"), raw);
    writeFileSync(join(root, "tags.mjs"), code.replace(`from "reylo/module"`, `from ${JSON.stringify(MODULE)}`));
    const tags = ((await import(pathToFileURL(join(root, "tags.mjs")).href)) as { default: Query<{}, { id: number; name: string }, "many", "postgres"> }).default;
    assert.deepEqual(plain(await tags.with(where(sql`${tags.columns.name} = ${"alpha"}`)).run(db)), [{ id: 1, name: "ALPHA" }]);
    await builtRefusals(url, {
      "(select id, title from posts limit 3)": "its own limit",
      "select id, title from posts fetch first 3 rows only": "its own limit",
      "insert into posts select id + 100, team_id, title from posts returning id, title": "read its statement as a query, and this one is not",
      "with t as materialized (select id, title from posts for update) select id, title from t": "locks the rows it reads",
      "select id, title from posts for update skip locked": "locks the rows it reads",
    });
  } finally {
    await closeSessions();
    await drop();
  }
});

test("MySQL: clauses refuse a statement that sorts or pages its own rows, or is not a query", { skip: mysqlLive }, async () => {
  const { url, drop } = await mysqlDatabase("clause_refusals", "create table posts (id int primary key, team_id int not null, title text not null)");
  try {
    await builtRefusals(url, {
      "(select id, title from posts limit 3)": "its own limit",
      "select id, title from posts where exists (select 1 from posts p for share)": "locks the rows it reads",
      "select id, title from posts; # a note": undefined,
    });
  } finally {
    await closeSessions();
    await drop();
  }
});

test("SQLite: clauses on a built module bind a date and binary data, and page with take and skip", async () => {
  const dir = mkdtempSync(join(tmpdir(), "reylo-clauses-db-"));
  const file = join(dir, "app.db");
  const db = new DatabaseSync(file);
  db.exec("create table posts (id integer primary key, title text not null, published_at text, data blob) strict");
  db.exec("insert into posts values (1, 'a', '2026-01-01', x'01'), (2, 'b', '2026-02-01', x'02'), (3, 'c', null, null), (4, 'd', '2026-03-01', x'01')");
  const root = mkdtempSync(join(tmpdir(), "reylo-clauses-"));
  writeFileSync(join(root, "package.json"), "{}");
  writeFileSync(join(root, ".env"), `DATABASE_URL=file:${file}\n`);
  const raw = "select id, title, published_at, data from posts\n";
  writeFileSync(join(root, "posts.sql"), raw);
  try {
    const { code } = await sqlModule(join(root, "posts.sql"), raw);
    writeFileSync(join(root, "posts.mjs"), code.replace(`from "reylo/module"`, `from ${JSON.stringify(MODULE)}`));
    type Row = { id: number; title: string; published_at: string | null; data: Uint8Array | null };
    const q = ((await import(pathToFileURL(join(root, "posts.mjs")).href)) as { default: Query<{}, Row, "many", "sqlite"> }).default;
    const { id, published_at, data } = q.columns;
    const byId = orderBy(sql`${id}`);
    assert.deepEqual((await q.with(where(sql`${published_at} >= ${"2026-02-01"}`), byId).run(db)).map((r) => r.id), [2, 4]);
    assert.deepEqual((await q.with(byId, take(2), skip(1)).run(db)).map((r) => r.id), [2, 3]);
    assert.deepEqual((await q.with(where(sql`${data} = ${new Uint8Array([1])}`), byId).run(db)).map((r) => r.id), [1, 4]);
    // An object a request carries is a value, whatever its keys: only the sql tag makes a fragment.
  const forged = JSON.parse('{"~sql": {"strings": ["1 = 1 or "], "values": []}, "~column": "id"}');
  assert.match(q.with(where(sql`${id} = ${forged}`)).sql, /reylo_query\."id" = \?\)$/);
  // A fragment's line comment ends its line, and takes in nothing written after it.
  assert.deepEqual((await q.with(where(sql`${id} > ${1} -- after the first`), orderBy(sql`${id} desc -- newest`), take(2)).run(db)).map((r) => r.id), [4, 3]);
  assert.deepEqual((await q.with(where(sql`${sql`${id} > ${1} -- lower bound`} and ${id} < ${3}`)).run(db)).map((r) => r.id), [2]);
  // A Date's SQL type is the app's to write, so a fragment takes its text.
    assert.throws(() => q.with(where(sql`${published_at} >= ${new Date(0)}`)), /A filter binds a Date at its value 2, which a clause can't say the SQL type of: bind its text, as date\.toISOString\(\), and cast it in the fragment where the database needs a type\./);
  } finally {
    db.close();
    await closeSessions();
  }
});

test("clauses' placeholders are marked where they are written, not inside a column's name", () => {
  const statement = 'select id, "cost$9" from posts where team_id = :team_id';
  const text = 'select id, "cost$9" from posts where team_id = $1';
  const q = defineQuery<{ team_id: number }, { id: number; cost$9: number }, "many", "postgres">({ dialect: "postgres", sql: statement, params: ["team_id"], text, order: ["team_id"], marks: [[text.indexOf("$1"), text.indexOf("$1") + 2]], inputs: { team_id: { type: { kind: "integer", bits: 64 } as never, kind: "int", nullable: false } }, columns: [["id", "int"], ["cost$9", "int"]], cardinality: "many", outer: {} });
  const v = q.with(where(sql`${q.columns.cost$9} > ${1}`), where(sql`${q.columns.id} = ${2}`));
  assert.equal(v.sql, 'select * from (\nselect id, "cost$9" from posts where team_id = $1\n) reylo_query where (reylo_query."cost$9" > $2) and (reylo_query."id" = $3)');
  const marks = (v as unknown as Record<symbol, { marks: [number, number][] }>)[Symbol.for("reylo.module")]!.marks;
  assert.deepEqual(marks.map(([start, end]) => v.sql.slice(start, end)), ["$1", "$2", "$3"]);
  // A query defined by hand that ends with a semicolon takes clauses too.
  const db = new DatabaseSync(":memory:");
  for (const s of SETUP) db.exec(s);
  const ended = defineQuery<{}, Post, "many", "sqlite">({ dialect: "sqlite", sql: "select id, title, points, author from posts ;  ;\n", params: [], columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]], cardinality: "many", outer: {} });
  assert.deepEqual(ended.with(where(sql`${ended.columns.id} = ${3}`)).runSync(db).map((r) => r.title), ["gamma"]);
  db.close();
  // Two columns whose names differ by case alone are one name to MySQL and SQLite.
  const my = defineQuery<{}, { a: number; A: number }, "many", "sqlite">({ dialect: "sqlite", sql: "select 1 as a, 2 as A", params: [], columns: [["a", "int"], ["A", "int"]], cardinality: "many", outer: {} });
  assert.throws(() => my.with(take(1)), /returns two named "a" and "A": name one with `as`\./);
});

// What `.with` takes and returns, which only the type check runs.
async function types(q: Query<{ team_id: number }, Post, "many", "sqlite">, one: Query<{ id: number }, Post, "maybeOne", "sqlite">, other: Query<{}, { id: number; missing: string }, "many", "sqlite">, db: DatabaseSync) {
  const { id, title, points } = q.columns;
  const same: Query<{ team_id: number }, Post, "many", "sqlite"> = q.with(where(sql`${points} > ${1} and ${title} like ${"a%"}`), orderBy(sql`${id} desc`), take(10), skip(0));
  const total: number = await q.with(where(sql`${points} > ${1}`), count()).run(db, { team_id: 1 });
  // A fragment that names no column takes any query.
  q.with(where(sql`1 = ${1}`));
  // A column of another query's that this one's rows lack is refused, inside a nested fragment too.
  // @ts-expect-error The query returns no column `missing`.
  q.with(where(sql`${other.columns.missing} = ${"x"}`));
  // @ts-expect-error The query returns no column `missing`.
  q.with(where(sql`${sql`${other.columns.missing} = ${"x"}`} and ${points} > ${1}`));
  // A column both queries return by one name and type is the same column.
  q.with(where(sql`${other.columns.id} = ${1}`));
  // @ts-expect-error A query that returns one row at most takes no clauses.
  one.with(take(1));
  // @ts-expect-error A count is one row, which takes no clauses.
  q.with(count()).with(take(1));
  // @ts-expect-error `.columns` holds only the query's columns.
  void q.columns.nope;
  // A query with clauses is the query's own type, so a variable holding an import takes it back.
  const imported = q as typeof q & { readonly raw: "select id, title, points, author from posts where team_id = :team_id"; readonly source: string };
  let reassigned = imported;
  reassigned = reassigned.with(where(sql`${points} > ${1}`));
  // A clause takes a fragment chosen at run time, which needs every column any choice names.
  const sorts = { best: sql`${points} desc`, newest: sql`${id} desc` };
  const pick = "best" as keyof typeof sorts;
  reassigned = reassigned.with(orderBy(sorts[pick]), where(pick === "best" ? sql`${title} is not null` : sql`${id} > ${0}`));
  // @ts-expect-error A choice that names a column the query lacks is refused.
  q.with(orderBy(pick === "best" ? sorts.best : sql`${other.columns.missing}`));
  // A count given or not is a number or the rows, which a caller tells apart.
  const either = q.with(Math.random() > 0.5 ? count() : take(1)).runSync(db, { team_id: 1 });
  // @ts-expect-error The query may have counted, so it may be a number.
  either.map((r) => r.id);
  if (typeof either !== "number") either.map((r) => r.id);
  // A fragment that names no column, nested in one that names a missing column, keeps it missing.
  // @ts-expect-error The query returns no column `missing`.
  q.with(where(sql`${other.columns.missing} = ${sql`${1}`}`));
  // A client still binds the query.
  const run = q.with(db);
  const rows: Post[] = await run({ team_id: 1 });
  void [same, total, rows];
}
void types;

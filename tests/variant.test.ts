import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { count, defineQuery, variant, type Query } from "../src/index.ts";
import { sqlModule } from "../src/loader.ts";
import { closeSessions, MODULE, mysqlDatabase, mysqlLive, pgLive, plain, postgresDatabase } from "./helpers.ts";

type Post = { id: number; title: string; points: number; author: string | null };

const SETUP = [
  "create table posts (id integer primary key, team_id integer not null, title text not null, points integer not null, author text)",
  "insert into posts values (1, 1, 'alpha', 5, 'ada'), (2, 1, 'beta', 9, null), (3, 1, 'gamma', 12, 'bob'), (4, 2, 'delta', 20, 'ada'), (5, 1, '50%_off', 7, 'cy')",
];

// The query a build step writes for `select id, title, points, author from posts where team_id = :team_id`.
function posts<D extends "postgres" | "mysql" | "sqlite">(dialect: D): Query<{ team_id: number }, Post, "many", D> {
  const sql = "select id, title, points, author from posts where team_id = :team_id";
  const placeholder = dialect === "postgres" ? "$1" : "?";
  const text = sql.replace(":team_id", placeholder);
  const at = text.indexOf(placeholder);
  return defineQuery<{ team_id: number }, Post, "many", D>({
    dialect,
    sql,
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

async function checks(q: Query<{ team_id: number }, Post, "many", "postgres" | "mysql" | "sqlite">, run: (q: Query<{ team_id: number }, Post, "many", any>) => Promise<Post[]>, total: (q: Query<{ team_id: number }, number, "one", any>) => Promise<number>) {
  // A count reads the rows a variant with the same where returns.
  assert.equal(await total(count(q)), 4);
  assert.equal(await total(count(q, { where: { points: { gt: 7 } } })), 2);
  assert.equal(await total(count(q, { where: { author: null, title: { startsWith: "b" } } })), 1);
  assert.throws(() => count(q, { take: 1 } as never), /A count takes where, and no option "take"/);
  // A count reads its where alone, even from an object whose class has a page.
  class Filters {
    where = { points: { gt: 7 } };
    get skip() {
      return 1;
    }
  }
  assert.equal(await total(count(q, new Filters() as never)), 2);
  assert.deepEqual(ids(await run(variant(q, {}))), [1, 2, 3, 5]);
  assert.deepEqual((await run(variant(q, { where: { points: { gt: 7 } }, orderBy: { points: "desc" } }))).map((r) => r.id), [3, 2]);
  assert.deepEqual(ids(await run(variant(q, { where: { author: null } }))), [2]);
  assert.deepEqual(ids(await run(variant(q, { where: { author: { not: null } } }))), [1, 3, 5]);
  // A key left undefined is no filter, as an optional filter holds it.
  const author: string | undefined = undefined;
  assert.deepEqual(ids(await run(variant(q, { where: { author } }))), [1, 2, 3, 5]);
  assert.deepEqual(ids(await run(variant(q, { where: { author: "ada", points: { lte: 5 } } }))), [1]);
  // `%` and `_` in a pattern are the characters themselves.
  assert.deepEqual(ids(await run(variant(q, { where: { title: { contains: "%_" } } }))), [5]);
  assert.deepEqual(ids(await run(variant(q, { where: { title: { startsWith: "g" } } }))), [3]);
  assert.deepEqual(ids(await run(variant(q, { where: { title: { endsWith: "ta" } } }))), [2]);
  assert.deepEqual(ids(await run(variant(q, { where: { id: { in: [1, 3, 4] } } }))), [1, 3]);
  assert.deepEqual(ids(await run(variant(q, { where: { id: { in: [] } } }))), []);
  assert.deepEqual(ids(await run(variant(q, { where: { id: { notIn: [] } } }))), [1, 2, 3, 5]);
  assert.deepEqual(ids(await run(variant(q, { where: { OR: [{ points: { lt: 6 } }, { title: "gamma" }] } }))), [1, 3]);
  // As in SQL, NOT of a comparison leaves out the rows whose column is null.
  assert.deepEqual(ids(await run(variant(q, { where: { NOT: { author: "ada" } } }))), [3, 5]);
  assert.deepEqual((await run(variant(q, { orderBy: [{ author: "asc" }, { id: "desc" }], where: { author: { not: null } } }))).map((r) => r.id), [1, 3, 5]);
  assert.deepEqual((await run(variant(q, { orderBy: { id: "asc" }, take: 2, skip: 1 }))).map((r) => r.id), [2, 3]);
  assert.deepEqual((await run(variant(q, { orderBy: { id: "asc" }, skip: 3 }))).map((r) => r.id), [5]);
  assert.deepEqual((await run(variant(q, { orderBy: { id: "asc" }, take: 0 }))).map((r) => r.id), []);
}

function refusals(q: Query<{ team_id: number }, Post, "many", any>) {
  assert.throws(() => variant(q, { where: { nope: 1 } as never }), /posts\.sql: A variant filters and sorts by the columns the statement returns, and it returns no column "nope"/);
  assert.throws(() => variant(q, { where: { points: { contains: "1" } as never } }), /The filter contains matches text, and "points" holds numbers or times\./);
  assert.throws(() => variant(q, { where: { points: { near: 1 } as never } }), /has no filter "near"/);
  assert.throws(() => variant(q, { take: -1 }), /take takes a whole number of rows/);
  assert.throws(() => variant(q, { orderBy: { id: "up" as never } }), /sorts "id" by "asc" or "desc"/);
  // An option it doesn't take is refused, not ignored: a request's { limit: 20 } would return every row.
  assert.throws(() => variant(q, { limit: 20 } as never), /takes where, orderBy, take and skip, and no option "limit"/);
  assert.throws(() => variant(q, { orderBy: { points: "desc", id: "asc" } }), /orderBy sorts by one column per object.*write \[\{ "points": "desc" \}, \{ "id": "asc" \}\]/);
  assert.throws(() => variant(q, { take: "10" as never }), /take takes a whole number of rows, 0 or more; got "10"\./);
}

test("a variant filters, sorts and pages a SQLite query's rows, and its filter reaches the table's index", async () => {
  const db = new DatabaseSync(":memory:");
  for (const s of SETUP) db.exec(s);
  db.exec("create index posts_team_points on posts (team_id, points)");
  const q = posts("sqlite");
  await checks(q, (v) => v.run(db, { team_id: 1 }), (c) => c.run(db, { team_id: 1 }));
  refusals(q);
  // The file's statement runs as written, inside the variant's.
  const v = variant(q, { where: { points: { gt: 7 } }, orderBy: { points: "asc" }, take: 20 });
  assert.equal(v.sql, 'select * from (\nselect id, title, points, author from posts where team_id = ?\n) reylo_variant where (reylo_variant."points" > ?) order by reylo_variant."points" asc limit ?');
  const plan = (db.prepare(`explain query plan ${v.sql}`).all(1, 7, 20) as { detail: string }[]).map((r) => r.detail);
  assert.deepEqual(plan, ["SEARCH posts USING INDEX posts_team_points (team_id=? AND points>?)"]);
  db.close();
});

test("a variant takes a query that returns any number of rows and leaves sorting and paging to the variant", () => {
  const define = (sql: string, extra: object) => {
    const base = posts("sqlite");
    return defineQuery<{ team_id: number }, Post, any, "sqlite">({ dialect: "sqlite", sql, params: ["team_id"], text: sql.replace(":team_id", "?"), order: ["team_id"], columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]], source: "posts.sql", ...extra }) as typeof base;
  };
  assert.throws(() => variant(define("select id, title, points, author from posts where id = :team_id", { cardinality: "maybeOne" }), {}), /posts\.sql: A variant filters, sorts and pages a list of rows, and this statement returns one row at most\./);
  assert.throws(() => variant(define("select id, title, points, author from posts where team_id = :team_id order by id", { cardinality: "many", outer: { order: true } }), {}), /ends with its own order by, which a query around it need not keep: leave the order by out of the file\./);
  assert.throws(() => variant(define("select id, title, points, author from posts where team_id = :team_id limit 5", { cardinality: "many", outer: { limit: true } }), {}), /ends with its own limit: leave the limit out of the file\./);
  assert.throws(() => variant(define("select id, title, points, author from posts where team_id = :team_id for update", { cardinality: "many", outer: { lock: true } }), {}), /locks the rows it reads/);
  assert.throws(() => variant(define("insert into posts select * from posts where team_id = :team_id returning id, title, points, author", { cardinality: "many" }), {}), /this statement is not one Reylo read as a query/);
  // A variant of a variant that sorts or pages would filter after them; one that only filters wraps again.
  const q = posts("sqlite");
  assert.throws(() => variant(variant(q, { take: 20 }), { where: { id: 1 } }), /This query is a variant that sorts or pages its rows: give its where, orderBy, take and skip in one variant\./);
  assert.throws(() => variant(variant(q, { orderBy: { id: "desc" } }), {}), /is a variant that sorts or pages/);
  assert.match(variant(variant(q, { where: { id: 1 } }), { where: { points: 2 } }).sql, /^select \* from \(\nselect \* from \(\n/);
  // Two columns of one name can't be read by name from outside.
  assert.throws(() => variant(define("select p.id, q.id from posts p, posts q where p.team_id = :team_id", { cardinality: "many", outer: {}, columns: [["id", "int"], ["id", "int"]] }), {}), /returns two named "id": name one with `as`\./);
});

test("a variant filters, sorts and pages a Postgres query's rows", { skip: pgLive }, async () => {
  const { sql, drop } = await postgresDatabase("variant", SETUP.join(";\n"));
  try {
    const q = posts("postgres");
    await checks(q, async (v) => plain(await v.run(sql, { team_id: 1 })) as Post[], (c) => c.run(sql, { team_id: 1 }));
    assert.match(variant(q, { where: { id: 1 }, take: 1, skip: 2 }).sql, /= \$2\) limit \$3 offset \$4$/);
  } finally {
    await drop();
  }
});

test("a variant filters, sorts and pages a MySQL query's rows", { skip: mysqlLive }, async () => {
  const { db, drop } = await mysqlDatabase("variant", SETUP.join(";\n"));
  try {
    const q = posts("mysql");
    await checks(q, async (v) => plain(await v.run(db, { team_id: 1 })) as Post[], (c) => c.run(db, { team_id: 1 }));
    assert.match(variant(q, { where: { id: 1 } }).sql, /reylo_variant\.`id` = \?\)$/);
  } finally {
    await drop();
  }
});

// The statements a variant takes and refuses, as the engine reads each dialect's: a query that
// ends with its own ORDER BY or LIMIT, and a statement that is not a query, are refused.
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
  const root = mkdtempSync(join(tmpdir(), "reylo-variant-"));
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
    if (refused === undefined) {
      const v = variant(q, { where: { id: 1 }, take: 2, skip: 1 });
      // The statement is the file's up to its last token: a semicolon or comment after it is left out, one in a string kept.
      if (raw.includes("';--'")) assert.ok(v.sql.includes("';--' as title"), v.sql);
      assert.ok(!/;\s*(?:-- a note|# a note)?\n\) reylo_variant/.test(v.sql), v.sql);
    }
    else assert.throws(() => variant(q, { where: { id: 1 } }), (e: Error) => e.message.includes(refused), raw);
  }
  return root;
}

test("SQLite: a variant refuses a statement that sorts or pages its own rows, or is not a query", async () => {
  const dir = mkdtempSync(join(tmpdir(), "reylo-variant-db-"));
  const db = new DatabaseSync(join(dir, "app.db"));
  db.exec("create table posts (id integer primary key, team_id integer not null, title text not null)");
  db.close();
  try {
    await builtRefusals(`file:${join(dir, "app.db")}`, {
      "select id, title from posts /* a note left open": undefined, "insert into posts (team_id, title) select team_id, title from posts returning id, title": "is not one Reylo read as a query" });
  } finally {
    await closeSessions();
  }
});

test("Postgres: a variant refuses a statement that sorts or pages its own rows, or is not a query", { skip: pgLive }, async () => {
  const { url, sql, drop } = await postgresDatabase("variant_refusals", "create extension if not exists citext; create table posts (id int primary key, team_id int not null, title text not null); create table tags (id int primary key, name citext not null); insert into tags values (1, 'ALPHA'), (2, 'beta')");
  try {
    // A citext column matches by its own LIKE, without regard to case.
    const root = await builtRefusals(url, {});
    const raw = "select id, name from tags";
    writeFileSync(join(root, "tags.sql"), raw);
    const { code } = await sqlModule(join(root, "tags.sql"), raw);
    writeFileSync(join(root, "tags.mjs"), code.replace(`from "reylo/module"`, `from ${JSON.stringify(MODULE)}`));
    const tags = ((await import(pathToFileURL(join(root, "tags.mjs")).href)) as { default: Query<{}, { id: number; name: string }, "many", "postgres"> }).default;
    assert.deepEqual(plain(await variant(tags, { where: { name: { startsWith: "al" } } }).run(sql)), [{ id: 1, name: "ALPHA" }]);
    await builtRefusals(url, {
      "(select id, title from posts limit 3)": "its own limit",
      "select id, title from posts fetch first 3 rows only": "its own limit",
      "insert into posts select id + 100, team_id, title from posts returning id, title": "is not one Reylo read as a query",
      "with t as materialized (select id, title from posts for update) select id, title from t": "locks the rows it reads",
      "select id, title from posts for update skip locked": "locks the rows it reads",
    });
  } finally {
    await closeSessions();
    await drop();
  }
});

test("MySQL: a variant refuses a statement that sorts or pages its own rows, or is not a query", { skip: mysqlLive }, async () => {
  const { url, drop } = await mysqlDatabase("variant_refusals", "create table posts (id int primary key, team_id int not null, title text not null)");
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

test("SQLite: a variant of a built module filters a date, pages with take and skip, and takes an empty NOT as no filter", async () => {
  const dir = mkdtempSync(join(tmpdir(), "reylo-variant-db-"));
  const file = join(dir, "app.db");
  const db = new DatabaseSync(file);
  db.exec("create table posts (id integer primary key, title text not null, published_at text, data blob) strict");
  db.exec("insert into posts values (1, 'a', '2026-01-01', x'01'), (2, 'b', '2026-02-01', x'02'), (3, 'c', null, null), (4, 'd', '2026-03-01', x'01')");
  const root = mkdtempSync(join(tmpdir(), "reylo-variant-"));
  writeFileSync(join(root, "package.json"), "{}");
  writeFileSync(join(root, ".env"), `DATABASE_URL=file:${file}\n`);
  const raw = "select id, title, published_at, data from posts\n";
  writeFileSync(join(root, "posts.sql"), raw);
  try {
    const { code } = await sqlModule(join(root, "posts.sql"), raw);
    writeFileSync(join(root, "posts.mjs"), code.replace(`from "reylo/module"`, `from ${JSON.stringify(MODULE)}`));
    type Row = { id: number; title: string; published_at: string | null; data: Uint8Array | null };
    const q = ((await import(pathToFileURL(join(root, "posts.mjs")).href)) as { default: Query<{}, Row, "many", "sqlite"> }).default;
    // The statement binds no time, so its module carries no time check of its own.
    const since = await variant(q, { where: { published_at: { gte: "2026-02-01" } }, orderBy: { id: "asc" } }).run(db);
    assert.deepEqual(since.map((r) => r.id), [2, 4]);
    const excluded: number | undefined = undefined;
    assert.deepEqual((await variant(q, { where: { NOT: { id: excluded } }, orderBy: { id: "asc" } }).run(db)).map((r) => r.id), [1, 2, 3, 4]);
    assert.deepEqual((await variant(q, { where: { NOT: [{}], title: { not: { equals: undefined } } }, orderBy: { id: "asc" } }).run(db)).map((r) => r.id), [1, 2, 3, 4]);
    assert.deepEqual((await variant(q, { orderBy: { id: "asc" }, take: 2, skip: 1 }).run(db)).map((r) => r.id), [2, 3]);
    // A blob's value is checked as binary data, which a statement that binds none has no check of.
    assert.deepEqual((await variant(q, { where: { data: new Uint8Array([1]) }, orderBy: { id: "asc" } }).run(db)).map((r) => r.id), [1, 4]);
    assert.throws(() => variant(q, { where: { data: "01" as never } }).runSync(db), /binary data/);
    // An OR arm whose keys are all undefined is no filter, so an OR of only such arms is none.
    const maybe: number | undefined = undefined;
    assert.deepEqual((await variant(q, { where: { NOT: { OR: [{ id: maybe }] } }, orderBy: { id: "asc" } }).run(db)).map((r) => r.id), [1, 2, 3, 4]);
    assert.deepEqual((await variant(q, { where: { OR: [{ id: maybe }, { title: "b" }] } }).run(db)).map((r) => r.id), [2]);
    assert.deepEqual((await variant(q, { where: { OR: [] } }).run(db)).map((r) => r.id), []);
  } finally {
    db.close();
    await closeSessions();
  }
});

test("a variant's placeholders are marked where it wrote them, not inside a column's name", () => {
  const sql = 'select id, "cost$9" from posts where team_id = :team_id';
  const text = 'select id, "cost$9" from posts where team_id = $1';
  const q = defineQuery<{ team_id: number }, { id: number; cost$9: number }, "many", "postgres">({ dialect: "postgres", sql, params: ["team_id"], text, order: ["team_id"], marks: [[text.indexOf("$1"), text.indexOf("$1") + 2]], inputs: { team_id: { type: { kind: "integer", bits: 64 } as never, kind: "int", nullable: false } }, columns: [["id", "int"], ["cost$9", "int"]], cardinality: "many", outer: {} });
  const v = variant(q, { where: { cost$9: { gt: 1 }, id: 2 } });
  assert.equal(v.sql, 'select * from (\nselect id, "cost$9" from posts where team_id = $1\n) reylo_variant where (reylo_variant."cost$9" > $2) and (reylo_variant."id" = $3)');
  const marks = (v as unknown as Record<symbol, { marks: [number, number][] }>)[Symbol.for("reylo.module")]!.marks;
  assert.deepEqual(marks.map(([start, end]) => v.sql.slice(start, end)), ["$1", "$2", "$3"]);
  // A query defined by hand that ends with a semicolon runs inside a variant too.
  const db = new DatabaseSync(":memory:");
  for (const statement of SETUP) db.exec(statement);
  const ended = defineQuery<{}, Post, "many", "sqlite">({ dialect: "sqlite", sql: "select id, title, points, author from posts ;  ;\n", params: [], columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]], cardinality: "many", outer: {} });
  assert.deepEqual(variant(ended, { where: { id: 3 } }).runSync(db).map((r) => r.title), ["gamma"]);
  db.close();
  // Two columns whose names differ by case alone are one name to MySQL and SQLite.
  const my = defineQuery<{}, { a: number; A: number }, "many", "sqlite">({ dialect: "sqlite", sql: "select 1 as a, 2 as A", params: [], columns: [["a", "int"], ["A", "int"]], cardinality: "many", outer: {} });
  assert.throws(() => variant(my, {}), /returns two named "a" and "A": name one with `as`\./);
});

// What a variant's options take, which only the type check runs.
function types(q: Query<{ team_id: number }, Post, "many", "sqlite">) {
  variant(q, { where: { title: { contains: "a" }, points: { gte: 1, in: [1, 2] }, author: null, AND: [{ id: 1 }], OR: [{ id: 2 }], NOT: { id: 3 } }, orderBy: [{ points: "desc" }, { id: "asc" }], take: 10, skip: 0 });
  // @ts-expect-error The statement returns no column `nope`.
  variant(q, { where: { nope: 1 } });
  // @ts-expect-error `points` is a number.
  variant(q, { where: { points: "x" } });
  // @ts-expect-error `title` is never null.
  variant(q, { where: { title: null } });
  // @ts-expect-error `contains` matches text.
  variant(q, { where: { points: { contains: "1" } } });
  // @ts-expect-error A sort is asc or desc.
  variant(q, { orderBy: { id: "up" } });
}

// A count is one number, and takes the filter a variant takes.
async function counts(q: Query<{ team_id: number }, Post, "many", "sqlite">, db: DatabaseSync) {
  const total: number = await count(q, { where: { points: { gte: 1 } } }).run(db, { team_id: 1 });
  void total;
  // @ts-expect-error A count sorts nothing.
  count(q, { orderBy: { id: "asc" } });
}
void counts;

// A variant takes a query that returns any number of rows, and keeps its cardinality.
function cardinalities(one: Query<{ id: number }, Post, "maybeOne", "sqlite">, many: Query<{ team_id: number }, Post, "many", "sqlite">) {
  // @ts-expect-error A query that returns one row at most has no list to filter.
  variant(one, {});
  const same: Query<{ team_id: number }, Post, "many", "sqlite"> = variant(many, { take: 1 });
  void same;
}
void cardinalities;
void types;

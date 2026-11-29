import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { defineQuery, variant, type Query } from "../src/index.ts";
import { mysqlDatabase, mysqlLive, pgLive, plain, postgresDatabase } from "./helpers.ts";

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
    source: "posts.sql",
  });
}

const ids = (rows: readonly Post[]) => rows.map((r) => r.id).sort((a, b) => a - b);

async function checks(q: Query<{ team_id: number }, Post, "many", "postgres" | "mysql" | "sqlite">, run: (q: Query<{ team_id: number }, Post, "many", any>) => Promise<Post[]>) {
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
  assert.throws(() => variant(q, { where: { points: { contains: "1" } as never } }), /The filter contains matches text, and "points" holds a int/);
  assert.throws(() => variant(q, { where: { points: { near: 1 } as never } }), /has no filter "near"/);
  assert.throws(() => variant(q, { take: -1 }), /take takes a whole number of rows/);
  assert.throws(() => variant(q, { orderBy: { id: "up" as never } }), /sorts "id" by "asc" or "desc"/);
}

test("a variant filters, sorts and pages a SQLite query's rows, and its filter reaches the table's index", async () => {
  const db = new DatabaseSync(":memory:");
  for (const s of SETUP) db.exec(s);
  db.exec("create index posts_team_points on posts (team_id, points)");
  const q = posts("sqlite");
  await checks(q, (v) => v.run(db, { team_id: 1 }));
  refusals(q);
  // The file's statement runs as written, inside the variant's.
  const v = variant(q, { where: { points: { gt: 7 } }, orderBy: { points: "asc" }, take: 20 });
  assert.equal(v.sql, 'select * from (\nselect id, title, points, author from posts where team_id = ?\n) reylo_variant where (reylo_variant."points" > ?) order by reylo_variant."points" asc limit ?');
  const plan = (db.prepare(`explain query plan ${v.sql}`).all(1, 7, 20) as { detail: string }[]).map((r) => r.detail);
  assert.deepEqual(plan, ["SEARCH posts USING INDEX posts_team_points (team_id=? AND points>?)"]);
  db.close();
});

test("a variant of a query that returns one row may return none", async () => {
  const db = new DatabaseSync(":memory:");
  for (const s of SETUP) db.exec(s);
  const one = defineQuery<{ id: number }, Post, "maybeOne", "sqlite">({
    dialect: "sqlite",
    sql: "select id, title, points, author from posts where id = :id",
    params: ["id"],
    text: "select id, title, points, author from posts where id = ?",
    order: ["id"],
    inputs: { id: { type: { kind: "integer", bits: 64 } as never, kind: "int", nullable: false } },
    columns: [["id", "int"], ["title", "text"], ["points", "int"], ["author", "text"]],
    cardinality: "maybeOne",
  });
  const v = variant(one, { where: { points: { gt: 100 } } });
  assert.equal(v.cardinality, "maybeOne");
  assert.equal(await v.run(db, { id: 3 }), null);
  assert.equal((await variant(one, { where: { points: { gt: 10 } } }).run(db, { id: 3 }))?.title, "gamma");
  db.close();
});

test("a variant filters, sorts and pages a Postgres query's rows", { skip: pgLive }, async () => {
  const { sql, drop } = await postgresDatabase("variant", SETUP.join(";\n"));
  try {
    const q = posts("postgres");
    await checks(q, async (v) => plain(await v.run(sql, { team_id: 1 })) as Post[]);
    assert.match(variant(q, { where: { id: 1 }, take: 1 }).sql, /= \$2\) limit \$3$/);
  } finally {
    await drop();
  }
});

test("a variant filters, sorts and pages a MySQL query's rows", { skip: mysqlLive }, async () => {
  const { db, drop } = await mysqlDatabase("variant", SETUP.join(";\n"));
  try {
    const q = posts("mysql");
    await checks(q, async (v) => plain(await v.run(db, { team_id: 1 })) as Post[]);
    assert.match(variant(q, { where: { id: 1 } }).sql, /reylo_variant\.`id` = \?\)$/);
  } finally {
    await drop();
  }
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
void types;

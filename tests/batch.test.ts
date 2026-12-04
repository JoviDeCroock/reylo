import { test } from "node:test";
import { tracingChannel } from "node:diagnostics_channel";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { batch, defineSqliteQuery, type BoundQuery, type QueryTrace } from "../src/index.ts";
import { d1Driver, syncSqliteDriver } from "../src/decode-sqlite.ts";
import { checkNonFinite } from "../src/value-checks.ts";
import { lite } from "./descriptors.ts";
import { DRIVERS } from "./helpers.ts";

const changeEmail = defineSqliteQuery<{ email: string; id: number }, never, "none">({
  sql: "update accounts set email = ? where id = ?",
  params: ["email", "id"],
  cardinality: "none",
  inputs: { email: { type: lite("text"), kind: "text", nullable: false }, id: { type: lite("integer"), kind: "int", nullable: false } },
  source: "change_email.sql",
  drivers: [d1Driver],
});
const endOtherSessions = defineSqliteQuery<{ account_id: number; kept_id: number }, { id: number }, "many">({
  sql: "delete from sessions where account_id = ? and id <> ? returning id",
  params: ["account_id", "kept_id"],
  inputs: { account_id: { type: lite("integer"), kind: "int", nullable: false }, kept_id: { type: lite("integer"), kind: "int", nullable: false } },
  columns: [["id", "int"]],
  source: "end_other_sessions.sql",
  drivers: [d1Driver],
});
const getAccount = defineSqliteQuery<{ id: number }, { id: number; email: string; avatar: Uint8Array | null }, "maybeOne">({
  sql: "select id, email, avatar from accounts where id = ?",
  params: ["id"],
  cardinality: "maybeOne",
  inputs: { id: { type: lite("integer"), kind: "int", nullable: false } },
  columns: [["id", "int"], ["email", "text"], ["avatar", "bytes"]],
  source: "get_account.sql",
  drivers: [d1Driver],
});

/** A D1 database that records each batch's statements and answers each with the result `answer` gives it. */
function fakeD1(answer: (text: string, values: unknown[]) => unknown[]) {
  const batches: [text: string, values: unknown[]][][] = [];
  const db = {
    prepare: (text: string) => ({
      first: async () => null,
      bind: (...values: unknown[]) => ({ text, values, all: async () => ({ results: answer(text, values) }) }),
    }),
    batch: async (statements: { text: string; values: unknown[] }[]) => {
      batches.push(statements.map((s) => [s.text, s.values]));
      return statements.map((s) => ({ results: answer(s.text, s.values), success: true, meta: {} }));
    },
  };
  return { db, batches };
}

test("batch() binds each query as .run() binds it, sends them as one D1 batch, and resolves to each result in its query's shape", async () => {
  const { db, batches } = fakeD1((text) => (text.startsWith("delete") ? [{ id: 11 }, { id: 12 }] : text.startsWith("select") ? [{ id: 1, email: "new@x", avatar: [1, 2] }] : []));
  const [changed, ended, account] = await batch(db, [changeEmail.bind({ email: "new@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 }), getAccount.bind({ id: 1 })]);
  assert.equal(changed, undefined);
  assert.deepEqual(ended, [{ id: 11 }, { id: 12 }]);
  // D1 hands a BLOB over as an array of numbers, which reads as the bytes, as through .run().
  assert.deepEqual(account, { id: 1, email: "new@x", avatar: new Uint8Array([1, 2]) });
  assert.deepEqual(batches, [
    [
      ["update accounts set email = ? where id = ?", ["new@x", 1]],
      ["delete from sessions where account_id = ? and id <> ? returning id", [1, 10]],
      ["select id, email, avatar from accounts where id = ?", [1]],
    ],
  ]);
  // A batch of bound queries made by map() resolves to an array.
  const accounts = await batch(db, [1, 2].map((id) => getAccount.bind({ id })));
  assert.equal(accounts.length, 2);
  assert.deepEqual(await batch(db, []), []);
  assert.equal(batches.length, 2);
});

test("batch() refuses a value before anything is sent, naming the query's file", async () => {
  const { db, batches } = fakeD1(() => []);
  const touch = defineSqliteQuery<{ seen: number; id: number }, never, "none">({ sql: "update sessions set seen = ? where id = ?", params: ["seen", "id"], cardinality: "none", valueChecks: { nonFinite: checkNonFinite }, source: "touch.sql", drivers: [d1Driver] });
  await assert.rejects(batch(db, [changeEmail.bind({ email: "a@x", id: 1 }), touch.bind({ seen: Infinity, id: 1 })]), /^TypeError: touch\.sql: Parameter "seen" is Infinity, which D1 sends as null/);
  await assert.rejects(batch(db, [changeEmail.bind({ email: "a@x", id: 9007199254740993n as unknown as number })]), /^TypeError: change_email\.sql: Cloudflare D1 binds no BigInt/);
  assert.deepEqual(batches, []);
});

test("batch() refuses a result that doesn't fit its query's cardinality, saying the batch committed", async () => {
  const { db } = fakeD1(() => [{ id: 1, email: "a@x", avatar: null }, { id: 2, email: "b@x", avatar: null }]);
  await assert.rejects(batch(db, [changeEmail.bind({ email: "a@x", id: 1 }), getAccount.bind({ id: 1 })]), /^Error: The batch committed, and a result could not be read: get_account\.sql: Expected at most one row, got 2$/);
});

test("batch() reads a result past what D1 reads exactly as a failure after the commit, and leaves D1's own error as it is", async () => {
  const { db } = fakeD1((text) => (text.startsWith("delete") ? [{ id: 2 ** 53 + 2 }] : []));
  await assert.rejects(batch(db, [changeEmail.bind({ email: "a@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 })]), (error: Error) => error.message.startsWith("The batch committed, and a result could not be read: end_other_sessions.sql: "));
  const failing = { ...fakeD1(() => []).db, batch: async () => Promise.reject(new Error("D1_ERROR: UNIQUE constraint failed: accounts.email")) };
  await assert.rejects(batch(failing, [changeEmail.bind({ email: "a@x", id: 1 })]), /^Error: D1_ERROR: UNIQUE constraint failed: accounts\.email$/);
});

test("batch() publishes each query on the tracing channel, as .run() does", async () => {
  const { db } = fakeD1(() => []);
  const started: QueryTrace[] = [];
  const ended: QueryTrace[] = [];
  const channel = tracingChannel<QueryTrace>("reylo:query");
  const subscribers = { start: (ctx: QueryTrace) => void started.push(ctx), end() {}, asyncStart() {}, asyncEnd: (ctx: QueryTrace) => void ended.push(ctx), error() {} };
  channel.subscribe(subscribers);
  try {
    await batch(db, [changeEmail.bind({ email: "a@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 })]);
  } finally {
    channel.unsubscribe(subscribers);
  }
  assert.deepEqual(started.map((t) => [t.query, t.params, t.client]), [[changeEmail, { email: "a@x", id: 1 }, db], [endOtherSessions, { account_id: 1, kept_id: 10 }, db]]);
  assert.deepEqual(ended, started);
  // A result that can't be read fails its own query's trace, and the write beside it succeeds.
  const unsafe = fakeD1((text) => (text.startsWith("delete") ? [{ id: 2 ** 53 + 2 }] : [])).db;
  const failed: QueryTrace[] = [];
  const traced = { ...subscribers, error: (ctx: QueryTrace) => void failed.push(ctx) };
  channel.subscribe(traced);
  try {
    await assert.rejects(batch(unsafe, [changeEmail.bind({ email: "a@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 })]));
  } finally {
    channel.unsubscribe(traced);
  }
  assert.deepEqual(failed.map((t) => t.query), [endOtherSessions]);
});

test("batch() takes only bound queries, and refuses a client whose driver runs no batch", async () => {
  const { db } = fakeD1(() => []);
  await assert.rejects(batch(db, [{ query: {}, params: {} } as unknown as BoundQuery<{}, never, "none", "sqlite">]), /^TypeError: batch\(\) takes queries with their parameters bound, as query\.bind\(params\) returns them\.$/);
  const sync = defineSqliteQuery<{}, { n: number }, "one">({ sql: "select 1 as n", params: [], cardinality: "one", drivers: [syncSqliteDriver, d1Driver] });
  const local = new DatabaseSync(":memory:");
  await assert.rejects(batch(local as never, [sync.bind()]), /^TypeError: batch\(\) takes prepare\(sql\) as on Cloudflare D1; a Drizzle database over one of them, whose batch runs the statements as one\. On any other client, run each query with \.run\(\) inside the driver's own transaction\.$/);
  local.close();
  // A query whose own drivers run no batch is refused, wherever it stands in the batch, before anything is sent.
  const { db: d1, batches } = fakeD1(() => []);
  const local2 = defineSqliteQuery<{}, { n: number }, "one">({ sql: "select 1 as n", params: [], cardinality: "one", source: "local.sql", drivers: [syncSqliteDriver] });
  await assert.rejects(batch(d1, [changeEmail.bind({ email: "a@x", id: 1 }), local2.bind()]), /^TypeError: local\.sql: batch\(\) runs no sqlite statement on the drivers this query's app depends on/);
  assert.deepEqual(batches, []);
  // A wrapper around D1 whose statements have no first(), which .run() reads otherwise.
  const wrapper = { prepare: () => ({ bind: () => ({}), all: async () => [] }), batch: async () => [] };
  await assert.rejects(batch(wrapper as never, [changeEmail.bind({ email: "a@x", id: 1 })]), /^TypeError: batch\(\) takes Cloudflare D1's database and sessions, whose statements have first\(\): this client's statements have none\.$/);
});

// The types: each parameter is checked where it is bound, and each result has its query's shape.
async function types(db: Parameters<typeof batch>[0]) {
  const [changed, ended, account] = await batch(db, [changeEmail.bind({ email: "a@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 }), getAccount.bind({ id: 1 })]);
  const c: void = changed;
  const e: { id: number }[] = ended;
  const a: { id: number; email: string; avatar: Uint8Array | null } | null = account;
  const many: ({ id: number; email: string; avatar: Uint8Array | null } | null)[] = await batch(db, [1, 2].map((id) => getAccount.bind({ id })));
  // A union of bound queries gives each one's own result.
  const [either] = await batch(db, [Math.random() > 0.5 ? getAccount.bind({ id: 1 }) : endOtherSessions.bind({ account_id: 1, kept_id: 10 })]);
  const u: { id: number; email: string; avatar: Uint8Array | null } | null | { id: number }[] = either;
  // @ts-expect-error a union is not one query's result
  const notOne: { id: number }[] = either;
  // @ts-expect-error a parameter of the wrong type
  endOtherSessions.bind({ account_id: "1", kept_id: 10 });
  // @ts-expect-error a parameter left out
  changeEmail.bind({ email: "a@x" });
  return [c, e, a, many, u, notOne];
}
void types;

// Cloudflare D1 as workerd runs it locally, through lab/drivers' wrangler: D1 refuses BEGIN, and a
// batch is its one atomic write.
const skip = !existsSync(join(DRIVERS, "wrangler")) && "lab/drivers has no wrangler installed";

test("batch() on Cloudflare D1 writes every statement or none, and works on a session", { skip, timeout: 120_000 }, async () => {
  const { getPlatformProxy } = createRequire(join(DRIVERS, "package.json"))("wrangler");
  const root = mkdtempSync(join(tmpdir(), "reylo-batch-"));
  writeFileSync(join(root, "wrangler.json"), JSON.stringify({ name: "reylo-batch", compatibility_date: "2026-01-01", d1_databases: [{ binding: "DB", database_name: "reylo-batch", database_id: "00000000-0000-0000-0000-000000000000" }] }));
  const proxy = await getPlatformProxy({ configPath: join(root, "wrangler.json"), persist: false });
  try {
    const db = proxy.env.DB;
    await db.exec("create table accounts (id integer primary key, email text not null unique, avatar blob) strict; create table sessions (id integer primary key, account_id integer not null) strict; insert into accounts values (1, 'a@x', x'0102'), (2, 'b@x', null); insert into sessions values (10, 1), (11, 1), (12, 1);");
    // The second statement fails on the email the first wrote: neither lands.
    await assert.rejects(batch(db, [changeEmail.bind({ email: "new@x", id: 1 }), changeEmail.bind({ email: "new@x", id: 2 })]), /UNIQUE constraint failed: accounts\.email/);
    assert.deepEqual(await getAccount.run(db, { id: 1 }), { id: 1, email: "a@x", avatar: new Uint8Array([1, 2]) });
    const [changed, ended, account] = await batch(db.withSession(), [changeEmail.bind({ email: "new@x", id: 1 }), endOtherSessions.bind({ account_id: 1, kept_id: 10 }), getAccount.bind({ id: 1 })]);
    assert.equal(changed, undefined);
    assert.deepEqual(ended, [{ id: 11 }, { id: 12 }]);
    assert.deepEqual(account, { id: 1, email: "new@x", avatar: new Uint8Array([1, 2]) });
    // And on a Drizzle database over D1.
    const { drizzle } = createRequire(join(DRIVERS, "package.json"))("drizzle-orm/d1");
    const [, again] = await batch(drizzle(db), [changeEmail.bind({ email: "drizzle@x", id: 1 }), getAccount.bind({ id: 1 })]);
    assert.deepEqual(again, { id: 1, email: "drizzle@x", avatar: new Uint8Array([1, 2]) });
  } finally {
    await proxy.dispose();
    rmSync(root, { recursive: true, force: true });
  }
});

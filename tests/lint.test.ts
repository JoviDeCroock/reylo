// `reylo lint`, the native binary's own command line: each table a statement reads every row of
// where an index could narrow the read, from the database's own plan, and an exit of 1 for it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { nativeBinary } from "../src/native.ts";
import { mysqlDatabase, mysqlLive, pgLive, postgresDatabase } from "./helpers.ts";

/** The environment a run inherits: the developer's own, but for a connection or project file of theirs. */
const inherited = () => Object.fromEntries(Object.entries(process.env).filter(([name]) => name !== "DATABASE_URL" && name !== "REYLO_CONFIG"));

/** The sample's queries: one each that an index serves, that filters a table no index serves, that joins one, and that reads a table whole by asking for all of it. */
const QUERIES = {
  "q/recent_calls.sql": "select id, at from calls where workspace_id = :workspace order by at desc limit 50\n",
  "q/calls_by_status.sql": "select id, at from calls where status = :status\n",
  "q/workspace_calls.sql": "select w.name, c.id\nfrom workspaces w\njoin calls c on c.workspace_id = w.id\nwhere w.name = :workspace\n",
  "q/workspaces.sql": "select id, name from workspaces order by id\n",
};

/** A package with the sample's queries, whose `.env` names `url`, or with none a SQLite file made from `schema`. */
function project(url: string | undefined, schema?: string): string {
  const root = mkdtempSync(join(tmpdir(), "reylo-lint-"));
  writeFileSync(join(root, "package.json"), "{}");
  writeFileSync(join(root, ".env"), `DATABASE_URL=${url ?? "file:./app.db"}\n`);
  if (schema) {
    const db = new DatabaseSync(join(root, "app.db"));
    db.exec(schema);
    db.close();
  }
  for (const [name, text] of Object.entries(QUERIES)) {
    mkdirSync(join(root, name, ".."), { recursive: true });
    writeFileSync(join(root, name), text);
  }
  return root;
}

function lint(cwd: string, args: string[]) {
  const run = spawnSync(nativeBinary(), ["lint", ...args], { cwd, env: inherited(), encoding: "utf8" });
  return { status: run.status, out: run.stdout, err: run.stderr };
}

test("lint reports each table a statement reads whole to filter or join, and passes once indexes serve them, on SQLite", () => {
  const root = project(undefined, "create table workspaces (id integer primary key, name text not null) strict; create table calls (id integer primary key, workspace_id integer not null references workspaces, status text not null, at text not null) strict; create index calls_workspace_id_at on calls (workspace_id, at);");
  const found = lint(root, ["q"]);
  assert.equal(found.status, 1, found.err);
  assert.equal(
    found.out,
    [
      "q/calls_by_status.sql:1:20: SQLite reads every row of calls: no index serves its filter on status",
      "  select id, at from calls where status = :status",
      "                     ^^^^^",
      "q/workspace_calls.sql:2:6: SQLite reads every row of workspaces: no index serves its filter on name",
      "  from workspaces w",
      "       ^^^^^^^^^^",
      "",
      "✗ 2 of 4 statements read every row of a table that an index could narrow",
      "",
    ].join("\n"),
  );
  const db = new DatabaseSync(join(root, "app.db"));
  db.exec("create index calls_status on calls (status); create index workspaces_name on workspaces (name)");
  db.close();
  const clean = lint(root, ["q"]);
  assert.equal(clean.status, 0, clean.out);
  assert.equal(clean.out, "✓ An index serves every filter and join in 4 statements\n");
});

test("lint prints a statement it can't plan with its diagnostic, and exits 1 for it", () => {
  const root = project(undefined, "create table workspaces (id integer primary key, name text not null); create unique index workspaces_name on workspaces (name); create table calls (id integer primary key, workspace_id integer not null, status text not null, at text not null); create index calls_ws on calls (workspace_id, at); create index calls_status on calls (status);");
  writeFileSync(join(root, "q/broken.sql"), "select nope from calls\n");
  const run = lint(root, ["q"]);
  assert.equal(run.status, 1, run.err);
  assert.equal(run.out, ["q/broken.sql:1:8: no such column: nope", "  select nope from calls", "         ^^^^", "", "✗ 1 statement has a diagnostic, so its plan wasn't read", ""].join("\n"));
});

test("lint names what it needs, and refuses a flag it doesn't take", () => {
  const root = project(undefined, "create table workspaces (id integer primary key, name text not null); create table calls (id integer primary key, workspace_id integer, status text, at text)");
  const none = lint(root, []);
  assert.equal(none.status, 2);
  assert.match(none.err, /^reylo lint: name a \.sql file, a directory, or - for standard input\n\nUsage: reylo lint /);
  const flag = lint(root, ["q", "--format", "json"]);
  assert.equal(flag.status, 2);
  assert.match(flag.err, /^reylo lint: unknown option --format\n/);
  const help = lint(root, ["--help"]);
  assert.equal(help.status, 0);
  assert.match(help.out, /^Usage: reylo lint <file\.sql \| directory \| 'glob' \| -> \.\.\. \[--url <url>\]\n/);
});

test("lint reads Postgres's plan for any values of the parameters, and writes each condition with the statement's placeholders", { skip: pgLive }, async () => {
  const own = await postgresDatabase("reylo_lint", "create table workspaces (id int8 primary key, name text not null); create table calls (id int8 primary key, workspace_id int8 not null references workspaces, status text not null, at timestamptz not null); create index on calls (workspace_id, at);");
  try {
    const root = project(own.url);
    const found = lint(root, ["q"]);
    assert.equal(found.status, 1, found.err);
    assert.equal(
      found.out,
      [
        "q/calls_by_status.sql:1:20: Postgres reads every row of calls: no index serves its filter status = :status",
        "  select id, at from calls where status = :status",
        "                     ^^^^^",
        "q/workspace_calls.sql:2:6: Postgres reads every row of workspaces: no index serves its filter name = :workspace",
        "  from workspaces w",
        "       ^^^^^^^^^^",
        "",
        "✗ 2 of 4 statements read every row of a table that an index could narrow",
        "",
      ].join("\n"),
    );
    // A join to a side another condition narrows, with nothing to look the joined rows up by.
    const join = spawnSync(nativeBinary(), ["lint", "-"], { cwd: root, env: inherited(), input: "select c.id from workspaces w join calls c on c.status = w.name where w.id = :id\n", encoding: "utf8" });
    assert.equal(join.status, 1, join.stderr);
    assert.match(join.stdout, /^<statement>:1:\d+: Postgres reads every row of calls: no index serves its (join on c\.status = w\.name|filter status = w\.name)\n/);
    await own.sql.unsafe("create index on calls (status); create unique index on workspaces (name)").simple();
    const clean = lint(root, ["q"]);
    assert.equal(clean.status, 0, clean.out);
    assert.equal(clean.out, "✓ An index serves every filter and join in 4 statements\n");
  } finally {
    await own.drop();
  }
});

test("lint reads MySQL's plan, and reports a full scan only where no index MySQL could use starts with the condition's column", { skip: mysqlLive }, async () => {
  const own = await mysqlDatabase("reylo_lint", "create table workspaces (id bigint primary key, name varchar(100) not null); create table calls (id bigint primary key, workspace_id bigint not null, status varchar(20) not null, at datetime not null, index (workspace_id, at))");
  try {
    const root = project(own.url);
    const found = lint(root, ["q"]);
    assert.equal(found.status, 1, found.err);
    assert.equal(
      found.out,
      [
        "q/calls_by_status.sql:1:20: MySQL reads every row of calls: no index serves its filter on status",
        "  select id, at from calls where status = :status",
        "                     ^^^^^",
        "q/workspace_calls.sql:2:6: MySQL reads every row of workspaces: no index serves its filter on name",
        "  from workspaces w",
        "       ^^^^^^^^^^",
        "",
        "✗ 2 of 4 statements read every row of a table that an index could narrow",
        "",
      ].join("\n"),
    );
  } finally {
    await own.drop();
  }
});

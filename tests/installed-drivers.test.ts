// The drivers a module passes, by what the app being built declares (src/installed-drivers.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CARRIERS, DRIVERS, driverNames, installedDrivers } from "../src/installed-drivers.ts";
import * as reyloModule from "../src/module.ts";
import { postgresDrivers } from "../src/decode.ts";
import { mysqlDrivers } from "../src/decode-mysql.ts";
import { sqliteDrivers } from "../src/decode-sqlite.ts";

/** A package at `dir` (a new directory where none is given) declaring `manifest`, with `files` beside it. */
function pkg(manifest: object, files: Record<string, string> = {}, dir = mkdtempSync(join(tmpdir(), "reylo-drivers-"))): string {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "package.json"), JSON.stringify(manifest));
  for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, name), text);
  return dir;
}

/** The drivers of an app that declares `dependencies` (and `devDependencies`). */
const of = (dialect: "postgres" | "mysql" | "sqlite", dependencies: string[], devDependencies: string[] = [], files?: Record<string, string>) =>
  installedDrivers(dialect, pkg({ dependencies: Object.fromEntries(dependencies.map((d) => [d, "*"])), devDependencies: Object.fromEntries(devDependencies.map((d) => [d, "*"])) }, files))!.drivers;

test("a module passes the drivers its app depends on, in the order they are tried", () => {
  assert.deepEqual(of("postgres", ["pg"]), ["pgDriver"]);
  assert.deepEqual(of("postgres", ["drizzle-orm", "postgres"], ["@electric-sql/pglite"]), ["drizzlePostgresDriver", "pgliteDriver", "postgresJsDriver"]);
  // Neon's Pool and Client are pg's shape, and its neon() function its own; pg-promise hands out pg's Pool.
  assert.deepEqual(of("postgres", ["@neondatabase/serverless"]), ["pgDriver", "neonDriver"]);
  assert.deepEqual(of("postgres", ["pg-promise"]), ["pgPromiseDriver", "pgDriver"]);
  assert.deepEqual(of("mysql", ["mysql2"]), ["mysql2Driver"]);
  assert.deepEqual(of("mysql", ["mariadb", "@planetscale/database", "knex"]), ["knexDriver", "mariadbDriver", "planetscaleDriver"]);
  // Effect's MySQL client runs on mysql2's connection.
  assert.deepEqual(of("mysql", ["effect", "@effect/sql-mysql2"]), ["mysql2Driver"]);
  // node:sqlite's way, a Durable Object's storage and D1 have no package, and every SQLite module passes them.
  assert.deepEqual(of("sqlite", ["better-sqlite3"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
  assert.deepEqual(of("sqlite", ["@libsql/client", "sqlite3"]), ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "sqlite3Driver", "d1Driver"]);
  // An alias is the package it names, and its key the name the code imports.
  assert.deepEqual(installedDrivers("postgres", pkg({ dependencies: { pg8: "npm:pg@^8" } }))!.drivers, ["pgDriver"]);
  assert.deepEqual(installedDrivers("sqlite", pkg({ dependencies: { sqlite3: "npm:@vscode/sqlite3@^5" } }))!.drivers, ["durableObjectDriver", "syncSqliteDriver", "sqlite3Driver", "d1Driver"]);
  // A package that hands out a driver's client brings that driver.
  assert.deepEqual(of("sqlite", ["@astrojs/db"]), ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "d1Driver"]);
  assert.deepEqual(of("sqlite", ["@effect/sql-sqlite-node"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
  assert.deepEqual(of("sqlite", ["@libsql/kysely-libsql"]), ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "d1Driver"]);
  // Turso Cloud's HTTP client: its compat client runs as libSQL's, and Turso's driver refuses the client itself by name.
  assert.deepEqual(of("sqlite", ["@tursodatabase/serverless"]), ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "tursoDriver", "d1Driver"]);
  assert.deepEqual(of("postgres", ["@prisma/adapter-pg"]), ["pgDriver"]);
});

test("the lists are each run time's own, in its order, each name an export of reylo/module", () => {
  const named = (list: readonly unknown[]) => list.map((d) => Object.entries(reyloModule).find(([, v]) => v === d)?.[0]);
  assert.deepEqual(installedDrivers("postgres", null)!.drivers, named(postgresDrivers));
  assert.deepEqual(installedDrivers("mysql", null)!.drivers, named(mysqlDrivers));
  assert.deepEqual(installedDrivers("sqlite", null)!.drivers, named(sqliteDrivers));
});

test("Bun's drivers by its lockfile, its types or a packageManager naming it", () => {
  assert.deepEqual(of("postgres", ["pg"], [], { "bun.lock": "" }), ["pgDriver", "bunPostgresDriver"]);
  assert.deepEqual(of("postgres", ["pg"], ["@types/bun"]), ["pgDriver", "bunPostgresDriver"]);
  assert.deepEqual(installedDrivers("mysql", pkg({ packageManager: "bun@1.3.0", dependencies: { mysql2: "*" } }))!.drivers, ["bunMysqlDriver", "mysql2Driver"]);
});

test("an app that declares no driver's own package as a runtime dependency says nothing of its driver, and its modules pass every one; so does a module no bundler builds, and a build rooted at a workspace's root", () => {
  assert.equal(of("postgres", ["left-pad"]).length, 10);
  // A driver only its tests use.
  assert.equal(of("postgres", [], ["@electric-sql/pglite"]).length, 10);
  assert.equal(installedDrivers("postgres", pkg({ dependencies: { pg: "*" }, workspaces: ["apps/*"] }))!.drivers.length, 10);
  // A wrapper and a runtime name no driver.
  assert.equal(of("postgres", ["drizzle-orm", "knex", "effect"], [], { "bun.lock": "" }).length, 10);
  assert.equal(installedDrivers("postgres", mkdtempSync(join(tmpdir(), "reylo-drivers-")))!.drivers.length, 10);
  assert.equal(installedDrivers("postgres", null)!.drivers.length, 10);
});

test("a workspace package the app depends on brings its dependencies, its devDependencies too, as does the workspace's root", () => {
  const top = pkg({ name: "top", dependencies: { "@neondatabase/serverless": "*" } }, { "pnpm-workspace.yaml": "packages:\n- apps/*\n# the shared code\n- 'packages/**'\n" });
  // The queries' package runs its tests on PGlite, and depends on postgres for its seed script.
  pkg({ name: "@acme/db", dependencies: { postgres: "*" }, devDependencies: { "@electric-sql/pglite": "*" } }, {}, join(top, "packages", "data", "db"));
  const web = pkg({ name: "web", dependencies: { "@acme/db": "workspace:*", pg: "*" } }, {}, join(top, "apps", "web"));
  const found = installedDrivers("postgres", web)!;
  assert.deepEqual(found.drivers, ["pgliteDriver", "pgDriver", "neonDriver", "postgresJsDriver"]);
  assert.ok(found.watched.includes(join(top, "packages", "data", "db", "package.json")));
  assert.ok(found.watched.includes(join(top, "pnpm-workspace.yaml")));
  // A flow list, and package.json's workspaces with braces.
  const flow = pkg({ name: "top" }, { "pnpm-workspace.yaml": "packages: [apps/*, libs/*]\n" });
  pkg({ name: "lib", dependencies: { mysql2: "*" } }, {}, join(flow, "libs", "lib"));
  assert.deepEqual(installedDrivers("mysql", pkg({ name: "app", dependencies: { lib: "workspace:^" } }, {}, join(flow, "apps", "app")))!.drivers, ["mysql2Driver"]);
  const npm = pkg({ workspaces: ["{apps,libs}/*"] });
  pkg({ name: "lib", dependencies: { mariadb: "*" } }, {}, join(npm, "libs", "lib"));
  assert.deepEqual(installedDrivers("mysql", pkg({ name: "app", dependencies: { lib: "*" } }, {}, join(npm, "apps", "app")))!.drivers, ["mariadbDriver"]);
});

test("a package reached through file:, workspace: with a path, and the .sql file's own package, bring their dependencies", () => {
  // pnpm links a relative workspace: spec to the package at that path, under the alias.
  const top = pkg({ name: "top" }, { "pnpm-workspace.yaml": "packages:\n  - apps/*\n  - libs/*\n" });
  pkg({ name: "@acme/db", dependencies: { "@libsql/client": "*" } }, {}, join(top, "libs", "db"));
  const app = pkg({ name: "app", dependencies: { database: "workspace:../../libs/db", sqlite3: "*" } }, {}, join(top, "apps", "app"));
  assert.deepEqual(installedDrivers("sqlite", app)!.drivers, ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "sqlite3Driver", "d1Driver"]);
  const shared = pkg({ name: "shared", dependencies: { postgres: "*" } });
  assert.deepEqual(installedDrivers("postgres", pkg({ dependencies: { shared: `file:${shared}` } }))!.drivers, ["postgresJsDriver"]);
  // An app that reaches the queries' package by a path, with no dependency on it.
  const queries = pkg({ name: "queries", dependencies: { pg: "*" } });
  assert.deepEqual(installedDrivers("postgres", pkg({ dependencies: { postgres: "*" } }), { dir: join(queries, "sql") })!.drivers, ["pgDriver", "postgresJsDriver"]);
});

test("a Cloudflare tool declares D1 and Durable Objects, and the app's other drivers are the ones it declares", () => {
  assert.deepEqual(of("sqlite", [], ["wrangler"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
  assert.deepEqual(of("sqlite", ["@libsql/client"], ["wrangler"]), ["durableObjectDriver", "syncSqliteDriver", "libsqlDriver", "d1Driver"]);
  // NuxtHub writes the bindings itself, and Miniflare runs them in tests.
  assert.deepEqual(of("sqlite", ["@nuxthub/core", "drizzle-orm"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
  assert.deepEqual(of("sqlite", [], ["miniflare"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
});

test("a package of the name of a driver that has none declares nothing", () => {
  // npm's `bun` installs Bun, and `d1` is some package's name.
  assert.deepEqual(of("sqlite", ["d1", "durable-object", "bun", "better-sqlite3"]), ["durableObjectDriver", "syncSqliteDriver", "d1Driver"]);
  assert.deepEqual(of("postgres", ["bun", "pg"]), ["pgDriver"]);
});

test("bun:sqlite's Database runs as node:sqlite's does, and bun names Bun.sql", () => {
  const app = pkg({ dependencies: { "@libsql/client": "*" } }, { "bun.lock": "" });
  assert.deepEqual(installedDrivers("sqlite", app)!.drivers, ["durableObjectDriver", "syncSqliteDriver", "bunSqliteDriver", "libsqlDriver", "d1Driver"]);
  assert.deepEqual(installedDrivers("sqlite", app, { declared: ["bun:sqlite"] })!.drivers, ["syncSqliteDriver"]);
  assert.deepEqual(installedDrivers("sqlite", app, { declared: ["bun"] })!.drivers, ["bunSqliteDriver"]);
});

test("js.drivers names the drivers outright, and a wrapper is still kept where a package brings it, or where nothing says", () => {
  const app = pkg({ dependencies: { knex: "*", "@libsql/client": "*" } });
  assert.deepEqual(installedDrivers("sqlite", app, { declared: ["d1"] })!.drivers, ["knexDriver", "d1Driver"]);
  assert.deepEqual(installedDrivers("sqlite", app, { declared: ["node:sqlite", "@astrojs/db"] })!.drivers, ["knexDriver", "syncSqliteDriver", "libsqlDriver"]);
  assert.deepEqual(installedDrivers("postgres", pkg({}), { declared: ["bun", "@prisma/adapter-neon"] })!.drivers, ["pgDriver", "neonDriver", "bunPostgresDriver"]);
  // At a workspace's root, which says nothing of the app, the wrappers stay.
  const top = pkg({ name: "top", workspaces: ["apps/*"] });
  assert.deepEqual(installedDrivers("postgres", top, { declared: ["pg"] })!.drivers, ["effectDriver", "drizzlePostgresDriver", "knexDriver", "pgDriver"]);
  // A module no bundler builds still passes every driver.
  assert.equal(installedDrivers("sqlite", null, { declared: ["d1"] })!.drivers.length, 12);
});

test("js.drivers takes each driver's name and the names of the packages that bring one, wrappers aside", () => {
  assert.ok(driverNames("sqlite")!.includes("d1") && driverNames("sqlite")!.includes("@astrojs/db") && driverNames("sqlite")!.includes("node:sqlite"));
  assert.ok(!driverNames("sqlite")!.includes("knex") && !driverNames("postgres")!.includes("drizzle-orm"));
  assert.equal(driverNames("clickhouse"), undefined);
  // Every package that brings a driver brings one of its dialect's.
  for (const dialect of ["postgres", "mysql", "sqlite"] as const) {
    for (const [carrier, brings] of Object.entries(CARRIERS[dialect])) for (const name of [brings].flat()) assert.ok(DRIVERS[dialect].some(([, names]) => (names as readonly string[]).includes(name)), carrier);
  }
});

test("a file every package of the workspace may import passes the drivers any of them declares", () => {
  const top = pkg({ name: "top" }, { "pnpm-workspace.yaml": "packages:\n  - apps/*\n  - packages/*\n" });
  const db = pkg({ name: "@acme/db", dependencies: { pg: "*" } }, {}, join(top, "packages", "db"));
  pkg({ name: "worker", dependencies: { postgres: "*" } }, {}, join(top, "apps", "worker"));
  assert.deepEqual(installedDrivers("postgres", db)!.drivers, ["pgDriver"]);
  assert.deepEqual(installedDrivers("postgres", db, { workspace: true })!.drivers, ["pgDriver", "postgresJsDriver"]);
  // At the workspace's root too, which a bundle rooted there can't narrow.
  assert.deepEqual(installedDrivers("postgres", top, { workspace: true })!.drivers, ["pgDriver", "postgresJsDriver"]);
  assert.equal(installedDrivers("postgres", top)!.drivers.length, 10);
  // A member with no name is the workspace's too.
  const named = pkg({ name: "top", workspaces: ["apps/*", "packages/*"] });
  const queries = pkg({ name: "@acme/db", dependencies: { pg: "*" } }, {}, join(named, "packages", "db"));
  pkg({ dependencies: { "@neondatabase/serverless": "*" } }, {}, join(named, "apps", "edge"));
  assert.deepEqual(installedDrivers("postgres", queries, { workspace: true })!.drivers, ["pgDriver", "neonDriver"]);
});

test("a workspace whose packages don't include the app, as one in a directory above its repository, isn't the app's", () => {
  const above = pkg({ name: "home", workspaces: ["tools/*"], dependencies: { pg: "*" } });
  const app = pkg({ name: "app", dependencies: { postgres: "*" } }, {}, join(above, "code", "app"));
  assert.deepEqual(installedDrivers("postgres", app)!.drivers, ["postgresJsDriver"]);
  assert.deepEqual(installedDrivers("postgres", app, { workspace: true })!.drivers, ["postgresJsDriver"]);
});

test("a lone package whose pnpm-workspace.yaml holds only pnpm's settings is an app, not a workspace's root", () => {
  assert.deepEqual(of("mysql", ["mysql2"], [], { "pnpm-workspace.yaml": "onlyBuiltDependencies:\n  - better-sqlite3\n" }), ["mysql2Driver"]);
});

test("a workspace's packages are those its patterns include and don't exclude, at any depth", () => {
  const top = pkg({ name: "top", dependencies: { pg: "*" } }, { "pnpm-workspace.yaml": "packages:\n  - apps/**\n  - '!apps/archive/**'\n  - '!apps/**/old'\n" });
  pkg({ name: "notold", dependencies: { mysql2: "*" } }, {}, join(top, "apps", "notold"));
  pkg({ name: "older", dependencies: { "@vercel/postgres": "*" } }, {}, join(top, "apps", "x", "old"));
  const deep = pkg({ name: "deep", dependencies: { postgres: "*" } }, {}, join(top, "apps", "a", "b", "c", "d", "e", "deep"));
  pkg({ name: "archive", dependencies: { "@neondatabase/serverless": "*" } }, {}, join(top, "apps", "archive"));
  // The root's dependencies reach a member six levels down.
  assert.deepEqual(installedDrivers("postgres", deep)!.drivers, ["pgDriver", "postgresJsDriver"]);
  // An excluded directory is no member, its subtree's root included, and an exclusion takes whole names.
  assert.deepEqual(installedDrivers("postgres", top, { workspace: true })!.drivers, ["pgDriver", "postgresJsDriver"]);
  assert.deepEqual(installedDrivers("mysql", top, { workspace: true })!.drivers, ["mysql2Driver"]);
});

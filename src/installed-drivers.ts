// The drivers a project runs on, which a module a build step writes passes its define function
// (src/loader.ts), so that the app's bundle holds the code of the drivers it can run on and no
// other's, and which the type check prepares each SQLite statement on (src/sqlite-drivers.ts).
//
// A driver is kept where the project's package.json declares it, which a bundler watches, so that a
// module is built again when it changes; `js.drivers` in the project file names them outright. The
// SQLite drivers no package brings (node:sqlite's, D1 and a Durable Object's storage) are small,
// and the code that uses them can't be read for certain, so every SQLite module passes them unless
// `js.drivers` says otherwise; Bun's are kept where Bun's lockfile, its types or a `packageManager`
// naming Bun say the app runs on it. The declarations are read from the app being built, the
// package the bundler builds, and from the `.sql` file's own package, each workspace package either
// depends on, followed by name through the workspace, and the workspace's root. Leaving out a
// driver the app runs on refuses its queries, where taking in one too many costs only its bytes, so
// an app that declares no driver of the dialect (one that declares only a wrapper such as
// drizzle-orm, or a driver its tests use, or no package.json at all) says nothing of which driver it
// has, and its modules pass every one, as does a build rooted at a workspace's root.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, matchesGlob, relative, resolve, sep } from "node:path";
import type { Dialect } from "./execute.ts";

/**
 * A driver as "reylo/module" exports it, the names that declare it, any one of which brings it, and
 * whether it is a wrapper over another driver, which says nothing of which one the app has. A name
 * is a package's, or one of `UNPACKAGED`. The names are what `js.drivers` takes, wrappers' aside.
 */
type Entry = readonly [driver: string, names: readonly string[], wrapper?: true];

/** Each dialect's drivers, in the order they are tried. */
export const DRIVERS = {
  postgres: [
    ["effectDriver", ["effect"], true],
    ["slonikDriver", ["slonik"]],
    ["drizzlePostgresDriver", ["drizzle-orm"], true],
    ["knexDriver", ["knex"], true],
    ["pgPromiseDriver", ["pg-promise"]],
    ["pgliteDriver", ["@electric-sql/pglite"]],
    // Neon's Pool and Client and @vercel/postgres's are pg's shape, and pg-promise hands out pg's Pool (db.$pool).
    ["pgDriver", ["pg", "@neondatabase/serverless", "@vercel/postgres", "@neondatabase/vercel-postgres-compat", "pg-promise", "pg-mem"]],
    ["neonDriver", ["@neondatabase/serverless", "@vercel/postgres", "@neondatabase/vercel-postgres-compat"]],
    ["postgresJsDriver", ["postgres"]],
    ["bunPostgresDriver", ["bun"]],
  ],
  mysql: [
    ["knexDriver", ["knex"], true],
    ["bunMysqlDriver", ["bun"]],
    ["mariadbDriver", ["mariadb"]],
    ["mysql2Driver", ["mysql2"]],
    ["planetscaleDriver", ["@planetscale/database"]],
  ],
  sqlite: [
    ["knexDriver", ["knex"], true],
    ["effectSqliteDriver", ["effect"], true],
    ["durableObjectDriver", ["durable-object"]],
    ["sqliteWasmDriver", ["@sqlite.org/sqlite-wasm"]],
    ["sqlJsDriver", ["sql.js", "sql.js-fts5"]],
    // node:sqlite's way, which better-sqlite3, bun:sqlite, libsql's Database and Turso's compat Database share.
    ["syncSqliteDriver", ["node:sqlite", "better-sqlite3", "bun:sqlite", "libsql", "@tursodatabase/database", "@tursodatabase/database-wasm"]],
    // Bun.sql on SQLite.
    ["bunSqliteDriver", ["bun"]],
    // @tursodatabase/serverless's compat client is libSQL's shape.
    ["libsqlDriver", ["@libsql/client", "@libsql/client-wasm", "@tursodatabase/serverless"]],
    // With @tursodatabase/serverless, Turso Cloud's HTTP client, which this driver refuses by name.
    ["tursoDriver", ["@tursodatabase/database", "@tursodatabase/database-wasm", "@tursodatabase/sync", "@tursodatabase/serverless"]],
    ["sqlitePackageDriver", ["sqlite"]],
    ["sqlite3Driver", ["sqlite3", "@vscode/sqlite3"]],
    ["d1Driver", ["d1"]],
  ],
} as const satisfies Partial<Record<Dialect, readonly Entry[]>>;

/** A name that declares a SQLite driver, wrappers' aside: what the type check prepares a statement on (src/sqlite-drivers.ts). */
export type SqliteDriverName = Exclude<(typeof DRIVERS.sqlite)[number][1][number], "knex" | "effect">;

/** The names no package brings: those every module passes, and Bun's, which it passes where the app runs on Bun. */
export const UNPACKAGED: Readonly<Record<string, "always" | "bun">> = { "node:sqlite": "always", d1: "always", "durable-object": "always", "bun:sqlite": "bun", bun: "bun" };

/**
 * Cloudflare's tools, any one of which declares D1 and Durable Objects, whatever its tests or its
 * build use it for: the app runs on Cloudflare, so its other drivers are the ones it declares.
 */
export const CLOUDFLARE = ["wrangler", "miniflare", "@cloudflare/vite-plugin", "@cloudflare/vitest-pool-workers", "@cloudflare/workers-types", "@opennextjs/cloudflare", "@sveltejs/adapter-cloudflare", "@astrojs/cloudflare", "@nuxthub/core", "@react-router/cloudflare", "@remix-run/cloudflare"];

/**
 * The packages that bring another driver's, by the names of the drivers they bring: an adapter or a
 * framework that runs the app's queries on that driver and hands out its client. Prisma's adapters
 * run them on the driver they are named for, Astro DB's `db` and Payload's SQLite adapter on
 * libSQL's client, and Effect SQL's clients on the driver each wraps.
 */
export const CARRIERS = {
  postgres: { "@prisma/adapter-pg": "pg", "@payloadcms/db-postgres": "pg", "@prisma/adapter-neon": "@neondatabase/serverless", "@payloadcms/db-vercel-postgres": "@vercel/postgres" },
  mysql: { "@prisma/adapter-mariadb": "mariadb", "@effect/sql-mysql2": "mysql2", "@prisma/adapter-planetscale": "@planetscale/database" },
  sqlite: {
    "@prisma/adapter-better-sqlite3": "better-sqlite3",
    "@effect/sql-sqlite-node": "better-sqlite3",
    "@prisma/adapter-libsql": "@libsql/client",
    "@astrojs/db": "@libsql/client",
    "@payloadcms/db-sqlite": "@libsql/client",
    "@effect/sql-libsql": "@libsql/client",
    "@libsql/kysely-libsql": "@libsql/client",
    "@effect/sql-sqlite-bun": "bun:sqlite",
  },
} as const satisfies { postgres: Record<string, string>; mysql: Record<string, string>; sqlite: Record<string, SqliteDriverName | readonly SqliteDriverName[]> };

const entries = (dialect: Dialect): readonly Entry[] | undefined => (DRIVERS as Partial<Record<Dialect, readonly Entry[]>>)[dialect];
/** The names each package of `CARRIERS` brings on `dialect`. */
const carriers = (dialect: Dialect): ReadonlyMap<string, readonly string[]> => new Map(Object.entries((CARRIERS as Partial<Record<Dialect, Record<string, string | readonly string[]>>>)[dialect] ?? {}).map(([carrier, brings]) => [carrier, typeof brings === "string" ? [brings] : brings]));

/** The names `js.drivers` takes on `dialect`, a driver's own and those of the packages that bring one, wrappers' aside; undefined for a dialect whose run time takes one client. */
export function driverNames(dialect: Dialect): string[] | undefined {
  const all = entries(dialect);
  if (!all) return undefined;
  return [...new Set([...all.filter(([, , wrapper]) => !wrapper).flatMap(([, names]) => names), ...carriers(dialect).keys()])];
}

/** The packages that bring `name`'s driver on `dialect` (`CARRIERS`). */
export function carriersOf(dialect: Dialect, name: string): string[] {
  return [...carriers(dialect)].filter(([, brings]) => brings.includes(name)).map(([carrier]) => carrier);
}

/** `names`, with the driver each package of `CARRIERS` brings beside it. */
function withCarried(dialect: Dialect, names: Iterable<string>): Set<string> {
  const map = carriers(dialect);
  const out = new Set<string>();
  for (const name of names) {
    out.add(name);
    for (const brought of map.get(name) ?? []) out.add(brought);
  }
  return out;
}

type Manifest = { name?: string; packageManager?: string; engines?: Record<string, string>; workspaces?: string[] | { packages?: string[] }; dependencies?: Record<string, string>; devDependencies?: Record<string, string>; optionalDependencies?: Record<string, string>; peerDependencies?: Record<string, string> };

/** What was read for an app, kept while none of the files it read has changed. */
const cache = new Map<string, { read: Read; stamps: string }>();
/**
 * The names an app declares, those it declares for its run time apart (a runtime dependency, or
 * Cloudflare's drivers by any of its tools: not a devDependency otherwise), and whether it runs on
 * Bun; undefined where nothing says (no package.json, or an app that is a workspace's root).
 */
type Read = { names: Set<string>; runtime: Set<string>; bun: boolean; watched: string[] } | undefined;

/**
 * The drivers of `dialect` the app at `app` declares, in the order they are tried, and the files
 * that say so, which a bundler watches, so that the module is written again when the app adds a
 * driver. The package of the `.sql` file in `dir` is read beside the app's; with `workspace`, every
 * package of the app's workspace is, for a file any of them may import (`reylo generate
 * typescript`'s). `declared`, the project file's `js.drivers`, names the drivers outright, and a
 * wrapper is still kept where a package brings it, or where nothing says. `null` is a module no
 * bundler builds (Node's preload, Jest), whose size is nothing to anyone: it passes every driver.
 * Undefined for a dialect whose module names no drivers.
 */
export function installedDrivers(dialect: Dialect, app: string | null, options: { dir?: string | undefined; declared?: readonly string[] | undefined; workspace?: boolean } = {}): { drivers: string[]; watched: string[] } | undefined {
  const all = entries(dialect);
  if (!all) return undefined;
  const { dir, declared, workspace = false } = options;
  const read = app === null ? undefined : readApp(resolve(app), dir === undefined ? undefined : resolve(dir), workspace);
  const names = withCarried(dialect, read?.names ?? []);
  const has = (name: string) => names.has(name) || UNPACKAGED[name] === "always" || (read?.bun === true && UNPACKAGED[name] === "bun");
  const keep = (() => {
    if (app === null) return all;
    if (declared !== undefined) {
      const named = withCarried(dialect, declared);
      return all.filter(([, from, wrapper]) => from.some((n) => (wrapper ? read === undefined || has(n) : named.has(n))));
    }
    // A driver's name among what the app declares for its run time says which driver it runs on; a
    // wrapper, Bun and a package only its tests or scripts use (a devDependency) do not.
    const runtime = withCarried(dialect, read?.runtime ?? []);
    const evidence = read !== undefined && all.some(([, from, wrapper]) => !wrapper && from.some((n) => runtime.has(n)));
    return evidence ? all.filter(([, from]) => from.some(has)) : all;
  })();
  return { drivers: keep.map(([driver]) => driver), watched: read?.watched ?? [] };
}

function readOr(file: string): string {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
}

/** What the app at `app` depends on, with the package of the `.sql` file in `dir` (`Read`), kept while none of the files read has changed. */
function readApp(app: string, dir: string | undefined, workspace: boolean): Read {
  const key = `${app}\0${dir ?? ""}\0${workspace}`;
  const hit = cache.get(key);
  if (hit && hit.stamps === stamps(hit.read?.watched ?? [])) return hit.read;
  const read = readAppNow(app, dir, workspace);
  cache.set(key, { read, stamps: stamps(read?.watched ?? []) });
  return read;
}

function readAppNow(app: string, dir: string | undefined, workspace: boolean): Read {
  const nearest = (from: string): string | undefined => {
    for (let d = from; ; d = dirname(d)) {
      if (existsSync(join(d, "package.json"))) return d;
      if (dirname(d) === d) return undefined;
    }
  };
  const appDir = nearest(app);
  if (appDir === undefined) return undefined;
  const watched = new Set<string>();
  const manifest = (d: string): Manifest | undefined => {
    try {
      const m = JSON.parse(readFileSync(join(d, "package.json"), "utf8")) as Manifest;
      watched.add(join(d, "package.json"));
      return m;
    } catch {
      return undefined;
    }
  };
  const found = workspaceRoot(appDir);
  const members = found === undefined ? undefined : workspacePackages(found, watched);
  // A workspace whose packages don't include the app, as one in a directory above its repository, isn't its.
  const root = found !== undefined && (found === appDir || members!.member(appDir)) ? found : undefined;
  // A build rooted at a workspace's root builds whichever of its apps it is given, which the root does not say.
  if (root === appDir && !workspace) return undefined;
  const packages = root ? members!.byName : new Map<string, string>();
  const names = new Set<string>();
  const runtime = new Set<string>();
  let bun = false;
  const seen = new Set<string>();
  /**
   * Adds every dependency the package at `d` declares, and those of each workspace package it
   * depends on, by name, alias or `workspace:`, `file:` or `link:` spec: a workspace installs a
   * member's devDependencies too, where a bundler resolves its imports.
   */
  const add = (d: string) => {
    if (seen.has(d)) return;
    seen.add(d);
    const m = manifest(d);
    if (!m) return;
    if (m.packageManager?.startsWith("bun@") || m.engines?.bun !== undefined) bun = true;
    for (const [deps, isRuntime] of [[m.dependencies, true], [m.optionalDependencies, true], [m.peerDependencies, true], [m.devDependencies, false]] as const) {
      for (const [key, spec] of Object.entries(deps ?? {})) {
        // An alias, `"pg8": "npm:pg@^8"`, imports as its key and installs the package it names.
        const target = typeof spec === "string" ? /^(?:npm|workspace):((?:@[^/@.][^/@]*\/)?[^@./][^@]*)(?:@|$)/.exec(spec)?.[1] : undefined;
        // A path, `workspace:../libs/db` or `file:../libs/db`, is the package there.
        const path = typeof spec === "string" ? (/^workspace:(\.{1,2}\/.*|\/.*)$/.exec(spec) ?? /^(?:file|link):(.+)$/.exec(spec))?.[1] : undefined;
        for (const name of target === undefined ? [key] : [key, target]) {
          // A package of the name of a driver that has none (npm's `bun` installs Bun) declares nothing.
          if (UNPACKAGED[name] !== undefined) continue;
          names.add(name);
          if (isRuntime) runtime.add(name);
        }
        const local = path !== undefined ? resolve(d, path) : (packages.get(key) ?? (target === undefined ? undefined : packages.get(target)));
        if (local !== undefined) add(local);
      }
    }
  };
  add(appDir);
  // The `.sql` file's own package, which an app may reach by a path rather than a dependency.
  const sqlDir = dir === undefined ? undefined : nearest(dir);
  if (sqlDir !== undefined) add(sqlDir);
  // A file every package of the workspace may import is each one's, named or not.
  if (workspace && root) for (const d of members!.dirs) add(d);
  // A workspace's root declares what every package of it resolves.
  if (root !== undefined) add(root);
  // Cloudflare's tools declare its drivers, which no package brings.
  if (CLOUDFLARE.some((t) => names.has(t))) for (const set of [names, runtime]) for (const name of ["d1", "durable-object"]) set.add(name);
  if (names.has("@types/bun") || names.has("bun-types")) bun = true;
  for (const d of new Set([appDir, ...(root === undefined ? [] : [root])])) {
    for (const f of ["bun.lock", "bun.lockb", "bunfig.toml"]) {
      if (existsSync(join(d, f))) {
        bun = true;
        watched.add(join(d, f));
      }
    }
  }
  return { names, runtime, bun, watched: [...watched] };
}

/** The root of the workspace `dir` is in: the nearest directory at or above it with a pnpm-workspace.yaml, a package.json that lists workspaces, or a deno.json that does. */
function workspaceRoot(dir: string): string | undefined {
  for (let d = dir; ; d = dirname(d)) {
    // pnpm keeps a lone package's settings in a pnpm-workspace.yaml too, with no packages.
    if (/^packages\s*:/m.test(readOr(join(d, "pnpm-workspace.yaml")))) return d;
    try {
      if ((JSON.parse(readFileSync(join(d, "package.json"), "utf8")) as Manifest).workspaces !== undefined) return d;
    } catch {}
    for (const deno of ["deno.json", "deno.jsonc"]) {
      try {
        if (/"workspace"\s*:/.test(readFileSync(join(d, deno), "utf8"))) return d;
      } catch {}
    }
    if (dirname(d) === d) return undefined;
  }
}

/** The packages of the workspace at `root`, from the globs its pnpm-workspace.yaml, package.json or deno.json lists: their directories, and those with a name by it. */
function workspacePackages(root: string, watched: Set<string>): { byName: Map<string, string>; dirs: string[]; member: (dir: string) => boolean } {
  const globs: string[] = [];
  const text = (f: string) => {
    try {
      const t = readFileSync(join(root, f), "utf8");
      watched.add(join(root, f));
      return t;
    } catch {
      return undefined;
    }
  };
  const yaml = text("pnpm-workspace.yaml");
  if (yaml !== undefined) {
    // `packages:` as a block list, indented or not, comments between its items, or as a flow list.
    const at = yaml.search(/^packages\s*:/m);
    if (at >= 0) {
      const rest = yaml.slice(at).replace(/^packages\s*:/, "");
      const flow = /^\s*\[([^\]]*)\]/.exec(rest);
      if (flow) globs.push(...flow[1]!.split(","));
      else for (const line of rest.split("\n").slice(1)) {
        if (/^\s*(?:#.*)?$/.test(line)) continue;
        const item = /^\s*-\s*(.+?)\s*(?:#.*)?$/.exec(line);
        if (!item) break;
        globs.push(item[1]!);
      }
    }
  }
  for (const f of ["package.json", "deno.json", "deno.jsonc"]) {
    const t = text(f);
    if (t === undefined) continue;
    try {
      const m = JSON.parse(f === "package.json" ? t : t.replace(/^\s*\/\/.*$/gm, "")) as { workspaces?: string[] | { packages?: string[] }; workspace?: string[] };
      const ws = Array.isArray(m.workspaces) ? m.workspaces : (m.workspaces?.packages ?? m.workspace ?? []);
      globs.push(...ws.filter((w): w is string => typeof w === "string"));
    } catch {}
  }
  const patterns = globs.map((g) => g.trim().replace(/^["']|["']$/g, "")).map((g) => (g.startsWith("!") ? `!${clean(g.slice(1))}` : clean(g))).filter((g) => g && g !== "!");
  const included = patterns.filter((g) => !g.startsWith("!"));
  const excluded = patterns.filter((g) => g.startsWith("!")).map((g) => g.slice(1));
  // A directory is a member where a pattern includes it and none excludes it, however deep it is,
  // matched as the package managers match it, by its package.json: `apps/old/**` takes `apps/old`.
  const member = (dir: string) => {
    const file = `${relative(root, dir).split(sep).join("/")}/package.json`;
    const matches = (glob: string) => matchesGlob(file, `${glob}/package.json`);
    return included.some(matches) && !excluded.some(matches) && existsSync(join(dir, "package.json"));
  };
  const byName = new Map<string, string>();
  const dirs: string[] = [];
  for (const d of directories(root, 10)) {
    if (!member(d)) continue;
    dirs.push(d);
    try {
      const name = (JSON.parse(readFileSync(join(d, "package.json"), "utf8")) as Manifest).name;
      if (name) byName.set(name, d);
    } catch {}
  }
  return { byName, dirs, member };
}

/** A workspace glob as written, without a leading `./` or a trailing `/`. */
function clean(glob: string): string {
  return glob.replace(/^\.\//, "").replace(/\/+$/, "");
}

/** Directories a workspace's packages never sit in: dependencies and build output. */
const SKIPPED = new Set(["node_modules", "dist", "build", "out", "target", "coverage"]);

/** The directories under `dir`, `depth` levels down at most, past `SKIPPED` and hidden ones. */
function directories(dir: string, depth: number): string[] {
  if (depth === 0) return [];
  let names: string[];
  try {
    names = readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory() && !SKIPPED.has(e.name) && !e.name.startsWith(".")).map((e) => e.name);
  } catch {
    return [];
  }
  return names.flatMap((name) => [join(dir, name), ...directories(join(dir, name), depth - 1)]);
}

/** When each of `files` last changed, so that what was read from them is read again after any changes. */
function stamps(files: readonly string[]): string {
  return files.map((f) => {
    try {
      return statSync(f).mtimeMs;
    } catch {
      return "-";
    }
  }).join(",");
}

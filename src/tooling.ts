// reylo's build-time half: the module a build step writes for a `.sql` file and the content mapper,
// with the analysis, the cache in `reylo/.cache/`, the project file and the engine behind them. reylo's
// entry points load it the first time they run (src/tooling-loader.ts), so that the run time a
// project imports never reaches it.
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import type { Tooling } from "./tooling-loader.ts";
import { projectFileReader, type DeployFiles } from "./migrate-host.ts";
import type { Engine } from "./engine.ts";
import { releaseConnections } from "./analyze.ts";
import { sqlModule } from "./loader.ts";
import { mapperHandlers } from "./mapper-server.ts";
import { embeddedModule, projectFiles, projectMigrations } from "./embedded-module.ts";
import { migrate } from "./migrate-deploy.ts";
import { analyze } from "./analyze-api.ts";

/** The project's migrations, from the working directory, as `migrate()` deploys from it; a project with none there is refused, since the app may have started in another directory. */
async function migrations(): Promise<{ list?: { name: string; sql: string }[]; error?: string }> {
  const { list, error } = await projectMigrations(process.cwd());
  if (list === undefined && error === undefined) return { error: `no migrations directory in the project at ${process.cwd()}: start the app in the project's directory, with its migrations beside it` };
  return error !== undefined ? { error } : { list: list ?? [] };
}

/** The project's files a deploy reads, from the working directory, as `migrations` reads them. */
async function migrationFiles(): Promise<{ files?: DeployFiles; error?: string }> {
  // The project file read by the deploy's own module, which the run compiles anyway: no engine is
  // started in the app for it, nor needed in its install.
  const { files, error } = await projectFiles(process.cwd(), (await projectFileReader()) as Pick<Engine, "call">);
  return files === undefined ? { error: error ?? `no migrations directory in the project at ${process.cwd()}: start the app in the project's directory, with its migrations beside it` } : { files };
}

/**
 * The deploy's WebAssembly module where reylo's package holds none (src/migrate-module.ts), as in a
 * checkout of its repository: `REYLO_MIGRATE_WASM`, else the one cargo built there.
 */
async function migrateModule(): Promise<Uint8Array> {
  const named = process.env.REYLO_MIGRATE_WASM;
  const built = fileURLToPath(new URL("../target/wasm32-unknown-unknown/wasm/reylo_migrate_wasm.wasm", import.meta.url));
  const path = named || built;
  if (!existsSync(path)) {
    throw new Error(named ? `REYLO_MIGRATE_WASM names ${named}, which does not exist: point it at the deploy's WebAssembly module, or unset it` : `reylo's deploy module is missing from this checkout: build it with .github/scripts/build-migrate-wasm.sh target/wasm32-unknown-unknown/wasm/reylo_migrate_wasm.wasm, or set REYLO_MIGRATE_WASM to one`);
  }
  return new Uint8Array(readFileSync(path));
}

export default { analyze, migrate, migrations, migrationFiles, migrateModule, sqlModule, embeddedModule, releaseConnections, mapperHandlers } satisfies Tooling;

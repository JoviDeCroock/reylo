// The deploy of Reylo Migrate as WebAssembly (engine/migrate-wasm), which `migrate(client)` runs
// (src/migrate-host.ts): the module's bytes, gzipped, in base64, which the package's build writes
// here (scripts/build.ts). A checkout holds none, and the build-time half reads the module cargo
// built there instead (`migrateModule` in src/tooling.ts). A Worker's bundle takes
// src/migrate-module-worker.ts in its place (package.json's `#deploy-module`).

/** The deploy's module, gzipped and in base64; undefined in a checkout, null where the runtime can't compile it. */
export const DEPLOY_MODULE: string | null | undefined = undefined;

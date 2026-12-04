// What a Worker's bundle takes in place of src/migrate-module.ts, by the `workerd`, `worker` and
// `edge-light` conditions of package.json's `#deploy-module`: a Worker can't compile WebAssembly from
// bytes, so the deploy's module would only add to the bundle, which `migrate(ctx.storage)` doesn't
// need. `migrate(client)` refuses there instead (src/migrate-host.ts).

/** No module: this runtime can't compile one. */
export const DEPLOY_MODULE: string | null | undefined = null;

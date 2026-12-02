// The migrations `migrate(ctx.storage)` runs on a Durable Object (src/migrate.ts). Reylo's bundler
// plugins (src/placeholder.ts) replace this module, in the bundle they build, with the project's locked
// migrations (src/embedded-module.ts), and with its migration files as they are, which
// `migrate(client)` hands the deploy (src/migrate-host.ts); a bundle built without them holds none,
// and `migrate` says so. A bundle that never calls `migrate` leaves both out, as nothing reads them.
import type { Migration } from "./migrate.ts";

/** The project's migrations in the order they run, why they couldn't be read, or none. */
export const embedded: readonly Migration[] | { readonly error: string } | undefined = undefined;

/** The project's migration files as they are, its lock and its schema.sql, why they couldn't be read, or none. */
export const files: { readonly files: [string, string][]; readonly lock?: string; readonly schema?: string; readonly oldLock?: boolean; readonly exclude?: unknown } | { readonly error: string } | undefined = undefined;

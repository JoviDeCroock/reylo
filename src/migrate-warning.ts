// The warning `migrate` gives where a database ran migrations after all of the project's, which the
// project doesn't have, as after a rollback: nothing runs. The command line says the same
// (`ahead_line` in engine/migrate/src/commands.rs).

/** Warns, on the runtime's console, which a project's own TypeScript lib may not declare, that `database` ran `ahead`, migrations this code doesn't have, so nothing ran. */
export function warnAhead(database: string, ahead: readonly string[]): void {
  const console = (globalThis as unknown as { console?: { warn(message: string): void } }).console;
  console?.warn(`reylo: ${database} ran ${ahead.length === 1 ? "a migration" : `${ahead.length} migrations`} this code doesn't have, so nothing runs: ${ahead.join(", ")}`);
}

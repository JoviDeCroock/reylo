// Each query Reylo runs is published on Node's tracing channel "reylo:query"
// (https://nodejs.org/api/diagnostics_channel.html#class-tracingchannel), where a tracer or a logger
// subscribes. The module is looked up at run time, never imported, so a bundle for a runtime
// without it (a Worker without nodejs_compat, a browser) still builds, and its queries run untraced.
import type { Dialect } from "./execute.ts";
import type { Cardinality, Query } from "./index.ts";

/**
 * What each event of the "reylo:query" tracing channel carries: one object per call, the same from
 * `start` to `asyncEnd`, so a subscriber may keep its span on it.
 */
export type QueryTrace = {
  /** The query: its `source`, `sql` and `dialect` name it in a span. */
  readonly query: Query<unknown, unknown, Cardinality, Dialect>;
  /** The client it runs on, as the call passed it. */
  readonly client: unknown;
  /** The parameters, as the call passed them: `{}` for none. */
  readonly params: Readonly<Record<string, unknown>>;
  /**
   * True for `.runSync()` and `.trySync()`, whose calls end on `end`; false for `.run()`, `.try()`
   * and the function `.with()` returns, whose promises settle on `asyncEnd`.
   */
  readonly sync: boolean;
  /** What the call returns, set before `end` when `sync`, and before `asyncEnd` otherwise. */
  result?: unknown;
  /** What the call threw or rejected with, set before `error`: a database error `.try()` returns as a value is one too. */
  error?: unknown;
  /**
   * The result's columns whose type is not the one the query was built against (a column a
   * migration retyped since the build), set before `asyncEnd`, and before `error` where reading the
   * result threw. Absent where every column matches, or where the driver's result doesn't name its
   * columns' types.
   */
  changed?: readonly string[];
};

/** A column a result has under another type than the query was built with: its name, the kind it was built as, and the kind it came back as. */
export type Retyped = readonly [column: string, built: string, returned: string];

/** The columns of each result a decoder found retyped since the build, by the rows it returned, or by what reading them threw. */
const retyped = new WeakMap<object, readonly Retyped[]>();

/** Records the columns of `rows` (or of the error reading them threw) whose type is not the one the query was built against: none records nothing. */
export function markRetyped<T>(rows: T, columns: readonly Retyped[] | undefined): T {
  if (columns?.length && typeof rows === "object" && rows !== null) retyped.set(rows, columns);
  return rows;
}

/** The columns `markRetyped` recorded for `rows`. */
export function retypedOf(rows: unknown): readonly Retyped[] | undefined {
  return typeof rows === "object" && rows !== null ? retyped.get(rows) : undefined;
}

/** What `read` returns; what it throws carries `columns`, so a value a retyped column broke still names it. */
export function readingRetyped<T>(columns: readonly Retyped[] | undefined, read: () => T): T {
  try {
    return read();
  } catch (error) {
    throw markRetyped(error, columns);
  }
}

/**
 * Warns that a query's result has columns of other types than it was built with, as a Node warning
 * whose code is REYLO_COLUMN_RETYPED (`process.on("warning")` receives it, `--no-warnings` silences
 * it), or on the console where the runtime has no `process.emitWarning`.
 */
export function warnRetyped(source: string | undefined, columns: readonly Retyped[]): void {
  const quoted = (c: Retyped) => JSON.stringify(c[0]);
  // A row type's kind lists its fields, which say nothing a reader needs here.
  const named = (kind: string) => (kind.startsWith("(") ? "a row type" : kind);
  const returned = columns.map((c, i) => (i === 0 ? `${quoted(c)} came back as ${named(c[2])}` : `${quoted(c)} as ${named(c[2])}`));
  const built = columns.map((c) => named(c[1]));
  const list = (items: string[]) => (items.length < 3 ? items.join(" and ") : `${items.slice(0, -1).join(", ")} and ${items.at(-1)}`);
  const one = columns.length === 1;
  const message = `${source ?? "A query"}: ${list(returned)}, but the query was built when ${one ? "it was" : "they were"} ${list(built)}. Until the next build, ${one ? "its" : "their"} values may not match the query's types.`;
  const g = globalThis as { process?: { emitWarning?(message: string, type: string, code: string): void }; console?: { warn?(message: string): void } };
  // A warning never fails the call it is about, whatever a runtime's stand-in for Node's does.
  try {
    if (typeof g.process?.emitWarning === "function") g.process.emitWarning(message, "Warning", "REYLO_COLUMN_RETYPED");
    else g.console?.warn?.(`Warning: ${message}`);
  } catch {}
}

type Channel = { readonly hasSubscribers: boolean };
type Tracing = {
  readonly start: Channel;
  readonly end: Channel;
  readonly asyncStart: Channel;
  readonly asyncEnd: Channel;
  readonly error: Channel;
  traceSync<T>(fn: () => T, context: QueryTrace): T;
  tracePromise<T>(fn: () => Promise<T>, context: QueryTrace): Promise<T>;
};

const tracing = ((): Tracing | undefined => {
  try {
    const host = (globalThis as { process?: { getBuiltinModule?(id: string): unknown } }).process;
    const dc = host?.getBuiltinModule?.("node:diagnostics_channel") as { tracingChannel?(name: string): Tracing } | undefined;
    return dc?.tracingChannel?.("reylo:query");
  } catch {
    return undefined;
  }
})();

/**
 * The channel, when anything subscribes to it, so that an untraced query builds no context. Bun's
 * TracingChannel has no `hasSubscribers` of its own, so each event's channel is asked.
 */
export function listening(): Tracing | undefined {
  const t = tracing;
  return t && (t.start.hasSubscribers || t.end.hasSubscribers || t.asyncStart.hasSubscribers || t.asyncEnd.hasSubscribers || t.error.hasSubscribers) ? t : undefined;
}

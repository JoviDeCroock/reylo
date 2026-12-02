// Clauses a query takes with `.with(...)`: the file's statement as written, inside a query of
// Reylo's that filters, sorts, pages or counts the rows it returns. The statement itself is never
// rewritten. A filter or a sort is a fragment of the app's own SQL, in the database's own dialect,
// written with the `sql` tag: a column taken from a query's `.columns` is written as its name in the
// query around the statement, and every other value is bound as a parameter, so no value is ever
// written into the text. A filter only removes rows, so the file's types hold for every row the
// query around it returns.
//
// A query's `.with` knows nothing of any clause: it hands the clauses to the `assemble` each one
// carries, so an app that imports no clause bundles none of this.
import { compile, type Dialect, type Inputs, type QueryModule } from "./execute.ts";
import { ParameterError, type Kind } from "./values.ts";
import { allValueChecks } from "./value-checks.ts";
import type { EngineType } from "./engine-type.ts";

// What marks a column, a fragment and a clause: registered symbols, which no JSON a request carries
// can hold, so a value the app binds is never read as SQL, and a query another copy of reylo built
// takes them too.
/** The key of a column's name. */
export const COLUMN: unique symbol = Symbol.for("reylo.column");
/** The key of a fragment's text and values. */
export const FRAGMENT: unique symbol = Symbol.for("reylo.fragment");
/** The key of a clause's body. */
export const CLAUSE: unique symbol = Symbol.for("reylo.clause");

/** A column of a query's rows, from its `.columns`, which `sql` writes as the column's name. */
export interface Column<K extends string = string, V = unknown> {
  readonly [COLUMN]: K;
  /** The column's type, for the type check alone. */
  readonly "~value"?: V;
}

/** A fragment of SQL from the `sql` tag: its text, and between each piece a column, a value it binds, or another fragment. */
export interface Fragment<Need = unknown> {
  readonly [FRAGMENT]: { readonly strings: readonly string[]; readonly values: readonly unknown[] };
  /** The columns the fragment names, for the type check alone: a query whose rows lack one takes no clause of it. */
  readonly "~need"?: (row: Need) => void;
}

/** Where a clause goes in the query around the statement. */
export type Stage = "where" | "order" | "limit" | "offset" | "count";

/** What `.with` hands a clause's `assemble`: each clause of the query, in the order they were given. */
export type ClauseBody = { readonly stage: Stage; readonly fragment?: Fragment; readonly n?: number; readonly assemble: Assemble };

/** The query module of `module` with `clauses`: the one function every clause carries. */
export type Assemble = <D extends Dialect>(module: QueryModule<D>, clauses: readonly Clause[]) => QueryModule<D>;

/**
 * A clause a query takes with `.with(...)`: `where`, `orderBy`, `take`, `skip`, `count`. `Need` is
 * the columns it names, which the query's rows must hold; `Out` is `count` for a clause whose query
 * returns one number.
 */
export interface Clause<Need = unknown, Out extends "rows" | "count" = "rows"> {
  readonly [CLAUSE]: ClauseBody;
  readonly "~need"?: (row: Need) => void;
  readonly "~out"?: Out;
}

type Intersection<U> = (U extends unknown ? (u: U) => void : never) extends (i: infer I) => void ? I : never;

/** The columns a fragment names, or each of a union of fragments, any of which a clause may be given. */
type FragmentNeed<F> = Intersection<F extends Fragment<infer N> ? Named<N> : never>;

// A fragment that names no column needs nothing, which a union would take for everything.
type Named<N> = unknown extends N ? never : N;

/** The columns a fragment's values name: each column's `{ name: type }`, and a nested fragment's own. */
type NeedOf<V> = Intersection<V extends Column<infer K, infer T> ? { [k in K]: T } : V extends Fragment<infer N> ? Named<N> : never>;

/**
 * A fragment of the app's own SQL: `sql\`${columns.title} ilike ${pattern}\``. A column from a
 * query's `.columns` is written as its name, a fragment as its own SQL, and any other value is bound
 * as a parameter.
 *
 * @preview A new release may change it.
 */
export function sql<const Vs extends readonly unknown[]>(strings: TemplateStringsArray, ...values: Vs): Fragment<NeedOf<Vs[number]>> {
  return { [FRAGMENT]: { strings: [...strings], values } };
}

/**
 * Keeps the rows the fragment holds true for: `.with(where(sql\`${columns.points} > ${7}\`))`.
 * Several are joined with `and`.
 *
 * @preview A new release may change it.
 */
export function where<F extends Fragment<any>>(fragment: F): Clause<FragmentNeed<F>> {
  return { [CLAUSE]: { stage: "where", fragment: fragment as Fragment, assemble } };
}

/**
 * Sorts the rows by the fragment: `.with(orderBy(sql\`${columns.published_at} desc nulls last\`))`.
 * Several sort in the order they are given.
 *
 * @preview A new release may change it.
 */
export function orderBy<F extends Fragment<any>>(fragment: F): Clause<FragmentNeed<F>> {
  return { [CLAUSE]: { stage: "order", fragment: fragment as Fragment, assemble } };
}

/**
 * Returns `n` rows at most.
 *
 * @preview A new release may change it.
 */
export function take(n: number): Clause {
  return { [CLAUSE]: { stage: "limit", n, assemble } };
}

/**
 * Leaves out the first `n` rows.
 *
 * @preview A new release may change it.
 */
export function skip(n: number): Clause {
  return { [CLAUSE]: { stage: "offset", n, assemble } };
}

/**
 * Counts the rows, after the query's filters: `.with(where(…), count())` returns one number.
 *
 * @preview A new release may change it.
 */
export function count(): Clause<unknown, "count"> {
  return { [CLAUSE]: { stage: "count", assemble } };
}

/** Whether a value is a clause: what `.with` tells a clause from a client by. */
export const isClause = (v: unknown): v is Clause => v !== null && typeof v === "object" && CLAUSE in v;

const isColumn = (v: unknown): v is Column => v !== null && typeof v === "object" && COLUMN in v;
const isFragment = (v: unknown): v is Fragment => v !== null && typeof v === "object" && FRAGMENT in v;

/** A query's `.columns`: each column of its rows, by name, for the `sql` tag. */
export function columnsOf(module: QueryModule): Record<string, Column> {
  const columns: Record<string, Column> = Object.create(null);
  for (const [name] of module.columns ?? []) columns[name] = { [COLUMN]: name };
  return Object.freeze(columns);
}

// What comes in order: a filter and a sort read the same rows whichever comes first, a page takes
// them sorted and filtered, and a count counts them.
const RANK: Record<Stage, number> = { where: 0, order: 0, limit: 1, offset: 1, count: 2 };
const NAME: Record<Stage, string> = { where: "A filter", order: "A sort", limit: "take()", offset: "skip()", count: "count()" };

// The query module of `module` with `clauses`: the clauses `module` already holds, from an earlier
// `.with`, and these after them, all in one query around the statement of the module they were
// first given to.
function assemble<D extends Dialect>(module: QueryModule<D>, given: readonly Clause[]): QueryModule<D> {
  const query = (module.composed?.base ?? module) as QueryModule<D>;
  const clauses = [...(module.composed?.clauses ?? []), ...given];
  const where = query.source ? `${query.source}: ` : "";
  // A query a clause can't go around is the code's error; a clause it can't take may be a request's.
  const refuse = (why: string): never => {
    throw new TypeError(`${where}${why}`);
  };
  const reject = (why: string): never => {
    throw new ParameterError(`${where}${why}`);
  };
  const dialect: Dialect = query.dialect;
  if (dialect === "clickhouse") refuse("A query takes clauses on Postgres, MySQL and SQLite: a ClickHouse statement names each parameter's type in its text.");
  // The rows the clauses filter are the statement's, so its cardinality is theirs.
  if (query.cardinality !== "many") refuse(`A query takes clauses where it returns a list of rows, and this statement returns ${query.cardinality === "none" ? "none" : "one row at most"}.`);
  // The engine says what about a query a query around it would undo, for a statement it read as a
  // query; a module without it holds another statement, or was built before reylo said.
  const outer = query.outer;
  if (outer === undefined) refuse("A query takes clauses where Reylo read its statement as a query, and this one is not, or its module was built by an earlier reylo: build it again with this version of reylo (reylo generate typescript writes the files it wrote). A query defined by hand passes outer: {} with defineQuery to say it is a query that ends with no order by or limit.");
  if (outer!.limit) refuse("A query takes take and skip where its statement doesn't page its rows itself, and this one ends with its own limit: leave the limit out of the file.");
  if (outer!.order) refuse("A query takes clauses where its statement doesn't sort its rows itself, and this one ends with its own order by, which a query around it need not keep: leave the order by out of the file.");
  if (outer!.lock) refuse("A query takes clauses where its statement locks no rows, and this one locks the rows it reads, every one before the clauses filter them.");
  if (outer!.writes) refuse("A query takes clauses where its statement only reads, and this one writes in its with, which a database takes only at the top of a statement.");
  if (query.value) refuse("A query takes clauses over its columns, and this statement returns one value per row, a column it gives no name: name it with `as`.");
  if (query.columns === undefined) refuse("A query takes clauses over its columns, and a query defined by hand without its columns names none.");
  // A query around the statement reads its columns by name, which a database refuses (MySQL) or
  // reads as ambiguous (Postgres) where two share one. MySQL and SQLite compare column names
  // without regard to case, SQLite its ASCII letters alone, and SQLite renames the second.
  const names = new Set<string>();
  const seen = new Map<string, string>();
  for (const [name] of query.columns!) {
    const folded = dialect === "postgres" ? name : dialect === "sqlite" ? name.replace(/[A-Z]/g, (c) => c.toLowerCase()) : name.toLowerCase();
    const first = seen.get(folded);
    if (first !== undefined) refuse(`A query takes clauses over its columns by name, and it returns two named "${first}"${first === name ? "" : ` and "${name}"`}: name one with \`as\`.`);
    seen.set(folded, name);
    names.add(name);
  }
  // The clauses go in the query's order, so one given after a later stage would go before it: a
  // filter or a sort after the page, or anything after the count.
  let last: Stage = "where";
  const once = new Set<Stage>();
  for (const c of clauses) {
    const stage = c[CLAUSE].stage;
    if (RANK[stage] < RANK[last]) reject(`${NAME[stage]} can't come after ${NAME[last]}: a query filters and sorts its rows, then pages them, then counts them, so give it before.`);
    if (stage !== "where" && stage !== "order") {
      if (once.has(stage)) reject(`A query takes one ${NAME[stage]}.`);
      once.add(stage);
    }
    if (RANK[stage] > RANK[last]) last = stage;
  }
  const counting = once.has("count");
  if (counting && (once.has("limit") || once.has("offset"))) reject("count() counts the rows a query's filters keep, and takes no take() or skip().");
  const base = compile(query);
  const quote = dialect === "mysql" ? (n: string) => `\`${n.replaceAll("`", "``")}\`` : (n: string) => `"${n.replaceAll('"', '""')}"`;
  // The statement up to its last token, where the engine found one followed by semicolons or
  // comments: a semicolon can't stand inside the parentheses around it, and SQLite reads a block
  // comment left open to the end of the text. Where it doesn't (a query defined by hand), a semicolon
  // that ends the text is one all the same: a string or a name can't end it, and one in a comment
  // ends nothing.
  const inner = outer!.end === undefined ? beforeSemicolons(base.text) : base.text.slice(0, outer!.end);
  // A count is a number on every driver: Postgres and MySQL count in a 64-bit integer, which their
  // drivers read as a bigint, so it is read as a double, exact far past any count of rows.
  const counted = dialect === "postgres" ? "count(*)::float8" : dialect === "mysql" ? "cast(count(*) as double)" : "count(*)";
  const opening = counting ? `select ${counted} as count from (\n` : "select * from (\n";
  let text = `${opening}${inner}\n) reylo_query`;
  const marks: (readonly [number, number])[] = base.marks?.map(([start, end]) => [start + opening.length, end + opening.length] as const) ?? [];
  const order = [...base.order];
  const fixed: Record<string, unknown> = Object.create(null);
  const inputs: Record<string, Inputs[string]> = { ...query.inputs };
  let next = base.order.length;
  // A value, bound under a name no other value of the statement's has, which an error about it
  // names: the SQL it writes is a stand-in, which the placeholder replaces once the text is whole, so
  // that each placeholder's mark is its own and never a `?` or a `$1` inside a column's name.
  const taken = new Set(base.order);
  const bind = (v: unknown, kind: Kind, name: string): string => {
    let bound = `with.${name}`;
    for (let n = 2; taken.has(bound); n++) bound = `with.${name}.${n}`;
    taken.add(bound);
    order.push(bound);
    fixed[bound] = v;
    inputs[bound] = { type: { kind: kind === "int" ? "integer" : "unknown", bits: 64 } as unknown as EngineType, kind, nullable: true };
    return STAND_IN;
  };
  // A fragment that may end in a line comment ends its line, so the comment takes in none of the
  // SQL written after it, its parent fragment's or the query's.
  const ended = (text: string) => (/--|#/.test(text) ? `${text}\n` : text);
  // A fragment's SQL: its text as written, a column as its name, a nested fragment as its own SQL,
  // and any other value bound. A value left undefined is the app's to leave out with its clause.
  const write = (fragment: Fragment, stage: string): string => {
    const { strings, values } = fragment[FRAGMENT];
    let out = strings[0] ?? "";
    values.forEach((v, i) => {
      if (isColumn(v)) {
        if (!names.has(v[COLUMN])) reject(`A ${stage} names the column "${v[COLUMN]}", which this query doesn't return: it returns ${[...names].map((n) => `"${n}"`).join(", ")}.`);
        out += `reylo_query.${quote(v[COLUMN])}`;
      } else if (isFragment(v)) out += ended(write(v, stage));
      else if (v === undefined) reject(`A ${stage} binds undefined at its value ${i + 1}: give the clause only where its value is defined.`);
      // A fragment's value has no SQL type of its own, and each driver writes a Date as one of its
      // own choosing (SQLite's as no value at all), so the app writes the text it means.
      else if (v instanceof Date) reject(`A ${stage} binds a Date at its value ${i + 1}, which a clause can't say the SQL type of: bind its text, as date.toISOString(), and cast it in the fragment where the database needs a type.`);
      else out += bind(v, "unknown", `${stage}.${i + 1}`);
      out += strings[i + 1] ?? "";
    });
    return out;
  };
  const own = (fragment: Fragment, stage: string) => ended(write(fragment, stage));
  const filters = clauses.filter((c) => c[CLAUSE].stage === "where").map((c) => `(${own(c[CLAUSE].fragment!, "filter")})`);
  if (filters.length) text += ` where ${filters.join(" and ")}`;
  // A sort leaves the count of the rows as it is, so a count takes none.
  const sorts = clauses.filter((c) => !counting && c[CLAUSE].stage === "order").map((c) => own(c[CLAUSE].fragment!, "sort"));
  if (sorts.length) text += ` order by ${sorts.join(", ")}`;
  const rows = (n: number | undefined, what: string): number => {
    if (typeof n !== "number" || !Number.isSafeInteger(n) || n < 0) reject(`${what} takes a whole number of rows, 0 or more; got ${typeof n === "string" ? JSON.stringify(n) : String(n)}.`);
    return n!;
  };
  // The page is bound, as a statement's own `limit :n` is, so that every page is one statement,
  // which a driver prepares once.
  const limit = clauses.find((c) => c[CLAUSE].stage === "limit");
  const offset = clauses.find((c) => c[CLAUSE].stage === "offset");
  if (limit) text += ` limit ${bind(rows(limit[CLAUSE].n, "take()"), "int", "take")}`;
  else if (offset && dialect !== "postgres") text += dialect === "mysql" ? " limit 18446744073709551615" : " limit -1";
  if (offset) text += ` offset ${bind(rows(offset[CLAUSE].n, "skip()"), "int", "skip")}`;
  // Each stand-in as the dialect's placeholder, its mark at its place in the text, which a driver
  // that takes the statement in pieces or writes values into it reads.
  const head = opening.length + inner.length;
  let written = text.slice(0, head);
  for (const [i, piece] of text.slice(head).split(STAND_IN).entries()) {
    if (i > 0) {
      const placeholder = dialect === "postgres" ? `$${++next}` : "?";
      marks.push([written.length, written.length + placeholder.length]);
      written += placeholder;
    }
    written += piece;
  }
  text = written;
  // A statement with no parameters needs no marks of its own for the clauses' to hold.
  const composed: QueryModule<D> = { ...query, text, order, marks: base.marks === undefined && base.order.length ? undefined : marks, inputs, fixed, valueChecks: { ...allValueChecks, ...query.valueChecks }, ordered: false, composed: { base: query, clauses } };
  if (!counting) return composed;
  // A count is one row of one number: none of the statement's columns, or what reads them.
  return { ...composed, columns: [["count", dialect === "sqlite" ? "int" : "float"]], row: undefined, codecs: undefined, nonFinite: undefined, key: undefined, value: true, cardinality: "one" };
}

/** The text before the semicolons and whitespace that end it, read back from its end once; the text itself where none of them is a semicolon. */
function beforeSemicolons(text: string): string {
  let cut = text.length;
  for (let at = text.length; at > 0; at--) {
    const c = text.charCodeAt(at - 1);
    if (c === 59) cut = at - 1;
    else if (c !== 32 && (c < 9 || c > 13)) break;
  }
  return text.slice(0, cut);
}

// What a bound value's SQL is until the text is whole: a character no statement's text holds.
const STAND_IN = "\u0000";

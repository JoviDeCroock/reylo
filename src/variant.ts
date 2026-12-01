// A variant of a query: the file's statement as written, inside a query of Reylo's that filters,
// sorts and pages the rows it returns. The statement itself is never rewritten: Reylo writes only
// what goes around it, from the column names the analysis found and an operator each, and binds
// every value as a parameter. A filter only removes rows, so the file's types hold for every
// variant. It takes a query that returns any number of rows, and keeps that cardinality.
//
// The shape is Prisma's: `where` keys each column to a value it equals (null for `is null`) or to
// an object of operators, with `AND`, `OR` and `NOT`; `orderBy` keys a column to `asc` or `desc`, or
// is a list of those; `take` and `skip` page the rows. A key whose value is `undefined` is left out,
// so an optional filter is the value as the caller holds it.
import { compile, type Dialect, type Inputs, type QueryModule } from "./execute.ts";
import { ParameterError, type Kind } from "./values.ts";
import { allValueChecks } from "./value-checks.ts";
import type { EngineType } from "./engine-type.ts";

/** A value a column can be filtered by: a scalar, as `.run()` returns it. */
type Scalar = string | number | bigint | boolean | Uint8Array;

/** The columns of a row that hold a scalar, which a variant filters and sorts by. */
type ScalarKeys<Row> = { [K in keyof Row]-?: NonNullable<Row[K]> extends Scalar ? K : never }[keyof Row];

/** The operators of a column of type `T`, as Prisma names them. A key left `undefined` is no filter. */
export type VariantOperators<T> = {
  equals?: T | (null extends T ? null : never) | undefined;
  not?: T | (null extends T ? null : never) | VariantOperators<T> | undefined;
  in?: readonly NonNullable<T>[] | undefined;
  notIn?: readonly NonNullable<T>[] | undefined;
} & (NonNullable<T> extends string | number | bigint ? { lt?: NonNullable<T> | undefined; lte?: NonNullable<T> | undefined; gt?: NonNullable<T> | undefined; gte?: NonNullable<T> | undefined } : {}) &
  (NonNullable<T> extends string ? { contains?: string | undefined; startsWith?: string | undefined; endsWith?: string | undefined } : {});

/** A filter on a query's rows: each key a column, `AND`, `OR` or `NOT`. A key left `undefined` is no filter. */
export type VariantWhere<Row> = { [K in ScalarKeys<Row>]?: Row[K] | VariantOperators<Row[K]> | undefined } & {
  AND?: VariantWhere<Row> | readonly VariantWhere<Row>[] | undefined;
  OR?: readonly VariantWhere<Row>[] | undefined;
  NOT?: VariantWhere<Row> | readonly VariantWhere<Row>[] | undefined;
};

/** How a variant sorts its rows by one column; a list of them sorts by each in turn. */
export type VariantOrderBy<Row> = { [K in ScalarKeys<Row>]?: "asc" | "desc" | undefined };

/** Which rows a count counts. */
export type CountOptions<Row> = { where?: VariantWhere<Row> | undefined };

/** What a variant does to the rows its query returns. */
export type VariantOptions<Row> = {
  where?: VariantWhere<Row> | undefined;
  orderBy?: VariantOrderBy<Row> | readonly VariantOrderBy<Row>[] | undefined;
  take?: number | undefined;
  skip?: number | undefined;
};

// The kinds whose values `.run()` gives as one string, number, bigint, boolean or Uint8Array, as
// the options' types admit: a filter binds one as a parameter of the column's own kind does, and a
// sort names its column. A kind one of several kinds' values may be (SQLite's `int|float|text`)
// counts where each does. A JSON document, an array, a set and Postgres's rarer types are objects.
const SCALARS = new Set(["bool", "int", "int8", "float", "decimal", "text", "uuid", "enum", "money", "date", "time", "timetz", "timestamp", "timestamptz", "interval", "bytes"]);
const scalar = (kind: Kind) => kind.split("|").every((k) => SCALARS.has(k));
const OPTIONS = new Set(["where", "orderBy", "take", "skip"]);
const COUNT_OPTIONS = new Set(["where"]);

// The engine type a filter's value binds as, which the run time's checks read: only whether it is a
// float or a decimal (a NaN or an infinity) and whether it is JSON.
function bindingType(kind: Kind): EngineType {
  if (kind === "float") return { kind: "float", bits: 64, nan: true, infinity: true } as unknown as EngineType;
  if (kind === "decimal") return { kind: "decimal", nan: true, infinity: true } as unknown as EngineType;
  if (kind === "int" || kind === "int8") return { kind: "integer", bits: kind === "int8" ? 64 : 32 } as unknown as EngineType;
  if (kind === "bool") return { kind: "boolean" } as unknown as EngineType;
  return { kind: "text" } as unknown as EngineType;
}

/** The module of `query`'s variant: its statement, the values it binds beside the caller's, and their kinds. */
export function variantModule<D extends Dialect>(query: QueryModule<D>, options: VariantOptions<Record<string, unknown>>): QueryModule<D> {
  return around(query, options, "rows");
}

/** The module of the count of `query`'s rows that `options.where` keeps: one row of one number. */
export function countModule<D extends Dialect>(query: QueryModule<D>, options: CountOptions<Record<string, unknown>>): QueryModule<D> {
  return around(query, options, "count");
}

// A variant and a count write the same query around the statement, and refuse the same queries:
// the count takes its where alone, and counts the rows it keeps.
function around<D extends Dialect>(query: QueryModule<D>, given: VariantOptions<Record<string, unknown>>, mode: "rows" | "count"): QueryModule<D> {
  const where = query.source ? `${query.source}: ` : "";
  const say = (why: string) => (mode === "count" ? why.replace(/^A variant\b/, "A count") : why);
  // A query a variant can't wrap is the code's error; an option it can't take may be a request's.
  const refuse = (why: string): never => {
    throw new TypeError(`${where}${say(why)}`);
  };
  const reject = (why: string): never => {
    throw new ParameterError(`${where}${say(why)}`);
  };
  const dialect: Dialect = query.dialect;
  if (dialect === "clickhouse") refuse("A variant runs on Postgres, MySQL and SQLite: a ClickHouse statement names each parameter's type in its text.");
  // A variant returns rows as its query does, so its cardinality is its query's.
  if (query.cardinality !== "many") refuse(`A variant filters, sorts and pages a list of rows, and this statement returns ${query.cardinality === "none" ? "none" : "one row at most"}.`);
  // The engine says what about a query a query around it would undo, for a statement it read as a
  // query; a module without it holds another statement, or was built before reylo said.
  const outer = query.outer;
  if (outer === undefined) refuse("A variant takes a query, and this statement is not one Reylo read as a query, or its module was built by an earlier reylo: build it again with this version of reylo (reylo generate typescript writes the files it wrote). A query defined by hand passes outer: {} with defineQuery to say it is a query that ends with no order by or limit.");
  // A variant of a variant filters after the first one's order and page, which a query around it
  // need not keep.
  if (query.fixed !== undefined && (outer!.order || outer!.limit)) refuse("This query is a variant that sorts or pages its rows: give its where, orderBy, take and skip in one variant.");
  if (outer!.limit) refuse("A variant pages the rows itself, with take and skip, and this statement ends with its own limit: leave the limit out of the file.");
  if (outer!.order) refuse("A variant sorts the rows itself, with orderBy, and this statement ends with its own order by, which a query around it need not keep: leave the order by out of the file.");
  if (outer!.lock) refuse("A variant filters and pages the rows a statement returns, and this statement locks the rows it reads, every one before the variant filters them.");
  if (outer!.writes) refuse("A variant filters the rows a query returns, and this statement writes in its with, which a database takes only at the top of a statement.");
  if (query.value) refuse("A variant filters rows by their columns, and this statement returns one value per row, a column it gives no name: name it with `as`.");
  if (query.columns === undefined) refuse("A variant filters rows by their columns, and a query defined by hand without its columns names none.");
  // A query around the statement reads its columns by name, which a database refuses (MySQL) or
  // reads as ambiguous (Postgres) where two share one.
  // MySQL and SQLite compare column names without regard to case, and SQLite renames the second.
  const kinds = new Map<string, Kind>();
  const seen = new Map<string, string>();
  for (const [name, kind] of query.columns!) {
    const folded = dialect === "postgres" ? name : dialect === "sqlite" ? name.replace(/[A-Z]/g, (c) => c.toLowerCase()) : name.toLowerCase();
    const first = seen.get(folded);
    if (first !== undefined) refuse(`A variant reads the statement's columns by name, and it returns two named "${first}"${first === name ? "" : ` and "${name}"`}: name one with \`as\`.`);
    seen.set(folded, name);
    kinds.set(name, kind);
  }
  for (const key of Object.keys(given)) if (!(mode === "rows" ? OPTIONS : COUNT_OPTIONS).has(key)) reject(`A variant takes ${mode === "rows" ? "where, orderBy, take and skip" : "where"}, and no option "${key}".`);
  // A count reads its where and nothing else, whatever else the object holds or inherits, once every check has passed.
  const options: VariantOptions<Record<string, unknown>> = mode === "rows" ? given : { where: given.where };
  const base = compile(query);
  const quote = dialect === "mysql" ? (n: string) => `\`${n.replaceAll("`", "``")}\`` : (n: string) => `"${n.replaceAll('"', '""')}"`;
  // The statement up to its last token, where the engine found one followed by semicolons or
  // comments: a semicolon can't stand inside the parentheses around it, and SQLite reads a block
  // comment left open to the end of the text.
  // Where it doesn't (a query defined by hand), a semicolon that ends the text is one all the same:
  // a string or a name can't end it, and one in a comment ends nothing.
  const inner = outer!.end === undefined ? beforeSemicolons(base.text) : base.text.slice(0, outer!.end);
  // A count is a number on every driver: Postgres and MySQL count in a 64-bit integer, which their
  // drivers read as a bigint, so it is read as a double, exact far past any count of rows.
  const counted = dialect === "postgres" ? "count(*)::float8" : dialect === "mysql" ? "cast(count(*) as double)" : "count(*)";
  const opening = mode === "rows" ? "select * from (\n" : `select ${counted} as count from (\n`;
  let text = `${opening}${inner}\n) reylo_variant`;
  const marks: (readonly [number, number])[] = base.marks?.map(([start, end]) => [start + opening.length, end + opening.length] as const) ?? [];
  const order = [...base.order];
  const fixed: Record<string, unknown> = Object.assign(Object.create(null) as Record<string, unknown>, query.fixed);
  const inputs: Record<string, Inputs[string]> = { ...query.inputs };
  let next = base.order.length;
  // A value of a column, bound under a name no other value of the statement's has, which an error
  // about the value names: the SQL it writes is a stand-in, which the placeholder replaces once the
  // text is whole, so that each placeholder's mark is its own and never a `?` or a `$1` inside a
  // column's name.
  const taken = new Set(base.order);
  const bind = (v: unknown, kind: Kind, name: string): string => {
    let bound = `variant.${name}`;
    for (let n = 2; taken.has(bound); n++) bound = `variant.${name}.${n}`;
    taken.add(bound);
    order.push(bound);
    fixed[bound] = v;
    inputs[bound] = { type: bindingType(kind), kind, nullable: true };
    return STAND_IN;
  };
  const column = (name: string, filtered: boolean): { sql: string; kind: Kind } => {
    const kind = kinds.get(name);
    if (kind === undefined) reject(`A variant filters and sorts by the columns the statement returns, and it returns no column "${name}": it returns ${[...kinds.keys()].map((k) => `"${k}"`).join(", ")}. Select the column in the statement to filter or sort by it.`);
    if (!scalar(kind!)) reject(`A variant filters and sorts by columns that hold one value, and "${name}" holds ${kind!.endsWith("[]") ? "an array" : kind === "json" ? "JSON" : "a value of many parts"}.`);
    if (filtered && query.codecs !== undefined && Object.hasOwn(query.codecs, name)) reject(`A variant sorts by "${name}", and doesn't yet filter by it, since its values take another type.`);
    if (filtered && kind === "money") reject(`A variant sorts by "${name}", and doesn't yet filter by it, since a money's text reads by the session's locale.`);
    return { sql: `reylo_variant.${quote(name)}`, kind: kind! };
  };
  const like = (v: unknown, name: string, op: string, before: string, after: string): string => {
    if (typeof v !== "string") reject(`The filter ${op} on "${name}" takes a string; got ${describe(v)}.`);
    const { sql, kind } = column(name, true);
    if (!kind.split("|").includes("text") && kind !== "uuid" && kind !== "enum") reject(`The filter ${op} matches text, and "${name}" holds ${kind === "bool" ? "booleans" : kind === "bytes" ? "bytes" : "numbers or times"}.`);
    // A column matches by its own type's LIKE, as a citext matches without regard to case; Postgres
    // has none for a uuid, which matches as its text. `!` escapes, since a backslash in a string
    // literal is itself an escape on MySQL.
    const escaped = (v as string).replace(/[!%_]/g, (c) => `!${c}`);
    return `${dialect === "postgres" && kind === "uuid" ? `cast(${sql} as text)` : sql} like ${bind(before + escaped + after, "text", name)} escape '!'`;
  };
  const list = (values: unknown, name: string, op: "in" | "notIn"): string => {
    if (!Array.isArray(values)) reject(`The filter ${op} on "${name}" takes an array; got ${describe(values)}.`);
    const { sql, kind } = column(name, true);
    const items = (values as unknown[]).filter((v) => v !== undefined);
    if (items.some((v) => v === null)) reject(`The filter ${op} on "${name}" holds a null, which matches no row: filter by null with equals.`);
    if (!items.length) return op === "in" ? "1 = 0" : "1 = 1";
    return `${sql} ${op === "in" ? "in" : "not in"} (${items.map((v) => bind(v, kind, name)).join(", ")})`;
  };
  const operators = (name: string, ops: Record<string, unknown>): string[] => {
    const out: string[] = [];
    for (const [op, v] of Object.entries(ops)) {
      if (v === undefined) continue;
      switch (op) {
        case "equals":
        case "not": {
          // `is null` and `is not null` bind nothing, so they take any column a sort takes.
          const { sql, kind } = column(name, v !== null && !isOperators(v));
          if (op === "equals") out.push(v === null ? `${sql} is null` : `${sql} = ${bind(v, kind, name)}`);
          else if (v === null) out.push(`${sql} is not null`);
          else if (isOperators(v)) out.push(...negated(operators(name, v as Record<string, unknown>)));
          else out.push(`${sql} <> ${bind(v, kind, name)}`);
          break;
        }
        case "in":
        case "notIn":
          out.push(list(v, name, op));
          break;
        case "lt":
        case "lte":
        case "gt":
        case "gte": {
          if (v === null) reject(`The filter ${op} on "${name}" takes a value, and null matches no row.`);
          const { sql, kind } = column(name, true);
          out.push(`${sql} ${{ lt: "<", lte: "<=", gt: ">", gte: ">=" }[op]} ${bind(v, kind, name)}`);
          break;
        }
        case "contains":
          out.push(like(v, name, op, "%", "%"));
          break;
        case "startsWith":
          out.push(like(v, name, op, "", "%"));
          break;
        case "endsWith":
          out.push(like(v, name, op, "%", ""));
          break;
        default:
          reject(`A variant has no filter "${op}" (on "${name}"): it takes equals, not, in, notIn, lt, lte, gt, gte, contains, startsWith and endsWith.`);
      }
    }
    return out;
  };
  const and = (terms: string[]): string => (terms.length ? terms.map((t) => `(${t})`).join(" and ") : "1 = 1");
  // A NOT of no filter, its keys all undefined, is no filter, as a key left undefined is.
  const negated = (terms: string[]): string[] => (terms.length ? [`not (${and(terms)})`] : []);
  const conditions = (w: unknown): string[] => {
    if (!isOperators(w)) reject(`A variant's where is an object of filters; got ${describe(w)}.`);
    const out: string[] = [];
    for (const [key, v] of Object.entries(w as Record<string, unknown>)) {
      if (v === undefined) continue;
      if (key === "AND") out.push(...(Array.isArray(v) ? v : [v]).flatMap((x) => conditions(x)));
      else if (key === "OR") {
        if (!Array.isArray(v)) reject(`OR takes an array of filters; got ${describe(v)}.`);
        // OR of no arms matches no row; an arm whose keys are all undefined is no filter, and is left
        // out, so an OR of only such arms is no filter either.
        const arms = (v as unknown[]).map((x) => conditions(x)).filter((terms) => terms.length);
        if (!(v as unknown[]).length) out.push("1 = 0");
        else if (arms.length) out.push(arms.map((terms) => `(${and(terms)})`).join(" or "));
      } else if (key === "NOT") out.push(...(Array.isArray(v) ? v : [v]).flatMap((x) => negated(conditions(x))));
      else if (v === null) out.push(`${column(key, false).sql} is null`);
      else if (isOperators(v)) out.push(...operators(key, v as Record<string, unknown>));
      else {
        const { sql, kind } = column(key, true);
        out.push(`${sql} = ${bind(v, kind, key)}`);
      }
    }
    return out;
  };
  const terms = options.where === undefined ? [] : conditions(options.where);
  if (terms.length) text += ` where ${and(terms)}`;
  // One column a sort object, as Prisma takes it: the order of an object's keys is not one to
  // sort by, since JavaScript puts a key that is a whole number first.
  const sorts = (Array.isArray(options.orderBy) ? options.orderBy : options.orderBy === undefined ? [] : [options.orderBy]).flatMap((o: unknown) => {
    if (!isOperators(o)) reject(`orderBy is an object of one column, or a list of them; got ${describe(o)}.`);
    const given = Object.entries(o as Record<string, unknown>).filter(([, d]) => d !== undefined);
    if (given.length > 1) reject(`orderBy sorts by one column per object, since the order of an object's keys is not one to sort by: write [${given.map(([n, d]) => `{ ${JSON.stringify(n)}: ${JSON.stringify(d)} }`).join(", ")}].`);
    return given.map(([name, d]) => {
      if (d !== "asc" && d !== "desc") reject(`orderBy sorts "${name}" by "asc" or "desc"; got ${describe(d)}.`);
      return `${column(name, false).sql} ${d}`;
    });
  });
  if (sorts.length) text += ` order by ${sorts.join(", ")}`;
  const count = (n: unknown, what: string): number => {
    if (typeof n !== "number" || !Number.isSafeInteger(n) || n < 0) reject(`${what} takes a whole number of rows, 0 or more; got ${describe(n)}.`);
    return n as number;
  };
  // The page is bound, as a statement's own `limit :n` is, so that every page of a variant is one
  // statement, which a driver prepares once.
  if (options.take !== undefined) text += ` limit ${bind(count(options.take, "take"), "int", "take")}`;
  else if (options.skip !== undefined && dialect !== "postgres") text += dialect === "mysql" ? " limit 18446744073709551615" : " limit -1";
  if (options.skip !== undefined) text += ` offset ${bind(count(options.skip, "skip"), "int", "skip")}`;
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
  // What a variant of this one would undo: its own order and page.
  // A statement with no parameters needs no marks of its own for the variant's to hold.
  const variant: QueryModule<D> = { ...query, text, order, marks: base.marks === undefined && base.order.length ? undefined : marks, inputs, fixed, valueChecks: { ...allValueChecks, ...query.valueChecks }, ordered: false, outer: { ...(sorts.length ? { order: true as const } : {}), ...(options.take !== undefined || options.skip !== undefined ? { limit: true as const } : {}) } };
  if (mode === "rows") return variant;
  // A count is one row of one number: none of the statement's columns, or what reads them.
  return { ...variant, columns: [["count", dialect === "sqlite" ? "int" : "float"]], row: undefined, codecs: undefined, nonFinite: undefined, key: undefined, value: true, cardinality: "one", outer: { limit: true } };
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

const describe = (v: unknown): string => (typeof v === "string" ? JSON.stringify(v) : v === null || typeof v !== "object" ? String(v) : Array.isArray(v) ? "an array" : "an object");

const isOperators = (v: unknown): boolean => v !== null && typeof v === "object" && !(v instanceof Date) && !(v instanceof Uint8Array) && !Array.isArray(v);

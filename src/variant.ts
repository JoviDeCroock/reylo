// A variant of a query: the file's statement as written, inside a query of Reylo's that filters,
// sorts and pages the rows it returns. The statement itself is never rewritten: Reylo writes only
// what goes around it, from the column names the analysis found and an operator each, and binds
// every value as a parameter. A filter only removes rows, so the file's types hold for every
// variant; a query that returns one row may then return none.
//
// The shape is Prisma's: `where` keys each column to a value it equals (null for `is null`) or to
// an object of operators, with `AND`, `OR` and `NOT`; `orderBy` keys a column to `asc` or `desc`, or
// is a list of those; `take` and `skip` page the rows. A key whose value is `undefined` is left out,
// so an optional filter is the value as the caller holds it.
import { compile, type Dialect, type Inputs, type QueryModule } from "./execute.ts";
import type { Kind } from "./values.ts";
import type { EngineType } from "./engine-type.ts";

/** A value a column can be filtered by: a scalar, as `.run()` returns it. */
type Scalar = string | number | bigint | boolean | Date | Uint8Array;

/** The columns of a row that hold a scalar, which a variant filters and sorts by. */
type ScalarKeys<Row> = { [K in keyof Row]-?: NonNullable<Row[K]> extends Scalar ? K : never }[keyof Row];

/** The operators of a column of type `T`, as Prisma names them. A key left `undefined` is no filter. */
export type VariantOperators<T> = {
  equals?: T | (null extends T ? null : never) | undefined;
  not?: T | (null extends T ? null : never) | VariantOperators<T> | undefined;
  in?: readonly NonNullable<T>[] | undefined;
  notIn?: readonly NonNullable<T>[] | undefined;
} & (NonNullable<T> extends string | number | bigint | Date ? { lt?: NonNullable<T> | undefined; lte?: NonNullable<T> | undefined; gt?: NonNullable<T> | undefined; gte?: NonNullable<T> | undefined } : {}) &
  (NonNullable<T> extends string ? { contains?: string | undefined; startsWith?: string | undefined; endsWith?: string | undefined } : {});

/** A filter on a query's rows: each key a column, `AND`, `OR` or `NOT`. A key left `undefined` is no filter. */
export type VariantWhere<Row> = { [K in ScalarKeys<Row>]?: Row[K] | VariantOperators<Row[K]> | undefined } & {
  AND?: VariantWhere<Row> | readonly VariantWhere<Row>[] | undefined;
  OR?: readonly VariantWhere<Row>[] | undefined;
  NOT?: VariantWhere<Row> | readonly VariantWhere<Row>[] | undefined;
};

/** How a variant sorts its rows: each key a column, in the order the keys are written. */
export type VariantOrderBy<Row> = { [K in ScalarKeys<Row>]?: "asc" | "desc" | undefined };

/** What a variant does to the rows its query returns. */
export type VariantOptions<Row> = {
  where?: VariantWhere<Row> | undefined;
  orderBy?: VariantOrderBy<Row> | readonly VariantOrderBy<Row>[] | undefined;
  take?: number | undefined;
  skip?: number | undefined;
};

// The kinds a filter takes a value of, which bind as a parameter of the column's own kind does.
// A JSON document, an array and Postgres's rarer types hold no value one operator compares.
const FILTERED = new Set(["bool", "int", "int8", "float", "decimal", "text", "uuid", "date", "time", "timetz", "timestamp", "timestamptz", "interval", "bytes"]);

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
  const where = query.source ? `${query.source}: ` : "";
  const refuse = (why: string): never => {
    throw new TypeError(`${where}${why}`);
  };
  const dialect: Dialect = query.dialect;
  if (dialect === "clickhouse") refuse("A variant runs on Postgres, MySQL and SQLite: a ClickHouse statement names each parameter's type in its text.");
  if (query.cardinality === "none") refuse("A variant filters the rows a statement returns, and this statement returns none.");
  if (query.value) refuse("A variant filters rows by their columns, and this statement returns one value per row, a column it gives no name: name it with `as`.");
  if (query.structured?.length) refuse("A variant filters the rows a statement returns, and this statement writes rows.");
  if (query.columns === undefined) refuse("A variant filters rows by their columns, and a query defined by hand without its columns names none.");
  const kinds = new Map(query.columns!.map(([name, kind]) => [name, kind]));
  const base = compile(query);
  const quote = dialect === "mysql" ? (n: string) => `\`${n.replaceAll("`", "``")}\`` : (n: string) => `"${n.replaceAll('"', '""')}"`;
  // A statement may end with a semicolon or a line comment, which the parenthesis around it must
  // come after.
  const inner = base.text.replace(/;\s*$/, "");
  let text = "select * from (\n";
  const marks: (readonly [number, number])[] = base.marks?.map(([start, end]) => [start + text.length, end + text.length] as const) ?? [];
  text += `${inner}\n) reylo_variant`;
  const order = [...base.order];
  const fixed: Record<string, unknown> = { ...query.fixed };
  const inputs: Record<string, Inputs[string]> = { ...query.inputs };
  let next = base.order.length;
  // A value of the column `column`, bound at a placeholder of the dialect's own: the SQL it writes.
  const bind = (v: unknown, kind: Kind): string => {
    const name = `\u0000variant ${order.length}`;
    order.push(name);
    fixed[name] = v;
    inputs[name] = { type: bindingType(kind), kind, nullable: true };
    return dialect === "postgres" ? `$${++next}` : "?";
  };
  const column = (name: string): { sql: string; kind: Kind } => {
    const kind = kinds.get(name);
    if (kind === undefined) refuse(`A variant filters and sorts by the columns the statement returns, and it returns no column "${name}": it returns ${[...kinds.keys()].map((k) => `"${k}"`).join(", ")}. Select the column in the statement to filter by it.`);
    if (!FILTERED.has(kind!)) refuse(`A variant filters by scalar columns, and "${name}" holds a ${kind}.`);
    if (query.codecs?.[name] !== undefined) refuse(`A variant does not yet filter by "${name}", a column js.codecs gives another type.`);
    return { sql: `reylo_variant.${quote(name)}`, kind: kind! };
  };
  const like = (v: unknown, name: string, op: string, before: string, after: string, kind: Kind): string => {
    if (typeof v !== "string") refuse(`The filter ${op} on "${name}" takes a string; got ${typeof v}.`);
    if (kind !== "text" && kind !== "uuid") refuse(`The filter ${op} matches text, and "${name}" holds a ${kind}.`);
    // `!` escapes, since a backslash in a string literal is itself an escape on MySQL.
    const escaped = (v as string).replace(/[!%_]/g, (c) => `!${c}`);
    return `${column(name).sql} like ${bind(before + escaped + after, "text")} escape '!'`;
  };
  const list = (values: unknown, name: string, op: "in" | "notIn"): string => {
    if (!Array.isArray(values)) refuse(`The filter ${op} on "${name}" takes an array.`);
    const { sql, kind } = column(name);
    const items = (values as unknown[]).filter((v) => v !== undefined);
    if (items.some((v) => v === null)) refuse(`The filter ${op} on "${name}" holds a null, which matches no row: filter by null with equals.`);
    if (!items.length) return op === "in" ? "1 = 0" : "1 = 1";
    return `${sql} ${op === "in" ? "in" : "not in"} (${items.map((v) => bind(v, kind)).join(", ")})`;
  };
  const operators = (name: string, ops: Record<string, unknown>): string[] => {
    const { sql, kind } = column(name);
    const out: string[] = [];
    for (const [op, v] of Object.entries(ops)) {
      if (v === undefined) continue;
      switch (op) {
        case "equals":
          out.push(v === null ? `${sql} is null` : `${sql} = ${bind(v, kind)}`);
          break;
        case "not":
          if (v === null) out.push(`${sql} is not null`);
          else if (isOperators(v)) out.push(`not (${and(operators(name, v as Record<string, unknown>))})`);
          else out.push(`${sql} <> ${bind(v, kind)}`);
          break;
        case "in":
        case "notIn":
          out.push(list(v, name, op));
          break;
        case "lt":
        case "lte":
        case "gt":
        case "gte":
          if (v === null) refuse(`The filter ${op} on "${name}" takes a value, and null matches no row.`);
          out.push(`${sql} ${{ lt: "<", lte: "<=", gt: ">", gte: ">=" }[op]} ${bind(v, kind)}`);
          break;
        case "contains":
          out.push(like(v, name, op, "%", "%", kind));
          break;
        case "startsWith":
          out.push(like(v, name, op, "", "%", kind));
          break;
        case "endsWith":
          out.push(like(v, name, op, "%", "", kind));
          break;
        default:
          refuse(`A variant has no filter "${op}" (on "${name}"): it takes equals, not, in, notIn, lt, lte, gt, gte, contains, startsWith and endsWith.`);
      }
    }
    return out;
  };
  const and = (terms: string[]): string => (terms.length ? terms.map((t) => `(${t})`).join(" and ") : "1 = 1");
  const conditions = (w: Record<string, unknown>): string[] => {
    const out: string[] = [];
    for (const [key, v] of Object.entries(w)) {
      if (v === undefined) continue;
      if (key === "AND") out.push(...(Array.isArray(v) ? v : [v]).flatMap((x) => conditions(x)));
      else if (key === "OR") {
        if (!Array.isArray(v)) refuse("OR takes an array of filters.");
        out.push((v as Record<string, unknown>[]).length ? (v as Record<string, unknown>[]).map((x) => `(${and(conditions(x))})`).join(" or ") : "1 = 0");
      } else if (key === "NOT") out.push(...(Array.isArray(v) ? v : [v]).map((x) => `not (${and(conditions(x))})`));
      else if (v === null) out.push(`${column(key).sql} is null`);
      else if (isOperators(v)) out.push(...operators(key, v as Record<string, unknown>));
      else out.push(`${column(key).sql} = ${bind(v, column(key).kind)}`);
    }
    return out;
  };
  const terms = options.where === undefined ? [] : conditions(options.where as Record<string, unknown>);
  if (terms.length) text += ` where ${and(terms)}`;
  const sorts = (Array.isArray(options.orderBy) ? options.orderBy : options.orderBy === undefined ? [] : [options.orderBy]).flatMap((o: Record<string, unknown>) =>
    Object.entries(o)
      .filter(([, d]) => d !== undefined)
      .map(([name, d]) => {
        if (d !== "asc" && d !== "desc") refuse(`orderBy sorts "${name}" by "asc" or "desc"; got ${JSON.stringify(d)}.`);
        return `${column(name).sql} ${d}`;
      }),
  );
  if (sorts.length) text += ` order by ${sorts.join(", ")}`;
  const count = (n: unknown, what: string): number => {
    if (typeof n !== "number" || !Number.isSafeInteger(n) || n < 0) refuse(`${what} takes a whole number of rows, 0 or more; got ${String(n)}.`);
    return n as number;
  };
  if (options.take !== undefined) text += ` limit ${bind(count(options.take, "take"), "int8")}`;
  else if (options.skip !== undefined && dialect !== "postgres") text += dialect === "mysql" ? " limit 18446744073709551615" : " limit -1";
  if (options.skip !== undefined) text += ` offset ${bind(count(options.skip, "skip"), "int8")}`;
  // Each placeholder Reylo wrote, at its place in the text, which a driver that takes the statement
  // in pieces or writes values into it reads.
  if (base.marks !== undefined) {
    const placeholder = dialect === "postgres" ? /\$(\d+)/g : /\?/g;
    const after = base.text.length + "select * from (\n".length;
    for (const m of text.slice(after).matchAll(placeholder)) if (dialect !== "postgres" || Number(m[1]) > base.order.length) marks.push([after + m.index!, after + m.index! + m[0].length]);
  }
  const cardinality = query.cardinality === "many" || query.cardinality === undefined ? "many" : "maybeOne";
  return { ...query, sql: text, text, order, marks: base.marks === undefined ? undefined : marks, inputs, fixed, cardinality, ordered: false };
}

const isOperators = (v: unknown): boolean => v !== null && typeof v === "object" && !(v instanceof Date) && !(v instanceof Uint8Array) && !Array.isArray(v);

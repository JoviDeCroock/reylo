// A statement's descriptor in Reylo Type Defs (spec/index.ts, `StatementDescriptor`) from the
// engine's analysis of it: what `analyze` returns (src/analyze-api.ts), and what the docs' playground
// shows as JSON (site/lib/live/analyze.ts). Free of Node, since the playground runs it in the reader's tab.
import type { StatementDescriptor } from "../spec/index.ts";
import type { Analysis } from "./engine-core.ts";
import type { Dialect as Database } from "./project.ts";

/** The format a descriptor is written in, as the URL of its JSON Schema (spec/typedefs.schema.json), which the type holds to the spec's. */
export const SCHEMA: StatementDescriptor["$schema"] = "https://reylo.dev/typedefs/preview.json";

/**
 * The engine's analysis as the format writes it: the format's fields alone, a diagnostic's place
 * in UTF-16 units of the statement as written, and the database's own code (`Analysis::descriptor`
 * in engine/core/src/api.rs, which `reylo analyze` prints).
 */
export function descriptor(sql: string, dialect: Database, version: string, a: Analysis, untyped: Analysis["diagnostics"] = []): StatementDescriptor {
  return {
    $schema: SCHEMA,
    dialect: { name: dialect, version },
    sql: a.rewritten.sql,
    ...(a.kind !== undefined && { kind: a.kind }),
    ...(a.comment !== undefined && { comment: a.comment }),
    params: a.params.map((p) => ({ name: p.name, type: p.type, ...(p.nullable && { nullable: true }), ...(p.optional && { optional: true }), ...(p.comment !== undefined && { comment: p.comment }) })),
    // A table's keys and order, only where it can hold more than one row.
    result: {
      kind: "table",
      cardinality: a.cardinality,
      columns: a.columns.map((c) => ({ name: c.name, type: c.type, ...(c.nullable && { nullable: true }), ...(c.comment !== undefined && { comment: c.comment }) })),
      ...(a.cardinality === "many" && a.unique?.length && { unique: a.unique }),
      ...(a.cardinality === "many" && a.order?.length && { order: a.order }),
    },
    ...(a.capabilities !== undefined && { capabilities: a.capabilities }),
    diagnostics: [...a.diagnostics, ...untyped].map((d) => {
      const start = utf16(sql, d.start);
      return { message: d.message, start, end: Math.max(utf16(sql, d.start + d.length), start), ...(d.server_code !== undefined && { code: d.server_code }) };
    }),
  };
}


/** The UTF-16 offset of the UTF-8 byte offset `byte` of `text`: a byte inside a character counts from the character's start, and one past the end at the end (`utf16_offset` in engine/core/src/api.rs). */
function utf16(text: string, byte: number): number {
  let bytes = 0;
  let units = 0;
  for (const ch of text) {
    const cp = ch.codePointAt(0)!;
    bytes += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    if (bytes > byte) return units;
    units += ch.length;
  }
  return units;
}

// What the content mapper maps inside a `.sql` file's module, so that TypeScript answers for the
// statement's output columns in the `.sql` file itself: each key of the row, in the exported `Row`
// and in the query's type alike (two declarations of one row), is mapped onto where the statement
// writes its column's name, as the engine reads it off the statement's syntax tree in every dialect
// (engine/core/src/reading.rs, `places`). Nothing here reads the statement's text.
//
// Go-to-definition on `user.email` opens `email` in the select list, and find-references on `email`
// lists each TypeScript read of the key by name. Its code lens counts the reads of the query's row,
// which `.run()` gives.
//
// Every segment is an Alias, which a rename does not cross: whether a new name means the same in the
// statement is the database's to say (on SQLite, `where total > 1` reads a table's `total` before an
// `AS` name), and TypeScript asks the mapper nothing about it.
import type { Places } from "./engine.ts";

/** `[virtualStart, virtualLength, originalStart, originalLength, kind, features]`, in UTF-8 bytes. */
export type Mapping = [number, number, number, number, number, number];

const ALIAS = 2;
const FEATURE = { hover: 1, definition: 8, references: 64, highlights: 128, codeLens: 524288 } as const;
const KEY = FEATURE.hover | FEATURE.definition | FEATURE.references | FEATURE.highlights;

/** A key of the row type: its column's name and output column, and where it starts in the module, how long it is and how long its field is (`total: number;`). */
export type Key = { name: string; column: number; start: number; length: number; field: number };

/** The mappings of each key of the row type, which the module `text` writes at each of `rows`, onto its column's place. */
export function rowKeys(text: string, rows: readonly number[], keys: readonly Key[], places: Places | undefined): Mapping[] {
  const bytes = (s: string) => Buffer.byteLength(s);
  const mappings: Mapping[] = [];
  for (const key of keys) {
    const place = places?.[key.column];
    if (!place) continue;
    const name = [place.at[0], place.at[1] - place.at[0]] as const;
    rows.forEach((row, i) => {
      const start = row + key.start;
      // One code lens a name, the query's row's, which `.run()` gives: two on one name would each count half.
      const lens = i === rows.length - 1 ? FEATURE.codeLens : 0;
      mappings.push([bytes(text.slice(0, start)), bytes(text.slice(start, start + key.length)), ...name, ALIAS, KEY | lens]);
      // The rest of its field, for the code lens, whose range is the whole field; and so that the
      // statement's atom resumes past the field (src/mapper-server.ts, `around`).
      mappings.push([bytes(text.slice(0, start + key.length)), bytes(text.slice(start + key.length, start + key.field)), ...name, ALIAS, lens]);
    });
  }
  return mappings;
}

// What the content mapper maps inside a `.sql` file's module, so that TypeScript answers for the
// statement's output columns in the `.sql` file itself: each key of the row, in the exported `Row`
// and in the query's type alike (two declarations of one row), is mapped onto where the statement
// writes its column's name, as the engine places it (engine/core/src/api.rs, `Places`), which only
// the database's own parse gives. Nothing here reads the statement's text.
//
// - Go-to-definition on `user.email` opens `email` in the select list, and find-references on
//   `email` lists each TypeScript read of the key by name. Its code lens counts the reads of the
//   query's row, which `.run()` gives, and the statement's own.
// - Each name in the statement that refers to an `AS` name (`order by total`) is lowered to a
//   type-only read of the key in both, so it is one of the key's references.
//
// Every segment is an Alias, which a rename does not cross: whether a new name means the same in the
// statement is SQLite's to say (`where total > 1` reads a table's `total` before an `AS` name), and
// TypeScript asks the mapper nothing about it. Everything lowered is ambient (`declare const`), so
// nothing reaches emitted JavaScript.
import type { Places } from "./engine.ts";

/** `[virtualStart, virtualLength, originalStart, originalLength, kind, features]`, in UTF-8 bytes. */
export type Mapping = [number, number, number, number, number, number];

const ALIAS = 2;
const FEATURE = { hover: 1, definition: 8, references: 64, highlights: 128, codeLens: 524288 } as const;
const KEY = FEATURE.hover | FEATURE.definition | FEATURE.references | FEATURE.highlights | FEATURE.codeLens;
const USE = FEATURE.hover | FEATURE.definition | FEATURE.references | FEATURE.highlights;

/** A key of the row type: its column's name and output column, and where it starts in the module, how long it is and how long its field is (`total: number;`). */
export type Key = { name: string; column: number; start: number; length: number; field: number };

/**
 * The module `text`, which declares the query as `query` and writes its row type at each of `rows`,
 * with each name in the statement that refers to an `AS` name lowered after it, and the mappings of
 * both. A place outside the statement's `size` bytes is left out: TypeScript drops a file's whole
 * map for one segment outside it.
 */
export function lower(text: string, query: string, rows: readonly number[], keys: readonly Key[], places: Places | undefined, size: number): { text: string; mappings: Mapping[] } {
  const bytes = (s: string) => Buffer.byteLength(s);
  const inside = ([start, end]: [number, number]) => 0 <= start && start < end && end <= size;
  const mappings: Mapping[] = [];
  let lowered = text;
  for (const key of keys) {
    const place = places?.columns[key.column];
    if (!place || !inside(place.at)) continue;
    const name = [place.at[0], place.at[1] - place.at[0]] as const;
    rows.forEach((row, i) => {
      const start = row + key.start;
      // One code lens a name, the query's row's, which `.run()` gives: two on one name would each count half.
      const lens = i === rows.length - 1;
      mappings.push([bytes(text.slice(0, start)), bytes(text.slice(start, start + key.length)), ...name, ALIAS, lens ? KEY : USE]);
      // The rest of its field, for the code lens, whose range is the whole field; and so that the
      // statement's atom resumes past the field (src/mapper-server.ts, `around`).
      mappings.push([bytes(text.slice(0, start + key.length)), bytes(text.slice(start + key.length, start + key.field)), ...name, ALIAS, lens ? FEATURE.codeLens : 0]);
    });
    // A read of the key in each row type, its name inside its quotes onto the name as the statement
    // writes it.
    const quoted = JSON.stringify(key.name);
    for (const use of (place.uses ?? []).filter(inside)) {
      lowered += `declare const $${mappings.length}: [`;
      [`Row`, `(typeof ${query})["~reylo"]["element"]`].forEach((type, i) => {
        lowered += `${i ? ", " : ""}${type}[`;
        mappings.push([bytes(lowered) + 1, bytes(quoted) - 2, use[0], use[1] - use[0], ALIAS, USE]);
        lowered += `${quoted}]`;
      });
      lowered += "];\n";
    }
  }
  return { text: lowered, mappings };
}

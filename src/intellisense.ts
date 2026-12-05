// What the content mapper maps inside a `.sql` file's module, so that TypeScript answers for the
// statement's output columns in the `.sql` file itself: each key of the query's row is mapped onto
// where the statement writes its column's name, as the engine places it (engine/core/src/api.rs,
// `Places`), which only the database's own parse gives. Nothing here reads the statement's text but
// to compare a name the engine placed with the key.
//
// - Go-to-definition on `user.email` opens `email` in the select list, and find-references (and its
//   code lens) on `email` lists each TypeScript read of the key by name.
// - An `AS` name is the statement's own, so a rename of the key renames it, together with each name
//   in the statement that refers to it (`order by total`): each is lowered to a type-only read of the
//   key, which TypeScript renames with the key. Where any of them is written other than as the key
//   is (`"Total"`), or the name is a table's column, a rename leaves the statement as it is.
//
// Everything lowered is ambient (`declare const`), so nothing reaches emitted JavaScript.
import type { Places } from "./engine.ts";

/** `[virtualStart, virtualLength, originalStart, originalLength, kind, features]`, in UTF-8 bytes. */
export type Mapping = [number, number, number, number, number, number];

const VERBATIM = 0;
const ALIAS = 2;
const FEATURE = { hover: 1, definition: 8, references: 64, highlights: 128, rename: 256, codeLens: 524288 } as const;
const KEY = FEATURE.hover | FEATURE.definition | FEATURE.references | FEATURE.highlights | FEATURE.codeLens;
const USE = FEATURE.hover | FEATURE.definition | FEATURE.references | FEATURE.highlights;

/** A key of the row type: its column's name and output column, and where it starts in the module, how long it is and how long its field is (`total: number;`). */
export type Key = { name: string; column: number; start: number; length: number; field: number };

/**
 * The module `text`, which declares the query as `query`, with each name in `sql` that refers to an
 * `AS` name lowered after it, and the mappings of both.
 */
export function lower(text: string, query: string, sql: string, keys: readonly Key[], places: Places | undefined): { text: string; mappings: Mapping[] } {
  const bytes = (s: string) => Buffer.byteLength(s);
  const statement = Buffer.from(sql);
  const written = ([start, end]: [number, number]) => statement.subarray(start, end).toString();
  const mappings: Mapping[] = [];
  let lowered = text;
  for (const key of keys) {
    const place = places?.columns[key.column];
    if (!place) continue;
    const typed = text.slice(key.start, key.start + key.length);
    const uses = place.uses ?? [];
    const renames = place.alias === true && typed === key.name && [place.at, ...uses].every((span) => written(span) === typed);
    const [kind, rename] = renames ? [VERBATIM, FEATURE.rename] : [ALIAS, 0];
    mappings.push([bytes(text.slice(0, key.start)), bytes(typed), place.at[0], place.at[1] - place.at[0], kind, KEY | rename]);
    // The rest of its field, for a references code lens, whose range is the whole field.
    mappings.push([bytes(text.slice(0, key.start + key.length)), bytes(text.slice(key.start + key.length, key.start + key.field)), place.at[0], place.at[1] - place.at[0], ALIAS, FEATURE.codeLens]);
    // The key's name inside its quotes, onto the name as the statement writes it.
    const quoted = JSON.stringify(key.name);
    for (const use of uses) {
      const before = `declare const $${mappings.length}: (typeof ${query})["~reylo"]["element"][`;
      mappings.push([bytes(lowered + before) + 1, bytes(quoted) - 2, use[0], use[1] - use[0], kind, USE | rename]);
      lowered += `${before}${quoted}];\n`;
    }
  }
  return { text: lowered, mappings };
}

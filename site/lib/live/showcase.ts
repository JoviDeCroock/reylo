// What /play puts in front of a reader who has never seen Reylo: the examples in the strip over the panes, and under the query, the edits each example offers, one click each, that change what Reylo infers. The build (lib/live/play-data.ts) types every edit against the main page's Postgres schema and fails when one no longer applies, when its query errors, or when it leaves the types as they were: a chip that changes nothing would show the reader nothing.

/** The examples in the strip, by slug, in order; every other example is in its menu. An example the page's engine leaves out is left out here too. */
export const FEATURED = ['nested-fetching', 'left-joins', 'json-operators', 'unions', 'old-and-new-values', 'writable-ctes', 'recursive-queries'];

/**
 * One click that changes an example: `from`, which its query (or, for `schema`, the sample schema)
 * holds exactly once, replaced by `to` (a schema's comment that names a type changed with it). A
 * chip is on while the text is the example with the edit made, and a second click puts the example
 * back; once the reader has changed the text otherwise, it does nothing.
 */
export type Edit = {
  /** The slug of the example it belongs to. */
  example: string;
  label: string;
  target: 'query' | 'schema';
  from: string;
  to: string;
};

export const EDITS: Edit[] = [
  { example: 'nested-fetching', label: 'Look up by name', target: 'query', from: '\nwhere u.id = :id::int', to: '\nwhere u.name = :name' },
  { example: 'nested-fetching', label: 'Comment out the where', target: 'query', from: '\nwhere u.id = :id::int', to: '\n-- where u.id = :id::int' },
  { example: 'nested-fetching', label: 'Make posts.title nullable', target: 'schema', from: '  title text not null,', to: '  title text,' },
  { example: 'left-joins', label: 'left join → join', target: 'query', from: '\nleft join (', to: '\njoin (' },
  { example: 'left-joins', label: 'Make users.name nullable', target: 'schema', from: '  name text not null,  -- name: string', to: '  name text,  -- name: string | null' },
  { example: 'json-operators', label: 'Require "code"', target: 'schema', from: '"code": { "type": "string" }\n      }\n    }', to: '"code": { "type": "string" }\n      },\n      "required": ["code"]\n    }' },
  { example: 'unions', label: 'limit 1', target: 'query', from: 'limit :limit::int', to: 'limit 1' },
  { example: 'unions', label: "Add 'scroll' to the check", target: 'schema', from: `check (kind in ('click', 'key')),  -- kind: "click" | "key"`, to: `check (kind in ('click', 'key', 'scroll')),  -- kind: "click" | "key" | "scroll"` },
  { example: 'old-and-new-values', label: 'Comment out the where', target: 'query', from: '\nwhere id = :id', to: '\n-- where id = :id' },
  { example: 'writable-ctes', label: 'Comment out the returning', target: 'query', from: '\nreturning id, title', to: '\n-- returning id, title' },
  { example: 'recursive-queries', label: 'Aggregate into an array', target: 'query', from: 'select i from n', to: 'select array_agg(i) as numbers from n' },
];

/** `original`, the example's query or the sample schema, with the edit made; undefined where `from` is not in it exactly once. */
export function made(edit: Edit, original: string): string | undefined {
  const at = original.indexOf(edit.from);
  if (at < 0 || original.indexOf(edit.from, at + 1) >= 0) return undefined;
  return original.slice(0, at) + edit.to + original.slice(at + edit.from.length);
}

/** Whether `text` is `original` with the edit made. */
export function isOn(edit: Edit, original: string, text: string): boolean {
  return text === made(edit, original);
}

/**
 * `text` with the edit made or undone, where `text` is `original` as written or with the edit made;
 * undefined for any other text. A chip acts on its example as written and on nothing the reader has
 * typed, so it never rewrites SQL it was not made for.
 */
export function toggle(edit: Edit, original: string, text: string): string | undefined {
  const edited = made(edit, original);
  return text === original ? edited : text === edited ? original : undefined;
}

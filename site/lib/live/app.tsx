import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import type { Catalog } from '../../../src/play-catalog.ts';
import { Wordmark } from '../../components/wordmark.tsx';
import { AboutDialog, type About } from './about-dialog.tsx';
import { ApiDialog, type ApiDocs } from './api-dialog.tsx';
import { descriptorJson } from './descriptor-view.ts';
import { changes, type Marks } from './diff.ts';
import { ADVANCED, HARD_EXAMPLES } from './hard-examples.ts';
import type { Editor, SchemaEditor } from './editor.ts';
import type { Token } from './highlight.ts';
import { decodeSchema, encodeSchema } from './schema-link.ts';
import { isOn, toggle, type Edit } from './showcase.ts';

/*
 * The playground, on the docs' /play (components/play.tsx) and in `reylo play` (lib/live/standalone.tsx):
 * a bar with the database's state; on the docs, a strip of examples under it (lib/live/showcase.ts);
 * then three panes, as inference reads them: the schema, the query, and the types Reylo infers from
 * the two, as TypeScript (Params and Returns) or as JSON, the statement's descriptor in Reylo Type
 * Defs. Under the query, its example's edits, each a click that changes the query or the schema; and
 * whatever an edit changes in the types flashes, as does the schema's changed line. The schema's
 * tables the query reads are drawn full, the rest dimmed. Narrower, the schema and the query share
 * the left pane as two tabs; on a phone the panes stack. The page opens drawn with what it was
 * given, an example's types included; then it connects to what analyzes each statement (the docs'
 * worker, lib/live/worker.ts, or `reylo play`'s server) and loads the editor (lib/live/editor.ts),
 * and every edit is analyzed as it is typed. The address names the example, `?example=`, or holds an
 * edited query, `?q=`, to share. On the docs (`schemaEditable`), the schema's Edit turns it into an
 * editor whose Apply replaces the worker's schema with the reader's own DDL, and the address carries
 * that schema too, `?schema=` (lib/live/schema-link.ts).
 */

export type LiveResult = import('./analyze.ts').LiveResult;

/** A statement with its types as the build drew them: an example, or an example with one of its edits made. */
export type Built = {
  sql: string;
  result: LiveResult;
  params?: Token[][];
  returns: Token[][];
};

/** One of the docs' Inference examples, or one of the playground's own, with its types as the build drew them. */
export type Example = Built & {
  /** The subsection's heading, or the playground example's title. */
  title: string;
  /** Its anchor on the main page, or the playground example's slug, which the address names: `?example=nested-fetching`. */
  slug: string;
  sqlTokens: Token[][];
};

export type PlayData = {
  /** The schema, highlighted, or its text, highlighted once the highlighter loads. */
  schema: Token[][] | string;
  examples: Example[];
  /** Each query edit of `edits` made on its example, typed, so a click shows its types at once. */
  variants?: Built[];
  /** The edits under the query, for the examples that have them (lib/live/showcase.ts). */
  edits?: Edit[];
  /** The slugs of the examples in the strip; every example is in its menu. */
  featured?: string[];
  /** The slug of the example the page opens with; with no examples, the query it opens with is `query`. */
  start?: string;
  query?: string;
  catalog: Catalog;
  /** The API's answer for its example (lib/live/api-docs.ts), as the build analyzed it: what /play/api.md shows. */
  apiAnswer?: string;
};

/** What analyzes the statements: the docs' worker, or `reylo play`'s server, behind a worker's interface. */
export type Channel = {
  postMessage(message: ToChannel): void;
  onmessage: ((event: MessageEvent<FromChannel>) => void) | null;
  onerror: ((event: ErrorEvent) => void) | null;
  terminate(): void;
};

/** A statement to analyze, or DDL to replace the schema with (the docs' worker only), answered with the same `id`. */
export type ToChannel = { sql: string } | { schema: string; id: number };

/** The schema's DDL failed: Postgres's message, its SQLSTATE, and where in the DDL, when Postgres says. */
export type SchemaFailure = { message: string; code?: string; line?: number; column?: number };

export type FromChannel =
  | { kind: 'ready'; label: string }
  | { kind: 'result'; result: LiveResult }
  | { kind: 'failed'; message: string }
  | ({ kind: 'schema'; id: number } & ({ ok: true; catalog: Catalog } | ({ ok: false } & SchemaFailure)));

export type Labels = {
  /** While it connects: "Starting Postgres 18…". */
  loading: string;
  /** Before the reason it failed: "Postgres could not start in this browser". */
  failed: string;
};

type Status = { kind: 'loading' } | { kind: 'ready'; label: string; ms?: number } | { kind: 'failed'; message: string };

// What a statement that takes no parameters takes, as the types are written.
const voidLines: Token[][] = [[{ content: 'void', style: '--shiki-light:#D73A49;--shiki-dark:#F97583' }]];

const SHIKI_VARS = { '--shiki-light': '#24292e', '--shiki-dark': '#e1e4e8', '--shiki-light-bg': '#fff', '--shiki-dark-bg': '#24292e' } as CSSProperties;

function styleObject(style: string): CSSProperties | undefined {
  if (!style) return undefined;
  return Object.fromEntries(style.split(';').filter(Boolean).map((d) => d.split(':') as [string, string])) as CSSProperties;
}

/** A line's tokens, cut where a flash starts and ends, each new piece in a <mark> (lib/live/diff.ts). */
function marked(line: Token[], ranges: [number, number][]): ReactNode[] {
  const out: ReactNode[] = [];
  let at = 0;
  line.forEach((t, k) => {
    const end = at + t.content.length;
    const cuts = [at, end, ...ranges.flat().filter((c) => c > at && c < end)].sort((x, y) => x - y);
    for (let c = 0; c < cuts.length - 1; c++) {
      const [from, to] = [cuts[c]!, cuts[c + 1]!];
      if (from === to) continue;
      const text = t.content.slice(from - at, to - at);
      const piece = (
        <span key={`${k}-${from}`} style={styleObject(t.style)}>
          {text}
        </span>
      );
      out.push(ranges.some(([a, b]) => from >= a && to <= b) ? <mark key={`m${k}-${from}`} className="play-flash">{piece}</mark> : piece);
    }
    at = end;
  });
  return out;
}

/** Highlighted lines as the docs draw a code block, each line's own indent as `--indent` for its hanging wrap; with `marks`, what changed flashes, and with `dim`, the lines it names are drawn faint. */
function Lines({ lines, marks, dim }: { lines: Token[][]; marks?: Marks; dim?: (n: number) => boolean }) {
  return (
    <pre>
      <code>
        {lines.map((line, n) => {
          const indent = /^ */.exec(line.map((t) => t.content).join(''))![0].length;
          const mark = marks?.get(n);
          return (
            <Fragment key={n}>
              <span className="line" data-dim={dim?.(n) || undefined} style={indent ? ({ '--indent': `${indent}ch` } as CSSProperties) : undefined}>
                {mark
                  ? marked(line, mark)
                  : line.map((t, k) => (
                      <span key={k} style={styleObject(t.style)}>
                        {t.content}
                      </span>
                    ))}
              </span>
              {n < lines.length - 1 ? '\n' : null}
            </Fragment>
          );
        })}
      </code>
    </pre>
  );
}

function Code({ lines, marks, dim, className, children }: { lines?: Token[][]; marks?: Marks; dim?: (n: number) => boolean; className?: string; children?: ReactNode }) {
  return (
    <figure dir="ltr" className={`shiki shiki-themes github-light github-dark not-prose ${className ?? ''}`} style={SHIKI_VARS}>
      {lines ? <Lines lines={lines} marks={marks} dim={dim} /> : children}
    </figure>
  );
}

/** Plain lines, before the highlighter has loaded. */
const plain = (text: string): Token[][] => text.split('\n').map((l) => [{ content: l, style: '' }]);

/**
 * The schema's lines, each by the table or type its `create` statement makes (a line before the
 * first `create` by none), and the names the query reads: each table whose name it writes, and each
 * type one of those tables' lines or the query names. The rest is drawn faint, so the schema shows
 * what the types come from. A query that names no table dims nothing.
 */
function readLines(schema: string, sql: string): ((n: number) => boolean) | undefined {
  const lines = schema.split('\n');
  const owner: (string | undefined)[] = [];
  const kinds = new Map<string, 'table' | 'type'>();
  let current: string | undefined;
  for (const line of lines) {
    const m = /^\s*create\s+(?:or\s+replace\s+)?(?:unlogged\s+)?(table|type|view|materialized\s+view)\s+(?:if\s+not\s+exists\s+)?"?([\w.]+)"?/i.exec(line);
    if (m) {
      current = m[2]!.toLowerCase().replace(/^public\./, '');
      kinds.set(current, /type/i.test(m[1]!) ? 'type' : 'table');
    } else if (/^\s*create\s/i.test(line)) current = undefined;
    owner.push(current);
  }
  const named = (text: string, name: string) => new RegExp(`(^|[^\\w.])"?${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"?(?![\\w])`, 'i').test(text);
  const read = new Set([...kinds].filter(([name, kind]) => kind === 'table' && named(sql, name)).map(([name]) => name));
  if (!read.size) return undefined;
  const body = lines.filter((_, n) => owner[n] && read.has(owner[n])).join('\n');
  for (const [name, kind] of kinds) if (kind === 'type' && (named(body, name) || named(sql, name))) read.add(name);
  return (n) => !(owner[n] && read.has(owner[n]));
}

const Icon = ({ d, size = 16, stroke = 1.75 }: { d: string; size?: number; stroke?: number }) => (
  <svg viewBox="0 0 24 24" width={size} height={size} fill="none" stroke="currentColor" strokeWidth={stroke} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" dangerouslySetInnerHTML={{ __html: d }} />
);
const DOWN = '<path d="m6 9 6 6 6-6"/>';
const EDIT = '<path d="M12 20h9"/><path d="M16.38 3.62a1 1 0 0 1 3 3L7.37 18.64a2 2 0 0 1-.86.5l-2.87.84a.5.5 0 0 1-.62-.62l.84-2.87a2 2 0 0 1 .5-.86z"/>';
const TABLE = '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5"/><path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>';
const OUT = '<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>';
const CHECK = '<path d="M20 6 9 17l-5-5"/>';
const SUN = '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>';
const MOON = '<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>';
const GITHUB = '<path d="M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5.28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2c-.3 1.15-.3 2.35 0 3.5A5.4 5.4 0 0 0 4 9c0 3.5 3 5.5 6 5.5-.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4"/><path d="M9 18c-4.51 2-5-2-7-2"/>';

function StatusLine({ status, labels }: { status: Status; labels: Labels }) {
  return (
    <span className="play-status" data-kind={status.kind} role="status">
      <span className="play-dot" aria-hidden="true" />
      {status.kind === 'loading' && labels.loading}
      {status.kind === 'ready' && status.label}
      {status.kind === 'failed' && `${labels.failed}: ${status.message}`}
    </span>
  );
}

/** The page's theme and how to change it: the docs' theme provider, or `reylo play`'s own. */
export type Theme = { resolved: string | undefined; set(theme: 'light' | 'dark'): void };

/** The light and dark switch: one icon button, the theme in use, drawn like the GitHub link beside it. */
function ThemeButton({ theme }: { theme: Theme }) {
  const { resolved: resolvedTheme, set: setTheme } = theme;
  const next = resolvedTheme === 'light' ? 'dark' : 'light';
  return (
    <button type="button" className="play-icon-button play-theme" aria-label={`Switch to the ${next} theme`} title={`Switch to the ${next} theme`} onClick={() => setTheme(next)}>
      {/* Both drawn, one shown by the page's theme class, so nothing changes as the page hydrates. */}
      <span className="play-theme-dark">
        <Icon d={MOON} />
      </span>
      <span className="play-theme-light">
        <Icon d={SUN} />
      </span>
    </button>
  );
}

/** The examples' groups in the menu, by each example's anchor on the main page, then the playground's own (lib/live/hard-examples.ts); an example in none is under More. */
const GROUPS: [string, string[]][] = [
  ['Reading', ['column-types', 'left-joins', 'computed-columns', 'unique-keys', 'aggregates', 'rollups', 'window-functions', 'subqueries', 'unions']],
  ['Parameters', ['naming', 'casts', 'nullable-parameters', 'dynamic-sorting', 'dynamic-filtering', 'filtering-by-a-list']],
  ['JSON', ['json', 'nested-fetching', 'typed-json']],
  ['Writing', ['returning-inserts', 'upserts', 'old-and-new-values', 'bulk-inserts', 'nested-inserts']],
  [ADVANCED, HARD_EXAMPLES.map((e) => e.slug)],
];

function grouped(examples: Example[]): [string, Example[]][] {
  const listed = new Set(GROUPS.flatMap(([, slugs]) => slugs));
  const groups = GROUPS.map(([name, slugs]) => [name, slugs.map((slug) => examples.find((e) => e.slug === slug)).filter((e): e is Example => !!e)] as [string, Example[]]);
  const rest = examples.filter((e) => !listed.has(e.slug));
  return [...groups, ...(rest.length ? [['More', rest] as [string, Example[]]] : [])].filter(([, items]) => items.length);
}

/** Every example, grouped, in a menu; its button names the example shown where the strip does not, else `label`. */
function ExamplePicker({ examples, current, label, onPick }: { examples: Example[]; current?: string; label: string; onPick(example: Example): void }) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const groups = grouped(examples);
  const order = groups.flatMap(([, items]) => items);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !root.current?.contains(e.target as Node) && setOpen(false);
    document.addEventListener('pointerdown', away);
    // The current example in view, and the keys on the list.
    setActive(Math.max(0, order.findIndex((e) => e.slug === current)));
    requestAnimationFrame(() => {
      list.current?.focus({ preventScroll: true });
      list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
    });
    return () => document.removeEventListener('pointerdown', away);
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (open) list.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [active, open]);
  const choose = (e: Example) => {
    setOpen(false);
    onPick(e);
  };
  return (
    <div className="play-picker" ref={root}>
      <button type="button" className="play-pill play-picker-button" aria-haspopup="listbox" aria-expanded={open} data-open={open || undefined} onClick={() => setOpen(!open)}>
        <span className="play-picker-label play-ink">{label}</span>
        <Icon d={DOWN} />
      </button>
      {open && (
        <div
          ref={list}
          className="play-menu"
          role="listbox"
          aria-label="Examples"
          tabIndex={-1}
          aria-activedescendant={`play-example-${active}`}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') setActive((i) => Math.min(order.length - 1, i + 1));
            else if (e.key === 'ArrowUp') setActive((i) => Math.max(0, i - 1));
            else if (e.key === 'Home') setActive(0);
            else if (e.key === 'End') setActive(order.length - 1);
            else if (e.key === 'Enter') choose(order[active]!);
            else if (e.key === 'Escape') setOpen(false);
            else return;
            e.preventDefault();
          }}
        >
          {groups.map(([name, items]) => (
            <div key={name} role="group" aria-label={name}>
              <div className="play-menu-group" aria-hidden="true">
                {name}
              </div>
              {items.map((e) => {
                const index = order.indexOf(e);
                return (
                  <div
                    key={e.slug}
                    id={`play-example-${index}`}
                    data-index={index}
                    role="option"
                    aria-selected={e.slug === current}
                    data-active={index === active || undefined}
                    className="play-menu-item"
                    onPointerMove={() => setActive(index)}
                    onClick={() => choose(e)}
                  >
                    <span>{e.title}</span>
                    {e.slug === current && <Icon d={CHECK} size={14} />}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** The query it opens with when there are no examples: its types empty, shown as `…`, until its first answer comes. */
const nothing = (sql: string): LiveResult => ({ sql, params: '', returns: '', diagnostics: [], ms: 0 });

/** The attribute the page's script sets on <html> before it hydrates when the address carries a schema, which hides the build's types (play.css) until the tab's own answer comes. */
const SCHEMA_LINK = 'data-play-schema';

/** This page's link to `sql`, with the schema the page's own link carries: a page opened at an example has none of its own yet. */
function pageLink(sql: string): string {
  const url = new URL(location.href);
  url.searchParams.set('q', sql);
  url.searchParams.delete('example');
  return url.href;
}

/**
 * A new GitHub issue about the types shown for `sql`, filled in with the page's `link` where it has one
 * anyone can open, the query, the schema where it is not the sample (`schema`), and the types. GitHub
 * takes a URL of about 8,000 characters, so a schema that would pass that is left out.
 */
function reportUrl(github: string, sql: string, schema: string | undefined, shown: { params?: string; returns?: string }, link: string | undefined): string {
  const block = (lang: string, text: string) => `\`\`\`${lang}\n${text.trim()}\n\`\`\``;
  const types = block('ts', `// Params\n${shown.params ?? 'void'}\n\n// Returns\n${shown.returns ?? ''}`);
  const body = (withSchema: boolean) =>
    [
      link ? `**Query** ([open in the playground](${link}))` : '**Query**',
      block('sql', sql),
      ...(schema === undefined ? ['**Schema:** the playground\'s sample'] : withSchema ? ['**Schema**', block('sql', schema)] : [`**Schema:** too long to include here${link ? '; the link above carries it' : ''}`]),
      '**Types shown**',
      types,
      '**What the type should be, and why**',
      '',
    ].join('\n\n');
  const title = `Wrong type: ${sql.trim().split('\n')[0]!.slice(0, 80)}`;
  const url = (withSchema: boolean) => `${github}/issues/new?${new URLSearchParams({ title, body: body(withSchema) })}`;
  const full = url(true);
  return full.length <= 8000 ? full : url(false);
}
const schemaLinkScript = `if(/[?&]schema=/.test(location.search))document.documentElement.setAttribute('${SCHEMA_LINK}','')`;

/** Where the schema's DDL failed, as the editor draws an error: under the line, with Postgres's SQLSTATE as its source. */
function schemaDiagnostics(failure: SchemaFailure | undefined) {
  if (!failure?.line) return [];
  const { message, code, line, column = 1 } = failure;
  return [{ message, code: 0, source: code ? `postgres(${code})` : 'postgres', line, column, endLine: line, endColumn: column }];
}

/** The schema's line height in its pane, in pixels (play.css), for scrolling a table into view. */
const SCHEMA_LINE = 20;

/** What the types pane shows of a result, as text: what an edit's flash compares. */
type Shown = { params: string; returns: string; json?: string };

/** The two panes the left column holds where it is too narrow for three (play.css): the query, or the schema. */
type Tab = 'query' | 'schema';

function Tabs({ tab, onTab }: { tab: Tab; onTab(tab: Tab): void }) {
  return (
    <div className="play-tabs" role="group" aria-label="Left pane">
      {(['query', 'schema'] as const).map((t) => (
        <button
          key={t}
          type="button"
          className="play-tab"
          aria-pressed={tab === t}
          onClick={(e) => {
            // Each pane draws these buttons in its head and the other pane is hidden: the focus moves to the same button in the pane now shown.
            const focused = document.activeElement === e.currentTarget;
            onTab(t);
            if (focused) requestAnimationFrame(() => document.querySelector<HTMLElement>(`.${t === 'query' ? 'play-query' : 'play-schema-pane'} .play-tab[aria-pressed='true']`)?.focus());
          }}
        >
          {t === 'query' ? 'Query' : 'Schema'}
        </button>
      ))}
    </div>
  );
}

/** An analysis's time, as the types pane's head shows it. */
const timing = (ms: number) => `${ms < 10 ? ms.toFixed(1) : Math.round(ms)} ms`;

export function PlayApp({ data, connect, theme, labels, home, github, api, about, pitch, schemaEditable = false }: { data: PlayData; connect(): Channel; theme: Theme; labels: Labels; home: string; github: string; api: ApiDocs; about: About; /** One line on what Reylo is, centred in the bar: the docs' playground, which a reader may reach knowing nothing of it. */ pitch?: ReactNode; /** The schema can be edited: the docs' playground, never `reylo play`, which reads the project's own database. */ schemaEditable?: boolean }) {
  const [apiOpen, setApiOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  // One object per page's data: the effects below depend on it.
  const first = useMemo(() => data.examples.find((e) => e.slug === data.start) ?? { sql: data.query ?? '', result: nothing(data.query ?? ''), slug: undefined }, [data]);
  // Every statement the build typed: the examples, and each with one of its edits made.
  const builds = useMemo<Built[]>(() => [...data.examples, ...(data.variants ?? [])], [data]);
  const [sql, setSql] = useState(first.sql);
  // The example the reader picked, or the address names: none at first, though the editor opens on one.
  const [example, setExample] = useState<string | undefined>(undefined);
  // The example whose edits are offered under the query: the last one shown, though the reader has typed since.
  const [base, setBase] = useState<string | undefined>(first.slug);
  const [result, setResult] = useState<LiveResult>(first.result);
  // The last answer without errors, whose types stay up, dimmed, while the query has an error.
  const [good, setGood] = useState<LiveResult>(first.result);
  const [status, setStatus] = useState<Status>({ kind: 'loading' });
  const [tab, setTab] = useState<Tab>('query');
  const [view, setView] = useState<'ts' | 'json'>('ts');
  // Whether the reader has done anything yet: until then, once the engine is ready, the first edit is pointed out.
  const [touched, setTouched] = useState(false);
  const [highlight, setHighlight] = useState<{ fn: (text: string, lang: 'sql' | 'ts') => Token[][] }>();
  const [editing, setEditing] = useState(false);
  const editorElement = useRef<HTMLDivElement>(null);
  const editor = useRef<Editor>(undefined);
  const worker = useRef<Channel>(undefined);
  const latest = useRef(first.sql);
  // When the reader last typed, and an answer with errors waiting for them to pause.
  const lastEdit = useRef(0);
  const pending = useRef<ReturnType<typeof setTimeout>>(undefined);
  // The flash: what the reader saw before their edit, whether the change came from one (a picked example flashes nothing), and what changed, by pane.
  const seen = useRef<Shown>(undefined);
  const armed = useRef(false);
  const [marks, setMarks] = useState<{ params?: Marks; returns?: Marks; json?: Marks; n: number }>({ n: 0 });
  // The schema's own, which only a change to the schema replaces: the types' answer to it comes after, and must not cut its flash short.
  const [schemaMarks, setSchemaMarks] = useState<{ marks?: Marks; n: number }>({ n: 0 });
  const schemaScroll = useRef<HTMLDivElement>(null);

  // The schema: the sample's text; the reader's own once the tab's database holds it; a link's while
  // it loads; and the editor, with the DDL last sent, the failure it met and its address.
  const sampleSchema = useMemo(() => (typeof data.schema === 'string' ? data.schema : data.schema.map((line) => line.map((t) => t.content).join('')).join('\n')), [data]);
  const [ownSchema, setOwnSchema] = useState<string>();
  const [linkLoading, setLinkLoading] = useState(false);
  // A link's schema, read from the address, drawn while the tab's database loads it.
  const [linkDdl, setLinkDdl] = useState<string>();
  const custom = ownSchema !== undefined || linkLoading;
  // The same, for the editor's callbacks: an example's types from the build hold for the sample only.
  const customRef = useRef(false);
  customRef.current = custom;
  const [schemaEditing, setSchemaEditing] = useState(false);
  const [applying, setApplying] = useState(false);
  const [schemaFailure, setSchemaFailure] = useState<SchemaFailure>();
  const schemaEditorElement = useRef<HTMLDivElement>(null);
  const schemaEditor = useRef<SchemaEditor>(undefined);
  // What the editor opens with: the schema shown, or the DDL of a link that failed.
  const schemaDraft = useRef<string>(undefined);
  // `edit`: a chip or Reset to sample sent it, so its changed lines flash; `chip`: a chip made it from the sample, so picking another example may put the sample back.
  const schemaSent = useRef<{ id: number; ddl: string; edit?: boolean; chip?: boolean }>({ id: 0, ddl: '' });
  const schemaParam = useRef<string>(undefined);
  // The schema an edit's chip made, which picking another example puts back to the sample.
  const chipSchema = useRef<string>(undefined);
  const catalog = useRef(data.catalog);
  const loaded = useRef<{ editor: typeof import('./editor.ts'); core: Parameters<typeof import('./editor.ts').createEditor>[2] }>(undefined);

  // The address follows the query: the example's name while it is one, else the text itself.
  const remember = useCallback(
    (text: string) => {
      const url = new URL(location.href);
      const named = data.examples.find((e) => e.sql === text);
      url.searchParams.delete('q');
      url.searchParams.delete('example');
      url.searchParams.delete('schema');
      if (named && named.slug !== data.start) url.searchParams.set('example', named.slug);
      else if (!named) url.searchParams.set('q', text);
      if (schemaParam.current) url.searchParams.set('schema', schemaParam.current);
      history.replaceState(history.state, '', url);
      setExample(named?.slug);
      if (named) setBase(named.slug);
    },
    [data],
  );

  useEffect(() => {
    const params = new URLSearchParams(location.search);
    const named = data.examples.find((e) => e.slug === params.get('example'));
    const start = params.get('q') ?? named?.sql ?? first.sql;
    // A schema of the reader's own: no types from the build, `…` until the tab's answer.
    const linked = schemaEditable ? params.get('schema') : null;
    latest.current = start;
    if (linked) {
      schemaParam.current = linked;
      customRef.current = true;
      setLinkLoading(true);
      setResult(nothing(start));
      setGood(nothing(start));
    }
    if (start !== first.sql) {
      setSql(start);
      const shown = data.examples.find((e) => e.sql === start);
      setExample(shown?.slug);
      // A link to an example with one of its edits made offers that example's edits, so a click undoes it.
      const edited = shown ? undefined : (data.edits ?? []).find((edit) => edit.target === 'query' && data.examples.some((e) => e.slug === edit.example && isOn(edit, e.sql, start)));
      setBase(shown?.slug ?? edited?.example);
      const built = builds.find((e) => e.sql === start);
      if (built && !linked) {
        setResult(built.result);
        setGood(built.result);
      }
    }

    const w = connect();
    worker.current = w;
    w.onmessage = (event: MessageEvent<FromChannel>) => {
      const m = event.data;
      if (m.kind === 'ready') setStatus({ kind: 'ready', label: m.label });
      else if (m.kind === 'failed') setStatus({ kind: 'failed', message: m.message });
      else if (m.kind === 'schema') onSchema.current(m);
      else if (m.result.sql === latest.current) {
        const answer = m.result;
        clearTimeout(pending.current);
        const apply = () => {
          if (answer.sql !== latest.current) return;
          // Not over the completions: the errors wait until the list closes.
          if (answer.diagnostics.length && editor.current?.completing()) {
            pending.current = setTimeout(apply, 250);
            return;
          }
          setResult(answer);
          if (!answer.diagnostics.length) setGood(answer);
          setStatus((s) => (s.kind === 'ready' ? { ...s, ms: answer.ms } : s));
          editor.current?.setDiagnostics(answer.diagnostics);
        };
        // A statement half typed is an error for a moment: its errors show once the reader pauses,
        // and a clean answer shows at once.
        const wait = answer.diagnostics.length ? 600 - (performance.now() - lastEdit.current) : 0;
        if (wait > 0) pending.current = setTimeout(apply, wait);
        else apply();
      }
    };
    w.onerror = (e) => setStatus({ kind: 'failed', message: e.message || 'the worker stopped' });
    let cancelled = false;
    if (linked) {
      // The link's schema goes first, so the first answer is against it.
      decodeSchema(linked).then(
        (ddl) => {
          if (cancelled) return;
          setLinkDdl(ddl);
          sendSchema(w, ddl);
          w.postMessage({ sql: latest.current });
        },
        () => {
          if (cancelled) return;
          document.documentElement.removeAttribute(SCHEMA_LINK);
          schemaParam.current = undefined;
          customRef.current = false;
          setLinkLoading(false);
          setSchemaFailure({ message: "The address's schema could not be read." });
          setTab('schema');
          remember(latest.current);
          w.postMessage({ sql: latest.current });
        },
      );
    } else w.postMessage({ sql: start });

    Promise.all([import('./editor.ts'), import('./highlight.ts')]).then(async ([e, h]) => {
      const core = await h.loadHighlighter();
      if (cancelled || !editorElement.current) return;
      loaded.current = { editor: e, core };
      setHighlight({ fn: (text, lang) => h.tokens(core, text, lang) });
      editor.current = e.createEditor(editorElement.current, latest.current, core, catalog.current, (text) => {
        latest.current = text;
        lastEdit.current = performance.now();
        armed.current = true;
        setTouched(true);
        setSql(text);
        // A statement the build typed shows its types at once, until the tab's own answer comes.
        const built = customRef.current ? undefined : builds.find((x) => x.sql === text);
        if (built) {
          setResult(built.result);
          setGood(built.result);
        }
        w.postMessage({ sql: text });
        remember(text);
      });
      setEditing(true);
      const view = editor.current.view;
      requestAnimationFrame(() => {
        view.requestMeasure();
        // A phone's keyboard would cover the page the moment it opens: the editor waits for a tap there.
        if (!matchMedia('(pointer: coarse)').matches) view.focus();
        view.dispatch({ selection: { anchor: view.state.doc.length } });
      });
    });
    return () => {
      cancelled = true;
      clearTimeout(pending.current);
      w.terminate();
      editor.current?.view.destroy();
      editor.current = undefined;
    };
  }, [data, first, remember, connect]); // eslint-disable-line react-hooks/exhaustive-deps

  // DDL for the worker, whose answer, by its id, onSchema takes; `edit` where an edit's chip sent it, so its changed lines flash.
  function sendSchema(channel: Channel | undefined, ddl: string, edit = false, chip = false) {
    const id = schemaSent.current.id + 1;
    schemaSent.current = { id, ddl, edit, chip };
    setApplying(true);
    channel?.postMessage({ schema: ddl, id });
  }

  // The worker's answer to the DDL sent last: the schema it now holds, or the failure, with the previous schema still loaded.
  const onSchema = useRef<(m: Extract<FromChannel, { kind: 'schema' }>) => void>(() => {});
  onSchema.current = (m) => {
    if (m.id !== schemaSent.current.id) return;
    const { ddl, edit, chip } = schemaSent.current;
    document.documentElement.removeAttribute(SCHEMA_LINK);
    setApplying(false);
    const fromLink = linkLoading;
    setLinkLoading(false);
    if (!m.ok) {
      const { message, code, line, column } = m;
      const failure = { message, code, line, column };
      setSchemaFailure(failure);
      schemaEditor.current?.setDiagnostics(schemaDiagnostics(failure));
      if (fromLink) {
        // The link's DDL, in the editor to fix, over the sample, which stays loaded.
        customRef.current = ownSchema !== undefined;
        schemaParam.current = undefined;
        schemaDraft.current = ddl;
        setSchemaEditing(true);
        setTab('schema');
        remember(latest.current);
      }
      return;
    }
    const before = ownSchema ?? sampleSchema;
    const sample = ddl.trim() === sampleSchema.trim();
    setOwnSchema(sample ? undefined : ddl);
    chipSchema.current = chip && !sample ? ddl : undefined;
    customRef.current = !sample;
    setSchemaFailure(undefined);
    setSchemaEditing(false);
    if (edit) setSchemaMarks((x) => ({ marks: changes(before, ddl), n: x.n + 1 }));
    catalog.current = m.catalog;
    editor.current?.setCatalog(m.catalog);
    // The types of the schema before are gone: an example's from the build on the sample, else `…`
    // until the worker's answer, which it is already working on.
    const built = sample ? builds.find((e) => e.sql === latest.current) : undefined;
    setResult(built?.result ?? nothing(latest.current));
    setGood(built?.result ?? nothing(latest.current));
    if (sample) {
      schemaParam.current = undefined;
      remember(latest.current);
    } else if (!fromLink) {
      void encodeSchema(ddl).then((value) => {
        if (schemaSent.current.ddl !== ddl) return;
        schemaParam.current = value;
        remember(latest.current);
      });
    }
  };

  // The schema's editor, while the reader edits the schema: it opens on the schema shown, or the DDL a link failed with.
  useEffect(() => {
    const parent = schemaEditorElement.current;
    if (!schemaEditing || !parent || !loaded.current) return;
    const { editor: e, core } = loaded.current;
    const ed = e.createSchemaEditor(parent, schemaDraft.current ?? ownSchema ?? sampleSchema, core, (text) => sendSchema(worker.current, text));
    schemaDraft.current = undefined;
    schemaEditor.current = ed;
    ed.setDiagnostics(schemaDiagnostics(schemaFailure));
    requestAnimationFrame(() => {
      ed.view.requestMeasure();
      ed.view.focus();
    });
    return () => {
      ed.view.destroy();
      schemaEditor.current = undefined;
    };
  }, [schemaEditing, highlight]); // eslint-disable-line react-hooks/exhaustive-deps

  const pick = (e: Example) => {
    armed.current = false;
    seen.current = undefined;
    setMarks((x) => ({ n: x.n }));
    setTouched(true);
    setBase(e.slug);
    setTab('query');
    // A schema an edit's chip made belongs to the example it was offered for.
    if ((chipSchema.current !== undefined && ownSchema === chipSchema.current) || (applying && schemaSent.current.chip)) sendSchema(worker.current, sampleSchema);
    if (editor.current) {
      editor.current.setText(e.sql);
      armed.current = false;
      if (!matchMedia('(pointer: coarse)').matches) editor.current.view.focus();
    } else {
      latest.current = e.sql;
      setSql(e.sql);
      setResult(custom ? nothing(e.sql) : e.result);
      setGood(custom ? nothing(e.sql) : e.result);
      setExample(e.slug);
      worker.current?.postMessage({ sql: e.sql });
      remember(e.sql);
    }
  };

  // An edit's chip: the query's or the schema's text with the edit made, or undone where it is made.
  const schemaText = ownSchema ?? (linkLoading ? linkDdl : undefined) ?? (typeof data.schema === 'string' ? data.schema : undefined);
  const schemaNow = schemaText ?? sampleSchema;
  const edits = (data.edits ?? []).filter((e) => e.example === base);
  // What an edit acts on: its example's query as written, or the sample schema; and the text it reads now.
  const original = (edit: Edit) => (edit.target === 'query' ? data.examples.find((e) => e.slug === edit.example)?.sql ?? '' : sampleSchema);
  const reading = (edit: Edit) => (edit.target === 'query' ? sql : schemaNow);
  const chip = (edit: Edit) => {
    setTouched(true);
    const next = toggle(edit, original(edit), reading(edit));
    if (next === undefined) return;
    armed.current = true;
    // A chip's schema is the sample with its edit made, which picking another example puts back.
    if (edit.target === 'schema') return sendSchema(worker.current, next, true, true);
    if (editor.current) editor.current.setText(next);
    else {
      latest.current = next;
      setSql(next);
      const built = custom ? undefined : builds.find((x) => x.sql === next);
      setResult(built?.result ?? nothing(next));
      setGood(built?.result ?? nothing(next));
      worker.current?.postMessage({ sql: next });
      remember(next);
    }
  };

  // An empty editor has no types to show, only a dash in their place.
  const blank = sql.trim() === '';
  // The types shown: the statement's own, or while it has an error the last good ones, dimmed. A
  // statement the build typed shows those until the tab's own answer replaces them, and any other's
  // are highlighted once the highlighter has loaded.
  const failing = result.diagnostics.length > 0;
  const shown = failing ? good : result;
  const built = custom ? undefined : builds.find((e) => e.result === shown);
  const typeLines = (text: string | undefined, fromBuild: Token[][] | undefined) => (built ? fromBuild : text && highlight ? highlight.fn(text, 'ts') : undefined);
  const params = typeLines(shown.params, built?.params);
  const returns = typeLines(shown.returns, built?.returns);
  const json = useMemo(() => (shown.descriptor ? descriptorJson(shown.descriptor) : undefined), [shown]);
  const jsonLines = json === undefined ? undefined : highlight ? highlight.fn(json, 'ts') : plain(json);
  const initialLines = data.examples.find((e) => e.sql === sql)?.sqlTokens ?? plain(sql);
  const schemaLines = schemaText === undefined ? (data.schema as Token[][]) : highlight ? highlight.fn(schemaText, 'sql') : plain(schemaText);
  const dim = useMemo(() => readLines(schemaNow, sql), [schemaNow, sql]);

  // What changed in the types since the reader's last look, flashed: on an edit or a chip, never on a picked example.
  useEffect(() => {
    if (failing || blank || !shown.returns) return;
    const now: Shown = { params: shown.params ?? 'void', returns: shown.returns, json };
    const before = seen.current;
    seen.current = now;
    if (!armed.current || !before) return;
    const next = {
      params: changes(before.params, now.params),
      returns: changes(before.returns, now.returns),
      json: before.json !== undefined && now.json !== undefined ? changes(before.json, now.json) : undefined,
    };
    if (next.params.size || next.returns.size || next.json?.size) setMarks((x) => ({ ...next, n: x.n + 1 }));
  }, [shown, json]); // eslint-disable-line react-hooks/exhaustive-deps

  // A picked example's tables in view in the schema: the first line the query reads, near the pane's top.
  useEffect(() => {
    const pane = schemaScroll.current;
    if (!pane || !dim) return;
    const lines = schemaNow.split('\n');
    const at = lines.findIndex((_, n) => !dim(n));
    const top = at * SCHEMA_LINE;
    // Only where it is out of view: a table already on screen stays where the reader saw it.
    if (at >= 0 && (top < pane.scrollTop || top > pane.scrollTop + pane.clientHeight - 4 * SCHEMA_LINE)) pane.scrollTo({ top: Math.max(0, top - SCHEMA_LINE), behavior: 'smooth' });
  }, [base, tab]); // eslint-disable-line react-hooks/exhaustive-deps

  // The docs' playground links its page, which opens this query and schema, and names its sample schema without
  // spelling it out; `reylo play`'s page is on this machine alone, so the issue carries the project's schema instead.
  const report = () => reportUrl(github, sql, schemaEditable && !custom ? undefined : schemaText, shown, schemaEditable ? pageLink(sql) : undefined);

  // The other view of the types, with nothing flashing: what an edit changed was shown in the view it was made in.
  const showAs = (next: 'ts' | 'json') => {
    setView(next);
    setMarks((x) => ({ n: x.n + 1 }));
  };

  const featured = (data.featured ?? []).map((slug) => data.examples.find((e) => e.slug === slug)).filter((e): e is Example => !!e);
  // The example the query is, as written: the one the page opens on counts, though the address doesn't name it.
  const current = example ?? data.examples.find((e) => e.sql === sql)?.slug;
  const inStrip = featured.some((e) => e.slug === current);
  const ready = status.kind === 'ready';
  const live = !built && shown.ms > 0 && !failing && !blank;
  // The JSON view where the answers carry a descriptor: the docs' worker and build, never `reylo play`'s server.
  const hasJson = data.examples.some((e) => e.result.descriptor !== undefined) || shown.descriptor !== undefined;

  return (
    <div id="nd-page" className="play" data-tab={tab}>
      {schemaEditable && <script dangerouslySetInnerHTML={{ __html: schemaLinkScript }} />}
      <header className="play-bar">
        <a href={home} className="play-brand" aria-label="Reylo">
          <Wordmark className="play-wordmark" />
        </a>
        <StatusLine status={status} labels={labels} />
        {pitch && <p className="play-pitch">{pitch}</p>}
        <span className="play-grow" />
        <nav className="play-nav">
          <button type="button" className="play-nav-link" aria-haspopup="dialog" onClick={() => setAboutOpen(true)}>
            About
          </button>
          <button type="button" className="play-nav-link" aria-haspopup="dialog" onClick={() => setApiOpen(true)}>
            API
          </button>
          <a href={home} className="play-nav-link">
            Docs
          </a>
          <a href={github} aria-label="GitHub" title="GitHub" className="play-icon-button">
            <Icon d={GITHUB} />
          </a>
          <ThemeButton theme={theme} />
        </nav>
      </header>
      <ApiDialog api={api} open={apiOpen} onClose={() => setApiOpen(false)} />
      <AboutDialog about={about} open={aboutOpen} onClose={() => setAboutOpen(false)} />
      {data.examples.length > 0 && (
        <nav className="play-strip" aria-label="Examples">
          <span className="play-label play-strip-label">Examples</span>
          <div className="play-pills">
            {featured.map((e) => (
              <button key={e.slug} type="button" className="play-pill" aria-pressed={e.slug === current} onClick={() => pick(e)}>
                <span className="play-ink">{e.title}</span>
              </button>
            ))}
          </div>
          <ExamplePicker examples={data.examples} current={current} label={!inStrip && current ? data.examples.find((e) => e.slug === current)!.title : 'All examples'} onPick={pick} />
        </nav>
      )}
      <main className="play-main">
        <section className="play-pane play-schema-pane" aria-label="Schema">
          <div className="play-pane-head">
            <Tabs tab={tab} onTab={setTab} />
            <span className="play-label play-pane-label">Schema</span>
            {custom && !schemaEditing && <span className="play-schema-tag">Yours</span>}
            <span className="play-grow" />
            {schemaEditable && !schemaEditing && (
              <>
                {ownSchema !== undefined && (
                  <button type="button" className="play-button play-button-plain" disabled={applying} onClick={() => sendSchema(worker.current, sampleSchema, true)}>
                    Reset to sample
                  </button>
                )}
                <button type="button" className="play-button" disabled={!editing || linkLoading} onClick={() => setSchemaEditing(true)}>
                  <Icon d={EDIT} size={14} />
                  Edit
                </button>
              </>
            )}
            {schemaEditing && (
              <>
                <button
                  type="button"
                  className="play-button play-button-plain"
                  onClick={() => {
                    setSchemaEditing(false);
                    setSchemaFailure(undefined);
                  }}
                >
                  Cancel
                </button>
                <button type="button" className="play-button play-button-primary" disabled={applying} title={/Mac|iP/.test(navigator.platform) ? 'Apply (⌘↵)' : 'Apply (Ctrl+Enter)'} onClick={() => schemaEditor.current && sendSchema(worker.current, schemaEditor.current.text())}>
                  {applying ? 'Applying…' : 'Apply'}
                </button>
              </>
            )}
          </div>
          {schemaFailure && (
            <p className="play-schema-error" role="alert">
              <span className="play-dot" aria-hidden="true" />
              <span>
                {schemaFailure.line ? `Line ${schemaFailure.line}: ` : ''}
                {schemaFailure.message}
                <span className="play-schema-kept">{ownSchema !== undefined ? 'Your previous schema is still loaded.' : 'The sample schema is still loaded.'}</span>
              </span>
            </p>
          )}
          {schemaEditing ? (
            <div
              className="play-scroll play-editor play-schema-editor"
              onPointerDown={(e) => {
                const view = schemaEditor.current?.view;
                if (!view || view.contentDOM.contains(e.target as Node)) return;
                e.preventDefault();
                view.focus();
                const at = view.posAtCoords({ x: e.clientX, y: e.clientY });
                view.dispatch({ selection: { anchor: at ?? view.state.doc.length } });
              }}
            >
              <Code className="play-code">
                <div ref={schemaEditorElement} className="play-editor-host" />
              </Code>
            </div>
          ) : (
            <div className="play-scroll play-schema-scroll" ref={schemaScroll} data-applying={applying || undefined} data-linked={(linkLoading && linkDdl !== undefined) || undefined}>
              <Code key={schemaMarks.n} lines={schemaLines} marks={schemaMarks.marks} dim={dim} />
            </div>
          )}
        </section>
        <section className="play-pane play-query" aria-label="Query">
          <div className="play-pane-head">
            <Tabs tab={tab} onTab={setTab} />
            <span className="play-label play-pane-label">Query</span>
          </div>
          <div
            className="play-scroll play-editor"
            onPointerDown={(e) => {
              // Below the last line, or beside the code: the editor takes the click, at the end.
              const view = editor.current?.view;
              if (!view || view.contentDOM.contains(e.target as Node)) return;
              e.preventDefault();
              view.focus();
              const at = view.posAtCoords({ x: e.clientX, y: e.clientY });
              view.dispatch({ selection: { anchor: at ?? view.state.doc.length } });
            }}
          >
            <Code className="play-code">
              {/* The query as the build drew it, until the editor takes its place in a host React never fills. */}
              {!editing && <Lines lines={initialLines} />}
              <div ref={editorElement} className="play-editor-host" hidden={!editing} />
            </Code>
          </div>
          {edits.length > 0 && (
            <div className="play-edits" role="group" aria-label="Try an edit">
              <span className="play-label">Try an edit</span>
              {edits.map((edit, n) => {
                const on = isOn(edit, original(edit), reading(edit));
                const unusable = toggle(edit, original(edit), reading(edit)) === undefined || (edit.target === 'schema' && (!schemaEditable || !ready || applying || schemaEditing || linkLoading));
                return (
                  <button key={edit.label} type="button" className="play-chip" aria-pressed={on} disabled={unusable} data-nudge={(n === 0 && ready && !touched) || undefined} onClick={() => chip(edit)}>
                    {edit.target === 'schema' && <Icon d={TABLE} size={13} />}
                    <span className="play-ink">{edit.label}</span>
                  </button>
                );
              })}
            </div>
          )}
        </section>
        <aside className="play-pane play-side" aria-label="Inferred types">
          <div className="play-pane-head play-types-head">
            {hasJson && <div className="play-tabs" role="group" aria-label="Types as">
              <button type="button" className="play-tab" aria-pressed={view === 'ts'} onClick={() => showAs('ts')}>
                TypeScript
              </button>
              <button type="button" className="play-tab" aria-pressed={view === 'json'} onClick={() => showAs('json')}>
                JSON
              </button>
            </div>}
            {!hasJson && <span className="play-label">Types</span>}
            <span className="play-grow" />
            {live && (
              <span className="play-ms" key={shown.sql} title="How long Reylo took to infer these types, in this tab">
                {timing(shown.ms)}
              </span>
            )}
          </div>
          <div className="play-scroll play-types" data-stale={failing || undefined} data-built={built ? '' : undefined}>
            {view === 'ts' ? (
              <>
                <div className="play-row">
                  <span className="play-label">Params</span>
                  {blank ? <p className="play-none">—</p> : shown.params === undefined ? <Code key={`p${marks.n}`} lines={voidLines} marks={marks.params} /> : params ? <Code key={`p${marks.n}`} lines={params} marks={marks.params} /> : <p className="play-none">…</p>}
                </div>
                <div className="play-row">
                  <span className="play-label">Returns</span>
                  {blank ? <p className="play-none">—</p> : returns ? <Code key={`r${marks.n}`} lines={returns} marks={marks.returns} /> : <p className="play-none">…</p>}
                </div>
              </>
            ) : (
              <div className="play-row">
                {blank ? <p className="play-none">—</p> : jsonLines ? <Code key={`j${marks.n}`} lines={jsonLines} marks={marks.json} /> : <p className="play-none">…</p>}
                <p className="play-json-note">
                  The same inferred types as JSON in <a href="https://reylo.dev/docs/typedefs">Reylo Type Defs</a>.
                </p>
              </div>
            )}
            {failing && (
              <p className="play-types-error">
                <span className="play-dot" aria-hidden="true" />
                Types update when the error is fixed
              </p>
            )}
          </div>
          {/* At the pane's bottom left, under the scrolling types. */}
          {!blank && !failing && shown.returns !== undefined && (
            <p className="play-report">
              {/* The issue's text is written as the link is followed, from the query, schema and types shown then. */}
              <a
                href={`${github}/issues/new`}
                target="_blank"
                rel="noopener"
                onPointerDown={(e) => (e.currentTarget.href = report())}
                onFocus={(e) => (e.currentTarget.href = report())}
              >
                Wrong type? Report it
                <Icon d={OUT} size={12} />
              </a>
            </p>
          )}
        </aside>
      </main>
    </div>
  );
}

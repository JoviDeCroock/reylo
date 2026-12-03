import { useEffect, useState, type ReactNode } from 'react';
import { CompareTable } from './compare-table';
import { DATABASES, HOSTS, type Logo } from './host-logos';
import { Foot, Install, Nav } from './home-chrome';
import { VARIADIC_SQUARE, VARIADIC_SQUARES } from './variadic-mark';
import { githubUrl, migrateCompareUrl, migrateDocsUrl } from '@/lib/layout.shared';

/**
 * Reylo Migrate's landing page, at /migrate (app/routes/migrate.tsx): a hero split in half, the
 * words on the left and the first edit playing on the right, then one row per feature, its words on one side and a terminal or an editor playing it
 * on the other, the sides alternating. Every line a terminal prints is the docs' own
 * (content/docs/migrate.mdx), and the docs are a page of their own, at /docs/migrate. The players
 * run on timers from the moment the page loads; nothing here reads the scroll position.
 */
export function MigrateLanding({ stars, agentPrompt }: { stars?: number; agentPrompt?: string }) {
  return (
    <div className="ml rh">
      <Nav
        stars={stars}
        links={[
          ['Docs', migrateDocsUrl],
          ['Comparison', migrateCompareUrl],
          ['Blog', '/blog'],
        ]}
      />

      <header className="ml-hero rh-hero-split">
        <div className="ml-hero-words">
          <h1 className="ml-h1 rh-h1 ml-h1-migrate">
            <span>SQL-first</span> <em>schema and migrations.</em>
          </h1>
          <p className="ml-lede">Model your schema in <code>schema.sql</code>. Generate migrations, or write your own. Works on Postgres, MySQL, SQLite, and SQL Server (preview).</p>
          <Install docs={migrateDocsUrl} agentPrompt={agentPrompt} />
        </div>
        <div className="ml-hero-visual">
          <SchemaToMigration />
        </div>
      </header>

      <MigrateRows />

      <section className="ml-table">
        <h2>Compared with other migration tools</h2>
        <p>Hover a cross to see why.</p>
        <CompareTable set="migrate" />
      </section>

      <section className="ml-end">
        <h2>Ship faster with Reylo</h2>
        <Install centered docs={migrateDocsUrl} />
      </section>

      <Foot
        links={[
          ['Docs', migrateDocsUrl],
          ['CLI', '/docs/migrate/cli'],
          ['Comparison', migrateCompareUrl],
          ['Reylo', '/'],
          ['GitHub', githubUrl],
          ['npm', 'https://www.npmjs.com/package/reylo'],
        ]}
      />
    </div>
  );
}

/**
 * One row per feature, numbered in order, the sides alternating. `hosts: false` leaves out the row of
 * databases and hosts, for a page that shows them once already (components/home-landing.tsx).
 */
export function MigrateRows({ hosts = true }: { hosts?: boolean }) {
  const rows: { title: ReactNode; visual: ReactNode; body: ReactNode }[] = [
    {
      title: 'Use the full power of your database',
      visual: <SchemaKinds />,
      body: <p>No lossy or limited DSLs. Declare views, functions, triggers, policies, checks, computed columns, and more.</p>,
    },
    {
      title: 'Fast iteration loops',
      visual: <Term lines={PUSH} />,
      body: (
        <p>
          Push <code>schema.sql</code> to your development database on every save. Then generate a migration once you're done iterating on schema.
        </p>
      ),
    },
    {
      title: 'The most advanced cross-dialect diff engine',
      visual: <DialectMigrations />,
      body: (
        <p>
          Edit <code>schema.sql</code>, then generate a migration with one command. Editable as needed.
        </p>
      ),
    },
    {
      title: 'Explicit disambiguation',
      visual: <Term lines={RENAMES} />,
      body: (
        <p>
          When schema changes are ambiguous, Reylo asks you for clarification. Use <code>--drop</code> or <code>--rename</code> to disambiguate.
        </p>
      ),
    },
    {
      title: (
        <>
          Linear history <span className="ml-keep">via <code>reylo.lock</code></span>
        </>
      ),
      visual: <LockFile />,
      body: (
        <p>
          Enforce linear migration history in Git with the <code>reylo.lock</code> lockfile.
        </p>
      ),
    },
    {
      title: 'Soundness guaranteed',
      visual: <Term lines={HAND_CHANGE} />,
      body: <p>Checksums in the lockfile prevent edited or reordered migrations. Untracked schema changes are detected and flagged.</p>,
    },
    {
      title: 'Introspect anytime',
      visual: <Term lines={INTROSPECT} sql />,
      body: <p>Introspect the current database schema anytime in readable SQL.</p>,
    },
    {
      title: 'Schemaless mode',
      visual: <Schemaless />,
      body: (
        <p>
          For a DDL-first experience, just delete <code>schema.sql</code>. You (or your agents) can write raw DDL migrations.
        </p>
      ),
    },
    {
      title: 'Lock-free mode',
      visual: <Term lines={LOCK_FREE} />,
      body: <p>For faster iteration, delete the lockfile. Unapplied migrations are run in lexicographic order. Reylo automatically prevents any ordering-dependent schema drift.</p>,
    },
    ...(hosts
      ? [
          {
            title: 'Works with your database',
            visual: <Hosts />,
            body: <p>Works with Postgres, MySQL, SQLite, and SQL Server (preview)—and all major database hosts and backends.</p>,
          },
        ]
      : []),
    {
      title: 'Switch easily',
      visual: <Term lines={INIT} />,
      body: (
        <p>
          One command introspects your current schema, generates <code>schema.sql</code>, and creates your initial <code>migrations/init.sql</code>.
        </p>
      ),
    },
  ];
  return rows.map((r, i) => (
    <Row key={i} n={i + 1} title={r.title} visual={r.visual} flip={i % 2 === 1}>
      {r.body}
    </Row>
  ));
}

/** Variadic's mark: its squares, in their own colours. */
export function VariadicMark() {
  return (
    <svg viewBox="90 90 332 332" aria-hidden="true">
      {VARIADIC_SQUARES.map((q) => (
        <rect key={`${q.x},${q.y}`} x={q.x} y={q.y} width={VARIADIC_SQUARE.size} height={VARIADIC_SQUARE.size} rx={VARIADIC_SQUARE.rx} fill={q.fill} />
      ))}
    </svg>
  );
}

/** A star count as GitHub writes it: 1.6k from a thousand on. */
export function starCount(n: number): string {
  return n < 1000 ? String(n) : `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k`;
}

export function GitHubIcon() {
  return (
    <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8z" />
    </svg>
  );
}

/** A feature: its number, in the accent, its name and a sentence or two, beside what it does. `flip` puts the words on the right. */
export function Row({ n, title, visual, flip, children }: { n: number; title: ReactNode; visual: ReactNode; flip?: boolean; children: ReactNode }) {
  return (
    <section className={flip ? 'ml-row ml-flip' : 'ml-row'}>
      <div className="ml-row-text">
        <span className="ml-num">{String(n).padStart(2, '0')}</span>
        <h2>{title}</h2>
        {children}
      </div>
      <div className="ml-row-visual">{visual}</div>
    </section>
  );
}

export function stillPlease(): boolean {
  return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
}

/** A terminal session, line by line: a `$ ` line is typed, any other printed, and `#edit` is the moment the editor beside it changes. */
type Script = readonly string[];

type Line = { prompt: boolean; text: string; cursor?: boolean };

/** A script's directive: `#edit` changes the editor beside the terminal, `#spin <text>` shows a spinner over the output that follows it. */
const directive = (l: string) => l === '#edit' || l.startsWith('#spin ');

/** Every line of a session at once: what the page renders first, and what a reader who asked for less motion keeps. */
const finished = (script: Script): Line[] => script.filter((l) => !directive(l)).map((l) => (l.startsWith('$ ') ? { prompt: true, text: l.slice(2) } : { prompt: false, text: l }));

const SPINNER = '⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏';

/**
 * Plays a script on timers, as a terminal shows it: the prompt and its cursor waiting, a command typed
 * at it, a moment, the command's whole output at once (after a spinner where the script asks for one),
 * and the next prompt with it; a pause, and again.
 */
function usePlayer(script: Script, onEdit?: (edited: boolean) => void): Line[] {
  const [lines, setLines] = useState<Line[]>(() => finished(script));
  useEffect(() => {
    if (stillPlease()) return;
    let alive = true;
    const sleep = (ms: number) => new Promise<void>((resolve, reject) => setTimeout(() => (alive ? resolve() : reject(new Error('stopped'))), ms));
    const prompt: Line = { prompt: true, text: '', cursor: true };
    // The output after command line k, up to the next command, edit or the end, printed in one go
    // with the next prompt. Returns the last line used.
    const output = async (k: number): Promise<number> => {
      let j = k + 1;
      const spin = script[j]?.startsWith('#spin ') ? script[j++].slice(6) : null;
      const start = j;
      while (j < script.length && !script[j].startsWith('$ ') && !directive(script[j])) j++;
      if (spin) {
        for (let f = 0; f < 18; f++) {
          const frame = `${SPINNER[f % SPINNER.length]} ${spin}`;
          setLines((ls) => [...(f === 0 ? ls : ls.slice(0, -1)), { prompt: false, text: frame }]);
          await sleep(80);
        }
        setLines((ls) => ls.slice(0, -1));
      } else {
        await sleep(start < j ? 260 : 120);
      }
      const printed = script.slice(start, j).map((text): Line => ({ prompt: false, text }));
      setLines((ls) => [...ls, ...printed, prompt]);
      return j - 1;
    };
    (async () => {
      for (;;) {
        onEdit?.(false);
        setLines([prompt]);
        await sleep(700);
        for (let k = 0; k < script.length; k++) {
          const l = script[k];
          if (l === '#edit') {
            await sleep(500);
            onEdit?.(true);
          } else if (l.startsWith('$ ')) {
            const text = l.slice(2);
            await sleep(450);
            for (let i = 1; i <= text.length; i++) {
              await sleep(24 + Math.random() * 40);
              const typed = text.slice(0, i);
              setLines((ls) => [...ls.slice(0, -1), { prompt: true, text: typed, cursor: true }]);
            }
            await sleep(350);
            setLines((ls) => [...ls.slice(0, -1), { prompt: true, text }]);
            k = await output(k);
          }
        }
        await sleep(5000);
      }
    })().catch(() => {});
    return () => {
      alive = false;
    };
    // The script and its callback are module constants and a state setter, the same on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return lines;
}

/** A printed line in the CLI's colours: ✓ and + green, ✗ and - red, !, ↺ and ~ yellow; a » note, the lead over a command (an indented line from a capital to a colon) and a diff's `---` and `+++` headers dim whole; the command on its own line cyan; the words a ~ line changes in place, written as the CLI writes them where colour is off (`[-title-]{+heading+}`), highlighted red and green. */
function paint(line: string): ReactNode {
  const changed = line.match(/^(\s*)~ (.*)$/);
  if (changed) {
    return (
      <>
        {changed[1]}
        <span className="ml-wn">~</span>{' '}
        {changed[2].split(/(\[-.*?-\]|\{\+.*?\+\})/).map((part, i) =>
          i % 2 ? (
            <span key={i} className={part.startsWith('[') ? 'ml-rm' : 'ml-ad'}>
              {part.slice(2, -2)}
            </span>
          ) : (
            part
          ),
        )}
      </>
    );
  }
  if (/^\s*» /.test(line) || /^\s+[A-Z].*:$/.test(line) || /^\s+(---|\+\+\+) /.test(line)) return <span className="ml-mu">{line}</span>;
  const m = line.match(/^(\s*)(✓|✗|!|\+|-|↺)(\s.*)?$/);
  if (m) {
    const cls = m[2] === '✓' || m[2] === '+' ? 'ml-ok' : m[2] === '✗' || m[2] === '-' ? 'ml-er' : 'ml-wn';
    return (
      <>
        {m[1]}
        <span className={cls}>{m[2]}</span>
        {m[3]}
      </>
    );
  }
  if (/^\s+(reylo|mv) /.test(line)) return <span className="ml-cy">{line}</span>;
  // A line of flags to pick from: each flag cyan, the `or` between them plain.
  if (/^\s+--/.test(line)) return line.split(/(\s+or\s+)/).map((part, i) => (i % 2 ? part : <span key={i} className="ml-cy">{part}</span>));
  if (line === 'Nothing was changed.') return <span className="ml-mu">{line}</span>;
  return line;
}

/** A terminal: the session so far, over the whole session drawn invisibly, which holds the window at its final height as it plays. */
/** The SQL words `reylo db introspect` colours in a terminal (reylosql/reylo#309): keywords cyan, types yellow, names plain. */
const SQL_KEYWORDS = new Set(['create', 'table', 'not', 'null', 'constraint', 'primary', 'key', 'alter', 'add', 'column', 'unique', 'references']);
const SQL_TYPES = new Set(['integer', 'bigint', 'text', 'boolean']);

/** A line of SQL a command printed, coloured as the CLI colours it. */
function paintSql(line: string): ReactNode {
  return line.split(/(\b[a-z_]+\b)/).map((t, i) => (SQL_KEYWORDS.has(t) ? <span key={i} className="ml-cy">{t}</span> : SQL_TYPES.has(t) ? <span key={i} className="ml-wn">{t}</span> : t));
}

/** A spinner's frame: the braille in the CLI's cyan, before what it says. */
const paintSpin = (line: string): ReactNode => (
  <>
    <span className="ml-cy">{line[0]}</span>
    {line.slice(1)}
  </>
);

function TermWindow({ lines, script, className, sql }: { lines: Line[]; script: Script; className?: string; sql?: boolean }) {
  const out = (text: string) => (SPINNER.includes(text[0] ?? ' ') ? paintSpin(text) : sql ? paintSql(text) : paint(text));
  // A line too long for the window wraps under its own text, past its indent and its mark, as the
  // CLI's lines read: a command's continuation under the command, a refusal's under its title.
  const hang = (l: Line) => `${l.prompt ? 2 : (l.text.match(/^ */)?.[0].length ?? 0) + 2}ch`;
  const draw = (ls: Line[]) =>
    ls.map((l, i) => (
      <div key={i} className="ml-ln" style={{ paddingLeft: hang(l), textIndent: `-${hang(l)}` }}>
        {l.prompt ? <span className="ml-ps">$ </span> : null}
        {l.prompt ? <span className="ml-c">{l.text}</span> : out(l.text)}
        {l.cursor ? <span className="ml-cur" /> : null}
      </div>
    ));
  return (
    <div className={className ? `ml-win ml-terminal ${className}` : 'ml-win ml-terminal'} aria-hidden="true">
      <div className="ml-bar">
        <span className="ml-dots">
          <i />
          <i />
          <i />
        </span>
        ~/app
      </div>
      <pre className="ml-term">
        <div className="ml-hold">{draw([...finished(script), { prompt: true, text: '' }])}</div>
        <div className="ml-live">{draw(lines)}</div>
      </pre>
    </div>
  );
}

/** A terminal playing a script; `sql` colours what it prints as SQL. */
function Term({ lines, sql }: { lines: Script; sql?: boolean }) {
  return <TermWindow lines={usePlayer(lines)} script={lines} sql={sql} />;
}

/** A column replaced by one of another type, asked about with no flag, then again with `--rename`, as the docs show it (content/docs/migrate-usage.mdx). */
const RENAMES: Script = [
  '$ reylo migrate new rename_title',
  "✗ This migration can't tell a rename from a new column",
  '',
  '    - column posts.title character varying(100)',
  '    + column posts.heading character varying(200)',
  '',
  '  To rename the column, keeping its rows:',
  '    reylo migrate new rename_title --rename posts.title=heading',
  '  To drop the column and its data, and add a new one:',
  '    reylo migrate new rename_title --drop posts.title',
  '',
  'Nothing was changed.',
  '$ reylo migrate new rename_title --rename posts.title=heading',
  '✓ Wrote reylo/migrations/20261104150000_rename_title.sql',
  '  ~ column posts.title → heading',
];

/** With no schema.sql: DDL run on the database, the migration written from what it changed (`#edit` fills the editor above), and the migration recorded as run. */
const SCHEMALESS: Script = [
  "$ reylo run 'alter table users add column bio text'",
  '✓ alter table users add column bio text',
  '$ reylo migrate new add_bio',
  '✓ Wrote reylo/migrations/20261104140347_add_bio.sql',
  '#edit',
  '$ reylo migrate dev',
  'Applying to postgres://localhost:5432/app',
  '  + 20261104140347_add_bio.sql  recorded: already in place',
  '✓ Wrote reylo/reylo.lock',
];

/** What reylo printed for one Postgres table, after the spinner an interactive terminal shows while it reads (reylosql/reylo#309). */
const INTROSPECT: Script = [
  '$ reylo db introspect',
  '#spin Introspecting postgres://localhost:5432/app',
  'create table users (',
  '  id integer not null,',
  '  email text not null,',
  '  bio text,',
  '  constraint users_pkey primary key (id)',
  ');',
];

/** Lock-free: a migration that sorts before one the database ran is refused, then runs once it's given a later name. */
const LOCK_FREE: Script = [
  '$ reylo migrate deploy',
  '✗ Migration 20261105080000_no_nick.sql comes before 20261105090000_nick.sql, which this database already ran',
  '  A fresh database, which runs them in name order, ends with a different schema:',
  '',
  '    --- this database',
  '    +++ a fresh database',
  '    + column users.nick text',
  '',
  '  Give it a later name, so that every database runs it after 20261105090000_nick.sql:',
  '    mv reylo/migrations/20261105080000_no_nick.sql reylo/migrations/20261105090001_no_nick.sql',
  '',
  'Nothing was changed.',
  '$ mv reylo/migrations/20261105080000_no_nick.sql reylo/migrations/20261105090001_no_nick.sql',
  '$ reylo migrate deploy',
  'Applying to postgres://db.example.com/app',
  '  ✓ 20261105090001_no_nick.sql  applied · 9 ms',
  '✓ Applied 1 migration',
];

const PUSH: Script = [
  '$ reylo db push',
  'Pushing reylo/schema.sql to postgres://localhost:5432/app',
  '  + alter table users add column nick text;',
  '✓ This database matches reylo/schema.sql',
  '$ reylo migrate new add_nick',
  '✓ Wrote reylo/migrations/20261104150000_add_nick.sql',
  '  + column users.nick',
];

const HAND_CHANGE: Script = [
  '$ reylo migrate deploy',
  '✗ This database was changed outside its migrations',
  '',
  '  + column users.hotfix bigint',
  '',
  '  If a migration makes this change, record it here without running it:',
  '    reylo migrate history push',
  '  If none does, write one and run it in development, then record it here:',
  '    reylo migrate new <name>',
  '    reylo migrate dev',
  '    reylo migrate history push',
  '',
  'Nothing was changed.',
];

const INIT: Script = [
  '$ reylo migrate init',
  '✓ Initialized reylo/ from postgres://localhost:5432/app',
  '  reylo/',
  "  ├── schema.sql          this database's schema",
  '  ├── migrations/',
  '  │   └── init.sql        same schema, recorded as run here',
  '  └── reylo.lock          the order the migrations run in',
];

const MIGRATE: Script = [
  '#edit',
  '$ reylo migrate new add_bio',
  '✓ Wrote reylo/migrations/20261104140347_add_bio.sql',
  '$ reylo migrate dev',
  'Applying to postgres://localhost:5432/app',
  '  ✓ 20261104140347_add_bio.sql  applied · 4 ms',
  '✓ Wrote reylo/reylo.lock',
];

const kw = (s: string) => <span className="ml-kw">{s}</span>;
const ty = (s: string) => <span className="ml-ty">{s}</span>;

export function FileIcon() {
  return (
    <svg viewBox="0 0 16 16">
      <path d="M4.5 1.75h4.75l3.25 3.25v8.5a.75.75 0 0 1-.75.75h-7.25a.75.75 0 0 1-.75-.75v-11a.75.75 0 0 1 .75-.75z M9.25 1.75v3.25h3.25" />
    </svg>
  );
}

/** schema.sql gains a column, and the terminal under it writes and runs its migration. */
function SchemaToMigration() {
  const [edited, setEdited] = useState(true);
  const lines = usePlayer(MIGRATE, setEdited);
  return (
    <div className="ml-pair">
      <div className="ml-win ml-editor" aria-hidden="true">
        <div className="ml-bar">
          <FileIcon />
          reylo/schema.sql
        </div>
        <pre className="ml-code">
          <span className="ml-l" data-g=" ">
            {kw('create table')} users (
          </span>
          <span className="ml-l" data-g=" ">
            {'  id '}
            {ty('integer')} {kw('primary key')},
          </span>
          <span className={edited ? 'ml-l ml-del' : 'ml-l'} data-g={edited ? '-' : ' '}>
            {'  email '}
            {ty('text')} {kw('not null')}
          </span>
          <span className={edited ? 'ml-l ml-add' : 'ml-l ml-pending'} data-g="+">
            {'  email '}
            {ty('text')} {kw('not null')},
          </span>
          <span className={edited ? 'ml-l ml-add' : 'ml-l ml-pending'} data-g="+">
            {'  bio '}
            {ty('text')}
          </span>
          <span className="ml-l" data-g=" ">
            );
          </span>
        </pre>
      </div>
      <TermWindow lines={lines} script={MIGRATE} className="ml-under" />
    </div>
  );
}

/** SQL as the editor windows colour it: keywords pink and types and strings yellow (`.ml-kw`, `.ml-ty`), names plain. */
const SQL_KW = new Set('create type as enum domain check value table generated always identity primary key not null unique default references on delete cascade stored index where desc view select from join is function returns trigger language begin end return before update for each row execute enable level security policy using alter add column constraint valid validate set drop insert into rename to foreign or replace'.split(' '));
const SQL_TY = new Set('text bigint integer int boolean timestamptz jsonb numeric varchar plpgsql tinyint nvarchar bit'.split(' '));

function Sql({ text }: { text: string }) {
  return text.split(/('(?:[^']|'')*'|\$\$|\b[a-z_]+\b)/).map((t, i) =>
    t.startsWith("'") ? (
      <span key={i} className="ml-ty">
        {t}
      </span>
    ) : SQL_KW.has(t) ? (
      <span key={i} className="ml-kw">
        {t}
      </span>
    ) : SQL_TY.has(t) ? (
      <span key={i} className="ml-ty">
        {t}
      </span>
    ) : (
      t
    ),
  );
}

/** What schema.sql can declare, one kind at a time, from the docs' examples. */
const KINDS: { name: string; sql: ReactNode }[] = [
  {
    name: 'Views',
    sql: (
      <>
        {kw('create view')} active_users {kw('as')}{'\n'}
        {'  '}
        {kw('select')} id, email {kw('from')} users {kw('where')} deleted_at {kw('is null')};{'\n'}
        {'\n'}
        {kw('create materialized view')} daily_signups {kw('as')}{'\n'}
        {'  '}
        {kw('select')} date_trunc({ty("'day'")}, created_at) {kw('as')} day, count(*){'\n'}
        {'  '}
        {kw('from')} users {kw('group by')} 1;
      </>
    ),
  },
  {
    name: 'Functions',
    sql: (
      <>
        {kw('create function')} slugify(t {ty('text')}) {kw('returns')} {ty('text')}{'\n'}
        {'  '}
        {kw('language')} sql {kw('immutable')} {kw('as')} {'$$'}{'\n'}
        {'    '}
        {kw('select')} lower(regexp_replace(t, {ty("'[^a-z0-9]+'")}, {ty("'-'")}, {ty("'gi'")})){'\n'}
        {'  '}
        {'$$'};
      </>
    ),
  },
  {
    name: 'Triggers',
    sql: (
      <>
        {kw('create function')} touch() {kw('returns trigger language')} plpgsql {kw('as')} {'$$'}{'\n'}
        {kw('begin')} new.updated_at := now(); {kw('return')} new; {kw('end')} {'$$'};{'\n'}
        {'\n'}
        {kw('create trigger')} users_touch {kw('before update on')} users{'\n'}
        {'  '}
        {kw('for each row execute function')} touch();
      </>
    ),
  },
  {
    name: 'Indexes',
    sql: (
      <>
        {kw('create index')} users_unverified {kw('on')} users (created_at){'\n'}
        {'  '}
        {kw('where')} verified_at {kw('is null')};{'\n'}
        {'\n'}
        {kw('create unique index')} users_email {kw('on')} users (lower(email));
      </>
    ),
  },
  {
    name: 'Policies',
    sql: (
      <>
        {kw('alter table')} documents {kw('enable row level security')};{'\n'}
        {kw('create policy')} documents_own {kw('on')} documents{'\n'}
        {'  '}
        {kw('using')} (owner_id = current_setting({ty("'app.user_id'")})::{ty('integer')});
      </>
    ),
  },
  {
    name: 'Checks',
    sql: (
      <>
        {kw('create table')} bookings ({'\n'}
        {'  '}seats {ty('integer')} {kw('not null check')} (seats {'>'} 0),{'\n'}
        {'  '}starts_at {ty('timestamptz')} {kw('not null')},{'\n'}
        {'  '}ends_at {ty('timestamptz')} {kw('not null')},{'\n'}
        {'  '}
        {kw('check')} (ends_at {'>'} starts_at){'\n'}
        );
      </>
    ),
  },
  {
    name: 'Computed',
    sql: (
      <>
        {kw('create table')} line_items ({'\n'}
        {'  '}price {ty('numeric')} {kw('not null')},{'\n'}
        {'  '}qty {ty('integer')} {kw('not null')},{'\n'}
        {'  '}total {ty('numeric')} {kw('generated always as')} (price * qty) {kw('stored')}{'\n'}
        );
      </>
    ),
  },
  {
    name: 'JSON Schema',
    sql: (
      <>
        {kw('create table')} events ({'\n'}
        {'  '}payload {ty('jsonb')} {kw('not null check')} (jsonb_matches_schema({ty("'{")}{'\n'}
        {'    '}
        {ty('"type": "object",')}
        {'\n'}
        {'    '}
        {ty('"properties": { "x": { "type": "integer" } },')}
        {'\n'}
        {'    '}
        {ty('"required": ["x"]')}
        {'\n'}
        {'  '}
        {ty("}'")}, payload)){'\n'}
        );
      </>
    ),
  },
  {
    name: 'And more',
    sql: (
      <>
        {kw('create extension if not exists')} btree_gist;{'\n'}
        {kw('create type')} mood {kw('as enum')} ({ty("'sad'")}, {ty("'ok'")}, {ty("'happy'")});{'\n'}
        {kw('create domain')} email {kw('as')} {ty('text')} {kw('check')} (value {kw('like')} {ty("'%@%'")});{'\n'}
        {kw('create type')} floatrange {kw('as range')} (subtype = {ty('float8')});{'\n'}
        {kw('create table')} rooms (room {ty('int')}, during {ty('tstzrange')},{'\n'}
        {'  '}
        {kw('exclude using')} gist (room {kw('with')} =, during {kw('with')} &&));{'\n'}
        {kw('grant select on')} active_users {kw('to')} reporting;{'\n'}
        {kw('comment on table')} users {kw('is')} {ty("'The people who sign in'")};
      </>
    ),
  },
];

/** The kinds as tabs over an editor; none turns by itself. */
function SchemaKinds() {
  const [at, setAt] = useState(0);
  return (
    <div className="ml-win ml-kinds">
      <div className="ml-bar">
        <FileIcon />
        reylo/schema.sql
      </div>
      <div className="ml-tabs" role="tablist">
        {KINDS.map((k, i) => (
          <button
            key={k.name}
            type="button"
            role="tab"
            aria-selected={i === at}
            className={i === at ? 'on' : undefined}
            onClick={() => setAt(i)}
          >
            {k.name}
          </button>
        ))}
      </div>
      <div className="ml-stack">
        {KINDS.map((k, i) => (
          <pre key={k.name} className="ml-sql" data-on={i === at || undefined}>
            {k.sql}
          </pre>
        ))}
      </div>
    </div>
  );
}

/** One edit to schema.sql: `posts.title` made required and checked, a column added, and the view over it widened; `…` marks lines left out. */
const EDIT: [gutter: ' ' | '-' | '+' | '…', text: string][] = [
  [' ', 'create table posts ('],
  ['…', ''],
  ['-', '  title text,'],
  ['+', "  title text not null check (length(title) <= 200),"],
  ['+', '  published boolean not null default false,'],
  ['…', ''],
  [' ', 'create view post_titles as'],
  ['-', '  select p.id, p.title, u.name as author'],
  ['+', '  select p.id, p.title, p.published, u.name as author'],
  ['…', ''],
]

/**
 * The migrations `reylo migrate new tighten_posts` wrote for that edit, run with reylo 0.8.1 on
 * Postgres 18, MySQL 8.4 and SQLite, where `comments` references `posts`: Postgres drops and
 * recreates the view and validates its new constraints apart, so no step blocks writes; MySQL takes
 * one statement per migration; SQLite rebuilds `posts` and the table that references it. SQL Server's,
 * for the same edit in its own types, changes the columns in place and alters the view in a batch of
 * its own.
 */
const MIGRATIONS: { name: string; files: [file: string, sql: string][] }[] = [
  {
    name: "Postgres",
    files: [
      [
        "20261121090447_tighten_posts.sql",
        "drop view post_titles;\nalter table posts add column published boolean default false not null;\nalter table posts add constraint title_not_null check (title is not null) not valid;\nalter table posts add constraint posts_title_check check (length(title) <= 200) not valid;\ncreate view post_titles as\n  select p.id, p.title, p.published, u.name as author\n  from posts p join users u on u.id = p.author_id;"
      ],
      [
        "20261121090448_tighten_posts_2.sql",
        "alter table posts validate constraint title_not_null;\nalter table posts validate constraint posts_title_check;\nalter table posts alter column title set not null;\nalter table posts drop constraint title_not_null;"
      ]
    ]
  },
  {
    name: "MySQL",
    files: [
      [
        "20261121090447_tighten_posts.sql",
        "alter table posts\n  modify column title text not null,\n  add column published tinyint(1) not null default '0',\n  add constraint posts_chk_1 check ((length(title) <= 200));"
      ],
      [
        "20261121090448_tighten_posts_2.sql",
        "create or replace view post_titles as select p.id as id, p.title as title, p.published as published, u.name as author from (posts p join users u on((u.id = p.author_id)));"
      ]
    ]
  },
  {
    name: "SQLite",
    files: [
      [
        "20261121090447_tighten_posts.sql",
        "drop view post_titles;\ncreate table new_posts (\n  id integer primary key,\n  author_id integer not null,\n  title text not null check (length(title) <= 200),\n  published boolean not null default false,\n  body text not null,\n  foreign key (author_id) references users (id)\n);\ncreate table new_comments (\n  id integer primary key,\n  post_id integer not null,\n  body text not null,\n  foreign key (post_id) references new_posts (id)\n);\ninsert into new_posts (id, author_id, title, body) select id, author_id, title, body from posts;\ninsert into new_comments (id, post_id, body) select id, post_id, body from comments;\ndrop table comments;\ndrop table posts;\nalter table new_posts rename to posts;\nalter table new_comments rename to comments;\ncreate index posts_author on posts (author_id);\ncreate view post_titles as\n  select p.id, p.title, p.published, u.name as author\n  from posts p join users u on u.id = p.author_id;"
      ]
    ]
  },
  {
    name: "SQL Server (preview)",
    files: [
      [
        "20261121090447_tighten_posts.sql",
        "alter table posts add published bit not null default ((0));\nalter table posts alter column title nvarchar(max) not null;\nalter table posts add check (len([title])<=(200));\nGO\ncreate or alter view post_titles as\n  select p.id, p.title, p.published, u.name as author\n  from posts p join users u on u.id = p.author_id;"
      ]
    ]
  }
];

/** The edit over the migration each database gets for it, as tabs: Postgres's first, another only when the reader picks it. */
function DialectMigrations() {
  const [at, setAt] = useState(0);
  return (
    <div className="ml-pair">
      <div className="ml-win ml-editor ml-edit" aria-hidden="true">
        <div className="ml-bar">
          <FileIcon />
          reylo/schema.sql
        </div>
        <pre className="ml-code">
          {EDIT.map(([g, text], i) =>
            g === '…' ? (
              <span key={i} className="ml-l ml-gap" data-g=" ">
                …
              </span>
            ) : (
              <span key={i} className={g === '-' ? 'ml-l ml-del' : g === '+' ? 'ml-l ml-add' : 'ml-l'} data-g={g}>
                <Sql text={text} />
              </span>
            ),
          )}
        </pre>
      </div>
      <div className="ml-win ml-under ml-dialects">
        <div className="ml-bar">
          <FileIcon />
          reylo/migrations/
        </div>
        <div className="ml-tabs" role="tablist">
          {MIGRATIONS.map((d, i) => (
            <button key={d.name} type="button" role="tab" aria-selected={i === at} className={i === at ? 'on' : undefined} onClick={() => setAt(i)}>
              {d.name}
            </button>
          ))}
        </div>
        <div className="ml-stack">
          {MIGRATIONS.map((d, i) => (
            <pre key={d.name} className="ml-sql" data-on={i === at || undefined}>
              {d.files.map(([file, sql], j) => (
                <span key={file}>
                  {j ? '\n\n' : ''}
                  <span className="ml-mu">-- {file}</span>
                  {'\n'}
                  <Sql text={sql} />
                </span>
              ))}
            </pre>
          ))}
        </div>
      </div>
    </div>
  );
}

/** Schemaless: the terminal that changes the database and writes the migration from it. */
function Schemaless() {
  const lines = usePlayer(SCHEMALESS);
  return <TermWindow lines={lines} script={SCHEMALESS} />;
}

/** Where Reylo Migrate runs, as each host's logo over its name. */
function Hosts() {
  const tile = (t: Logo) => (
    <span key={t.name}>
      <svg viewBox={t.viewBox} fill="currentColor" aria-hidden="true">
        {t.paths.map((d) => (
          <path key={d} d={d} />
        ))}
      </svg>
      {t.name}
    </span>
  );
  return (
    <div className="ml-hosts">{[...DATABASES, ...HOSTS].map(tile)}</div>
  );
}

/** reylo/reylo.lock after two branches each added a migration: git stops the merge on the lock, before anything deploys. */
function LockFile() {
  const line = (name: string, sum: string) => (
    <>
      {'  - '}
      {name} {ty(sum)}
      {'\n'}
    </>
  );
  return (
    <div className="ml-win" aria-hidden="true">
      <div className="ml-bar">
        <FileIcon />
        reylo/reylo.lock
      </div>
      <pre className="ml-sql ml-lock">
        {kw('schema:')} {ty('c7bf681b')}
        {'\n'}
        {kw('migrations:')}
        {'\n'}
        {line('init.sql', '1d42e07a')}
        {line('20261104120000_users.sql', 'c86e9de4')}
        {line('20261104140347_add_bio.sql', '78ad08c0')}
        {line('20261105090000_tags.sql', '3f1a9b27')}
        <span className="ml-er">{'<<<<<<< main'}</span>
        {'\n'}
        {line('20261106100000_orders.sql', '9c04e1d2')}
        <span className="ml-mu">{'======='}</span>
        {'\n'}
        {line('20261106093000_nick.sql', 'e51b7a38')}
        <span className="ml-er">{'>>>>>>> add-nick'}</span>
      </pre>
    </div>
  );
}

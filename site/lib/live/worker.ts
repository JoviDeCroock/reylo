// The playground's worker (app/routes/play.tsx): Reylo's Postgres engine and PGlite, Postgres 18
// compiled to WebAssembly, holding the main page's schema, both in the reader's tab and nowhere
// else. It loads when the page opens, then analyzes each statement it is sent
// (lib/live/analyze.ts). A statement that arrives while another is analyzed replaces any still
// waiting, so the latest text wins and typing never queues work. A schema it is sent replaces the
// one it holds, in one transaction, so DDL that fails leaves the previous schema as it was; then it
// sends what the editor completes from the new one and analyzes the last statement again.
import type { Extension, PGlite } from '@electric-sql/pglite';
import { AnswerCache, type EngineCore, type EngineIo } from '../../../src/engine-core.ts';
import pgliteWasmUrl from '../../.live/pglite.wasm?url';
import pgliteDataUrl from '../../.live/pglite-data.tar?url';
import snapshotUrl from '../../.live/postgres.tar?url';
import { analyzeStatement } from './analyze.ts';
import type { FromChannel, ToChannel } from './app.tsx';
import { instantiateEngine } from './engine.ts';
import { pgliteIo, readCatalog, replaceSchema, serverVersion } from './pg-io.ts';
import { pgJsonschemaStub } from './pg-stub.ts';

export type FromWorker = FromChannel;

// The smallest valid module: PGlite fetches initdb.wasm unless it is handed one, and a data
// directory loaded from the snapshot never runs initdb.
const EMPTY_MODULE = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);

type Loaded = { engine: EngineCore; io: EngineIo; cache: AnswerCache; pg: PGlite; version: string };

// The engine component's core modules (lib/live/engine-dir.ts), by their file names, which jco's
// output asks for by name.
const coreUrls = Object.fromEntries(Object.entries(import.meta.glob<string>('../../.playground/*.wasm', { query: '?url', import: 'default', eager: true })).map(([path, url]) => [path.slice(path.lastIndexOf('/') + 1), url]));
let loading: Promise<Loaded> | undefined;

function load(): Promise<Loaded> {
  return (loading ??= (async () => {
    const { PGlite } = await import('@electric-sql/pglite');
    const [engineModules, pgliteWasmModule, fsBundle, loadDataDir, initdbWasmModule] = await Promise.all([
      // Compiled from their bytes: the smallest are inlined as data URLs, which compileStreaming refuses for their type.
      Promise.all(Object.entries(coreUrls).map(async ([name, url]) => [name, await WebAssembly.compile(await (await fetch(url)).arrayBuffer())] as const)).then(Object.fromEntries),
      WebAssembly.compileStreaming(fetch(pgliteWasmUrl)),
      fetch(pgliteDataUrl).then((r) => r.blob()),
      fetch(snapshotUrl).then((r) => r.blob()),
      WebAssembly.compile(EMPTY_MODULE),
    ]);
    // 16 MB of shared buffers, where the default 128 MB grows PGlite's memory to 189 MB; the
    // schema's catalog fits in far less.
    // The pg_jsonschema stub's files (lib/live/pg-stub.ts), which the snapshot's data directory does
    // not hold, so that a schema of the reader's own can create the extension again.
    const extensions = { pgJsonschemaStub: pgJsonschemaStub as unknown as Extension };
    const pg = await PGlite.create({ pgliteWasmModule, fsBundle, loadDataDir, initdbWasmModule, extensions, postgresqlconf: ['shared_buffers = 16MB'] } as never);
    return { engine: instantiateEngine(engineModules), io: pgliteIo(pg), cache: new AnswerCache(), pg, version: await serverVersion(pg) };
  })());
}

/** The line and column of a character offset in `text`, as Postgres reports an error's position: 1-based, in characters. */
function lineColumn(text: string, position: number): { line: number; column: number } {
  const before = [...text].slice(0, Math.max(0, position - 1)).join('');
  const lines = before.split('\n');
  return { line: lines.length, column: lines.at(-1)!.length + 1 };
}

async function loadSchema(ddl: string, id: number): Promise<FromWorker> {
  const { pg, io, cache } = await load();
  try {
    await replaceSchema(pg, ddl);
  } catch (e) {
    const error = e as Error & { position?: string; code?: string };
    const position = Number(error.position);
    return { kind: 'schema', id, ok: false, message: String(error.message ?? e), ...(error.code ? { code: error.code } : {}), ...(position > 0 ? lineColumn(ddl, position) : {}) };
  }
  cache.clear();
  return { kind: 'schema', id, ok: true, catalog: await readCatalog(io) };
}

let running = false;
let waiting: string | undefined;
let schema: { ddl: string; id: number } | undefined;
// The statement analyzed last, analyzed again against a new schema.
let last: string | undefined;

async function pump() {
  if (running) return;
  running = true;
  // A turn of the event loop first, so that statements already posted arrive and replace each
  // other: an analysis on PGlite settles in microtasks, so without it none would ever be dropped.
  await new Promise((r) => setTimeout(r, 0));
  while (schema !== undefined || waiting !== undefined) {
    if (schema !== undefined) {
      const { ddl, id } = schema;
      schema = undefined;
      try {
        const reply = await loadSchema(ddl, id);
        postMessage(reply);
        if (reply.kind === 'schema' && reply.ok) waiting ??= last;
      } catch (e) {
        postMessage({ kind: 'schema', id, ok: false, message: String((e as Error)?.message ?? e) } satisfies FromWorker);
      }
      continue;
    }
    const sql = waiting!;
    waiting = undefined;
    last = sql;
    try {
      const { engine, io, cache, version } = await load();
      postMessage({ kind: 'result', result: await analyzeStatement(engine, io, cache, sql, undefined, version) } satisfies FromWorker);
    } catch (e) {
      postMessage({ kind: 'failed', message: String((e as Error)?.message ?? e) } satisfies FromWorker);
    }
    await new Promise((r) => setTimeout(r, 0));
  }
  running = false;
}

load().then(
  async ({ version }) => {
    postMessage({ kind: 'ready', label: `Postgres ${version.split('.')[0]} via PGlite` } satisfies FromWorker);
  },
  (e) => postMessage({ kind: 'failed', message: String((e as Error)?.message ?? e) } satisfies FromWorker),
);

self.onmessage = (event: MessageEvent<ToChannel>) => {
  const m = event.data;
  if ('schema' in m) schema = { ddl: m.schema, id: m.id };
  else waiting = m.sql;
  pump();
};

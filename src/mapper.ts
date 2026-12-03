// The content mapper TypeScript starts (package.json, `typescript.contentMapper`): the build-time
// half's (src/mapper-server.ts). Where that half cannot be loaded, one that answers every file with
// the reason, as the type check reports a missing engine everywhere else; each call tries the half
// again, and the projects opened meanwhile are opened again on it once it loads.
import { tooling } from "./tooling-loader.ts";
import { serve } from "./rpc.ts";
import { reportDiagnostics } from "./mapper-diagnostics.ts";
import { DIAGNOSTIC } from "./engine-core.ts";
import { queryModule } from "./query-module.ts";

type Handler = (params: unknown) => unknown | Promise<unknown>;
type Handlers = Record<string, Handler>;


let real: Handlers | undefined;
let message = "";
const opened = new Map<string, unknown>();

/** The build-time half's methods, once it loads. */
async function engine(): Promise<Handlers | undefined> {
  if (real) return real;
  try {
    const handlers = (await tooling()).mapperHandlers();
    for (const params of opened.values()) await handlers.openProject!(params);
    return (real = handlers);
  } catch (e) {
    message = (e as Error).message;
    return undefined;
  }
}

const handle = (method: string, fallback: Handler): Handler => async (params) => {
  const handlers = await engine();
  return handlers ? handlers[method]!(params) : fallback(params);
};

serve({
  initialize: handle("initialize", (params) => ({ protocolVersion: (params as { protocolVersion?: number } | undefined)?.protocolVersion ?? 1, positionEncoding: "utf-8", diagnosticSource: "reylo" })),
  openProject: handle("openProject", (params) => {
    const p = params as { projectHandle: string };
    opened.set(p.projectHandle, params);
    return { configIdentity: message, watchedFiles: [], optionDiagnostics: [] };
  }),
  transform: handle("transform", (params) => {
    const p = params as { fileName: string; content: string };
    // A project file is no query, and its module declares nothing.
    if (p.fileName.endsWith(".reylo.yaml") || p.fileName.endsWith(".reylo.yml")) return { extension: ".ts", text: "export {};\n", mappings: [] };
    return { extension: ".ts", ...reportDiagnostics([{ messageText: message, start: 0, length: Math.min(1, Buffer.byteLength(p.content)), code: DIAGNOSTIC.project }]), text: queryModule({ fileName: p.fileName, params: "unknown", row: "unknown", cardinality: "many", dialect: "postgres", queryError: `import("reylo").QueryError`, queryErrorOfQuery: `import("reylo").QueryError<"postgres">`, doc: "" }), mappings: [] };
  }),
  closeProject: handle("closeProject", (params) => {
    opened.delete((params as { projectHandle: string }).projectHandle);
    return {};
  }),
});

// The esbuild plugin, which is also a Bun plugin: `Bun.build({ plugins })` and `Bun.plugin` take
// the same `setup(build)` object, with the same `onLoad` filter and the same `{ contents, loader }`
// result. Bun's runtime plugin answers `import` through it; `require()` needs a synchronous
// answer, which `reylo/register` gives.
import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { isPlaceholder } from "./placeholder.ts";
import { releaseConnections, tooling } from "./tooling-loader.ts";

type Build = {
  /** esbuild's; the project whose migrations the bundle carries is its working directory. */
  initialOptions?: { absWorkingDir?: string };
  onLoad(options: { filter: RegExp }, callback: (args: { path: string }) => Promise<{ contents: string; loader: "js"; watchFiles?: string[]; warnings?: { text: string }[] } | undefined>): void;
  /** esbuild's and Bun.build's; Bun's runtime plugin has none. */
  onEnd?(callback: () => Promise<void>): void;
};

export default function reylo() {
  return {
    name: "reylo",
    setup(build: Build) {
      build.onLoad({ filter: /\.sql$/ }, async (args) => {
        const { code, entry, watched } = await (await tooling(dirname(args.path))).sqlModule(args.path, readFileSync(args.path, "utf8"), build.initialOptions?.absWorkingDir ?? process.cwd());
        // In watch mode a new analysis of the statement (the type check's, after a migration)
        // rebuilds the module, and so does a change to the project file or a `.env` file.
        return { contents: code, loader: "js", watchFiles: [entry, ...watched] };
      });
      // reylo's placeholder takes the project's migrations, for `migrate`.
      build.onLoad({ filter: /embedded-migrations\.[jt]s$/ }, async (args) => {
        if (!isPlaceholder(args.path)) return undefined;
        const root = build.initialOptions?.absWorkingDir ?? process.cwd();
        const { code, watched, warning } = await (await tooling(root)).embeddedModule(root);
        return { contents: code, loader: "js", watchFiles: watched, ...(warning && { warnings: [{ text: warning }] }) };
      });
      build.onEnd?.(releaseConnections);
    },
  };
}

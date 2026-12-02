import { rspack } from "@rspack/core";
import { rule } from "reylo/webpack";

// A server bundle: one ES module, dist/server.mjs, with its dependencies inside, run with
// `node dist/server.mjs` and no preload.
export default {
  mode: "production",
  target: "node24",
  entry: "./src/server.ts",
  output: { filename: "server.mjs", module: true, clean: true },
  module: {
    rules: [
      // Reylo: turns each .sql import into a module that runs the statement and bundles migrations.
      // Analyzes each query against DATABASE_URL (or reads reylo/.cache/) at build time.
      rule(),
      {
        test: /\.ts$/,
        loader: "builtin:swc-loader",
        options: { jsc: { parser: { syntax: "typescript" } } },
      },
    ],
  },
  // pg loads its optional native binding, pg-native, only for `pg.native`, which this app never
  // reads: leave it out of the bundle instead of warning that it is missing.
  plugins: [new rspack.IgnorePlugin({ resourceRegExp: /^pg-native$/ })],
};

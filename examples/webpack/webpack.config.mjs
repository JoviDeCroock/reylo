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
      // TypeScript 7's package has no JavaScript API, which ts-loader needs: swc strips the types.
      {
        test: /\.ts$/,
        use: { loader: "swc-loader", options: { jsc: { parser: { syntax: "typescript" }, target: "es2024" } } },
      },
    ],
  },
};

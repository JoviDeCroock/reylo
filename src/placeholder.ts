// reylo's own placeholder for the migrations `migrate` runs from a bundle (src/embedded-migrations.ts),
// which every bundler adapter fills with the project's (src/embedded-module.ts). Matched by its name
// and its package, the nearest package.json named `reylo` at this reylo's version, so that no file of
// the project's by that name is touched, while every copy of this reylo an install holds is filled, as
// pnpm makes one for each set of its optional peers, and one reached through a link (a workspace's, a
// lab's) is too. A copy at another version reads another module's shape, so it is left to read its
// migrations at run time.
import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

const version = (JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { version?: unknown }).version;
const packages = new Map<string, boolean>();

/** Whether the file at `path`, a path with no query, is reylo's placeholder. */
export function isPlaceholder(path: string): boolean {
  if (!/^embedded-migrations\.[jt]s$/.test(basename(path))) return false;
  // The package holds it in src/, in a checkout and in the package alike.
  const dir = dirname(dirname(path));
  let reylo = packages.get(dir);
  if (reylo === undefined) {
    const manifest = join(dir, "package.json");
    try {
      const read = existsSync(manifest) && (JSON.parse(readFileSync(manifest, "utf8")) as { name?: unknown; version?: unknown });
      reylo = !!read && read.name === "reylo" && read.version === version;
    } catch {
      reylo = false;
    }
    packages.set(dir, reylo);
  }
  return reylo;
}

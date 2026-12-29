// Loads each Playwright spec's own imports, in the spec's order and as Playwright compiles them,
// in a module graph of its own, as native ES modules: what a fresh worker does when it loads that
// spec first. A spec whose imports throw that way lists no tests and runs none (issue 2370).
// Usage: node scripts/e2e-load-order.mjs
import { readdirSync, readFileSync } from "node:fs";
import { register } from "node:module";
import { dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { transformWithOxc } from "vite";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((d) => (d.isDirectory() ? walk(join(dir, d.name)) : [join(dir, d.name)]));
}

register("./e2e-load-order-hooks.mjs", import.meta.url);

const specs = walk(join(app, "e2e")).filter((f) => /\.(spec|test)\.[mc]?[jt]sx?$/.test(f)).sort();
const failed = [];
let graph = 0;
for (const spec of specs) {
  const { code } = await transformWithOxc(readFileSync(spec, "utf8"), spec, { lang: extname(spec).replace(/^\.[mc]?/, "") });
  const imports = [...code.matchAll(/^(?:import|export)\s+(?:[^"';]*?from\s+)?["'](\.[^"']+)["']/gm)].map(([, path]) => pathToFileURL(resolve(dirname(spec), path)).href);
  if (imports.length === 0) continue;
  graph++;
  const first = imports.map((url) => `import ${JSON.stringify(`${url}?graph=${graph}`)};`).join("\n");
  try {
    await import(`data:text/javascript,${encodeURIComponent(first)}`);
  } catch (error) {
    failed.push(`${relative(app, spec)}: ${error instanceof Error ? error.message : String(error)}`);
  }
}
const fixtureModules = walk(join(app, "src/fixture"))
  .filter((f) => /\.[mc]?[jt]sx?$/.test(f) && !/\.test\.[mc]?[jt]sx?$/.test(f))
  .sort();
let fixtureCount = 0;
for (const mod of fixtureModules) {
  graph++;
  fixtureCount++;
  const url = pathToFileURL(mod).href;
  try {
    await import(`data:text/javascript,${encodeURIComponent(`import ${JSON.stringify(`${url}?graph=${graph}`)};`)}`);
  } catch (error) {
    failed.push(`${relative(app, mod)} (fixture entry): ${error instanceof Error ? error.message : String(error)}`);
  }
}
if (failed.length) {
  console.error(`e2e load order: ${failed.length} of ${graph} entry graphs throw when loaded first:\n  ${failed.join("\n  ")}`);
  process.exit(1);
}
console.log(`e2e load order: all ${graph - fixtureCount} spec files and ${fixtureCount} fixture modules load when entered first`);

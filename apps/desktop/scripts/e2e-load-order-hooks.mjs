// Module hooks for scripts/e2e-load-order.mjs: TypeScript as Playwright loads it (types and unused
// imports dropped, native ES modules), and a `?graph=N` query carried to every app module, so each
// entry gets module instances of its own.
import { existsSync, readFileSync, statSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { transformWithOxc } from "vite";

const GRAPH = /\?graph=(\d+)$/;

function moduleFile(path) {
  for (const candidate of [path, `${path}.ts`, `${path}.tsx`, `${path}/index.ts`, `${path}/index.tsx`])
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
  return null;
}

export async function resolve(specifier, context, next) {
  const graph = specifier.match(GRAPH)?.[1] ?? context.parentURL?.match(GRAPH)?.[1];
  const local = specifier.startsWith("file:") ? fileURLToPath(specifier.replace(GRAPH, "")) : /^\.\.?\//.test(specifier) && context.parentURL ? fileURLToPath(new URL(specifier, context.parentURL.replace(GRAPH, ""))) : null;
  if (graph === undefined || local === null || local.includes("/node_modules/")) return next(specifier, context);
  const file = moduleFile(local);
  if (file === null) return next(specifier, context);
  return { url: `${pathToFileURL(file).href}?graph=${graph}`, shortCircuit: true, format: file.endsWith(".json") ? "json" : "module" };
}

const transformed = new Map();

export async function load(url, context, next) {
  if (!GRAPH.test(url)) return next(url, context);
  const file = fileURLToPath(url.replace(GRAPH, ""));
  if (file.endsWith(".json")) return { format: "module", source: `export default ${readFileSync(file, "utf8")};`, shortCircuit: true };
  if (!/\.(m?ts|tsx)$/.test(file)) return next(url, context);
  if (!transformed.has(file)) {
    const { code } = await transformWithOxc(readFileSync(file, "utf8"), file, { lang: file.endsWith(".tsx") ? "tsx" : "ts", jsx: { runtime: "automatic" } });
    transformed.set(file, code);
  }
  return { format: "module", source: transformed.get(file), shortCircuit: true };
}

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

const repo = resolve(import.meta.dirname, "../..");

// Tauri expects a fixed dev port and serves `dist/` in release builds.
//
// Fixtures (U-07): `__DW_FIXTURES__` is true for the dev server, vitest and
// `vite build --mode fixture` (into `dist-fixture/`, which Playwright serves), and false for
// `vite build`, the production renderer Tauri embeds. Nothing else decides it: no environment
// variable can put the fixture backend into `dist/`. Two checks: `noFixtureModules`, the fast
// first one, fails a production build whose chunks hold any `src/fixture/` module, any module
// whose source carries the fixture marker (a fixture module copied or renamed elsewhere keeps it;
// fixture.test.ts checks every fixture module has it) or Tauri's mock IPC, whoever imports it;
// then scripts/check-bundle.mjs scans the written files for the markers and for the fixture
// sources' distinctive literals, which a copy stripped of its marker still holds.
const FIXTURE_MARKER = /^\/\/ dw-fixture-module\b/m;
function noFixtureModules(): Plugin {
  const marked = new Set<string>();
  return {
    name: "dw-no-fixture-modules",
    // Before any transform: the raw source, comments included.
    enforce: "pre",
    transform(code, id) {
      if (FIXTURE_MARKER.test(code)) marked.add(id);
      return null;
    },
    generateBundle(_, bundle) {
      for (const chunk of Object.values(bundle))
        if (chunk.type === "chunk")
          for (const id of Object.keys(chunk.modules))
            if (marked.has(id) || /[\\/]src[\\/]fixture[\\/]|@tauri-apps[\\/]api[\\/]mocks/.test(id))
              this.error(`production build includes fixture code: ${id}`);
    },
  };
}

/** Fails a production build that bundles an npm package the third-party notice does not cover
 * (licenses/index.json, scripts/licenses.mjs). Vite's and Rolldown's own helpers have virtual ids. */
function licensedModules(): Plugin {
  return {
    name: "dw-licensed-modules",
    generateBundle(_, bundle) {
      const { npm } = JSON.parse(readFileSync(resolve(import.meta.dirname, "licenses/index.json"), "utf8")) as { npm: { shipped: string[] } };
      const covered = new Set(npm.shipped);
      for (const chunk of Object.values(bundle))
        if (chunk.type === "chunk")
          for (const id of Object.keys(chunk.modules)) {
            const root = /^(.*[\\/]node_modules[\\/](?:@[^\\/]+[\\/])?[^\\/]+)[\\/]/.exec(id)?.[1];
            if (!root || id.startsWith("\0")) continue;
            const { name, version } = JSON.parse(readFileSync(`${root}/package.json`, "utf8")) as { name: string; version: string };
            if (!covered.has(`${name}@${version}`)) this.error(`the third-party license notice does not cover ${name}@${version} (${id}): run \`pnpm licenses\``);
          }
    },
  };
}

/** The commit a production renderer is built from, for About; empty outside a git checkout. Fixture
 * builds leave it empty, so their screens do not change with every commit. */
function shortCommit(): string {
  try {
    return execFileSync("git", ["rev-parse", "--short=9", "HEAD"], { cwd: repo, encoding: "utf8" }).trim();
  } catch {
    return "";
  }
}

export default defineConfig(({ command, mode }) => {
  const fixtures = command === "serve" || mode === "fixture";
  return {
    plugins: fixtures ? [react()] : [react(), noFixtureModules(), licensedModules()],
    define: { __DW_FIXTURES__: JSON.stringify(fixtures), __DW_COMMIT__: JSON.stringify(fixtures ? "" : shortCommit()) },
    clearScreen: false,
    resolve: {
      alias: { "@icons": resolve(repo, "Resources/Icons") },
    },
    server: {
      port: 1420,
      strictPort: true,
      fs: { allow: [repo] },
    },
    preview: { port: 1420, strictPort: true },
    build: {
      // WebKitGTK 2.4x, WKWebView (macOS 14) and WebView2 all run ES2022.
      target: ["es2022", "safari16"],
      // Icons stay files: the CSP allows `img-src 'self'`, and nothing is inlined into JS.
      assetsInlineLimit: 0,
      sourcemap: false,
      outDir: mode === "fixture" ? "dist-fixture" : "dist",
    },
    test: {
      // e2e-tauri: the run helpers that need no driver (scratch.ts, BL-162).
      include: ["src/**/*.test.ts", "e2e-tauri/**/*.test.ts"],
      environment: "node",
    },
  };
});

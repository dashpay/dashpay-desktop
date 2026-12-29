import { afterAll, expect, it, vi } from "vitest";

// A text read while its module loads is read once, before the language is known: it stays in that language whatever is
// chosen after. Every module reads its texts in a function, a getter or a render.
const read = vi.hoisted(() => ({ early: [] as string[], loading: true }));
vi.mock("./core", async (original) => {
  const core = await original<typeof import("./core")>();
  const seen = <A extends unknown[], R>(f: (...args: A) => R) =>
    (...args: A) => {
      if (read.loading) read.early.push(/** the caller's own file */ (new Error().stack ?? "").split("\n").filter((l) => /\/src\//.test(l) && !/\/i18n\//.test(l))[0]?.trim() ?? "?");
      return f(...args);
    };
  return { ...core, fill: seen(core.fill), build: seen(core.build) };
});

const modules = import.meta.glob(["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../fixture/**", "!../main.tsx", "!../i18n/**", "!../**/*.d.ts"]);
afterAll(() => void (read.loading = false));

it("reads no text while a module loads", { timeout: 120_000 }, async () => {
  expect(Object.keys(modules).length).toBeGreaterThan(300);
  for (const load of Object.values(modules)) await load().catch(() => undefined);
  read.loading = false;
  expect([...new Set(read.early)]).toEqual([]);
});

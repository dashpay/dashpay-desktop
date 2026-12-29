import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, it } from "vitest";
import { flatten } from "./core";
import { en } from "./en";

// Copy the owner ruled out stays out: no catalog key, no locale entry, no string in the renderer.
const GONE = [{ key: "home.hero.notCounted", text: "Not in the total yet" }];

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? files(path) : /\.(tsx?|css)$/.test(name) && !path.endsWith("removed-copy.test.ts") ? [path] : [];
  });
}

it("copy the owner removed has no key, no locale entry and no use left", () => {
  const keys = flatten(en);
  const src = resolve(import.meta.dirname, "..");
  for (const { key, text } of GONE) {
    expect(keys.has(key), key).toBe(false);
    const users = files(src).filter((path) => {
      const body = readFileSync(path, "utf8");
      return body.includes(text) || body.includes(key.split(".").at(-1)!);
    });
    expect(users, text).toEqual([]);
  }
});

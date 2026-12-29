import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { holdsSecret } from "../tools/console";

const SRC = join(import.meta.dirname, "..");
const read = (f: string) => readFileSync(join(SRC, f), "utf8");
const views = readdirSync(SRC, { recursive: true, encoding: "utf8" }).map((f) => f.replaceAll("\\", "/")).filter((f) => f.endsWith(".tsx") && !f.includes(".test."));

/** Fields kept out of captures as part of their whole view (`useSecretScreen`). */
const BY_THEIR_VIEW = new Set([
  "components/phrase.tsx", // the recovery phrase's own fields
  "screens/Onboarding.tsx", // `SecretStep` around every step that takes a passphrase
]);

describe("views that take a credential keep captures out", () => {
  it("every field that hides what is typed has a capture guard in its view", () => {
    const hidden = views.filter((f) => /type="password"|"password"\}|mg-secret-lines/.test(read(f)));
    expect(hidden.length).toBeGreaterThan(9);
    expect(hidden.filter((f) => !BY_THEIR_VIEW.has(f) && !read(f).includes("<CaptureGuard"))).toEqual([]);
  });

  it("the shared PIN keys hold one, and no other view draws PIN keys", () => {
    const pad = read("components/PinPad.tsx");
    const keys = pad.slice(pad.indexOf("export function PinKeys("), pad.indexOf("export function PinPadView("));
    expect(keys).toContain("useCaptureGuard()");
    expect(views.filter((f) => read(f).includes('className="pin-key'))).toEqual(["components/PinPad.tsx"]);
  });

  it("a field guarded for its clear text wears the guard's class", () => {
    const clear = views.filter((f) => read(f).includes("useClearTextGuard("));
    expect(clear.length).toBe(3);
    expect(clear.filter((f) => !/const mask = useClearTextGuard\(/.test(read(f)) || !read(f).includes("mono ${mask}"))).toEqual([]);
  });
});

describe("the console's line", () => {
  const rust = read("../../../rust/crates/dw-console/src/lib.rs");
  const sensitive = [...rust.slice(rust.indexOf("pub const SENSITIVE")).split("];")[0]!.matchAll(/"([a-z]+)"/g)].map((m) => m[1]!);

  it("holds a secret once the arguments of a command dw-console redacts begin", () => {
    expect(sensitive.length).toBe(9);
    for (const name of sensitive) {
      expect(holdsSecret(`${name} x`), name).toBe(true);
      expect(holdsSecret(`getblock(${name.toUpperCase()}(`), name).toBe(true);
      expect(holdsSecret(name), name).toBe(false);
    }
  });

  it("holds none for the other commands", () => {
    const all = [...rust.slice(rust.indexOf("pub const COMMANDS")).matchAll(/^\s+(?:[a-z]\(\s*)"([a-z]+)"/gm)].map((m) => m[1]!).filter((n) => !sensitive.includes(n));
    expect(all.length).toBeGreaterThan(40);
    expect(all.filter((n) => holdsSecret(`${n} x`))).toEqual([]);
  });
});

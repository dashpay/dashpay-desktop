import { readdirSync, readFileSync } from "node:fs";
import { join, sep } from "node:path";
import { expect, it } from "vitest";
import { CREDENTIAL_PLACES } from "../../e2e/mobile/credentialPlaces";

const SRC = join(__dirname, "..");
const files = (readdirSync(SRC, { recursive: true }) as string[])
  .map((f) => f.split(sep).join("/"))
  .filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f) && !f.startsWith("fixture/") && !f.startsWith("api/generated/"));
const code = (f: string) =>
  readFileSync(join(SRC, f), "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^\s*\/\/.*$/gm, "")
    .replace(/^import [\s\S]*?;$/gm, "");

const ASKS = /<(?:PassphrasePrompt|PinPrompt|PinPadView)\b[\s\S]*?testId=(?:"([^"]+)"|\{`([^`]+)`\}|\{(\w+)\})/g;
const HANDLES = /\b(?:DEVICE_CREDENTIAL|BIOMETRIC_CREDENTIAL)\b(?!\s*=)|(?<!const )\bpinCredential\(|\busePinEntry\(|\bkind: "(?:pin|device)"|autoComplete="current-password"/g;
/** Where the markers and the pad's entry are defined. */
const DEFINES = new Set(["app/deviceUnlock.ts", "app/pin.ts"]);

const sorted = <T>(entries: (readonly [string, T])[]) => Object.fromEntries([...entries].sort(([a], [b]) => a.localeCompare(b)));

it("names every place that asks for the wallet's credential, for the walk to a new PIN (new-pin-places.spec.ts)", () => {
  const found = files
    .filter((f) => !DEFINES.has(f))
    .map((f) => {
      const text = code(f);
      const asks = [...new Set([...text.matchAll(ASKS)].map((m) => m[1] ?? m[2] ?? m[3]))].sort();
      return [f, { asks, handles: text.match(HANDLES)?.length ?? 0 }] as const;
    })
    .filter(([, p]) => p.asks.length > 0 || p.handles > 0);
  const named = Object.entries(CREDENTIAL_PLACES).map(([f, p]) => [f, { asks: "asks" in p ? Object.keys(p.asks).sort() : [], handles: "handles" in p ? p.handles.uses : 0 }] as const);
  expect(sorted(found), "a prompt was added, renamed or left: say in e2e/mobile/credentialPlaces.ts how the walk reaches it").toEqual(sorted(named));
});

it("a sheet that signs with a masternode's credential draws its field, which leads to the new PIN", () => {
  const signs = files.filter((f) => f !== "screens/masternodes/credential.tsx" && /\buseCredential\(/.test(code(f)));
  expect(signs.length).toBeGreaterThan(5);
  for (const f of signs) expect(code(f), f).toContain("<CredentialField");
});

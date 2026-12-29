import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { DASH_MARK } from "./dashMark";

const root = resolve(__dirname, "../../..");
const DRAWINGS = [
  "src/components/icons/vector/dash-glyph.svg",
  "src/dex/icons/dash.svg",
  "../../rust/crates/dw-app/icons/ios-app-icon.svg",
  "../../rust/crates/dw-app/icons/ios-app-icon-dark.svg",
  "../../rust/crates/dw-app/icons/ios-app-icon-tinted.svg",
];
const APPROXIMATION = "M12.6 9.5h7.6";

describe("the Dash mark", () => {
  it.each(DRAWINGS)("%s carries the real mark's paths", (file) => {
    const svg = readFileSync(resolve(root, file), "utf8");
    for (const d of DASH_MARK.paths) expect(svg).toContain(`d="${d}"`);
    expect(svg).not.toContain(APPROXIMATION);
  });

  it.each(["src/components/qr.tsx", "src/screens/Onboarding.tsx"])("%s draws the mark from DASH_MARK", (file) => {
    const source = readFileSync(resolve(root, file), "utf8");
    expect(source).toContain("icons/dashMark");
    expect(source).not.toContain(APPROXIMATION);
  });
});

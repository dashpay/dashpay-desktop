import { describe, expect, it } from "vitest";
import { pasteGuard } from "./pasteGuard";

describe("pasteGuard", () => {
  it("lets a Paste answered with nothing in between fill the field", () => {
    const g = pasteGuard();
    g.start();
    expect(g.accept()).toBe(true);
  });

  it("drops an answer that arrives after the field was edited by hand", () => {
    const g = pasteGuard();
    g.start();
    g.edit();
    expect(g.accept()).toBe(false);
  });

  it("lets a newer Paste fill the field after an older one went stale", () => {
    const g = pasteGuard();
    g.start();
    g.edit();
    g.start();
    expect(g.accept()).toBe(true);
  });
});

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (path: string) => readFileSync(resolve(import.meta.dirname, path), "utf8");
const SUMMARY = read("../components/ReviewSummary.tsx");
const STYLESHEET = read("../components/transfer-summary.css");

/** The declarations of every rule whose selector list is exactly `selector`. */
function declarations(selector: string): string[] {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\-]/g, "\\$&");
  return [...STYLESHEET.matchAll(new RegExp(`(?:^|})\\s*${escaped}\\s*\\{([^}]*)\\}`, "g"))].flatMap((m) =>
    m[1].split(";").map((d) => d.trim()).filter(Boolean),
  );
}

describe("a Transfer review's layout", () => {
  it("ends with its rows: no fee note or paragraph under them, only a phone's Details row", () => {
    const end = SUMMARY.lastIndexOf("</dl>");
    const tail = SUMMARY.slice(end, SUMMARY.indexOf("</section>", end)).replace(/\{\/\*[\s\S]*?\*\/\}/g, "");
    expect(tail).not.toMatch(/<p\b/);
    // Exactly the phone's Details row: every fee (`FeeParts`) and the caller's own rows (`more`), nothing else.
    expect(tail).toMatch(
      /^<\/dl>\s*\{phone && \(line\.parts\.length > 1 \|\| more\) && \(\s*<DetailsSheet label=\{t\("transfer\.outcome\.details"\)\} testId=\{`\$\{testId\}-details`\}>\s*\{line\.parts\.length > 1 && <FeeParts line=\{line\} duffs=\{\(v\) => phone\(v\)\.whole\} testId=\{`\$\{testId\}-fees-parts`\} \/>\}\s*\{more\}\s*<\/DetailsSheet>\s*\)\}\s*$/,
    );
    expect(SUMMARY).not.toMatch(/<p className="[^"]*review-summary-note/);
  });

  it("opens the breakdown over the rows, out of the layout, so nothing moves", () => {
    expect(declarations(".review-fee-popover")).toContain("position: absolute");
    expect(declarations(".review-fee-popover")).toContain("inset-block-end: calc(100% + var(--dw-space-xxs))");
    expect(declarations(".review-summary-fees")).toContain("position: relative");
    expect(declarations(".review-fee-popover[hidden]")).toContain("display: none");
    expect(declarations(".review-summary")).toContain("gap: var(--dw-space-l)");
  });
});

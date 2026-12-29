import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { unitName, type Unit } from "../format/amount";
import { AmountText } from "./basics";

const draw = (name: string) => renderToStaticMarkup(createElement(AmountText, { text: "0.25", unitName: name }));

describe("AmountText's unit", () => {
  for (const chain of ["main", "test"] as const)
    for (const unit of ["DASH", "mDASH", "uDASH", "duffs"] as Unit[]) {
      const name = unitName(unit, chain);
      if (unit === "DASH")
        it(`${name} draws the glyph, its name read out`, () => {
          const html = draw(name);
          expect(html).toContain('class="glyph"');
          expect(html).toContain(`class="sr-only"> ${name}</span>`);
          expect(html).not.toContain("amount-unit");
        });
      else
        it(`${name} is written out, never the glyph`, () => {
          const html = draw(name);
          expect(html).not.toContain('class="glyph"');
          expect(html).toContain(`<span class="amount-unit"> ${name}</span>`);
        });
    }
});

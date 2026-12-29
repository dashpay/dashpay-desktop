import { describe, expect, it } from "vitest";
import { isValidElement, type ReactElement } from "react";
import { GLYPHS } from "./vector";

/** The length-weighted centre of a path of straight strokes (M, m, v, h, l and their capitals). */
function inkCentre(d: string): { x: number; y: number } {
  const tokens = d.match(/[a-zA-Z]|-?\d*\.?\d+/g) ?? [];
  let x = 0;
  let y = 0;
  let cmd = "M";
  let ink = 0;
  let sx = 0;
  let sy = 0;
  const take = () => Number(tokens.shift());
  const stroke = (nx: number, ny: number) => {
    const len = Math.hypot(nx - x, ny - y);
    ink += len;
    sx += len * (x + nx) / 2;
    sy += len * (y + ny) / 2;
    x = nx;
    y = ny;
  };
  while (tokens.length) {
    if (/[a-zA-Z]/.test(tokens[0] ?? "")) cmd = tokens.shift()!;
    if (cmd === "M") [x, y] = [take(), take()];
    else if (cmd === "m") [x, y] = [x + take(), y + take()];
    else if (cmd === "v") stroke(x, y + take());
    else if (cmd === "V") stroke(x, take());
    else if (cmd === "h") stroke(x + take(), y);
    else if (cmd === "H") stroke(take(), y);
    else if (cmd === "l") stroke(x + take(), y + take());
    else if (cmd === "L") stroke(take(), take());
    else throw new Error(`unsupported command ${cmd}`);
    if (cmd === "M") cmd = "L";
    if (cmd === "m") cmd = "l";
  }
  return { x: sx / ink, y: sy / ink };
}

describe("Send and Receive arrows", () => {
  for (const name of ["send", "receive"] as const) {
    it(`${name}'s ink sits within a unit of the grid's centre`, () => {
      const glyph = GLYPHS[name] as ReactElement<{ d: string }>;
      expect(isValidElement(glyph)).toBe(true);
      const centre = inkCentre(glyph.props.d);
      expect(Math.abs(centre.x - 12)).toBeLessThan(0.01);
      expect(Math.abs(centre.y - 12)).toBeLessThan(1);
    });
  }
});

// Android's prompt names a payment in the words of the PIN step (`PHRASES` in dw-app's payment_words.rs). Compared
// here, as this suite runs for a change on either side.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import { components } from "./catalog/components";
import { TRANSLATED } from "./testing";

const source = readFileSync(fileURLToPath(new URL("../../../../rust/crates/dw-app/src/payment_words.rs", import.meta.url)), "utf8");
const table = /const PHRASES: [^=]*= &\[\n(.*?)\n\];/s.exec(source)?.[1] ?? "";
const prompt = [...table.matchAll(/^ {4}\("([^"]+)", "([^"]+)", "([^"]+)"\),$/gm)].map(([, ...row]) => row);

it("the prompt's words are the PIN step's, in every language the app has", () => {
  const step = TRANSLATED.map((l) => [l.tag, l.overrides["components.pinStep.action.send"], l.overrides["components.pinStep.tail.send"]]);
  expect(prompt).toHaveLength(table.split("\n").length);
  expect(prompt.toSorted()).toEqual([...step, ["en", components.pinStep.action.send, components.pinStep.tail.send]].toSorted());
});

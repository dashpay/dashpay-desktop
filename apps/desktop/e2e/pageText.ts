import type { Page } from "@playwright/test";

/** Which of `texts` are anywhere in the page (Chromium only). */
export async function pageHolds(page: Page, texts: readonly string[]): Promise<string[]> {
  const cdp = await page.context().newCDPSession(page);
  const chunks: string[] = [];
  cdp.on("HeapProfiler.addHeapSnapshotChunk", (e) => chunks.push(e.chunk));
  await cdp.send("HeapProfiler.enable");
  await cdp.send("HeapProfiler.collectGarbage");
  await cdp.send("HeapProfiler.takeHeapSnapshot", { reportProgress: false });
  await cdp.detach();
  const all = chunks.join("");
  return texts.filter((text) => all.includes(text));
}

/** Whether `text` is anywhere in the page (Chromium only). */
export const pageHas = async (page: Page, text: string): Promise<boolean> => (await pageHolds(page, [text])).length > 0;

/** Types the text of `codes` into the field, as the user's own input does. */
export const TYPE = (field: Element, codes: number[]) => {
  const { set } = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field) as object, "value")!;
  set!.call(field, String.fromCharCode(...codes));
  field.dispatchEvent(new Event("input", { bubbles: true }));
};

export const codesOf = (text: string): number[] => [...text].map((c) => c.charCodeAt(0));

import type { Page } from "@playwright/test";

/** The masked box of Import keys. */
export const KEY_BOX = "mn-import-keys-input";

/** Puts `text` on the clipboard as another app would, for a real paste. Before a sheet is open: that keeps the focus. */
export async function copyOutside(page: Page, text: string) {
  await page.evaluate((text) => {
    const source = document.createElement("textarea");
    source.id = "copy-outside";
    source.value = "x";
    source.addEventListener("copy", (e) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      e.clipboardData!.setData("text/plain", text);
    });
    document.body.append(source);
    source.select();
  }, text);
  await page.keyboard.press("ControlOrMeta+C");
  await page.evaluate(() => document.getElementById("copy-outside")!.remove());
}

/** How many rows the box draws its text in, wrapped ones too. */
export const drawnRows = (page: Page) =>
  page.getByTestId(KEY_BOX).evaluate((el) => {
    const field = el as HTMLTextAreaElement;
    const one = field.cloneNode() as HTMLTextAreaElement;
    one.removeAttribute("id");
    one.value = "x";
    field.after(one);
    const height = (f: HTMLTextAreaElement) => {
      const { cssText } = f.style;
      f.style.cssText = "height: 0; min-height: 0; flex: none";
      const { paddingTop, paddingBottom } = getComputedStyle(f);
      const text = f.scrollHeight - parseFloat(paddingTop) - parseFloat(paddingBottom);
      f.style.cssText = cssText;
      return text;
    };
    const rows = height(field) / height(one);
    one.remove();
    return Math.round(rows);
  });

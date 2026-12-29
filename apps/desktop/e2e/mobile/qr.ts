import type { Page } from "@playwright/test";
import jsQR from "jsqr";

/** What a camera reads from a code as drawn: the element's screenshot, decoded. The pixels leave the page as one string, a
 * byte of grey each: as a list of numbers they took 7 to 9 s. */
export async function decodeQr(page: Page, testId: string): Promise<string | null> {
  const png = await page.getByTestId(testId).screenshot();
  const { grey, width, height } = await page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const { data, width, height } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let bytes = "";
    for (let i = 0; i < data.length; i += 4) bytes += String.fromCharCode(Math.round(0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]));
    return { grey: btoa(bytes), width, height };
  }, png.toString("base64"));
  const rgba = new Uint8ClampedArray(width * height * 4);
  Buffer.from(grey, "base64").forEach((v, i) => rgba.fill(v, i * 4, i * 4 + 3).fill(255, i * 4 + 3, i * 4 + 4));
  return jsQR(rgba, width, height)?.data ?? null;
}

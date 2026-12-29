import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const set = resolve(__dirname, "../../../../../rust/crates/dw-app/gen/apple/Assets.xcassets/AppIcon.appiconset");
const { images } = JSON.parse(readFileSync(resolve(set, "Contents.json"), "utf8")) as {
  images: { filename: string; appearances?: { value: string }[] }[];
};
const RGB_WITHOUT_ALPHA = 2;

describe("the iOS app icon", () => {
  it("has a light, a dark and a tinted version", () => {
    expect(images.map((image) => image.appearances?.[0]?.value ?? "light")).toEqual(["light", "dark", "tinted"]);
  });

  it.each(images.map((image) => image.filename))("%s is 1024 px square without an alpha channel", (file) => {
    const png = readFileSync(resolve(set, file));
    expect(png.toString("latin1", 1, 4)).toBe("PNG");
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([1024, 1024]);
    expect(png.readUInt8(25)).toBe(RGB_WITHOUT_ALPHA);
    expect(png.includes("tRNS")).toBe(false);
  });
});

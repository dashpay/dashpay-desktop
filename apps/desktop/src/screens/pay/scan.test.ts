// Pay ▸ Scan with Camera: the camera's codes take the image path (link router, address check) and
// only fill the form; nothing is sent.

import { describe, expect, it, vi } from "vitest";
import type { LinkRoute } from "../../api/generated/types";
import { PayScanModel, type PayScanApi } from "./scan";

const ADDRESS = "yQ5k111111111111111111111111111111";
const SHIELDED = "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";

function setup() {
  const api: PayScanApi = {
    scanQrFile: vi.fn(async () => null),
    scanQrImage: vi.fn(async () => []),
    scanQrScreen: vi.fn(async () => null),
    cancelScreenScan: vi.fn(async () => null),
    routeLink: vi.fn(async (_n: string, text: string): Promise<LinkRoute> =>
      text.startsWith(`dash:${SHIELDED}`)
        ? { kind: "pay", uri: { address: SHIELDED, amount: 10000000, label: null, message: null, memo: "Für Ana" }, username: null }
        : text.startsWith("dash:")
          ? { kind: "pay", uri: { address: ADDRESS, amount: 150000000, label: "Coffee", message: null, memo: null }, username: null }
          : { kind: "rejected", reason: { kind: "notALink" } },
    ),
    classifyAddress: vi.fn(async (_n: string, text: string) =>
      text === ADDRESS ? { kind: "core" as const, scriptHash: false }
      : text === SHIELDED ? { kind: "shielded" as const }
      : { kind: "invalid" as const, problem: { kind: "notBech32mOrBase58" as const } }),
  };
  const onScanned = vi.fn();
  return { api, onScanned, model: new PayScanModel(api, "testnet", onScanned) };
}

describe("Pay ▸ Scan with Camera", () => {
  it("a read dropped as the form goes leaves the scanner idle for when it shows again", async () => {
    const { api, model, onScanned } = setup();
    let answer: (v: string | null) => void = () => undefined;
    api.scanQrFile = vi.fn(() => new Promise<string | null>((r) => (answer = r))) as PayScanApi["scanQrFile"];
    const reading = model.openImage();
    expect(model.busy).toBe(true);
    model.dispose();
    expect(model.state).toEqual({ kind: "idle" });
    answer(`dash:${ADDRESS}`);
    await reading;
    expect(model.state).toEqual({ kind: "idle" });
    expect(onScanned).not.toHaveBeenCalled();
  });

  it("fills the form from a payment link through the link router, as a pasted link", async () => {
    const { api, model, onScanned } = setup();
    await model.codes([`dash:${ADDRESS}?amount=1.5&label=Coffee`]);
    expect(api.routeLink).toHaveBeenCalledWith("testnet", `dash:${ADDRESS}?amount=1.5&label=Coffee`);
    expect(onScanned).toHaveBeenCalledWith({ address: ADDRESS, amount: 150000000, label: "Coffee", message: null, memo: null });
    expect(model.state).toEqual({ kind: "idle" });
    expect(api.scanQrImage).not.toHaveBeenCalled();
  });

  it("checks a bare code as a typed address, and refuses a code that pays nothing", async () => {
    const { api, model, onScanned } = setup();
    await model.codes([ADDRESS]);
    expect(api.classifyAddress).toHaveBeenCalledWith("testnet", ADDRESS);
    expect(onScanned).toHaveBeenCalledWith({ address: ADDRESS, amount: null, label: null, message: null, memo: null });
    onScanned.mockClear();
    await model.codes(["not an address"]);
    expect(onScanned).not.toHaveBeenCalled();
    expect(model.state).toEqual({ kind: "failed", text: "There is no Dash address or payment link in this QR code." });
  });

  it("says a swap cannot send a code's tag, and still takes another code of the same image", async () => {
    const { model, onScanned } = setup();
    const tagged = "ripple:rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?amount=100&dt=104398712";
    await model.codes([tagged]);
    expect(onScanned).not.toHaveBeenCalled();
    expect(model.state).toEqual({ kind: "failed", text: "Swaps can't send a tag or memo. Use an address that needs none." });
    await model.codes([tagged, ADDRESS]);
    expect(onScanned).toHaveBeenCalledWith(expect.objectContaining({ address: ADDRESS }));
    onScanned.mockClear();
    await model.codes(["rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH", tagged]);
    await model.codes(["TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL", "tron:TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL?token=TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8"]);
    expect(onScanned).not.toHaveBeenCalled();
    expect(model.state).toMatchObject({ kind: "failed" });
  });

  it("takes the link beside a bare copy of its address, whichever was read first", async () => {
    const { model, onScanned } = setup();
    const address = "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c";
    const link = `ton://transfer/${address}?jetton=EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs&amount=2500000`;
    await model.codes([address, link]);
    expect(onScanned).toHaveBeenCalledWith(expect.objectContaining({ address: link }));
  });

  it("takes a code for another address beside a refused one, whichever was read first", async () => {
    const { model, onScanned } = setup();
    const address = "rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH";
    const refused = "ripple:r9cZA1mLK5R5Am25ArfXFmqgNwjZgnfk59?dt=1";
    for (const texts of [[address, refused], [refused, address]]) {
      onScanned.mockClear();
      await model.codes(texts);
      expect(onScanned).toHaveBeenCalledWith(expect.objectContaining({ address }));
    }
  });

  it("fills a Shielded address, bare or as a link with its amount and memo", async () => {
    const { model, onScanned } = setup();
    await model.codes([SHIELDED]);
    expect(onScanned).toHaveBeenCalledWith({ address: SHIELDED, amount: null, label: null, message: null, memo: null });
    onScanned.mockClear();
    await model.codes([`dash:${SHIELDED}?amount=0.1&memo=F%C3%BCr%20Ana`]);
    expect(onScanned).toHaveBeenCalledWith({ address: SHIELDED, amount: 10000000, label: null, message: null, memo: "Für Ana" });
  });
});

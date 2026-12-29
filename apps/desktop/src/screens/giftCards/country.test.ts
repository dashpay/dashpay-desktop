import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { countryName } from "./country";

const Real = Intl.DisplayNames;
afterEach(() => void ((Intl as { DisplayNames: unknown }).DisplayNames = Real));

describe("countryName", () => {
  it("names a country in the app's language, and nothing it doesn't know", () => {
    expect(countryName("ES", "en")).toBe("Spain");
    expect(countryName("ES", "de")).toBe("Spanien");
    expect(countryName("XI", "en")).toBeNull();
  });

  it("falls back to English where the WebView has no region names", () => {
    (Intl as { DisplayNames: unknown }).DisplayNames = class { of() { return undefined; } };
    expect(countryName("ES", "de")).toBe("Spain");
  });
});

describe("the country Stores lists", () => {
  let store: Map<string, string>;
  beforeEach(() => {
    store = new Map();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
  });
  afterEach(() => vi.unstubAllGlobals());

  /** The app started again on a system set to `region`, the web view saying `language`. */
  async function start(region: string | undefined, language = "en-US") {
    vi.resetModules();
    vi.stubGlobal("navigator", { languages: [language], language, userAgent: "" });
    const { installDeviceBridge, webDeviceInfo } = await import("../../app/device");
    installDeviceBridge({ info: { ...webDeviceInfo("", ""), region } });
    return import("./country");
  }

  it("starts as the system's region, not the web view's, and as the US where no seller sells", async () => {
    expect((await start("DE")).giftCountry()).toBe("DE");
    expect((await start(undefined, "de-DE")).giftCountry()).toBe("DE");
    expect((await start("IS")).giftCountry()).toBe("US");
  });

  it("keeps the country chosen, whatever the region is later", async () => {
    (await start("DE")).setGiftCountry("US");
    expect((await start("DE")).giftCountry()).toBe("US");
    expect((await start("ES")).giftCountry()).toBe("US");
  });

  it("keeps nothing where the filters were applied with the country as it was", async () => {
    (await start("DE")).setGiftCountry("DE");
    expect(store.size).toBe(0);
    expect((await start("ES")).giftCountry()).toBe("ES");
  });

  it("takes no kept country the app doesn't know, and works without storage", async () => {
    store.set("dw.giftCards.country", "XX");
    expect((await start("DE")).giftCountry()).toBe("DE");
    const refuse = () => {
      throw new Error("denied");
    };
    vi.stubGlobal("localStorage", { getItem: refuse, setItem: refuse });
    const gifts = await start("DE");
    gifts.setGiftCountry("ES");
    expect(gifts.giftCountry()).toBe("ES");
  });
});

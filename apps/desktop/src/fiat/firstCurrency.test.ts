import { afterEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import { device, fromNative, installDeviceBridge } from "../app/device";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { firstCurrency } from "../format/fiat";
import { LANGUAGES, type Language } from "../i18n";
import { distanceUnit } from "../explore/model";

const choose = (language: string | null) => ui.set({ prefs: { ...DEFAULT_PREFS, language } });
const system = (...languages: string[]) => vi.stubGlobal("navigator", { languages, language: languages[0] });

/** A complete German catalog (English's messages under the tag `de`), shipped for the test. */
function withGerman(): () => void {
  const english = LANGUAGES[0];
  const german: Language = { tag: "de", name: "Deutsch", dir: "ltr", messages: english.messages };
  LANGUAGES.push(german);
  return () => void LANGUAGES.splice(LANGUAGES.indexOf(german), 1);
}

const web = device.info;
/** What macOS or iOS says its region is, beside the languages WebKit tells the page. */
const inRegion = (region: string | undefined, ...languages: string[]) => {
  system(...languages);
  const { mobile, capabilities } = web;
  installDeviceBridge({ info: fromNative({ os: "macos", mobile, capabilities, ...(region ? { region } : {}) }) });
};

afterEach(() => {
  choose(null);
  installDeviceBridge({ info: web });
  vi.unstubAllGlobals();
});

describe("the first local currency", () => {
  it("comes from the system region, not from a non-English UI language", () => {
    const remove = withGerman();
    try {
      system("en-US");
      choose("de");
      const b = new IpcBackend("tauri");
      expect(b.locale).toBe("de");
      expect(b.regionLocale).toBe("en-US");
      expect(firstCurrency(null, b.regionLocale)).toBe("USD");
    } finally {
      remove();
    }
  });

  it("follows a non-US system region under System default", () => {
    system("de-DE", "en-US");
    choose(null);
    const b = new IpcBackend("tauri");
    expect(b.locale).toBeUndefined();
    expect(b.regionLocale).toBe("de-DE");
    expect(firstCurrency(null, b.regionLocale)).toBe("EUR");
  });

  it("takes the first system language that names a region", () => {
    system("fr", "fr-CH");
    expect(new IpcBackend("tauri").regionLocale).toBe("fr-CH");
    expect(firstCurrency(undefined, "fr-CH")).toBe("CHF");
  });

  it("keeps a saved currency in both cases", () => {
    system("de-DE");
    expect(firstCurrency("JPY", new IpcBackend("tauri").regionLocale)).toBe("JPY");
    system("en-US");
    expect(firstCurrency("JPY", new IpcBackend("tauri").regionLocale)).toBe("JPY");
  });

  it("comes from the system's region where WebKit names another one, and so does the distance unit", () => {
    const first = () => [firstCurrency(null, new IpcBackend("tauri").regionLocale), distanceUnit()];
    // What WKWebView says for: English in Germany and in the Netherlands, German in Switzerland, English (US) in Germany.
    inRegion("DE", "en-GB");
    expect(first()).toEqual(["EUR", "km"]);
    inRegion("NL", "en-GB");
    expect(first()).toEqual(["EUR", "km"]);
    inRegion("CH", "de-DE");
    expect(first()).toEqual(["CHF", "km"]);
    inRegion("DE", "en-US");
    expect(first()).toEqual(["EUR", "km"]);
    // Territories WebKit folds into a large country: they keep its money, or have their own.
    inRegion("RE", "fr-FR");
    expect(first()).toEqual(["EUR", "km"]);
    inRegion("JE", "en-GB");
    expect(first()).toEqual(["GBP", "mi"]);
    inRegion("GU", "en-US");
    expect(first()).toEqual(["USD", "mi"]);
    inRegion("LI", "de-DE");
    expect(first()).toEqual(["CHF", "km"]);
    inRegion("BG", "en-GB");
    expect(first()).toEqual(["EUR", "km"]);
    // A country the app has no currency for, and no country at all.
    inRegion("AQ", "en-GB");
    expect(first()).toEqual(["USD", "km"]);
    inRegion(undefined, "en-GB");
    expect(first()).toEqual(["GBP", "mi"]);
    // A saved currency stays.
    inRegion("DE", "en-GB");
    expect(firstCurrency("JPY", new IpcBackend("tauri").regionLocale)).toBe("JPY");
  });

  it("uses the fixture's fixed locale in a fixture build", () => {
    system("de-DE");
    expect(new IpcBackend("fixture", () => new Date(0), "en-US").regionLocale).toBe("en-US");
  });
});

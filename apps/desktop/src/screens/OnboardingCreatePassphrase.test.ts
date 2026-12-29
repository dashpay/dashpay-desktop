// Create wallet's optional BIP39 passphrase: the warning is always shown, it must be acknowledged,
// the passphrase is typed twice the same, and it is never rendered back.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { en } from "../i18n/en";
import { OnboardingModel } from "../onboarding/onboarding";
import { bip39PassphraseProblem } from "../onboarding/passphrase";
import { FakeWorld } from "../onboarding/testWorld";
import { CreateAdvanced } from "./Onboarding";

vi.mock("react", async (importOriginal) => {
  const real = await importOriginal<typeof import("react")>();
  const useSyncExternalStore: typeof real.useSyncExternalStore = (subscribe, get, server) => real.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...real, default: { ...real, useSyncExternalStore }, useSyncExternalStore };
});

const C = en.onboarding.createPassphrase;
const escaped = (text: string) => text.replace(/&/g, "&amp;").replace(/'/g, "&#x27;");
const render = (model: OnboardingModel) => renderToStaticMarkup(createElement(CreateAdvanced, { model, onUnsaved: () => {} }));

describe("Create wallet's BIP39 passphrase", () => {
  it("refuses until the warning is acknowledged, then a mismatch, then accepts", () => {
    expect(bip39PassphraseProblem("25th word", "25th word", false)).toBe(C.acknowledge);
    expect(bip39PassphraseProblem("25th word", "25th wordx", true)).toBe(en.onboarding.passphrase.mismatch);
    expect(bip39PassphraseProblem("25th word", "25th Word", true)).toBe(en.onboarding.passphrase.mismatch);
    expect(bip39PassphraseProblem("", "", true)).toBe(en.onboarding.passphrase.empty);
    expect(bip39PassphraseProblem("25th word ", "25th word ", true)).toBe(C.spaces);
    expect(bip39PassphraseProblem("\t25th word", "\t25th word", true)).toBe(C.spaces);
    expect(bip39PassphraseProblem("25th word", "25th word", true)).toBeNull();
  });

  it("says it is not the passphrase that unlocks the wallet", () => {
    expect(C.text).toMatch(/not the passphrase that unlocks the wallet/);
  });

  it("says losing it loses the funds, and the phrase alone won't restore", () => {
    expect(C.warning).toMatch(/lose your funds/);
    expect(C.warning).toMatch(/recovery phrase alone won't restore/);
  });

  it("shows the 24-word option, warning and acknowledgement before a passphrase is added", () => {
    const html = render(new OnboardingModel(new FakeWorld(), "testnet"));
    expect(html).toContain(en.onboarding.advanced);
    expect(html).toContain('data-testid="onboarding-24-words"');
    expect(html).toContain(escaped(C.warning));
    expect(html).toContain(C.acknowledgement);
    for (const id of ["create-bip39-new", "create-bip39-repeat", "create-bip39-acknowledge", "create-bip39-submit"]) expect(html, id).toContain(`data-testid="${id}"`);
    expect(html).not.toContain('data-testid="create-bip39-added"');
  });

  it("marks Advanced options as customized when 24 words is chosen", () => {
    const model = new OnboardingModel(new FakeWorld(), "testnet");
    void model.setWordCount(24);
    const html = render(model);
    expect(html).toContain(en.onboarding.options.custom);
  });

  it("keeps the warning once added and never shows the passphrase back", () => {
    const model = new OnboardingModel(new FakeWorld(), "testnet");
    model.setBip39Passphrase("Tr0ub4dor 25th word");
    const html = render(model);
    expect(html).toContain(en.onboarding.options.custom);
    expect(html).toContain(escaped(C.warning));
    expect(html).toContain('data-testid="create-bip39-added"');
    expect(html).toContain('data-testid="create-bip39-remove"');
    expect(html).not.toContain("Tr0ub4dor");
    expect(html).not.toContain('type="password"');
  });
});

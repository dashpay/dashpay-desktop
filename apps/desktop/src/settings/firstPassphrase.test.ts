import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { firstPassphrasePending, forgetFirstPassphrase, useFirstPassphrase } from "./firstPassphrase";
import { EncryptModel } from "./security";

describe("what came of a first passphrase", () => {
  const noop = () => undefined;
  let shown: EncryptModel;
  let end: { settle: () => void; fail: (code: string) => void };
  let root: Root | null = null;
  const api = {
    authorize: async () => ({ id: "g" }),
    revokeGrant: async () => null,
    encryptVault: () => new Promise((settle, fail) => (end = { settle: () => settle({}), fail: (code) => fail({ code, message: "", data: null }) })),
  } as unknown as ConstructorParameters<typeof EncryptModel>[0];
  const Sheet = () => {
    shown = useFirstPassphrase(() => new EncryptModel(api));
    return null;
  };
  const open = () => {
    const doc = { addEventListener: noop, removeEventListener: noop };
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as HTMLElement);
    return act(async () => root!.render(createElement(Sheet)));
  };
  const goes = async () => {
    await act(async () => root?.unmount());
    root = null;
  };
  const set = async () => {
    void shown.encrypt("new-pass", "new-pass");
    await vi.waitFor(() => expect(end).toBeDefined());
  };

  beforeEach(() => {
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    end = undefined as unknown as typeof end;
  });
  afterEach(async () => {
    await goes();
    forgetFirstPassphrase();
    vi.unstubAllGlobals();
  });

  it("is said by the same sheet when the page went before the answer or with it on show, and not once it was closed", async () => {
    await open();
    await set();
    const first = shown;
    await goes();
    expect(firstPassphrasePending(false)).toBe(true);
    end.fail("internal");
    await vi.waitFor(() => expect(first.error).not.toBeNull());
    await open();
    expect(shown).toBe(first);
    await goes();
    expect(firstPassphrasePending(false)).toBe(true);
    await open();
    shown.read = true;
    await goes();
    expect(firstPassphrasePending(false)).toBe(false);
    await open();
    expect(shown).not.toBe(first);
  });

  it("does not come back by itself for a slip in the form, nor once the wallet has its passphrase", async () => {
    await open();
    void shown.encrypt("new-pass", "other");
    expect(shown.error).not.toBeNull();
    await goes();
    expect(firstPassphrasePending(false)).toBe(false);
    await open();
    await set();
    await goes();
    expect(firstPassphrasePending(false)).toBe(true);
    expect(firstPassphrasePending(true)).toBe(false);
  });

  it("leaves nothing once the passphrase is set", async () => {
    await open();
    await set();
    const first = shown;
    await goes();
    end.settle();
    await vi.waitFor(() => expect(first.step).toBe("done"));
    expect(firstPassphrasePending(false)).toBe(false);
    await open();
    expect(shown).not.toBe(first);
  });

  it("goes with the wallet, also when nobody can tell whether it is in force", async () => {
    await open();
    await set();
    const first = shown;
    end.fail("vault.change_unclear");
    await vi.waitFor(() => expect(first.step).toBe("unclear"));
    first.read = true;
    await goes();
    await open();
    expect(shown).toBe(first);
    await goes();
    forgetFirstPassphrase();
    await open();
    expect(shown).not.toBe(first);
  });
});

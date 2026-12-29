import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saidOnScreen, showingPaymentsTo, type ReceivedPayment } from "./received";

const pay = (over: Partial<ReceivedPayment> = {}): ReceivedPayment => ({ id: "t:0", walletId: "w1", txid: "t", duffs: 1, address: "yA", at: 0, read: false, ...over });

/** An element as the check reads it: connected, under an inert ancestor or not, and where it is. */
const el = ({ inert = false, connected = true, top = 100 } = {}) =>
  ({
    isConnected: connected,
    closest: (sel: string) => (sel.includes("[inert]") && inert ? {} : null),
    getBoundingClientRect: () => ({ top, bottom: top + 280, left: 50, right: 330 }),
  }) as unknown as Element;

describe("a screen that says a payment itself (a phone's Receive)", () => {
  let undo: (() => void)[] = [];
  beforeEach(() => vi.stubGlobal("window", { innerWidth: 390, innerHeight: 844 }));
  afterEach(() => {
    undo.forEach((u) => u());
    undo = [];
    vi.unstubAllGlobals();
  });
  const show = (address: string, e: Element | null, walletId = "w1") => undo.push(showingPaymentsTo(walletId, address, () => e));

  it("leaves out the toast for a payment to the code on show, in view", () => {
    show("yA", el());
    expect(saidOnScreen([pay()])).toBe(true);
  });

  it("toasts when the code is scrolled away, covered by a sheet or gone", () => {
    show("yA", el({ top: -400 }));
    expect(saidOnScreen([pay()])).toBe(false);
    show("yA", el({ inert: true }));
    expect(saidOnScreen([pay()])).toBe(false);
    show("yA", el({ connected: false }));
    expect(saidOnScreen([pay()])).toBe(false);
    show("yA", null);
    expect(saidOnScreen([pay()])).toBe(false);
  });

  it("toasts a payment to another address or wallet, and a batch the screen says only part of", () => {
    show("yA", el());
    expect(saidOnScreen([pay({ address: "yB" })])).toBe(false);
    expect(saidOnScreen([pay({ walletId: "w2" })])).toBe(false);
    expect(saidOnScreen([pay(), pay({ id: "t:1", address: "yB" })])).toBe(false);
    expect(saidOnScreen([])).toBe(false);
  });

  it("stops leaving it out once the screen goes", () => {
    const stop = showingPaymentsTo("w1", "yA", () => el());
    expect(saidOnScreen([pay()])).toBe(true);
    stop();
    expect(saidOnScreen([pay()])).toBe(false);
  });
});

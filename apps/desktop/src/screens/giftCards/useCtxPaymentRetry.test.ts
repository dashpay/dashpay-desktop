import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CtxPaymentRetry } from "../../api/generated/types";
import { kickCtxPaymentRetry, nextDelay, retryTarget, syncCtxPaymentRetry, type RetryPage } from "./useCtxPaymentRetry";

const T0 = 1_800_000_000_000;
const answer = (nextAt: number | null, failed = false, handled = 0): CtxPaymentRetry => ({ handled, nextAt, failed });

/** A backend whose `ctxGiftCardPostDue` answers from `answers` in turn (an Error rejects), and the
 * wallets it was called for. */
function backend(answers: (CtxPaymentRetry | Error)[]) {
  const calls: string[] = [];
  let pending: ((a: CtxPaymentRetry) => void) | null = null;
  const b = {
    held: false,
    ctxGiftCardPostDue: (walletId: string) => {
      calls.push(walletId);
      if (b.held) return new Promise<CtxPaymentRetry>((resolve) => (pending = resolve));
      const next = answers.shift() ?? answer(null);
      return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
    },
    release: (a: CtxPaymentRetry) => pending?.(a),
  };
  return { b, calls };
}

function page() {
  const listeners = new Set<() => void>();
  let state: DocumentVisibilityState = "visible";
  const p = {
    addEventListener: (_: string, fn: () => void) => listeners.add(fn),
    removeEventListener: (_: string, fn: () => void) => listeners.delete(fn),
    get visibilityState() {
      return state;
    },
    set(next: DocumentVisibilityState) {
      state = next;
      for (const fn of listeners) fn();
    },
    listeners,
  };
  return p as typeof p & RetryPage;
}

const secs = (ms: number) => Math.floor(ms / 1000);
const flush = () => vi.advanceTimersByTimeAsync(0);
const W1 = { walletId: "w1", networkDir: "testnet" };

describe("CTX Payment retry", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
  });
  afterEach(() => {
    syncCtxPaymentRetry({ ctxGiftCardPostDue: () => Promise.resolve(answer(null)) }, null);
    vi.useRealTimers();
  });

  it("waits until the next is due, backs off after failures up to its cap, and stops when none is left", () => {
    expect(nextDelay(answer(secs(T0) + 600), 0, T0)).toBe(600_000);
    expect(nextDelay(answer(secs(T0) - 5), 0, T0)).toBe(1_000);
    expect(nextDelay(answer(null), 0, T0)).toBeNull();
    expect([1, 2, 3, 7, 20].map((n) => nextDelay(null, n, T0))).toEqual([30_000, 60_000, 120_000, 1_800_000, 1_800_000]);
    expect(nextDelay(answer(secs(T0) + 600, true), 1, T0)).toBe(30_000);
  });

  it("runs for the open wallet on its network while CTX is on, and for nothing when locked or CTX is off", () => {
    expect(retryTarget("w1", "testnet", true, "unlocked")).toEqual(W1);
    expect(retryTarget("w1", "testnet", true, "unencrypted")).toEqual(W1);
    expect(retryTarget("w1", "testnet", true, "locked")).toBeNull();
    expect(retryTarget("w1", "testnet", false, "unlocked")).toBeNull();
    expect(retryTarget(undefined, "testnet", true, "unlocked")).toBeNull();
  });

  it("posts at unlock, then once more when the next is due, with no list read", async () => {
    const { b, calls } = backend([answer(secs(T0) + 600), answer(null, false, 1)]);
    const handled = vi.fn();
    syncCtxPaymentRetry(b, W1, handled, page());
    await flush();
    expect(calls).toEqual(["w1"]);
    await vi.advanceTimersByTimeAsync(599_000);
    expect(calls).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(calls).toHaveLength(2);
    expect(handled).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(24 * 3_600_000);
    expect(calls).toHaveLength(2);
  });

  it("tries again after a failed call, backing off", async () => {
    const { b, calls } = backend([new Error("offline"), answer(null, true), answer(null)]);
    syncCtxPaymentRetry(b, W1, undefined, page());
    await flush();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(calls).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(59_000);
    expect(calls).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(calls).toHaveLength(3);
  });

  it("a page shown again past the due time (timers held while in the background) posts at once", async () => {
    const { b, calls } = backend([answer(secs(T0) + 600), answer(null)]);
    const p = page();
    syncCtxPaymentRetry(b, W1, undefined, p);
    await flush();
    p.set("hidden");
    vi.setSystemTime(T0 + 3_600_000);
    p.set("visible");
    await flush();
    expect(calls).toHaveLength(2);
  });

  it("a page shown again before the due time waits", async () => {
    const { b, calls } = backend([answer(secs(T0) + 600)]);
    const p = page();
    syncCtxPaymentRetry(b, W1, undefined, p);
    await flush();
    p.set("hidden");
    p.set("visible");
    await flush();
    expect(calls).toHaveLength(1);
  });

  for (const [name, next] of [
    ["locking the wallet", null],
    ["CTX turned off", retryTarget("w1", "testnet", false, "unlocked")],
    ["another wallet", { walletId: "w2", networkDir: "testnet" }],
    ["another network", { walletId: "w1", networkDir: "mainnet" }],
  ] as const) {
    it(`${name} cancels the scheduled post`, async () => {
      const { b, calls } = backend([answer(secs(T0) + 600), answer(null), answer(null)]);
      const p = page();
      syncCtxPaymentRetry(b, W1, undefined, p);
      await flush();
      syncCtxPaymentRetry(b, next, undefined, p);
      await flush();
      const started = next ? [next.walletId] : [];
      expect(calls).toEqual(["w1", ...started]);
      await vi.advanceTimersByTimeAsync(3_600_000);
      p.set("visible");
      await flush();
      expect(calls).toEqual(["w1", ...started]);
      if (!next) expect(p.listeners.size).toBe(0);
    });
  }

  it("unlocking again starts it again", async () => {
    const { b, calls } = backend([answer(null), answer(null)]);
    syncCtxPaymentRetry(b, W1, undefined, page());
    await flush();
    syncCtxPaymentRetry(b, null);
    syncCtxPaymentRetry(b, W1, undefined, page());
    await flush();
    expect(calls).toEqual(["w1", "w1"]);
  });

  it("backing off after a failure, list reads and My gift cards shown do not make it try sooner", async () => {
    const { b, calls } = backend(Array.from({ length: 50 }, () => answer(secs(T0) - 1, true)));
    const handled = vi.fn();
    syncCtxPaymentRetry(b, W1, handled, page());
    await flush();
    for (let s = 0; s < 120; s++) {
      kickCtxPaymentRetry("w1", "testnet");
      await vi.advanceTimersByTimeAsync(1_000);
    }
    expect(calls).toHaveLength(3);
    expect(handled).not.toHaveBeenCalled();
  });

  it("an answer still due afterwards backs off, even said handled, though each refreshed list asks again", async () => {
    const { b, calls } = backend(Array.from({ length: 50 }, () => answer(secs(T0) - 1, false, 1)));
    syncCtxPaymentRetry(b, W1, () => kickCtxPaymentRetry("w1", "testnet"), page());
    await flush();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(calls).toHaveLength(3);
  });

  it("one call at a time: a list read while one runs adds none; after it, a list read posts again", async () => {
    const { b, calls } = backend([answer(null)]);
    b.held = true;
    syncCtxPaymentRetry(b, W1, undefined, page());
    await flush();
    kickCtxPaymentRetry("w1", "testnet");
    kickCtxPaymentRetry("w1", "testnet");
    expect(calls).toHaveLength(1);
    b.held = false;
    b.release(answer(null));
    await flush();
    kickCtxPaymentRetry("w1", "testnet");
    await flush();
    expect(calls).toHaveLength(2);
    kickCtxPaymentRetry("w2", "testnet");
    expect(calls).toHaveLength(2);
  });
});

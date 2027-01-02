// A payment refused for an earlier step: the page is told each time its quote answers otherwise, and how.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { environmentManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { appError } from "../onboarding/testWorld";
import type { Backend } from "./backend";
import type { ShieldQuote } from "./generated/types";
import { QUERY_DEFAULTS } from "./queryDefaults";
import { BackendContext, SEND_ROUTE_POLL_MS, useEarlierStep } from "./queries";

// The query client takes a page without `window` as it loads for a server, where nothing is asked again by time.
environmentManager.setIsServer(() => false);

const earlier = (artifact: string, sending = false) => appError("shielded.earlier_step", { kind: "earlierStep", artifact, sending });
const PAY = { recipient: "tdash1z", duffs: 1_000, coins: null };

let root: Root;
let client: QueryClient;
let answer: () => Promise<ShieldQuote>;
let asked: number;
let refused: unknown;
const changed = vi.fn();

function Look() {
  useEarlierStep("w1", PAY, refused, changed);
  return null;
}

const show = async (now: unknown) => {
  refused = now;
  const backend = { shieldPaymentQuote: () => (asked++, answer()) } as unknown as Backend;
  await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Look)))));
  await pass(1);
};
const pass = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const quotes = async () => ({}) as ShieldQuote;
const refuses = (error: unknown) => () => Promise.reject(error);

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLIFrameElement", class {});
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  asked = 0;
  changed.mockClear();
  client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
});
afterEach(async () => {
  await act(async () => root.unmount());
  client.clear();
  await vi.runAllTimersAsync();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("says nothing while the quote is refused for the same step, and goes on asking", async () => {
  answer = refuses(earlier("a"));
  await show(earlier("a"));
  await pass(3 * SEND_ROUTE_POLL_MS);
  expect(asked).toBe(4);
  expect(changed).not.toHaveBeenCalled();
});

it("goes on asking and telling when the payment is refused for that step again after a change was told", async () => {
  answer = quotes;
  await show(earlier("a"));
  expect(changed.mock.calls).toEqual([[null, true]]);
  answer = refuses(earlier("a"));
  await show(earlier("a"));
  await pass(SEND_ROUTE_POLL_MS);
  expect(asked).toBe(2);
  expect(changed).toHaveBeenCalledTimes(1);
  answer = quotes;
  await pass(SEND_ROUTE_POLL_MS);
  expect(changed.mock.calls).toEqual([[null, true], [null, true]]);
  await pass(SEND_ROUTE_POLL_MS);
  expect(changed).toHaveBeenCalledTimes(3);
});

it("tells another step and that step's new state by name, and stops once nothing is refused for one", async () => {
  for (const now of [earlier("b"), earlier("a", true)]) {
    changed.mockClear();
    answer = refuses(now);
    await show(earlier("a"));
    expect(changed.mock.calls).toEqual([[now, false]]);
    await show(null);
  }
  const before = asked;
  await pass(3 * SEND_ROUTE_POLL_MS);
  expect(asked).toBe(before);
});

it("tells that the step is locked and waits to be finished, and asks on until it is", async () => {
  const pending = appError("shielded.shield_pending", { kind: "txid", txid: "t" });
  answer = refuses(pending);
  await show(earlier("a"));
  expect(changed.mock.calls).toEqual([[pending, false]]);
  await show(pending);
  await pass(2 * SEND_ROUTE_POLL_MS);
  expect(asked).toBe(4);
  expect(changed).toHaveBeenCalledTimes(1);
  answer = quotes;
  await pass(SEND_ROUTE_POLL_MS);
  expect(changed.mock.calls[1]).toEqual([null, true]);
});

it("tells why the coins that the step left can't pay", async () => {
  const spent = appError("shielded.coins_locked");
  answer = refuses(spent);
  await show(earlier("a"));
  expect(changed.mock.calls).toEqual([[spent, true]]);
});

it("takes no word from an answer that says nothing of the step", async () => {
  answer = refuses(appError("platform.unavailable"));
  await show(earlier("a"));
  await pass(SEND_ROUTE_POLL_MS);
  expect(asked).toBe(2);
  expect(changed).not.toHaveBeenCalled();
});

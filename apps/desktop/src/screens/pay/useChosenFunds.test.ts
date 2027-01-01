import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { NetworkInfo, PurchaseIntent, PurchaseMove, TxEstimate, Utxo } from "../../api/generated/types";
import { resetWalletGate } from "../../api/lockGate";
import { BackendContext } from "../../api/queries";
import { forgetScanned } from "../../api/walletScanned";
import { WALLET_A } from "../../onboarding/testWorld";
import { resetShielded } from "../../shielded/flow";
import { FEE_ROOM, resetFunding, runFunding, useShieldedFunding, type FundedEstimate } from "../giftCards/funding";
import { jointWaits, useChosenFunds } from "./payFunds";
import { ALONE } from "./paymentMoves";
import { isHeld, resetAsides } from "./shieldedAlone";
import type { DraftApi, DraftSpec } from "./useDraft";

const AMOUNT = 50_000_000;
const SPEC: DraftSpec = {
  recipient: { address: "yMerchant", amount: AMOUNT, subtractFeeFromAmount: false, label: null, message: null },
  payee: null,
  more: [],
  source: { kind: "any" },
  fee: { kind: "recommended", targetBlocks: 6 },
  change: { kind: "auto" },
};
const network = { dirName: "testnet", kind: "testnet", unitName: "tDASH", unitAtom: "tduff" } as unknown as NetworkInfo;
const own = { fee: 192, totalSent: AMOUNT, change: null, inputCount: 1 } as TxEstimate;

/** No payment waits for the Dash that moved: the next one may use it. */
const free = () => !isHeld(WALLET_A, "yMoved");

/** A Shielded balance of 1.25 DASH, and a move whose coin lands once `land` is called. */
function world() {
  let landed = false;
  const coin = { outpoint: { txid: "ab".repeat(32), vout: 0 }, address: "yMoved", amount: AMOUNT + FEE_ROOM, spendable: true, dustLocked: false, receivedUnconfirmed: false, confirmations: 1, instantLocked: true, chainLocked: false } as Utxo;
  const kept: (PurchaseMove & Pick<PurchaseIntent, "provider" | "order">)[] = [];
  const answer = { view: { id: null, to: "core", address: "yMoved", credits: "1", feeCredits: "1", movedCredits: "0", leftCredits: "5", remainingCredits: "0", state: "done" }, balance: "1", stopped: null, unresolved: null, pendingReason: null, record: null };
  /** The engine keeps each move with the payment it was made for. */
  const keep = (credits: string, purchase: PurchaseIntent) => void kept.push({ ...purchase, id: "m", address: "yMoved", at: Math.floor(Date.now() / 1000), brings: Number(BigInt(credits) / 1000n), arriving: true, maybePaid: false });
  const b = {
    locale: "en",
    shieldedStatus: async () => ({ active: true, ready: true, spendsAvailable: true, balance: "125000000000", unseen: "0" }),
    shieldedSyncInfo: async () => ({ active: true, established: true }),
    shieldedMoveQuote: async (_w: string, _to: string, credits: string) => ({ credits, feeCredits: "275000000", totalCredits: String(BigInt(credits) + 275_000_000n), expectedDuffs: Number(BigInt(credits) / 1000n), grant: { maxDuffs: 0, maxCredits: credits }, transitions: 1 }),
    shieldedMove: async (...args: Parameters<Backend["shieldedMove"]>) => (keep(args[2], args[6]!), answer),
    purchaseMoves: async (_w: string, provider: string, order: string) => kept.filter((m) => m.provider === provider && m.order === order).map((m) => ({ ...m, arriving: !landed })),
    stopPurchaseMoves: async () => null,
    spendUnconfirmedChange: async () => true,
    syncStatus: async () => ({ running: true, caughtUp: true, tipHeight: 100, phases: [], scan: null }),
    walletScanHeight: async () => 100,
    utxos: async () => (landed ? [coin] : []),
  };
  return { b: b as unknown as Backend, answer, keep, land: () => void (landed = true) };
}

let root: ReturnType<typeof createRoot> | null = null;
let client: QueryClient;
beforeEach(() => {
  resetWalletGate(false);
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  client = new QueryClient();
});
afterEach(async () => {
  await act(async () => root?.unmount());
  root = null;
  client.clear();
  // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
  await new Promise((done) => setTimeout(done));
  resetAsides();
  resetFunding();
  forgetScanned();
  resetShielded();
  resetWalletGate(false);
  vi.unstubAllGlobals();
});

/** A payment confirmed from its page, which closes while the Dash is on its way. */
async function closedWhileWaiting(prepare: DraftApi["prepare"], estimate: DraftApi["estimate"] = async () => own) {
  const w = world();
  const base = { estimate, prepare, broadcast: async () => ({ txid: "cd".repeat(32) }), spendOnly: async () => undefined } as unknown as DraftApi;
  let draft!: DraftApi;
  function Page() {
    draft = useChosenFunds(WALLET_A, base, network, 0, "Dash moved.", "shielded");
    return null;
  }
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  await act(async () => root!.render(createElement(QueryClientProvider, { client }, createElement(BackendContext, { value: w.b }, createElement(Page)))));
  const shown = await draft.estimate(SPEC);
  const funding = draft.funding!(shown, SPEC)!;
  w.land();
  const shieldedMove = vi.spyOn(w.b as Backend, "shieldedMove");
  const running = funding.run("grant", 5);
  running.catch(() => undefined);
  await act(async () => root!.unmount());
  root = null;
  await running;
  expect(shieldedMove.mock.calls.map((args) => args[5])).toEqual([5]);
  return { draft, funding };
}

it("a payment whose page closed keeps its Dash until it is signed", async () => {
  const during: boolean[] = [];
  const { draft } = await closedWhileWaiting(async () => {
    during.push(free());
    throw new Error("refused");
  });
  expect(free()).toBe(false);
  await expect(draft.prepare(SPEC, "grant")).rejects.toThrow("refused");
  expect(during).toEqual([false]);
  // Refused: the next payment may use it.
  expect(free()).toBe(true);
});

it("a payment that stops before it is signed gives its Dash to the next one", async () => {
  const { funding } = await closedWhileWaiting(async () => Promise.reject(new Error("unused")));
  expect(free()).toBe(false);
  funding.giveUp!();
  expect(free()).toBe(true);
});

it("a payment refused while it waits says why in a payment's words", async () => {
  let paid = false;
  const estimate = async () => {
    if (paid) throw { code: "uri.payment_request_paid", message: "engine words", data: null };
    paid = true;
    return own;
  };
  await expect(closedWhileWaiting(async () => Promise.reject(new Error("unused")), estimate)).rejects.toMatchObject({ text: "A payment for this request was already started from this wallet. Check Activity." });
});

/** A payment of `choice` waiting for its Dash, on a page that shows. */
async function waiting(choice: "shielded" | "auto", base: Partial<DraftApi> = {}, w = world()) {
  let draft!: DraftApi;
  const made = { estimate: async () => own, broadcast: async () => ({ txid: "cd".repeat(32) }), spendOnly: vi.fn(async () => undefined), ...base } as unknown as DraftApi;
  function Page() {
    draft = useChosenFunds(WALLET_A, made, network, 0, "Dash moved.", choice);
    return null;
  }
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  await act(async () => root!.render(createElement(QueryClientProvider, { client }, createElement(BackendContext, { value: w.b }, createElement(Page)))));
  return { w, draft: () => draft, made };
}

it("after a restart the next payment takes the Dash that moved, and one that is refused leaves it", async () => {
  const w = world();
  w.keep(String((AMOUNT + FEE_ROOM) * 1000), { ...ALONE, duffs: AMOUNT });
  const shieldedMove = vi.fn();
  Object.assign(w.b, { shieldedMove });
  const { draft } = await waiting("auto", { prepare: async () => Promise.reject(new Error("refused")) }, w);
  const shown = await draft().estimate(SPEC);
  expect((shown as FundedEstimate).fundedBy).toMatchObject({ credits: null, alone: true });
  w.land();
  await draft().funding!(shown, SPEC)!.run(null);
  expect(free()).toBe(false);
  await expect(draft().prepare(SPEC, "grant")).rejects.toThrow("refused");
  expect([free(), shieldedMove.mock.calls]).toEqual([true, []]);
});

it("a lock ends a payment that waits for its Dash, though the wallet is unlocked before the next read", async () => {
  vi.useFakeTimers();
  try {
    const { w, draft, made } = await waiting("shielded");
    const funding = draft().funding!(await draft().estimate(SPEC), SPEC)!;
    const running = funding.run("grant");
    const ended = expect(running).rejects.toMatchObject({ text: "Dash moved.", moved: true });
    await vi.advanceTimersByTimeAsync(10);
    expect(free()).toBe(false);
    resetWalletGate(true);
    resetWalletGate(false);
    expect(free()).toBe(true);
    w.land();
    await vi.advanceTimersByTimeAsync(3_000);
    await ended;
    expect(made.spendOnly).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

it("a draft that ended for good ends the payment that waits with it", async () => {
  vi.useFakeTimers();
  try {
    let ended = false;
    const { draft } = await waiting("shielded", { ended: () => ended });
    const running = draft().funding!(await draft().estimate(SPEC), SPEC)!.run("grant");
    const refused = expect(running).rejects.toMatchObject({ moved: true });
    await vi.advanceTimersByTimeAsync(10);
    ended = true;
    expect(free()).toBe(true);
    await vi.advanceTimersByTimeAsync(3_000);
    await refused;
  } finally {
    vi.useRealTimers();
  }
});

/** A payment of 1.5 DASH from both balances: 1 in the Dash wallet, 1.25 in Shielded. */
async function fromBoth(move?: () => Promise<unknown>) {
  const spec = { ...SPEC, recipient: { address: "yMerchant", amount: 150_000_000, subtractFeeFromAmount: false, label: null, message: null } } as DraftSpec;
  const short = { code: "send.amount_exceeds_balance", message: "short", data: { kind: "duffs", needed: null, available: 100_000_000 } };
  const estimate = vi.fn(async (): Promise<TxEstimate> => Promise.reject(short));
  const prepare = async (_spec: DraftSpec, grant: string) => (grant === "refused" ? Promise.reject(new Error("refused")) : { draft: 1, prepared: {} });
  const { draft, w } = await waiting("auto", { estimate, prepare } as unknown as Partial<DraftApi>);
  const answered = w.answer;
  const shieldedMove = vi.fn(async (...args: Parameters<Backend["shieldedMove"]>) => {
    const o = await (move?.() ?? answered);
    w.keep(args[2], args[6]!);
    return o;
  });
  Object.assign(w.b, {
    shieldedMove,
    shieldedMoveQuote: async (_w: string, _to: string, credits: string) => {
      if (BigInt(credits) > 100_000_000_000n) throw { code: "shielded.insufficient_funds", message: "", data: null };
      return { credits, feeCredits: "275000000", totalCredits: String(BigInt(credits) + 275_000_000n), expectedDuffs: Number(BigInt(credits) / 1000n), grant: { maxDuffs: 0, maxCredits: credits }, transitions: 1 };
    },
    coinjoinStatus: async () => ({ balances: { fullyMixed: 0 } }),
  });
  const pay = async () => draft().funding!(await draft().estimate(spec), spec)!.run("grant", 5);
  return { spec, estimate, shieldedMove, answered, draft, pay };
}

it("a payment both balances make is ended by a lock too, and never estimated on another draft after it", async () => {
  vi.useFakeTimers();
  try {
    const { estimate, pay, shieldedMove } = await fromBoth();
    const refused = expect(pay()).rejects.toMatchObject({ text: "Dash moved.", moved: true });
    await vi.advanceTimersByTimeAsync(10);
    expect(shieldedMove.mock.calls.map((args) => args[5])).toEqual([5]);
    const asked = estimate.mock.calls.length;
    resetWalletGate(true);
    resetWalletGate(false);
    await vi.advanceTimersByTimeAsync(3_000);
    await refused;
    expect(estimate).toHaveBeenCalledTimes(asked);
  } finally {
    vi.useRealTimers();
  }
});

it("a payment both balances make keeps its Dash until it is signed or given up: Home does not say meanwhile that it was not sent", async () => {
  for (const ends of ["signed", "refused", "given up"]) {
    const { spec, estimate, draft } = await fromBoth();
    const funding = draft().funding!(await draft().estimate(spec), spec)!;
    expect(jointWaits(WALLET_A)).toBe(false);
    const refuse = estimate.getMockImplementation()!;
    let asked = 0;
    estimate.mockImplementation(async () => (++asked === 1 ? refuse() : own));
    await funding.run("grant");
    expect(jointWaits(WALLET_A)).toBe(true);
    if (ends === "given up") funding.giveUp!();
    else await draft().prepare(spec, ends).catch(() => undefined);
    expect(jointWaits(WALLET_A), ends).toBe(false);
    await act(async () => root?.unmount());
  }
});

it("one a lock cut while its Dash was still moving: no other moves until that answered, and the next one counts on it", async () => {
  let answer!: (o: unknown) => void;
  const { spec, shieldedMove, answered, draft, pay } = await fromBoth(() => new Promise((done) => (answer = done)));
  const paying = pay();
  const refused = expect(paying).rejects.toMatchObject({ text: "Dash moved.", moved: true });
  await vi.waitFor(() => expect(shieldedMove).toHaveBeenCalled());
  resetWalletGate(true);
  resetWalletGate(false);
  await expect(draft().estimate(spec)).rejects.toMatchObject({ text: "Dash moved.", moved: true });
  answer(answered);
  await refused;
  expect((await draft().estimate(spec) as FundedEstimate).fundedBy).toMatchObject({ credits: null });
  expect(shieldedMove).toHaveBeenCalledTimes(1);
});

it("one the Dash wallet could pay by itself says nothing of Dash that moved", async () => {
  const { spec, estimate, shieldedMove, draft } = await fromBoth();
  const funding = draft().funding!(await draft().estimate(spec), spec)!;
  estimate.mockImplementation(async () => {
    resetWalletGate(true);
    return own;
  });
  await expect(funding.run("grant")).rejects.toMatchObject({ code: "send.cancelled" });
  expect(shieldedMove).not.toHaveBeenCalled();
});

it("one cut while the Dash wallet is still asked whether it is short moves nothing", async () => {
  const { spec, estimate, shieldedMove, draft } = await fromBoth();
  const funding = draft().funding!(await draft().estimate(spec), spec)!;
  const refuse = estimate.getMockImplementation()!;
  estimate.mockImplementation(async () => {
    resetWalletGate(true);
    return refuse();
  });
  await expect(funding.run("grant")).rejects.toMatchObject({ code: "send.cancelled" });
  expect(shieldedMove).not.toHaveBeenCalled();
});

it.each([[{ giftOrder: true }, "Check the order before you pay again."], [{ giftOrderId: "order-1" }, "Check the order before you pay again."], [{}, "Dash moved."]])("a payment for %o refused while it waits for its Dash ends with: %s", async (order, end) => {
  const w = world();
  const short = { code: "send.amount_exceeds_balance", message: "", data: { kind: "duffs", needed: null, available: 0 } };
  let asked = 0;
  // Short at the review and as the payment starts; the order's refusal once its Dash moved.
  const estimate = async (): Promise<TxEstimate> => Promise.reject(++asked <= 2 ? short : { code: "invalid_argument", message: "This order is no longer awaiting payment.", data: null });
  const base = { ...order, estimate } as unknown as DraftApi;
  let draft!: DraftApi;
  function Page() {
    draft = useShieldedFunding(WALLET_A, base, network, 0, { moved: "Dash moved." });
    return null;
  }
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  await act(async () => root!.render(createElement(QueryClientProvider, { client }, createElement(BackendContext, { value: w.b }, createElement(Page)))));
  const funding = draft.funding!(await draft.estimate(SPEC), SPEC)!;
  await expect(funding.run("grant")).rejects.toMatchObject({ text: expect.stringMatching(new RegExp(`${end}$`)), moved: true });
  expect(asked).toBe(3);
});

it("left to the wallet, Dash both balances' move left on its way still pays while the wallet is scanned again", async () => {
  const w = world();
  const short = { code: "send.amount_exceeds_balance", message: "", data: { kind: "duffs", needed: null, available: 0 } };
  Object.assign(w.b, { coinjoinStatus: async () => ({ balances: { fullyMixed: 0 } }) });
  const plan = { credits: String((AMOUNT + FEE_ROOM) * 1000), arrives: AMOUNT + FEE_ROOM, cost: 1, grant: { maxDuffs: 0, maxCredits: "1" } };
  const estimate = async () => Promise.reject(short);
  await runFunding(w.b, WALLET_A, estimate, SPEC, plan, "g", 0, String, async () => undefined).catch(() => undefined);
  Object.assign(w.b, { walletScanHeight: async () => 5 });
  const base = { estimate, prepare: async () => undefined, broadcast: async () => undefined, spendOnly: async () => undefined } as unknown as DraftApi;
  let draft!: DraftApi;
  function Page() {
    draft = useChosenFunds(WALLET_A, base, network, 0, "Dash moved.", "auto");
    return null;
  }
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  await act(async () => root!.render(createElement(QueryClientProvider, { client }, createElement(BackendContext, { value: w.b }, createElement(Page)))));
  await expect(draft.estimate(SPEC)).resolves.toMatchObject({ fundedBy: { credits: null } });
  // Nothing on its way: it waits for the scan.
  Object.assign(w.b, { purchaseMoves: async () => [] });
  await expect(draft.estimate(SPEC)).rejects.toMatchObject({ text: "The wallet is still syncing. Try again once it has finished." });
});

it("pays a username from the Dash wallet only once Shielded was looked at, unless the user picked it", async () => {
  const w = world();
  const looked = { done: false };
  Object.assign(w.b, {
    shieldedStatus: async () => ({ active: true, ready: looked.done, spendsAvailable: true, balance: "0", unseen: "0" }),
    shieldedSyncInfo: async () => ({ active: true, spendsAvailable: true, account: "bound", used: false, established: looked.done }),
  });
  const base = { estimate: async () => own, prepare: async () => { throw new Error("not here"); }, broadcast: async () => ({ txid: "cd".repeat(32) }), spendOnly: async () => undefined } as unknown as DraftApi;
  const drafts: Record<string, DraftApi> = {};
  function Page() {
    drafts.auto = useChosenFunds(WALLET_A, base, network, 0, "", "auto", true, true, true);
    drafts.core = useChosenFunds(WALLET_A, base, network, 0, "", "core", true, true, true);
    drafts.picked = useChosenFunds(WALLET_A, base, network, 0, "", "core", true, true);
    return null;
  }
  const noop = () => {};
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  await act(async () => root!.render(createElement(QueryClientProvider, { client }, createElement(BackendContext, { value: w.b }, createElement(Page)))));
  const waits = { wait: "start" };
  await expect(drafts.auto.estimate(SPEC)).rejects.toMatchObject(waits);
  await expect(drafts.core.estimate(SPEC)).rejects.toMatchObject(waits);
  await expect(drafts.picked.estimate(SPEC)).resolves.toEqual(own);
  looked.done = true;
  for (const draft of Object.values(drafts)) await expect(draft.estimate(SPEC)).resolves.toMatchObject({ totalSent: AMOUNT });
});

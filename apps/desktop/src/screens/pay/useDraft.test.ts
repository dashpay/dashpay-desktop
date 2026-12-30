import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import { BackendContext } from "../../api/queries";
import { resetWalletGate } from "../../api/lockGate";
import { showToast } from "../../components/toast";
import { SIGNED_BEFORE_LOCK } from "../../api/send";
import { ui } from "../../app/ui";
import { useDraft, type DraftApi, type DraftSpec } from "./useDraft";

const closed: number[] = [];
vi.mock(import("../../api/generated/commands"), async (importOriginal) => ({
  ...(await importOriginal()),
  closeDraft: async (draft: number) => {
    closed.push(draft);
    return true;
  },
}));
vi.mock(import("../../components/toast"), async (importOriginal) => ({ ...(await importOriginal()), showToast: vi.fn() }));

const SPEC: DraftSpec = {
  recipient: { address: "yAddress", amount: 5, subtractFee: false, label: null, message: null },
  payee: null,
  more: [],
  source: { kind: "any" },
  fee: { kind: "normal" },
  change: { kind: "auto" },
} as unknown as DraftSpec;

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

function fakeBackend(prepare: Promise<void>) {
  let drafts = 0;
  const live = new Set<number>();
  const b = {
    newTxDraft: async () => {
      const d = ++drafts;
      live.add(d);
      return d;
    },
    draftSetRecipients: async () => undefined,
    draftSetSource: async () => undefined,
    draftSetFee: async () => undefined,
    draftSetChange: async () => undefined,
    draftPrepare: async (d: number) => {
      await prepare;
      if (closed.includes(d)) throw { code: "app.unknown_handle", message: "closed", data: null };
      return { handle: 10 + d, summary: {} };
    },
    draftBroadcast: async (d: number) => {
      if (closed.includes(d)) throw { code: "app.unknown_handle", message: "closed", data: null };
      return { txid: "ab".repeat(32) };
    },
  };
  return { b: b as unknown as Backend, made: () => drafts };
}

let root: ReturnType<typeof createRoot>;
let draft!: DraftApi;

beforeEach(() => {
  closed.length = 0;
  resetWalletGate(false);
  ui.set({ walletId: "w" });
  const noop = () => {};
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

function Page({ locked, order }: { locked: boolean; order?: string }) {
  draft = useDraft("w", locked, order);
  return null;
}

async function mount(b: Backend, locked = false, order?: string) {
  await act(async () => root.render(createElement(BackendContext.Provider, { value: b }, createElement(Page, { locked, order }))));
}

it("a payment closed and left while it signs still broadcasts, and its draft closes once it settles", async () => {
  const signing = deferred<void>();
  const { b } = fakeBackend(signing.promise);
  await mount(b);
  const api = draft;
  const release = api.own!();
  const prepared = api.prepare(SPEC, "grant");
  await act(async () => root.unmount());
  expect(closed).toEqual([]);
  signing.resolve();
  const { draft: d, prepared: p } = await prepared;
  await expect(api.broadcast(d, p.handle)).resolves.toEqual({ txid: "ab".repeat(32) });
  expect(closed).toEqual([]);
  release();
  await vi.waitFor(() => expect(closed).toEqual([d]));
});

it("a payment left while it authorizes signs on a draft that closes once it settles", async () => {
  const { b, made } = fakeBackend(Promise.resolve());
  await mount(b);
  const api = draft;
  const release = api.own!();
  await act(async () => root.unmount());
  const { draft: d, prepared: p } = await api.prepare(SPEC, "grant");
  await api.broadcast(d, p.handle);
  release();
  await vi.waitFor(() => expect(closed).toEqual([d]));
  expect(made()).toBe(1);
});

it("the draft a payment is approved by is the one it signs on, holding what was reviewed", async () => {
  const { b, made } = fakeBackend(Promise.resolve());
  const wrote = vi.spyOn(b, "draftSetRecipients");
  await mount(b);
  const approved = await draft.open(SPEC);
  expect(wrote).toHaveBeenLastCalledWith(approved, [SPEC.recipient], null, []);
  expect((await draft.prepare(SPEC, "grant")).draft).toBe(approved);
  expect(made()).toBe(1);
  await act(async () => root.unmount());
});

it("held to the coins that moved for it, a payment is written with those alone until it is freed", async () => {
  const { b } = fakeBackend(Promise.resolve());
  const source = vi.spyOn(b, "draftSetSource");
  await mount(b);
  const coins = [{ txid: "cd".repeat(32), vout: 1 }];
  await draft.spendOnly!(coins);
  await draft.prepare(SPEC, "grant");
  expect(source).toHaveBeenLastCalledWith(1, { kind: "outpoints", outpoints: coins });
  await draft.spendOnly!(null);
  await draft.prepare(SPEC, "grant");
  expect(source).toHaveBeenLastCalledWith(1, { kind: "any" });
  await act(async () => root.unmount());
});

it("a lock still closes the draft of a payment under way, though its page went", async () => {
  const signing = deferred<void>();
  const { b } = fakeBackend(signing.promise);
  await mount(b);
  const api = draft;
  const release = api.own!();
  const prepared = api.prepare(SPEC, "grant");
  await act(async () => root.unmount());
  expect(closed).toEqual([]);
  resetWalletGate(true);
  await vi.waitFor(() => expect(closed).toEqual([1]));
  signing.resolve();
  await expect(prepared).rejects.toBeDefined();
  release();
  await Promise.resolve();
  expect(closed).toEqual([1]);
});

it("another wallet shown closes the draft of a payment under way at once", async () => {
  const signing = deferred<void>();
  const { b, made } = fakeBackend(signing.promise);
  await mount(b);
  const api = draft;
  const release = api.own!();
  await api.estimate(SPEC).catch(() => null);
  const prepared = api.prepare(SPEC, "grant");
  ui.set({ walletId: "v" });
  await act(async () => root.unmount());
  await vi.waitFor(() => expect(closed).toEqual([1]));
  signing.resolve();
  await expect(prepared).rejects.toBeDefined();
  release();
  expect(made()).toBe(1);
});

it("a payment left while it authorizes makes no draft once another wallet is shown, even after it returns", async () => {
  const { b, made } = fakeBackend(Promise.resolve());
  await mount(b);
  const api = draft;
  const release = api.own!();
  await act(async () => root.unmount());
  ui.set({ walletId: "v" });
  ui.set({ walletId: "w" });
  await expect(api.prepare(SPEC, "grant")).rejects.toMatchObject({ code: "send.cancelled" });
  expect(made()).toBe(0);
  release();
});

it("a payment left while it authorizes makes no draft once the wallet locks", async () => {
  const { b, made } = fakeBackend(Promise.resolve());
  await mount(b);
  const api = draft;
  const release = api.own!();
  await act(async () => root.unmount());
  resetWalletGate(true);
  await expect(api.prepare(SPEC, "grant")).rejects.toMatchObject({ code: "send.cancelled" });
  expect(made()).toBe(0);
  release();
});

it("switching wallets during a Trezor broadcast waits for it and warns on close", async () => {
  const receipt = deferred<string>();
  const { b } = fakeBackend(Promise.resolve());
  b.draftCreateUnsigned = async () => "unsigned";
  b.broadcastPsbt = vi.fn(() => receipt.promise);
  await mount(b);
  const release = draft.own!();
  const payment = await draft.createUnsigned(SPEC);
  const sent = payment.broadcast("signed");
  expect(b.broadcastPsbt).toHaveBeenCalledWith("signed", 1);
  ui.set({ walletId: "v" });
  await act(async () => root.unmount());
  expect(closed).toEqual([]);
  receipt.resolve("txid");
  await sent;
  release();
  await vi.waitFor(() => expect(closed).toEqual([1]));
  expect(showToast).toHaveBeenCalledWith(SIGNED_BEFORE_LOCK);
});

it("says whom each payment is to, and what the user was warned of; `null` for an order's own address", async () => {
  const payee = { identity: "them", shielded: null, dash: null };
  const told = async (spec: DraftSpec, order?: string) => {
    closed.length = 0;
    const { b } = fakeBackend(Promise.resolve());
    const said = vi.fn(async (..._: unknown[]) => undefined);
    b.draftSetRecipients = said as unknown as Backend["draftSetRecipients"];
    b.giftCardDraft = b.newTxDraft;
    await mount(b, false, order);
    await draft.prepare(spec, "grant");
    await act(async () => root.render(null));
    return said.mock.calls[0].slice(2);
  };
  expect(await told({ ...SPEC, payee, acceptEarlier: ["warned"] })).toEqual([payee, ["warned"]]);
  expect(await told({ ...SPEC, payee: null })).toEqual([null, []]);
  expect(await told({ ...SPEC, payee: null }, "order")).toEqual([null, null]);
});

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectiveDashPayStatus, forgetCreatedWallet, isCreatedWallet, noteCreatedWallet } from "./createdWallet";
import type { Backend } from "../api/backend";
import type { DashPayStatus, NetworkInfo } from "../api/generated/types";
import { BackendContext, keys, useDashPayShell } from "../api/queries";
import { homeCard, type StatusInputs } from "../dashpay/status";
import { useStatusInputs } from "../dashpay/queries";
import { sidebarJoins } from "../components/shell";

const store = new Map<string, string>();
const storage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => void store.set(k, v),
  removeItem: (k: string) => void store.delete(k),
};

const baseInputs = (status: StatusInputs["status"], syncPercent: number | null = null): StatusInputs => ({
  status,
  statusError: false,
  main: undefined,
  registration: undefined,
  lock: "unlocked",
  deviceUnlocked: false,
  syncPercent,
  networkStopped: false,
  date: () => "Jan 1, 2026",
  amount: (d) => `${d} tDASH`,
  discreet: false,
  instant: undefined,
});

describe("createdWallet (issue 2398)", () => {
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", storage);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("treats startupIncomplete lookup and discovery failures on a newly created wallet as Join DashPay", () => {
    noteCreatedWallet("new-1");
    expect(isCreatedWallet("new-1")).toBe(true);

    for (const startup of ["notRun", "starting", "discoveryFailed", "identityUnsettled"] as const) {
      // Unread sync, stopped uncaught-up sync, and actively syncing all retain waitingForSync.
      for (const sync of [undefined, { caughtUp: false }] as const) {
        const whileWaiting = effectiveDashPayStatus("new-1", { kind: "startupIncomplete", startup }, sync);
        expect(whileWaiting).toEqual({ kind: "noIdentity", reason: "waitingForSync" });
        expect(sidebarJoins(whileWaiting)).toBe(true);
        const card = homeCard(baseInputs(whileWaiting, sync ? 42 : null));
        expect(card?.state).toBe("joinWaiting");
        expect(card?.action?.label).toBe("Join DashPay");
      }

      const synced = effectiveDashPayStatus("new-1", { kind: "startupIncomplete", startup }, { caughtUp: true });
      expect(synced).toEqual({ kind: "noIdentity", reason: null });
      expect(sidebarJoins(synced)).toBe(true);
      expect(homeCard(baseInputs(synced))?.state).toBe("join");
    }
  });

  it("keeps seedBindingUnverified and restored wallets unchanged", () => {
    noteCreatedWallet("new-1");
    expect(effectiveDashPayStatus("new-1", { kind: "startupIncomplete", startup: "seedBindingUnverified" }, { caughtUp: false })).toEqual({
      kind: "startupIncomplete",
      startup: "seedBindingUnverified",
    });
    expect(effectiveDashPayStatus("restored-1", { kind: "startupIncomplete", startup: "discoveryFailed" }, { caughtUp: false })).toEqual({
      kind: "startupIncomplete",
      startup: "discoveryFailed",
    });
    forgetCreatedWallet("new-1");
    expect(isCreatedWallet("new-1")).toBe(false);
  });
});

// The engine alternates live reads ("no identity yet, waiting for sync") with snapshot reads taken
// while a sync pass holds the wallet (`startupIncomplete`, startup `noIdentity`). Both hooks must keep
// Join through the whole first sync, and drop the mark only once an identity or registration shows.
describe("created wallet through the DashPay hooks", () => {
  const NETWORK: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
  const seen: { shell: DashPayStatus | undefined; home: DashPayStatus | undefined }[] = [];
  let reads: DashPayStatus[] = [];
  let root: Root;
  let client: QueryClient;

  function Probe() {
    const shell = useDashPayShell("new-1").status;
    const home = useStatusInputs("new-1", NETWORK).inputs.status;
    seen.push({ shell, home });
    return null;
  }

  const never = () => new Promise<never>(() => undefined);
  const backend = new Proxy({ locale: "en-US", dashpayStatus: async () => reads.shift()! } as Record<string | symbol, unknown>, {
    get: (target, prop) => (prop in target ? target[prop] : prop === "then" ? undefined : never),
  }) as unknown as Backend;

  const settle = () => act(async () => new Promise((r) => setTimeout(r, 20)));
  const read = async (status: DashPayStatus) => {
    reads.push(status);
    await act(async () => void client.invalidateQueries({ queryKey: keys.dashpayStatus("new-1") }));
    await settle();
    return seen[seen.length - 1];
  };

  beforeEach(async () => {
    store.clear();
    vi.stubGlobal("localStorage", storage);
    const noop = () => {};
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    seen.length = 0;
    reads = [{ kind: "startupIncomplete", startup: "starting" }];
    noteCreatedWallet("new-1");
    await act(async () => root.render(createElement(BackendContext.Provider, { value: backend }, createElement(QueryClientProvider, { client }, createElement(Probe)))));
    await settle();
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    client.clear();
    vi.unstubAllGlobals();
  });

  it("a live no-identity read, then a snapshot read, keeps Join on Home and in the sidebar", async () => {
    const joinWaiting = { kind: "noIdentity", reason: "waitingForSync" };
    expect(seen[seen.length - 1]).toEqual({ shell: joinWaiting, home: joinWaiting });
    expect(await read({ kind: "noIdentity", reason: "waitingForSync" })).toEqual({ shell: joinWaiting, home: joinWaiting });
    const snapshot = await read({ kind: "startupIncomplete", startup: "noIdentity" });
    expect(snapshot).toEqual({ shell: joinWaiting, home: joinWaiting });
    expect(sidebarJoins(snapshot.shell)).toBe(true);
    expect(homeCard(baseInputs(snapshot.home))?.state).toBe("joinWaiting");
    expect(isCreatedWallet("new-1")).toBe(true);
  });

  it("an identity or a registration drops the mark: a later snapshot read looks the identity up", async () => {
    for (const known of [
      { kind: "registering", draft: "d" },
      { kind: "contestPending", identity: "i", label: "alice", endsAt: null, votePollMs: null, others: [] },
      { kind: "ready", main: "i" },
    ] satisfies DashPayStatus[]) {
      noteCreatedWallet("new-1");
      await read(known);
      expect(isCreatedWallet("new-1")).toBe(false);
      const snapshot = { kind: "startupIncomplete", startup: "noIdentity" } as const;
      expect(await read(snapshot)).toEqual({ shell: snapshot, home: snapshot });
    }
  });
});

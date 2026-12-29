import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { errorMessage } from "../api/errorText";
import { BackendContext, keys } from "../api/queries";
import { feedSync } from "../api/syncDisplay";
import { IpcBackend } from "../api/tauri";
import { ui } from "../app/ui";
import { installFixture } from "../fixture";
import { sampleError } from "../fixture/errors";
import { FIXTURE_WALLET_ID as walletId } from "../fixture/scenarios";
import { Overview } from "./Overview";

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get, server) => react.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const RECENT_FILTER = { categories: [], text: null, sort: "newestFirst" as const };
const PLATFORM_ROW = {
  id: "pa-1",
  kind: "incoming" as const,
  state: "done" as const,
  credits: "30000000000",
  address: "tdash1platformexample0000000000000000000000",
  to: null,
  expectedDuffs: null,
  feeCredits: null,
  at: 1_775_000_000,
  mayLand: false,
  estimated: false,
};

interface FakeNode {
  nodeType: number;
  tagName: string;
  nodeName: string;
  namespaceURI: string;
  ownerDocument: FakeDocument;
  parentNode: FakeNode | null;
  childNodes: FakeNode[];
  attrs: Map<string, string>;
  textContent: string;
  nodeValue: string;
  style: Record<string, unknown> & { setProperty(k: string, v: string): void; removeProperty(k: string): void };
  className: string;
  tabIndex: number;
  disabled: boolean;
  hidden: boolean;
  [key: string]: unknown;
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
  getAttribute(name: string): string | null;
  appendChild(child: FakeNode): FakeNode;
  insertBefore(child: FakeNode, ref: FakeNode | null): FakeNode;
  removeChild(child: FakeNode): FakeNode;
  addEventListener(): void;
  removeEventListener(): void;
  focus(): void;
}

interface FakeDocument {
  nodeType: number;
  defaultView: unknown;
  documentElement: FakeNode;
  body: FakeNode;
  activeElement: FakeNode | null;
  createElement(tag: string): FakeNode;
  createElementNS(ns: string, tag: string): FakeNode;
  createTextNode(text: string): FakeNode;
  createComment(text: string): FakeNode;
  addEventListener(): void;
  removeEventListener(): void;
  querySelector(): null;
}

function makeFakeDom() {
  const noop = () => {};
  const makeNode = (doc: FakeDocument, nodeType: number, tag: string, text = ""): FakeNode => {
    const node: FakeNode = {
      nodeType,
      tagName: tag.toUpperCase(),
      nodeName: nodeType === 3 ? "#text" : nodeType === 8 ? "#comment" : tag.toUpperCase(),
      namespaceURI: "http://www.w3.org/1999/xhtml",
      ownerDocument: doc,
      parentNode: null,
      childNodes: [],
      attrs: new Map(),
      textContent: text,
      nodeValue: text,
      style: {
        setProperty(k: string, v: string) {
          this[k] = v;
        },
        removeProperty(k: string) {
          delete this[k];
        },
      },
      className: "",
      tabIndex: -1,
      disabled: false,
      hidden: false,
      setAttribute(name: string, value: string) {
        this.attrs.set(name, String(value));
      },
      removeAttribute(name: string) {
        this.attrs.delete(name);
      },
      getAttribute(name: string) {
        return this.attrs.get(name) ?? null;
      },
      appendChild(child: FakeNode) {
        if (child.parentNode) child.parentNode.removeChild(child);
        child.parentNode = this;
        this.childNodes.push(child);
        return child;
      },
      insertBefore(child: FakeNode, ref: FakeNode | null) {
        if (child.parentNode) child.parentNode.removeChild(child);
        child.parentNode = this;
        const idx = ref ? this.childNodes.indexOf(ref) : -1;
        if (idx >= 0) this.childNodes.splice(idx, 0, child);
        else this.childNodes.push(child);
        return child;
      },
      removeChild(child: FakeNode) {
        const idx = this.childNodes.indexOf(child);
        if (idx >= 0) this.childNodes.splice(idx, 1);
        child.parentNode = null;
        return child;
      },
      addEventListener: noop,
      removeEventListener: noop,
      focus: noop,
    };
    Object.defineProperty(node, "firstChild", { get: () => node.childNodes[0] ?? null });
    Object.defineProperty(node, "lastChild", { get: () => node.childNodes[node.childNodes.length - 1] ?? null });
    Object.defineProperty(node, "nextSibling", {
      get: () => {
        if (!node.parentNode) return null;
        const idx = node.parentNode.childNodes.indexOf(node);
        return idx >= 0 ? (node.parentNode.childNodes[idx + 1] ?? null) : null;
      },
    });
    return node;
  };
  const doc: FakeDocument = {
    nodeType: 9,
    defaultView: null,
    documentElement: null as unknown as FakeNode,
    body: null as unknown as FakeNode,
    activeElement: null,
    createElement(tag: string) {
      return makeNode(doc, 1, tag);
    },
    createElementNS(_ns: string, tag: string) {
      return makeNode(doc, 1, tag);
    },
    createTextNode(text: string) {
      return makeNode(doc, 3, "#text", text);
    },
    createComment(text: string) {
      return makeNode(doc, 8, "#comment", text);
    },
    addEventListener: noop,
    removeEventListener: noop,
    querySelector: () => null,
  };
  doc.documentElement = makeNode(doc, 1, "html");
  doc.body = makeNode(doc, 1, "body");
  doc.activeElement = doc.body;
  const container = makeNode(doc, 1, "div");
  doc.body.appendChild(container);
  return { doc, container };
}

function findByAttr(node: FakeNode, attr: string, value: string): FakeNode | null {
  if (node.getAttribute(attr) === value) return node;
  for (const child of node.childNodes) {
    const found = findByAttr(child, attr, value);
    if (found) return found;
  }
  return null;
}

function findByTestId(node: FakeNode, testId: string): FakeNode | null {
  return findByAttr(node, "data-testid", testId);
}

function clickNode(node: FakeNode) {
  const propsKey = Object.keys(node).find((k) => k.startsWith("__reactProps$"));
  const props = propsKey ? (node[propsKey] as { onClick?: () => void } | undefined) : undefined;
  if (!props?.onClick) throw new Error(`No React onClick handler on ${node.tagName} (${node.getAttribute("data-testid")})`);
  props.onClick();
}

async function renderOverview(configure: (client: QueryClient) => void | Promise<void>) {
  vi.stubGlobal("window", globalThis);
  const { world } = installFixture({ scenario: "empty-activity" });
  const backend = new IpcBackend("fixture");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity, refetchOnMount: false, retryOnMount: false } } });
  const balances = (await backend.balance(walletId))!;
  const sync = await backend.syncStatus();
  const wallets = await backend.listWallets();
  feedSync(backend, sync);
  client.setQueryData(keys.balance(walletId), balances);
  client.setQueryData(keys.sync, sync);
  client.setQueryData(keys.wallets, wallets);
  client.setQueryData(keys.scanHeight(walletId), sync.tipHeight);
  client.setQueryData(keys.history(walletId, RECENT_FILTER, 100), {
    pages: [{ rows: [], hasMore: false, nextCursor: null }],
    pageParams: [null],
  });
  client.setQueryData(keys.platformActivity(walletId), []);
  await configure(client);
  return renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client },
      createElement(BackendContext.Provider, { value: backend }, createElement(Overview, { walletId, network: world.launch.network, onOpen: () => {} })),
    ),
  );
}

/** Mounts Home on a fake DOM with Core history failing and a Platform row, effects run. */
async function mountFailedOverview() {
  const { doc, container } = makeFakeDom();
  const win = {
    document: doc,
    HTMLIFrameElement: class {},
    addEventListener: () => {},
    removeEventListener: () => {},
    setTimeout,
    clearTimeout,
    matchMedia: () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }),
    requestAnimationFrame: (cb: () => void) => {
      cb();
      return 0;
    },
    cancelAnimationFrame: () => {},
  };
  doc.defaultView = win;
  vi.stubGlobal("window", win);
  vi.stubGlobal("document", doc);
  vi.stubGlobal("requestAnimationFrame", win.requestAnimationFrame);
  vi.stubGlobal("cancelAnimationFrame", win.cancelAnimationFrame);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

  const fixture = installFixture({ scenario: "empty-activity" });
  fixture.world.pending.platform = {
    ...(fixture.world.pending.platform ?? ({} as NonNullable<typeof fixture.world.pending.platform>)),
    activity: [PLATFORM_ROW],
  };
  fixture.fail("history_page", "none");
  const backend = new IpcBackend("fixture");
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const balances = (await backend.balance(walletId))!;
  const sync = await backend.syncStatus();
  const wallets = await backend.listWallets();
  feedSync(backend, sync);
  client.setQueryData(keys.balance(walletId), balances);
  client.setQueryData(keys.sync, sync);
  client.setQueryData(keys.wallets, wallets);
  client.setQueryData(keys.scanHeight(walletId), sync.tipHeight);
  client.setQueryData(keys.platformActivity(walletId), [PLATFORM_ROW]);

  const root = createRoot(container as unknown as Element);
  await act(async () => {
    root.render(
      createElement(
        QueryClientProvider,
        { client },
        createElement(BackendContext.Provider, { value: backend }, createElement(Overview, { walletId, network: fixture.world.launch.network, onOpen: () => {} })),
      ),
    );
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 20));
  });
  return { container, fixture, root };
}

describe("Overview empty-history card with optional sources", () => {
  it("shows arriving (not empty) while Shielded history is still loading, and empty once it settles", async () => {
    const htmlLoading = await renderOverview((client) => {
      // Simulate an active, in-flight shieldedHistory query (isPending: true, fetchStatus: "fetching").
      void client.fetchQuery({
        queryKey: keys.shieldedHistory(walletId),
        queryFn: () => new Promise<never>(() => {}),
      });
    });
    expect(htmlLoading).toContain('data-testid="history-syncing"');
    expect(htmlLoading).not.toContain('data-testid="history-empty-receive"');

    const htmlSettled = await renderOverview((client) => {
      client.setQueryData(keys.shieldedHistory(walletId), []);
    });
    expect(htmlSettled).toContain('data-testid="history-empty-receive"');
    expect(htmlSettled).not.toContain('data-testid="history-syncing"');
  });

  it("shows the error state (not empty) when an optional history read failed", async () => {
    const htmlFailed = await renderOverview(async (client) => {
      await client
        .fetchQuery({
          queryKey: keys.shieldedHistory(walletId),
          queryFn: () => Promise.reject({ code: "internal", message: "shielded read failed", data: null }),
        })
        .catch(() => {});
    });
    expect(htmlFailed).toContain('data-testid="history-error"');
    expect(htmlFailed).toContain("Could not load transactions");
    expect(htmlFailed).not.toContain("shielded read failed");
    expect(htmlFailed).not.toContain('data-testid="history-empty-receive"');
  });

  it("shows the error and Try again alongside partial rows when Core history fails and Platform has a row", async () => {
    const htmlPartial = await renderOverview(async (client) => {
      client.removeQueries({ queryKey: keys.history(walletId, RECENT_FILTER, 100) });
      await client
        .fetchInfiniteQuery({
          queryKey: keys.history(walletId, RECENT_FILTER, 100),
          initialPageParam: null as string | null,
          getNextPageParam: () => null,
          queryFn: () => Promise.reject({ code: "internal", message: "core read failed", data: null }),
        })
        .catch(() => {});
      client.setQueryData(keys.platformActivity(walletId), [PLATFORM_ROW]);
    });
    expect(htmlPartial).toContain('data-txid="platform:incoming:pa-1"');
    expect(htmlPartial).toContain('data-testid="history-error"');
    expect(htmlPartial).toContain("Could not load transactions");
    expect(htmlPartial).not.toContain("core read failed");
    expect(htmlPartial).toContain('data-testid="history-retry"');
  });

  it("clicking Try again refetches the failed Core history query alongside partial rows", async () => {
    const { container, fixture, root } = await mountFailedOverview();
    try {
      expect(findByAttr(container, "data-txid", "platform:incoming:pa-1")).not.toBeNull();
      expect(findByTestId(container, "history-error")).not.toBeNull();
      const retry = findByTestId(container, "history-retry");
      expect(retry).not.toBeNull();

      const beforeCalls = fixture.calls.filter((c) => c === "history_page").length;
      fixture.fail("history_page", null);
      await act(async () => {
        clickNode(retry!);
        await new Promise((r) => setTimeout(r, 20));
      });
      expect(fixture.calls.filter((c) => c === "history_page").length).toBeGreaterThan(beforeCalls);
      expect(findByTestId(container, "history-error")).toBeNull();
      expect(findByAttr(container, "data-txid", "platform:incoming:pa-1")).not.toBeNull();
    } finally {
      await act(async () => root.unmount());
    }
  });

  it("logs a failed read with what the error state showed before, and nothing while the balance is hidden", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const shown = await mountFailedOverview();
      expect(warn.mock.calls.filter((c) => c[0] === "history read failed:")).toEqual([["history read failed:", errorMessage(sampleError("none"))]]);
      await act(async () => shown.root.unmount());
      warn.mockClear();
      ui.set({ discreet: true });
      const hidden = await mountFailedOverview();
      expect(warn.mock.calls.filter((c) => c[0] === "history read failed:")).toEqual([]);
      await act(async () => hidden.root.unmount());
    } finally {
      ui.set({ discreet: false });
      warn.mockRestore();
    }
  });
});

// The wipe sheet holds the shell while it is open (U-04 D38).

import { afterEach, describe, expect, it, vi } from "vitest";
import { applyLink, linkProblem, openTarget, PAGE_WAIT_FRAMES, pageLanded, runCommand, shortcutFor, traceName } from "./shellBridge";
import { ui } from "./ui";
import { placePageFocus } from "./currentPage";

const initial = ui.get();

afterEach(() => {
  ui.set(initial);
  vi.unstubAllGlobals();
});

describe("while the wipe sheet is open", () => {
  it("IOS109_aMenuCommandLeavesThePageInPlace", () => {
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    vi.stubGlobal("document", { activeElement: null, addEventListener: () => undefined, removeEventListener: () => undefined });
    ui.set({ route: "settings", wiping: true });
    const lock = vi.fn();
    runCommand({ kind: "navigate", route: "pay" }, lock);
    runCommand({ kind: "tools", tab: "console" }, lock);
    runCommand({ kind: "addWallet" }, lock);
    runCommand({ kind: "about" }, lock);
    expect(ui.get()).toMatchObject({ route: "settings", onboarding: false, dialog: null });
    // Locking draws over the sheet and keeps it.
    runCommand({ kind: "lock" }, lock);
    expect(lock).toHaveBeenCalledOnce();
    ui.set({ wiping: false });
    runCommand({ kind: "navigate", route: "pay" }, lock);
    expect(ui.get().route).toBe("pay");
  });

  it("IOS109_aLinkIsNotOpened", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    ui.set({ route: "settings", wiping: true });
    applyLink({ kind: "invitation", linkId: "" });
    expect(ui.get().route).toBe("settings");
  });
});

// A network switch runs behind its card: nothing of the page it leaves acts (row 74).
describe("while a network switch runs", () => {
  it("drops every menu command and shortcut, lock and Add Wallet too", () => {
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    vi.stubGlobal("document", { activeElement: null, addEventListener: () => undefined, removeEventListener: () => undefined });
    ui.set({ route: "settings", switching: "mainnet" });
    const lock = vi.fn();
    for (const command of [
      { kind: "navigate", route: "home" },
      { kind: "tools", tab: "console" },
      { kind: "addWallet" },
      { kind: "about" },
      { kind: "openUri" },
      { kind: "recoveryPhrase" },
      { kind: "toggleDiscreet" },
      { kind: "lock" },
    ] as const)
      runCommand(command, lock);
    expect(ui.get()).toMatchObject({ route: "settings", onboarding: false, dialog: null, discreet: false });
    expect(lock).not.toHaveBeenCalled();
    ui.set({ switching: null });
    runCommand({ kind: "navigate", route: "home" }, lock);
    expect(ui.get().route).toBe("home");
  });
});

// The page a link or a menu opens takes the focus one frame later, unless the user moved it
// with a key or a pointer (BL-165), or directly into a text field (#2359).
describe("focus after a link or a menu opens a page", () => {
  /** A document whose page has an `h1`, the frames asked for (run by hand; `cancels: false`
   * keeps cancelled ones, as a late frame's timer does), and its key and pointer listeners (fired
   * by hand). */
  function shell({ cancels = true, drawsAfter = 0 } = {}) {
    const frames = new Map<number, FrameRequestCallback>();
    let id = 0;
    let ran = 0;
    vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => (frames.set(++id, f), id));
    vi.stubGlobal("cancelAnimationFrame", (n: number) => void (cancels && frames.delete(n)));
    const listeners = new Map<string, Set<() => void>>();
    const body = { name: "body" };
    const doc = {
      body,
      activeElement: body as unknown,
      querySelector: () => (ran >= drawsAfter ? { querySelector: () => heading, contains: (el: unknown) => el === field } : null),
      addEventListener: (type: string, f: () => void) => void (listeners.get(type) ?? listeners.set(type, new Set()).get(type)!).add(f),
      removeEventListener: (type: string, f: () => void) => void listeners.get(type)?.delete(f),
    };
    const heading = { name: "h1", hasAttribute: () => true, focus: () => void (doc.activeElement = heading) };
    vi.stubGlobal("document", doc);
    const nextFrame = () => {
      ran++;
      const due = [...frames.values()];
      frames.clear();
      due.forEach((f) => f(0));
    };
    const fire = (type: string) => listeners.get(type)?.forEach((f) => f());
    const listening = (type?: string) => [...listeners].reduce((n, [t, l]) => n + (type === undefined || t === type ? l.size : 0), 0);
    const field = {
      matches: () => true,
      focus: () => {
        doc.activeElement = field;
        fire("focusin");
      },
    } as unknown as HTMLInputElement;
    return { doc, heading, field, nextFrame, fire, frames, listening };
  }

  it("waits for a page that draws a few frames later, then goes to its heading", () => {
    const { doc, heading, nextFrame, frames, listening } = shell({ drawsAfter: 3 });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    nextFrame();
    nextFrame();
    expect(doc.activeElement).toBe(doc.body);
    expect(frames.size).toBe(1);
    nextFrame();
    expect(doc.activeElement).toBe(heading);
    expect(listening()).toBe(0);
  });

  it("gives up on a page that never draws", () => {
    const { doc, nextFrame, frames, listening } = shell({ drawsAfter: Infinity });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    for (let i = 0; i < PAGE_WAIT_FRAMES; i++) nextFrame();
    expect(frames.size).toBe(0);
    expect(listening()).toBe(0);
    expect(doc.activeElement).toBe(doc.body);
  });

  it("stops waiting for a page at the user's first key", () => {
    const { doc, nextFrame, fire, frames, listening } = shell({ drawsAfter: Infinity });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    nextFrame();
    fire("keydown");
    nextFrame();
    expect(frames.size).toBe(0);
    expect(listening()).toBe(0);
    expect(doc.activeElement).toBe(doc.body);
  });

  /** Whether `landing` has settled, read after pending promise callbacks run. */
  async function settled(landing: Promise<void>) {
    let done = false;
    void landing.then(() => (done = true));
    await Promise.resolve();
    await Promise.resolve();
    return done;
  }

  it("says when the page has the focus, and not before", async () => {
    const { nextFrame } = shell({ drawsAfter: 2 });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    const landing = pageLanded();
    nextFrame();
    expect(await settled(landing)).toBe(false);
    nextFrame();
    expect(await settled(landing)).toBe(true);
  });

  it("says a landing is over when a newer one replaces it, a key ends it, or the page never draws", async () => {
    const { nextFrame, fire } = shell({ drawsAfter: Infinity });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    const replaced = pageLanded();
    runCommand({ kind: "navigate", route: "activity" }, () => undefined);
    expect(await settled(replaced)).toBe(true);
    const keyed = pageLanded();
    expect(await settled(keyed)).toBe(false);
    fire("keydown");
    nextFrame();
    expect(await settled(keyed)).toBe(true);
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    const never = pageLanded();
    for (let i = 0; i < PAGE_WAIT_FRAMES - 1; i++) nextFrame();
    expect(await settled(never)).toBe(false);
    nextFrame();
    expect(await settled(never)).toBe(true);
  });

  it("goes to the page's heading when focus is on the body", () => {
    const { doc, heading, nextFrame } = shell();
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    nextFrame();
    expect(doc.activeElement).toBe(heading);
  });

  it("keeps a directly focused field on a late page even without any key, pointer or text input", async () => {
    const { doc, field, nextFrame, listening } = shell({ drawsAfter: 2 });
    runCommand({ kind: "navigate", route: "pay" }, () => undefined);
    nextFrame();
    field.focus();
    nextFrame();
    expect(doc.activeElement).toBe(field);
    expect(await settled(pageLanded())).toBe(true);
    expect(listening()).toBe(0);
  });

  it("takes focus from a field placed by the app, but keeps a later direct visit to that same field", () => {
    const { doc, field, heading, nextFrame } = shell();
    runCommand({ kind: "navigate", route: "joinDashPay" }, () => undefined);
    placePageFocus(field);
    nextFrame();
    expect(doc.activeElement).toBe(heading);
    runCommand({ kind: "tools", tab: "console" }, () => undefined);
    placePageFocus(field);
    doc.activeElement = doc.body;
    field.focus();
    nextFrame();
    expect(doc.activeElement).toBe(field);
  });

  it("keeps an automatically focused field once the user starts entering text there", () => {
    const { doc, field, nextFrame, fire } = shell();
    runCommand({ kind: "navigate", route: "joinDashPay" }, () => undefined);
    placePageFocus(field);
    fire("input");
    nextFrame();
    expect(doc.activeElement).toBe(field);
  });

  it("ignores a field outside the new page and forgets direct focus when a newer command replaces the wait", () => {
    const { doc, field, heading, nextFrame, fire, listening } = shell({ cancels: false });
    runCommand({ kind: "navigate", route: "pay" }, () => undefined);
    doc.activeElement = { matches: () => true };
    fire("focusin");
    nextFrame();
    expect(doc.activeElement).toBe(heading);
    runCommand({ kind: "navigate", route: "pay" }, () => undefined);
    field.focus();
    runCommand({ kind: "navigate", route: "activity" }, () => undefined);
    expect(listening("focusin")).toBe(1);
    expect(listening("input")).toBe(1);
    nextFrame();
    expect(doc.activeElement).toBe(heading);
    expect(listening()).toBe(0);
  });

  it("goes to the heading when a closing sheet gave focus back to its opener", () => {
    const { doc, heading, nextFrame, listening } = shell();
    doc.activeElement = { name: "open-uri-input" };
    applyLink({ kind: "invitation", linkId: "" });
    doc.activeElement = { name: "sidebar-pay" };
    nextFrame();
    expect(doc.activeElement).toBe(heading);
    expect(listening()).toBe(0);
  });

  for (const input of ["keydown", "pointerdown"]) {
    it(`leaves focus the user moved with a ${input} before the frame came`, () => {
      const { doc, nextFrame, fire, listening } = shell();
      runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
      fire(input);
      const row = { name: "row" };
      doc.activeElement = row;
      nextFrame();
      expect(doc.activeElement).toBe(row);
      expect(listening()).toBe(0);
    });
  }

  it("goes to the heading after a key that moved no focus (a modifier over a sheet's opener)", () => {
    const { doc, heading, nextFrame, fire } = shell();
    doc.activeElement = { name: "open-uri-input" };
    applyLink({ kind: "invitation", linkId: "" });
    doc.activeElement = { name: "sidebar-pay" };
    fire("keydown");
    nextFrame();
    expect(doc.activeElement).toBe(heading);
  });

  it("goes to the heading after a key that left focus on the body", () => {
    const { doc, heading, nextFrame, fire } = shell();
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    fire("keydown");
    nextFrame();
    expect(doc.activeElement).toBe(heading);
  });

  for (const cancels of [true, false]) {
    it(`keeps one wait when a newer page opens before the frame${cancels ? "" : " (a frame that cannot be cancelled)"}`, () => {
      const { doc, heading, nextFrame, fire, frames, listening } = shell({ cancels });
      runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
      fire("keydown");
      doc.activeElement = { name: "row" };
      applyLink({ kind: "invitation", linkId: "" });
      runCommand({ kind: "navigate", route: "contacts" }, () => undefined);
      expect(listening("keydown")).toBe(1);
      expect(listening("pointerdown")).toBe(1);
      if (cancels) expect(frames.size).toBe(1);
      // A key before the newer page opened is not one since: that page takes the focus, as it
      // would have had every frame come on time.
      nextFrame();
      expect(doc.activeElement).toBe(heading);
      expect(listening()).toBe(0);
    });
  }

  it("a frame replaced but not cancelled leaves the newer wait in place", () => {
    const { doc, nextFrame, fire, listening } = shell({ cancels: false });
    runCommand({ kind: "navigate", route: "notifications" }, () => undefined);
    nextFrame(); // the first page lands
    runCommand({ kind: "navigate", route: "contacts" }, () => undefined);
    runCommand({ kind: "navigate", route: "activity" }, () => undefined);
    fire("pointerdown");
    const row = { name: "row" };
    doc.activeElement = row;
    nextFrame(); // the replaced frame runs first and must not drop the newer one's input
    expect(doc.activeElement).toBe(row);
    expect(listening()).toBe(0);
  });
});

// DP5-01: links kept in the stash.
describe("stashed links", () => {
  const saved = { kind: "saved", link: { id: "1".padStart(32, "0"), kind: "payment", stashedAt: 1, expiresAt: 2 } } as const;

  it("DP5-01 a saved link opens nothing and is named without its contents", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    ui.set({ route: "home", onboarding: true });
    applyLink(saved);
    expect(ui.get().route).toBe("home");
    expect(linkProblem(saved)).toBeNull();
    expect(traceName(saved)).toBe("saved");
    expect(traceName({ kind: "invitation", linkId: "f".repeat(32) })).toBe("invitation");
  });

  it("DP5-01 an invitation during onboarding stays there; later it opens the claim screen (DP5-03 D3)", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    vi.stubGlobal("document", { activeElement: null, addEventListener: () => undefined, removeEventListener: () => undefined });
    ui.set({ route: "home", onboarding: true });
    applyLink({ kind: "invitation", linkId: "1".padStart(32, "0") });
    expect(ui.get().route).toBe("home");
    ui.set({ onboarding: false });
    applyLink({ kind: "invitation", linkId: "1".padStart(32, "0") });
    expect(ui.get()).toMatchObject({ route: "joinDashPay", invitation: { linkId: "1".padStart(32, "0"), entry: "join" } });
  });

  it("DP5-01 an invitation that could not be kept says so", () => {
    const route = { kind: "rejected", reason: { kind: "notSaved" } } as const;
    expect(linkProblem(route)).toMatch(/couldn't be saved/);
    expect(traceName(route)).toBe("rejected notSaved");
  });
});

describe("App Connect links", () => {
  const route = { kind: "appConnect", linkId: "c0".repeat(16), returnsTo: "yappr.example" } as const;

  it("opens the sign-in sheet for its request, on the page that was open", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    ui.set({ route: "contacts", dialog: "about" });
    applyLink(route);
    expect(ui.get()).toMatchObject({ route: "contacts", dialog: null, appConnect: { linkId: "c0".repeat(16), returnsTo: "yappr.example" } });
    expect(linkProblem(route)).toBeNull();
    expect(traceName(route)).toBe("appConnect");
  });

  it("a request that arrives while one is shown waits its turn", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    applyLink(route);
    const next = { ...route, linkId: "d1".repeat(16) };
    applyLink(next);
    expect(ui.get().appConnect?.linkId).toBe(route.linkId);
    expect(ui.get().appConnectQueue).toEqual([{ linkId: next.linkId, returnsTo: "yappr.example" }]);
  });

  it("a request typed or pasted has no return host", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    applyLink({ ...route, returnsTo: null });
    expect(ui.get().appConnect).toEqual({ linkId: "c0".repeat(16), returnsTo: null });
  });

  it("a WalletConnect App Connect link forwards walletConnect origin without returnsTo", () => {
    vi.stubGlobal("window", { setTimeout: () => 0 });
    applyLink({
      kind: "appConnect",
      linkId: "e2".repeat(16),
      returnsTo: null,
      walletConnect: { host: "wc-test.localhost", verified: false, walletId: "11".repeat(32) },
    });
    expect(ui.get().appConnect).toEqual({
      linkId: "e2".repeat(16),
      returnsTo: null,
      walletConnect: { host: "wc-test.localhost", verified: false, walletId: "11".repeat(32) },
    });
  });

  it("says why a request was refused before any sheet", () => {
    const rejected = (reason: "invalid" | "unsupported" | "needsNewerWallet" | "busy") => ({ kind: "rejected", reason: { kind: "connect", reason } }) as const;
    expect(linkProblem(rejected("invalid"))).toBe("This sign-in request can't be read. Ask the app for a new one.");
    expect(linkProblem(rejected("unsupported"))).toBe("This app uses a sign-in method this version of DashPay Desktop doesn't support.");
    expect(linkProblem(rejected("needsNewerWallet"))).toBe("This link needs a newer version of DashPay Desktop.");
    expect(linkProblem(rejected("busy"))).toBe(
      "Too many sign-ins in progress. Finish or close one, then start again from the app.",
    );
    expect(traceName(rejected("needsNewerWallet"))).toBe("rejected connect needsNewerWallet");
    expect(ui.get().appConnect).toBeNull();
  });
});

// The View menu's section shortcuts, bound by the renderer where there is no menu bar.
describe("section shortcuts", () => {
  const key = (k: string) => ({ ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, key: k });

  it("Ctrl+7 opens Swap, as View ▸ Swap does", () => {
    expect(shortcutFor(key("7"))).toEqual({ kind: "navigate", route: "swap" });
    expect(shortcutFor(key("6"))).toEqual({ kind: "navigate", route: "coinJoin" });
    expect(shortcutFor({ ...key("7"), ctrlKey: false })).toBeNull();
  });
});

describe("a tapped notification", () => {
  it("opens the payment's details or the contact in its wallet, and nothing for a wallet not held", () => {
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    vi.stubGlobal("document", { activeElement: null, addEventListener: () => undefined, removeEventListener: () => undefined });
    const held = ["a", "b"];
    ui.set({ route: "home", walletId: "a", detail: null });
    openTarget({ kind: "transaction", walletId: "b", txid: "t1" }, held);
    expect(ui.get()).toMatchObject({ walletId: "b", detail: "t1" });
    openTarget({ kind: "contact", walletId: "b", contact: "c1" }, held);
    expect(ui.get()).toMatchObject({ walletId: "b", route: "contacts", contact: "c1" });
    openTarget({ kind: "transaction", walletId: "gone", txid: "t3" }, held);
    expect(ui.get()).toMatchObject({ walletId: "b", route: "contacts" });
    ui.set({ route: "settings", wiping: true });
    openTarget({ kind: "transaction", walletId: "a", txid: "t2" }, held);
    expect(ui.get()).toMatchObject({ walletId: "b", route: "settings" });
  });
});

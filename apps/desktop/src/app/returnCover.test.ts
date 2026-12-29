import { describe, expect, it, vi } from "vitest";
import type { ShellEvent } from "../api/generated/commands";
import type { LockStatus } from "../api/generated/types";
import { markOn, watchReturnCover } from "./returnCover";

function setup(state: LockStatus["state"] | "fails") {
  let listener: (event: ShellEvent) => void = () => {};
  let closed = false;
  const gateListeners = new Set<() => void>();
  const backend = {
    onShellEvent: (l: (event: ShellEvent) => void) => {
      listener = l;
      return Promise.resolve(() => {});
    },
    lockStatus: () => (state === "fails" ? Promise.reject(new Error("no")) : Promise.resolve({ state } as LockStatus)),
  };
  const gate = {
    closed: () => closed,
    subscribe: (l: () => void) => {
      gateListeners.add(l);
      return () => gateListeners.delete(l);
    },
  };
  const uncover = vi.fn();
  const marks: string[] = [];
  const stop = watchReturnCover(backend, gate, uncover, (state) => marks.push(state));
  return {
    uncover,
    marks,
    stop,
    send: (event: ShellEvent) => listener(event),
    closeGate: () => {
      closed = true;
      gateListeners.forEach((l) => l());
    },
  };
}

const front = { kind: "presence", state: "front", awayMs: 90_000 } as ShellEvent;
const flush = () => new Promise((r) => setTimeout(r));

describe("watchReturnCover", () => {
  it("tells the shell it listens once its listener is in place, so a reloaded page hears a missed front", async () => {
    let registered = false;
    let resolveListen: (off: () => void) => void = () => {};
    const backend = {
      onShellEvent: () => {
        registered = true;
        return new Promise<() => void>((r) => (resolveListen = r));
      },
      lockStatus: () => Promise.resolve({ state: "unlocked" } as LockStatus),
    };
    const listening = vi.fn();
    const stop = watchReturnCover(backend, { closed: () => false, subscribe: () => () => {} }, vi.fn(), () => {}, listening);
    expect(registered).toBe(true);
    await flush();
    expect(listening).not.toHaveBeenCalled();
    resolveListen(() => {});
    await flush();
    expect(listening).toHaveBeenCalledTimes(1);
    stop();
  });

  it("asks for nothing once stopped before its listener was in place", async () => {
    let resolveListen: (off: () => void) => void = () => {};
    const backend = {
      onShellEvent: () => new Promise<() => void>((r) => (resolveListen = r)),
      lockStatus: () => Promise.resolve({ state: "unlocked" } as LockStatus),
    };
    const listening = vi.fn();
    const stop = watchReturnCover(backend, { closed: () => false, subscribe: () => () => {} }, vi.fn(), () => {}, listening);
    stop();
    resolveListen(() => {});
    await flush();
    expect(listening).not.toHaveBeenCalled();
  });

  it("a page reloaded after its front: pageLoaded, the re-sent front, then the cover lifts the usual way", async () => {
    // The reloaded page starts as the hook leaves it: no front heard, so "away".
    const root: { dwReturn?: string } = { dwReturn: "away" };
    let listener: (event: ShellEvent) => void = () => {};
    let resolveListen: (off: () => void) => void = () => {};
    const uncover = vi.fn();
    const pageLoaded = vi.fn(() => listener(front));
    watchReturnCover(
      {
        onShellEvent: (l) => {
          listener = l;
          return new Promise<() => void>((r) => (resolveListen = r));
        },
        lockStatus: () => Promise.resolve({ state: "unlocked" } as LockStatus),
      },
      { closed: () => false, subscribe: () => () => {} },
      uncover,
      markOn(root),
      pageLoaded,
    );
    await flush();
    expect(pageLoaded).not.toHaveBeenCalled();
    expect(root.dwReturn).toBe("away");
    resolveListen(() => {});
    await flush();
    expect(pageLoaded).toHaveBeenCalledTimes(1);
    await flush();
    expect(uncover).toHaveBeenCalledTimes(1);
    expect((uncover.mock.calls[0]![0] as () => boolean)()).toBe(true);
    expect(root.dwReturn).toBeUndefined();
  });

  it("uncovers a return whose wallet gate is already closed without waiting for a lock status read", () => {
    let asked = 0;
    let listener: (event: ShellEvent) => void = () => {};
    const uncover = vi.fn();
    const marks: string[] = [];
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => (asked++, new Promise<LockStatus>(() => {})) },
      { closed: () => true, subscribe: () => () => {} },
      uncover,
      (state) => marks.push(state),
    );
    listener(front);
    expect(uncover).toHaveBeenCalledTimes(1);
    expect(marks).toEqual(["pending", "drawn"]);
    expect(asked).toBe(0);
  });

  it("reads the lock status first when the gate is closed only provisionally (a lost event queue)", () => {
    let asked = 0;
    let listener: (event: ShellEvent) => void = () => {};
    const uncover = vi.fn();
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => (asked++, new Promise<LockStatus>(() => {})) },
      { closed: () => true, subscribe: () => () => {}, unconfirmed: () => true },
      uncover,
      () => {},
    );
    listener(front);
    expect(asked).toBe(1);
    expect(uncover).not.toHaveBeenCalled();
  });

  it("uncovers a return to an unlocked wallet at once", async () => {
    const t = setup("unlocked");
    t.send(front);
    await flush();
    expect(t.uncover).toHaveBeenCalledTimes(1);
  });

  it("keeps the cover after an Auto-Lock until the wallet gate has closed", async () => {
    const t = setup("locked");
    t.send(front);
    await flush();
    expect(t.uncover).not.toHaveBeenCalled();
    expect(t.marks).toEqual(["pending"]);
    t.closeGate();
    expect(t.uncover).toHaveBeenCalledTimes(1);
    expect(t.marks).toEqual(["pending", "drawn"]);
  });

  it("says a return is pending while its lock status is still being read", async () => {
    let answer: (s: LockStatus) => void = () => {};
    const t = setup("unlocked");
    const slow = new Promise<LockStatus>((r) => (answer = r));
    let listener: (event: ShellEvent) => void = () => {};
    const uncover = vi.fn();
    const marks: string[] = [];
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => slow },
      { closed: () => false, subscribe: () => () => {} },
      uncover,
      (state) => marks.push(state),
    );
    listener(front);
    await flush();
    expect(marks).toEqual(["pending"]);
    expect(uncover).not.toHaveBeenCalled();
    answer({ state: "unlocked" } as LockStatus);
    await flush();
    expect(marks).toEqual(["pending", "drawn"]);
    expect(uncover).toHaveBeenCalledTimes(1);
    t.stop();
  });

  it("takes an unread lock status as locked and asks again, each wait longer, until the gate closes", async () => {
    vi.useFakeTimers();
    try {
      let asked = 0;
      let listener: (event: ShellEvent) => void = () => {};
      let closed = false;
      const gateListeners = new Set<() => void>();
      const uncover = vi.fn();
      const marks: string[] = [];
      watchReturnCover(
        { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => (asked++, Promise.reject(new Error("busy"))) },
        { closed: () => closed, subscribe: (l) => (gateListeners.add(l), () => gateListeners.delete(l)) },
        uncover,
        (state) => marks.push(state),
      );
      listener(front);
      await vi.advanceTimersByTimeAsync(0);
      expect(asked).toBe(1);
      await vi.advanceTimersByTimeAsync(300);
      expect(asked).toBe(2);
      await vi.advanceTimersByTimeAsync(600);
      expect(asked).toBe(3);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(asked).toBeGreaterThan(3);
      expect(asked).toBeLessThan(20);
      expect(uncover).not.toHaveBeenCalled();
      expect(marks).toEqual(["pending"]);
      closed = true;
      gateListeners.forEach((l) => l());
      expect(uncover).toHaveBeenCalledTimes(1);
      expect(marks).toEqual(["pending", "drawn"]);
      const after = asked;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(asked).toBe(after);
    } finally {
      vi.useRealTimers();
    }
  });

  it("uncovers at once when the lock status is unread but the gate is already closed", async () => {
    const t = setup("fails");
    t.closeGate();
    t.send(front);
    await flush();
    expect(t.uncover).toHaveBeenCalledTimes(1);
    expect(t.marks).toEqual(["pending", "drawn"]);
  });

  it("stops asking for an unread lock status once the user left again", async () => {
    vi.useFakeTimers();
    try {
      let asked = 0;
      let listener: (event: ShellEvent) => void = () => {};
      watchReturnCover(
        { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => (asked++, Promise.reject(new Error("busy"))) },
        { closed: () => false, subscribe: () => () => {} },
        vi.fn(),
        () => {},
      );
      listener(front);
      await vi.advanceTimersByTimeAsync(0);
      listener({ kind: "presence", state: "away" } as ShellEvent);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(asked).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("stops asking for an unread lock status once stopped", async () => {
    vi.useFakeTimers();
    try {
      let asked = 0;
      let listener: (event: ShellEvent) => void = () => {};
      const stop = watchReturnCover(
        { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => (asked++, Promise.reject(new Error("busy"))) },
        { closed: () => false, subscribe: () => () => {} },
        vi.fn(),
        () => {},
      );
      listener(front);
      await vi.advanceTimersByTimeAsync(0);
      stop();
      await vi.advanceTimersByTimeAsync(60_000);
      expect(asked).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("puts a pending return back to away when it is left for a prompt or another app", async () => {
    let listener: (event: ShellEvent) => void = () => {};
    const marks: string[] = [];
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => new Promise<LockStatus>(() => {}) },
      { closed: () => false, subscribe: () => () => {} },
      vi.fn(),
      (state) => marks.push(state),
    );
    listener(front);
    listener({ kind: "presence", state: "covered" } as ShellEvent);
    expect(marks).toEqual(["pending", "away"]);
  });

  it("answers only a return: away, covered and other events leave the cover alone", async () => {
    const t = setup("unlocked");
    t.send({ kind: "presence", state: "away" } as ShellEvent);
    t.send({ kind: "presence", state: "covered" } as ShellEvent);
    t.send({ kind: "linksPending" } as ShellEvent);
    await flush();
    expect(t.uncover).not.toHaveBeenCalled();
    // Each says the page is not back, so a late `front` from before cannot leave it reading drawn.
    expect(t.marks).toEqual(["away", "away"]);
  });

  it("drops a return the user left again before its status came", async () => {
    let answer: (s: LockStatus) => void = () => {};
    let listener: (event: ShellEvent) => void = () => {};
    const uncover = vi.fn();
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => new Promise<LockStatus>((r) => (answer = r)) },
      { closed: () => false, subscribe: () => () => {} },
      uncover,
      () => {},
    );
    listener(front);
    listener({ kind: "presence", state: "away" } as ShellEvent);
    answer({ state: "unlocked" } as LockStatus);
    await flush();
    expect(uncover).not.toHaveBeenCalled();
  });

  it("answers each return with its own lock status, not an earlier one's", async () => {
    const answers: ((s: LockStatus) => void)[] = [];
    let listener: (event: ShellEvent) => void = () => {};
    const uncover = vi.fn();
    watchReturnCover(
      { onShellEvent: (l) => ((listener = l), Promise.resolve(() => {})), lockStatus: () => new Promise<LockStatus>((r) => answers.push(r)) },
      { closed: () => false, subscribe: () => () => {} },
      uncover,
      () => {},
    );
    listener(front);
    listener(front);
    answers[0]!({ state: "unlocked" } as LockStatus);
    await flush();
    expect(uncover).not.toHaveBeenCalled();
    answers[1]!({ state: "unlocked" } as LockStatus);
    await flush();
    expect(uncover).toHaveBeenCalledTimes(1);
  });

  it("says a drawn return is stale once the user has left again", async () => {
    const t = setup("unlocked");
    t.send(front);
    await flush();
    const current = t.uncover.mock.calls[0]![0] as () => boolean;
    expect(current()).toBe(true);
    t.send({ kind: "presence", state: "away" } as ShellEvent);
    expect(current()).toBe(false);
  });

  it("does nothing once stopped", async () => {
    const t = setup("unlocked");
    t.send(front);
    t.stop();
    await flush();
    expect(t.uncover).not.toHaveBeenCalled();
  });
});

describe("markOn", () => {
  it("lets only this page's pending go once drawn: a new stop's away stays", () => {
    const root: { dwReturn?: string } = { dwReturn: "away" };
    const mark = markOn(root);
    mark("drawn");
    expect(root.dwReturn).toBe("away");
    mark("pending");
    expect(root.dwReturn).toBe("pending");
    mark("drawn");
    expect(root.dwReturn).toBeUndefined();
    root.dwReturn = "away";
    mark("drawn");
    expect(root.dwReturn).toBe("away");
  });

  it("says away for any presence that is not front, over a pending return too", () => {
    const root: { dwReturn?: string } = { dwReturn: "pending" };
    markOn(root)("away");
    expect(root.dwReturn).toBe("away");
  });
});

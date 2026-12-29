// A held sheet's credential (issue 635): it signs nothing, so it reads neither the lock nor the
// payment policy. React DOM renders the hook into a stub container (vitest runs in node).

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import { BackendContext } from "../../api/queries";
import { pinCredential } from "../../app/deviceUnlock";
import { useCredential, type Credential, type StepAnswer } from "./credential";

let calls: string[];
let lockAnswer: Promise<unknown> | null;
// A PIN wallet without its biometric (`pinWallet`), and what each `authorize` answers, in turn.
let pinWallet = false;
let authorizeAnswers: (() => Promise<unknown>)[] = [];
let revoked: string[] = [];
// Holds the device-unlock reads until released (a status query that has not answered yet).
let deviceHold: Promise<unknown> | null = null;
const backend = new Proxy({} as Backend, {
  get: (_, name: string) => (...args: unknown[]) => {
    calls.push(name);
    if (name === "lockStatus") return lockAnswer ?? Promise.resolve({ encrypted: true, locked: false, retryAfterSecs: null });
    if (name === "paymentAuthentication") return Promise.resolve(true);
    if (name === "deviceUnlockStatus") {
      const status = () => (pinWallet ? { pin: true, protected: true, biometricUnlock: false, biometrics: false, keyLost: false, pinAttemptsLeft: null, pinWaitSecs: 0 } : null);
      return deviceHold ? deviceHold.then(status) : Promise.resolve(status());
    }
    if (name === "authorize") return authorizeAnswers.shift()?.() ?? Promise.reject(new Error("unexpected authorize"));
    if (name === "revokeGrant") revoked.push(args[0] as string);
    return Promise.resolve(null);
  },
});

let root: Root;
let client: QueryClient;
let seen: Credential | null;
function Probe({ active }: { active: boolean }) {
  seen = useCredential("w", "ask", 1000, active);
  return null;
}
const show = (active: boolean) =>
  act(async () => {
    root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Probe, { active }))));
  });

describe("useCredential", () => {
  beforeEach(() => {
    const noop = () => {};
    calls = [];
    lockAnswer = null;
    pinWallet = false;
    authorizeAnswers = [];
    revoked = [];
    deviceHold = null;
    seen = null;
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    vi.stubGlobal("window", { HTMLIFrameElement: class {}, setInterval, clearInterval });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
    await new Promise((done) => setTimeout(done));
    vi.unstubAllGlobals();
  });

  it("held (inactive): reads nothing and is never ready", async () => {
    await show(false);
    expect(calls).toEqual([]);
    expect(seen?.ready).toBe(false);
  });

  it("active: reads the lock's wait and the payment policy", async () => {
    await show(true);
    expect(calls).toContain("lockStatus");
    expect(calls).toContain("paymentAuthentication");
    expect(seen?.ready).toBe(true);
  });

  it("held again, then active: drops what was typed and waits for a fresh lock read", async () => {
    await show(true);
    await act(async () => {
      seen!.setPassphrase("typed");
      seen!.setError("refused");
    });
    await show(false);
    expect(seen?.passphrase).toBe("");
    expect(seen?.error).toBeNull();
    expect(seen?.ready).toBe(false);
    let answer: (v: unknown) => void = () => {};
    lockAnswer = new Promise((r) => (answer = r));
    await show(true);
    // The payment policy is cached; the lock's wait is not known yet, so nothing can be sent.
    expect(seen?.ready).toBe(false);
    await act(async () => answer({ encrypted: true, locked: false, retryAfterSecs: null }));
    expect(seen?.ready).toBe(true);
  });
  describe("authorize on a PIN wallet: the PIN step's loop", () => {
    const purpose = { kind: "governance" } as never;
    const authorizes = () => calls.filter((c) => c === "authorize").length;
    const refusal = () => Promise.reject({ code: "app.pin_wrong", message: "Wrong PIN" });
    const granted = (id: string) => () => Promise.resolve({ id });
    /** The step's PIN answer; its verdict once the step hears it. */
    const typed = (pin: string) => {
      let verdict: boolean | null = null;
      const answer: StepAnswer = { kind: "pin", marker: pinCredential(pin), verdict: (ok) => void (verdict = ok) };
      return { answer, verdict: () => verdict };
    };
    const start = async () => {
      pinWallet = true;
      await show(true);
      // The device-unlock read follows the lock's.
      for (let i = 0; i < 5 && !seen?.pin; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
      expect(seen?.pin).toBe(true);
      await act(async () => void seen!.claimStep({ read: () => ({ place: { height: null, scroll: null }, line: { label: "", figure: "", text: "" }, title: "", summary: { head: "", tail: "" }, held: { summary: { head: "", tail: "" }, total: "" } }) }));
      let result: unknown = "pending";
      let settled = 0;
      await act(async () => {
        void seen!.authorize(purpose).then((r) => {
          result = r;
          settled += 1;
        });
      });
      return { result: () => result, settled: () => settled };
    };
    const answer = (a: StepAnswer) => act(async () => seen!.answerStep(a));

    it("asks nothing before the PIN; a refused PIN asks again, and the right one gives one grant", async () => {
      const run = await start();
      expect(seen?.stepOpen).toBe(true);
      expect(authorizes()).toBe(0);
      authorizeAnswers.push(refusal, granted("g-1"));
      const wrong = typed("000000");
      await answer(wrong.answer);
      expect(wrong.verdict()).toBe(false);
      expect(authorizes()).toBe(1);
      expect(seen?.stepOpen).toBe(true);
      expect(run.result()).toBe("pending");
      const right = typed("123456");
      await answer(right.answer);
      expect(right.verdict()).toBe(true);
      expect(authorizes()).toBe(2);
      expect(run.result()).toEqual({ id: "g-1" });
      expect(run.settled()).toBe(1);
      expect(seen?.stepOpen).toBe(false);
      // A PIN with nothing waiting for it authorises nothing.
      const late = typed("123456");
      await answer(late.answer);
      expect(late.verdict()).toBe(true);
      expect(authorizes()).toBe(2);
    });

    it("Back before a PIN: nothing is asked, and the press ends with nothing", async () => {
      const run = await start();
      await answer(null);
      expect(run.result()).toBeNull();
      expect(authorizes()).toBe(0);
      expect(seen?.stepOpen).toBe(false);
    });

    it("left while its PIN is checked: the grant that comes back is revoked, and the press ends with nothing", async () => {
      const run = await start();
      let grant: (g: unknown) => void = () => {};
      authorizeAnswers.push(() => new Promise((r) => (grant = r)));
      await answer(typed("123456").answer);
      expect(seen?.answering).toBe(true);
      expect(authorizes()).toBe(1);
      await answer(null);
      await act(async () => grant({ id: "g-late" }));
      expect(run.result()).toBeNull();
      expect(revoked).toEqual(["g-late"]);
    });

    it("a second press while the first one runs does nothing: it never settles, and the first one goes on", async () => {
      const run = await start();
      let second: unknown = "pending";
      await act(async () => {
        void seen!.authorize(purpose).then((r) => (second = r), (e) => (second = e));
      });
      expect(seen?.stepOpen).toBe(true);
      authorizeAnswers.push(granted("g-1"));
      await answer(typed("123456").answer);
      expect(run.result()).toEqual({ id: "g-1" });
      expect(authorizes()).toBe(1);
      await act(async () => new Promise((r) => setTimeout(r, 0)));
      expect(second).toBe("pending");
    });

    it("a refusal saying the wallet unlocks with the phone's lock reads the device status again", async () => {
      const run = await start();
      const reads = calls.filter((c) => c === "deviceUnlockStatus").length;
      authorizeAnswers.push(() => Promise.reject({ code: "app.device_unlock_required", message: "this wallet unlocks with the device lock", data: null }));
      await answer(typed("123456").answer);
      await act(async () => new Promise((r) => setTimeout(r, 0)));
      expect(authorizes()).toBe(1);
      expect(run.result()).toBe("pending");
      expect(calls.filter((c) => c === "deviceUnlockStatus").length).toBeGreaterThan(reads);
    });

    it("a refusal saying the wallet unlocks with the phone's lock, read again as no PIN wallet: the press ends with nothing, and no PIN is asked again", async () => {
      const run = await start();
      authorizeAnswers.push(() => {
        // The status read after this refusal says the wallet is no longer a PIN wallet.
        pinWallet = false;
        return Promise.reject({ code: "app.device_unlock_required", message: "this wallet unlocks with the device lock", data: null });
      });
      await answer(typed("123456").answer);
      for (let i = 0; i < 5 && seen?.pin; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
      expect(seen?.pin).toBe(false);
      expect(run.result()).toBeNull();
      expect(seen?.stepOpen).toBe(false);
      expect(authorizes()).toBe(1);
    });

    it("the status query's key changes mid-step, a PIN wallet before and after: the step stays, and the press settles once", async () => {
      const run = await start();
      let release: () => void = () => {};
      deviceHold = new Promise((r) => (release = () => r(null)));
      lockAnswer = Promise.resolve({ encrypted: true, locked: false, retryAfterSecs: null, walletsWithSecrets: ["w"] });
      await act(async () => {
        await client.invalidateQueries({ queryKey: ["lockStatus"] });
      });
      for (let i = 0; i < 5; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
      // The new key's read is out: its query has no answer yet.
      const reads = client.getQueryCache().findAll({ queryKey: ["deviceUnlock"] });
      expect(reads.some((q) => q.state.status === "pending")).toBe(true);
      expect(seen?.pin).toBe(true);
      expect(seen?.stepOpen).toBe(true);
      expect(run.result()).toBe("pending");
      await act(async () => release());
      authorizeAnswers.push(granted("g-1"));
      await answer(typed("123456").answer);
      expect(run.result()).toEqual({ id: "g-1" });
      expect(run.settled()).toBe(1);
      expect(authorizes()).toBe(1);
    });

    it("left while a refused PIN is checked: the step does not open again, and the press ends with nothing", async () => {
      const run = await start();
      let refuse: () => void = () => {};
      authorizeAnswers.push(() => new Promise((_, reject) => (refuse = () => reject({ code: "app.pin_wrong", message: "Wrong PIN" }))));
      await answer(typed("000000").answer);
      expect(seen?.answering).toBe(true);
      await answer(null);
      await act(async () => refuse());
      expect(run.result()).toBeNull();
      expect(seen?.stepOpen).toBe(false);
      expect(authorizes()).toBe(1);
    });
  });
});

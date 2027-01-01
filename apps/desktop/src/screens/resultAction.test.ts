// Enter on a finished sheet (issue 1585): focus starts on a result's only action, so Enter (a focused
// button's own key) dismisses it; a confirm step marks nothing, so focus never starts on Confirm.
// The node test environment has no DOM: the real sheets render to markup, and `focusTarget` reads it.

import { createElement, type ReactElement } from "react";
import type { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import { appError } from "../onboarding/testWorld";
import type { MixedCoinsSweepPlan, MoveToCoreQuote, NetworkInfo, PendingTopUp, PlatformActivity, PlatformCancelQuote, PlatformFundQuote, ShieldQuote, ShieldedSpendQuote, TopUpFromPlatformQuote, TopUpFromPlatformOutcome, TopUpQuote, WithdrawQuote } from "../api/generated/types";
import { fundAmount } from "../api/pending";
import { keys } from "../api/queries";
import { AUTOFOCUS, FOCUSABLE, focusTarget, RESULT_ACTION } from "../components/sheet";
import { MoveMixedFlow, ReturnToCoreFlow, type MoveMixedApi, type ReturnToCoreApi } from "../coinjoin/move";
import { profileKeys } from "../dashpay/profileQueries";
import { platformAmount, TopUpFlow, type TopUpApi } from "../dashpay/topup";
import { WithdrawFlow, type WithdrawApi } from "../dashpay/withdraw";
import { withdrawKeys } from "../dashpay/withdrawQueries";
import { PlatformCancelFlow, type PlatformCancelApi } from "../platform/cancel";
import { PlatformFundFlow, type PlatformFundApi } from "../platform/fund";
import { PlatformMoveFlow, type PlatformMoveApi } from "../platform/move";
import { ShieldedFlow, type ShieldedApi } from "../shielded/flow";
import { resetTransfers, transferFor, type TransferApi } from "../transfer/model";
import { MoveProgress, PLATFORM_TO_CORE_STAGES, type MoveProgressEvent } from "../transfer/progress";
import { MoveMixedSheet } from "./coinjoin/MoveMixedSheet";
import { ReturnToCoreSheet } from "./coinjoin/ReturnToCoreSheet";
import { TopUpSheet } from "./dashpay/TopUpSheet";
import { WithdrawSheet } from "./dashpay/WithdrawSheet";
import { FundBody } from "./PlatformFundSheet";
import { MoveBody } from "./PlatformMoveSheet";
import { ShieldedBody } from "./ShieldedSheet";
import { ui } from "../app/ui";
import { CancelPanel } from "./SourceDetailSheet";
import { button, description, inSheet, marked, renderWith, startsOn } from "./testMarkup";
import { TransferSheet } from "./TransferSheet";

// Transfer reads the sync status through a store with no server snapshot.
vi.mock("../api/syncDisplay", async (original) => ({ ...(await original<typeof import("../api/syncDisplay")>()), useShownSync: () => undefined, useRawSync: () => undefined }));

const WALLET = "w";
const IDENTITY = "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF";
const TO = "yTsGq4wV8WF5GKLaYV2C43zrkr2sfTtysT";
const TXID = "cd".repeat(32);
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
const grant = { kind: "spend", maxDuffs: 5_001_000 } as unknown as TopUpQuote["grant"];
const never = () => new Promise<never>(() => undefined);
const backend = new Proxy({}, { get: () => never }) as Backend;
const render = (sheet: ReactElement, seed?: (client: QueryClient) => void) => renderWith(backend, sheet, seed);

/** A confirm step marks nothing, its confirm button is enabled, and focus does not start on it. */
function confirmStep(html: string, go: string) {
  expect(button(html, go)).toBeDefined();
  expect(button(html, go)!.attrs.has("disabled")).toBe(false);
  expect(marked(html)).toEqual([]);
  expect(startsOn(html)).not.toBe(go);
}

/** A result marks `action` alone, focus starts there, and it reads the outcome (`reads`). */
function soleResult(html: string, action: string, reads: string) {
  expect(marked(html)).toEqual([action]);
  expect(startsOn(html)).toBe(action);
  expect(description(html, action)).toContain(reads);
}

function topUp(state: (flow: TopUpFlow) => void, { inline = false, seed }: { inline?: boolean; seed?: (client: QueryClient) => void } = {}) {
  const flow = new TopUpFlow(backend as unknown as TopUpApi, WALLET);
  flow.begin(IDENTITY);
  state(flow);
  const quote: TopUpQuote = { feeDuffs: 1_000, totalDuffs: 5_001_000, credits: "5000000000", grant };
  const props = { flow, walletId: WALLET, network, costs: undefined, name: "@alice", inline: inline ? { close: () => undefined, receive: () => undefined } : undefined };
  return render(createElement(TopUpSheet, props), (c) => {
    c.setQueryData(profileKeys.topUpQuote(WALLET, IDENTITY, 5_000_000), quote);
    seed?.(c);
  });
}

function withdraw(state: (flow: WithdrawFlow) => void) {
  const flow = new WithdrawFlow(backend as unknown as WithdrawApi, WALLET);
  flow.begin(IDENTITY);
  state(flow);
  const quote: WithdrawQuote = { credits: "100000000000", feeCredits: "4000000", expectedDuffs: 99_960_000, grant };
  return render(createElement(WithdrawSheet, { flow, walletId: WALLET, network, costs: undefined }), (c) => c.setQueryData(withdrawKeys.quote(WALLET, IDENTITY, { kind: "all" }), quote));
}

/** A quote read with `staleTime: 0` that pays only when current: seeded as read, not read again. */
const current = (key: readonly unknown[], data: unknown) => (c: QueryClient) => {
  c.setQueryDefaults(key, { refetchOnMount: false });
  c.setQueryData(key, data);
};

describe("Enter on a top-up", () => {
  it("does not press Confirm & pay on the confirm step: nothing is marked, focus starts on the close button", () => {
    const html = topUp((f) => {
      f.step = "confirm";
      f.duffs = 5_000_000;
    });
    confirmStep(html, "topup-pay");
    expect(startsOn(html)).toBe("close");
  });

  it("does not press Confirm & pay on the confirm step of a top-up from Platform", () => {
    const quote: TopUpFromPlatformQuote = { credits: "500000000000", feeCredits: "10000000", debitCredits: "500010000000", inputs: [], grant };
    const html = topUp((f) => {
      f.source = "platform";
      f.step = "confirm";
      f.duffs = 5_000_000;
    }, { seed: current(["dashpay", "topUpFromPlatformQuote", WALLET, IDENTITY, platformAmount(5_000_000)], quote) });
    expect(button(html, "topup-platform-message")).toBeDefined();
    confirmStep(html, "topup-pay");
    expect(startsOn(html)).toBe("close");
  });

  it("does not press Confirm & pay on the confirm step of a top-up from Shielded", () => {
    const quote: ShieldedSpendQuote = { credits: "500000000000", feeCredits: "10000000", totalCredits: "500010000000", expectedDuffs: null, grant, transitions: 1 };
    const html = topUp((f) => {
      f.source = "shielded";
      f.step = "confirm";
      f.duffs = 5_000_000;
    }, { seed: current(["dashpay", "unshieldToPlatformQuote", WALLET, 5_000_000], quote) });
    expect(button(html, "topup-shielded-message")).toBeDefined();
    confirmStep(html, "topup-pay");
    expect(startsOn(html)).toBe("close");
  });

  it("closes the finished result: Done is its only marked action, takes focus and reads the outcome", () => {
    const html = topUp((f) => {
      f.step = "done";
      f.duffs = 5_000_000;
      f.outcome = { txid: "ab".repeat(32), state: { kind: "applied", creditsAdded: "9991765000", balance: "11753382000" } } as TopUpFlow["outcome"];
    });
    soleResult(html, "topup-done", "Funds added +0.09991765 tDASH. Your balance is 0.11753382 tDASH.");
  });
});

describe("a top-up result marks Done only once nothing can add an action beside it", () => {
  const unapplied = (f: TopUpFlow) => {
    f.step = "done";
    f.duffs = 5_000_000;
    f.outcome = { txid: TXID, state: { kind: "proofWaiting" } } as TopUpFlow["outcome"];
  };
  const pendingRows = (rows: PendingTopUp[]) => (c: QueryClient) => c.setQueryData(profileKeys.pendingTopUps(WALLET), rows);
  const row: PendingTopUp = { txid: TXID, identity: IDENTITY, identityIndex: 0, duffs: 5_000_000, proved: false, consumptionUnknown: false };

  it("inline, not beside Finish for its pending row", () => {
    const html = topUp(unapplied, { inline: true, seed: pendingRows([row]) });
    expect(button(html, "topup-finish")).toBeDefined();
    expect(marked(html)).toEqual([]);
  });

  it("inline, not while the pending rows that decide Finish are still loading", () => {
    const html = topUp(unapplied, { inline: true });
    expect(button(html, "topup-finish")).toBeUndefined();
    expect(marked(html)).toEqual([]);
  });

  it("inline, once the pending rows are read without its row: Done (no Finish) is marked", () => {
    const html = topUp(unapplied, { inline: true, seed: pendingRows([]) });
    expect(button(html, "topup-finish")).toBeUndefined();
    expect(marked(html)).toEqual(["topup-done"]);
  });

  const fromPlatform = (state: TopUpFromPlatformOutcome["state"], mayLand: boolean) => (f: TopUpFlow) => {
    f.source = "platform";
    f.step = "done";
    f.duffs = 5_000_000;
    f.platformOutcome = { id: "tp-1", credits: "500000000000", feeCredits: null, state, mayLand, balance: null };
  };
  const activity = (rows: PlatformActivity[]) => (c: QueryClient) => c.setQueryData(keys.platformActivity(WALLET), rows);

  it("from Platform, not beside Move to Dash wallet on a held top-up", () => {
    const html = topUp(fromPlatform("failed", true), { seed: activity([]) });
    expect(button(html, "topup-move-to-core")).toBeDefined();
    expect(marked(html)).toEqual([]);
  });

  it("from Platform, not while Activity, which can turn it into a held top-up, is still loading", () => {
    const html = topUp(fromPlatform("done", false));
    expect(button(html, "topup-move-to-core")).toBeUndefined();
    expect(marked(html)).toEqual([]);
  });

  it("from Platform, done and Activity read: Done is marked and reads the outcome", () => {
    soleResult(topUp(fromPlatform("done", false), { seed: activity([]) }), "topup-done", "Funds added");
  });
});

describe("Enter on a withdrawal", () => {
  it("does not press Confirm & withdraw on the confirm step: nothing is marked, focus starts on the close button", () => {
    const html = withdraw((f) => {
      f.step = "confirm";
      f.amount = { kind: "all" };
      f.destination = TO;
    });
    confirmStep(html, "withdraw-go");
    expect(startsOn(html)).toBe("close");
  });

  it("closes the finished result: Done is its only marked action, takes focus and reads the outcome", () => {
    const html = withdraw((f) => {
      f.step = "done";
      f.amount = { kind: "all" };
      f.destination = TO;
      f.outcome = { credits: "100000000000", expectedDuffs: 99_960_000, remainingCredits: "0", withdrawal: "Fhz4yzJbYXHSZ7XxGFfHm2XpKMk5Wnq9sZcG2VbE3Lbf" };
    });
    soleResult(html, "withdraw-done", `Withdrawal queued About 0.9996 tDASH is on its way to ${TO}.`);
  });

  it("marks nothing on a refusal, which offers Back as well as Close", () => {
    const html = withdraw((f) => {
      f.step = "refused";
      f.error = { code: "credits.withdraw_failed", message: "refused" };
    });
    expect(marked(html)).toEqual([]);
  });
});

describe("focusTarget", () => {
  const panel = (found: Record<string, string>) => ({ id: "dialog", querySelector: (s: string) => (s in found ? { id: found[s] } : null) }) as unknown as HTMLElement;
  const id = (el: HTMLElement) => (el as unknown as { id: string }).id;

  it("puts a marked result action ahead of data-autofocus and the first control", () => {
    expect(id(focusTarget(panel({ [RESULT_ACTION]: "done", [AUTOFOCUS]: "field", [FOCUSABLE]: "close" })))).toBe("done");
    expect(id(focusTarget(panel({ [AUTOFOCUS]: "field", [FOCUSABLE]: "close" })))).toBe("field");
    expect(id(focusTarget(panel({ [FOCUSABLE]: "close" })))).toBe("close");
    expect(id(focusTarget(panel({})))).toBe("dialog");
  });
});

const fundFlow = (state: (flow: PlatformFundFlow) => void) => {
  const flow = new PlatformFundFlow(backend as unknown as PlatformFundApi, WALLET);
  flow.open = true;
  state(flow);
  return flow;
};

describe("Dash wallet to Platform", () => {
  const fund = (state: object) =>
    render(inSheet(createElement(FundBody, { flow: fundFlow((f) => {
      f.step = "done";
      f.outcome = { txid: TXID, state } as PlatformFundFlow["outcome"];
    }), walletId: WALLET, network })));

  it("does not press Add on the confirm step", () => {
    const request = { kind: "add" as const, duffs: 50_000_000 };
    const quote = { duffs: 50_000_000, feeDuffs: 1_000, totalDuffs: 50_001_000, feeCredits: "0", credits: "50000000000", to: TO, grant, max: null } as PlatformFundQuote;
    const flow = fundFlow((f) => {
      f.step = "confirm";
      f.request = request;
    });
    confirmStep(render(inSheet(createElement(FundBody, { flow, walletId: WALLET, network })), (c) => c.setQueryData(keys.platformFundQuote(WALLET, fundAmount(request)), quote)), "platform-fund-go");
  });

  it("Close is marked alone and reads the outcome, not beside Finish once the approval ended", () => {
    soleResult(fund({ kind: "applied", credits: "50000000000" }), "platform-fund-done", "Topped Up");
    const ended = fund({ kind: "notApplied", error: "platform.cancelled" });
    expect(button(ended, "platform-fund-outcome-finish")).toBeDefined();
    expect(marked(ended)).toEqual([]);
  });
});

const moveFlow = (state: (flow: PlatformMoveFlow) => void) => {
  const flow = new PlatformMoveFlow(backend as unknown as PlatformMoveApi, WALLET);
  flow.open = true;
  state(flow);
  return flow;
};
const moveDone = (state: "done" | "pending") => (f: PlatformMoveFlow) => {
  f.step = "done";
  f.outcome = { id: "pm-1", state, credits: "40000000000", expectedDuffs: 39_990_000, feeCredits: "10000000", winnerKnown: true } as unknown as PlatformMoveFlow["outcome"];
};

describe("Platform to Dash wallet", () => {
  it("does not press Move on the confirm step", () => {
    const quote: MoveToCoreQuote = { credits: "40000000000", feeCredits: "10000000", withdrawalCredits: "39990000000", expectedDuffs: 39_990_000, to: TO, grant, exitOf: null };
    const flow = moveFlow((f) => void (f.step = "confirm"));
    confirmStep(render(inSheet(createElement(MoveBody, { flow, walletId: WALLET, network, block: null })), (c) => c.setQueryData(keys.platformMoveQuote(WALLET), quote)), "platform-move-go");
  });

  it("Close is marked and reads the outcome, except where Transfer's Continue is beside it", () => {
    const move = (soleClose?: boolean) => render(inSheet(createElement(MoveBody, { flow: moveFlow(moveDone("done")), walletId: WALLET, network, block: null, soleClose })));
    soleResult(move(), "platform-move-done", "On its way");
    expect(marked(move(false))).toEqual([]);
  });

  it("a failed move's Close reads its title and the failure under the steps", () => {
    const failed = { id: "pm-1", kind: "moveToCore", state: "failed", credits: "40000000000", address: null, to: TO, expectedDuffs: 39_990_000, feeCredits: null, at: 0, mayLand: false, estimated: false } as PlatformActivity;
    const flow = moveFlow(moveDone("done"));
    // The move's steps reached Platform, so its failure shows under them.
    const progressId = (flow as unknown as { progress: MoveProgress }).progress.start(PLATFORM_TO_CORE_STAGES);
    flow.recordProgress({ progressId, stage: "platformSubmission", status: { kind: "running" } } as MoveProgressEvent);
    const html = render(inSheet(createElement(MoveBody, { flow, walletId: WALLET, network, block: null })), (c) => c.setQueryData(keys.platformActivity(WALLET), [failed]));
    expect(html).toContain('data-testid="platform-move-progress"');
    expect(html).not.toContain('<p class="sheet-text" id=');
    const text = html.match(/data-testid="platform-move-outcome-text"[^>]*>([^<]+)</)?.[1];
    expect(text).toBeTruthy();
    expect(html.match(/data-testid="platform-move-outcome-text"/g)).toHaveLength(1);
    expect(description(html, "platform-move-done")).toMatch(new RegExp(`${text!.slice(0, 20).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`));
  });
});

describe("Transfer, Platform to Shielded: the move's Close", () => {
  afterEach(resetTransfers);

  it("is the one result action once the move is done, and while it is pending", () => {
    for (const state of ["done", "pending"] as const) {
      const t = transferFor(backend as unknown as TransferApi, `${WALLET}-${state}`);
      const f = t.flows.platformShield;
      (t as unknown as { begun: string }).begun = "platformToShielded";
      f.open = true;
      f.step = "done";
      f.outcome = { id: "ps-1", credits: "100000000", feeCredits: state === "done" ? "2000000" : null, state, mayLand: state === "pending" };
      const html = render(createElement(TransferSheet, { walletId: `${WALLET}-${state}`, network }));
      expect(marked(html), state).toEqual(["platform-shield-done"]);
      if (state === "done") expect(html).toContain("is in your Shielded balance after its next sync.");
    }
  });
});

describe("Shielded moves", () => {
  const request = { kind: "add" as const, duffs: 30_000_000 };
  const shielded = (state: (flow: ShieldedFlow) => void, seed?: (c: QueryClient) => void) => {
    const flow = new ShieldedFlow(backend as unknown as ShieldedApi, WALLET);
    flow.open = true;
    flow.kind = "add";
    flow.request = request;
    state(flow);
    return render(inSheet(createElement(ShieldedBody, { flow, walletId: WALLET, network, status: null })), seed);
  };

  it("does not press Confirm on the confirm step", () => {
    const quote: ShieldQuote = { duffs: 30_000_000, feeDuffs: 1_000, totalDuffs: 30_001_000, poolFeeCredits: "1000000", credits: "29900000000", grant, max: null };
    const html = shielded((f) => void (f.step = "confirm"), (c) => c.setQueryData(keys.shieldedQuote(WALLET, JSON.stringify(request)), { kind: "add", quote }));
    confirmStep(html, "shielded-go");
  });

  it("closes the finished result: Close is marked, takes focus and reads the outcome", () => {
    const html = shielded((f) => {
      f.step = "done";
      f.result = { kind: "shield", outcome: { txid: TXID, state: { kind: "applied", balance: "29900000000" } } };
    });
    soleResult(html, "shielded-done", "Shielded");
    expect(html).not.toContain("New balance");
  });
});

describe("Activity source detail, cancel", () => {
  const record = { id: "held-1", kind: "moveToCore", state: "failed", credits: "40000000000", address: null, to: TO, expectedDuffs: null, feeCredits: null, at: 0, mayLand: true, estimated: false } as PlatformActivity;
  const cancel = (state: (flow: PlatformCancelFlow) => void, ended = false) => {
    const flow = new PlatformCancelFlow(backend as unknown as PlatformCancelApi, WALLET);
    flow.of = record.id;
    state(flow);
    return render(inSheet(createElement(CancelPanel, { flow, record, kind: "move", ended, activity: [record], network, onMove: () => undefined })));
  };

  it("says a cancel is closed only where Platform pays old addresses no more", () => {
    const refused = (f: PlatformCancelFlow) => void (f.quoteError = appError("credits.preflight_refused"));
    expect(cancel(refused, true)).toContain("be cancelled any more. You can move the same funds to your Dash wallet instead.");
    expect(cancel(refused)).not.toContain("be cancelled any more");
  });

  it("does not press Cancel on the confirm step", () => {
    const quote: PlatformCancelQuote = { of: record.id, credits: "40000000000", feeCredits: "10000000", to: TO, grant };
    confirmStep(cancel((f) => {
      f.step = "confirm";
      f.quote = quote;
    }), "platform-cancel-go");
  });

  it.each([[false, "0.40 tDASH available"], [true, "#.## available"]] as const)("a refusal names what is available only while balances are shown (hidden: %s)", (discreet, available) => {
    ui.set({ discreet });
    try {
      const refused = { code: "platform.insufficient_credits", message: "x", data: { kind: "credits", needed: "50000000000", available: "40000000000" } };
      for (const html of [cancel((f) => { f.step = "confirm"; f.quoteError = refused; }), cancel((f) => { f.step = "refused"; f.error = refused; })]) {
        expect(html).toContain("0.50 tDASH needed");
        expect(html).toContain(available);
      }
    } finally {
      ui.set({ discreet: false });
    }
  });

  it("closes the finished result: Close is marked, takes focus and reads the outcome", () => {
    const html = cancel((f) => {
      f.step = "done";
      f.outcome = { id: "cancel-1", state: "done", winnerKnown: true } as unknown as PlatformCancelFlow["outcome"];
    });
    soleResult(html, "platform-cancel-close", "Move cancelled.");
  });
});

const plan = { destination: "wallet", total: 30_000_300, chunks: [{ inputs: 3, amount: 30_000_300, fee: 488 }], fullyMixed: 20_000_200, notFullyMixed: 10_000_100, unconfirmed: 0, quoteId: "q" } as MixedCoinsSweepPlan;
const sweep = (failureCode: string | null, unknownTxid: string | null) => ({ txids: [TXID], moved: 30_000_300, received: 29_999_812, fee: 488, remaining: failureCode && !unknownTxid ? 10_000 : 0, failureCode, unknownTxid });

describe("Move mixed coins", () => {
  const mixed = (state: (flow: MoveMixedFlow) => void) => {
    const flow = new MoveMixedFlow(backend as unknown as MoveMixedApi, WALLET);
    flow.open = true;
    state(flow);
    return render(createElement(MoveMixedSheet, { flow, network }));
  };
  const done = (failureCode: string | null, unknownTxid: string | null, more: (f: MoveMixedFlow) => void = () => undefined) =>
    mixed((f) => {
      f.step = "done";
      f.result = sweep(failureCode, unknownTxid);
      more(f);
    });

  it("does not press Move on the confirm step", () => {
    const html = mixed((f) => {
      f.step = "confirm";
      f.plan = plan;
    });
    confirmStep(html, "move-mixed-confirm");
    expect(startsOn(html)).toBe("close");
  });

  it("Close is marked on a move done and reads the outcome", () => {
    soleResult(done(null, null), "move-mixed-close", "Sent to Dash wallet");
  });

  it("not beside Resend after an unknown outcome; marked once the resend resolved it", () => {
    const unknown = done("coinjoin.broadcast_unknown", TXID);
    expect(button(unknown, "move-mixed-resend")).toBeDefined();
    expect(marked(unknown)).toEqual([]);
    const resolved = done("coinjoin.broadcast_unknown", TXID, (f) => void (f.resent = "resolved"));
    expect(button(resolved, "move-mixed-resend")).toBeUndefined();
    expect(marked(resolved)).toEqual(["move-mixed-close"]);
  });

  it("not beside Again after a partial move", () => {
    const partial = done("coinjoin.broadcast_failed", null);
    expect(button(partial, "move-mixed-again")).toBeDefined();
    expect(marked(partial)).toEqual([]);
  });

  it("not beside Shield next after a combining round", () => {
    const combined = done(null, null, (f) => void (f.combined = true));
    expect(button(combined, "move-mixed-shield-next")).toBeDefined();
    expect(marked(combined)).toEqual([]);
  });
});

describe("Return to wallet", () => {
  const back = (state: (flow: ReturnToCoreFlow) => void) => {
    const flow = new ReturnToCoreFlow(backend as unknown as ReturnToCoreApi, WALLET);
    flow.open = true;
    state(flow);
    return render(createElement(ReturnToCoreSheet, { flow, network }));
  };
  const done = (failureCode: string | null, unknownTxid: string | null, more: (f: ReturnToCoreFlow) => void = () => undefined) =>
    back((f) => {
      f.step = "done";
      f.result = sweep(failureCode, unknownTxid);
      more(f);
    });

  it("does not press Return on the confirm step", () => {
    const html = back((f) => {
      f.step = "confirm";
      f.plan = { ...plan, destination: "wallet" };
    });
    confirmStep(html, "return-to-core-confirm");
    expect(startsOn(html)).toBe("close");
  });

  it("Close is marked on a return done and reads the outcome", () => {
    soleResult(done(null, null), "return-to-core-close", "Sent to Dash wallet");
  });

  it("not beside Again after a partial return", () => {
    const partial = done("coinjoin.broadcast_failed", null);
    expect(button(partial, "return-to-core-again")).toBeDefined();
    expect(marked(partial)).toEqual([]);
  });

  it("not beside Resend after an unknown outcome; marked once the resend resolved it", () => {
    const unknown = done("coinjoin.broadcast_unknown", TXID);
    expect(button(unknown, "return-to-core-resend")).toBeDefined();
    expect(marked(unknown)).toEqual([]);
    expect(marked(done("coinjoin.broadcast_unknown", TXID, (f) => void (f.resent = "resolved")))).toEqual(["return-to-core-close"]);
  });
});

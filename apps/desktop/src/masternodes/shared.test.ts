import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { NetworkKind, SharedNextName, SharedSession } from "../api/generated/types";
import { coordinatorSession, participantSession } from "../fixture/shared";
import { en } from "../i18n/en";
import { flatten } from "../i18n/core";
import { t } from "../i18n";
import {
  abandonNeedsOwnFirst,
  canAbandon,
  COIN,
  debitParts,
  grantCap,
  handoffLine,
  sentRowLine,
  isIpv4Service,
  mainnetHoldsBack,
  NO_SENDS,
  operatorKeyProblem,
  parseDash,
  parsePercent,
  penaltyError,
  REFUSED_HANDOFF,
  renderSession,
  reservationNote,
  S5_SLICE,
  sendOffer,
  sessionNeedsAction,
  setupOff,
  setupServiceError,
  setupSteps,
  sharedErrorText,
  sharedSendsOn,
  shareErrors,
  signedOutText,
  sliceFor,
  stageStep,
  unreadableInProgress,
  warningText,
  feeRowValue,
  spendBackAction,
  spendBackWayOut,
  spendBackLine,
  wayOutShown,
  wayOutTxids,
} from "./shared";
import { portsOf } from "./registration";

const shares = (...amounts: number[]) => amounts.map((a, i) => ({ label: `P${i}`, amount: a * COIN }));

describe("shared masternode setup checks", () => {
  it("takes 2 to 8 shares of at least 100 Dash summing to 1,000", () => {
    expect(shareErrors(shares(500, 500))).toEqual([]);
    expect(shareErrors(shares(1000))).toEqual(["count"]);
    expect(shareErrors(shares(950, 50))).toEqual(["min"]);
    expect(shareErrors(shares(500, 400))).toEqual(["sum"]);
    expect(shareErrors([...shares(500), { label: " ", amount: 500 * COIN }])).toEqual(["label"]);
    expect(shareErrors([{ label: "A", amount: 500 * COIN }, { label: "A ", amount: 500 * COIN }])).toEqual(["duplicate"]);
  });

  it("keeps the penalty under the smallest share, and 0 without an early period", () => {
    expect(penaltyError(shares(700, 300), 105_120, 299 * COIN)).toBeNull();
    expect(penaltyError(shares(700, 300), 105_120, 300 * COIN)).toBe("penalty");
    expect(penaltyError(shares(700, 300), 0, 0)).toBeNull();
    expect(penaltyError(shares(700, 300), 0, 1)).toBe("penaltyNoPeriod");
  });

  it("parses Dash, percentages, operator keys and IPv4 services", () => {
    expect(parseDash("12.5")).toBe(12.5 * COIN);
    expect(parseDash("0,001")).toBe(100_000);
    expect(parseDash("1e3")).toBeNull();
    expect(parsePercent("2.5")).toBe(250);
    expect(parsePercent("100.01")).toBeNull();
    expect(operatorKeyProblem("ab".repeat(48))).toBeNull();
    expect(operatorKeyProblem("ab".repeat(32))).toBe("secret");
    expect(operatorKeyProblem("xyz")).toBe("invalid");
    expect(isIpv4Service("203.0.113.7:19999")).toBe(true);
    expect(isIpv4Service("203.0.113.07:19999")).toBe(false);
    expect(isIpv4Service("203.0.113.7")).toBe(false);
  });
});

describe("the setup's server address refuses what the registration wizard refuses (issue 1813)", () => {
  const R = "masternodes.register.error";
  const name = (k: NetworkKind) => t(`network.${k}`);
  const testnet = portsOf("testnet", name);

  it("refuses a private, local, shared, documentation or reserved address, and says why", () => {
    expect(setupServiceError("192.168.1.10:19999", testnet)).toBe("Use your server's public IPv4 address. 192.168.1.10 is a private address the network can't reach.");
    for (const [service, why] of [
      ["10.0.0.5:19999", "private"],
      ["172.16.0.1:19999", "private"],
      ["127.0.0.1:19999", "local"],
      ["169.254.3.4:19999", "local"],
      ["100.64.0.1:19999", "shared"],
      ["203.0.113.7:19999", "example"],
      ["198.18.0.1:19999", "reserved"],
      ["224.0.0.1:19999", "reserved"],
      ["255.255.255.255:19999", "reserved"],
    ] as const)
      expect(setupServiceError(service, testnet), service).toBe(t(`${R}.notPublic.${why}`, { ip: service.split(":")[0] }));
    for (const kind of ["mainnet", "devnet"] as const) expect(setupServiceError("192.168.1.10:9999", portsOf(kind, name)), kind).toBe(t(`${R}.notPublic.private`, { ip: "192.168.1.10" }));
  });

  it("passes a public address in the wallet's own form, and names the other network's port", () => {
    expect(setupServiceError(" 1.2.3.4:19999 ", testnet)).toBeNull();
    expect(setupServiceError("46.101.77.13:9999", portsOf("mainnet", name))).toBeNull();
    expect(setupServiceError("1.2.3.4:9999", testnet)).toBe(t(`${R}.servicePort`, { port: "9999", otherNetwork: name("mainnet"), network: name("testnet"), own: "19999" }));
    expect(setupServiceError("1.2.3.4:19999", portsOf("mainnet", name))).toBe(t(`${R}.servicePort`, { port: "19999", otherNetwork: name("testnet"), network: name("mainnet"), own: "9999" }));
  });

  it("keeps the format check: IPv4 and port only, no leading zeros, in the form's words", () => {
    expect(setupServiceError("", testnet)).toBe(t(`${R}.serviceMissing`));
    for (const bad of ["1.2.3.4", "1.2.3.04:19999", "010.0.0.5:19999", "[2001:db8::1]:19999", "abc.onion:19999", "300.0.0.1:19999", "1.2.3.4:0"]) expect(setupServiceError(bad, testnet), bad).toBe(t(`${R}.serviceIpv4`));
    expect(t(`${R}.serviceIpv4`)).not.toMatch(/\d+\.\d+\.\d+\.\d+/);
  });

  it("takes a local address on regtest, but never 0.0.0.0 or 255.255.255.255", () => {
    const regtest = portsOf("regtest", name);
    for (const s of ["127.0.0.1:19899", "192.168.1.10:19899", "10.0.0.5:19899"]) expect(setupServiceError(s, regtest), s).toBeNull();
    expect(setupServiceError("0.0.0.0:19899", regtest)).toBe(t(`${R}.notPublic.local`, { ip: "0.0.0.0" }));
    expect(setupServiceError("255.255.255.255:19899", regtest)).toBe(t(`${R}.notPublic.reserved`, { ip: "255.255.255.255" }));
  });

  it("shows the form, not an address, in the setup's copy", () => {
    const flat = flatten(en);
    for (const [key, value] of flat) if (key.startsWith("masternodes.shared.setup.")) expect(String(value), key).not.toMatch(/\d+\.\d+\.\d+\.\d+/);
    expect(readFileSync(new URL("../screens/masternodes/SharedSetup.tsx", import.meta.url), "utf8")).not.toMatch(/\d+\.\d+\.\d+\.\d+/);
  });
});

const NETWORKS = { mainnet: { kind: "mainnet" }, testnet: { kind: "testnet" }, regtest: { kind: "regtest" }, devnet: { kind: "devnet" } } as const;
const coordinator = (stage: SharedSession["stage"], next: SharedNextName, patch: Partial<SharedSession> = {}) => coordinatorSession(["Bob", "Carol"], { stage, next, ...patch });

describe("the session's render per network", () => {
  it("signs and sends on testnet, regtest and devnet, and not on mainnet", () => {
    expect(sliceFor(NETWORKS.mainnet)).toEqual({ ...NO_SENDS, maintenance: true, maintenanceSend: false, keyChange: false });
    expect(sharedSendsOn(NETWORKS.mainnet)).toBe(false);
    for (const n of [NETWORKS.testnet, NETWORKS.regtest, NETWORKS.devnet]) {
      expect(sliceFor(n), n.kind).toEqual({ ...S5_SLICE, maintenance: true, maintenanceSend: true, keyChange: true });
      expect(sharedSendsOn(n), n.kind).toBe(true);
    }
    expect(S5_SLICE).toEqual({ sign: true, send: true });
  });

  it("renders each sign and send row by role and stage where sends are on", () => {
    const cases: [SharedSession, string, string | null, boolean][] = [
      [participantSession("combined"), "sign", "sign", false],
      [participantSession("funding_signed"), "sendSigned", null, true],
      [participantSession("sent"), "sent", null, false],
      [coordinator({ kind: "combined" }, "copy"), "waitingSigned", null, true],
      [coordinator({ kind: "funding_signed" }, "copy"), "waitingSigned", null, true],
      [coordinator({ kind: "combined" }, "send"), "send", "send", false],
      [coordinator({ kind: "funding_signed" }, "send"), "send", "send", false],
      [coordinator({ kind: "sent" }, "wait", { discardable: false }), "sent", "resend", false],
    ];
    for (const [s, row, primary, copy] of cases) {
      const at = `${s.role} ${s.stage.kind} ${s.next}`;
      const v = renderSession(s, S5_SLICE);
      expect(v, at).toEqual({ row, primary, copy, known: true });
    }
  });

  it("says coins are reserved whole on Join, the setup estimate and Keep", () => {
    expect(t("masternodes.shared.row.joinButton", { amount: "300 DASH" })).toBe("Join: reserve coins covering 300 DASH");
    expect(t("masternodes.shared.funding.estimateCoordinator", { amount: "400.001 DASH", share: "400 DASH", fee: "0.001 DASH" })).toBe(
      "Coins covering about 400.001 DASH are reserved: your 400 DASH share and the 0.001 DASH network fee. Whole coins are reserved.",
    );
    expect(t("masternodes.shared.close.text", { debit: "300 DASH" })).toBe(
      "Keeping it keeps the coins for your 300 DASH reserved. Discarding releases them, and the others have to start over.",
    );
  });

  it("turns off setting up and joining on mainnet with one reason, and keeps Discard and Abandon", () => {
    expect(setupOff(NETWORKS.mainnet)).toBe("This version can set up and join shared masternodes on test networks only.");
    for (const n of [NETWORKS.testnet, NETWORKS.regtest, NETWORKS.devnet]) expect(setupOff(n), n.kind).toBeNull();
    const cases: [SharedSession, string[]][] = [
      [participantSession("invited"), ["join"]],
      [coordinatorSession(), ["fee"]],
      [coordinatorSession(["Bob", "Carol"]), ["lock"]],
      [participantSession("signing"), ["approve"]],
      [coordinator({ kind: "signing" }, "copy"), ["unlock"]],
      [participantSession("combined"), []],
      [participantSession("funding_signed"), []],
    ];
    for (const [s, steps] of cases) {
      const at = `${s.role} ${s.stage.kind} ${s.next}`;
      expect(setupSteps(s, sliceFor(NETWORKS.mainnet)), at).toEqual(steps);
      expect(setupSteps(s, sliceFor(NETWORKS.testnet)), at).toEqual(steps);
    }
    expect(coordinatorSession().discardable).toBe(true);
    expect(canAbandon(participantSession("funding_signed"))).toBe(true);
  });

  it("keeps mainnet's rows as before sends: no Sign, Send or Send again, and the note says why", () => {
    const sessions = [participantSession("combined"), coordinator({ kind: "combined" }, "send"), coordinator({ kind: "sent" }, "wait", { discardable: false })];
    for (const s of sessions) {
      const at = `${s.role} ${s.stage.kind}`;
      expect(sendOffer(s, NETWORKS.mainnet, false), at).toBeNull();
      expect(mainnetHoldsBack(s, NETWORKS.mainnet), at).toBe(true);
      expect(sessionNeedsAction(s, sliceFor(NETWORKS.mainnet)), at).toBe(false);
      for (const n of [NETWORKS.testnet, NETWORKS.regtest, NETWORKS.devnet]) {
        expect(sendOffer(s, n, false), `${at} ${n.kind}`).not.toBeNull();
        expect(mainnetHoldsBack(s, n), `${at} ${n.kind}`).toBe(false);
      }
    }
    expect(renderSession(participantSession("combined"), NO_SENDS).row).toBe("signLater");
    expect(renderSession(coordinator({ kind: "combined" }, "send"), NO_SENDS).row).toBe("signLater");
    expect(mainnetHoldsBack(participantSession("signing"), NETWORKS.mainnet)).toBe(false);
  });

  it("offers no funds call on a row the table doesn't list", () => {
    expect(sendOffer({ ...coordinator({ kind: "combined" }, "send"), next: "sign" }, NETWORKS.testnet, false)).toBeNull();
    expect(sendOffer({ ...participantSession("combined"), role: "coordinator" }, NETWORKS.testnet, false)).toBeNull();
  });

  it("offers no Send while a contribution is unsigned (the engine's next is copy)", () => {
    const waiting = coordinator({ kind: "combined" }, "copy");
    expect(sendOffer(waiting, NETWORKS.testnet, false)).toBeNull();
    expect(renderSession(waiting, S5_SLICE).primary).toBeNull();
  });

  it("badges Sign and Send, never Send again", () => {
    expect(sessionNeedsAction(participantSession("combined"), S5_SLICE)).toBe(true);
    expect(sessionNeedsAction(coordinator({ kind: "combined" }, "send"), S5_SLICE)).toBe(true);
    expect(sessionNeedsAction(coordinator({ kind: "sent" }, "wait"), S5_SLICE)).toBe(false);
    expect(sessionNeedsAction(participantSession("combined"))).toBe(false);
  });

  it("knows every fixture session and maps each to a stage", () => {
    const sessions = [coordinatorSession(), coordinatorSession(["Bob"]), coordinatorSession(["Bob", "Carol"]), ...(["invited", "draft", "signing", "combined", "funding_signed", "sent", "dead", "confirmed"] as const).map((k) => participantSession(k))];
    for (const s of sessions) {
      expect(renderSession(s).known, `${s.role} ${s.stage.kind} ${s.next}`).toBe(true);
      expect(stageStep(s)).toBeGreaterThanOrEqual(1);
    }
    expect(renderSession(coordinatorSession(["Bob", "Carol"])).primary).toBe("lock");
    expect(renderSession(participantSession("invited")).primary).toBe("join");
    expect(renderSession(participantSession("signing")).primary).toBe("approve");
  });
});

describe("the grant cap of a sign or send", () => {
  it("is the session's debit exactly, for both roles, with and without dust", () => {
    const sessions = [
      participantSession("combined"),
      participantSession("combined", { debit: 300 * COIN + 4_000 }),
      coordinator({ kind: "combined" }, "send"),
      coordinator({ kind: "combined" }, "send", { debit: 400 * COIN + 100_000 + 4_000 }),
      coordinator({ kind: "sent" }, "wait"),
    ];
    for (const s of sessions) {
      const action = sendOffer(s, NETWORKS.testnet, false)!;
      expect(action, `${s.role} ${s.stage.kind}`).not.toBeNull();
      expect(grantCap(action, s)).toBe(s.debit);
      expect(grantCap(action, s)).toBe(debitParts(s)!.debit);
    }
    expect(grantCap("lock", coordinatorSession(["Bob", "Carol"]))).toBe(0);
    expect(grantCap("approve", participantSession("signing"))).toBe(0);
  });

  it("offers no action without a debit, and none to a watch-only wallet", () => {
    for (const s of [participantSession("combined"), coordinator({ kind: "combined" }, "send"), coordinator({ kind: "sent" }, "wait")]) {
      const at = `${s.role} ${s.stage.kind}`;
      expect(grantCap(sendOffer(s, NETWORKS.testnet, false)!, { ...s, debit: null }), at).toBeNull();
      expect(sendOffer({ ...s, debit: null }, NETWORKS.testnet, false), at).toBeNull();
      expect(sendOffer(s, NETWORKS.testnet, true), at).toBeNull();
    }
  });
});

describe("sign and send copy", () => {
  it("drops B7's 'can't sign or send yet' sentence wherever sends are on", () => {
    expect(reservationNote(NETWORKS.mainnet)).toContain("can't send");
    for (const n of [NETWORKS.testnet, NETWORKS.regtest, NETWORKS.devnet]) {
      expect(reservationNote(n), n.kind).not.toContain("can't send");
      expect(reservationNote(NETWORKS.mainnet).startsWith(reservationNote(n)), n.kind).toBe(true);
    }
  });

  it("reads a sent registration's hand-off error as refused or unknown", () => {
    const sent = coordinator({ kind: "sent" }, "wait");
    const refused = (code: string) => (code === "send.no_peers" ? `sentence for ${code}.` : null);
    expect(handoffLine(sent, refused)).toBeNull();
    expect(handoffLine({ ...sent, lastError: "send.no_peers" }, refused)).toBe("The wallet couldn't hand the registration to the network: sentence for send.no_peers.");
    expect(handoffLine({ ...sent, lastError: "send.broadcast_rejected" }, refused)).toBe("The wallet couldn't hand the registration to the network: error send.broadcast_rejected.");
    expect(handoffLine({ ...coordinator({ kind: "combined" }, "send"), lastError: "send.no_peers" }, refused)).toBeNull();
  });

  it("never reads a refused hand-off as waiting for its confirmation", () => {
    const sent = coordinator({ kind: "sent" }, "wait");
    expect(sentRowLine(sent)).toBe("Sent · waiting for 1 confirmation");
    for (const code of REFUSED_HANDOFF) expect(sentRowLine({ ...sent, lastError: code }), code).toBe("The last send didn't reach the network");
    for (const code of ["send.broadcast_unknown", "send.resend_in_progress", "send.some_new_code"]) expect(sentRowLine({ ...sent, lastError: code }), code).toBe("Sent · waiting for 1 confirmation");
  });

  it("words an unknown hand-off in its own lower-case sentence, never Pay's", () => {
    const sent = coordinator({ kind: "sent" }, "wait");
    const line = (lastError: string) => handoffLine({ ...sent, lastError }, () => "Pay's payment sentence: never used.");
    const cases: [string, string][] = [
      ["send.broadcast_unknown", "The wallet couldn't confirm the registration reached the network: the network didn't answer in time. It may still confirm."],
      ["send.resend_in_progress", "The wallet couldn't confirm the registration reached the network: a resend was still in progress when DashPay Desktop last closed. It may still confirm."],
      ["send.some_new_code", "The wallet couldn't confirm the registration reached the network: error send.some_new_code. It may still confirm."],
    ];
    for (const [code, text] of cases) {
      const l = line(code)!;
      expect(l, code).toBe(text);
      expect(l, code).not.toMatch(/payment/i);
      expect(l.split(":").length - 1, code).toBe(1);
    }
  });

  it("shows the way out wherever this wallet holds the registration and Abandon can't stand in", () => {
    const tx = { txid: "7e".repeat(32), discardable: false };
    const row = (x: SharedSession) => renderSession(x, S5_SLICE).row;
    const shown = (x: SharedSession) => wayOutShown(x, row(x));
    expect(shown(coordinator({ kind: "sent" }, "wait", tx)), "sent").toBe("collapsed");
    expect(shown(participantSession("sent", tx)), "sent, participant").toBe("collapsed");
    expect(shown(coordinator({ kind: "sent" }, "wait", { ...tx, txid: null })), "not held").toBeNull();
    const out = participantSession("funding_signed", { ...tx, abandonable: false });
    expect(wayOutShown(out, "signedOut"), "signedOut hidden").toBe("collapsed");
    expect(wayOutShown({ ...out, abandonable: true, abandonCharge: 193 }, "signedOut"), "Abandon offered").toBeNull();
    expect(wayOutShown({ ...out, abandonable: true }, "signedOut"), "abandonable, but the recovery read lists no Abandon").toBe("collapsed");
    const unvalued = { ...out, warnings: [{ kind: "unvalued_inputs" as const, shares: [1], count: 1 }] };
    expect(wayOutShown(unvalued, "sendSigned"), "unvalued_inputs_out hidden").toBe("collapsed");
    expect(wayOutShown({ ...unvalued, txid: null }, "sendSigned"), "not held").toBeNull();
    expect(wayOutShown(out, "sendSigned"), "nothing hidden").toBeNull();
    for (const stage of [{ kind: "confirmed", height: 1 }, { kind: "conflicted" }, { kind: "dead", reason: "inputs_spent" }] as SharedSession["stage"][]) {
      expect(wayOutShown({ ...unvalued, stage }, "confirmed"), stage.kind).toBeNull();
    }
  });

  it("expands the way out once the session is overdue, and only where it is shown (D49)", () => {
    const tx = { txid: "7e".repeat(32), discardable: false };
    const out = participantSession("funding_signed", { ...tx, abandonable: false });
    expect(wayOutShown({ ...out, overdue: true }, "signedOut")).toBe("expanded");
    expect(wayOutShown(coordinator({ kind: "sent" }, "wait", { ...tx, overdue: true }), "sent")).toBe("expanded");
    expect(wayOutShown({ ...out, overdue: true, abandonable: true, abandonCharge: 193 }, "signedOut"), "Abandon offered").toBeNull();
    expect(wayOutShown({ ...out, overdue: true, txid: null }, "signedOut"), "not held").toBeNull();
  });

  it("reads as refused exactly the codes the engine does", () => {
    const rust = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
    const list = (src: string, name: string) => [...(new RegExp(`${name}: &\\[&str\\] =\\s*&\\[([^\\]]*)\\]`).exec(src)?.[1] ?? "").matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    const inherited = list(rust("../../../../rust/crates/dw-appdb/src/shared_sessions.rs"), "INHERITED_REFUSED_CODES");
    const since = list(rust("../../../../rust/crates/dw-engine/src/send/mod.rs"), "REFUSED_SINCE_INHERITED");
    expect(inherited.length).toBeGreaterThan(0);
    expect(since.length).toBeGreaterThan(0);
    expect([...REFUSED_HANDOFF].sort()).toEqual([...inherited, ...since].sort());
  });

  it("names the sign and send refusals", () => {
    const ctx = { network: "Testnet", dash: (d: number) => `${d}` };
    const err = (code: string, data: unknown = null) => ({ code, message: "", data });
    expect(sharedErrorText(err("app.shared_send_off", { kind: "sharedSendNetwork", network: "mainnet" }), ctx)).toBe("This version sends shared-masternode transactions on test networks only.");
    expect(sharedErrorText(err("masternodes.shared_stage", { kind: "sharedStage", stage: "unsigned" }), ctx)).toContain("Not everyone has signed yet");
    expect(sharedErrorText(err("masternodes.shared_stage", { kind: "sharedStage", stage: "abandoned" }), ctx)).toContain("abandoned");
    expect(sharedErrorText(err("masternodes.shared_message", { kind: "sharedMessage", reason: "conflict", share: null }), ctx)).toContain("conflicts");
    expect(sharedErrorText(err("masternodes.unsupported", { kind: "unsupported", feature: "v24", field: null }), ctx)).not.toContain("{code}");
    expect(sharedErrorText(err("send.grant_exceeded"), ctx)).toBe("The amount changed. Check the figures again.");
    // Issue 1663: never the raw code.
    // The engine names only what is available (dw-app error/nested.rs).
    expect(sharedErrorText(err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 999_999_416 }), ctx)).toBe("This wallet doesn't have enough coins for this: 999999416 available.");
    expect(sharedErrorText(err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 999_999_416 }), { ...ctx, balance: () => "#.## tDASH" })).toContain("#.## tDASH available");
    expect(sharedErrorText(err("send.amount_exceeds_balance"), ctx)).toBe("This wallet doesn't have enough coins for this.");
    expect(sharedErrorText(err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 1000, available: 500 }), ctx)).toBe("This wallet doesn't have enough coins for this: 500 available.");
    expect(sharedErrorText(err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 1000, available: null }), ctx)).toBe("This wallet doesn't have enough coins for this.");
  });
});

describe("a session whose funding signature may be out", () => {
  it("never says nothing has left, and never advises Discard", () => {
    const out = { ...participantSession("funding_signed"), next: "copy" as const, discardable: false };
    expect(renderSession(out, NO_SENDS).row).toBe("signedOut");
    expect(renderSession({ ...out, discardable: true }, NO_SENDS).row).toBe("signLater");
    const w = { kind: "unvalued_inputs" as const, shares: [0], count: 1 };
    expect(warningText(w, out)).not.toContain("Discard");
    expect(warningText(w, out)).toContain("abandon");
    expect(warningText(w, { ...out, discardable: true })).toContain("Discard");
    expect(warningText(w, { ...out, abandonable: false }), "no Abandon to point at").toBeNull();
    expect(warningText(w, { ...participantSession("confirmed"), discardable: false })).toBeNull();
  });
});

describe("Abandon", () => {
  const catalog = flatten(en);
  const label = t("masternodes.shared.session.abandon");

  it("names the button by its own label in the signed-out line", () => {
    expect(String(catalog.get("masternodes.shared.row.signedOut")).match(/\{abandon\}/g)).toHaveLength(1);
    expect(label).toBe("Abandon");
    expect(signedOutText()).toContain(label);
    expect(signedOutText()).not.toContain("{abandon}");
  });

  it("is offered by the engine's rule: may be out, not settled, a reserved coin still held", () => {
    const out = participantSession("funding_signed");
    expect(canAbandon(out)).toBe(true);
    expect(canAbandon(participantSession("sent"))).toBe(true);
    expect(canAbandon({ ...out, discardable: true })).toBe(false);
    expect(canAbandon({ ...out, abandonable: false })).toBe(false);
    expect(canAbandon({ ...out, reserved: [] })).toBe(false);
    for (const stage of [{ kind: "confirmed", height: 1 }, { kind: "conflicted" }, { kind: "dead", reason: "inputs_spent" }] as const) expect(canAbandon({ ...out, stage })).toBe(false);
    expect(canAbandon({ ...out, kind: "dissolve_together" })).toBe(false);
    for (const k of ["invited", "draft", "signing", "combined", "confirmed", "dead"] as const) expect(canAbandon(participantSession(k)), k).toBe(false);
  });

  it("reads a refusal for want of a coin as the wallet's own transaction coming first", () => {
    const refusal = (stage: string) => ({ code: "masternodes.shared_stage", message: "m", data: { kind: "sharedStage", stage } });
    expect(abandonNeedsOwnFirst(refusal("sent"))).toBe(true);
    expect(abandonNeedsOwnFirst(refusal("funding_signed"))).toBe(true);
    expect(abandonNeedsOwnFirst(refusal("conflicted"))).toBe(false);
    expect(abandonNeedsOwnFirst({ code: "send.grant_exceeded", message: "m", data: null })).toBe(false);
    expect(abandonNeedsOwnFirst(new Error("x"))).toBe(false);
  });

  it("reads an abandoned session as its spend back, by state, and never says it didn't go out without a refusal", () => {
    const out = participantSession("funding_signed", { txid: "7e".repeat(32), discardable: false });
    const spend = (state: NonNullable<SharedSession["abandonSpend"]>["state"], patch: Partial<SharedSession> = {}): SharedSession => ({
      ...out,
      next: "nothing",
      abandonable: state === "refused" || state === "abandoned_in_activity",
      abandonCharge: state === "refused" || state === "abandoned_in_activity" ? 193 : null,
      resendAbandonCharge: state === "uncertain" || state === "in_history" ? 193 : null,
      abandonSpend: { txid: "a8".repeat(32), state, overdue: false, code: state === "refused" ? "send.broadcast_rejected" : null },
      ...patch,
    });
    const refused = (code: string) => (code === "send.broadcast_rejected" ? "The network refused it." : null);
    expect(renderSession(spend("uncertain"), S5_SLICE)).toMatchObject({ row: "abandoning", copy: false, primary: null, known: true });
    expect(spendBackLine(spend("uncertain"), refused)).toBe("The spend back to this wallet (a8a8a8a8) may already be on the network. The wallet couldn't confirm it went out.");
    expect(spendBackAction(spend("uncertain"))).toBe("resend");
    expect(spendBackLine(spend("refused"), refused)).toBe("The spend back to this wallet didn't go out: The network refused it.");
    expect(spendBackAction(spend("refused"))).toBe("tryAgain");
    expect(spendBackLine(spend("in_history"), refused)).toBe("Abandoning: waiting for the spend back (a8a8a8a8) to confirm. Your coins are still reserved.");
    expect(spendBackAction(spend("in_history"))).toBe("resend");
    expect(spendBackAction(spend("abandoned_in_activity"))).toBe("abandonAgain");
    expect(spendBackAction(spend("legacy"))).toBeNull();
    const overdueLegacy = spend("legacy", { abandonable: true, abandonCharge: 193, abandonSpend: { txid: "a8".repeat(32), state: "legacy", overdue: true, code: null } });
    expect(spendBackAction(overdueLegacy), "an older version's spend, once overdue").toBe("abandonAgain");
    const sentAbandoned = coordinator({ kind: "sent" }, "nothing", { txid: "7e".repeat(32), discardable: false, lastError: "send.broadcast_rejected", abandonSpend: spend("refused").abandonSpend, abandonable: true, abandonCharge: 193 });
    expect(handoffLine(sentAbandoned, refused), "lastError is the spend back's").toBeNull();
    expect(renderSession(sentAbandoned, S5_SLICE).row).toBe("abandoning");
    expect(wayOutShown(sentAbandoned, "abandoning"), "the spend back's row has its own action").toBeNull();
    const a8 = "a8".repeat(32);
    const recorded = spend("in_history", { activityAbandonTxids: [a8] });
    expect(wayOutShown(recorded, "abandoning"), "Activity offers the spend back's exit").toBe("collapsed");
    expect(wayOutTxids(recorded, "abandoning"), "routed to the spend back, not the registration").toEqual([a8]);
    expect(spendBackWayOut(recorded)).toBe("You can abandon this spend back in Activity. Once it's abandoned there, Abandon again here makes a new spend of the same coins.");
    const overdueRecorded = { ...recorded, abandonSpend: { ...recorded.abandonSpend!, overdue: true } };
    expect(wayOutShown(overdueRecorded, "abandoning"), "expanded once the spend back is overdue").toBe("expanded");
    // An older version's spend back the wallet recorded: no saved bytes, so no sheet action; Activity has both.
    const recordedLegacy = spend("in_history", { resendAbandonCharge: null, activityAbandonTxids: [a8], activityResendTxids: [a8] });
    expect(spendBackAction(recordedLegacy), "no sheet action").toBeNull();
    expect(wayOutShown(recordedLegacy, "abandoning"), "but Activity's exits are shown").toBe("collapsed");
    expect(wayOutTxids(recordedLegacy, "abandoning"), "once").toEqual([a8]);
    expect(spendBackWayOut(recordedLegacy)).toBe("Activity can send this spend back again or abandon it. Once it's abandoned there, Abandon again here makes a new spend of the same coins.");
    expect(spendBackWayOut(spend("in_history", { resendAbandonCharge: null, activityResendTxids: [a8] }))).toBe("Activity can send this spend back again.");
    const marked = spend("abandoned_in_activity", { activityAbandonTxids: [a8] });
    expect(spendBackWayOut(marked), "Activity's abandon didn't finish").toBe("Activity didn't finish abandoning this spend back. Open it there and abandon it again.");
    // A refused spend back is never recorded: Activity holds this wallet's own transaction spending the coins.
    const own = "0f".repeat(32);
    const blocked = spend("refused", { activityAbandonTxids: [own] });
    expect(wayOutTxids(blocked, "abandoning"), "routed to the own transaction").toEqual([own]);
    expect(spendBackWayOut(blocked)).toBe("First abandon this wallet's transaction that spends these coins in Activity, then choose Try again here.");
    expect(spendBackWayOut(spend("abandoned_in_activity", { activityAbandonTxids: [own] }))).toBe("First abandon this wallet's transaction that spends these coins in Activity, then choose Abandon again here.");
    expect(wayOutShown(spend("legacy"), "abandoning"), "nothing in Activity, no way out").toBeNull();
    expect(wayOutTxids(sentAbandoned, "sent"), "elsewhere the registration").toEqual(["7e".repeat(32)]);
    expect(wayOutShown({ ...sentAbandoned, abandonSpend: null, next: "wait" }, "sent")).toBe("collapsed");
    for (const state of ["uncertain", "in_history", "abandoned_in_activity", "legacy"] as const) {
      expect(spendBackLine(spend(state), refused), state).not.toMatch(/didn't go out/);
    }
    expect(renderSession({ ...spend("in_history"), stage: { kind: "conflicted" } }, S5_SLICE).row, "settled").toBe("conflicted");
  });

  it("offers no resend while a spend of the coins is in a block that isn't final, and shows the confirming spend back", () => {
    const confirming = (by: "abandon_tx" | "other_spend", confirmations: number) => ({ by, confirmations });
    const contested = coordinator({ kind: "sent" }, "nothing", { txid: "7e".repeat(32), discardable: false, confirming: confirming("other_spend", 2) });
    expect(renderSession(contested, S5_SLICE)).toEqual({ row: "contested", primary: null, copy: false, known: true });
    expect(t("masternodes.shared.row.contested", { count: 2 })).toBe("A transaction spending your reserved coins is in a block (2 confirmations). The wallet waits for a ChainLock to make it final.");
    const undone = { ...contested, next: "wait" as const, confirming: null };
    expect(renderSession(undone, S5_SLICE), "the block undone").toEqual({ row: "sent", primary: "resend", copy: false, known: true });
    const refusal = { code: "masternodes.shared_stage", message: "m", data: { kind: "sharedStage", stage: "conflicting" } };
    expect(sharedErrorText(refusal, { network: "testnet", dash: String })).toBe("A transaction spending this registration's coins is in a block, so it can't be sent again unless that block is undone.");
    expect(renderSession({ ...contested, confirming: null }, S5_SLICE).row, "before the read has the block").toBe("contested");
    expect(t("masternodes.shared.row.contestedPending")).toBe("Waiting for the network to settle this session's coins.");
    const participant = participantSession("funding_signed", { txid: "7e".repeat(32), discardable: false, next: "nothing", abandonable: false, abandonCharge: null, confirming: confirming("other_spend", 1) });
    expect(renderSession(participant, S5_SLICE)).toEqual({ row: "contested", primary: null, copy: false, known: true });
    expect(wayOutShown(participant, "contested"), "Activity's abandon stays offered").toBe("collapsed");

    const a8 = "a8".repeat(32);
    const own = participantSession("funding_signed", { txid: "7e".repeat(32), discardable: false, next: "nothing", abandonSpend: { txid: a8, state: null, overdue: false, code: null }, confirming: confirming("abandon_tx", 1) });
    expect(renderSession(own, S5_SLICE).row).toBe("abandoning");
    expect(spendBackLine(own, () => null)).toBe("Abandoning: the spend back is in a block (1 confirmation). Your coins stay reserved until a ChainLock makes it final.");
    expect(spendBackLine({ ...own, confirming: confirming("abandon_tx", 2) }, () => null), "the mined spend back may be an earlier one").not.toContain("a8a8a8a8");
    expect(spendBackLine({ ...own, confirming: confirming("other_spend", 3) }, () => null)).toBe("A transaction spending your reserved coins is in a block (3 confirmations). The wallet waits for a ChainLock to make it final.");
    expect(spendBackLine({ ...own, confirming: null }, () => null), "nothing in a block").toBeNull();
  });

  it("reads the Network fee row's value without repeating its label", () => {
    const dash = (d: number) => `${(d / 1e8).toFixed(8)} tDASH`;
    const coord = coordinator({ kind: "draft" }, "copy", { fee: 1_000 });
    expect(feeRowValue(coord, dash, "Alice")).toBe("0.00001000 tDASH, paid by you");
    expect(feeRowValue(participantSession("draft", { fee: 1_000 }), dash, "Alice")).toBe("Paid by Alice");
    expect(feeRowValue({ ...coord, fee: null }, dash, "Alice")).toBeNull();
  });

  it("offers Abandon only while the recovery read lists it", () => {
    const out = participantSession("funding_signed", { txid: "7e".repeat(32), discardable: false });
    expect(out.abandonCharge, "one reserved coin spent whole").toBe(19_300);
    expect(canAbandon(out)).toBe(true);
    expect(canAbandon({ ...out, abandonCharge: null }), "no Abandon listed").toBe(false);
  });
});

describe("unreadable sessions in progress", () => {
  const row = { id: "a".repeat(64), code: "AAAAAA", kind: "registration" as const, role: "participant" as const, discardable: false, abandonable: false, abandonCharge: null, reserved: ["x-0"], updatedAt: 1 };
  it("lists one it may discard or one still holding coins, and drops one whose locks were released", () => {
    expect(unreadableInProgress([row])).toHaveLength(1);
    expect(unreadableInProgress([{ ...row, discardable: true, reserved: [] }])).toHaveLength(1);
    expect(unreadableInProgress([{ ...row, reserved: [] }])).toEqual([]);
    expect(unreadableInProgress(undefined)).toEqual([]);
  });
});

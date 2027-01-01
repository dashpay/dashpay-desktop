import { describe, expect, it } from "vitest";
import { earlierPayment, kindFrom, mayStandInTheWay, publishedKinds, startKind, tipName, TipPending, verifyTip, type Published } from "./tips";

const all: Published = { core: "yCore", platform: "tdash1platform", shielded: "tdash1zshielded" };
const none: Published = { core: null, platform: null, shielded: null };

describe("which published address a payment to a username pays", () => {
  it("each balance pays the address of its own kind, Mixed the Dash one", () => {
    expect(kindFrom("core", all)).toBe("core");
    expect(kindFrom("mixed", all)).toBe("core");
    expect(kindFrom("shielded", all)).toBe("shielded");
    expect(kindFrom("platform", all)).toBe("platform");
  });

  it("a balance whose kind is not published pays none", () => {
    const shieldedOnly = { ...none, shielded: all.shielded };
    expect(kindFrom("mixed", shieldedOnly)).toBeNull();
    expect(kindFrom("platform", shieldedOnly)).toBeNull();
    expect(kindFrom("shielded", shieldedOnly)).toBe("shielded");
  });

  it("the Dash wallet pays their Shielded address when they publish no Dash one", () => {
    expect(kindFrom("core", { ...none, shielded: all.shielded })).toBe("shielded");
    expect(kindFrom("core", { ...none, shielded: all.shielded, platform: all.platform })).toBe("shielded");
    expect(kindFrom("core", { ...none, platform: all.platform })).toBeNull();
  });

  it("Shielded pays their Dash address when they publish no Shielded one", () => {
    expect(kindFrom("shielded", { ...none, core: all.core })).toBe("core");
    expect(kindFrom("shielded", { ...none, core: all.core, platform: all.platform })).toBe("core");
    expect(kindFrom("shielded", { ...none, platform: all.platform })).toBeNull();
  });

  it("starts on Shielded while its balance holds funds", () => {
    expect(startKind(all, { core: 5, shielded: 1, platform: 9 })).toBe("shielded");
  });

  it("starts on the first published address whose balance holds funds", () => {
    expect(startKind(all, { core: 5, shielded: 0, platform: 9 })).toBe("core");
    expect(startKind(all, { core: 0, shielded: 0, platform: 9 })).toBe("platform");
    expect(startKind({ ...all, core: null }, { core: 5, shielded: 0, platform: 9 })).toBe("platform");
  });

  it("with no funded balance starts on the first published address, Shielded first", () => {
    expect(startKind(all, { core: 0, shielded: 0, platform: 0 })).toBe("shielded");
    expect(startKind({ ...none, shielded: all.shielded }, { core: 5, shielded: 0, platform: 0 })).toBe("shielded");
    expect(startKind({ ...all, shielded: null }, { core: 0, shielded: 7, platform: 0 })).toBe("core");
  });

  it("waits for a balance that could decide", () => {
    expect(startKind(all, { core: 5, shielded: undefined, platform: 9 })).toBeUndefined();
    expect(startKind(all, { core: undefined, shielded: 0, platform: 9 })).toBeUndefined();
    expect(startKind({ ...all, shielded: null }, { core: 5, shielded: undefined, platform: undefined })).toBe("core");
  });

  it("starts on an address the balance picked already pays at once, whenever they publish one", () => {
    const kinds = ["core", "shielded", "platform"] as const;
    const pays = { core: ["core", "shielded"], mixed: ["core"], shielded: ["shielded"], platform: ["platform"] } as const;
    for (const published of [1, 2, 3, 4, 5, 6, 7])
      for (const funded of [0, 1, 2, 3, 4, 5, 6, 7])
        for (const picked of ["core", "mixed", "shielded", "platform"] as const) {
          const p = Object.fromEntries(kinds.map((k, i) => [k, published & (1 << i) ? all[k] : null])) as unknown as Published;
          const funds = Object.fromEntries(kinds.map((k, i) => [k, funded & (1 << i) ? 5 : 0])) as Record<(typeof kinds)[number], number>;
          const kind = startKind(p, funds, picked)!;
          expect(p[kind], `${published} ${funded} ${picked}`).toBeTruthy();
          const can = publishedKinds(p).some((k) => (pays[picked] as readonly string[]).includes(k));
          expect((pays[picked] as readonly string[]).includes(kind), `${published} ${funded} ${picked}`).toBe(can);
          // Where the picked balance pays it anyway, nothing else changes.
          const before = startKind(p, funds)!;
          if ((pays[picked] as readonly string[]).includes(before)) expect(kind).toBe(before);
        }
  });

  it("with a balance picked waits only for one that could change the address", () => {
    const kinds = ["core", "shielded", "platform"] as const;
    for (const published of [1, 2, 3, 4, 5, 6, 7])
      for (const picked of ["core", "mixed", "shielded", "platform"] as const)
        for (let read = 0; read < 27; read++) {
          const p = Object.fromEntries(kinds.map((k, i) => [k, published & (1 << i) ? all[k] : null])) as unknown as Published;
          const seen = kinds.map((_, i) => [0, 5, undefined][Math.floor(read / 3 ** i) % 3]);
          const ends = new Set([0, 1, 2, 3, 4, 5, 6, 7].map((funded) => startKind(p, Object.fromEntries(kinds.map((k, i) => [k, seen[i] ?? (funded & (1 << i) ? 5 : 0)])) as Record<(typeof kinds)[number], number>, picked)));
          const kind = startKind(p, Object.fromEntries(kinds.map((k, i) => [k, seen[i]])) as Record<(typeof kinds)[number], number | undefined>, picked);
          expect(kind, `${published} ${picked} ${seen}`).toBe(ends.size === 1 ? [...ends][0] : undefined);
        }
    // Chosen coins pay the Shielded address whatever the Platform balance holds.
    expect(startKind({ ...all, core: null }, { core: 1, shielded: 0, platform: undefined }, "core")).toBe("shielded");
    // Their Dash address is public: it is not taken before the Shielded balance is read.
    expect(startKind(all, { core: 1, shielded: undefined, platform: 0 }, "core")).toBeUndefined();
    expect(startKind(all, { core: 1, shielded: 5, platform: undefined }, "core")).toBe("shielded");
  });

  it("nothing published is no payment by username", () => {
    expect(startKind(none, { core: 5, shielded: 5, platform: 5 })).toBeNull();
    expect(publishedKinds(none)).toEqual([]);
  });

  it("names the payee by the verified username, or the identity's short form", () => {
    expect(tipName({ identity: "MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm", username: "mallory" })).toBe("@mallory");
    expect(tipName({ identity: "MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm", username: null })).not.toContain("@");
  });
});

describe("what holds a payment to a username beside the engine's own check", () => {
  const to = "tdash1zalice";
  const none = { active: true, held: "0", unresolvedSpends: [], unrecordedSpends: [], pendingShields: [] };
  const lock = { txid: "ab".repeat(32), duffs: 1000, proved: false, consumptionUnknown: true };
  const cases = {
    "a held Shielded spend": { ...none, held: "5" },
    "an unresolved Shielded spend": { ...none, unresolvedSpends: [{ activityId: "a", transition: "b", attempts: 1 }] },
    "a Shielded spend whose record was lost": { ...none, unrecordedSpends: [{ activityId: "a", since: 1 }] },
  };

  it("holds a payment from the Dash wallet for each of them, and for no payment the engine asks about", () => {
    for (const [name, status] of Object.entries(cases)) expect(earlierPayment(status), name).toBe(true);
    expect(earlierPayment(none)).toBe(false);
    const paid = { ...none, pendingShields: [lock, { ...lock, recipient: to, used: true }, { ...lock, recipientUnavailable: true }] };
    expect(earlierPayment(paid)).toBe(false);
  });

  it("waits for the engine's word only on an open payment to the same address or username that was not answered for", () => {
    const status = (p: object) => ({ pendingShields: [{ ...lock, ...p }] });
    const user = { identity: "alice", username: "alice", displayName: null, avatarUrl: null };
    expect(mayStandInTheWay(status({ recipient: to }), to)).toBe(true);
    expect(mayStandInTheWay(status({ recipient: "tdash1zold", recipientUser: user }), to, { identity: "alice" })).toBe(true);
    expect(mayStandInTheWay(status({ recipient: "tdash1zold", recipientUser: user }), to)).toBe(false);
    expect(mayStandInTheWay(status({ recipient: "tdash1zbob" }), to, { identity: "alice" })).toBe(false);
    expect(mayStandInTheWay(status({ recipient: to, used: true, said: { arrived: false, at: 1 } }), to)).toBe(false);
    expect(mayStandInTheWay({ pendingShields: [lock] }, to)).toBe(false);
    // To someone, as far as the app can tell.
    expect(mayStandInTheWay(status({ recipientUnavailable: true }), to)).toBe(true);
  });
});

describe("a username's address the wallet chose, as the payment to it is authorized", () => {
  const shielded = "tdash1z" + "p".repeat(76);
  const tip = { walletId: "w", identity: "mallory", username: "mallory", kind: "core" as const, address: "yDash", chosen: true };
  const status = { active: true, held: "0", unresolvedSpends: [], unrecordedSpends: [], pendingShields: [] };
  const api = (over: { published?: string | null; routes?: () => Promise<unknown>; status?: () => Promise<unknown>; earlier?: () => Promise<unknown> } = {}) => ({
    dashpayTipAddresses: async () => ({ revision: "1", core: "yDash", platform: null, shielded: over.published === undefined ? shielded : over.published }) as never,
    shieldedStatus: (over.status ?? (async () => status)) as never,
    sendRoutes: (over.routes ?? (async () => [])) as never,
    earlierPayments: (over.earlier ?? (async () => [])) as never,
  });

  it("is paid only while no payment to them from either balance is open, or where Shielded isn't used", async () => {
    await expect(verifyTip(api(), "w", tip, "yDash")).resolves.toBeUndefined();
    await expect(verifyTip(api({ published: null, status: () => Promise.reject(new Error("offline")) }), "w", tip, "yDash")).resolves.toBeUndefined();
    await expect(verifyTip(api({ status: async () => ({ ...status, active: false }) }), "w", tip, "yDash")).resolves.toBeUndefined();
    const open = { txid: "c0", duffs: 1, proved: true, consumptionUnknown: true, recipientUser: { identity: "mallory" } };
    for (const over of [
      { earlier: async () => [{ txid: "c0", duffs: 1, state: "warn" }] },
      { earlier: async () => [{ txid: "c0", duffs: 1, state: "warn" }], status: async () => ({ ...status, active: false }) },
      { status: async () => ({ ...status, held: "1" }) },
      { status: async () => ({ ...status, account: "binding" }) },
      { status: async () => ({ ...status, pendingShields: [open] }) },
    ]) await expect(verifyTip(api(over), "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
  });

  it("asks nothing of Shielded's status where a scan went through it on this device and nothing was ever used, and all else as before", async () => {
    const info = (used: boolean | null, over: object = {}) => ({ shieldedSyncInfo: (async () => ({ active: true, lookedBefore: true, used, ...over })) as never });
    const never = () => new Promise<never>(() => undefined);
    const earlier = async () => [{ txid: "c0", duffs: 1, state: "warn" }];
    const open = (kind: string) => async () => [{ recipient: "yDash", state: { kind } }];
    await expect(verifyTip({ ...api({ status: never }), ...info(false) }, "w", tip, "yDash")).resolves.toBeUndefined();
    for (const over of [{ earlier }, { earlier: () => Promise.reject(new Error("offline")) }, { routes: open("moving") }, { routes: open("ready") }, { routes: () => Promise.reject(new Error("offline")) }])
      await expect(verifyTip({ ...api({ status: never, ...over }), ...info(false) }, "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
    const held = async () => ({ ...status, held: "1" });
    for (const used of [info(true), info(null), info(false, { lookedBefore: false }), info(false, { lookedBefore: undefined }), info(false, { active: false }), { shieldedSyncInfo: (() => Promise.reject(new Error("offline"))) as never }])
      await expect(verifyTip({ ...api({ status: held }), ...used }, "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
    // Before that scan, where the user set under Advanced what pays them, and only where nothing was recorded here.
    const early = (used: boolean) => ({ ...api({ status: held }), ...info(used, { lookedBefore: false }) });
    await expect(verifyTip(early(false), "w", { ...tip, byAdvanced: true }, "yDash")).resolves.toBeUndefined();
    await expect(verifyTip(early(true), "w", { ...tip, byAdvanced: true }, "yDash")).rejects.toBeInstanceOf(TipPending);
    await expect(verifyTip({ ...early(false), earlierPayments: earlier as never }, "w", { ...tip, byAdvanced: true }, "yDash")).rejects.toBeInstanceOf(TipPending);
    // Read as the payment is authorized, not before: used since then, its status is asked.
    let now = false;
    const since = { ...api({ status: held }), shieldedSyncInfo: (async () => ({ active: true, lookedBefore: true, used: now })) as never };
    await expect(verifyTip(since, "w", tip, "yDash")).resolves.toBeUndefined();
    now = true;
    await expect(verifyTip(since, "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
  });

  it("is not paid while a two-step payment to it is under way, or that can't be read, whatever else they publish", async () => {
    const route = (kind: string, recipient = "yDash") => async () => [{ recipient, state: { kind } }];
    for (const published of [undefined, null]) {
      for (const routes of [route("moving"), route("ready"), () => Promise.reject(new Error("offline"))]) {
        await expect(verifyTip(api({ published, routes }), "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
        await expect(verifyTip(api({ published, routes }), "w", { ...tip, chosen: false }, "yDash")).resolves.toBeUndefined();
      }
      for (const routes of [route("sent"), route("cancelled"), route("moving", "yOther")]) await expect(verifyTip(api({ published, routes }), "w", tip, "yDash")).resolves.toBeUndefined();
    }
  });

  it("is not paid while that can't be read; one the user picked is not held", async () => {
    const offline = () => Promise.reject(new Error("offline"));
    for (const over of [{ earlier: offline }, { status: offline }]) {
      await expect(verifyTip(api(over), "w", tip, "yDash")).rejects.toBeInstanceOf(TipPending);
      await expect(verifyTip(api(over), "w", { ...tip, chosen: false }, "yDash")).resolves.toBeUndefined();
    }
  });

  it("is not paid with a balance picked before them while a two-step payment to it is open", async () => {
    const before = { ...tip, chosen: false, before: true };
    const offline = () => Promise.reject(new Error("offline"));
    const route = async () => [{ recipient: "yDash", state: { kind: "moving" } }];
    for (const routes of [route, offline]) await expect(verifyTip(api({ routes }), "w", before, "yDash")).rejects.toBeInstanceOf(TipPending);
    for (const read of [undefined, offline, async () => ({ ...status, held: "1" }), () => new Promise(() => undefined)])
      await expect(verifyTip(api({ status: read }), "w", before, "yDash")).resolves.toBeUndefined();
  });

});

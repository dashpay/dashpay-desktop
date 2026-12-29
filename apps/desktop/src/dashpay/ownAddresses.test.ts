// The addresses an own profile publishes that aren't the wallet's: what the engine reports, one update
// that puts the wallet's own back, and a choice to keep them that holds for those addresses only.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import type { TipAddresses, TipKindName } from "../api/generated/types";
import { IDENTITY } from "../fixture/dashpay";
import { installFixture } from "../fixture/index";
import { FIXTURE_WALLET_ID } from "../fixture/scenarios";
import { GrantModel } from "../tools/grant";
import { keep, notKept, putOwnBack, readUnowned, unownedKinds, type UnownedAddresses } from "./ownAddresses";

const refusal = (code: string) => ({ code, message: "", data: null });
const OTHER: TipAddresses = { revision: "3", core: "y" + "x".repeat(33), platform: "tdash1" + "z".repeat(38), shielded: null };

describe("addresses in an own profile that aren't the wallet's", () => {
  let backend: IpcBackend;
  let fixture: ReturnType<typeof installFixture>;

  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
    fixture = installFixture({ scenario: "dashpay-registered" });
    backend = new IpcBackend("fixture");
  });
  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  function publish(kinds: TipKindName[]) {
    const dp = fixture.world.dashpay!;
    dp.tips![IDENTITY.alice] = { ...OTHER };
    dp.unowned = { [IDENTITY.alice]: kinds };
  }

  const read = async () => readUnowned(backend, FIXTURE_WALLET_ID, await backend.identities(FIXTURE_WALLET_ID));

  it("are none while every published address is the wallet's", async () => {
    expect(await read()).toEqual({ found: [], unread: false });
    publish([]);
    expect(await read()).toEqual({ found: [], unread: false });
  });

  it("are replaced by the wallet's own in one update", async () => {
    publish(["core", "platform"]);
    const [found] = (await read()).found;
    expect(found).toMatchObject({ identity: IDENTITY.alice, username: "alice" });
    expect(unownedKinds(found.addresses)).toEqual(["core", "platform"]);

    const grants = new GrantModel(backend);
    const replace = vi.spyOn(backend, "dashpayReplaceTipAddresses");
    const done = putOwnBack(backend, grants, FIXTURE_WALLET_ID, found);
    void done.catch(() => null);
    await vi.waitFor(() => expect(grants.pending !== null || replace.mock.calls.length > 0).toBe(true));
    if (grants.pending) expect(await grants.submit("demo")).toBe(true);
    expect(await done).toBe("all");
    expect(replace).toHaveBeenCalledOnce();
    const now = fixture.world.dashpay!.tips![IDENTITY.alice];
    expect(now.revision).toBe("4");
    expect([now.core, now.platform]).not.toContain(OTHER.core);
    expect(now.platform).not.toBe(OTHER.platform);
    expect(await read()).toEqual({ found: [], unread: false });
  });

  async function putBack(found: UnownedAddresses, how: "some" | "all" = "all") {
    const grants = new GrantModel(backend);
    const replace = vi.spyOn(backend, "dashpayReplaceTipAddresses").mockClear();
    const done = putOwnBack(backend, grants, FIXTURE_WALLET_ID, found);
    void done.catch(() => null);
    await vi.waitFor(() => expect(grants.pending !== null || replace.mock.calls.length > 0).toBe(true));
    if (grants.pending) await grants.submit("demo");
    expect(await done).toBe(how);
    return replace.mock.calls[0][2];
  }

  it("come off the profile where the wallet has no address of that kind ready", async () => {
    publish(["core", "platform"]);
    const [found] = (await read()).found;
    const preview = backend.dashpayPreviewTipAddress;
    vi.spyOn(backend, "dashpayPreviewTipAddress").mockImplementation((w, i, kind) => (kind === "core" ? Promise.reject(refusal("gap_limit")) : preview(w, i, kind)));
    const changes = await putBack(found);
    expect(changes.map((c) => [c.kind, c.address === null])).toEqual([["core", true], ["platform", false]]);
    expect(await read()).toEqual({ found: [], unread: false });

    publish(["core"]);
    expect(await putBack((await read()).found[0])).toEqual([{ revision: OTHER.revision, kind: "core", address: null }]);
    expect(fixture.world.dashpay!.tips![IDENTITY.alice]).toMatchObject({ core: null, platform: OTHER.platform });
  });

  it.each(["platform.timeout", "storage", "internal", "shielded.not_synced", "platform.feature_off"])(
    "stay for the next try when the wallet's own fails with %s, and hold back no other",
    async (code) => {
      publish(["core", "platform"]);
      const [found] = (await read()).found;
      const preview = backend.dashpayPreviewTipAddress;
      const failure = refusal(code);
      vi.spyOn(backend, "dashpayPreviewTipAddress").mockImplementation((w, i, kind) => (kind === "platform" ? Promise.reject(failure) : preview(w, i, kind)));
      expect((await putBack(found, "some")).map((c) => c.kind)).toEqual(["core"]);
      expect(fixture.world.dashpay!.tips![IDENTITY.alice].platform).toBe(OTHER.platform);
      const [left] = (await read()).found;
      expect(unownedKinds(left.addresses)).toEqual(["platform"]);

      vi.spyOn(backend, "dashpayPreviewTipAddress").mockRejectedValue(failure);
      await expect(putOwnBack(backend, new GrantModel(backend), FIXTURE_WALLET_ID, left)).rejects.toBe(failure);
      expect(fixture.world.dashpay!.tips![IDENTITY.alice].platform).toBe(OTHER.platform);
    },
  );

  it.each(["dashpayPreviewTipAddress", "grantRequest"] as const)("ask and publish nothing once Home is left during %s", async (step) => {
    publish(["core"]);
    const [found] = (await read()).found;
    const grants = new GrantModel(backend);
    let answer = () => {};
    const run = backend[step].bind(backend) as (...args: unknown[]) => Promise<unknown>;
    const waited = vi.spyOn(backend, step as "grantRequest").mockImplementation(async (...args) => {
      await new Promise<void>((done) => (answer = done));
      return (await run(...args)) as never;
    });
    const authorize = vi.spyOn(backend, "authorize");
    const replace = vi.spyOn(backend, "dashpayReplaceTipAddresses");
    const put = putOwnBack(backend, grants, FIXTURE_WALLET_ID, found);
    await vi.waitFor(() => expect(waited).toHaveBeenCalled());
    grants.cancel();
    answer();
    expect(await put).toBe("cancelled");
    expect(grants.pending).toBeNull();
    expect(authorize).not.toHaveBeenCalled();
    expect(replace).not.toHaveBeenCalled();
    expect(fixture.world.dashpay!.tips![IDENTITY.alice].core).toBe(OTHER.core);
  });

  it("are not handed out again by Receive once they are published", async () => {
    publish(["core"]);
    await putBack((await read()).found[0]);
    const { core } = fixture.world.dashpay!.tips![IDENTITY.alice];
    expect((await backend.nextReceiveAddress(FIXTURE_WALLET_ID, null)).address).not.toBe(core);
  });

  it("are found for one identity when another can't be read, which keeps what was found before", async () => {
    const none: TipAddresses = { revision: "", core: null, platform: null, shielded: null };
    const two = [{ identity: "a", mainName: "alice" }, { identity: "b", mainName: null }];
    let down = "";
    const api = { dashpayUnownedTipAddresses: async (_: string, id: string) => {
      if (id === down) throw new Error("offline");
      return id === "a" ? OTHER : { ...none, core: "yb" };
    } };
    const first = await readUnowned(api, "w", two);
    expect([first.found.length, first.unread]).toEqual([2, false]);
    down = "a";
    expect(await readUnowned(api, "w", two, first)).toEqual({ found: [first.found[1], first.found[0]].sort((x, y) => x.identity.localeCompare(y.identity)), unread: true });
    expect((await readUnowned(api, "w", two)).found.map((u) => u.identity)).toEqual(["b"]);
  });

  it("stay kept one by one, for that wallet and identity", async () => {
    const found = { identity: "id", username: null, addresses: OTHER };
    expect(notKept("w", found)).toEqual(found);
    keep("w", found);
    expect(notKept("w", found)).toBeNull();
    // Only some of them can be judged now.
    expect(notKept("w", { ...found, addresses: { ...OTHER, core: null } })).toBeNull();
    expect(notKept("other wallet", found)).toEqual(found);
    expect(notKept("w", { ...found, identity: "another" })).not.toBeNull();
    // A kept one is neither named nor replaced with a new one.
    const later = notKept("w", { ...found, addresses: { ...OTHER, core: "yanother" } })!;
    expect(unownedKinds(later.addresses)).toEqual(["core"]);
  });
});

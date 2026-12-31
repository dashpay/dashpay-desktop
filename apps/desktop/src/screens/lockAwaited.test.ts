// A payment InstantSend had locked before the update to this version: until the app hears of the lock again its details
// say why it can't be abandoned, and that this ends.

import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import type { TxDetailExtrasInfo } from "../api/generated/types";
import { installFixture, type FixtureHandle } from "../fixture/index";
import { FIXTURE_WALLET_ID as W, LOCK_AWAITED_TXID as TXID } from "../fixture/scenarios";
import { en } from "../i18n/en";
import { LockAwaitedLine } from "./TxDetailSheet";

const TEXT = en.activity.abandon.lockAwaited.replace(/'/g, "&#x27;");
const line = (x: Pick<TxDetailExtrasInfo, "lockAwaited"> | undefined) => renderToStaticMarkup(createElement(LockAwaitedLine, { x }));

let fixture: FixtureHandle;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  fixture = installFixture({ scenario: "lock-awaited" });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("the line of a payment locked before the update", () => {
  it("shows while the app waits for the lock, and Abandon isn't offered", async () => {
    const x = await cmd.txDetailExtras(W, TXID);
    expect(x).toMatchObject({ lockAwaited: true, canAbandon: false });
    expect(line(x)).toContain(TEXT);
    await expect(cmd.abandonTransaction(W, TXID)).rejects.toMatchObject({ data: { refusal: "lockAwaited" } });
  });

  it("goes by itself once the lock is back", async () => {
    fixture.world.send.lockAwaited = [];
    expect(line(await cmd.txDetailExtras(W, TXID))).toBe("");
    expect(line(undefined)).toBe("");
  });
});

// The fixture's private notes and tax categories behave as dw-appdb's `tx_notes`: one row per
// transaction, a row with neither note nor category gone, an import that never replaces a note.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import { installFixture } from "./index";
import { FIXTURE_WALLET_ID } from "./scenarios";

beforeEach(() => vi.stubGlobal("window", globalThis));
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const TX1 = "1".repeat(64);
const TX2 = "2".repeat(64);

describe("tx notes (fixture, as the engine)", () => {
  it("keeps a note and a category in one row and drops an empty row", async () => {
    installFixture({ scenario: "funded" });
    await cmd.setTxNote(FIXTURE_WALLET_ID, TX1, "  fixture: lunch  ");
    await cmd.setTxTaxCategory(FIXTURE_WALLET_ID, TX1, "expense");
    expect(await cmd.txNotes(FIXTURE_WALLET_ID)).toMatchObject([{ txid: TX1, note: "fixture: lunch", category: "expense" }]);
    await cmd.setTxNote(FIXTURE_WALLET_ID, TX1, null);
    await cmd.setTxTaxCategory(FIXTURE_WALLET_ID, TX1, null);
    expect(await cmd.txNotes(FIXTURE_WALLET_ID)).toEqual([]);
  });

  it("imports only where no note is stored, and refuses a whole batch with a bad txid", async () => {
    installFixture({ scenario: "funded" });
    await cmd.setTxNote(FIXTURE_WALLET_ID, TX1, "fixture: newer");
    expect(
      await cmd.importTxNotes(FIXTURE_WALLET_ID, [
        { txid: TX1, note: "fixture: older" },
        { txid: TX2, note: "fixture: moved" },
        { txid: TX2, note: "fixture: moved" },
      ]),
    ).toEqual(["kept", "imported", "same"]);
    await expect(cmd.importTxNotes(FIXTURE_WALLET_ID, [{ txid: TX1.toUpperCase().replace(/1/g, "A"), note: "x" }])).rejects.toBeTruthy();
    expect((await cmd.txNotes(FIXTURE_WALLET_ID)).map((n) => [n.txid, n.note])).toEqual([
      [TX1, "fixture: newer"],
      [TX2, "fixture: moved"],
    ]);
  });
});

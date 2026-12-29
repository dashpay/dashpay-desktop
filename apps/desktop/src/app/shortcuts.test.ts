import { describe, expect, it } from "vitest";
import { available, defaultShortcuts, moveShortcut, moveShortcutTo, placeShortcut, SHORTCUTS, shownShortcuts, withShortcuts, type ShortcutContext, backupTileSlot, keepsTile, selectedSlot, type ShortcutId } from "./shortcuts";

const base: ShortcutContext = { compact: false, walletConnect: false, joined: false, canLock: false, shielded: false };
const phone: ShortcutContext = { ...base, compact: true };
const everything: ShortcutContext = { compact: true, walletConnect: true, joined: true, canLock: true, shielded: true };

describe("Home's shortcuts", () => {
  it("shows what the bar always showed to a wallet that chose nothing", () => {
    expect(shownShortcuts(undefined, base)).toEqual(["receive", "send", "transfer", "backup"]);
    expect(shownShortcuts(undefined, phone)).toEqual(["receive", "send", "scan", "transfer"]);
    expect(shownShortcuts([], phone)).toEqual(defaultShortcuts(true));
  });

  it("offers a destination only where this build and this wallet have it", () => {
    expect(available(base)).not.toContain("walletConnect");
    expect(available(base)).not.toContain("payContact");
    expect(available(base)).not.toContain("lock");
    expect(available(everything)).toEqual(SHORTCUTS.map((s) => s.id));
  });

  it("offers CoinJoin on a phone only to a wallet that asked for it or placed it, and always in a window", () => {
    expect(available({ ...phone, coinJoin: false })).not.toContain("coinJoin");
    expect(available({ ...phone, coinJoin: true })).toContain("coinJoin");
    expect(available(base)).toContain("coinJoin");
    expect(available({ ...phone, coinJoin: true, trezor: true })).not.toContain("coinJoin");
  });

  it("offers Swap on every network (off mainnet its page is a preview)", () => {
    expect(available(phone)).toContain("swap");
  });

  it("keeps the saved order and fills a slot whose destination is gone from the defaults", () => {
    expect(shownShortcuts(["walletConnect", "activity", "lock", "coinJoin"], everything)).toEqual(["walletConnect", "activity", "lock", "coinJoin"]);
    // WalletConnect off, Lock unavailable (no passphrase): their slots take the next defaults.
    expect(shownShortcuts(["walletConnect", "activity", "lock", "coinJoin"], phone)).toEqual(["activity", "coinJoin", "receive", "send"]);
  });

  it("opens a saved Gift cards shortcut as Stores, where gift cards are, once", () => {
    expect(shownShortcuts(["explore", "activity"], base)).toEqual(["stores", "activity", "receive", "send"]);
    expect(shownShortcuts(["explore", "stores", "activity"], base)).toEqual(["stores", "activity", "receive", "send"]);
  });

  it("skips ids this build does not know (a newer build's, a removed one) and duplicates", () => {
    expect(shownShortcuts(["aNewerBuildsId", "activity", "activity", "toString", "__proto__"], base)).toEqual(["activity", "receive", "send", "transfer"]);
  });

  it("puts a destination in a slot, swapping it with the slot it was in", () => {
    const bar = ["receive", "send", "scan", "transfer"] as const;
    expect(placeShortcut(bar, 1, "coinJoin")).toEqual(["receive", "coinJoin", "scan", "transfer"]);
    expect(placeShortcut(bar, 0, "transfer")).toEqual(["transfer", "send", "scan", "receive"]);
    expect(placeShortcut(bar, 2, "scan")).toEqual([...bar]);
  });

  it("moves a slot one place, and not past either end", () => {
    const bar = ["receive", "send", "scan", "transfer"] as const;
    expect(moveShortcut(bar, 1, -1)).toEqual(["send", "receive", "scan", "transfer"]);
    expect(moveShortcut(bar, 3, 1)).toEqual([...bar]);
    expect(moveShortcut(bar, 0, -1)).toEqual([...bar]);
  });

  it("saves per wallet, and Reset removes only that wallet's entry", () => {
    const map = withShortcuts({ other: ["activity"] }, "w", ["lock", "send", "scan", "receive"]);
    expect(map).toEqual({ other: ["activity"], w: ["lock", "send", "scan", "receive"] });
    expect(withShortcuts(map, "w", null)).toEqual({ other: ["activity"] });
  });

  it("drops removed wallets' bars only when the map would hold more than the settings keep", () => {
    const full = Object.fromEntries(Array.from({ length: 256 }, (_, i) => [`gone${i}`, ["send"]]));
    expect(Object.keys(withShortcuts(full, "gone0", ["scan"], ["w"]))).toHaveLength(256);
    const pruned = withShortcuts(full, "w", ["scan"], ["w", "gone7"]);
    expect(pruned).toEqual({ w: ["scan"], gone7: ["send"] });
  });
});

describe("moveShortcutTo", () => {
  it("takes a shortcut to another slot, the ones between moving over", () => {
    const bar = ["receive", "send", "scan", "transfer"] as const;
    expect(moveShortcutTo(bar, 0, 2)).toEqual(["send", "scan", "receive", "transfer"]);
    expect(moveShortcutTo(bar, 3, 0)).toEqual(["transfer", "receive", "send", "scan"]);
    expect(moveShortcutTo(bar, 1, 1)).toEqual([...bar]);
    expect(moveShortcutTo(bar, 1, 9)).toEqual([...bar]);
  });
});

describe("a phone's Back up tile", () => {
  it("covers Send wherever the user put it, else the last slot, never Receive", () => {
    expect(backupTileSlot(["receive", "send", "scan", "transfer"])).toBe(1);
    expect(backupTileSlot(["send", "receive", "scan", "transfer"])).toBe(0);
    expect(backupTileSlot(["receive", "scan", "transfer", "send"])).toBe(3);
    expect(backupTileSlot(["receive", "scan", "transfer", "activity"])).toBe(3);
    expect(backupTileSlot(["scan", "transfer", "activity", "receive"])).toBe(2);
    expect(backupTileSlot(["receive"])).toBe(-1);
    expect(backupTileSlot([])).toBe(-1);
  });

  it("always has a slot that is not Receive: a phone's bar holds four shortcuts, whatever was saved", () => {
    for (const saved of [undefined, [], ["receive"], ["receive", "receive"], ["gone", "explore"], ["receive", "nope", "nope", "nope"], ["scan", "transfer", "activity", "receive", "swap"]]) {
      const bar = shownShortcuts(saved, phone);
      expect(bar, JSON.stringify(saved)).toHaveLength(4);
      expect(new Set(bar).size).toBe(4);
      expect(bar[backupTileSlot(bar)]).not.toBe("receive");
    }
  });

  it("takes the user's own Back up shortcut's place first, so Home shows one Back up", () => {
    expect(backupTileSlot(["scan", "backup", "receive", "send"])).toBe(1);
    expect(backupTileSlot(["send", "receive", "scan", "backup"])).toBe(3);
  });

  it("lets the editor change only what leaves the tile's slot and the shortcut under it as saved", () => {
    const bar: ShortcutId[] = ["receive", "scan", "transfer", "send"];
    expect(keepsTile(bar, placeShortcut(bar, 1, "activity"))).toBe(true);
    expect(keepsTile(bar, moveShortcut(bar, 0, 1))).toBe(true);
    // The defaults would put Send, and so the tile, in slot 2; a drag past the tile takes Send along.
    expect(keepsTile(bar, shownShortcuts(undefined, phone))).toBe(false);
    expect(keepsTile(bar, moveShortcutTo(bar, 0, 3))).toBe(false);
    // On a bar with no Send, Send or Back up placed anywhere would move the tile.
    const noSend: ShortcutId[] = ["receive", "scan", "transfer", "activity"];
    expect(keepsTile(noSend, placeShortcut(noSend, 1, "send"))).toBe(false);
    expect(keepsTile(noSend, placeShortcut(noSend, 1, "backup"))).toBe(false);
    expect(keepsTile(noSend, placeShortcut(noSend, 1, "swap"))).toBe(true);
  });

  it("never leaves the editor's selection on the tile's slot", () => {
    expect(selectedSlot(1, 1)).toBe(0);
    expect(selectedSlot(0, 0)).toBe(1);
    expect(selectedSlot(2, 1)).toBe(2);
    expect(selectedSlot(1, -1)).toBe(1);
  });

  it("keeps what the tile covers, and the selection off it, through any sequence of the editor's actions", { timeout: 30_000 }, () => {
    const ids = available({ ...phone, joined: true, canLock: true, shielded: true, walletConnect: true });
    let seed = 7;
    const rand = (n: number) => ((seed = (seed * 1103515245 + 12345) % 2147483648), seed % n);
    const starts: (string[] | undefined)[] = [undefined, ["receive", "scan", "transfer", "send"], ["send", "receive", "scan", "transfer"], ["receive", "scan", "transfer", "activity"], ["scan", "transfer", "activity", "receive"], ["scan", "backup", "receive", "send"]];
    for (const start of starts)
      for (let run = 0; run < 200; run++) {
        let bar = shownShortcuts(start, phone);
        const held = backupTileSlot(bar);
        const under = bar[held];
        let picked = rand(4);
        for (let step = 0; step < 12; step++) {
          const slot = selectedSlot(picked, held);
          expect(slot).not.toBe(held);
          const op = rand(5);
          const next =
            op === 0 ? placeShortcut(bar, slot, ids[rand(ids.length)]) : op === 1 ? moveShortcut(bar, slot, rand(2) ? 1 : -1) : op === 2 ? moveShortcutTo(bar, slot, rand(4)) : op === 3 ? shownShortcuts(undefined, phone) : bar;
          if (keepsTile(bar, next)) bar = shownShortcuts(next, phone);
          if (op === 4) picked = rand(4);
          expect(backupTileSlot(bar)).toBe(held);
          expect(bar[held]).toBe(under);
        }
      }
  });
});

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { wheelDeltaPixels } from "./Overview";
import { focusHomeAfterDismiss } from "./ProtocolAdvisoryBanner";

const read = (path: string) => readFileSync(resolve(import.meta.dirname, path), "utf8");
const OVERVIEW = read("./Overview.tsx");
const STYLESHEET = read("../styles/app.css");

const CARDS = [
  "KeepOnScreenNotice",
  "RestoredBanner",
  "RestoredStatePanel",
  "UpgradeNoticeBanner",
  "HistoryGapNotice",
  "OwnAddressNotice",
  "ShieldedClosedNotice",
  "UpgradeReplayNotice",
  "ProtocolAdvisoryBanner",
  "HomeInvitationCard",
  "DroppedNoticeBanner",
  "TransferAttention",
  "ExportStagingBanner",
  "BackupReminder",
  "CoinJoinCard",
];

function declarations(selector: string): string[] {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\-]/g, "\\$&");
  return [...STYLESHEET.matchAll(new RegExp(`(?:^|}|\\*/)\\s*${escaped}\\s*\\{([^}]*)\\}`, "g"))].flatMap((m) =>
    m[1].split(";").map((d) => d.trim()).filter(Boolean),
  );
}

describe("Home's notices", () => {
  const page = OVERVIEW.slice(OVERVIEW.indexOf('<main className="page page-overview"'));
  const history = page.indexOf('data-testid="history-header"');
  const tray = page.slice(page.indexOf('<div className="home-notices"'), page.indexOf("</main>"));

  it("all follow the history, in the one notice area", () => {
    expect(history).toBeGreaterThan(0);
    for (const card of CARDS) {
      expect(page.slice(0, history)).not.toContain(`<${card} `);
      expect(page.slice(0, history)).not.toContain(`<${card}>`);
      expect(tray).toMatch(new RegExp(`<${card}[ />]`));
    }
  });

  it("sit below the scrolling history, so they stay in view and never cover it", () => {
    expect(page.indexOf('<div className="home-scroll"')).toBeLessThan(history);
    expect(declarations(".page-overview")).toEqual(expect.arrayContaining(["display: flex", "flex-direction: column", "overflow: clip"]));
    expect(declarations(".home-scroll")).toEqual(expect.arrayContaining(["flex: 1", "min-height: 0", "overflow-y: auto"]));
    expect(declarations(".home-notices:not(:empty)")).toEqual(expect.arrayContaining(["flex: none", "max-block-size: 60%", "overflow-y: auto"]));
  });

  it("passes optional Platform and Shielded sources into Home's listDisplay", () => {
    const call = OVERVIEW.slice(OVERVIEW.indexOf("const historyList = listDisplay({"), OVERVIEW.indexOf("const bip39Hint ="));
    expect(call).toContain("extras:");
  });

  it("ignores pinch-zoom wheel events and scales line/page wheel deltas over the notices bar", () => {
    const page = { clientHeight: 600, clientWidth: 900 };
    expect(wheelDeltaPixels({ ctrlKey: true, deltaMode: 0, deltaX: 0, deltaY: 120 }, page)).toBeNull();
    expect(wheelDeltaPixels({ ctrlKey: false, deltaMode: 0, deltaX: 5, deltaY: 40 }, page)).toEqual({ top: 40, left: 5 });
    expect(wheelDeltaPixels({ ctrlKey: false, deltaMode: 1, deltaX: 1, deltaY: 3 }, page)).toEqual({ top: 48, left: 16 });
    expect(wheelDeltaPixels({ ctrlKey: false, deltaMode: 2, deltaX: 1, deltaY: 1 }, page)).toEqual({ top: 600, left: 900 });
  });

  it("focusHomeAfterDismiss skips an off-screen hero and focuses a visible fallback without scrolling", () => {
    const makeEl = (rect: { top: number; bottom: number; left: number; right: number; width: number; height: number }, tabIndex = 0) => {
      const focus = vi.fn();
      return { tabIndex, focus, getBoundingClientRect: () => rect, querySelector: () => null } as unknown as HTMLElement & { focus: ReturnType<typeof vi.fn> };
    };
    const bounds = { top: 0, bottom: 500, left: 0, right: 800, width: 800, height: 500 };
    const scroller = makeEl(bounds);
    const offscreenHero = makeEl({ top: -120, bottom: -20, left: 10, right: 200, width: 190, height: 100 });
    const offscreenShortcut = makeEl({ top: -60, bottom: -10, left: 10, right: 200, width: 190, height: 50 });
    const nextNoticeBtn = makeEl({ top: 510, bottom: 540, left: 10, right: 120, width: 110, height: 30 });
    const notices = { querySelector: () => nextNoticeBtn } as unknown as HTMLElement;
    const body = {} as HTMLElement;
    const map: Record<string, HTMLElement | null> = {
      '[data-testid="home-scroll"]': scroller,
      '[data-testid="hero-amount"]': offscreenHero,
      '[data-testid="shortcut-receive"]': offscreenShortcut,
      '[data-testid="home-notices"]': notices,
    };
    const doc = { activeElement: body, body, querySelector: (sel: string) => map[sel] ?? null } as unknown as Document;

    focusHomeAfterDismiss(doc);
    expect(offscreenHero.focus).not.toHaveBeenCalled();
    expect(offscreenShortcut.focus).not.toHaveBeenCalled();
    expect(nextNoticeBtn.focus).toHaveBeenCalledWith({ preventScroll: true });

    // When hero is in view, it gets focus without scrolling.
    const visibleHero = makeEl({ top: 20, bottom: 120, left: 10, right: 200, width: 190, height: 100 });
    map['[data-testid="hero-amount"]'] = visibleHero;
    nextNoticeBtn.focus.mockClear();
    focusHomeAfterDismiss(doc);
    expect(visibleHero.focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(nextNoticeBtn.focus).not.toHaveBeenCalled();
  });
});

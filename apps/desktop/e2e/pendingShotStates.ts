import type { Page } from "@playwright/test";

// The states of a transfer on its way that the pending-transfer shots walk, phone and desktop:
// DW_PENDING_SHOTS=<dir> writes them; DW_PENDING_BEFORE=1 walks the build before the change with the
// nearest scenario it has (it had no home-pending-* scenarios, nor a finish of its own).

export const OUT = process.env.DW_PENDING_SHOTS;
export const BEFORE = !!process.env.DW_PENDING_BEFORE;

export interface ShotState {
  name: string;
  scenario: string;
  before: string;
  /** What to do once Home shows, on the build being shot. */
  act?: (page: Page, before: boolean) => Promise<void>;
  /** Install a fake clock first (a state reached by time passing). */
  clock?: boolean;
}

const openRow = (pool: "shielded" | "platform") => async (page: Page) => {
  await page.getByTestId(`breakdown-${pool}`).click();
  await page.getByTestId("balance-info-sheet").waitFor();
};

export const STATES: ShotState[] = [
  { name: "00-home-normal", scenario: "funded", before: "funded" },
  { name: "00-home-held", scenario: "shielded-held", before: "shielded-held" },
  { name: "01-home-pending-shield", scenario: "home-pending-shield", before: "transfer-shield-pending" },
  { name: "02-sheet-pending-shield", scenario: "home-pending-shield-ask", before: "transfer-shield-pending", act: openRow("shielded") },
  { name: "03-home-pending-fund", scenario: "home-pending-fund", before: "paddr-fund-proof-waiting" },
  { name: "04-home-restored", scenario: "recovery-one", before: "recovery-one" },
  { name: "05-sheet-restored", scenario: "recovery-one", before: "recovery-one", act: openRow("shielded") },
  { name: "06-home-checking", scenario: "shielded-checking", before: "shielded-checking" },
  {
    name: "07-home-failed",
    scenario: "home-pending-failed",
    before: "recovery-finish-fails",
    act: async (page, before) => {
      if (!before) return void (await page.getByTestId("pending-failed").waitFor());
      await page.getByTestId("unfinished-finish").click();
      const device = page.getByTestId("grant-sheet-device");
      const field = page.getByTestId("grant-sheet-field");
      await device.or(field).first().waitFor();
      if (await device.isVisible()) await device.click();
      else {
        await field.fill("demo");
        await field.press("Enter");
      }
      await page.getByTestId("unfinished-retry").waitFor();
    },
  },
  {
    name: "08-home-done",
    scenario: "home-pending-shield-auto",
    before: "transfer-shield-pending",
    clock: true,
    act: async (page) => {
      await page.clock.runFor(20_000);
      await page.waitForTimeout(300);
    },
  },
];

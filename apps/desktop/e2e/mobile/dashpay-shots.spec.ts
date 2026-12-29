import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { authorize, THEMES, type Theme } from "../helpers";
import { fromMore, openPhone, settle, tab } from "./phone";

// DashPay's phone screens, light and dark: the Join flow from its pitch to its progress screen,
// Contacts and a contact, My Profile, Notifications, Identities and the username marketplace.
// DW_MOBILE_SHOTS=<dir> writes <dir>/<theme>/NN-name.png; without it the spec only walks them.

const OUT = process.env.DW_MOBILE_SHOTS;
/** Appended to each shot's fixture URL (`&mainnetLook=1` shoots Mainnet with prices). */
const EXTRA = process.env.DW_SHOT_EXTRA ?? "";
/** The phone the fixture pretends to be (`ios` or `android`), and a viewport such as `375x667`. */
const OS = process.env.DW_SHOT_OS === "android" ? "android" : "ios";
const VIEWPORT = process.env.DW_SHOT_VIEWPORT?.match(/^(\d+)x(\d+)$/);
if (VIEWPORT) test.use({ viewport: { width: Number(VIEWPORT[1]), height: Number(VIEWPORT[2]) } });
/** A name nobody contests (it has a digit other than 0 and 1): the ordinary price. */
const ORDINARY = "satoshi42";

type Shot = { name: string; scenario?: string; go: (page: Page) => Promise<void> };

/** Join to its name step: a phone picks where the username is paid from (Shielded here). */
async function toNameStep(p: Page) {
  await tab(p, "contacts");
  await p.getByTestId("join-create").tap();
  await p.getByTestId("registration-name-field").waitFor();
}

async function toFeeStep(p: Page, name: string) {
  await toNameStep(p);
  await p.getByTestId("registration-name-field").fill(name);
  await expect(p.getByTestId("registration-next")).toBeEnabled();
  await p.getByTestId("registration-next").tap();
  const decline = p.getByTestId("instant-offer-decline");
  await expect(decline.or(p.getByTestId("registration-fee"))).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  await p.getByTestId("registration-fee").waitFor();
}



const SHOTS: Shot[] = [
  { name: "01-join", scenario: "dashpay-no-identity", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("page-joinDashPay").waitFor()) },
  {
    name: "02-join-scrolled",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("join-create").waitFor();
      await p.getByTestId("page-joinDashPay").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    },
  },
  {
    name: "03-join-privacy",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toFeeStep(p, ORDINARY);
      await p.getByTestId("registration-source").tap();
      await p.getByTestId("registration-source-sheet").waitFor();
    },
  },
  {
    name: "08c-join-fee-dash",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toFeeStep(p, ORDINARY);
      await p.getByTestId("registration-source").tap();
      await p.getByTestId("registration-source-sheet").getByTestId("pay-with-core").tap();
      await p.getByTestId("registration-offer").waitFor();
    },
  },
  { name: "04-join-name", scenario: "dashpay-no-identity", go: toNameStep },
  {
    name: "05-join-name-available",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toNameStep(p);
      await p.getByTestId("registration-name-field").fill(ORDINARY);
      await expect(p.getByTestId("registration-next")).toBeEnabled();
    },
  },
  {
    name: "06-join-name-contested",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toNameStep(p);
      await p.getByTestId("registration-name-field").fill("bob");
      await p.getByTestId("registration-availability").waitFor();
      await p.waitForTimeout(800);
    },
  },
  {
    name: "07-join-name-invalid",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toNameStep(p);
      await p.getByTestId("registration-name-field").fill("a_");
      await p.waitForTimeout(800);
    },
  },
  { name: "08-join-fee", scenario: "dashpay-no-identity", go: (p) => toFeeStep(p, ORDINARY) },
  { name: "08b-join-fee-contested", scenario: "dashpay-no-identity", go: (p) => toFeeStep(p, "satoshi-fan") },
  {
    name: "09-join-progress",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toFeeStep(p, ORDINARY);
      await authorize(p, p.getByTestId("registration-pay"));
      await p.getByTestId("registration-screen").waitFor();
    },
  },
  {
    name: "10-join-done",
    scenario: "dashpay-no-identity",
    go: async (p) => {
      await toFeeStep(p, ORDINARY);
      await authorize(p, p.getByTestId("registration-pay"));
      await p.getByTestId("registration-screen").waitFor();
      await p.evaluate(() => {
        const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
        while (window.__dwFixture!.advanceRegistration(d));
      });
      await expect(p.getByTestId("registration-screen")).toHaveAttribute("data-kind", /done|finished|registered|voting/);
    },
  },
  { name: "11-join-registering-resume", scenario: "dashpay-registering", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("registration-screen").waitFor()) },
  { name: "12-join-failed", scenario: "dashpay-registration-stopped", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("page-joinDashPay").waitFor()) },
  { name: "13-home-card", scenario: "dashpay-no-identity", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  { name: "14-home-voting", scenario: "dashpay-contest-pending", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  { name: "20-contacts", scenario: "dashpay-registered", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("contact-row").first().waitFor()) },
  {
    name: "21-contacts-search",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByRole("searchbox").first().fill("gr");
      await p.waitForTimeout(600);
    },
  },
  { name: "22-contacts-empty", scenario: "dashpay-contacts-empty", go: async (p) => void (await tab(p, "contacts"), await p.waitForTimeout(800)) },
  {
    name: "23-add-contact",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByTestId("contacts-add").tap();
      await p.waitForTimeout(600);
    },
  },
  {
    name: "24-contact",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().tap();
      await p.locator("#contact-detail-name").waitFor();
    },
  },
  {
    name: "25-contact-history",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await p.locator("#contact-detail-name").waitFor();
      await p.waitForTimeout(600);
    },
  },
  {
    name: "24b-contact-details",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await p.getByTestId("contact-detail-more").tap();
      await p.getByTestId("contact-detail-more-sheet").waitFor();
    },
  },
  { name: "15-claim", scenario: "invitation-valid", go: async (p) => void (await p.waitForTimeout(1500)) },
  {
    name: "23b-add-contact-typed",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-search").locator("input").fill("ma");
      await p.getByTestId("add-contact-hit").first().waitFor();
    },
  },
  {
    name: "23c-add-contact-picked",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-search").locator("input").fill("ma");
      await p.getByTestId("add-contact-hit").first().tap();
      await p.getByTestId("add-contact-candidate").waitFor();
    },
  },
  {
    name: "23d-add-contact-scan",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-camera").tap();
      await p.getByTestId("add-contact-camera-screen").waitFor();
      await p.waitForTimeout(600);
    },
  },
  {
    name: "26-add-my-qr",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contacts-add").tap();
      await p.getByTestId("add-contact-my-code").tap();
      await p.getByTestId("add-contact-qr").waitFor();
    },
  },
  {
    name: "32-edit-profile",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-edit").tap();
      await p.locator(".sheet").first().waitFor();
    },
  },
  {
    name: "32b-edit-profile-picture",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-edit").tap();
      await p.getByTestId("edit-profile-change").tap();
      await p.getByTestId("edit-profile-change-sheet").waitFor();
    },
  },
  {
    name: "33-top-up",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-balance-row").tap();
      await p.getByTestId("profile-top-up").tap();
      await p.locator(".sheet").first().waitFor();
    },
  },
  {
    name: "34-withdraw",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-balance-row").tap();
      await p.getByTestId("profile-withdraw").tap();
      await p.locator(".sheet").first().waitFor();
    },
  },
  { name: "30-profile", scenario: "dashpay-registered", go: async (p) => void (await fromMore(p, "profile"), await p.getByTestId("page-profile").waitFor()) },
  {
    name: "30b-profile-details",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-details-more").tap();
      await p.getByTestId("profile-details-more-sheet").waitFor();
    },
  },
  {
    name: "30c-profile-balance",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-balance-row").tap();
      await p.getByTestId("profile-balance-row-sheet").waitFor();
    },
  },
  {
    name: "30d-profile-usernames",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-usernames-row").tap();
      await p.getByTestId("profile-usernames-row-sheet").waitFor();
    },
  },
  {
    name: "30e-profile-share",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("profile-header").waitFor();
    },
  },
  {
    name: "31-profile-scrolled",
    scenario: "dashpay-registered",
    go: async (p) => {
      await fromMore(p, "profile");
      await p.getByTestId("page-profile").waitFor();
      await p.waitForTimeout(500);
      await p.getByTestId("page-profile").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    },
  },
  { name: "40-notifications", scenario: "dashpay-registered", go: async (p) => void (await p.getByTestId("compact-bell").tap(), await p.getByTestId("page-notifications").waitFor()) },
  { name: "50-identities", scenario: "dashpay-identities", go: async (p) => {
      await fromMore(p, "settings-advanced");
      await p.getByTestId("page-settings").waitFor();
      await p.waitForTimeout(800);
      await p.locator("#identities, [data-testid^='identities']").first().scrollIntoViewIfNeeded();
    },
  },
  { name: "51-marketplace", scenario: "dashpay-registered", go: async (p) => void (await fromMore(p, "marketplace"), await p.waitForTimeout(800)) },
];

for (const theme of THEMES as Theme[]) {
  test.describe(theme, () => {
    for (const shot of SHOTS) {
      test(shot.name, async ({ page }, info) => {
        // A phone has the OS share sheet; the test browser's stands in for it.
        await page.addInitScript(() => {
          navigator.share = async () => undefined;
        });
        await openPhone(page, shot.scenario ?? "funded", theme, EXTRA, OS);
        await shot.go(page);
        await settle(page);
        if (OUT && info.project.name === (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) {
          const dir = join(OUT, theme);
          mkdirSync(dir, { recursive: true });
          await page.screenshot({ path: join(dir, `${shot.name}.png`) });
        }
      });
    }
  });
}

// Names that come from outside the wallet, on the sheets that ask for an approval: an app's, its tokens', a payment
// link's and a merchant's. The states the window and the phone share.

import type { Page } from "@playwright/test";
import { deliverConnect } from "./connect";
import { sendFromDash } from "./helpers";
import type { State } from "./sweepStates";

export const LINK_PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
export const LINK_NAME = "Zoé's 花店";

/** Under the label field: a link's name, and one of the user's. */
export const NOT_SAVED = "This name comes from the link and isn't saved. To save a name, write your own.";
export const SAVED = "Saved to your address book with the address.";

/** The names the last payment holds for its recipients, as the engine was given them: it saves these to the address book. */
export const namesInDraft = (page: Page) =>
  page.evaluate(() => {
    const drafts = Object.values(window.__dwFixture!.world.send.drafts);
    return drafts[drafts.length - 1].recipients.map((r) => r.label);
  });

export async function openUri(page: Page, uri: string) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill(uri);
  await page.getByTestId("open-uri-open").click();
}

/** The review of a payment whose link names the payee. */
/** `fromDash`: the Dash wallet picked, for what follows its Send. */
export async function reviewLink(page: Page, name = LINK_NAME, fromDash = false) {
  await openUri(page, `dash:${LINK_PAYEE}?amount=0.25&label=${encodeURIComponent(name)}`);
  if (fromDash) await sendFromDash(page);
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-confirm-address").waitFor();
}

/** The label field with a link's name in it: in the open note on a window, in the note's sheet on a phone. */
export async function linkNote(page: Page) {
  await openUri(page, `dash:${LINK_PAYEE}?amount=0.25&label=${encodeURIComponent(LINK_NAME)}`);
  const options = page.getByTestId("pay-options-fold");
  await page.getByTestId("pay-add-note-toggle").or(options).first().waitFor();
  if (await options.isVisible()) await options.click();
  await page.getByTestId("pay-add-note-toggle").waitFor();
  const label = page.getByTestId("pay-label");
  if (!(await label.isVisible())) await page.getByTestId("pay-add-note-toggle").click();
  await label.waitFor();
}

/** A request to sign in from an app without a readable name, whose key can spend two tokens. */
export async function askNameless(page: Page) {
  await deliverConnect(page, "nameless");
  await page.getByTestId("connect-token-line").first().waitFor();
}

export const NAME_STATES: Record<string, State> = {
  "sheet-connect-nameless": { scenario: "dashpay-registered", go: askNameless },
  "sheet-pay-link-name": { scenario: "funded", go: (page) => reviewLink(page) },
  "sheet-pay-link-note": { scenario: "funded", go: linkNote },
};

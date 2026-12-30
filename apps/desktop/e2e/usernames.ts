import type { Page } from "@playwright/test";

/** Adds strangers with these usernames to the network the search looks through. */
export const addUsernames = (page: Page, names: string[]) =>
  page.evaluate((names) => {
    const directory = window.__dwFixture!.world.dashpay.directory;
    for (const username of names)
      directory.push({ identity: username.padStart(43, "7"), username, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
  }, names);

/** The username search fails, or answers again. */
export const searchOffline = (page: Page, offline: boolean) =>
  page.evaluate((offline) => {
    window.__dwFixture!.world.dashpay.searchOffline = offline;
  }, offline);

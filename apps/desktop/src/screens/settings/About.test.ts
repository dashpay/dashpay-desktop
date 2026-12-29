// Settings ▸ About's links: the warning under Report a problem, and a failed open's link to copy.

import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ProjectLinkName } from "../../api/generated/types";
import { CopyValue } from "../../components/detail";
import { HANDLERS } from "../../fixture/handlers";
import { FIXTURE_LOGS_DIR } from "../../fixture/settings";
import { t } from "../../i18n";
import { failedLinkUrl, fullBuild, LinkOpener, LogsFolderNote, LogsFolderOpener, ProjectLinksView, releaseVersion, ThirdPartyLicensesRow, versionWithCommit } from "./About";
import { loadNotice, noticeBlocks, NoticeText } from "./ThirdPartyLicenses";

const render = (failed: { url: string | null } | null) => renderToStaticMarkup(createElement(ProjectLinksView, { failed, onOpen: () => {} }));

describe("About's links", () => {
  it("warns under Report a problem that reports are public", () => {
    const html = render(null);
    const issues = html.indexOf('data-testid="settings-link-issues"');
    const hint = html.indexOf('data-testid="settings-link-issues-hint"');
    expect(issues).toBeGreaterThan(-1);
    expect(hint).toBeGreaterThan(issues);
    expect(hint).toBeLessThan(html.indexOf('data-testid="settings-link-sourceCode"'));
    expect(html).toContain(t("settings.about.links.issuesHint"));
    expect(html).not.toContain('data-testid="settings-link-failed"');
  });

  it.each([
    ["issues", "https://github.com/dashpay/dashpay-desktop/issues"],
    ["sourceCode", "https://github.com/dashpay/dashpay-desktop"],
    ["website", "https://www.dash.org"],
  ] as [ProjectLinkName, string][])("gives the %s link to copy when the browser doesn't open", (link, url) => {
    const world = { linkOpenFails: true };
    let error: unknown = null;
    try {
      (HANDLERS.open_project_link as (args: { link: ProjectLinkName }, ctx: { world: typeof world }) => null)({ link }, { world });
    } catch (e) {
      error = e;
    }
    expect(failedLinkUrl(error)).toBe(url);
    const html = render({ url });
    expect(html).toContain("The browser couldn&#x27;t be opened. Copy the link instead: ");
    expect(html).toContain(`<span>${url}</span>`);
    expect(html).toContain(`aria-label="${t("receive.dash.copyLink")}"`);
  });

  it("tells screen readers about the warning on Report a problem", () => {
    const html = render(null);
    const id = /id="([^"]+)"[^>]*data-testid="settings-link-issues-hint"/.exec(html)?.[1];
    expect(id).toBeTruthy();
    expect(html).toMatch(new RegExp(`aria-describedby="${id}"[^>]*data-testid="settings-link-issues"|data-testid="settings-link-issues"[^>]*aria-describedby="${id}"`));
  });

  it("shows only the latest click's failure", async () => {
    const answers: ((ok: boolean) => void)[] = [];
    const opener = new LinkOpener({
      openProjectLink: () =>
        new Promise<null>((resolve, reject) =>
          answers.push((ok) => (ok ? resolve(null) : reject({ code: "app.browser_open", message: "", data: { kind: "link", url: "https://www.dash.org" } }))),
        ),
    });
    const first = opener.open("website");
    const second = opener.open("sourceCode");
    answers[1](true);
    await second;
    answers[0](false);
    await first;
    expect(opener.failed).toBeNull();
    const third = opener.open("website");
    answers[2](false);
    await third;
    expect(opener.failed).toEqual({ url: "https://www.dash.org" });
  });

  it("falls back to the generic line for a failure without a link", () => {
    expect(failedLinkUrl(new Error("x"))).toBeNull();
    expect(render({ url: null })).toContain(t("onboarding.error.generic"));
  });

  it("isolates paths and user agent left to right in CopyValue, About and General (#774)", () => {
    const html = renderToStaticMarkup(createElement(CopyValue, { value: "/home/user/.local/share/dashwallet", action: "Copy data directory", mono: true, ltr: true } as never));
    expect(html).toContain('<bdi dir="ltr">/home/user/.local/share/dashwallet</bdi>');
    const aboutSrc = readFileSync(new URL("./About.tsx", import.meta.url), "utf8");
    expect(aboutSrc).toMatch(/settings-about-agent[\s\S]*?<bdi dir="ltr">\{node\.data\.userAgent\}<\/bdi>/);
    expect(aboutSrc).toMatch(/settings-about-data-dir[\s\S]*?<CopyValue[^>]*\bltr\b/);
    expect(aboutSrc).toMatch(/settings-about-backups[\s\S]*?<CopyValue[^>]*\bltr\b/);
    const generalSrc = readFileSync(new URL("./General.tsx", import.meta.url), "utf8");
    expect(generalSrc).toMatch(/settings-data-dir[\s\S]*?<CopyValue[^>]*\bltr\b/);
  });
});

describe("About's logs folder", () => {
  type LogsWorld = { logsOpened?: number; logsFolderFails?: "noFileManager" | "noFolder" };
  const opener = (world: LogsWorld) =>
    new LogsFolderOpener({
      openLogsDirectory: async () => (HANDLERS.open_logs_directory as (args: object, ctx: { world: LogsWorld }) => { path: string; opened: boolean })({}, { world }),
    });
  const note = (failed: { path: string | null } | null) => renderToStaticMarkup(createElement(LogsFolderNote, { failed }));

  it("opens the folder and shows no failure", async () => {
    const world: LogsWorld = {};
    const logs = opener(world);
    await logs.open();
    expect(world.logsOpened).toBe(1);
    expect(logs.failed).toBeNull();
    expect(note(logs.failed)).not.toContain('data-testid="logs-folder-failed"');
  });

  it("gives the folder's path to copy when no file manager opens it, until a later open works", async () => {
    const world: LogsWorld = { logsFolderFails: "noFileManager" };
    const logs = opener(world);
    await logs.open();
    expect(logs.failed).toEqual({ path: FIXTURE_LOGS_DIR });
    const html = note(logs.failed);
    expect(html).toContain("The logs folder couldn&#x27;t be opened. Open it in your file manager: ");
    expect(html).toContain(`<bdi dir="ltr">${FIXTURE_LOGS_DIR}</bdi>`);
    expect(html).toContain(`aria-label="${t("settings.about.logs.copyPath")}"`);
    world.logsFolderFails = undefined;
    await logs.open();
    expect(logs.failed).toBeNull();
  });

  it("says so without a path when the folder could not be made", async () => {
    const logs = opener({ logsFolderFails: "noFolder" });
    await logs.open();
    expect(logs.failed).toEqual({ path: null });
    const html = note(logs.failed);
    expect(html).toContain("The logs folder couldn&#x27;t be opened.");
    expect(html).not.toContain("file manager");
  });

  it("shows only the latest click's failure", async () => {
    const answers: ((opened: boolean) => void)[] = [];
    const logs = new LogsFolderOpener({ openLogsDirectory: () => new Promise((resolve) => answers.push((opened) => resolve({ path: FIXTURE_LOGS_DIR, opened }))) });
    const first = logs.open();
    const second = logs.open();
    answers[1](true);
    await second;
    answers[0](false);
    await first;
    expect(logs.failed).toBeNull();
  });

  it("says what the logs can hold, and never a phrase or key", () => {
    const hint = t("settings.about.logs.hint");
    expect(note(null)).toContain('data-testid="logs-folder-hint"');
    for (const word of ["addresses", "transaction IDs", "usernames", "folder names", "never your recovery phrase or keys", "people you trust"]) expect(hint).toContain(word);
  });
});

describe("the release a phone's About names", () => {
  it.each([
    ["0.1.0-dev.57.g1a2b3c4", "0.1.0"],
    ["1.0.0", "1.0.0"],
    ["1.0.0-rc.2", "1.0.0-rc.2"],
    ["1.0.0-rc.2-dev.3.gabcdef0", "1.0.0-rc.2"],
    ["v1.2.3+abc", "1.2.3"],
    ["fixture", "fixture"],
  ])("%s → %s", (build, shown) => expect(releaseVersion(build)).toBe(shown));

  it("names the commit beside the release: the stamped one, else the renderer's", () => {
    expect(versionWithCommit("0.1.0-dev.57.g1a2b3c4", "")).toBe("0.1.0 · 1a2b3c4");
    expect(versionWithCommit("1.0.0-dev", "9f8e7d6c5")).toBe("1.0.0 · 9f8e7d6c5");
    expect(versionWithCommit("1.0.0", "")).toBe("1.0.0");
    expect(fullBuild("1.0.0-dev", "9f8e7d6c5")).toBe("1.0.0-dev (9f8e7d6c5)");
    expect(fullBuild("0.1.0-dev.57.g1a2b3c4", "9f8e7d6c5")).toBe("0.1.0-dev.57.g1a2b3c4");
  });
});

describe("About's third-party licenses", () => {
  const index = JSON.parse(readFileSync(new URL("../../../licenses/index.json", import.meta.url), "utf8")) as { rust: { shipped: string[] }; npm: { shipped: string[] } };

  it("has a row, in the window's license card and on a phone's Licenses page", () => {
    const html = renderToStaticMarkup(createElement(ThirdPartyLicensesRow, { onOpen: () => {} }));
    expect(html).toMatch(/<button[^>]*data-testid="settings-third-party-licenses"/);
    expect(html).toContain("Third-party licenses");
    const src = readFileSync(new URL("./About.tsx", import.meta.url), "utf8");
    expect(src.match(/<ThirdPartyLicensesRow onOpen=/g)).toHaveLength(2);
  });

  it("opens the notice the bundles ship, naming every crate and npm package in it", async () => {
    const notice = await loadNotice();
    expect(notice).toBe(readFileSync(new URL("../../../licenses/THIRD-PARTY-LICENSES.txt", import.meta.url), "utf8"));
    const lines = new Set(notice.split("\n"));
    const crates = index.rust.shipped.map((id) => id.split(" ").slice(0, 2).join(" "));
    const packages = index.npm.shipped.map((id) => id.replace(/@([^@]+)$/, " $1"));
    expect([...crates, ...packages].filter((name) => !lines.has(name))).toEqual([]);
    expect(lines).toContain("SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007");
  });

  it("shows every line of it but the rules between its parts", async () => {
    const notice = await loadNotice();
    const blocks = noticeBlocks(notice);
    expect(blocks.filter((b) => b.title?.startsWith("License of: ")).length).toBeGreaterThan(500);
    const words = (text: string) => text.replace(/^(?:={78}|-{78})$/gm, "").replace(/\s+/g, " ").trim();
    expect(words(blocks.map((b) => `${b.title ?? ""}\n${b.text}`).join("\n"))).toBe(words(notice));
    const html = renderToStaticMarkup(createElement(NoticeText, { blocks: blocks.slice(0, 8), label: "Third-party licenses" }));
    expect(html).toContain('lang="en" dir="ltr"');
    expect(html).toContain("<h3>License of: Inter typeface</h3>");
  });
});

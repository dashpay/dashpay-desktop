import { createElement, isValidElement, type ReactElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IdentitySummary } from "../../api/generated/types";
import { ui } from "../../app/ui";
import { editProfileFor, type EditProfileApi } from "../../dashpay/editProfile";
import { namedModel, type ScreenActionKind, type ScreenModel } from "../../dashpay/registration";
import type { StatusInputs } from "../../dashpay/status";
import { findFriends, openEditProfile } from "../../dashpay/welcome";
import type { RegistrationWizard } from "../../dashpay/wizard";
import { GrantModel } from "../../tools/grant";
import { appError } from "../../onboarding/testWorld";
import { RegistrationScreen } from "./Registration";
import { ShareSheet } from "./ShareSheet";
import { WelcomeSteps } from "./Welcome";

const LINK = "dashpay://user?username=alice";
const WELCOME_LINK = "dashpay://user?username=alice-77";
const linkQuery = vi.hoisted(() => ({ current: null as null | { data: string | undefined; error: unknown; isError: boolean; isFetching: boolean } }));
vi.mock("../../onboarding/model", async (original) => ({
  ...(await original<typeof import("../../onboarding/model")>()),
  useModel: (model: unknown) => model,
}));
vi.mock("../../contacts/queries", async (original) => ({
  ...(await original<typeof import("../../contacts/queries")>()),
  useMyUserLink: () => linkQuery.current ?? { data: LINK, error: null, isError: false, refetch: () => undefined },
}));
vi.mock("../../api/queries", async (original) => ({
  ...(await original<typeof import("../../api/queries")>()),
  useQrMatrix: () => ({ data: undefined }),
}));
vi.mock("../../dashpay/profileQueries", async (original) => ({
  ...(await original<typeof import("../../dashpay/profileQueries")>()),
  useAvatar: () => null,
}));

const api = {} as EditProfileApi;
const wiz = { running: null, finished: null, error: null, mode: { kind: "core" }, grants: new GrantModel(api as never) } as unknown as RegistrationWizard;
const inputs = { amount: () => "", discreet: false, date: () => "" } as unknown as StatusInputs;
const done = namedModel("alice-77", { kind: "registered" }, () => "");

const welcome = (share: { walletId: string; identity: string; username: string | null } | null = { walletId: "w", identity: "ID", username: "alice-77" }, onAction: (k: ScreenActionKind) => void = () => undefined) =>
  renderToStaticMarkup(createElement(RegistrationScreen, { wiz, model: done, onAction, inputs, share }));

/** The element with `testId` in a tree of plain elements (no component is rendered). */
function find(node: ReactNode, testId: string): ReactElement<{ onClick: () => void; disabled: boolean }> | null {
  if (Array.isArray(node)) {
    for (const n of node) {
      const hit = find(n, testId);
      if (hit) return hit;
    }
    return null;
  }
  if (!isValidElement(node)) return null;
  const props = node.props as { "data-testid"?: string; children?: ReactNode };
  if (props["data-testid"] === testId) return node as ReactElement<{ onClick: () => void; disabled: boolean }>;
  return find(props.children, testId);
}

beforeEach(() => ui.set({ route: "joinDashPay", addContact: null, contact: null, contactPrefill: null }));

describe("the welcome moment (R9)", () => {
  it("congratulates the new @username and offers three next steps and a quiet exit", () => {
    const html = welcome();
    expect(html).toContain('data-kind="done"');
    expect(html).toContain("Welcome to DashPay, @alice-77");
    expect(html).not.toContain("Your username is ready.");
    for (const [id, title] of [
      ["welcome-editProfile", "Add a photo and name"],
      ["welcome-findFriends", "Find friends"],
      ["welcome-share", "Share my username"],
    ])
      expect(html).toMatch(new RegExp(`data-testid="${id}"[^>]*>.*?${title}`));
    expect(html).toMatch(/data-testid="registration-wallet"[^>]*>Go to wallet</);
    // The exit is the plain button: the steps lead.
    expect(html).not.toContain("dash-button-filledBlue");
    // No QR until Share is chosen.
    expect(html).not.toContain("add-contact-my-qr");
  });

  it("Share my username follows the engine's link for the name shown", () => {
    const shareStep = (q: NonNullable<typeof linkQuery.current>) => {
      linkQuery.current = q;
      try {
        return welcome().match(/<button[^>]*data-testid="welcome-share"[^>]*>/)![0];
      } finally {
        linkQuery.current = null;
      }
    };
    expect(shareStep({ data: WELCOME_LINK, error: null, isError: false, isFetching: false })).not.toContain("disabled");
    // A failed re-read keeps a cached link that still names @alice-77.
    expect(shareStep({ data: WELCOME_LINK, error: appError("platform.timeout"), isError: true, isFetching: false })).not.toContain("disabled");
    // Still being read, refused while the names are refreshed, gone, or a link for another name.
    expect(shareStep({ data: undefined, error: null, isError: false, isFetching: true })).toContain("disabled");
    expect(shareStep({ data: WELCOME_LINK, error: appError("platform.unavailable"), isError: true, isFetching: false })).toContain("disabled");
    expect(shareStep({ data: WELCOME_LINK, error: appError("contact.no_username"), isError: true, isFetching: false })).toContain("disabled");
    expect(shareStep({ data: LINK, error: null, isError: false, isFetching: false })).toContain("disabled");
  });

  it("each step reports its own kind", () => {
    const steps: string[] = [];
    const tree = WelcomeSteps({ onStep: (k) => steps.push(k), disabled: false, canEdit: true, canShare: true });
    for (const id of ["welcome-editProfile", "welcome-findFriends", "welcome-share"]) find(tree, id)!.props.onClick();
    expect(steps).toEqual(["editProfile", "findFriends", "share"]);
  });

  it("Share waits for the identity; a running step holds them all", () => {
    expect(find(WelcomeSteps({ onStep: () => undefined, disabled: false, canEdit: true, canShare: false }), "welcome-share")!.props.disabled).toBe(true);
    expect(find(WelcomeSteps({ onStep: () => undefined, disabled: false, canEdit: true, canShare: false }), "welcome-findFriends")!.props.disabled).toBe(false);
    const busy = WelcomeSteps({ onStep: () => undefined, disabled: true, canEdit: true, canShare: true });
    for (const id of ["welcome-editProfile", "welcome-findFriends", "welcome-share"]) expect(find(busy, id)!.props.disabled).toBe(true);
  });

  it("Add a photo and name waits for the main identity", () => {
    const unread = WelcomeSteps({ onStep: () => undefined, disabled: false, canEdit: false, canShare: true });
    expect(find(unread, "welcome-editProfile")!.props.disabled).toBe(true);
    expect(find(unread, "welcome-share")!.props.disabled).toBe(false);
    expect(find(unread, "welcome-findFriends")!.props.disabled).toBe(false);
  });

  it("Share my username shows Add contact's My QR with the link", () => {
    const html = renderToStaticMarkup(createElement(ShareSheet, { walletId: "w", identity: "ID", who: { name: null, username: "alice" }, testId: "welcome-share-sheet", onClose: () => undefined }));
    expect(html).toContain('data-testid="welcome-share-sheet"');
    expect(html).toContain("Share my username");
    // Whose code it is, readable at a glance; without a display name, the username alone.
    expect(html).toMatch(/class="share-who-name">@alice</);
    expect(html).not.toContain("share-who-username");
    expect(html).toContain('data-testid="add-contact-my-qr"');
    expect(html).toContain(LINK);
    expect(html).toContain("Copy link");
  });
});

describe("where the steps lead", () => {
  it("Find friends opens Contacts with Add contact on Search", () => {
    ui.set({ contact: "someone" });
    findFriends("w");
    expect(ui.get()).toMatchObject({ route: "contacts", contact: null, contactPrefill: null, addContact: { walletId: "w", query: "", hit: null } });
  });

  it("Add a photo and name opens My profile with Edit profile for the main identity", () => {
    const main = { identity: "ID-1", profile: { displayName: "Alice" } } as unknown as IdentitySummary;
    openEditProfile(api, "w-edit", main);
    expect(ui.get().route).toBe("profile");
    const editor = editProfileFor(api, "w-edit");
    expect(editor).toMatchObject({ open: true, identity: "ID-1", displayName: "Alice" });
  });

  it("with the identity unread, Add a photo and name opens My profile alone", () => {
    openEditProfile(api, "w-unread", undefined);
    expect(ui.get().route).toBe("profile");
    expect(editProfileFor(api, "w-unread").open).toBe(false);
  });
});

describe("a registration of a wallet whose keys are not on this device", () => {
  const paused = { kind: "paused", label: "alice", title: "", lines: [], step: null, busy: false, actions: [{ kind: "continue", label: "Continue" }, { kind: "repair", label: "Repair" }] } as ScreenModel;
  const html = (keyless: boolean, unsigned = false) => renderToStaticMarkup(createElement(RegistrationScreen, { wiz, model: paused, unsigned, onAction: () => undefined, inputs: { ...inputs, keyless } }));
  const off = (markup: string, kind: string) => / disabled=""/.test(new RegExp(`<button[^>]*data-testid="registration-${kind}"[^>]*>`).exec(markup)![0]);
  it("holds Continue and says why; what needs no keys stays on", () => {
    expect([off(html(true), "continue"), off(html(true), "repair")]).toEqual([true, false]);
    expect(html(true)).toContain('data-testid="registration-keyless"');
    for (const markup of [html(false), html(true, true)]) {
      expect(off(markup, "continue")).toBe(false);
      expect(markup).not.toContain("registration-keyless");
    }
  });
  it("holds the search for the wallet's identities too", () => {
    const lost = { ...paused, kind: "failed", actions: [{ kind: "findIdentity", label: "Find my identities" }, { kind: "wallet", label: "Go to wallet" }] } as ScreenModel;
    const markup = (keyless: boolean) => renderToStaticMarkup(createElement(RegistrationScreen, { wiz, model: lost, onAction: () => undefined, inputs: { ...inputs, keyless } }));
    expect([off(markup(true), "findIdentity"), off(markup(true), "wallet"), off(markup(false), "findIdentity")]).toEqual([true, false, false]);
    expect(markup(true)).toContain('data-testid="registration-keyless"');
  });
});

// OS notifications for DashPay news while the app runs: a new identity's username registration
// the user asked to hear about (Join's "Let me know when it's done"), and a contact request that
// arrives (the engine's `dashPayNews`, api/events.ts). Where the device shows no notifications
// (`device`'s capability: a computer; the fixture build unless `&notifications=1`), or the user
// refused them, nothing here asks or posts, and the progress screen's button says OK instead of
// promising one. The ask lives in memory: it holds while the app runs, not across a restart.

import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "../api/backend";
import type { AppEvent } from "../api/generated/commands";
import type { ContactSummaryInfo, DashPayStatus, NotificationPermission } from "../api/generated/types";
import { device, type DeviceInfo } from "../app/device";
import { fullName } from "../contacts/model";
import { onNotificationAnswer } from "../app/notifyPermission";
import { messageTable, t } from "../i18n";
import { voteOn } from "./status";

const COPY = messageTable("dashpay.alerts", ["readyTitle", "votingTitle", "failedTitle", "requestTitle", "requestsTitle"]);

type Alert = { title: string; body: string };

/** What the progress screen's button does: a computer goes Home (its Home card shows the
 * progress); a phone whose notifications are allowed, for a new identity's running registration,
 * posts one when it ends; otherwise a phone says OK. */
export type ProgressOffer = "home" | "notify" | "ok";

/** The OS's last answer about notifications, once asked (`readPermission`), or as Receive's ask got it. */
let permission: NotificationPermission | null = null;
onNotificationAnswer((answer) => {
  permission = answer;
});

export function progressOffer(newIdentity: boolean, info: Pick<DeviceInfo, "mobile" | "capabilities"> = device.info, allowed = permission): ProgressOffer {
  if (!info.mobile) return "home";
  return newIdentity && info.capabilities.notifications && allowed === "granted" ? "notify" : "ok";
}

/** Reads whether notifications are allowed, without asking, so a refusal shows OK. */
async function readPermission(): Promise<void> {
  if (device.info.capabilities.notifications) permission = await device.notifications(false);
}

/** Registrations the user asked to hear about, by wallet: the username each one registers. */
const armed = new Map<string, string>();
const listeners = new Set<() => void>();
let version = 0;
const changed = () => {
  version++;
  for (const l of listeners) l();
};
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

/** "Let me know when it's done": arms the alert where notifications are allowed (it never asks: the
 * one ask is at Receive, app/notifyPermission.ts). */
export async function notifyWhenRegistered(walletId: string, label: string): Promise<boolean> {
  permission = await device.notifications(false);
  if (permission !== "granted") return false;
  armed.set(walletId, label);
  changed();
  return true;
}

/** The alert an armed registration's status calls for once it has ended: its name (`ready` with the
 * name among the identity's), the network's vote on it, or its end without the name. `undefined`
 * while it runs, while only other names are out for a vote, or while the identity's names are not
 * read yet. */
export function registrationAlert(label: string, status: DashPayStatus, names: readonly string[] | undefined): Alert | null | undefined {
  const username = `@${label}`;
  switch (status.kind) {
    case "registering":
    case "startupIncomplete":
      return undefined;
    case "contestPending": {
      const vote = voteOn(status, label);
      if (vote) return { title: COPY.votingTitle, body: t("dashpay.alerts.votingBody", { username: `@${vote.label}` }) };
      return names?.includes(label) ? { title: COPY.readyTitle, body: t("dashpay.alerts.readyBody", { username }) } : undefined;
    }
    case "ready":
      if (names === undefined) return undefined;
      return names.includes(label)
        ? { title: COPY.readyTitle, body: t("dashpay.alerts.readyBody", { username }) }
        : { title: COPY.failedTitle, body: t("dashpay.alerts.failedBody", { username }) };
    case "noIdentity":
      return { title: COPY.failedTitle, body: t("dashpay.alerts.failedBody", { username }) };
  }
}

/** Watches the shown wallet's DashPay status and posts its armed registration's alert once it
 * has ended. `names`: the main identity's usernames, `undefined` while unread. */
export function useRegistrationAlert(walletId: string | undefined, status: DashPayStatus | undefined, names: readonly string[] | undefined) {
  const armedVersion = useSyncExternalStore(subscribe, () => version);
  useEffect(() => void readPermission(), []);
  useEffect(() => {
    const label = walletId === undefined ? undefined : armed.get(walletId);
    if (label === undefined || !status) return;
    const alert = registrationAlert(label, status, names);
    if (alert === undefined) return;
    armed.delete(walletId!);
    if (alert) void device.notify(alert.title, alert.body);
  }, [walletId, status, names, armedVersion]);
}

type DashPayNews = Extract<AppEvent, { kind: "dashPayNews" }>;

/** How a notification names someone: their public name with who they are beside it, never the
 * user's private alias (an OS notification can show on a locked screen). */
export function publicName(c: Pick<ContactSummaryInfo, "displayName" | "username" | "contact">): string {
  return fullName({ ...c, alias: null });
}

/** How long an alert waits for a new requester's username, which the engine asks for on the first read. */
const NAME_READS = 8;
const NAME_READ_EVERY_MS = 500;

/** The alert for the contact requests in `event`, named from the identity's waiting requests;
 * `null` when it holds none. */
export function requestAlert(event: Pick<DashPayNews, "events">, nameOf: (contact: string) => string | null): Alert | null {
  const from = [...new Set(event.events.filter((e) => e.kind === "requestReceived" && e.contact !== null).map((e) => e.contact!))];
  if (from.length === 0) return null;
  if (from.length > 1) return { title: COPY.requestsTitle, body: t("dashpay.alerts.requestsBody", { count: from.length }) };
  const who = nameOf(from[0]);
  return { title: COPY.requestTitle, body: who === null ? t("dashpay.alerts.requestBodySomeone") : t("dashpay.alerts.requestBody", { who }) };
}

/** A `dashPayNews` that brings contact requests posts one notification, where the device shows them. */
export async function alertDashPayNews(backend: Pick<Backend, "dashpayContacts">, event: DashPayNews): Promise<void> {
  if (!device.info.capabilities.notifications) return;
  if (!event.events.some((e) => e.kind === "requestReceived")) return;
  const from = new Set(event.events.filter((e) => e.kind === "requestReceived").map((e) => e.contact));
  const read = () =>
    backend
      .dashpayContacts(event.walletId, event.identity, { sections: ["requests"], sort: "dateAdded", text: null })
      .then((l) => l.sections.flatMap((s) => s.contacts))
      .catch(() => null);
  let waiting = (await read()) ?? [];
  // Several requests are counted, not named.
  for (let i = 0; i < NAME_READS && from.size === 1 && waiting.some((c) => from.has(c.contact) && !c.username); i++) {
    await new Promise((r) => setTimeout(r, NAME_READ_EVERY_MS));
    const now = await read();
    // Answered meanwhile: nothing left to announce.
    if (now && !now.some((c) => from.has(c.contact))) return;
    waiting = now ?? waiting;
  }
  const alert = requestAlert(event, (id) => {
    const c = waiting.find((w) => w.contact === id);
    return c ? publicName(c) : null;
  });
  if (alert) await device.notify(alert.title, alert.body);
}

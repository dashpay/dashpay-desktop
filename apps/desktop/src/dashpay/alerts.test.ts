// OS notifications for DashPay news (dashpay/alerts.ts): what the progress screen's button offers,
// and what a registration's end and an incoming contact request post.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { ContactList, DashPayEventInfo, DashPayStatus } from "../api/generated/types";
import { device } from "../app/device";
import { alertDashPayNews, progressOffer, publicName, registrationAlert, requestAlert } from "./alerts";

const caps = (notifications: boolean) => ({
  haptics: false,
  share: false,
  nativeScan: false,
  biometrics: false,
  systemBack: true,
  screenCapture: false,
  pasteText: false,
  fileManager: false,
  launchAtLogin: false,
  selfUpdate: false,
  screenProtection: false,
  notifications,
  maps: false,
});
const phone = { mobile: true, capabilities: caps(true) };

const event = (kind: DashPayEventInfo["kind"], contact: string | null, id = 1): DashPayEventInfo => ({ id, kind, contact, reference: null, at: 1, readAt: null });
const ready: DashPayStatus = { kind: "ready", main: "id" };

describe("the progress screen's button", () => {
  it("goes Home on a computer, and asks to notify on a phone that can, for a new identity", () => {
    expect(progressOffer(true, { mobile: false, capabilities: caps(true) }, null)).toBe("home");
    expect(progressOffer(true, phone, null)).toBe("ok");
    expect(progressOffer(true, phone, "prompt")).toBe("ok");
    expect(progressOffer(true, phone, "granted")).toBe("notify");
  });

  it("says OK where no notification could follow: none on the phone, refused, or a name added to an identity", () => {
    expect(progressOffer(true, { mobile: true, capabilities: caps(false) }, null)).toBe("ok");
    expect(progressOffer(true, phone, "denied")).toBe("ok");
    expect(progressOffer(false, phone, "granted")).toBe("ok");
  });
});

describe("a registration's alert", () => {
  it("posts the name once the identity holds it, or the network's vote on it", () => {
    expect(registrationAlert("satoshi42", ready, ["satoshi42"])).toEqual({
      title: "Your username is ready",
      body: "@satoshi42 is yours. Friends can now find you and pay you by name.",
    });
    expect(registrationAlert("satoshi", { kind: "contestPending", identity: "id", label: "satoshi", endsAt: null, votePollMs: null, others: [] }, undefined)).toEqual({
      title: "Your username request is in",
      body: "The network is now voting on @satoshi.",
    });
  });

  it("names the armed username's own vote among several, and waits where only others are out for a vote", () => {
    const status: DashPayStatus = { kind: "contestPending", identity: "id", label: "alice", endsAt: 5, votePollMs: null, others: [{ label: "wonder", endsAt: 6 }] };
    expect(registrationAlert("wonder", status, undefined)?.body).toBe("The network is now voting on @wonder.");
    expect(registrationAlert("alice", status, undefined)?.body).toBe("The network is now voting on @alice.");
    expect(registrationAlert("satoshi", status, undefined)).toBeUndefined();
    expect(registrationAlert("satoshi", status, ["bob"])).toBeUndefined();
    // It still ends: with its own result while the others run on, or once no vote is open.
    expect(registrationAlert("satoshi", status, ["satoshi"])?.title).toBe("Your username is ready");
    expect(registrationAlert("satoshi", ready, ["bob"])?.title).toBe("Your username wasn't created");
  });

  it("says the name was not created when the identity is ready without it, or none came", () => {
    const failed = { title: "Your username wasn't created", body: "@satoshi42 couldn't be registered. Open DashPay to see why and try again." };
    expect(registrationAlert("satoshi42", ready, [])).toEqual(failed);
    expect(registrationAlert("satoshi42", { kind: "noIdentity", reason: null }, undefined)).toEqual(failed);
  });

  it("waits while the registration runs, the start-up is incomplete, or the identity's names are not read", () => {
    expect(registrationAlert("a", { kind: "registering", draft: "d" }, undefined)).toBeUndefined();
    expect(registrationAlert("a", { kind: "startupIncomplete", startup: {} as never }, undefined)).toBeUndefined();
    expect(registrationAlert("a", ready, undefined)).toBeUndefined();
  });
});

describe("a contact request's alert", () => {
  const names = (id: string) => (id === "heidi-id" ? "heidi" : null);

  it("names the one person who asked, or says someone when the name is not known yet", () => {
    expect(requestAlert({ events: [event("requestReceived", "heidi-id")] }, names)).toEqual({ title: "New contact request", body: "heidi wants to add you as a contact." });
    expect(requestAlert({ events: [event("requestReceived", "other")] }, names)?.body).toBe("Someone wants to add you as a contact.");
  });

  it("counts several people once each, and ignores every other event", () => {
    const events = [event("requestReceived", "a", 1), event("requestReceived", "b", 2), event("requestReceived", "a", 3), event("paymentReceived", "c", 4)];
    expect(requestAlert({ events }, names)).toEqual({ title: "New contact requests", body: "2 people want to add you as a contact." });
    expect(requestAlert({ events: [event("paymentReceived", "c"), event("requestAccepted", "d")] }, names)).toBeNull();
  });

  describe("a new person's username", () => {
    const notified = vi.fn();
    afterEach(() => {
      vi.useRealTimers();
      vi.restoreAllMocks();
      notified.mockReset();
    });
    const contact = "GrAC3eQhZmKGwKu4R7PDuBkaxWDcXuspNwGM8RHm9ZsZ";
    const waiting = (username: string | null) =>
      ({ sections: [{ section: "requests", contacts: [{ contact, displayName: "Grace", username }] }], updating: false }) as unknown as ContactList;
    /** The alert posted when the contact list first knows the username on read `known`. */
    const post = async (known: number, answer = (list: ContactList, _read: number): ContactList => list) => {
      vi.useFakeTimers();
      vi.spyOn(device, "info", "get").mockReturnValue({ ...device.info, ...phone });
      vi.spyOn(device, "notify").mockImplementation(notified);
      let reads = 0;
      const dashpayContacts = async () => answer(waiting(++reads >= known ? "grace" : null), reads);
      const done = alertDashPayNews({ dashpayContacts }, { kind: "dashPayNews", network: "testnet", walletId: "w", identity: "i", events: [event("requestReceived", contact)] } as Parameters<typeof alertDashPayNews>[1]);
      await vi.runAllTimersAsync();
      await done;
      return { body: notified.mock.lastCall?.[1], reads };
    };

    it("is waited for while the wallet does not know it yet", async () => {
      expect(await post(1)).toEqual({ body: "Grace (@grace) wants to add you as a contact.", reads: 1 });
      expect(await post(3)).toEqual({ body: "Grace (@grace) wants to add you as a contact.", reads: 3 });
    });

    it("keeps the name read first through a failed read, and says nothing of a request answered meanwhile", async () => {
      const failing = (list: ContactList, read: number) => {
        if (read > 1) throw new Error("offline");
        return list;
      };
      expect((await post(Infinity, failing)).body).toBe("Grace (GrAC3e…9ZsZ) wants to add you as a contact.");
      notified.mockClear();
      const answered = (list: ContactList, read: number) => (read > 1 ? ({ sections: [], updating: false } as ContactList) : list);
      expect(await post(Infinity, answered)).toEqual({ body: undefined, reads: 2 });
    });

    it("gives way to the short identity id once it does not come", async () => {
      expect((await post(Infinity)).body).toBe("Grace (GrAC3e…9ZsZ) wants to add you as a contact.");
    });
  });

  it("names people publicly, never by the user's private alias", () => {
    const contact = "GrAC3eQhZmKGwKu4R7PDuBkaxWDcXuspNwGM8RHm9ZsZ";
    expect(publicName({ displayName: "Grace Hopper", username: "grace", contact })).toBe("Grace Hopper (@grace)");
    expect(publicName({ displayName: "grace", username: null, contact })).toBe("grace (GrAC3e…9ZsZ)");
    expect(publicName({ displayName: " ", username: "heidi", contact })).toBe("@heidi");
    expect(publicName({ displayName: null, username: null, contact })).toBe("GrAC3e…9ZsZ");
  });
});

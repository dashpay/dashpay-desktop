import { initials } from "../contacts/model";
import { describe, expect, it } from "vitest";
import { walletAvatarLetter, walletDisplayName } from "./walletName";

describe("walletDisplayName", () => {
  it("prefers a user-set name even when it looks like a default", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: "Wallet 1", dpnsUsername: "alice" })).toBe("Wallet 1");
    expect(walletDisplayName({ name: "Savings", customName: "  Savings  ", dpnsUsername: "alice" })).toBe("Savings");
  });

  it("falls back to the verified DPNS label", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: "alice" })).toBe("alice.dash");
    expect(walletDisplayName({ name: "Wallet 1", customName: " ", dpnsUsername: " @alice.DASH " })).toBe("alice.dash");
  });

  it("falls back to the live identity's username when the summary has no verified one", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: null }, "testuser")).toBe("testuser.dash");
    expect(walletDisplayName({ name: "Wallet 1", customName: " ", dpnsUsername: null }, " @testuser.DASH ")).toBe("testuser.dash");
  });

  it("keeps a user-set name ahead of the live identity's username", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: "Wallet 1", dpnsUsername: null }, "testuser")).toBe("Wallet 1");
    expect(walletDisplayName({ name: "Wallet 1", customName: "Savings", dpnsUsername: "alice" }, "testuser")).toBe("Savings");
  });

  it("shows the live identity's username over an older summary label, and the summary when the live one is unknown", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: "alice" }, "alice2")).toBe("alice2.dash");
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: "alice" }, null)).toBe("alice.dash");
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: "alice" }, "  ")).toBe("alice.dash");
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: null }, null)).toBe("Wallet 1");
  });

  it("keeps the default when there is no custom name or DPNS label", () => {
    expect(walletDisplayName({ name: "Wallet 1", customName: null, dpnsUsername: null })).toBe("Wallet 1");
  });

  it("derives the avatar letters as a contact's are, from the same name", () => {
    expect(walletAvatarLetter("alice.dash")).toBe("A");
    expect(walletAvatarLetter("DW Compare")).toBe(initials("DW Compare"));
    expect(walletAvatarLetter("DW Compare")).toBe("DC");
    expect(walletAvatarLetter("Savings")).toBe("S");
    expect(walletAvatarLetter("Wallet 3")).toBe("W");
    expect(walletAvatarLetter("")).toBe("?");
  });
});

import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppError } from "../api/generated/commands";
import { closeWalletGate, resetWalletGate } from "../api/lockGate";
import { t } from "../i18n";
import { checkErrorText, mayHaveMoved, moveErrorText, readMovedNames } from "./oldIdentity";

const error = (code: AppError["code"], message = ""): AppError => ({ code, message, data: null });
const problem = (key: "unsure" | "failed" | "credits" | "unavailable") => t(`dashpay.oldIdentity.problem.${key}`);

describe("moving a username with an old identity's key", () => {
  it("says a move may still go through only when it may have been sent", () => {
    for (const code of ["platform.broadcast_unknown", "platform.proof_invalid", "storage"] as const) expect(moveErrorText(error(code))).toBe(problem("unsure"));
    for (const code of ["platform.restored", "platform.context_unavailable", "platform.timeout", "platform.trust_mismatch", "platform.unavailable", "identity.not_found", "invalid_argument", "platform.insufficient_credits", "internal"] as const)
      expect(moveErrorText(error(code)), code).not.toBe(problem("unsure"));
  });

  it("keeps an unanswered move open when a later try fails without saying why", () => {
    for (const code of ["platform.broadcast_unknown", "platform.timeout", "platform.unavailable", "storage"] as const) expect(mayHaveMoved(error(code)), code).toBe(true);
    for (const code of ["platform.restored", "platform.insufficient_credits", "invalid_argument", "identity.not_found", "internal"] as const) expect(mayHaveMoved(error(code)), code).toBe(false);
    expect(moveErrorText(error("internal"))).toBe(problem("failed"));
    for (const code of ["internal", "invalid_argument", "identity.not_found"] as const) expect(moveErrorText(error(code), true), code).toBe(problem("unsure"));
    expect(moveErrorText(error("platform.insufficient_credits"), true)).toBe(problem("credits"));
  });

  it("names what the user can do about each refusal", () => {
    expect(moveErrorText(error("platform.restored"))).toBe(t("storeUpgrade.restore.platformRestored"));
    expect(moveErrorText(error("platform.insufficient_credits"))).toBe(problem("credits"));
    expect(moveErrorText(error("invalid_argument"))).toBe(problem("failed"));
    for (const text of [checkErrorText, moveErrorText]) {
      expect(text(error("platform.context_unavailable"))).toBe(t("dashpay.registration.startError.notSynced"));
      expect(text(error("platform.timeout"))).toBe(t("common.tookTooLong"));
      expect(text(error("platform.unavailable"))).toBe(problem("unavailable"));
    }
  });
});

describe("the names after a move", () => {
  const locked = { code: "vault.locked", message: "", data: { kind: "lockGate" } };
  afterEach(() => resetWalletGate());

  it("are read at once, and one failed read is not repeated", async () => {
    resetWalletGate();
    const refreshUsernames = vi.fn().mockRejectedValue(error("platform.unavailable"));
    await readMovedNames({ refreshUsernames }, new QueryClient(), "w", "me");
    expect(refreshUsernames.mock.calls).toEqual([["w", "me"]]);
  });

  it("wait for the unlock, also when the lock comes as they are read", async () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const refreshUsernames = vi.fn().mockImplementationOnce(() => (closeWalletGate(client), Promise.reject(locked))).mockResolvedValue(null);
    const read = readMovedNames({ refreshUsernames }, client, "w", "me");
    await new Promise((r) => setTimeout(r));
    expect(refreshUsernames).not.toHaveBeenCalled();
    resetWalletGate();
    await new Promise((r) => setTimeout(r));
    expect(refreshUsernames).toHaveBeenCalledTimes(1);
    resetWalletGate();
    await read;
    expect(refreshUsernames).toHaveBeenCalledTimes(2);
  });

  it("are read again when a refusal comes after the unlock", async () => {
    resetWalletGate();
    const refreshUsernames = vi.fn().mockRejectedValueOnce(locked).mockResolvedValue(null);
    await readMovedNames({ refreshUsernames }, new QueryClient(), "w", "me");
    expect(refreshUsernames).toHaveBeenCalledTimes(2);
  });
});

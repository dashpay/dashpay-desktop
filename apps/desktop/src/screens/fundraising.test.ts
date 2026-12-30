import { describe, expect, it } from "vitest";
import { failureText } from "../onboarding/model";
import { viewingKeyErrorText } from "./FundraisingSheet";

const err = (code: string) => ({ code, message: code, data: null });

describe("the viewing key's reveal errors", () => {
  it("read the engine's grant and seed refusals as the vault's", () => {
    expect(viewingKeyErrorText(err("platform.grant_invalid"))).toBe(failureText(err("vault.grant_invalid")));
    expect(viewingKeyErrorText(err("platform.signer_unavailable"))).toBe(failureText(err("vault.locked")));
    expect(viewingKeyErrorText(err("vault.throttled"))).toBe(failureText(err("vault.throttled")));
    expect(viewingKeyErrorText(new Error("boom"))).toBe(failureText(new Error("boom")));
  });
});

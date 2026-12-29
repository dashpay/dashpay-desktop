import { describe, expect, it } from "vitest";
import type { PaymentSyncName } from "../../api/generated/types";
import { appError } from "../../onboarding/testWorld";
import { paymentSyncText, stoppedAfterMove, syncRefusalText } from "./paymentSync";

describe("why a payment that moves Dash first can't start", () => {
  it("is the same sentence in the review and in the engine's refusal, one for each state", () => {
    const states: Record<Exclude<PaymentSyncName, "ready">, string> = {
      starting: "still starting",
      checking: "checking its stored blocks",
      stopped: "Syncing has stopped",
      rescanning: "The wallet is still syncing. Try again once it has finished.",
      rescanInterrupted: "The last check was interrupted",
      rescanFirst: "held until a check finishes",
      onHold: "Syncing waits for Wi-Fi",
    };
    for (const [state, words] of Object.entries(states)) {
      const refusal = appError("platform.sync_not_ready", { kind: "reason", reason: state });
      expect(paymentSyncText(state as PaymentSyncName)).toContain(words);
      expect(syncRefusalText(refusal)).toBe(paymentSyncText(state as PaymentSyncName));
    }
    expect(paymentSyncText("ready")).toBeNull();
  });

  it("says how to sync again: a restart, or Wi-Fi where the sync only waits for that", () => {
    const [stopped, held] = [stoppedAfterMove(true, false, "stopped"), stoppedAfterMove(true, false, "onHold")];
    expect(stopped).toMatch(/pay from your Dash wallet\. To start the sync again, restart the app\.$/);
    expect(held).toMatch(/pay from your Dash wallet\. To sync again, connect to Wi-Fi, or choose Download now on Home\.$/);
    expect(held).not.toContain("restart");
  });
});

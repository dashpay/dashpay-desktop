import { afterEach, expect, it, vi } from "vitest";
import { EARLIER_LOOK_MS, earlierPaymentsInTime } from "./pending";

afterEach(() => void vi.useRealTimers());

it("waits for the earlier payments no longer than its limit, and then says that they weren't read", async () => {
  vi.useFakeTimers();
  const found = [{ txid: "c0", duffs: 1, state: "arrived" as const }];
  await expect(earlierPaymentsInTime({ earlierPayments: async () => found }, "w", "tdash1z", null)).resolves.toEqual(found);
  expect(vi.getTimerCount()).toBe(0);
  const ended = vi.fn();
  void earlierPaymentsInTime({ earlierPayments: () => new Promise(() => {}) }, "w", "tdash1z", null).catch(ended);
  await vi.advanceTimersByTimeAsync(EARLIER_LOOK_MS - 1);
  expect(ended).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ended).toHaveBeenCalledOnce();
});

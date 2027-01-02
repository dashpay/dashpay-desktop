import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { EARLIER_LOOK_MS, earlierPaymentsInTime } from "./pending";

afterEach(() => void vi.useRealTimers());

it("waits for the earlier payments no longer than its limit, and then says that they weren't read", async () => {
  vi.useFakeTimers();
  const found = [{ txid: "c0", duffs: 1, state: "arrived" as const, from: "dash" as const, unsure: false, abandoned: false }];
  await expect(earlierPaymentsInTime({ earlierPayments: async () => found }, "w", "tdash1z", null)).resolves.toEqual(found);
  expect(vi.getTimerCount()).toBe(0);
  const ended = vi.fn();
  void earlierPaymentsInTime({ earlierPayments: () => new Promise(() => {}) }, "w", "tdash1z", null).catch(ended);
  await vi.advanceTimersByTimeAsync(EARLIER_LOOK_MS - 1);
  expect(ended).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ended).toHaveBeenCalledOnce();
});

it("a look that was cancelled fails nothing once its limit has passed", async () => {
  vi.useFakeTimers();
  const client = new QueryClient();
  let looks = 0;
  const look = () => earlierPaymentsInTime({ earlierPayments: () => (looks++ === 0 ? new Promise(() => {}) : Promise.resolve([])) }, "w", "tdash1z", null);
  const seen: string[] = [];
  const stop = new QueryObserver(client, { queryKey: ["look"], queryFn: look, retry: false }).subscribe(({ status }) => void seen.push(status));
  await vi.advanceTimersByTimeAsync(1_000);
  void client.cancelQueries({ queryKey: ["look"] });
  await client.invalidateQueries({ queryKey: ["look"] });
  await vi.advanceTimersByTimeAsync(2 * EARLIER_LOOK_MS);
  expect(looks).toBe(2);
  expect(client.getQueryState(["look"])).toMatchObject({ status: "success", data: [], error: null });
  expect(seen).not.toContain("error");
  stop();
  client.clear();
});

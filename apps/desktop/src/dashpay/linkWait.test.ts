import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { LinkWait } from "./linkWait";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

function waiting() {
  const read = vi.fn();
  const wait = new LinkWait(read);
  wait.setReady(false);
  return { read, wait };
}

it("reads again after ten seconds, once", () => {
  const { read, wait } = waiting();
  wait.repeatLater();
  vi.advanceTimersByTime(9_999);
  expect(read).not.toHaveBeenCalled();
  vi.advanceTimersByTime(30_000);
  expect(read).toHaveBeenCalledTimes(1);
});

it("reads again at once when the network is ready, and not a second time later", () => {
  const { read, wait } = waiting();
  wait.repeatLater();
  wait.setReady(false);
  expect(read).not.toHaveBeenCalled();
  wait.setReady(true);
  expect(read).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(30_000);
  wait.setReady(false);
  wait.setReady(true);
  expect(read).toHaveBeenCalledTimes(1);
});

it("reads nothing without a sheet, and again once there is one", () => {
  const { read, wait } = waiting();
  wait.pause();
  wait.repeatLater();
  wait.setReady(true);
  vi.advanceTimersByTime(30_000);
  expect(read).not.toHaveBeenCalled();
  wait.resume();
  expect(read).toHaveBeenCalledTimes(1);
});

it("reads nothing once the request is over", () => {
  const { read, wait } = waiting();
  wait.repeatLater();
  wait.clear();
  wait.setReady(true);
  wait.pause();
  wait.resume();
  vi.advanceTimersByTime(30_000);
  expect(read).not.toHaveBeenCalled();
});

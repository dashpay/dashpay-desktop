import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetWalletGate } from "./lockGate";
import type { TrezorPrompt } from "./generated/types";
import { answerTrezorPrompt, closeTrezorPrompts, currentTrezorPrompt, POLL_MS, runTrezorOperation, trezorOperationPending, type TrezorPromptApi } from "./trezorPrompt";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const PIN: TrezorPrompt = { promptId: "p1", kind: "pin" };
const PASSPHRASE: TrezorPrompt = { promptId: "p2", kind: "passphrase" };

function device(prompts: (TrezorPrompt | null)[] = []) {
  let shown: TrezorPrompt | null = null;
  const api = {
    trezorCancel: vi.fn(async () => true),
    trezorPrompt: vi.fn(async () => (prompts.length ? (shown = prompts.shift()!) : shown)),
    trezorReply: vi.fn(async () => true),
  } satisfies TrezorPromptApi;
  return api;
}

function start<T>(api: TrezorPromptApi) {
  const op = deferred<T>();
  const ids: string[] = [];
  const result = runTrezorOperation(api, (operationId) => {
    ids.push(operationId);
    return op.promise;
  });
  result.catch(() => undefined);
  return { op, ids, result };
}

const tick = () => vi.advanceTimersByTimeAsync(POLL_MS);

beforeEach(() => {
  vi.useFakeTimers();
  resetWalletGate(false);
});

afterEach(async () => {
  closeTrezorPrompts();
  await vi.runOnlyPendingTimersAsync();
  vi.useRealTimers();
});

describe("Trezor prompts", () => {
  it("keeps the first address on screen through device confirmation and acknowledges rendering only once", async () => {
    const address = { promptId: "first", kind: "pairAddress", address: "fixture" } as const;
    const api = device([address, null]);
    const { ids, result, op } = start<string>(api);
    await tick();
    const prompt = currentTrezorPrompt()!;
    answerTrezorPrompt(prompt, "");
    answerTrezorPrompt(prompt, "");
    await tick();
    expect(api.trezorReply).toHaveBeenCalledTimes(1);
    expect(api.trezorReply).toHaveBeenCalledWith(ids[0], "first", "", null);
    expect(api.trezorPrompt).toHaveBeenCalledTimes(1);
    expect(currentTrezorPrompt()).toEqual({ operationId: ids[0], ...address });
    op.resolve("confirmed");
    await expect(result).resolves.toBe("confirmed");
    expect(currentTrezorPrompt()).toBeNull();
  });

  it("reads the operation's own prompt while it is pending, sends the answer once and stops reading when it settles", async () => {
    const api = device([PIN]);
    const { op, ids, result } = start<string>(api);
    expect(api.trezorPrompt).not.toHaveBeenCalled();
    await tick();
    expect(api.trezorPrompt).toHaveBeenCalledWith(ids[0]);
    expect(currentTrezorPrompt()).toEqual({ operationId: ids[0], promptId: "p1", kind: "pin" });
    answerTrezorPrompt(currentTrezorPrompt()!, "7");
    answerTrezorPrompt({ operationId: ids[0], promptId: "p1", kind: "pin" }, "7");
    expect(api.trezorReply).toHaveBeenCalledTimes(1);
    expect(api.trezorReply).toHaveBeenCalledWith(ids[0], "p1", "7", null);
    expect(currentTrezorPrompt()).toBeNull();
    await tick();
    expect(currentTrezorPrompt()).toBeNull();
    op.resolve("signature");
    await expect(result).resolves.toBe("signature");
    const reads = api.trezorPrompt.mock.calls.length;
    await tick();
    await tick();
    expect(api.trezorPrompt).toHaveBeenCalledTimes(reads);
    expect(trezorOperationPending()).toBe(false);
  });

  it("gives every operation a new id and refuses a second one while the first is pending", async () => {
    const api = device();
    const first = start<null>(api);
    await expect(runTrezorOperation(api, async () => null)).rejects.toMatchObject({ code: "hardware", data: { kind: "hardware", reason: "busy" } });
    first.op.resolve(null);
    await first.result;
    const second = start<null>(api);
    second.op.resolve(null);
    await second.result;
    expect(second.ids[0]).not.toBe(first.ids[0]);
  });

  it("reads one prompt at a time", async () => {
    const read = deferred<TrezorPrompt | null>();
    const api = { ...device(), trezorPrompt: vi.fn(() => read.promise) };
    const { op, result } = start<null>(api);
    await tick();
    await tick();
    await tick();
    expect(api.trezorPrompt).toHaveBeenCalledTimes(1);
    read.resolve(null);
    op.resolve(null);
    await result;
  });

  it("drops a prompt read that answers after the operation settled", async () => {
    const read = deferred<TrezorPrompt | null>();
    const api = { ...device(), trezorPrompt: vi.fn(() => read.promise) };
    const { op, result } = start<null>(api);
    await tick();
    op.resolve(null);
    await result;
    read.resolve(PIN);
    await tick();
    expect(currentTrezorPrompt()).toBeNull();
  });

  it("fails the operation at once when a read fails, and drops its late answer", async () => {
    const api = device();
    const failure = { code: "internal", message: "read failed", data: null };
    api.trezorPrompt.mockRejectedValueOnce(failure);
    const { op, ids, result } = start<string>(api);
    await tick();
    await expect(result).rejects.toBe(failure);
    expect(api.trezorCancel).toHaveBeenCalledWith(ids[0]);
    expect(trezorOperationPending()).toBe(false);
    op.resolve("late signature");
    const next = start<null>(api);
    next.op.resolve(null);
    await expect(next.result).resolves.toBeNull();
  });

  it("fails closed when a reply is refused or fails", async () => {
    const refused = device([PIN]);
    refused.trezorReply.mockResolvedValueOnce(false);
    const first = start<null>(refused);
    await tick();
    answerTrezorPrompt(currentTrezorPrompt()!, "7");
    await expect(first.result).rejects.toMatchObject({ data: { kind: "hardware", reason: "protocol" } });

    expect(refused.trezorCancel).toHaveBeenCalledWith(first.ids[0]);
    const failing = device([PIN]);
    failing.trezorCancel.mockRejectedValueOnce(new Error("offline"));
    const failure = { code: "internal", message: "reply failed", data: null };
    failing.trezorReply.mockRejectedValueOnce(failure);
    const second = start<null>(failing);
    await tick();
    answerTrezorPrompt(currentTrezorPrompt()!, null);
    await expect(second.result).rejects.toBe(failure);
    expect(failing.trezorCancel).toHaveBeenCalledWith(second.ids[0]);
    expect(currentTrezorPrompt()).toBeNull();
  });

  it("does not show a prompt again once answered, and shows the next one", async () => {
    const api = device([PIN, PIN, PASSPHRASE]);
    const { op, ids, result } = start<null>(api);
    await tick();
    answerTrezorPrompt(currentTrezorPrompt()!, "1");
    await tick();
    expect(currentTrezorPrompt()).toBeNull();
    await tick();
    expect(currentTrezorPrompt()).toEqual({ operationId: ids[0], promptId: "p2", kind: "passphrase" });
    answerTrezorPrompt(currentTrezorPrompt()!, "");
    expect(api.trezorReply).toHaveBeenLastCalledWith(ids[0], "p2", "", null);
    op.resolve(null);
    await result;
  });

  it("cancels the shown prompt and every later one unseen once the wallet locks", async () => {
    const api = device([PIN, PASSPHRASE]);
    const { op, ids, result } = start<null>(api);
    await tick();
    expect(currentTrezorPrompt()?.kind).toBe("pin");
    resetWalletGate(true);
    expect(currentTrezorPrompt()).toBeNull();
    expect(api.trezorCancel).toHaveBeenCalledWith(ids[0]);
    await tick();
    expect(currentTrezorPrompt()).toBeNull();
    expect(api.trezorReply).not.toHaveBeenCalled();
    op.reject({ code: "hardware", message: "cancelled", data: { kind: "hardware", reason: "cancelled" } });
    await expect(result).rejects.toMatchObject({ data: { reason: "cancelled" } });
    resetWalletGate(false);
    const next = start<null>(device([PIN]));
    await tick();
    expect(currentTrezorPrompt()).toEqual({ operationId: next.ids[0], promptId: "p1", kind: "pin" });
    next.op.resolve(null);
    await next.result;
    expect(currentTrezorPrompt()).toBeNull();
  });

  it("cancels when the user leaves, and ignores an answer to another operation's prompt", async () => {
    const api = device([PIN]);
    const { op, ids, result } = start<null>(api);
    await tick();
    answerTrezorPrompt({ operationId: "other", promptId: "p1", kind: "pin" }, "7");
    expect(api.trezorReply).not.toHaveBeenCalled();
    closeTrezorPrompts();
    expect(api.trezorCancel).toHaveBeenCalledWith(ids[0]);
    expect(currentTrezorPrompt()).toBeNull();
    op.resolve(null);
    await expect(result).rejects.toMatchObject({ data: { reason: "cancelled" } });
  });

  it("cancels before the first read and retries a registration race with the same operation id", async () => {
    const api = device([PIN]);
    api.trezorCancel.mockResolvedValueOnce(false);
    const { ids, result } = start<null>(api);
    closeTrezorPrompts();
    await expect(result).rejects.toMatchObject({ data: { reason: "cancelled" } });
    await tick();
    expect(api.trezorCancel.mock.calls).toEqual([[ids[0]], [ids[0]]]);
    expect(api.trezorPrompt).not.toHaveBeenCalled();
  });

  it("cancels a prompt of a kind it does not know and fails the operation", async () => {
    const api = device([{ promptId: "p9", kind: "button" as never }]);
    const { ids, result } = start<null>(api);
    await tick();
    await expect(result).rejects.toMatchObject({ data: { kind: "hardware", reason: "protocol" } });
    expect(api.trezorCancel).toHaveBeenCalledWith(ids[0]);
    expect(currentTrezorPrompt()).toBeNull();
  });
});

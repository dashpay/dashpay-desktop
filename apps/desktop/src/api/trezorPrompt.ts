import { useSyncExternalStore } from "react";
import type { AppError, HardwareReason, TrezorPrompt } from "./generated/types";
import { subscribeWalletGate, walletGateClosed } from "./lockGate";

export interface TrezorPromptApi {
  trezorCancel(operationId: string): Promise<boolean>;
  trezorPrompt(operationId: string): Promise<TrezorPrompt | null>;
  trezorReply(operationId: string, promptId: string, answer: string | null, confirmation: string | null): Promise<boolean>;
}

export type ShownTrezorPrompt = TrezorPrompt & { operationId: string };

export const POLL_MS = 200;

const KINDS: ReadonlySet<string> = new Set<TrezorPrompt["kind"]>(["pin", "passphrase", "pairPassphrase", "pairAddress"]);

const hardwareError = (reason: HardwareReason): AppError => ({ code: "hardware", message: `trezor: ${reason}`, data: { kind: "hardware", reason } });

let shown: ShownTrezorPrompt | null = null;
let active: Session | null = null;
const watchers = new Set<() => void>();

function show(prompt: ShownTrezorPrompt | null) {
  if (shown === prompt) return;
  shown = prompt;
  for (const watcher of watchers) watcher();
}

export const currentTrezorPrompt = (): ShownTrezorPrompt | null => shown;

function subscribeTrezorPrompt(watcher: () => void): () => void {
  watchers.add(watcher);
  return () => void watchers.delete(watcher);
}

export const useTrezorPrompt = (): ShownTrezorPrompt | null => useSyncExternalStore(subscribeTrezorPrompt, currentTrezorPrompt, () => null);

export const trezorOperationPending = (): boolean => active !== null;

class Session {
  readonly answered = new Set<string>();
  prompt: ShownTrezorPrompt | null = null;
  over = false;
  #reject!: (e: unknown) => void;
  readonly failed = new Promise<never>((_, reject) => (this.#reject = reject));

  constructor(
    readonly operationId: string,
    readonly api: TrezorPromptApi,
  ) {}

  fail(e: unknown) {
    if (this.over) return;
    this.end();
    this.#reject(e);
    void this.#cancel();
  }

  async #cancel() {
    try {
      if (await this.api.trezorCancel(this.operationId)) return;
      // Teardown can race the native command registering its operation.
      await new Promise((r) => setTimeout(r, POLL_MS));
      await this.api.trezorCancel(this.operationId);
    } catch {
      // The native deadline still bounds the wait if IPC is down.
    }
  }

  close() {
    this.fail(hardwareError("cancelled"));
  }

  async poll() {
    for (;;) {
      await new Promise((r) => setTimeout(r, POLL_MS));
      if (this.over) return;
      let prompt: TrezorPrompt | null;
      try {
        prompt = await this.api.trezorPrompt(this.operationId);
      } catch (e) {
        return this.fail(e);
      }
      if (this.over) return;
      this.#see(prompt);
      // This is the last prompt. Keep it visible until the device accepts or refuses.
      if (prompt?.kind === "pairAddress") return;
    }
  }

  #see(prompt: TrezorPrompt | null) {
    if (prompt === null) return this.#hide();
    if (this.answered.has(prompt.promptId) || this.prompt?.promptId === prompt.promptId) return;
    if (!KINDS.has(prompt.kind) || (prompt.kind === "pairAddress" && !prompt.address)) return this.fail(hardwareError("protocol"));
    this.prompt = { ...prompt, operationId: this.operationId };
    show(this.prompt);
  }

  #hide() {
    if (!this.prompt) return;
    this.prompt = null;
    show(null);
  }

  async answer(promptId: string, answer: string | null, confirmation: string | null) {
    if (this.answered.has(promptId)) return;
    this.answered.add(promptId);
    if (this.prompt?.promptId === promptId && this.prompt.kind !== "pairAddress") this.#hide();
    let accepted: boolean;
    try {
      accepted = await this.api.trezorReply(this.operationId, promptId, answer, confirmation);
    } catch (e) {
      return this.fail(e);
    }
    if (!accepted) this.fail(hardwareError(answer === null ? "cancelled" : "protocol"));
  }

  end() {
    this.over = true;
    this.#hide();
  }
}

export async function runTrezorOperation<T>(api: TrezorPromptApi, start: (operationId: string) => Promise<T>, signal?: AbortSignal): Promise<T> {
  if (signal?.aborted) throw hardwareError("cancelled");
  if (active) throw hardwareError("busy");
  const session = new Session(crypto.randomUUID(), api);
  active = session;
  const cancel = () => session.close();
  signal?.addEventListener("abort", cancel);
  const stopLockWatch = subscribeWalletGate(() => {
    if (walletGateClosed()) session.close();
  });
  try {
    const operation = start(session.operationId);
    void session.poll();
    return await Promise.race([operation, session.failed]);
  } finally {
    signal?.removeEventListener("abort", cancel);
    stopLockWatch();
    session.end();
    if (active === session) active = null;
  }
}

export function answerTrezorPrompt(prompt: ShownTrezorPrompt, answer: string | null, confirmation: string | null = null) {
  const session = active;
  if (!session || session.over || session.operationId !== prompt.operationId || session.prompt?.promptId !== prompt.promptId) return;
  void session.answer(prompt.promptId, answer, confirmation);
}

export function closeTrezorPrompts() {
  active?.close();
}

if (typeof window !== "undefined") window.addEventListener("pagehide", closeTrezorPrompts);

// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).

import type { AppError } from "../api/generated/commands";
import type { HardwareReason, TrezorPrompt } from "../api/generated/types";
import type { Handlers } from "./handlers";
import type { World } from "./scenarios";
import { makeIds, prng } from "./wallet";

export const fixtureTrezorAddress = () => makeIds(prng(444)).address();

export interface FixtureTrezor {
  pin?: string;
  passphrase?: boolean;
  account?: "standard" | "hidden" | "alternate";
  /** Its safety checks are set to Prompt: it opens paths outside the Dash accounts. */
  prompts?: boolean;
}

function fixtureAccount(answer: string): FixtureTrezor["account"] {
  switch (answer) {
    case "": return "standard";
    case "Fixture hidden wallet": return "hidden";
    case "Fixture alternate wallet": return "alternate";
    default: return undefined;
  }
}

const TREZOR_OPERATIONS: ReadonlySet<string> = new Set(["trezor_account", "trezor_verify_address", "trezor_sign_message", "trezor_sign_psbt"]);

const MAX_BYTES = 50;

interface Operation {
  prompt: TrezorPrompt | null;
  rest: TrezorPrompt["kind"][];
  end(error?: AppError): void;
}

const operations = new Map<string, Operation>();
let promptSeq = 0;

const hardware = (reason: HardwareReason): AppError => ({ code: "hardware", message: reason, data: { kind: "hardware", reason } });

function next(op: Operation) {
  const kind = op.rest.shift();
  if (kind === undefined) {
    op.prompt = null;
    return op.end();
  }
  const promptId = `prompt-${++promptSeq}`;
  op.prompt = kind === "pairAddress" ? { promptId, kind, address: fixtureTrezorAddress() } : { promptId, kind };
}

export function trezorPromptsFor(world: World, command: string, payload: unknown): Promise<void> | null {
  if (!TREZOR_OPERATIONS.has(command)) return null;
  const { operationId } = (payload ?? {}) as { operationId?: unknown };
  if (typeof operationId !== "string" || operationId === "" || operations.has(operationId)) {
    return Promise.reject<void>({ code: "invalid_argument", message: "the fixture needs a new Trezor operation id", data: null } satisfies AppError);
  }
  if (operations.size > 0) return Promise.reject<void>(hardware("busy"));
  const device = world.settings.trezor;
  const rest: TrezorPrompt["kind"][] = [];
  if (device?.pin) rest.push("pin");
  if (device?.passphrase) rest.push(command === "trezor_account" ? "pairPassphrase" : "passphrase");
  if (command === "trezor_account") rest.push("pairAddress");
  if (rest.length === 0) return null;
  return new Promise<void>((resolve, reject) => {
    const op: Operation = {
      prompt: null,
      rest,
      end: (error) => {
        operations.delete(operationId);
        if (error) reject(error);
        else resolve();
      },
    };
    operations.set(operationId, op);
    next(op);
  });
}

function checkAnswer(kind: TrezorPrompt["kind"], answer: string, confirmation: string | null, device: FixtureTrezor): HardwareReason | null {
  if (kind === "pairAddress") return answer === "" && confirmation === null ? null : "invalidInput";
  if (kind === "pin") {
    if (confirmation !== null || !/^[1-9]{1,50}$/.test(answer)) return "invalidInput";
    return answer === device.pin ? null : "wrongPin";
  }
  if (answer.includes("\0") || answer !== answer.normalize("NFKD") || new TextEncoder().encode(answer).length > MAX_BYTES) return "invalidInput";
  if (kind === "pairPassphrase") {
    if (answer === "" && confirmation !== null) return "invalidInput";
    if (answer !== "" && confirmation !== answer) return "passphraseMismatch";
    const account = fixtureAccount(answer);
    if (!account) return "invalidInput";
    device.account = account;
    return null;
  }
  if (confirmation !== null) return "invalidInput";
  return fixtureAccount(answer) === (device.account ?? "standard") ? null : "mismatch";
}

export function trezorHandlers(): Handlers {
  return {
    trezor_cancel: ({ operationId }) => {
      const op = operations.get(operationId);
      if (!op) return false;
      op.end(hardware("cancelled"));
      return true;
    },
    trezor_prompt: ({ operationId }) => {
      const prompt = operations.get(operationId)?.prompt;
      return prompt ? { ...prompt } : null;
    },
    trezor_reply: ({ operationId, promptId, answer, confirmation }, { world }) => {
      const op = operations.get(operationId);
      if (!op || op.prompt?.promptId !== promptId) return false;
      const { kind } = op.prompt;
      op.prompt = null;
      if (answer === null) {
        op.end(hardware("cancelled"));
        return true;
      }
      const device = world.settings.trezor ?? {};
      const refused = checkAnswer(kind, answer, confirmation, device);
      if (refused) {
        op.end(hardware(refused));
        return true;
      }
      next(op);
      return true;
    },
  };
}

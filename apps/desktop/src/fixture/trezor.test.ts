import { describe, expect, it } from "vitest";
import type { Ctx } from "./handlers";
import type { World } from "./scenarios";
import { trezorHandlers, trezorPromptsFor, type FixtureTrezor } from "./trezor";

const handlers = trezorHandlers();

function setup(trezor: FixtureTrezor | undefined) {
  const world = { settings: { trezor } } as unknown as World;
  const ctx = { world, emit: () => undefined } as unknown as Ctx;
  const prompt = (operationId: string) => handlers.trezor_prompt!({ operationId }, ctx);
  const reply = (operationId: string, promptId: string, answer: string | null, confirmation: string | null = null) =>
    handlers.trezor_reply!({ operationId, promptId, answer, confirmation }, ctx);
  return { world, prompt, reply };
}

const settle = (p: Promise<void> | null) => p?.then(() => "ran", (e: { data?: { reason?: string } }) => e.data?.reason ?? "failed");

describe("the fixture's Trezor prompts", () => {
  it("runs at once with no PIN and passphrases off, and refuses a missing or reused operation id", async () => {
    const { world } = setup(undefined);
    expect(trezorPromptsFor(world, "trezor_verify_address", { operationId: "a" })).toBeNull();
    expect(trezorPromptsFor(world, "import_trezor_account", {})).toBeNull();
    await expect(trezorPromptsFor(world, "trezor_account", {})).rejects.toMatchObject({ code: "invalid_argument" });
    const paired = setup({ pin: "7" });
    const first = settle(trezorPromptsFor(paired.world, "trezor_account", { operationId: "same" }));
    await expect(trezorPromptsFor(paired.world, "trezor_verify_address", { operationId: "same" })).rejects.toMatchObject({ code: "invalid_argument" });
    paired.reply("same", paired.prompt("same")!.promptId, null);
    await expect(first).resolves.toBe("cancelled");
  });

  it("asks for the PIN by grid position and refuses a wrong one without asking again", async () => {
    const { world, prompt, reply } = setup({ pin: "75" });
    const wrong = settle(trezorPromptsFor(world, "trezor_sign_message", { operationId: "w" }));
    const pin = prompt("w")!;
    expect(pin.kind).toBe("pin");
    expect(reply("w", "other", "75")).toBe(false);
    expect(reply("w", pin.promptId, "57")).toBe(true);
    await expect(wrong).resolves.toBe("wrongPin");
    expect(prompt("w")).toBeNull();
    expect(reply("w", pin.promptId, "75")).toBe(false);
    const right = settle(trezorPromptsFor(world, "trezor_sign_message", { operationId: "r" }));
    expect(reply("r", prompt("r")!.promptId, "75")).toBe(true);
    await expect(right).resolves.toBe("ran");
    const bad = settle(trezorPromptsFor(world, "trezor_sign_message", { operationId: "b" }));
    reply("b", prompt("b")!.promptId, "70");
    await expect(bad).resolves.toBe("invalidInput");
  });

  it("pairs a hidden wallet only when both entries match, and keeps no passphrase", async () => {
    const { world, prompt, reply } = setup({ passphrase: true });
    const mismatch = settle(trezorPromptsFor(world, "trezor_account", { operationId: "m" }));
    const asked = prompt("m")!;
    expect(asked.kind).toBe("pairPassphrase");
    reply("m", asked.promptId, "Fixture hidden wallet", "fixture hiddem");
    await expect(mismatch).resolves.toBe("passphraseMismatch");
    const paired = settle(trezorPromptsFor(world, "trezor_account", { operationId: "p" }));
    reply("p", prompt("p")!.promptId, "Fixture hidden wallet", "Fixture hidden wallet");
    expect(prompt("p")?.kind).toBe("pairAddress");
    reply("p", prompt("p")!.promptId, "");
    await expect(paired).resolves.toBe("ran");
    expect(world.settings.trezor).toEqual({ passphrase: true, account: "hidden" });
    expect(JSON.stringify(world)).not.toContain("Fixture hidden wallet");
    const standard = settle(trezorPromptsFor(world, "trezor_verify_address", { operationId: "s" }));
    const later = prompt("s")!;
    expect(later.kind).toBe("passphrase");
    reply("s", later.promptId, "");
    await expect(standard).resolves.toBe("mismatch");
    for (const other of ["Fixture alternate wallet", "unknown"]) {
      const wrong = settle(trezorPromptsFor(world, "trezor_sign_psbt", { operationId: "wrong" }));
      reply("wrong", prompt("wrong")!.promptId, other);
      await expect(wrong).resolves.toBe("mismatch");
    }
    const hidden = settle(trezorPromptsFor(world, "trezor_sign_psbt", { operationId: "h" }));
    reply("h", prompt("h")!.promptId, "Fixture hidden wallet");
    await expect(hidden).resolves.toBe("ran");
  });
});

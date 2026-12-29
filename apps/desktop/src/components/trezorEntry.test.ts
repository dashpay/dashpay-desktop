import { describe, expect, it } from "vitest";
import { hiddenWalletAnswer, passphraseProblem, PIN_GRID, PIN_MAX, PinEntry } from "./trezorEntry";

describe("the Trezor PIN grid", () => {
  it("numbers its cells as the device does, top row first: 7 8 9, 4 5 6, 1 2 3", () => {
    expect(PIN_GRID).toEqual([
      [7, 8, 9],
      [4, 5, 6],
      [1, 2, 3],
    ]);
  });

  it("keeps up to 50 positions, deletes the last and hands them over once", () => {
    const entry = new PinEntry();
    expect(entry.take()).toBeNull();
    expect(entry.press(PIN_GRID[0][0])).toBe(true);
    expect(entry.press(PIN_GRID[2][2])).toBe(true);
    expect(entry.press(0)).toBe(false);
    expect(entry.press(10)).toBe(false);
    expect(entry.count).toBe(2);
    expect(entry.backspace()).toBe(true);
    expect(entry.press(PIN_GRID[1][1])).toBe(true);
    expect(entry.take()).toBe("75");
    expect(entry.count).toBe(0);
    expect(entry.take()).toBeNull();
    for (let i = 0; i < PIN_MAX + 5; i++) entry.press(1);
    expect(entry.count).toBe(PIN_MAX);
    entry.clear();
    expect(entry.count).toBe(0);
    expect(entry.backspace()).toBe(false);
  });
});

describe("a hidden wallet passphrase", () => {
  it("is measured in UTF-8 bytes after NFKD, up to 50, with no NUL and nothing trimmed", () => {
    expect(passphraseProblem("")).toBe("empty");
    expect(passphraseProblem("a".repeat(50))).toBeNull();
    expect(passphraseProblem("a".repeat(51))).toBe("tooLong");
    expect(passphraseProblem("é".repeat(17))).toBe("tooLong");
    expect(passphraseProblem("é".repeat(16))).toBeNull();
    expect(passphraseProblem("a\0b")).toBe("nul");
    expect(hiddenWalletAnswer("  spaced  ", null)).toEqual({ answer: "  spaced  ", confirmation: null });
    expect(hiddenWalletAnswer("é", null)).toEqual({ answer: "é", confirmation: null });
    expect(hiddenWalletAnswer("ﬁ", null)).toEqual({ answer: "fi", confirmation: null });
  });

  it("entered twice while pairing: both NFKD and equal, else a mismatch", () => {
    expect(hiddenWalletAnswer("été", "été")).toEqual({ answer: "été", confirmation: "été" });
    expect(hiddenWalletAnswer("secret", "Secret")).toEqual({ problem: "mismatch" });
    expect(hiddenWalletAnswer("secret", "secret ")).toEqual({ problem: "mismatch" });
    expect(hiddenWalletAnswer("", "")).toEqual({ problem: "empty" });
  });
});

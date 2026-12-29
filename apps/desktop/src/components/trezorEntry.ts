export const PIN_GRID: readonly (readonly number[])[] = [
  [7, 8, 9],
  [4, 5, 6],
  [1, 2, 3],
];

export const PIN_MAX = 50;
export const PASSPHRASE_MAX_BYTES = 50;

export class PinEntry {
  #positions = "";

  get count(): number {
    return this.#positions.length;
  }

  press(position: number): boolean {
    if (!Number.isInteger(position) || position < 1 || position > 9 || this.#positions.length >= PIN_MAX) return false;
    this.#positions += String(position);
    return true;
  }

  backspace(): boolean {
    if (this.#positions === "") return false;
    this.#positions = this.#positions.slice(0, -1);
    return true;
  }

  clear() {
    this.#positions = "";
  }

  take(): string | null {
    const positions = this.#positions;
    this.#positions = "";
    return positions === "" ? null : positions;
  }
}

export type PassphraseProblem = "empty" | "tooLong" | "nul" | "mismatch";

export const utf8Length = (text: string): number => new TextEncoder().encode(text).length;

export function passphraseProblem(text: string): Exclude<PassphraseProblem, "mismatch"> | null {
  const value = text.normalize("NFKD");
  if (value === "") return "empty";
  if (value.includes("\0")) return "nul";
  if (utf8Length(value) > PASSPHRASE_MAX_BYTES) return "tooLong";
  return null;
}

export function hiddenWalletAnswer(
  text: string,
  repeat: string | null,
): { answer: string; confirmation: string | null } | { problem: PassphraseProblem } {
  const problem = passphraseProblem(text);
  if (problem) return { problem };
  const answer = text.normalize("NFKD");
  if (repeat === null) return { answer, confirmation: null };
  const confirmation = repeat.normalize("NFKD");
  return confirmation === answer ? { answer, confirmation } : { problem: "mismatch" };
}

// Where an account is on a Trezor: a Dash account by its number, as Trezor Suite counts them, or
// any derivation path. dw-hw's `AccountPath` checks the path again.

/** The accounts a Trezor opens with strict safety checks: 0 to 100 in the path, 1 to 101 here. */
export const MAX_ACCOUNT = 101;
const MAX_STEPS = 6;
const HARDENED = 2 ** 31;

export type TrezorNetwork = "mainnet" | "testnet";

const coinType = (network: TrezorNetwork) => (network === "mainnet" ? 5 : 1);

export const accountPath = (network: TrezorNetwork, account: number) => `m/44'/${coinType(network)}'/${account - 1}'`;

/** The number of the Dash account at `path`; `null` for any other path. */
export function accountOf(network: string, path: string): number | null {
  if (network !== "mainnet" && network !== "testnet") return null;
  const index = /^m\/44'\/\d+'\/(\d+)'$/.exec(path)?.[1];
  const account = Number(index) + 1;
  return index !== undefined && account <= MAX_ACCOUNT && accountPath(network, account) === path ? account : null;
}

/** An account number as typed, or `null`. */
export function parseAccount(text: string): number | null {
  const digits = text.trim();
  const account = /^\d{1,3}$/.test(digits) ? Number(digits) : 0;
  return account >= 1 && account <= MAX_ACCOUNT ? account : null;
}

/** A path as typed (`m/` left out, `h` or a curly quote for `'`) in the form dw-hw reads, or `null`. */
export function parsePath(text: string): string | null {
  const steps = text.trim().replace(/^m\//i, "").split("/");
  if (steps.length > MAX_STEPS) return null;
  const read = steps.map((step) => /^(\d{1,10})(['’hH]?)$/.exec(step));
  if (read.some((step) => step === null || Number(step[1]) >= HARDENED)) return null;
  return `m/${read.map((step) => `${Number(step![1])}${step![2] ? "'" : ""}`).join("/")}`;
}

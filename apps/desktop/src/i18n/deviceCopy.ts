// Device-aware copy, in one place for every screen and every language. A message whose desktop
// wording is wrong on a phone ("this computer", a window, a folder, a keyboard shortcut, an
// OS-specific instruction) carries its other wording as a sibling key with a device suffix:
//
//   text: "… if this computer is lost.",
//   "text@mobile": "… if this device is lost.",
//
// `@ios` and `@android` exist for an instruction that names one OS's settings. `t` asks for the
// most specific wording the device has (`@ios`, then `@mobile`, then the message itself), so a
// desktop window always reads the message as written. A language translates a variant like any
// other key (`"home.backup.text@mobile": "…"`), and must when it translates the message itself
// (locales.test.ts holds it to that).
//
// The app's own name follows the device too: "DashPay Desktop" on a computer, "DashPay" on a phone
// or tablet, with Korean's particle after it fixed to the new last sound.

import type { DeviceInfo } from "../app/device";

export type DeviceVariant = "ios" | "android" | "mobile";
export const DEVICE_VARIANTS: readonly DeviceVariant[] = ["ios", "android", "mobile"];

/** `key`'s variant keys for this device, most specific first; none on a computer. */
export function variantKeys(key: string, info: Pick<DeviceInfo, "os" | "mobile">): string[] {
  if (!info.mobile) return [];
  return info.os === "ios" || info.os === "android" ? [`${key}@${info.os}`, `${key}@mobile`] : [`${key}@mobile`];
}

/** The base key of a variant key, or `null` for an ordinary key. */
export function variantBase(key: string): string | null {
  const at = key.lastIndexOf("@");
  return at > 0 && (DEVICE_VARIANTS as readonly string[]).includes(key.slice(at + 1)) ? key.slice(0, at) : null;
}

export const DESKTOP_NAME = "DashPay Desktop";
export const MOBILE_NAME = "DashPay";

/** Korean particles that change with the sound before them: after a final consonant
 * ("Desktop", 데스크톱) and after a vowel ("DashPay", 대시페이). Longest first. */
const KO_PARTICLES: readonly (readonly [string, string])[] = [
  ["이에요", "예요"],
  ["이었", "였"],
  ["으로", "로"],
  ["을", "를"],
  ["은", "는"],
  ["과", "와"],
  ["이", "가"],
];

/** The name with a particle written onto it; a lone "이" only before a break, so the copula
 * ("이다") and a following word are left alone. */
const KO_AFTER_NAME = new RegExp(`${DESKTOP_NAME}(${KO_PARTICLES.map(([c]) => (c === "이" ? "이(?=[\\s.,!?:;)]|$)" : c)).join("|")})`, "g");

/** `text` naming the app as the device calls it: "DashPay" on a phone or tablet. */
export function productName(text: string, tag: string, mobile: boolean): string {
  if (!mobile || !text.includes(DESKTOP_NAME)) return text;
  const fixed = tag.toLowerCase().startsWith("ko") ? text.replace(KO_AFTER_NAME, (_, p: string) => MOBILE_NAME + KO_PARTICLES.find(([c]) => c === p)![1]) : text;
  return fixed.replaceAll(DESKTOP_NAME, MOBILE_NAME);
}

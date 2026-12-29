// The Welcome action a first run was opened with: it chose the network, the page boots again on
// it, and Welcome goes on with that action there (sessionStorage: this tab only).

import type { ChosenNetwork } from "../api/generated/types";
import type { OnboardingFlow } from "./onboarding";

const KEY = "dw-onboarding-intent";
const FLOWS: readonly string[] = ["create", "restore", "file", "hardware"] satisfies OnboardingFlow[];

export function saveWelcomeIntent(flow: OnboardingFlow, network: ChosenNetwork) {
  try {
    sessionStorage.setItem(KEY, `${network}:${flow}`);
  } catch {
    // Without storage the click only picks the network; the next click goes on.
  }
}

export function clearWelcomeIntent() {
  try {
    sessionStorage.removeItem(KEY);
  } catch {
    // Storage unavailable.
  }
}

/** The action to go on with on `network`, once; one left for another network is dropped. */
export function takeWelcomeIntent(network: string | null): OnboardingFlow | null {
  try {
    const [on, flow = ""] = (sessionStorage.getItem(KEY) ?? "").split(":");
    sessionStorage.removeItem(KEY);
    return on === network && FLOWS.includes(flow) ? (flow as OnboardingFlow) : null;
  } catch {
    return null;
  }
}

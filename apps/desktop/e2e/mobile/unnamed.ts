// PIN steps allowed to open saying nothing of what they approve, each with why. The app records
// every such step in a fixture build (src/components/stepSummary.tsx `useNoteUnnamed`: a caller that
// reviewed nothing as "nothing-reviewed:<caller>", any other as "<purpose>@<where>"), and every
// phone spec fails on one not listed here (./base.ts), so a path that loses its words fails the day
// it appears. Such a step is drawn as on main.
export const UNNAMED_ALLOWED: Readonly<Record<string, string>> = {
  "nothing-reviewed:console": "Tools ▸ Console: runs a typed line; main shows no review before its grant.",
  "nothing-reviewed:sign-message": "Tools ▸ Sign message: one button, nothing reviewed on main.",
  "nothing-reviewed:repair-stuck": "Tools ▸ Repair ▸ a stuck transfer: one button, nothing reviewed on main.",
  "nothing-reviewed:repair-finish-transfers": "Tools ▸ Repair ▸ Finish transfers: one button, nothing reviewed on main.",
  "nothing-reviewed:identity-scan": "Identities ▸ Scan: one button, nothing reviewed on main.",
  "nothing-reviewed:contact-sendRequest": "Contacts ▸ Send a contact request: one button, nothing reviewed on main.",
  "nothing-reviewed:contact-acceptRequest": "Contacts ▸ Accept a request: one button on its row, nothing reviewed on main.",
  "nothing-reviewed:contact-enableDashPayKeys": "Contacts ▸ Enable: one button, nothing reviewed on main.",
};

/** A test that opens an unnamed step on purpose says so (`who` as recorded). */
export const UNNAMED_EXPECTED = "unnamed-step";

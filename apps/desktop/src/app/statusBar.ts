// The OS status bar's icon colour on a phone (device.statusBar): dark icons on a light page and
// light ones on a dark page, from the appearance in use, unless a screen with its own colour band
// under the bar (Home's blue header, the lock screen) asks for light ones while it shows.

import { useEffect } from "react";
import { device, type StatusBarStyle } from "./device";
import { useAppearance } from "./theme";

const over: StatusBarStyle[] = [];
let page: StatusBarStyle = "dark";
const apply = () => device.statusBar(over.at(-1) ?? page);

/** Follows the appearance in use. Call once, at the app's root. */
export function useStatusBarAppearance() {
  const appearance = useAppearance();
  useEffect(() => {
    page = appearance === "dark" ? "light" : "dark";
    apply();
  }, [appearance]);
}

/** While the calling screen shows (and `on`), the bar's icons are `style`, whatever the appearance. */
export function useStatusBarOver(style: StatusBarStyle, on = true) {
  useEffect(() => {
    if (!on) return;
    over.push(style);
    apply();
    return () => {
      over.splice(over.lastIndexOf(style), 1);
      apply();
    };
  }, [style, on]);
}

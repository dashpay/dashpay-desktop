import { useEffect, useState } from "react";
import { device, type NotificationPermission } from "./device";

const ASKED = "dw.notifications.asked";
let askedThisRun = false;
const answerListeners = new Set<(answer: NotificationPermission) => void>();

/** Hears the OS's answer to the one ask. */
export function onNotificationAnswer(listener: (answer: NotificationPermission) => void): () => void {
  answerListeners.add(listener);
  return () => void answerListeners.delete(listener);
}

/** The OS asks about notifications once, where a payment is expected: the first time Receive
 * opens with the wallet unlocked (App calls it only then). Nothing of the app's own comes before
 * the OS's question, and nothing else in the app asks. */
export async function askNotificationsOnce(): Promise<void> {
  if (!device.info.capabilities.notifications || askedThisRun) return;
  askedThisRun = true;
  try {
    if (localStorage.getItem(ASKED)) return;
    localStorage.setItem(ASKED, "1");
  } catch {
    // No storage: the OS still asks only once.
  }
  if ((await device.notifications(false)) !== "prompt") return;
  const answer = await device.notifications(true);
  for (const listener of answerListeners) listener(answer);
}

/** The OS's answer about notifications, read again whenever the app comes back to the front (the
 * user may have changed it in the OS settings); null where the device has none or before it is read. */
export function useNotificationPermission(): NotificationPermission | null {
  const [permission, setPermission] = useState<NotificationPermission | null>(null);
  useEffect(() => {
    if (!device.info.capabilities.notifications) return;
    let live = true;
    const read = () => void device.notifications(false).then((p) => live && setPermission(p));
    const onVisible = () => document.visibilityState === "visible" && read();
    read();
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", read);
    return () => {
      live = false;
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", read);
    };
  }, []);
  return permission;
}

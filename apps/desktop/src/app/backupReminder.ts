const STORAGE_KEY = "dashwallet.backup-reminders";
const DAY_SECS = 86_400;

type Reminder = { fundedAt: number; snoozedUntil?: number; dismissed?: boolean; backedUp?: boolean };
type State = Record<string, Reminder>;

function read(): State {
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(STORAGE_KEY);
    const parsed: unknown = value ? JSON.parse(value) : null;
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as State) : {};
  } catch {
    return {};
  }
}

function write(state: State) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // A private browsing store may reject writes. The reminder still works for this mount.
  }
}

export function noteFunded(walletId: string, nowSecs: number): Reminder {
  const state = read();
  const current = state[walletId];
  if (current) return current;
  const created = { fundedAt: nowSecs };
  state[walletId] = created;
  write(state);
  return created;
}

export function backupReminder(walletId: string, nowSecs: number, funded: boolean): Reminder | null {
  if (!funded) return null;
  const reminder = noteFunded(walletId, nowSecs);
  if (reminder.dismissed || reminder.backedUp || (reminder.snoozedUntil ?? 0) > nowSecs || reminder.fundedAt + DAY_SECS > nowSecs) return null;
  return reminder;
}

export function snoozeBackupReminder(walletId: string, nowSecs: number) {
  const state = read();
  const current = state[walletId] ?? { fundedAt: nowSecs };
  state[walletId] = { ...current, snoozedUntil: nowSecs + DAY_SECS };
  write(state);
}

export function dismissBackupReminder(walletId: string, nowSecs: number) {
  const state = read();
  const current = state[walletId] ?? { fundedAt: nowSecs };
  state[walletId] = { ...current, dismissed: true };
  write(state);
}

/** Whether a backup file of the wallet was made on this device (Settings ▸ Backups). */
export function fileBackedUp(walletId: string): boolean {
  return read()[walletId]?.backedUp === true;
}

export function completeBackupReminder(walletId: string, nowSecs: number) {
  const state = read();
  const current = state[walletId] ?? { fundedAt: nowSecs };
  state[walletId] = { ...current, backedUp: true };
  write(state);
}

export function forgetBackupReminder(walletId: string) {
  try {
    const state = read();
    if (!(walletId in state)) return;
    delete state[walletId];
    if (Object.keys(state).length > 0) localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
    else localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Ignore restricted storage contexts.
  }
}

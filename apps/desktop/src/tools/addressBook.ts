// Tools ▸ Address Book (QT-095…098): the Swift `AddressBookViewModel`, ported. Sending and
// receiving lists sorted by label, dash-qt's wildcard search (U-05 D13), new and edit with
// dash-qt's messages, delete for sending entries only (D14), the CSV export and a QR of an entry.
// In selection mode (the pickers in Pay and Sign, QT-097) choosing an entry hands it back.

import { hasCode, isAppError, type Backend } from "../api/backend";
import type { AddressBookEntry, AddressPurposeName } from "../api/generated/types";
import { t } from "../i18n";
import { failureText, Model } from "../onboarding/model";

export const AddressBookText = {
  get searchPlaceholder() {
    return t("tools.addressBook.searchPlaceholder");
  },
  get noLabel() {
    return t("tools.addressBook.noLabel");
  },
  get newSending() {
    return t("tools.addressBook.newSending");
  },
  get editSending() {
    return t("tools.addressBook.editSending");
  },
  get editReceiving() {
    return t("tools.addressBook.editReceiving");
  },
  get receivingNotDeletable() {
    return t("tools.addressBook.receivingNotDeletable");
  },
  get entryNotFound() {
    return t("tools.addressBook.entryNotFound");
  },
  invalidAddress: (a: string) => t("tools.addressBook.invalidAddress", { address: a }),
  otherNetwork: (a: string) => t("tools.addressBook.otherNetwork", { address: a }),
  // dash-qt quotes the label even when it is empty; `""` reads as a fault, so that case leaves it out.
  existsAsReceiving: (a: string, label: string) =>
    label === "" ? t("tools.addressBook.existsAsReceivingUnlabeled", { address: a }) : t("tools.addressBook.existsAsReceiving", { address: a, label }),
  alreadyInBook: (a: string, label: string) =>
    label === "" ? t("tools.addressBook.alreadyInBookUnlabeled", { address: a }) : t("tools.addressBook.alreadyInBook", { address: a, label }),
};

/** dash-qt's wildcard filter: `*` any run, `?` one character, case-insensitive, anywhere in the
 * text. A greedy matcher that backs up only to the last star, so the work stays within pattern ×
 * text however many stars there are (a regular expression backtracks exponentially, U-05 D39). */
export function wildcard(pattern: string): (text: string) => boolean {
  // "Anywhere in the text" is a star at each end; a run of stars is one star.
  // Each character folded alone, as the regular expression's `i` did: lowercasing a whole string
  // depends on context (a final sigma) and can turn one character into two (İ).
  const fold = (text: string) => [...text].map((c) => c.toLowerCase());
  const p = fold(`*${pattern}*`.replace(/\*+/g, "*"));
  return (text) => {
    const t = fold(text);
    let i = 0;
    let j = 0;
    let star = -1;
    let resume = 0;
    while (j < t.length) {
      if (i < p.length && (p[i] === "?" || p[i] === t[j])) {
        i += 1;
        j += 1;
      } else if (i < p.length && p[i] === "*") {
        star = i;
        i += 1;
        resume = j;
      } else if (star >= 0) {
        i = star + 1;
        resume += 1;
        j = resume;
      } else {
        return false;
      }
    }
    while (p[i] === "*") i += 1;
    return i === p.length;
  };
}

const quote = (s: string) => `"${s.replaceAll('"', '""')}"`;

/** dash-qt's export: a header and one row per entry, every field quoted. */
export function addressBookCsv(entries: AddressBookEntry[]): string {
  return [["Label", "Address"], ...entries.map((e) => [e.label, e.address])].map((r) => r.map(quote).join(",") + "\n").join("");
}

const byLabel = (a: AddressBookEntry, b: AddressBookEntry) => a.label.localeCompare(b.label, "en", { sensitivity: "base" }) || a.address.localeCompare(b.address);

type Api = Pick<Backend, "addressBook" | "saveAddressBookEntry" | "deleteAddressBookEntry" | "classifyAddress">;

/** The label earlier builds gave a swap deposit address they saved as a payee. A deposit address
 * pays an old quote, so the picker never offers such an entry for a payment. */
export const SWAP_DEPOSIT_LABEL = "Dash DEX";

const offeredToPay = (e: AddressBookEntry) => !(e.purpose === "send" && e.label === SWAP_DEPOSIT_LABEL);

export class AddressBookModel extends Model {
  purpose: AddressPurposeName;
  search = "";
  /** Both lists, for the duplicate messages; `null` until loaded. */
  all: AddressBookEntry[] | null = null;
  error: string | null = null;
  /** The entry the QR shows. */
  qrEntry: AddressBookEntry | null = null;
  /** What the picker chose. */
  chosen: AddressBookEntry | null = null;

  constructor(
    private readonly api: Api,
    readonly walletId: string,
    /** The network's directory name, for the address check. */
    private readonly network: string,
    purpose: AddressPurposeName = "send",
    readonly selectionMode = false,
  ) {
    super();
    this.purpose = purpose;
  }

  /** Export's suggested file name: only the stem is translated, without the bidi controls a
   * translation can carry, so the saved name is the one the user sees and the extension stays `.csv`. */
  get exportFileName(): string {
    const stem = this.purpose === "send" ? t("tools.addressBook.exportFilenameSending") : t("tools.addressBook.exportFilenameReceiving");
    return `${stem.replace(/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, "")}.csv`;
  }

  /** dash-qt: New and Delete for sending addresses only. */
  get canCreate(): boolean {
    return this.purpose === "send";
  }

  get canDelete(): boolean {
    return this.purpose === "send";
  }

  /** The current list, filtered and sorted by label. */
  get entries(): AddressBookEntry[] {
    const match = wildcard(this.search);
    return (this.all ?? [])
      .filter((e) => e.purpose === this.purpose && (!this.selectionMode || offeredToPay(e)) && (this.search === "" || match(e.label) || match(e.address)))
      .sort(byLabel);
  }

  labelText(e: AddressBookEntry): string {
    return e.label || AddressBookText.noLabel;
  }

  async load() {
    this.error = null;
    await this.#refresh();
  }

  async #refresh() {
    try {
      const [send, receive] = await Promise.all([this.api.addressBook(this.walletId, "send"), this.api.addressBook(this.walletId, "receive")]);
      this.all = [...send, ...receive];
    } catch (e) {
      this.error ??= failureText(e);
    }
    this.changed();
  }

  setPurpose(purpose: AddressPurposeName) {
    this.purpose = purpose;
    this.qrEntry = null;
    this.changed();
  }

  setSearch(search: string) {
    this.search = search;
    this.changed();
  }

  /** New (`replace: false`) or Edit (`replace: true`, the label only). `true` once saved. */
  async save(address: string, label: string, replace: boolean): Promise<boolean> {
    const a = address.trim();
    const known = (this.all ?? []).find((e) => e.address === a);
    if (!replace) {
      const kind = await this.api.classifyAddress(this.network, a).catch(() => null);
      if (kind?.kind !== "core") {
        const otherNetwork = kind?.kind === "invalid" && kind.problem.kind === "invalidBase58Prefix";
        return this.#fail(otherNetwork ? AddressBookText.otherNetwork(a) : AddressBookText.invalidAddress(a));
      }
      if (known) return this.#fail(known.purpose === "receive" ? AddressBookText.existsAsReceiving(a, known.label) : AddressBookText.alreadyInBook(a, known.label));
    }
    const purpose = replace ? (known?.purpose ?? this.purpose) : "send";
    try {
      await this.api.saveAddressBookEntry(this.walletId, a, label.trim(), purpose, replace);
    } catch (e) {
      // The engine knows an entry this list did not have yet (changed since the last read):
      // dash-qt's text names its label.
      const entry = known ?? (hasCode(e, "labels.duplicate_address") || hasCode(e, "labels.own_address") ? await this.#entryOf(a) : undefined);
      return this.#fail(this.#errorText(e, a, entry));
    }
    await this.load();
    return true;
  }

  /** `failed` runs when the entry did not go, before the list is read again. */
  async delete(address: string, failed: () => void = () => {}) {
    const known = this.all?.find((e) => e.address === address);
    if (known?.purpose === "receive") {
      failed();
      return void this.#fail(AddressBookText.receivingNotDeletable);
    }
    try {
      await this.api.deleteAddressBookEntry(this.walletId, address);
      this.error = null;
      if (this.qrEntry?.address === address) this.qrEntry = null;
    } catch (e) {
      failed();
      this.#fail(this.#errorText(e, address, known));
    }
    await this.#refresh();
  }

  /** The sending list as dash-qt exports it. */
  exportCsv(): string {
    return addressBookCsv(this.entries);
  }

  /** The editor opens or closes: a message of the last attempt goes. */
  clearError() {
    this.error = null;
    this.changed();
  }

  showQr(e: AddressBookEntry | null) {
    this.qrEntry = e;
    this.changed();
  }

  /** In selection mode, picks `e` (QT-097); otherwise nothing. */
  choose(e: AddressBookEntry) {
    if (!this.selectionMode) return;
    this.chosen = e;
    this.changed();
  }

  #errorText(e: unknown, address: string, known: AddressBookEntry | undefined): string {
    if (!isAppError(e)) return failureText(e);
    switch (e.code) {
      case "labels.invalid_address":
        return AddressBookText.invalidAddress(address);
      case "labels.duplicate_address":
        return AddressBookText.alreadyInBook(address, known?.label ?? "");
      case "labels.own_address":
        return AddressBookText.existsAsReceiving(address, known?.label ?? "");
      case "labels.entry_not_found":
        return AddressBookText.entryNotFound;
      case "labels.receive_entry_not_deletable":
        return AddressBookText.receivingNotDeletable;
      default:
        return failureText(e);
    }
  }

  async #entryOf(address: string): Promise<AddressBookEntry | undefined> {
    for (const purpose of ["receive", "send"] as const) {
      const list = await this.api.addressBook(this.walletId, purpose).catch(() => []);
      const found = list.find((e) => e.address === address);
      if (found) return found;
    }
    return undefined;
  }

  #fail(text: string): false {
    this.error = text;
    this.changed();
    return false;
  }
}

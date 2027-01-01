import { AddressLine } from "../../components/AddressLine";
import type { UserHit } from "../../api/generated/types";
import { useEffect, useId, useLayoutEffect, useRef, useState, type DragEvent, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { useQuery } from "@tanstack/react-query";
import { errorMessage } from "../../api/errorText";
import { useBackend } from "../../api/queries";
import { usePlatformReach } from "../../api/syncItems";
import { navigate, openPaymentRequest } from "../../app/ui";
import { useDebounced } from "../../app/useDebounced";
import { DashButton, Glyph, VisuallyHidden } from "../../components/basics";
import { CrossIcon, RoundIconButton } from "../../components/RoundIconButton";
import { CompactOnly } from "../../components/adaptive";
import { middleTruncate } from "../../components/detail";
import { CameraIcon, QrSources } from "../../components/qrSources";
import { ScanScreen } from "../../components/ScanScreen";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { initials, NETWORK_DEBOUNCE_MS, NETWORK_LIMIT, NETWORK_LIMIT_MAX, NETWORK_SHOWN, networkPrefix, publicly, relationTitle, SEARCH_DEBOUNCE_MS } from "../../contacts/model";
import { useNetworkSearch, useScreenScanMode } from "../../contacts/queries";
import { marked, useAskedAgain } from "../../contacts/searchWait";
import { useUsernameCheck } from "../../dashpay/queries";
import { shortAddress } from "../../format/tx";
import { useT } from "../../i18n";
import { Avatar } from "../contacts/Avatar";
import { WalletName } from "../../components/walletName";
import { noOwner, payeeOf, pickerHits, pickerListing, searchAnnouncement, usernameProblem, type Payee } from "./contact";
import { useFrequentContacts, usePayPicker } from "./contactQueries";
import { SETTLE_MS } from "./form";
import { bareSolanaAllowed, directRecipient, parseRecipientInput, recipientSuggestions, resolveRecipient, savedMatches, type AddressRecipient, type FoundHit } from "./recipient";
import { walletMatches, walletRowReason, type WalletPayee } from "./wallet";
import { WalletSubtitle } from "./WalletPayeeView";
import { usePlaceholderFit } from "../../components/fitPlaceholder";
import { chainUsesMemo, type ExternalCryptoMatch } from "../../dex/address";
import type { PayScanModel } from "./scan";
import type { ContactsOwner } from "../../contacts/model";
import { PasteButton } from "../../components/PasteButton";
import { ARM_MS } from "../../components/arm";

type PickedPayee = { payee: Payee };

type Props = {
  addressOnly?: boolean;
  walletId: string;
  network: string;
  owner: ContactsOwner;
  retryOwner: () => void;
  inputRef: RefObject<HTMLInputElement | null>;
  text: string;
  address: AddressRecipient | null;
  external?: ExternalCryptoMatch | null;
  contact: PickedPayee | null;
  found: FoundHit | null;
  wallets?: readonly WalletPayee[];
  wallet?: WalletPayee | null;
  walletChecking?: boolean;
  /** What a recipient being looked at waits for, when that is known. */
  waitsFor?: string | null;
  disabled: boolean;
  addressError: string | null;
  shieldedHint: boolean;
  /** Said under the field about the picked recipient (a username: where they receive the payment). */
  note?: ReactNode;
  onText: (text: string) => void;
  onValidation: (text: string, problem: string | null) => void;
  onAddress: (address: AddressRecipient, input: string) => void;
  onExternal?: (match: ExternalCryptoMatch, input: string) => void;
  scanner: PayScanModel;
  onContact: (contact: PickedPayee) => void;
  onWallet?: (wallet: WalletPayee) => void;
  onFound: (hit: FoundHit, input?: string) => void;
  onAddressBook: () => void;
  /** Myself: a move between the wallet's own balances (Transfer), with no address to paste. */
  onMyself?: () => void;
  /** A saved address offered for a typed name that is its label, chosen as Address Book… does. */
  onSaved: (address: string, label: string) => void;
  onClear: () => void;
};

export function RecipientField({
  addressOnly, walletId, network, owner, retryOwner, inputRef, text, address, external = null, contact, found, wallets = [], wallet = null, walletChecking = false, waitsFor = null, disabled,
  addressError, shieldedHint, note, onText, onValidation, onAddress, onExternal, scanner, onContact, onWallet, onFound, onAddressBook, onMyself, onSaved, onClear,
}: Props) {
  const t = useT();
  const b = useBackend();
  const id = useId();
  const [popup, setPopup] = useState<"search" | "all" | "contacts" | "wallets" | null>(null);
  const [active, setActive] = useState<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const listbox = useRef<HTMLDivElement>(null);
  const selectedUser = contact ?? (found && {
    payee: payeeOf(publicly(found)),
  });
  const selectedRecipient = selectedUser !== null || wallet !== null;
  const close = () => {
    setPopup(null);
    setActive(null);
  };
  const clear = () => {
    close();
    scanner.dismiss();
    onClear();
  };
  const clearTestId = contact ? "pay-payee-change" : wallet ? "pay-wallet-change" : "pay-recipient-clear";

  const scanMode = useScreenScanMode();
  // On a phone the field has its own Paste and Scan, and its suggestions open on focus.
  const phone = useCompact();
  const placeholder = t(addressOnly ? "pay.toAddress.placeholder" : wallets.length > 0 ? "pay.recipient.placeholderWithWallets" : "pay.recipient.placeholder");
  usePlaceholderFit(inputRef, placeholder, phone && !selectedRecipient);
  const [scanning, setScanning] = useState(false);
  const [focused, setFocused] = useState(false);
  // A picked user or wallet replaces the input, which may unmount focused without a blur.
  useEffect(() => {
    if (selectedRecipient) setFocused(false);
  }, [selectedRecipient]);
  const scan = scanner.state;
  const imageOf = (data: DataTransfer | null) => [...(data?.files ?? [])].find((f) => f.type.startsWith("image/"));
  const dropImage = (e: DragEvent<HTMLElement>) => {
    const file = imageOf(e.dataTransfer);
    if (!file || disabled) return;
    e.preventDefault();
    void scanner.imageFile(file);
  };

  const parsed = parseRecipientInput(text);
  const identity = owner.kind === "identity" ? owner.identity : null;
  const check = directRecipient(parsed) && address === null && external === null && !selectedRecipient && !disabled ? parsed.text : "";
  const checked = useDebounced(check, SETTLE_MS);
  const bareSolana = bareSolanaAllowed(owner);
  const platform = usePlatformReach(walletId);
  const resolution = useQuery({
    queryKey: ["pay-recipient", walletId, network, checked, bareSolana] as const,
    queryFn: () => marked(() => resolveRecipient(b, walletId, network, parseRecipientInput(checked), bareSolana), platform.now),
    enabled: check !== "" && check === checked && (parsed.kind !== "userLink" || identity !== null),
    retry: false,
    staleTime: parsed.kind === "userLink" ? 0 : Infinity,
    gcTime: 0,
  });
  // A username's code read before the app was ready to look them up: it goes on once it is.
  const resolutionWaits = useAskedAgain(check && check === checked && resolution.isError && !resolution.isFetching ? resolution.error : null, platform.reach, () => resolution.refetch({ cancelRefetch: false }))?.early === true;
  const resolved = check && check === checked && !resolution.isFetching && !resolution.isError ? resolution.data : null;
  useEffect(() => {
    if (resolved?.kind === "address") onAddress(resolved, check);
    if (resolved?.kind === "externalCrypto") onExternal?.(resolved.match, check);
    if (resolved?.kind === "user") onFound(resolved.hit, check);
  }, [resolved, check, onAddress, onExternal, onFound]);

  const addressInvalid = parsed.kind === "address" && resolved?.kind === "invalid" && !selectedRecipient;
  const search = parsed.kind === "name" && !selectedRecipient ? parsed.text : "";
  const walletSearch = search || (addressInvalid ? parsed.text : "");
  const matchedWallets = walletSearch && wallets.length > 0 ? walletMatches(wallets, walletSearch) : [];
  const walletFallback = addressInvalid && matchedWallets.length > 0;
  const addressFallback = addressInvalid && identity !== null;
  const localQuery = search || (addressFallback ? parsed.text : "");
  const localText = useDebounced(localQuery.replace(/^@/, ""), SEARCH_DEBOUNCE_MS);
  const prefix = networkPrefix(search.replace(/^@/, ""));
  const lookup = useDebounced(prefix, NETWORK_DEBOUNCE_MS);
  // The first page keeps the picker compact. Show more asks the same search for the next page,
  // while keeping the text, amount and any already selected recipient untouched.
  const [networkPage, setNetworkPage] = useState({ prefix: null as string | null, identity: null as string | null, limit: NETWORK_LIMIT, shown: NETWORK_SHOWN });
  const sameNetworkPage = networkPage.prefix === lookup && networkPage.identity === identity;
  const networkLimit = sameNetworkPage ? networkPage.limit : NETWORK_LIMIT;
  const networkShownLimit = sameNetworkPage ? networkPage.shown : NETWORK_SHOWN;
  useEffect(() => {
    setNetworkPage({ prefix: lookup, identity, limit: NETWORK_LIMIT, shown: NETWORK_SHOWN });
  }, [lookup, identity]);
  // "all" is a window's list on a click in the empty field: recent contacts, wallets, then every contact.
  const browsingAll = popup === "all";
  const browsingContacts = popup === "contacts" || browsingAll;
  const browsingWallets = popup === "wallets";
  const browsing = browsingContacts || browsingWallets;
  const local = usePayPicker(walletId, browsingContacts || localQuery ? identity : null, browsingContacts ? "" : localText);
  const frequent = useFrequentContacts(walletId, browsingContacts ? identity : null);
  const remote = useNetworkSearch(walletId, identity ?? "", !browsing && identity && lookup === prefix ? lookup : null, networkLimit);
  const savedBook = useQuery({ queryKey: ["pay-saved-addresses", walletId], queryFn: () => b.addressBook(walletId, "send"), enabled: search !== "" && !disabled, staleTime: 0, retry: false });
  const saved = search ? savedMatches(savedBook.data ?? [], search.replace(/^@/, "")) : [];
  const listing = browsingContacts || localText === localQuery.replace(/^@/, "") ? pickerListing({ data: local.data, placeholder: local.isPlaceholderData, failed: local.isError }) : null;
  const remoteReady = prefix === null || (lookup === prefix && !remote.isFetching && !remote.isPending);
  const lastNetwork = useRef<{ prefix: string; identity: string; limit: number; hits: UserHit[] } | null>(null);
  useEffect(() => {
    if (lookup !== null && identity !== null && remoteReady && remote.data !== undefined && !remote.isError) lastNetwork.current = { prefix: lookup, identity, limit: networkLimit, hits: remote.data };
  }, [identity, lookup, networkLimit, remoteReady, remote.data, remote.isError]);
  // The names on screen stay while a page not shown yet loads or fails, also when an old copy of that page is cached.
  const last = lastNetwork.current;
  const retainedHits = last?.prefix === lookup && last.identity === identity && last.limit < networkLimit ? last.hits : undefined;
  const moreRequested = !browsing && lookup === prefix && networkLimit > NETWORK_LIMIT;
  const hits = !browsing && search !== "" && lookup === prefix ? (
    remoteReady && !remote.isError ? remote.data
      : remote.isPlaceholderData ? remote.data
        : moreRequested ? retainedHits
          : undefined
  ) : undefined;
  const networkHits = listing ? pickerHits(hits, listing, networkShownLimit) : null;
  const options = listing && !browsingWallets ? recipientSuggestions(listing, hits, networkShownLimit) : [];
  const fallbackMatched = walletFallback || (addressFallback && options.length > 0);
  const listedWallets = browsingWallets || browsingAll ? wallets : browsingContacts ? (phone ? wallets : []) : matchedWallets;
  const recent = !disabled && browsingContacts ? (frequent.data ?? []) : [];
  // A phone and "all" list a recent contact once, not again under My contacts (B-32); a window's Contacts
  // keeps its full list under the recent ones.
  const once = phone || browsingAll;
  const listedRecent = new Set(once ? recent.map((c) => c.contact) : []);
  // A reason the listed row would have said (a payment that cannot be sent now) goes with the one row.
  const reasonOf = new Map(options.flatMap((o) => (o.kind === "contact" && o.payee.reason ? [[o.payee.contact, o.payee.reason] as const] : [])));
  type OptionRow = { key: string; payee: Payee; wallet?: WalletPayee; reason: string | null; group: string; pick: () => void; address?: string };
  const walletRows: OptionRow[] = listedWallets.map((w) => ({
    key: `wallet-${w.walletId}`,
    payee: { contact: w.identity ?? "", letters: w.letters, name: w.name, sub: w.sub },
    wallet: w,
    reason: walletRowReason(w),
    group: "wallets",
    pick: () => onWallet?.(w),
  }));
  const optionRows: OptionRow[] = [
    ...(browsingAll ? [] : walletRows),
    ...recent.map((c) => ({ key: `recent-${c.contact}`, payee: payeeOf(c), reason: (once && reasonOf.get(c.contact)) || null, group: "recent", pick: () => onContact({ payee: payeeOf(c) }) })),
    ...(browsingAll ? walletRows : []),
    ...options.filter((o) => !(o.kind === "contact" && listedRecent.has(o.payee.contact))).map((o) => {
      if (o.kind === "contact") {
        const { payee } = o;
        return { key: payee.contact, payee, reason: payee.reason, group: o.group, pick: () => onContact({ payee }) };
      }
      const { hit } = o;
      const payee = payeeOf(publicly(hit));
      return { key: `${hit.identity}/${hit.username}`, payee, reason: hit.relation === "stranger" ? null : relationTitle(hit.relation), group: "network", pick: () => onFound(hit) };
    }),
    ...(browsing ? [] : saved).map((e) => ({
      key: `saved-${e.address}`,
      payee: { contact: "", letters: initials(e.label), name: e.label, sub: shortAddress(e.address) },
      address: e.address,
      reason: null,
      group: "saved",
      pick: () => onSaved(e.address, e.label),
    })),
  ];
  // While DashPay starts, a typed name still opens the list: it says DashPay is starting, once. "all" waits
  // for the contacts, so they do not land above a wallet being clicked.
  const open = !disabled && (
    popup === "contacts"
    || (browsingAll && listing !== null && !frequent.isPending && optionRows.length > 0)
    || (browsingWallets && wallets.length > 0)
    || (!selectedRecipient && !address && popup === "search" && (
      ((identity !== null || owner.kind === "starting") && (search !== "" || fallbackMatched))
      || saved.length > 0
      || matchedWallets.length > 0
    ))
  );

  const refocusButton = () => {
    const target = popup === "wallets" ? "pay-wallets" : "pay-contacts";
    root.current?.querySelector<HTMLButtonElement>(`[data-testid="${target}"]`)?.focus();
  };

  useEffect(() => {
    if (!popup) return;
    const dismiss = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) close();
    };
    const onEscape = (e: globalThis.KeyboardEvent) => {
      if (e.isComposing || e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      const target = popup === "wallets" ? "pay-wallets" : "pay-contacts";
      close();
      if (selectedRecipient) root.current?.querySelector<HTMLButtonElement>(`[data-testid="${target}"]`)?.focus();
      else inputRef.current?.focus();
    };
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("keydown", onEscape);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("keydown", onEscape);
    };
  }, [popup, selectedRecipient]);

  const select = (row: (typeof optionRows)[number]) => {
    scanner.dismiss();
    close();
    row.pick();
  };
  const namesFinished = !browsing && search && ((identity === null && owner.kind !== "starting") || (listing && remoteReady && !remote.isError && !local.isError && options.length === 0));
  const announce = !open || browsing ? null : searchAnnouncement({
    network: prefix !== null,
    networkState: !listing || !remoteReady ? "loading" : remote.isError ? "error" : "done",
    hits: networkHits?.count ?? 0,
    none: namesFinished && prefix !== null && saved.length === 0 && matchedWallets.length === 0 ? "anyone" : null,
  });
  const unmatched = search !== "" && saved.length === 0 && !savedBook.isPending && matchedWallets.length === 0;
  const username = useUsernameCheck(!addressOnly && identity === null && unmatched ? search.replace(/^@/, "") : "");
  const problem = !addressOnly && (parsed.kind === "userLink" || username.data?.valid) ? usernameProblem(owner) : null;
  const invalid = addressOnly && parsed.kind === "userLink" ? t("pay.error.invalidAddress")
    : fallbackMatched ? null
    : resolved?.kind === "invalid" ? resolved.error
    : check && check === checked && resolution.isError && !resolutionWaits ? errorMessage(resolution.error)
    : problem ? problem.text
    : namesFinished && unmatched && !username.isLoading ? t("pay.error.invalidAddress")
    : null;
  useEffect(() => onValidation(text, invalid), [text, invalid, onValidation]);
  const error = addressError ?? invalid;
  const said = external && chainUsesMemo(external.chain) ? <span className="field-hint" data-testid="pay-memo-note">{t("dex.address.noMemo")}</span>
    : note ? <span className="field-hint" data-testid="pay-recipient-note">{note}</span> : null;
  const checking = walletChecking || (!!check && !address && !found && !disabled && !resolved);
  const hasOptions = open && optionRows.length > 0;
  // A typed name pays nobody until a row is picked: once the list has closed, the line under the field says so.
  const unpicked = open || disabled || (search === "" && !fallbackMatched) ? null
    : optionRows.length > 0 ? "choose"
    : identity === null ? (owner.kind === "starting" ? "starting" : null)
    : local.isError || (remoteReady && remote.isError) ? "failed"
    : !listing || !remoteReady ? "checking" : null;
  const activeRow = hasOptions ? optionRows.find((row) => row.key === active) : undefined;
  const moreAvailable = !browsing && lookup === prefix && (networkHits?.more === true || (networkLimit < NETWORK_LIMIT_MAX && (hits?.length ?? 0) >= networkLimit));
  const moreFailed = moreRequested && remote.isError && !remote.isFetching;
  const showMore = hasOptions && prefix !== null && (moreAvailable || (moreRequested && (remote.isFetching || remote.isError)));
  const moreButtonHadFocus = useRef(false);
  const pointerArmUntil = useRef(0);
  useLayoutEffect(() => {
    if (moreRequested) pointerArmUntil.current = performance.now() + ARM_MS;
  }, [moreRequested, networkHits?.shown.length]);
  const rememberMoreButtonFocus = () => {
    moreButtonHadFocus.current = document.activeElement?.getAttribute("data-testid") === "contacts-network-more" || document.activeElement?.getAttribute("data-testid") === "contacts-network-more-retry";
  };
  const loadMore = () => {
    if (lookup === null) return;
    setNetworkPage({
      prefix: lookup,
      identity,
      limit: networkHits?.more ? networkLimit : Math.min(networkLimit + NETWORK_LIMIT, NETWORK_LIMIT_MAX),
      shown: Math.min(networkShownLimit + NETWORK_LIMIT, NETWORK_LIMIT_MAX),
    });
  };
  // Before the browser takes the next key: a held Enter must not pick the row still highlighted.
  useLayoutEffect(() => {
    if (remote.isFetching) return;
    const hadFocus = moreButtonHadFocus.current;
    moreButtonHadFocus.current = false;
    if (hadFocus && document.activeElement === document.body && !moreAvailable && !moreFailed) {
      setActive(null);
      listbox.current?.focus({ preventScroll: true });
    }
  }, [moreAvailable, moreFailed, moreRequested, remote.isFetching]);
  useEffect(() => {
    if (hasOptions && browsing && selectedRecipient) listbox.current?.focus({ preventScroll: true });
  }, [hasOptions, browsing, selectedRecipient]);

  const browsable = !phone && !disabled && !open && !selectedRecipient && text.trim() === "" && scan.kind !== "reading" && scan.kind !== "capturing";
  const browseAll = () => {
    setActive(null);
    setPopup(addressOnly || identity === null ? "wallets" : "all");
  };
  const dismissOnEscape = (e: KeyboardEvent<HTMLElement>) => {
    if (e.nativeEvent.isComposing || e.key !== "Escape" || !popup) return false;
    e.preventDefault();
    e.stopPropagation();
    close();
    if (selectedRecipient) refocusButton();
    else inputRef.current?.focus();
    return true;
  };
  const onKey = (e: KeyboardEvent<HTMLElement>) => {
    if (e.nativeEvent.isComposing) return;
    if (dismissOnEscape(e)) return;
    if (e.key === "ArrowDown" && browsable) {
      e.preventDefault();
      browseAll();
    } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && (search || fallbackMatched || browsing)) {
      e.preventDefault();
      if (popup === null) setPopup("search");
      if (optionRows.length === 0) return;
      const index = optionRows.findIndex((row) => row.key === active);
      const next = e.key === "ArrowDown" ? Math.min(index + 1, optionRows.length - 1) : (index < 0 ? optionRows.length - 1 : Math.max(0, index - 1));
      const key = optionRows[next].key;
      setActive(key);
      document.getElementById(`${id}-option-${key}`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (hasOptions && (activeRow || (active === null && optionRows.length === 1))) select(activeRow ?? optionRows[0]);
    }
  };
  const pasteIn = (pasted: string | null) => {
    if (!pasted) return;
    close();
    scanner.dismiss();
    // A phone asks for no keyboard after a paste: an address that resolves moves on to the amount's own
    // keypad, and a field left focused (Paste keeps the focus where it was) kept Android's keyboard up
    // over it. A computer keeps the focus in the field.
    if (device.info.mobile) inputRef.current?.blur();
    if (/^(dash|pay):/i.test(pasted)) void scanner.codes([pasted]);
    else {
      onText(pasted);
      setPopup("search");
      if (!device.info.mobile) inputRef.current?.focus();
    }
  };
  const popover = usePopoverMoreBelow(open);
  const title = t("pay.toAddress.payTo");
  const ownerNote = owner.kind !== "identity" && owner.kind !== "starting" ? noOwner(owner) : null;
  const joinButton = (
    <DashButton variant="tintedBlue" size="small" data-testid="pay-contact-join" onClick={() => navigate("joinDashPay")}>
      {t("pay.contact.join")}
    </DashButton>
  );
  const groupLabels = {
    wallets: t("pay.recipient.wallets"),
    recent: t("pay.recipient.recent"),
    contacts: t("pay.contact.groups.contacts"),
    requests: t("pay.contact.groups.requests"),
    network: t("pay.recipient.network"),
    saved: t("pay.recipient.saved"),
  };
  const groupOrder: (keyof typeof groupLabels)[] = browsingAll
    ? ["recent", "wallets", "contacts", "requests"]
    : ["wallets", "recent", "contacts", "requests", "network", "saved"];
  const showDashPayStatus = !browsingWallets && !(popup === "search" && identity === null && matchedWallets.length > 0);

  return (
    <div className="form-field pay-recipient" data-testid="pay-recipient" ref={root} onKeyDown={(e) => { dismissOnEscape(e); }} onBlur={(e) => { if (!root.current?.contains(e.relatedTarget)) close(); }} onDragOver={(e) => {
      if ([...e.dataTransfer.items].some((i) => i.kind === "file" && i.type.startsWith("image/"))) e.preventDefault();
    }} onDrop={dropImage}>
      <div className="pay-recipient-head">
        {selectedRecipient ? <span id={`${id}-label`}>{title}</span> : <label htmlFor={id}>{title}</label>}
        <div className="pay-recipient-actions">
          {!addressOnly && <DashButton variant="tintedGray" size="small" data-testid="pay-contacts" disabled={disabled} aria-expanded={open && popup === "contacts"} aria-controls={hasOptions && popup === "contacts" ? `${id}-options` : undefined} onClick={() => {
            if (open && popup === "contacts") return close();
            scanner.dismiss();
            inputRef.current?.focus();
            setActive(null);
            setPopup("contacts");
          }}>
            {t("pay.recipient.contacts")}
          </DashButton>}
          {wallets.length > 0 && (
            <DashButton variant="tintedGray" size="small" data-testid="pay-wallets" disabled={disabled} aria-expanded={open && browsingWallets} aria-controls={hasOptions && browsingWallets ? `${id}-options` : undefined} onClick={() => {
              if (open && browsingWallets) return close();
              scanner.dismiss();
              inputRef.current?.focus();
              setActive(null);
              setPopup("wallets");
            }}>
              {t("pay.recipient.wallets")}
            </DashButton>
          )}
          <DashButton variant="tintedGray" size="small" data-testid="pay-address-book" disabled={disabled} onClick={() => { close(); onAddressBook(); }}>
            {t("pay.toAddress.addressBook")}
          </DashButton>
          {onMyself && (
            <DashButton variant="tintedGray" size="small" data-testid="pay-myself" disabled={disabled} onClick={() => { close(); scanner.dismiss(); onMyself(); }}>
              {t("pay.recipient.myself")}
            </DashButton>
          )}
          <QrSources
            compact
            testIds={{ camera: "pay-scan-camera", screen: "pay-scan-screen", screenCancel: "pay-scan-screen-cancel", image: "pay-scan-image" }}
            disabled={disabled || scanner.busy}
            onCameraOpen={() => { close(); scanner.dismiss(); }}
            onCodes={(texts) => void scanner.codes(texts)}
            onImage={() => { close(); void scanner.openImage(); }}
            screen={scanMode.data === "picker" ? { capturing: scan.kind === "capturing", onScan: () => { close(); void scanner.screen(); }, onCancel: () => scanner.cancelScreen() } : null}
            screenPending={scanMode.isPending}
          />
        </div>
      </div>
      <div className="pay-recipient-entry">
        <div className={`pay-recipient-control${address || external || selectedRecipient ? " is-picked" : ""}`} data-testid={address || external || selectedRecipient ? "pay-recipient-chip" : undefined}>
          {selectedUser ? (
            <span className="pay-recipient-person" aria-labelledby={`${id}-label`} data-testid="pay-payee">
              <Avatar letters={selectedUser.payee.letters} identity={selectedUser.payee.contact} />
              <span className="pay-payee-name" data-testid="pay-payee-name" title={phone ? selectedUser.payee.name : undefined}><bdi>{selectedUser.payee.name}</bdi></span>
              {selectedUser.payee.sub && <span className="contact-row-username"><bdi>{selectedUser.payee.sub}</bdi></span>}
            </span>
          ) : wallet ? (
            <span className="pay-recipient-person" aria-labelledby={`${id}-label`} data-testid="pay-wallet-payee">
              <Avatar letters={wallet.letters} identity={wallet.identity} own walletId={wallet.walletId} />
              <span className="pay-payee-name" data-testid="pay-wallet-payee-name" title={phone ? wallet.name : undefined}><WalletName name={wallet.name} /></span>
              <WalletSubtitle wallet={wallet} />
            </span>
          ) : (
            <input
              id={id}
              ref={inputRef}
              className="verbatim"
              data-testid="pay-address"
              value={text}
              role="combobox"
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              enterKeyHint="next"
              spellCheck={false}
              placeholder={placeholder}
              aria-autocomplete="list"
              aria-controls={hasOptions ? `${id}-options` : undefined}
              aria-expanded={hasOptions}
              aria-activedescendant={activeRow ? `${id}-option-${activeRow.key}` : undefined}
              aria-invalid={!!error}
              aria-describedby={`${id}-feedback`}
              disabled={disabled}
              onChange={(e) => {
                scanner.dismiss();
                setPopup("search");
                setActive(null);
                onText(e.target.value);
              }}
              onFocus={() => {
                setFocused(true);
                if ((search || fallbackMatched) && popup === null) setPopup("search");
                else if (phone && text.trim() === "" && popup === null) setPopup("contacts");
              }}
              onClick={() => {
                if (browsable) browseAll();
                else if (unpicked) setPopup("search");
              }}
              onPaste={(e) => {
                const file = imageOf(e.clipboardData);
                if (!file) return;
                e.preventDefault();
                close();
                void scanner.imageFile(file);
              }}
              onKeyDown={onKey}
              onBlur={() => setFocused(false)}
            />
          )}
          {(address || external) && !selectedRecipient && !focused && (
            <CompactOnly>
              {/* What was picked, as a row: what kind of address, its ends, the kind in words. */}
              <span className="pay-recipient-picked" aria-hidden="true">
                <span className={`pay-recipient-icon is-${external ? "external" : address!.route}`}>
                  {!external && address!.route === "core" && <Glyph factor={0.62} />}
                </span>
                <span className="pay-recipient-lines">
                  <bdi className="pay-recipient-short" dir="ltr">
                    {middleTruncate(text.trim(), 10)}
                  </bdi>
                  <span className="pay-recipient-kind" data-testid="pay-recipient-kind">
                    {external ? t("pay.recipient.kind.external", { chain: external.chainName }) : t(`pay.recipient.kind.${address!.route}`)}
                  </span>
                </span>
              </span>
            </CompactOnly>
          )}
          {!selectedRecipient && !address && !external && (
            <CompactOnly>
              <span className="pay-recipient-tools">
                {(device.info.capabilities.pasteText || device.info.capabilities.pasteButton) && (
                  <PasteButton className="pay-recipient-tool" data-testid="pay-paste" disabled={disabled || scanner.busy} label={t("components.scanner.paste")} onMouseDown={(e) => e.preventDefault()} onText={pasteIn} />
                )}
                <button type="button" className="pay-recipient-tool is-scan" data-testid="pay-scan-open" aria-label={t("components.scanner.title")} disabled={disabled || scanner.busy} onClick={() => { close(); scanner.dismiss(); setScanning(true); }}>
                  <CameraIcon />
                </button>
              </span>
            </CompactOnly>
          )}
          {(address || external || selectedRecipient) && (phone ? (
            <RoundIconButton label={t("pay.recipient.clear")} icon={<CrossIcon />} data-testid={clearTestId} disabled={disabled} onClick={clear} />
          ) : (
            <DashButton variant="tintedGray" size="small" data-testid={clearTestId} disabled={disabled} onClick={clear}>
              {t("pay.recipient.clear")}
            </DashButton>
          ))}
        </div>
        {open && (
          <div ref={popover} className="pay-recipient-popover" data-testid="pay-recipient-popover">
            {browsingContacts && (
              <CompactOnly>
                <div className="pay-recipient-shortcuts">
                  <button type="button" className="pay-shortcut" data-testid="pay-shortcut-address-book" onMouseDown={(e) => e.preventDefault()} onClick={() => { close(); onAddressBook(); }}>
                    <ShortcutIcon kind="book" />
                    {t("pay.recipient.addressBookRow")}
                  </button>
                  {onMyself && (
                    <button type="button" className="pay-shortcut" data-testid="pay-shortcut-myself" onMouseDown={(e) => e.preventDefault()} onClick={() => { close(); scanner.dismiss(); onMyself(); }}>
                      <ShortcutIcon kind="myself" />
                      {t("pay.recipient.myselfLong")}
                    </button>
                  )}
                </div>
              </CompactOnly>
            )}
            {hasOptions && <div
              id={`${id}-options`}
              ref={listbox}
              role="listbox"
              tabIndex={0}
              onKeyDown={onKey}
              aria-activedescendant={activeRow ? `${id}-option-${activeRow.key}` : undefined}
              aria-label={t(browsingWallets ? "pay.recipient.wallets" : popup === "contacts" ? "pay.recipient.contacts" : "pay.recipient.suggestions")}
            >
              {groupOrder.map((group) => {
                const label = groupLabels[group];
                const groupRows = optionRows.filter((row) => row.group === group);
                return groupRows.length > 0 && (
                  <div key={group} role="group" aria-label={label} data-testid={group === "recent" ? "pay-frequent" : `pay-picker-${group}`}>
                    <div className="pay-option-heading" aria-hidden="true">{label}</div>
                    {groupRows.map((row) => (
                      <div
                        key={row.key}
                        id={`${id}-option-${row.key}`}
                        role="option"
                        aria-selected={activeRow?.key === row.key}
                        data-testid={group === "wallets" ? "pay-wallet-row" : group === "recent" ? "pay-frequent-chip" : group === "network" ? "network-row" : group === "saved" ? "pay-saved-row" : "pay-picker-row"}
                        data-contact={!row.wallet && row.payee.contact ? row.payee.contact : undefined}
                        data-wallet-id={row.wallet?.walletId}
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={(e) => {
                          if (e.detail > 0 && performance.now() < pointerArmUntil.current) return;
                          select(row);
                        }}
                      >
                        {row.wallet ? (
                          <Avatar letters={row.wallet.letters} identity={row.wallet.identity} own walletId={row.wallet.walletId} />
                        ) : (
                          <Avatar letters={row.payee.letters} identity={row.payee.contact || null} />
                        )}
                        {row.address ? (
                          // A saved address: its name, then the address on one line (AddressLine).
                          <span className="pay-saved-text">
                            <span className="contact-row-name">{row.payee.name}</span>{" "}
                            <AddressLine address={row.address} />
                          </span>
                        ) : row.wallet ? (
                          <span className="pay-wallet-option-text" title={phone ? row.wallet.name : undefined}>
                            <span className="contact-row-name"><WalletName name={row.wallet.name} /></span>
                            {row.wallet.sub && <span className="contact-row-username"> {row.wallet.sub}</span>}
                          </span>
                        ) : (
                          <span>
                            <span className={group === "recent" ? "pay-frequent-name" : "contact-row-name"}><bdi>{row.payee.name}</bdi></span>
                            {row.payee.sub && <span className="contact-row-username"> <bdi>{row.payee.sub}</bdi></span>}
                          </span>
                        )}
                        {row.reason && <span className="contact-row-note">{row.reason}</span>}
                      </div>
                    ))}
                  </div>
                );
              })}
            </div>}
            {showMore && (
              <>
                {moreFailed && <p data-testid="contacts-network-more-error">{t("pay.contact.searchFailed")}</p>}
                <DashButton
                  variant="tintedBlue"
                  size="small"
                  data-testid={moreFailed ? "contacts-network-more-retry" : "contacts-network-more"}
                  onMouseDown={(e) => e.preventDefault()}
                  aria-disabled={remote.isFetching || undefined}
                  onClick={() => {
                    if (remote.isFetching) return;
                    rememberMoreButtonFocus();
                    pointerArmUntil.current = performance.now() + ARM_MS;
                    void (moreFailed ? remote.refetch() : loadMore());
                  }}
                >
                  {remote.isFetching ? t("contacts.activity.loadingMore") : moreFailed ? t("pay.contact.retry") : t("contacts.network.more")}
                </DashButton>
              </>
            )}
            {showDashPayStatus && (identity === null ? (
              owner.kind === "starting" ? (
                <p role="status" className="pay-contact-starting" data-testid="pay-contact-starting">
                  <span className="spinner" aria-hidden="true" />
                  {t("pay.contact.starting")}
                </p>
              ) : (
                <div data-testid="pay-contact-none">
                  <p>{ownerNote?.next === "join" ? t("pay.contact.joinLine") : ownerNote?.message ?? ownerNote?.title}</p>
                  {owner.kind === "error" && <DashButton variant="tintedBlue" size="small" onClick={retryOwner}>{t("pay.contact.retry")}</DashButton>}
                  {ownerNote?.next === "join" && joinButton}
                </div>
              )
            ) : (
              <>
                {(local.isError || (!browsing && remoteReady && remote.isError && !showMore)) && (
                  <p role={local.isError ? "status" : undefined} data-testid={local.isError ? "pay-picker-error" : "contacts-network-error"}>
                    {t("pay.contact.searchFailed")}{" "}
                    <DashButton size="small" variant="tintedBlue" onClick={() => void (local.isError ? local.refetch() : remote.refetch())}>{t("pay.contact.retry")}</DashButton>
                  </p>
                )}
                {!listing || (!browsing && !remoteReady) ? (!showMore && <p role="status">{t(remote.waits ? "dashpay.wait.network" : "pay.recipient.checking")}</p>) : (
                  <>
                    {browsingContacts && listing.updating && (
                      <p role="status" data-testid="pay-picker-updating">
                        {t("pay.contact.updating")}
                      </p>
                    )}
                    {!local.isError && (browsingContacts || !remote.isError) && optionRows.length === 0 && (!browsingContacts || !listing.updating) && (
                      <p role="status" data-testid={browsingContacts ? "pay-picker-empty" : "pay-picker-none"}>
                        {t(browsingContacts ? "pay.contact.noContacts" : prefix === null ? "pay.contact.keepTyping" : "pay.contact.noOneFound")}
                      </p>
                    )}
                  </>
                )}
              </>
            ))}
          </div>
        )}
      </div>
      {scanning && phone && (
        <ScanScreen
          testId="pay-scanner"
          onClose={() => setScanning(false)}
          onCodes={async (texts) => {
            await scanner.codes(texts);
            return scanner.state.kind === "failed" ? scanner.state.text : null;
          }}
        />
      )}
      <VisuallyHidden><span role="status" data-testid="pay-search-announce">{announce}</span></VisuallyHidden>
      <div id={`${id}-feedback`} className="pay-recipient-feedback" aria-live="polite" data-testid="pay-scan">
        {error ? (
          <>
            <span className="field-error">{error}</span>
            {problem?.join && !addressError && !open && !disabled && joinButton}
          </>
        ) : shieldedHint ? <span className="field-hint">{t("pay.address.shieldedRoute")}</span> : said && scan.kind !== "reading" && scan.kind !== "capturing" && scan.kind !== "failed" ? said : (
          scan.kind === "reading" || scan.kind === "capturing" ? (
            <span className="pay-scan-hint" data-testid="pay-scan-status">{t(scan.kind === "reading" ? "pay.scan.reading" : "pay.scan.capturing")}</span>
          ) : scan.kind === "failed" ? (
            <span className="field-error" data-testid="pay-scan-error">{scan.text}</span>
          ) : resolved?.kind === "paymentRequest" ? (
            <span className="field-hint pay-request-offer" data-testid="pay-request-offer">
              {resolved.request.host ? t("pay.request.offer", { host: resolved.request.host }) : t("pay.request.offerNoHost")}{" "}
              <DashButton variant="tintedBlue" size="small" data-testid="pay-request-open" onClick={() => openPaymentRequest(resolved.request)}>
                {t("pay.request.open")}
              </DashButton>
            </span>
          ) : (
            unpicked === "choose" ? <span className="field-hint" data-testid="pay-recipient-choose">{t("pay.recipient.choose")}</span>
              : unpicked === "failed" ? (
                <>
                  <span className="field-hint" data-testid="pay-recipient-search-failed">{t("pay.contact.searchFailed")}</span>
                  <DashButton size="small" variant="tintedBlue" data-testid="pay-recipient-search-again" onClick={() => {
                    void (local.isError ? local.refetch() : remote.refetch());
                    // The button goes while the names are looked up again: a window's field takes the focus, with its list.
                    if (!phone) inputRef.current?.focus();
                  }}>{t("pay.contact.retry")}</DashButton>
                </>
              ) : checking || unpicked ? <span className="pay-scan-hint">{waitsFor ?? t(unpicked === "starting" ? "pay.contact.starting" : (unpicked ? remote.waits : resolutionWaits) ? "dashpay.wait.network" : "pay.recipient.checking")}</span> : <span className="pay-scan-hint is-resting">{t(network === "mainnet" ? "pay.scan.hint" : "pay.scan.hintDashOnly")}</span>
          )
        )}
      </div>
    </div>
  );
}

function ShortcutIcon({ kind }: { kind: "book" | "myself" }) {
  return (
    <span className="pay-shortcut-icon" aria-hidden="true">
      <svg viewBox="0 0 24 24">
        {kind === "book" ? (
          <path d="M6 4.5h11a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H6a1 1 0 0 1-1-1v-13a1 1 0 0 1 1-1ZM9 4.5v15M11.5 9h4M11.5 12h4" />
        ) : (
          <path d="M7 4.5v15m0 0-3.5-3.5M7 19.5l3.5-3.5M17 19.5v-15m0 0-3.5 3.5M17 4.5l3.5 3.5" />
        )}
      </svg>
    </span>
  );
}

/** Marks the suggestions popover itself (`data-more-below`) while its rows run past its foot, so it fades
 * there rather than cutting a row. Not sheet.tsx's useMoreBelow, which marks a sheet's footers over its
 * scrolled body. */
function usePopoverMoreBelow(open: boolean) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const mark = () => el.toggleAttribute("data-more-below", el.scrollHeight - el.scrollTop - el.clientHeight > 1);
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(mark);
    sizes?.observe(el);
    const added = typeof MutationObserver === "undefined" ? null : new MutationObserver(mark);
    added?.observe(el, { childList: true, subtree: true });
    el.addEventListener("scroll", mark, { passive: true });
    mark();
    return () => {
      sizes?.disconnect();
      added?.disconnect();
      el.removeEventListener("scroll", mark);
    };
  }, [open]);
  return ref;
}

import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { device } from "../../app/device";
import { leaveFinishedFlow } from "../../app/navigation";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { errorMessage } from "../../api/errorText";
import type { AbandonedPayment, ContactDetailInfo, ContactRecipient, KnownPayee, NetworkInfo, TipKindName } from "../../api/generated/types";
import { isAnswered, keys, useBackend, useBalance, useDexAssets, useEarlierPayments, useLockStatus, usePaymentPending, usePlatformActivity, usePlainSpendable, usePoolBalances, useShieldedStatus, useWalletDashPayInfoMap, useWallets } from "../../api/queries";
import { txNotesKey } from "../../history/taxCategory";
import { walletDisplayName } from "../../format/walletName";
import { heldForRescan } from "../../app/rescanHold";
import { RescanHoldAction } from "../RescanHoldAction";
import { navigate, ui, useUi, type PayPrefill } from "../../app/ui";
import { useCoinJoinStatus } from "../../coinjoin/queries";
import { corePools } from "../../format/homeBalance";
import { WalletName } from "../../components/walletName";
import { Chip, DashButton } from "../../components/basics";
import { detectExternalCrypto, EVM_CHOICES, type ExternalCryptoMatch } from "../../dex/address";
import { resolveCatalogAsset } from "../../dex/link";
import { refreshAfter, useContactDetail, useContactsOwner, useHasKeys } from "../../contacts/queries";
import { publicly } from "../../contacts/model";
import { earlierPayment, kindFrom, knownContact, mayStandInTheWay, publishedKinds, spendsUnread, startKind, tipName, type Published, type TipRecipient } from "../../dashpay/tips";
import type { PoolReading } from "../../format/homeBalance";
import { fieldAmount, useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { sendFor } from "../../platform/send";
import { refusedForEarlier, SHIELDED_COPY, shieldedCanChange, shieldedClosedReason } from "../../shielded/flow";
import { SHIELDED_SPENDS_COPY, shieldedSpendsOff } from "../../shielded/spends";
import { ShieldedSheet } from "../ShieldedSheet";
import { EARLIER_TEXT, EarlierNotice, EarlierWarning, earlierWords, useEarlier, type Person, SHIELDED_MISSING_TEXT, ShieldedMissing } from "./EarlierPayment";
import { AddressBookPicker } from "../tools/AddressBook";
import { Outcome as ActionLine } from "../tools/common";
import { focusIsLost, QuestionSheet, Sheet } from "../../components/sheet";
import { middleTruncate } from "../../components/detail";
import { ActionOnPhone, FoldOnPhone, SwitchRow } from "../../components/adaptive";
import { InsetGroup } from "../../components/InsetGroup";
import { useCompact } from "../../app/layout";
import { WalletTokensSheet } from "../dashpay/TokensCard";
import { CoinControl, RouteCoins } from "./CoinControl";
import { ConfirmSheet } from "./ConfirmSheet";
import { ExternalAmountFields, ExternalPayRows, ExternalPhoneAmount, useExternalPayAmount } from "./ExternalAmountFields";
import { ContactOffer, FoundUser } from "./FoundUser";
import { MoreRecipient, type MoreRow } from "./MoreRecipients";
import { PayBanner } from "./PayBanner";
import { BalancePaySheet, FromStep, SendAmount, UseAny, useBalancePay } from "./PayFromBalance";
import { HeldPlatformSend, PayFromPlatform, platformSendMayLand } from "./PayFromPlatform";
import { ShieldedMemo, useShieldedPay } from "./PayFromShielded";
import { fundsRefusal, fundsRows, paidByText, paidParts, payerNames, useChosenFunds, usePayFunds, type FundsChoice, type PaidFrom } from "./payFunds";
import { directWay, forItsBalance, heldShort, mostOf, mostText, payerOf, shieldPaymentMax, useShieldedPays, type SendChoice } from "./sendFunds";
import { CHECK_LIMIT_MS, comesWait, ShieldedComes, shieldedWaitWords, useLongWait, useShieldedComing } from "./shieldedComes";
import { PRESS_WAITS_MS, useSteady } from "./steadyReview";
import { paymentShortfall, type FundedEstimate } from "../giftCards/funding";
import { pendingShortfall } from "../../format/spendable";
import { activityTxid, creditsToDuffs, routeOpen } from "../../api/pending";
import { RecipientField } from "./RecipientField";
import { ResultSheet, SendingSheet } from "./ResultSheet";
import { UnsignedPsbt } from "./UnsignedPsbt";
import { acceptsToo, blocks, payBanner, payeeOf, resolveText, type Banner, type Payee } from "./contact";
import { useResolveLock } from "./contactQueries";
import { useNameStillTheirs, useReviewedPayee } from "./payeeName";
import { amountLineOf, draftSpec, FormField, PayFooter, payFormKey, useAvailable, useAvailableRead, useEstimate, useMax, useMaxOrigin, usePayAmount, usePaySheets } from "./form";
import { defaultSource, type SourceChoice } from "./defaultSource";
import { chosenReason, coreRowDuffs, fromErrorText, fromRows, liveSources, plainOffer, shieldedMostKind, sourceLabel, type FromRow, type PaySource } from "./fromBalance";
import { useCoreGap, useCoreHeld } from "../../payments/coreGap";
import { MovedGuard } from "../../components/movedGuard";
import { useCoinJoinFree } from "../../components/CoinJoinFree";
import { addressProblem, confirmedOf, DEFAULT_ADVANCED, DEFAULT_TARGET_BLOCKS, isContact, multiRecipientPay, outpointOf, pendingLine, recipientOf, reviewBlockedReason, type Advanced, type PayForm } from "./model";
import { editRecipient, parseRecipientInput, type RecipientEntry, type FoundHit, type AddressRecipient } from "./recipient";
import { otherWalletPayees, type ReviewedWallet, type WalletPayee } from "./wallet";
import { PayScanModel, type Scanned } from "./scan";
import { useDraft, type DraftApi } from "./useDraft";
import { RouteConfirmSheet, useRouteSourceBalance } from "./SendRoute";
import { RouteLines, RouteSheet } from "../RoutePending";
import { paymentTotal, routeErrorText, type PaymentQuote } from "./sendRouteFlow";
import { pairRoute } from "./sendMatrix";
import { shieldedRoute as routeOfMove, transferFor } from "../../transfer/model";
import { TransferSheet } from "../TransferSheet";
import { shieldedMostShort, useEarlierStep, useSendRouteQuote, useSendRoutes, useShieldedMost } from "../../api/queries";
import { NotKept } from "../../app/KeptPage";
import { SelectMenu } from "../../components/SelectMenu";
import { useServiceAgreed } from "../../services/agreed";
import { SwapServicesSheet } from "../services/ServicesSheet";

type PickedPayee = { payee: Payee };

/** Nothing under Advanced was chosen. */
const isPlain = (a: Advanced): boolean => a.coins === DEFAULT_ADVANCED.coins && a.fee.kind === "recommended" && a.fee.targetBlocks === DEFAULT_TARGET_BLOCKS && a.changeAddress === null;

/** The room over a phone's pinned footer in which the form fades out (`--dw-space-l`). */
const FOOT_FADE = 16;

export function Pay({
  prefill, coins, walletId, network,
}: {
  prefill: PayPrefill | null;
  coins: string[] | null;
  walletId: string;
  network: NetworkInfo;
}) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const shown = useDisplay(network);
  const instance = useId();
  const lockState = useLockStatus().data?.state;
  const locked = lockState === "locked";
  const draft = useDraft(walletId, locked);
  const walletsQuery = useWallets();
  const allWallets = walletsQuery.data ?? [];
  const currentWallet = allWallets.find((w) => w.walletId === walletId);
  const watchOnly = currentWallet?.watchOnly;
  const trezor = watchOnly === true && currentWallet?.trezor === true && (network.kind === "mainnet" || network.kind === "testnet");
  const unsignedOnly = watchOnly === true && !trezor;
  const allWalletIds = useMemo(() => allWallets.map((w) => w.walletId), [allWallets]);
  const walletDashPay = useWalletDashPayInfoMap(allWalletIds);
  const otherWallets = useMemo(
    () => otherWalletPayees(allWallets, walletId, walletDashPay),
    [allWallets, walletId, walletDashPay],
  );
  const currentWalletName = currentWallet
    ? walletDisplayName(currentWallet, walletDashPay.get(walletId)?.mainName)
    : null;
  const { owner, retry: retryOwner } = useContactsOwner(walletId);
  const selection = useUi((s) => s.payContact?.walletId === walletId ? s.payContact : null);
  const contact = selection?.contact ?? null;
  const identity = selection?.identity ?? null;
  const targetWalletId = useUi((s) => s.payWallet?.walletId === walletId ? s.payWallet.targetWalletId : null);
  const [shownAs, setShownAs] = useState<PickedPayee | null>(null);
  const [shownWallet, setShownWallet] = useState<WalletPayee | null>(null);
  const targetWalletLive = targetWalletId !== null ? (otherWallets.find((w) => w.walletId === targetWalletId) ?? null) : null;
  const targetWallet = targetWalletLive ?? (targetWalletId !== null && shownWallet?.walletId === targetWalletId ? shownWallet : null);
  const targetWalletClosed = targetWalletId !== null && targetWalletLive === null && walletsQuery.isSuccess;
  const targetAddressQuery = useQuery({
    queryKey: keys.receiveAddress(targetWalletId ?? ""),
    queryFn: () => b.currentReceiveAddress(targetWalletId!),
    enabled: targetWalletLive !== null && !locked,
    staleTime: 0,
    retry: false,
  });
  const targetAddress = targetWalletLive !== null && !targetAddressQuery.isError ? (targetAddressQuery.data?.address ?? null) : null;
  const walletError = targetWalletClosed
    ? t("pay.recipient.walletClosed")
    : targetWalletLive !== null && targetAddressQuery.isError
      ? errorMessage(targetAddressQuery.error)
      : null;
  const walletChecking = targetWalletLive !== null && targetAddressQuery.isPending;
  const [found, setFound] = useState<FoundHit | null>(prefill?.user ?? null);
  /** What was read about the recipient failed, and is read again from what says so. */
  const [reread, setReread] = useState(false);
  const [external, setExternal] = useState<ExternalCryptoMatch | null>(null);
  const [externalAssetId, setExternalAssetId] = useState<string>("");
  const lastSearch = useRef("");
  // A found user who publishes a payment address is paid by username: which of those addresses, by its kind.
  const [userKind, setUserKind] = useState<{ identity: string; kind: TipKindName } | null>(null);
  // Not this wallet's own username, and not someone whose contact request waits here (their card accepts and pays).
  const byUsername = found !== null && found.relation !== "isSelf" && found.relation !== "pendingIncoming";
  const publishedRead = useQuery({
    queryKey: keys.tipAddresses(walletId, found?.identity ?? "", found?.username ?? null),
    queryFn: () => b.dashpayTipAddresses(walletId, found!.identity, found!.username),
    enabled: byUsername, retry: false, gcTime: 0, staleTime: 0, refetchOnWindowFocus: false,
  });
  // The request that follows a payment to a username, offered once it is sent.
  const [contactOffer, setContactOffer] = useState<FoundHit | null>(null);
  const reviewedUser = useRef<FoundHit | null>(null);
  // The username the Dash wallet's payment just paid: leaving it, once sent, offers the request.
  const routePaid = useRef<FoundHit | null>(null);
  // The address the open review pays them at: a later read of what they publish never changes or drops it.
  const [reviewedTip, setReviewedTip] = useState<TipRecipient>();
  const [entry, setEntry] = useState<RecipientEntry>(() => ({ text: prefill?.address ?? "", address: null, revision: 0 }));
  const entryNow = useRef(entry);
  const updateEntry = (next: RecipientEntry) => {
    entryNow.current = next;
    setEntry(next);
  };

  const [validation, setValidation] = useState<{ text: string; problem: string } | null>(null);
  const validate = useCallback((text: string, problem: string | null) => {
    setValidation(problem === null ? null : { text, problem });
  }, []);
  const inputProblem = validation?.text === entry.text ? validation.problem : null;

  const { fromMax, setFromMax, balance: balanceMask, mask } = useMaxOrigin(shown);
  const rawAmount = usePayAmount(shown, prefill?.amount ? fieldAmount(shown, prefill.amount) : "");
  const amountOrigin = useRef<"none" | "user" | "link" | "coreMax">(prefill?.amount ? "link" : "none");
  /** How often the user changed the amount: what it reads as changes with the currency too. */
  const amountEdits = useRef(0);
  const clearAmount = useRef(rawAmount.fiat.clear);
  clearAmount.current = rawAmount.fiat.clear;
  const setAmountFrom = useCallback((origin: "none" | "user" | "link" | "coreMax", text: string, filled = origin === "coreMax") => {
    setFromMax(filled && !!text);
    amountOrigin.current = text.trim() === "" ? "none" : origin;
    amountEdits.current++;
    // What was typed in a currency goes too, when it has no DASH amount to change.
    if (text === "") clearAmount.current();
    else rawAmount.setText(text);
  }, [rawAmount.setText, setFromMax]);
  const amount: ReturnType<typeof usePayAmount> = {
    ...rawAmount,
    setText: (next) => {
      if (typeof next === "string") return setAmountFrom("user", next);
      amountEdits.current++;
      setFromMax(false);
      rawAmount.setText((prev) => {
        const value = next(prev);
        amountOrigin.current = value.trim() === "" ? "none" : "user";
        return value;
      });
    },
    fiat: {
      ...rawAmount.fiat,
      onChange: (text: string) => {
        amountOrigin.current = text.trim() === "" ? "none" : "user";
        amountEdits.current++;
        setFromMax(false);
        rawAmount.fiat.onChange(text);
      },
    },
  };
  const [label, setLabel] = useState(prefill?.label ?? "");
  const labelOrigin = useRef<"none" | "user" | "link" | "saved">(prefill?.label ? "link" : "none");
  /** The name a link or a scanned code gave, until the user writes in the field: the review says whose word it is, and
   * the payment goes without it, so that it is not saved to the address book as a name of the user's. */
  const [linkLabel, setLinkLabel] = useState(prefill?.label ?? "");
  const [reviewedLinkLabel, setReviewedLinkLabel] = useState("");
  const setLabelFrom = (origin: "none" | "user" | "link" | "saved", value: string) => {
    labelOrigin.current = value === "" ? "none" : origin;
    setLabel(value);
    setLinkLabel(origin === "link" ? value : "");
    // A label or message a link or a scan filled is shown, even after the note was folded away.
    if (origin !== "user" && value !== "") setNoteOpen(null);
  };
  const [message, setMessage] = useState(prefill?.message ?? "");
  const messageOrigin = useRef<"none" | "user" | "link">(prefill?.message ? "link" : "none");
  const setMessageFrom = (origin: "none" | "user" | "link", value: string) => {
    messageOrigin.current = value === "" ? "none" : origin;
    setMessage(value);
    if (origin === "link" && value !== "") setNoteOpen(null);
  };
  const [linkUsername, setLinkUsername] = useState(prefill?.username ?? null);
  const [note, setNote] = useState("");
  const [memo, setMemo] = useState(prefill?.memo ?? "");
  // The source the user picked, and the one the form started on (defaultSource.ts), each for one
  // recipient: the address form, or one contact. `before`: picked while nobody was entered yet, so for whoever comes.
  // `for`: the entry (its revision) that was the recipient as the user picked it, `null` where the form did.
  const [explicitSource, setExplicitSource] = useState<{ key: string; source: "core" | "shielded" | "platform"; before?: boolean; for: number | null } | null>(null);
  const [startedOn, setStartedOn] = useState<{ key: string; choice: SourceChoice } | null>(null);
  // The amount Shielded could not pay a username at their Shielded address: they are paid at their Dash one.
  const [pastShielded, setPastShielded] = useState<{ identity: string; duffs: number; holds: number | null } | null>(null);
  const resetSource = () => {
    setExplicitSource(null);
    setStartedOn(null);
  };
  // "Add note" and "Advanced" fold open under their buttons. Until the user opens or closes one it
  // follows what it holds: a note, hand-picked coins, or a watch-only wallet's unsigned transaction.
  const [noteOpen, setNoteOpen] = useState<boolean | null>(null);
  const [optionsOpen, setOptionsOpen] = useState<boolean | null>(null);
  // A phone's note or Advanced, each in its own sheet over Options.
  const [phoneSheet, setPhoneSheet] = useState<"note" | "advanced" | "tokens" | null>(null);
  // A phone's Note sheet shows the address-book label too when one is set (a link's or a scan's), so it can be
  // seen and cleared; it stays while the sheet is open.
  const [phoneLabel, setPhoneLabel] = useState(false);
  const compact = useCompact();
  const subtractFeeByDefault = () => ui.get().prefs.subtractFeeByDefault;
  const [subtractFee, setSubtractFeeFirst] = useState(subtractFeeByDefault);
  const [advanced, setAdvanced] = useState<Advanced>(coins?.length ? { ...DEFAULT_ADVANCED, coins: "selected", selected: coins } : DEFAULT_ADVANCED);
  /** Whom the user chose what is under Advanced for; `next`: whoever is entered first. `null`: the form chose it. */
  const [advancedFor, setAdvancedFor] = useState<{ who: string } | null>(null);
  /** The form started on Mixed by itself, and the user picked no coins since. */
  const [formMixed, setFormMixed] = useState(false);
  const [more, setMore] = useState<MoreRow[]>([]);
  const multi = contact === null && found === null && targetWalletId === null && multiRecipientPay(network);
  const nextRow = useRef(1);
  const simpleNote = contact !== null || targetWalletId !== null;
  const noteShown = noteOpen ?? (simpleNote ? note !== "" : label !== "" || message !== "");
  const optionsShown = optionsOpen ?? (advanced.coins === "selected" || (contact === null && unsignedOnly));
  const setSubtractFee = useCallback((on: boolean) => {
    setSubtractFeeFirst(on);
    if (on) setMore((rows) => rows.map((r) => (r.subtractFee ? { ...r, subtractFee: false } : r)));
  }, []);
  const [picking, setPicking] = useState(false);
  const reviewButton = useRef<HTMLButtonElement>(null);
  const recipientField = useRef<HTMLInputElement>(null);
  const amountField = useRef<HTMLInputElement>(null);
  /** Where the user was in the amount as its field was drawn anew (another balance has its own). */
  const amountCaret = useRef<[number | null, number | null] | null>(null);
  /** `amountEdits` as the recipient was picked. */
  const editsBefore = useRef(0);
  // Opened with its recipient already chosen (a contact's or a wallet's Pay): the amount is next, as after a pick here.
  const focusAmountFirst = useRef(selection !== null || targetWalletId !== null || !!prefill?.user);
  /** Where the amount stands: a Platform payment puts its own there. */
  const [amountSlot, setAmountSlot] = useState<HTMLElement | null>(null);
  const bindAmountField = useCallback((input: HTMLInputElement | null) => {
    const old = amountField.current;
    if (input === null) amountCaret.current = old !== null && document.activeElement === old ? [old.selectionStart, old.selectionEnd] : null;
    else {
      if (amountCaret.current && focusIsLost(input)) {
        input.focus({ preventScroll: true });
        input.setSelectionRange(...amountCaret.current);
      }
      amountCaret.current = null;
      if (focusAmountFirst.current) {
        focusAmountFirst.current = false;
        requestAnimationFrame(() => input.isConnected && focusIsLost(input) && input.focus());
      }
    }
    amountField.current = input;
  }, []);
  const retryButton = useRef<HTMLButtonElement>(null);
  // Read again as the user asked: the app's own reads, which go on meanwhile, switch nothing off.
  const [triesAgain, setTriesAgain] = useState(false);
  const triedAgain = useRef<"press" | "itself" | null>(null);
  const readAgain = useRef<HTMLButtonElement | null>(null);
  /** Gone with the focus on it, as the app's own read was answered, it leaves the focus to what is next too. */
  const bindReadAgain = useCallback((button: HTMLButtonElement | null) => {
    if (button === null && readAgain.current !== null && document.activeElement === readAgain.current) triedAgain.current ??= "itself";
    readAgain.current = button;
  }, []);
  const psbtButton = useRef<HTMLButtonElement>(null);
  const psbtSummary = useRef<HTMLElement>(null);
  const optionsRow = useRef<HTMLElement>(null);
  const openedBy = useRef<"review" | "psbt">("review");

  const [acceptedContact, setAcceptedContact] = useState<string | null>(null);
  const [checked, setChecked] = useState<string | null>(null);
  const [lostFound, setLostFound] = useState<{ text: string; resolved: boolean } | null>(null);
  const [reopen, setReopen] = useState<{ spec: string; at: number; from?: "review" | "psbt" } | null>(null);
  const resolve = useResolveLock(walletId, identity, contact);
  /** Picked while the username in the field was looked up: made for them. */
  const pickedFor = (input: string) => explicitSource !== null && explicitSource.for === entryNow.current.revision && found === null && parseRecipientInput(input).kind === "userLink";
  const isSomebody = () => entryNow.current.address !== null || found !== null || external !== null || contact !== null || targetWalletId !== null;
  /** Of Advanced, only Mixed is a balance: picked before anybody was entered, it pays the first one. */
  const advancedForNext = (): Advanced => (explicitSource?.before && advanced.coins === "mixed" && !isSomebody() ? { ...DEFAULT_ADVANCED, coins: "mixed" } : DEFAULT_ADVANCED);
  const anyCoins = () => setAdvanced((a) => (a.coins === "mixed" ? { ...a, coins: "any" } : a));
  const resetRecipient = (text: string) => {
    // A balance picked before anybody was entered goes with the first one, and until Shielded is known any other does
    // too. A typed address may be corrected: its balance stays picked for the next address, and for nobody else.
    const somebody = isSomebody();
    const typed = entryNow.current.address !== null && found === null && external === null && contact === null && targetWalletId === null;
    if (pickedFor(entryNow.current.text) || ((shieldedUnknown || (explicitSource?.before && !typed)) && somebody)) {
      resetSource();
      if (explicitSource !== null) anyCoins();
      // So do mixed funds picked for a username: the coins they set don't go by themselves.
    } else if (found !== null && explicitSource?.key.startsWith(`user:${found.identity}|`)) anyCoins();
    else if (typed) setExplicitSource((e) => e && { ...e, before: false });
    updateEntry(editRecipient(entryNow.current, text));
    setUserKind(null);
    setPastShielded(null);
    focusAmountFirst.current = false;
    setLinkUsername(null);
    if (amountOrigin.current === "link") setAmountFrom("none", "");
    if (labelOrigin.current === "link" || labelOrigin.current === "saved") setLabelFrom("none", "");
    if (messageOrigin.current === "link") setMessageFrom("none", "");
    setFound(null);
    setReread(false);
    setExternal(null);
    setExternalAssetId("");
    setShownAs(null);
    setShownWallet(null);
    setAcceptedContact(null);
    setChecked(null);
    setLostFound(null);
    setReopen(null);
    setMemo("");
  };
  const changeRecipient = (text: string) => {
    resetRecipient(text);
    if (contact !== null || targetWalletId !== null) {
      setNote("");
      resetSource();
      setAdvanced(DEFAULT_ADVANCED);
      setSubtractFee(subtractFeeByDefault());
    }
    ui.set({ payContact: null, payWallet: null, payPrefill: null });
  };
  const clearAddress = () => {
    changeRecipient("");
    setLabelFrom("none", "");
    setMessageFrom("none", "");
  };
  const clearAddressForm = () => {
    resetRecipient("");
    setLabelFrom("none", "");
    setMessageFrom("none", "");
    setMore([]);
    ui.set({ payPrefill: null });
  };
  const clearAll = () => {
    clearAddressForm();
    setAmountFrom("none", "");
    setSubtractFee(subtractFeeByDefault());
    setAdvanced(DEFAULT_ADVANCED);
    resetSource();
    setExternalFunds(null);
    focusRecipient();
  };
  /** The next frame may come late: a field the user has gone to by then keeps the focus. */
  const focusNext = (field: { readonly current: HTMLInputElement | null }) => requestAnimationFrame(() => {
    const at = document.activeElement;
    if (at === recipientField.current || !at?.matches("input, textarea, select")) field.current?.focus();
  });
  const focusRecipient = () => focusNext(recipientField);
  /** A picked recipient takes the field's place: the focus is at the amount as that is drawn, so no key falls between. */
  const recipientPicked = useRef(false);
  const goToAmount = () => {
    recipientPicked.current = true;
    focusNext(amountField);
  };
  useLayoutEffect(() => {
    if (!recipientPicked.current) return;
    recipientPicked.current = false;
    if (focusIsLost(amountField.current)) amountField.current?.focus();
  });
  const chooseSaved = (address: string, name: string) => {
    changeRecipient(address);
    if (labelOrigin.current === "none" && name) setLabelFrom("saved", name);
    focusRecipient();
  };
  const pickContact = (picked: PickedPayee) => {
    if (owner.kind !== "identity") return;
    const pays = advancedForNext();
    clearAddress();
    setMore([]);
    setAdvanced(pays);
    setSubtractFee(subtractFeeByDefault());
    setShownAs(picked);
    editsBefore.current = amountEdits.current;
    ui.set({ payContact: { walletId, identity: owner.identity, contact: picked.payee.contact }, payWallet: null, payCoins: null });
    goToAmount();
  };
  const pickWallet = (picked: WalletPayee) => {
    const pays = advancedForNext();
    clearAddress();
    setMore([]);
    setAdvanced(pays);
    setSubtractFee(subtractFeeByDefault());
    setShownWallet(picked);
    ui.set({ payContact: null, payWallet: { walletId, targetWalletId: picked.walletId }, payCoins: null });
    goToAmount();
  };
  /** Whom the balances are picked for (`sourceKey`), also before a username just found is drawn. */
  const pickedForNow = useRef("");
  const pickUser = (hit: FoundHit, input?: string) => {
    if (owner.kind !== "identity") return;
    if (input !== undefined) {
      const current = entryNow.current;
      if (current.address !== null || current.text.trim() !== input || scanner.busy || contact !== null || targetWalletId !== null || found !== null) return;
    }
    const theirs = (input !== undefined && pickedFor(input)) || explicitSource?.before ? explicitSource!.source : null;
    const payee = payeeOf(publicly(hit));
    const who = hit.relation === "contact" ? payee.contact : `user:${hit.identity}`;
    if (hit.relation === "contact") {
      pickContact({ payee });
    } else {
      lastSearch.current = input !== undefined ? "" : entryNow.current.text;
      clearAddress();
      setMore([]);
      if (theirs) setAdvanced(advanced);
      else if (explicitSource !== null) anyCoins();
      setFound(hit);
      editsBefore.current = amountEdits.current;
      focusAmountFirst.current = true;
      goToAmount();
    }
    if (theirs) setExplicitSource({ key: `${who}|`, source: theirs, before: explicitSource?.before, for: entryNow.current.revision });
    pickedForNow.current = who;
  };
  const fillRequest = (s: Scanned) => {
    if (s.amount !== null && (amountOrigin.current === "none" || amountOrigin.current === "link")) setAmountFrom("link", fieldAmount(shown, s.amount));
    if (s.label) setLabelFrom("link", s.label);
    if (s.message) setMessageFrom("link", s.message);
    if (s.memo) setMemo(s.memo);
  };
  const onScanned = useRef<(s: Scanned) => void>(() => undefined);
  onScanned.current = (s) => {
    changeRecipient(s.address);
    fillRequest(s);
    if (!device.info.mobile) focusRecipient();
  };
  const scanner = useModel(useMemo(() => new PayScanModel(b, network.dirName, (s) => onScanned.current(s)), [b, network.dirName]));
  useEffect(() => () => scanner.dispose(), [scanner]);

  const walletSendMeta = useRef(new Map<number, { toWalletId: string; toName: string; fromName: string | null; note: string }>());
  const [reviewedWallet, setReviewedWallet] = useState<ReviewedWallet | null>(null);
  const reviewedWalletNow = useRef<ReviewedWallet | null>(null);
  const payDraft: DraftApi = useMemo(() => ({
    ...draft,
    prepare: async (spec, grantId) => {
      const prepared = await draft.prepare(spec, grantId);
      const reviewed = reviewedWalletNow.current;
      if (reviewed !== null && !isContact(spec.recipient) && spec.recipient.address === reviewed.address) {
        walletSendMeta.current.set(prepared.prepared.handle, {
          toWalletId: reviewed.wallet.walletId,
          toName: reviewed.wallet.name,
          fromName: reviewed.fromName,
          note: reviewed.note,
        });
      }
      return prepared;
    },
    abandon: async (d, prepared) => {
      walletSendMeta.current.delete(prepared);
      return draft.abandon(d, prepared);
    },
    broadcast: async (d, prepared) => {
      const outcome = await draft.broadcast(d, prepared);
      const meta = walletSendMeta.current.get(prepared);
      if (meta) {
        walletSendMeta.current.delete(prepared);
        const { txid } = outcome;
        void Promise.allSettled([
          b.setTxLabel(walletId, txid, meta.toName),
          b.setTxTaxCategory(walletId, txid, "transferOut"),
          meta.fromName ? b.setTxLabel(meta.toWalletId, txid, meta.fromName) : Promise.resolve(),
          b.setTxTaxCategory(meta.toWalletId, txid, "transferIn"),
          meta.note ? b.setTxNote(meta.toWalletId, txid, meta.note) : Promise.resolve(),
        ]).then(() => {
          void client.invalidateQueries({ queryKey: keys.receiveAddress(meta.toWalletId) });
          void client.invalidateQueries({ queryKey: keys.historyAll(walletId) });
          void client.invalidateQueries({ queryKey: keys.historyAll(meta.toWalletId) });
          void client.invalidateQueries({ queryKey: txNotesKey(walletId) });
          void client.invalidateQueries({ queryKey: txNotesKey(meta.toWalletId) });
        });
      }
      return outcome;
    },
  }), [b, client, draft, walletId]);

  const sheets = usePaySheets(payFormKey(walletId, contact ?? (targetWalletId ? `wallet:${targetWalletId}` : undefined)), walletId, payDraft, () => {
    setAmountFrom("none", "");
    setSubtractFee(subtractFeeByDefault());
    setAdvanced(DEFAULT_ADVANCED);
    resetSource();
    if (contact !== null || targetWalletId !== null) setNote("");
    else clearAddressForm();
  }, contact === null && targetWalletId === null ? "link" : null, "send");
  const { phase } = sheets;
  const sentInBackground = phase.kind === "result" && phase.dismissed && phase.outcome.kind === "sent";
  useEffect(() => {
    if (sentInBackground) sheets.done(false);
  }, [sentInBackground, sheets]);
  const backToForm = () => {
    if (openedBy.current === "psbt") return psbtButton.current?.disabled === false ? psbtButton.current : (psbtSummary.current ?? optionsRow.current);
    return retryButton.current ?? (reviewButton.current?.disabled === false ? reviewButton.current : (contact || targetWallet) ? amountField.current : recipientField.current);
  };
  const shieldedStatusRead = useShieldedStatus(walletId);
  const shieldedStatus = shieldedStatusRead.data ?? null;
  const usesShielded = !trezor && watchOnly !== true;
  // Not answered yet: a restored wallet's first scan can hold the answer back for a while.
  const shieldedUnread = usesShielded && shieldedStatusRead.data === undefined && !shieldedStatusRead.isError;
  // No answer, and none that is waited for: its first read failed, or its store can't be opened this session.
  // Another read forgets the error while it runs: until it ends, what the last one said holds.
  const noAnswer = useRef<"closed" | "failed" | null>(null);
  if (shieldedStatusRead.isError) noAnswer.current = shieldedClosedReason(shieldedStatusRead.error) !== null ? "closed" : shieldedStatusRead.data === undefined ? "failed" : null;
  else if (shieldedStatusRead.data !== undefined) noAnswer.current = null;
  const shieldedClosed = noAnswer.current === "closed";
  const shieldedMissing = usesShielded && noAnswer.current !== null;
  const shieldedRoute = shieldedStatus?.active ? shieldedStatus : null;
  // Nor is its account ready to say whether an earlier payment is open.
  const shieldedUnknown = shieldedUnread || (shieldedRoute !== null && spendsUnread(shieldedRoute));
  const spendsOff = shieldedSpendsOff(shieldedStatus);
  // Whether it can pay is still to come: with its status, with its first scan of this session or, holding Dash, with the
  // wallet's own.
  const shieldedToCome = usesShielded && !shieldedMissing && !spendsOff
    && (shieldedUnknown || (shieldedRoute !== null && (shieldedRoute.ready ? creditsToDuffs(shieldedRoute.balance) > 0 : shieldedRoute.account === "bound")));
  // A later read that fails keeps what the last one answered: the address is read again just before the payment.
  const published = byUsername ? publishedRead.data : undefined;
  const publishedShielded = published?.shielded ?? null;
  // What of it this wallet can pay: a Shielded address only once its own Shielded pool is on.
  const payable = useMemo<Published | null>(
    () => (published ? { core: published.core, platform: published.platform, shielded: shieldedRoute !== null && !shieldedClosed ? published.shielded : null } : null),
    [published, shieldedRoute !== null && !shieldedClosed], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const userTo = found !== null && payable !== null && userKind?.identity === found.identity ? payable[userKind.kind] : null;
  const tip = useMemo<TipRecipient | undefined>(
    () => (found !== null && userKind !== null && userTo ? { walletId, identity: found.identity, username: found.username, kind: userKind.kind, address: userTo, dash: payable?.core ?? null } : undefined),
    [walletId, found, userKind, userTo, payable?.core],
  );
  const userAddress = useMemo<AddressRecipient | null>(
    () => (tip ? { kind: "address", route: tip.kind, address: tip.address, amount: null, label: null, message: null, memo: null, username: null } : null),
    [tip],
  );
  const noAddress = found !== null && !tip;
  const userChecking = noAddress && byUsername && (publishedRead.isPending || (payable !== null && publishedKinds(payable).length > 0)
    // Whether this wallet can pay their Shielded address isn't known yet.
    || (!!published?.shielded && (shieldedStatusRead.isPending || shieldedMissing)));
  // A found user with nothing to pay by username: their card, not the form. While that is still being read the form
  // stays, so what is typed meanwhile stays too; a read tried again from the card is waited for there.
  const card = noAddress && (!userChecking || reread || sheets.held);
  // They are paid privately, which this wallet can't say it is able to: it picks no other address of theirs by itself.
  const asksBalance = shieldedMissing && !!published?.shielded && noAddress && !card;
  const userUnread = card && byUsername && publishedRead.isError && published === undefined;
  const address: AddressRecipient | null = targetWalletId !== null
    ? (targetAddress !== null ? { kind: "address", route: "core", address: targetAddress, amount: null, label: null, message: null, memo: null, username: null } : null)
    : userAddress ?? entry.address;
  const addressNow = useRef(address);
  addressNow.current = address;
  // Picking a balance can end the card sooner (a balance that pays through another has no
  // Review). The room the card took stays until the recipient changes, so a page scrolled
  // to its end does not scroll back and move the balances under the pointer.
  const pageKeep = useRef<HTMLDivElement>(null);
  const keepHeight = () => {
    const keep = pageKeep.current;
    if (keep) keep.style.minHeight = `${Math.ceil(keep.getBoundingClientRect().height)}px`;
  };
  useLayoutEffect(() => {
    if (pageKeep.current) pageKeep.current.style.minHeight = "";
  }, [entry.revision, contact, targetWalletId, found?.identity]);
  const shieldedTo = address?.route === "shielded" && shieldedRoute !== null;
  const addrError = trezor && address && address.route !== "core" ? t("pay.confirm.trezor.address") : address?.route === "shielded" && !shieldedTo && !shieldedUnread ? addressProblem({ kind: "shielded" }) : null;
  const platform = address?.route === "platform";

  const detail = useContactDetail(walletId, identity ?? "", contact);
  const hasKeys = useHasKeys(walletId, identity);
  const accepted = acceptedContact !== null && acceptedContact === contact;
  const accepts = acceptsToo(detail.data, accepted);
  const summary = detail.data?.summary;
  const nameCheck = useNameStillTheirs(walletId, contact === null ? null : (summary ?? null));
  const payee = contact === null ? null : summary
    ? { payee: payeeOf(nameCheck.theirs === false ? { ...summary, username: null } : summary) }
    : shownAs?.payee.contact === contact ? shownAs
    : { payee: payeeOf(publicly({ identity: contact, displayName: null, username: null })) };
  const banner = contact === null ? null : payBanner({
    detail: detail.data,
    readError: detail.data === undefined && detail.isError ? errorMessage(detail.error) : null,
    watchOnly, lock: lockState, hasKeys, accepted,
  });
  const lockHeld = blocks(banner);
  const lockTxid = detail.data?.paymentLock?.txid ?? null;
  const check = () => {
    if (identity === null || contact === null) return;
    setChecked(lockTxid);
    resolve.mutate({ identity, contact });
  };
  const checkedLock = resolve.variables?.contact === contact && resolve.variables?.identity === identity && (lockTxid === null || lockTxid === checked);
  const resolvedLock = !checkedLock ? null
    : resolve.isError ? { text: errorMessage(resolve.error), resolved: false }
    : resolve.data ? resolveText(resolve.data)
    : null;

  const discreet = useUi((s) => s.discreet);
  const availableRead = useAvailableRead(walletId, advanced, sheets.held, address?.route === "shielded");
  const available = availableRead.duffs;
  const pools = usePoolBalances(walletId);
  const walletBalanceRead = useBalance(walletId);
  const walletBalance = walletBalanceRead.data;
  const paymentPending = usePaymentPending(walletId);
  const pendingCore = paymentPending.confirming;
  const heldCore = useCoreHeld(walletId);
  const coinjoinRead = useCoinJoinStatus(walletId);
  const coinjoin = coinjoinRead.data;
  const plainRead = usePlainSpendable(walletId);
  const plainSpendable = plainRead.data;
  const rescanHeld = heldForRescan(plainRead.error);
  const core = walletBalance ? corePools(walletBalance, coinjoin, plainSpendable, paymentPending.spendable) : null;
  const recipientPool = platform ? "platform" : shieldedTo ? "shielded" : undefined;
  const sourceKey = contact ?? (targetWalletId ? `wallet:${targetWalletId}` : found ? `user:${found.identity}` : "address");
  pickedForNow.current = sourceKey;
  // Every source can be picked for every kind of address. A pick holds for the kind of address it was made for (but
  // for `carried`): a Platform address starts on its own balance until another is picked.
  const pickKey = `${sourceKey}|${recipientPool ?? ""}`;
  // The Dash wallet and Shielded each pay a Dash address and a Shielded one: picked, they stay picked as either is read.
  const carried = explicitSource !== null && !platform && explicitSource.source !== "platform" && ((explicitSource.before === true && !accepts) || explicitSource.key.startsWith(`${sourceKey}|`));
  const explicit = explicitSource?.key === pickKey || carried ? explicitSource!.source : null;
  const started = startedOn?.key === pickKey ? startedOn.choice : null;
  // Left to the wallet, Shielded pays first (sendFunds.ts). Chosen coins, a fee rate and a change address are the Dash
  // wallet's: they pick it.
  const plainCoins = isPlain(advanced);
  const nobody = contact === null && targetWalletId === null && found === null && address === null;
  // To a username with a Shielded address it is waited for, as it decides which one of theirs is paid; to a Shielded
  // address too, as an earlier payment may still go through. So it is while nobody is entered or found yet: nothing can be
  // paid, and the form ticks no balance that a username would take back.
  const { duffs } = amount;
  const entered = amount.settled && !amount.fiat.error && typeof duffs === "number" && duffs > 0 ? duffs : null;
  const direct = address?.route === "shielded" || (found !== null && !!published?.shielded);
  /** Someone who is paid privately, or may be: their addresses are still being read. */
  const privately = byUsername && (published === undefined ? !publishedRead.isError : published.shielded !== null);
  const whom = contact !== null ? `contact:${contact}` : targetWalletId !== null ? `wallet:${targetWalletId}` : found !== null ? `user:${found.identity}` : address !== null ? `address:${address.address}` : null;
  const userSet = !isPlain(formMixed && advanced.coins === "mixed" ? { ...advanced, coins: DEFAULT_ADVANCED.coins } : advanced);
  if (advancedFor !== null && !userSet) setAdvancedFor(null);
  else if (advancedFor?.who === "next" && whom !== null) setAdvancedFor({ who: whom });
  /** Under Advanced, but not chosen for them: Mixed that the form started on, or what was set for an earlier person. Coins picked
   * one by one are the user's for whomever they pay. */
  const leftOver = !plainCoins && advanced.coins !== "selected" && advancedFor?.who !== "next" && (advancedFor === null || advancedFor.who !== whom);
  /** For them the first look at Shielded is waited for, unless the user picked a balance. */
  const first = privately && usesShielded && external === null && explicit === null && (plainCoins || leftOver);
  const coming = useShieldedComing(walletId, usesShielded && external === null, { duffs: entered, direct: direct || explicit === "shielded", first });
  // What is left over gives way as the form waits: nothing of it is drawn for them. What the user chose, only once it is
  // known that they have a Shielded address.
  if (first && leftOver && !sheets.held && (coming === undefined || coming.start) && (advancedFor === null || published !== undefined)) {
    setAdvanced(DEFAULT_ADVANCED);
    setStartedOn(null);
  }
  const back = coming?.back ?? 0;
  const shieldedCanPay = useShieldedPays(walletId, usesShielded && external === null, coming, (nobody && external === null) || (found !== null && published?.shielded !== null) || address?.route === "shielded", direct);
  const shieldedPays = found !== null && published?.shielded !== null && shieldedMissing ? undefined : shieldedCanPay;
  // A Platform address, and an accept with its payment, are paid from one balance alone.
  const onlyOne = platform || accepts;
  // "Any balance" may come under From then: listed from the first and while the form is open, it moves no other balance
  // away under a click.
  const anyPlace = useRef(false);
  if ((shieldedToCome || shieldedMissing) && !accepts) anyPlace.current = true;
  const contactRead = contact === null || detail.data !== undefined || detail.isError;
  const autoStart = !plainCoins || onlyOne ? false : shieldedPays !== true ? shieldedPays : contactRead ? true : undefined;
  const dashSide = advanced.coins === "mixed" ? "mixed" : "core";
  const picked: PaySource | null = explicit === "core" ? dashSide : explicit;
  const choice: SendChoice = trezor ? "core"
    : picked !== null ? picked
    : started === null ? (autoStart === false ? recipientPool ?? dashSide : "auto")
    : started.source === "auto" ? (onlyOne ? recipientPool ?? dashSide : plainCoins ? "auto" : dashSide)
    : started.source === "mixed" || started.source === "core" ? dashSide : started.source;
  // A balance picked once this was drawn: what the form would choose by itself comes too late then.
  const picks = useRef(0);
  const picksDrawn = picks.current;
  const selectSource = (next: SendChoice, byUser = true) => {
    if (sheets.held) return;
    if (byUser) picks.current++;
    keepHeight();
    if (next === "auto") {
      setExplicitSource(null);
      // Where one balance alone can pay, that one is what the form starts on.
      setStartedOn(onlyOne ? null : { key: pickKey, choice: { source: "auto", by: "user" } });
      setAdvanced((a) => (isPlain(a) ? a : DEFAULT_ADVANCED));
      return;
    }
    // To a username each balance pays the address of its own kind: picking one that they publish pays that one.
    // Whether Shielded can pay the one of its kind isn't known before its status is: it pays no other meanwhile.
    const unread = found !== null && next === "shielded" && !shieldedRead;
    if (unread && tip) {
      setUserKind(null);
      if (amountOrigin.current === "coreMax") setAmountFrom("none", "");
    }
    const kind = found && payable && !unread ? kindFrom(next, payable) : null;
    if (found && kind !== null && kind !== tip?.kind) {
      setUserKind({ identity: found.identity, kind });
      // What was filled for another address of theirs doesn't carry over; before the first one there is none.
      if (tip && kind !== "shielded") setMemo("");
      if (tip && amountOrigin.current === "coreMax") setAmountFrom("none", "");
    }
    const key = pickedForNow.current !== sourceKey ? `${pickedForNow.current}|` : kind === null ? pickKey : `${sourceKey}|${kind === "core" ? "" : kind}`;
    setExplicitSource({ key, source: next === "mixed" ? "core" : next, before: byUser && nobody && next !== "platform", for: byUser ? entryNow.current.revision : null });
    // Of what is chosen by now: the form's own start on Mixed may not be drawn yet.
    if (next === "mixed") {
      setAdvanced((a) => ({ ...a, coins: "mixed" }));
      setFormMixed(false);
    }
    if (next === "core") setAdvanced((a) => (a.coins === "mixed" ? { ...a, coins: "any" } : a));
  };
  // Its button goes as it is pressed: the focus goes to the choice it made.
  const backToAny = () => {
    selectSource("auto");
    requestAnimationFrame(() => document.querySelector<HTMLElement>(".pay-from .fold-row, .pay-from input:checked")?.focus());
  };
  const mixedDuffs = core?.mixed;
  // No mixing session running: a normal payment may spend the CoinJoin denominations too (after the ordinary
  // coins), so the Dash wallet holds what Max sends, the engine's `maxSpendable`, not what Mixed and Mixing leave.
  const corePool = coinjoin?.state === "idle" && coinjoin.sessions.length === 0 && plainSpendable !== undefined ? plainSpendable : core?.core;
  const mixedAvailableRead = useAvailableRead(walletId, { ...DEFAULT_ADVANCED, coins: "mixed" }, sheets.held || typeof mixedDuffs !== "number");
  const mixedAvailable = mixedAvailableRead.duffs;
  const prefs = useUi((s) => s.prefs);
  const live = liveSources(network, prefs);
  // Lower than Home's Dash figure: what of it the Dash wallet's figure here leaves out, said under it.
  const coreRowFigure = coreRowDuffs(advanced.coins === "selected", available, corePool);
  // While the mixer is idle a normal payment also spends CoinJoin's denominations (its `maxSpendable` holds them):
  // the difference is said once that figure is read, not from the stand-in.
  const idleMixer = coinjoin?.state === "idle" && coinjoin.sessions.length === 0;
  const coreGapParts = useCoreGap(walletId, network, advanced.coins === "selected" || coinjoin === undefined || (idleMixer && plainSpendable === undefined) ? null : coreRowFigure, "send");
  // Send to an address mounts Home's Transfer sheet, which carries the flows' sheets; a contact's payment does not.
  const freeCoinJoin = useCoinJoinFree(walletId, network, { sheetsMounted: contact === null });
  // On a phone what is in CoinJoin is said apart, beside the action that frees it; the rest under the figure.
  const coinjoinPart = compact && freeCoinJoin.run ? (coreGapParts?.find((p) => p.kind === "coinjoin")?.text ?? null) : null;
  const captionParts = coreGapParts?.filter((p) => coinjoinPart === null || p.kind !== "coinjoin") ?? [];
  const coreGapWords = captionParts.length ? captionParts.map((p) => p.text).join(t("home.core.separator")) : null;
  // One payment from Shielded is one transition: what it can take, when not every note.
  // To a Platform address Shielded pays through Transfer's move first: no figure of one transition there.
  const shieldedMost = useShieldedMost(walletId, shieldedMostKind(contact !== null, address?.route), typeof pools.shielded === "number" && pools.shielded > 0 && !spendsOff && address?.route !== "platform");
  const rows = fromRows({
    coreDuffs: coreRowFigure, coreGap: coreGapWords, coreHolds: captionParts.some((p) => p.kind === "held"), coreGapCoinJoin: coinjoinPart, chosen: choice === "auto" ? "core" : choice, compact, mixedDuffs: core ? (typeof mixedDuffs === "number" ? mixedDuffs : 0) : undefined, mixedAvailable,
    mixedFailed: mixedAvailableRead.failed, mixedHeld: coinjoin?.balances.heldFromMixing,
    payUser: tip && payable ? payable : undefined, directAddress: contact === null, recipientPool, dest: contact === null ? address?.route : undefined, shielded: pools.shielded, platform: pools.platform,
    amount: shown.briefWithUnit, discreet, acceptsToo: accepts, shieldedHold: pools.shieldedHold,
    live, shieldedSyncs: shieldedUnread, shieldedSpendsOff: spendsOff, shieldedMost: address?.route === "platform" ? null : shieldedMostShort(shieldedMost.data, true),
  });
  // Where Shielded can't pay, the form starts on a source that can (defaultSource.ts): coins the user chose (coin
  // control, Tools), a source picked, or an amount typed or set by Max decide it as they are. A balance read or emptied
  // later moves it only as the effect below says.
  const userPick: PaySource | null = picked ?? (advanced.coins !== DEFAULT_ADVANCED.coins ? dashSide : null);
  // Mixed reads as empty until the mixer's status and what its coins can pay are read: the start
  // waits for them, as for the contact's detail (which can rule Platform out).
  const mixedRead = (coinjoin !== undefined || coinjoinRead.isError) && (typeof mixedDuffs !== "number" || mixedDuffs === 0 || mixedAvailable !== undefined || mixedAvailableRead.failed);
  const coreRead = advanced.coins !== DEFAULT_ADVANCED.coins || available !== undefined || availableRead.failed;
  const sourcesRead = walletBalance !== undefined && coreRead && mixedRead && contactRead;
  // The Dash wallet is judged by what the form offers it can pay, its "Available" (`maxSpendable`,
  // capped as `plainOffer` caps it while the mixer runs), or by its row's pool if that read failed.
  const startRows = rows.map((r) => (r.source === "core" && advanced.coins === DEFAULT_ADVANCED.coins ? { ...r, duffs: plainOffer(available, advanced.coins, core?.core, coinjoin?.state) ?? r.duffs } : r));
  const suggestedBy = sourcesRead ? defaultSource(startRows, recipientPool, userPick, contact === null) : null;
  // To a username whose balance here is empty, the form starts on a balance that holds funds: its row says how to pay.
  const fundedRow = tip && payable && suggestedBy?.by === "recipient" && startRows.find((r) => r.source === suggestedBy.source)?.duffs === 0 ? startRows.find((r) => (r.duffs ?? 0) > 0 && kindFrom(r.source, payable) === null) : undefined;
  const suggested: SourceChoice<PaySource> | null = fundedRow ? { source: fundedRow.source, by: "funded" } : suggestedBy;
  // Which published address a payment to the username starts on, once the balances that decide it are read.
  const shieldedRead = shieldedStatusRead.data !== undefined && !shieldedClosed;
  // An earlier payment from Shielded may still go through: the same one, from the Dash wallet, could pay them twice.
  const mayStillPay = shieldedRoute !== null && earlierPayment(shieldedRoute);
  // So may one from either balance to the username, or one arrived that the user thinks didn't. Until an answer says that
  // there is none (a read that failed or runs again is no answer), the wallet chooses no address of theirs but the
  // Shielded one, where Send asks of it (`useEarlier`) and the payment says that it arrived.
  const openRead = useEarlierPayments(walletId, found && payable?.shielded ? payable.shielded : null, found && { identity: found.identity, username: found.username, dash: payable?.core ?? null });
  const openUnread = !!payable?.shielded && !openRead.isError && (!isAnswered(openRead) || shieldedUnknown);
  const someOpen = !!payable?.shielded && (mayStillPay || openRead.isError || shieldedStatusRead.isError || (openRead.data?.length ?? 0) > 0
    || (found !== null && shieldedRoute !== null && mayStandInTheWay(shieldedRoute, payable.shielded, found)));
  // The user chose where they are paid with the balance they picked, for them or before they were entered.
  const addressPicked = explicit !== null && (explicitSource!.before === true || explicitSource!.for === entry.revision);
  const pickedForThem = addressPicked && !explicitSource!.before;
  /** The username whose Shielded address was kept for an open payment. */
  const keptFor = useRef<string | null>(null);
  // Coins, a fee rate or a change address pick the Dash wallet: that counts where Shielded can't be checked. Not Mixed,
  // which the form can start on by itself.
  const coinsPick = shieldedMissing && !plainCoins && advanced.coins !== "mixed" ? "core" : null;
  const byCoins = !addressPicked && coinsPick !== null && tip?.kind === "core";
  const byAdvanced = userSet && advancedFor !== null && advancedFor.who === whom;
  const pickedTip = useMemo(() => tip && { ...tip, chosen: !addressPicked && !byCoins, before: (addressPicked && !pickedForThem) || byCoins, byAdvanced }, [tip, addressPicked, pickedForThem, byCoins, byAdvanced]);
  useEffect(() => {
    if (!found || !payable || picks.current !== picksDrawn) return;
    // Before this wallet's Shielded is read, only another balance picked for them says where they are paid.
    const byHand = addressPicked ? explicit : coinsPick;
    if (!shieldedRead && published?.shielded !== null && (byHand === null || byHand === "shielded" || kindFrom(byHand, payable) === null)) {
      // An address the wallet chose while it could read it is no longer to be paid by itself.
      if (shieldedMissing && tip && !sheets.held) {
        setUserKind(null);
        if (amountOrigin.current === "coreMax") setAmountFrom("none", "");
      }
      return;
    }
    // Left to the wallet: their Shielded address, from Shielded, or for an amount that can't pay their Dash one.
    if (choice === "auto") {
      if (autoStart === undefined || sheets.held) return;
      // A look at earlier payments that failed, or runs again after that, has not said that there is none: only one that
      // ended moves the payment to their Dash address.
      const past = pastNow && (!openUnread || tip?.kind === "core");
      const kind = payable.shielded && !(payable.core && past) ? "shielded" : payable.core ? "core" : null;
      if (autoStart && kind !== null) {
        if (userKind?.identity === found.identity && userKind.kind === kind) return;
        setUserKind({ identity: found.identity, kind });
        return;
      }
    }
    const keepShielded = !addressPicked && someOpen;
    if (sheets.held || (!addressPicked && openUnread && !someOpen)) return;
    if (addressPicked) keptFor.current = null;
    const freed = !someOpen && !openUnread && keptFor.current === found.identity;
    // Again when the address picked is no longer published, one the wallet chose is no longer to be paid by itself, or
    // the payment it kept their Shielded one for is settled or answered for. And when the balance was picked just as the
    // form chose their address: the one that goes with the pick is paid.
    const theirs = addressPicked ? kindFrom(explicit!, payable) : null;
    const crossed = theirs !== null && theirs !== tip?.kind;
    if (tip && !freed && !crossed && (tip.kind === "shielded" || !keepShielded)) return;
    const duffsOf = (r: PoolReading) => (typeof r === "number" ? r : r === "loading" ? undefined : 0);
    const kind = (keepShielded ? "shielded" : (explicit ?? coinsPick) !== null ? kindFrom((explicit ?? coinsPick)!, payable) : null) ?? startKind(payable, {
      // Coins the user chose pay it, whatever they hold now: their figure decides nothing, so nothing waits for it.
      core: advanced.coins === "selected" ? 1 : coreRowFigure === undefined || !mixedRead ? (walletBalanceRead.isError ? 0 : undefined) : coreRowFigure + (mixedAvailable ?? 0),
      // A Shielded balance still being scanned cannot pay yet: the start does not wait for it.
      shielded: spendsOff || typeof pools.shielded !== "number" ? 0 : pools.shielded,
      platform: duffsOf(pools.platform),
      // Mixed can be the form's own pick, so it moves no payment to another address than their balances decide.
    }, advanced.coins === "selected" ? "core" : null);
    if (!kind) return;
    keptFor.current = keepShielded ? found.identity : null;
    // The address the form paid is gone: what was filled for it does not carry to another kind of payment.
    if (userKind?.identity === found.identity) {
      if (amountOrigin.current === "coreMax") setAmountFrom("none", "");
      if (kind !== "shielded") setMemo("");
    }
    setUserKind({ identity: found.identity, kind });
  });
  useEffect(() => {
    if (trezor || sheets.held || picks.current !== picksDrawn) return;
    // Nobody picked it: a start on another balance is made again once Shielded can pay, or is waited for, whatever is
    // entered; one left to the wallet, once it can't. What one balance alone pays has nothing to wait for, and would be
    // started and taken back without end.
    if (started !== null && (started.by !== "user" || first || (!nobody && shieldedUnread)) && (started.source === "auto" ? shieldedPays === false : (autoStart === true || (autoStart === undefined && !!coming?.start)) && explicit === null)) return setStartedOn(null);
    if (started !== null || autoStart === undefined) return;
    if (autoStart) return setStartedOn({ key: pickKey, choice: { source: "auto", by: "fallback" } });
    // Whom it pays, and whether Shielded can, may both still come.
    if (nobody && shieldedUnread) return;
    if (recipientPool) {
      if (!suggested || memo) return;
      const unsettled = pools.shieldedEstimating || pools.shieldedHold || (mayStillPay && !tip) || shieldedRoute?.pendingShields.length || shieldedFlow.running || shieldedFlow.unseen;
      const keepShielded = recipientPool === "shielded" && suggested.by === "funded" && unsettled;
      setStartedOn({ key: pickKey, choice: keepShielded ? { source: "shielded", by: "recipient" } : suggested });
      return;
    }
    const typed = amountOrigin.current === "user" || amountOrigin.current === "coreMax";
    const start: SourceChoice<PaySource> | null = userPick !== null ? { source: userPick, by: "user" } : shieldedUnread ? { source: "core", by: "fallback" } : (suggested ?? (typed ? { source: "core", by: "fallback" } : null));
    if (start === null) return;
    setStartedOn({ key: pickKey, choice: start });
    if (start.source === "mixed" && advanced.coins === DEFAULT_ADVANCED.coins) {
      setAdvanced((a) => ({ ...a, coins: "mixed" }));
      setFormMixed(start.by !== "user");
    }
  });
  // Said only while that source can still pay: one that ran out shows its reason instead.
  const chosenForYou = !recipientPool && explicit === null && started?.by === "funded" && choice !== "auto" && choice === started.source && chosenReason(rows, choice) === null;
  const activity = usePlatformActivity(walletId);
  const revision = `${instance}:${entry.revision}:${targetWalletId ?? ""}:${targetAddress ?? ""}:${tip?.address ?? ""}`;
  const shieldedHolds = shieldedRoute?.ready ? creditsToDuffs(shieldedRoute.balance) : null;
  // Stands for that amount and any larger one, until Shielded holds something else.
  const pastNow = pastShielded !== null && !someOpen && pastShielded.identity === found?.identity && pastShielded.holds === shieldedHolds
    && (entered === null ? amount.text.trim() !== "" : entered >= pastShielded.duffs);
  // One form for a Dash address or a contact, whether the wallet picks the balance or the user picked Shielded.
  const shared = !card && !external && !platform && !shieldedTo && (choice === "auto" || (choice === "shielded" && contact === null));
  // A Shielded address is paid from one balance: Shielded, or the Dash wallet through its own way there.
  const toShielded = shieldedTo && contact === null && !card && !external && (choice === "auto" || choice === "shielded");
  const [routeConfirm, setRouteConfirm] = useState<{ quote: PaymentQuote; wallet?: WalletPayee; tip?: TipRecipient; acceptEarlier?: string[] } | null>(null);
  // One two-step payment at a time (the engine's rule): while another is under way, this one is paid the other way.
  const routesRead = useSendRoutes(walletId);
  const routes = routesRead.data;
  const anotherRoute = routeConfirm === null && !!routes?.some(routeOpen);
  const paidContact = useMemo(() => (contact !== null && identity !== null ? { identity, contact } : null), [contact, identity]);
  // From Shielded (PayFromShielded.tsx): the quote of a payment to a Shielded address, and Max of any.
  const shieldedPayTo = shieldedTo ? { address: address.address, route: "shielded" as const } : null;
  const shielded = useShieldedPay({
    walletId, network, tip, fromMax, active: toShielded || shared, to: shieldedPayTo, coreRecipient: shared && address?.route === "core" ? address.address : null, contact: shared ? paidContact : null, text: amount.text, duffs, memo,
    setAmount: (text) => {
      setAmountFrom(shared ? "coreMax" : "user", text, true);
      if (shared) setSubtractFee(false);
    },
    settled: amount.settled && !amount.fiat.error && !scanner.busy,
    blocked: spendsOff ? SHIELDED_SPENDS_COPY.unavailable : shieldedTo && multi && more.length > 0 ? t("pay.shielded.oneRecipient") : chosenReason(rows, "shielded"),
  });
  const shieldedFlow = shielded.flow;
  // What the wallet's own choice, or Shielded picked, pays of a payment to a Dash address or a contact.
  const mixerRuns = coinjoin !== undefined && coinjoin.state !== "idle";
  // Not both while CoinJoin holds the Dash wallet to a budget, nor beside a two-step payment, whose Dash would be counted.
  const jointRead = !coinjoinRead.isPending && !routesRead.isPending;
  const joined = coinjoin !== undefined && !mixerRuns && routes !== undefined && !anotherRoute;
  const fundsChoice: FundsChoice = !shared ? "core" : choice === "shielded" ? "shielded" : shielded.why === null || back > 0 ? "auto" : "core";
  const dashOwn = plainOffer(available, advanced.coins, core?.core, coinjoin?.state);
  const funds = usePayFunds(walletId, fundsChoice, shared || plainCoins ? dashOwn : core?.core, shared || (shieldedPays === true && !card && !onlyOne && !shieldedTo), joined, first);
  const bare = !tip && targetWalletId === null && more.length === 0 && [label, linkLabel, message].every((text) => text.trim() === "");
  // Dash an earlier payment moved and did not spend is this one's: signed here, it moves only what is missing.
  const way = shared ? directWay(contact !== null ? "contact" : "core", bare && !anotherRoute && !funds.left) : null;
  // More than Shielded holds needs no quote, which is read from the network.
  const pastHolds = entered !== null && shieldedHolds !== null && entered > shieldedHolds;
  const shieldedCant = shielded.why !== null || pastHolds;
  const tries = shared && !shieldedUnread && !shieldedCant && shieldedPays !== undefined && funds.left !== undefined;
  const balanceSource = choice === "mixed" ? "core" : choice === "auto" || shared ? (way === "contact" && tries ? "shielded" : "core") : choice;
  const balance = useBalancePay({
    walletId, identity, contact, fromMax, source: balanceSource, duffs, shown, blocked: chosenReason(rows, balanceSource),
    settled: amount.settled && !amount.fiat.error && !scanner.busy,
    basis: balanceSource === "shielded" ? `${pools.shielded}|${pools.shieldedHold?.credits ?? ""}` : `${pools.platform}|${activity.dataUpdatedAt}`,
    recipientRevision: revision, lessFee: shared && subtractFee,
  });
  const { flow } = balance;
  const routeWaits = scanner.busy || locked || sheets.held;
  const routeTried = useSendRouteQuote(walletId, way === "route" && tries && !routeWaits ? "shielded" : null, address?.address ?? null, entered, null, routeConfirm !== null, subtractFee);
  const directRefusal = way === "route" ? routeTried.error : way === "contact" ? balance.refused : null;
  const payer = shared ? payerOf({ way, choice: choice === "shielded" ? "shielded" : "auto", short: shieldedCant, refused: directRefusal, asked: entered ?? 0 }) : null;
  // Only Shielded carries a memo: with one, the Dash wallet is no way on.
  const dashToShielded = choice === "auto" && toShielded && memo.trim() === "";
  // For what Shielded holds alone: a network that didn't answer, or a transfer under way, is no reason to pay in public.
  const shieldedShort = pastHolds || forItsBalance(shielded.refused);
  // What is still to come to Shielded may pay it, so the form waits until that is known. Its quote can
  // know of the last payment before its balance does.
  const comesFor = entered !== null && back > 0 && entered <= (shieldedHolds ?? 0) + back;
  // While a move of it runs, or has a result nobody looked at yet, Shielded isn't asked: what it may pay waits for that.
  const moveUnderWay = shieldedFlow.running || (shieldedFlow.unseen && shieldedFlow.kind !== "send");
  const moveOpen = choice === "auto" && (toShielded || shared) && moveUnderWay;
  const moveHolds = moveOpen && entered !== null && entered <= (shieldedHolds ?? 0) + back;
  const mayComeBack = choice === "auto" && toShielded && entered !== null && shieldedShort && !moveHolds
    && (comesFor || (!pastHolds && shieldedStatusRead.isFetching));
  const pastShieldedTo = dashToShielded && !mayStillPay && shieldedShort && !moveHolds && !mayComeBack;
  const source: PaySource = choice !== "auto" && !shared ? choice : (shared ? payer === "direct" : !pastShieldedTo) ? "shielded" : "core";
  const choiceNow = useRef(choice);
  choiceNow.current = choice;
  // A username whose Shielded address this amount can't reach is paid at the Dash one they publish, if any and if no
  // earlier payment to them is open. Else the Dash wallet pays their Shielded one, where that is asked about.
  const goesPast = !!found && !!payable?.core && tip?.kind === "shielded" && pastShieldedTo && !openUnread && !someOpen && entered !== null && !pastNow;
  // The form is about to choose the username's address again.
  const choosesAnew = goesPast || (choice === "auto" && pastNow && !openUnread && tip?.kind === "shielded") || (choice !== "auto" && !!found && !openUnread && !someOpen && keptFor.current === found.identity);
  useEffect(() => {
    if (someOpen) setPastShielded(null);
    else if (goesPast && routeConfirm === null) setPastShielded({ identity: found.identity, duffs: entered, holds: shieldedHolds });
  });
  /** The balance pays the contact without a payment signed here. */
  const balancePays = balance.active && (!shared || payer === "direct");
  // A two-step payment to the same address is still under way: no other balance or way pays them again by itself. Unread,
  // it may be; the two-step payment itself is refused then, no other way of paying is.
  const paidTwoStep = routes?.some((r) => routeOpen(r) && (r.recipient === address?.address || more.some((m) => m.recipient?.address === r.recipient)));
  const openToThem = routeConfirm !== null || address?.route !== "core" || (!shared && pickedForThem) ? null
    : paidTwoStep ? t("pay.route.refused.open")
    : routesRead.isError && payer !== "direct" ? t("pay.funds.unchecked") : null;
  // What decides whether the wallet's own choice may pay them is still being read.
  const choiceUnread = (!addressPicked && !!tip && tip.kind !== "shielded" && openUnread) || (!pickedForThem && address?.route === "core" && routesRead.isLoading);
  const balanceForm = balancePays && !shared;
  const shieldedActive = toShielded && source === "shielded";
  const pair = !trezor && contact === null && !card && !external && address ? pairRoute(source, address.route) : null;
  // From Platform a username is paid in one payment or not at all: another balance says which move comes first.
  const userMoveFirst = !!tip && pair !== null && pair.kind !== "direct" && pair.kind !== "coreToShielded";
  const moveFirst = userMoveFirst || pair?.kind === "moveFirst" || pair?.kind === "mixedToPlatform";
  const platformPay = platform && source === "platform";
  const routeSource = userMoveFirst ? null : pair?.kind === "coreToShielded" ? "core" : pair?.kind === "twoStep" && (source === "platform" || source === "shielded") ? source : null;
  const routed = routeSource !== null;
  // Coin control on a payment the Dash wallet routes to a Shielded address: it pays from the chosen coins alone.
  const coinsChosen = routeSource === "core" && advanced.coins === "selected";
  const routeCoins = useMemo(() => (coinsChosen ? advanced.selected.map(outpointOf) : null), [coinsChosen, advanced.selected]);
  // Once shown, the chooser stays: picking any funds again doesn't take it away under the pointer.
  const [routeCoinsShown, setRouteCoinsShown] = useState(false);
  useEffect(() => {
    if (coinsChosen) setRouteCoinsShown(true);
    else if (routeSource !== "core") setRouteCoinsShown(false);
  }, [coinsChosen, routeSource]);
  const routeRowWhy = !routed ? null
    : routeSource === "core" && !addressPicked && mayStillPay ? t(tip ? "dashpay.tips.spendPending" : "errors.shielded.spend_pending")
    : watchOnly ? t("pay.error.watchOnly")
    : multi && more.length > 0 ? t("pay.route.oneRecipient", { source: sourceLabel(routeSource) })
    : routeSource === "core" && spendsOff ? SHIELDED_SPENDS_COPY.unavailable
    : routeSource === "core" && memo.trim() ? t("pay.route.memo")
    : routeCoins?.length === 0 ? t("pay.form.chooseCoins")
    : routeSource === "shielded" ? (choice === "auto" ? null : shielded.why) : chosenReason(rows, routeSource);
  const routeDuffs = routed ? entered : null;
  const routeBlocked = routeWaits || (routeSource === "core" && rescanHeld);
  const routeAsked = useSendRouteQuote(walletId, !shared && !routeBlocked && !routeRowWhy ? routeSource : null, address?.address ?? null, routeDuffs, routeCoins, routeConfirm !== null);
  const routeQuote = shared ? routeTried : routeAsked;
  const routeWords = { balance: balanceMask, needed: mask, credits: (credits: string) => shown.withUnit(creditsToDuffs(credits)), duffs: shown.withUnit, chain: shown.chain, unit: shown.amountUnit };
  const routeProblem = routeRowWhy ?? (routeDuffs !== null && routeQuote.isError ? routeErrorText(routeQuote.error, "start", routeWords, routeSource, coinsChosen) : null);
  const quote = !routeProblem && !routeBlocked && routed && routeDuffs !== null ? routeQuote.data : undefined;
  const routeBalance = useRouteSourceBalance(walletId, quote?.source);
  const routeTotal = quote ? paymentTotal(quote, routeBalance) : null;
  // The move into the address's own balance opens Transfer here, as Myself does.
  const openNext = (move: "coreToShielded" | "coreToPlatform" | "shieldedToPlatform" | "platformToShielded" | "shieldedToCore" | "platformToCore" | "coreToMixing" | "mixedToShielded") => {
    if (move === "mixedToShielded") transferFor(b, walletId).startAt("mixed", "shielded");
    else transferFor(b, walletId).start(move);
  };
  const moveRoute = moveUnderWay && (moveHolds || choice === "shielded") ? routeOfMove(shieldedFlow.kind) : "send";
  const [moveShown, setMoveShown] = useState(false);
  const showMove = moveRoute === "send" ? null : {
    label: SHIELDED_COPY.show,
    run: () => {
      setMoveShown(true);
      transferFor(b, walletId).start(moveRoute);
    },
  };
  const coreForm = shared || (!platform && !external && !shieldedActive && !moveFirst && !routed);
  /** Why nothing pays now: a payment under way, or Shielded, picked, can't. */
  const pickedWhy = openToThem ?? (shared && choice === "shielded" ? shielded.why : null);
  const money = (d: number) => (discreet ? shown.masked() : shown.withUnit(d));
  // Where else the wallet's Dash is, for an amount no balance can pay now.
  const elsewhere = [
    ...(coreGapParts ?? []).map((p) => p.text),
    ...(typeof pools.platform === "number" && pools.platform > 0 ? [t("pay.funds.inPlatform", { amount: discreet ? shown.masked() : shown.briefWithUnit(pools.platform) })] : []),
  ];
  const chosenDraft = useChosenFunds(walletId, payDraft, network, 0, t("pay.request.fundedMoved"), fundsChoice, joined, true, first);
  // The engine found more than a review had shown: it is shown again, once the earlier payments were looked at anew,
  // and only while the form still says what was refused.
  const [returning, setReturning] = useState<{ of: string; looked: boolean; /** Review pressed while a look wasn't said yet, or the payment was worked out again: it waits for that. */ by?: "submit" | "review" | "psbt" | "platform" } | null>(null);
  // The review names the balance that pays wherever another one could have: also one the wallet took by itself.
  // So does one that a press waited for: the form may have said another balance as Review was pressed.
  // An open review keeps what it says: Shielded can still answer behind it.
  const pressWaited = useRef(false);
  if (returning?.by) pressWaited.current = true;
  const payerNamed = useRef(false);
  if (!sheets.held) payerNamed.current = shared || (pressWaited.current && choice === "mixed") || (choice === "core" && advanced.coins === "any" && usesShielded && external === null && (explicit !== null || pressWaited.current || shieldedUnread || shieldedRoute?.ready === false || (shieldedHolds ?? 0) > 0 || !!coming?.start));
  const namesPayer = payerNamed.current;
  const byMixed = advanced.coins === "mixed";
  const sendDraft: DraftApi = useMemo(() => ({
    ...chosenDraft,
    paidFrom: undefined,
    ...(namesPayer && {
      paidParts: (shownAs: FundedEstimate) => {
        const plan = shownAs.fundedBy;
        const of = (from: "shielded" | "core" | "mixed", part: number | null = null) => ({ source: from, label: sourceLabel(from), duffs: part });
        if (!plan) return [of(byMixed ? "mixed" : "core")];
        if (plan.alone) return [of("shielded")];
        const parts = paidParts(shownAs);
        return [of("shielded", parts?.shielded), of("core", parts?.core)];
      },
    }),
  }), [chosenDraft, namesPayer, byMixed]);
  // Whom the payment is to, where the page knows it: the engine looks for an earlier one to them, whichever balance
  // pays and at whichever of their addresses.
  const knownPayee = useMemo<KnownPayee | null>(
    () => (tip ? { identity: tip.identity, shielded: publishedShielded, dash: tip.dash ?? null } : contact !== null ? knownContact(contact) : null),
    [tip, publishedShielded, contact],
  );
  const who: Person | undefined = tip ?? (contact !== null && payee ? { identity: contact, username: null, name: payee.payee.name } : undefined);
  // What an earlier payment from the Dash wallet to the same person, or Shielded address, asks first.
  // `noWay`: the username can't be paid at their Shielded address, for a reason that doesn't pass by itself.
  const noWay = !!tip && (routeSource === "core" ? routeRowWhy !== null || routeQuote.isError : shieldedActive && !!shieldedRoute?.ready && !shieldedFlow.running && (shielded.why !== null || shielded.refused !== null));
  const earlierTo = (shieldedActive || routeSource === "core") && address?.route === "shielded" ? address.address : tip ? publishedShielded : null;
  // The Dash addresses it pays; a person's are known by who they are.
  const paysAddresses = JSON.stringify(who || external || card ? [] : [address?.route === "core" ? address.address : null, ...(multi ? more.map((r) => r.recipient?.address ?? null) : [])].filter((a) => a !== null));
  const dashTo = useMemo(() => JSON.parse(paysAddresses) as string[], [paysAddresses]);
  const [ownEarlier, setOwnEarlier] = useState<string | null>(null);
  const own = useMemo(() => (ownEarlier === null ? undefined : JSON.parse(ownEarlier) as AbandonedPayment[]), [ownEarlier]);
  const earlier = useEarlier(walletId, earlierTo, who, { to: dashTo, payee: knownPayee, own }, noWay);
  const acceptEarlier = earlier.warns.map((p) => p.txid);
  // The review of a payment from Shielded asks by itself of those whose record was lost: not twice, unless it was to them.
  const lostSpends = source === "shielded" ? (shieldedStatus?.unrecordedSpends ?? []).map((s) => activityTxid(s.activityId)) : [];
  const warns = earlier.warns.filter((p) => !p.unsure || !lostSpends.includes(p.txid));
  const [warned, setWarned] = useState<{ of: string; warns: typeof earlier.warns; go: () => void } | null>(null);
  /** Goes on to the payment's own review, once the user was warned of what may still go through. */
  const afterWarning = (go: () => void) => (warns.length > 0 ? setWarned({ of: acceptEarlier.join(), warns, go }) : go());
  // The warning is of what stood at Review: anything else is reviewed again.
  const warningStands = warned !== null && !earlier.asks && (earlier.looking || warned.of === acceptEarlier.join());
  useEffect(() => {
    if (warned && !warningStands) setWarned(null);
  }, [warned, warningStands]);
  const earlierAmount = (duffs: number) => <bdi dir="ltr">{shown.withUnit(duffs)}</bdi>;
  // The line under the amount can take two rows in a narrow window, and which it takes changes with the recipient and
  // the balance: the amount keeps the most room it had, so From stays where it is, until its width changes.
  const amountRoom = useRef({ width: 0, height: 0 });
  const keepAmountRoom = () => {
    if (!amountSlot || rescanHeld) return void amountSlot?.style.removeProperty("min-height");
    const width = amountSlot.getBoundingClientRect().width;
    if (width === 0) return;
    if (width !== amountRoom.current.width) {
      amountSlot.style.minHeight = "";
      amountRoom.current = { width, height: 0 };
    }
    amountRoom.current.height = Math.max(amountRoom.current.height, amountSlot.getBoundingClientRect().height);
    amountSlot.style.minHeight = `${amountRoom.current.height}px`;
  };
  useLayoutEffect(keepAmountRoom);
  useEffect(() => {
    window.addEventListener("resize", keepAmountRoom);
    return () => window.removeEventListener("resize", keepAmountRoom);
  });
  // A send that went out, or may have (a pending result is toasted and dropped at once), clears the form
  // once its sheet is gone, if the form still pays that address. A refusal Back can change keeps it.
  const shieldedSentTo = useRef<string | null>(null);
  // The username that send paid: their form ends with it, whatever address they publish by then.
  const shieldedSentUser = useRef<string | null>(null);
  const { kind: sentKind, step: sentStep, open: sentOpen, request: sentRequest, error: sentError } = shieldedFlow;
  // The flow is shared with Transfer, which can take it over while Send is hidden: a send from
  // Shielded under way (authorizing at its confirm, or past it) keeps Send from being kept (KeptPage),
  // so the clearing above isn't missed.
  const shieldedSending = sentKind === "send" && ((sentStep !== "form" && sentStep !== "confirm") || shieldedFlow.running);
  useEffect(() => {
    if (sentKind !== "send") return;
    if (sentStep === "running" || sentStep === "done") {
      if (sentRequest?.kind === "send" || sentRequest?.kind === "out") shieldedSentTo.current = sentRequest.to ?? null;
      shieldedSentUser.current = sentRequest?.kind === "send" ? (sentRequest.tip?.identity ?? null) : null;
    } else if (sentStep === "confirm" || (sentStep === "refused" && (shieldedCanChange(sentError) || refusedForEarlier(sentError)))) {
      shieldedSentTo.current = null;
      shieldedSentUser.current = null;
    } else if (sentStep === "form" && !sentOpen && shieldedSentTo.current !== null) {
      if (addressNow.current?.address === shieldedSentTo.current || (shieldedSentUser.current !== null && found?.identity === shieldedSentUser.current)) {
        clearAddressForm();
        setAmountFrom("none", "");
      }
      shieldedSentTo.current = null;
      shieldedSentUser.current = null;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sentKind, sentStep, sentOpen, sentRequest, sentError]);
  const balanceOpen = flow !== null && (balance.confirmed !== null || flow.step !== "confirm" || flow.running);
  const reviewed = useReviewedPayee(summary ?? publicly({ identity: contact ?? "", displayName: null, username: null }), nameCheck.theirs === true, phase.kind === "confirm" || balanceOpen);
  // A lost reply's result is open: it says how the reply settles, so the form's line says nothing behind it.
  const lostOpen = balanceOpen && flow?.step === "lost";
  const lost = !!flow?.unresolved;
  const currentFlow = useRef(flow);
  currentFlow.current = flow;
  const settleLost = useCallback(async () => {
    const r = await flow?.recheck();
    if (r && flow === currentFlow.current) setLostFound(resolveText(r));
  }, [flow]);
  // Settled once lost, and again when the engine's lock on the contact goes: a Shielded payout's
  // lost reply waits on that lock.
  useEffect(() => {
    if (lost && !lockHeld) void settleLost();
  }, [lost, lockHeld, settleLost]);
  const lostHeld = !lockHeld && lost;
  const held = lockHeld || lostHeld;
  // A picked contact's details, read for the first time: the form stays, as for a username (`card`), and Review waits.
  const contactReading = banner?.kind === "loading" && !reread;
  const formGone = (card && !sheets.held) || (held && !contactReading);
  const reading = contactReading || (userChecking && !card);
  const wasReading = useRef(false);
  // An amount typed before an answer that takes the form away goes with it; the form starts at the amount again.
  useLayoutEffect(() => {
    const cutOff = wasReading.current && formGone;
    wasReading.current = reading;
    if (!cutOff) return;
    const typed = amountOrigin.current === "user" && amountEdits.current !== editsBefore.current;
    amountCaret.current = null;
    focusAmountFirst.current = true;
    // Read again by itself, it is waited for where the answer stands: the form doesn't come and go.
    setReread(true);
    if (!typed) return;
    amountOrigin.current = "none";
    setFromMax(false);
    rawAmount.fiat.clear(true);
  });
  const shownFound = resolvedLock ?? lostFound;
  const lostSource = flow?.unresolved?.source === "shielded" ? "shielded" : "platform";
  const shownBanner: Banner | null = lostHeld
    ? { kind: "paymentLock", text: t(lostSource === "shielded" ? "pay.contact.banner.paymentLockShielded" : "pay.contact.banner.paymentLockPlatform"), txid: "", source: lostSource }
    : banner;
  const recheck = () => {
    setLostFound(null);
    void settleLost();
    void detail.refetch();
  };

  const recipient: ContactRecipient | ReturnType<typeof recipientOf> | null = !amount.settled || typeof duffs !== "number" || duffs <= 0
    ? null
    : contact !== null && identity !== null
      ? { identity, contact, amount: duffs, subtractFee, note: note.trim() || null }
      : targetWalletId !== null
        ? (targetAddress !== null ? recipientOf({ address: targetAddress, amount: duffs, subtractFee, label: "", message: note }) : null)
        : address?.route === "core" ? recipientOf({ address: address.address, amount: duffs, subtractFee, label: linkLabel === "" ? label : "", message }) : null;
  const summed = typeof duffs === "number" && more.every((r) => r.amount !== null)
    ? [{ address: contact === null && address?.route === "core" ? address.address : null, amount: duffs, subtractFee }, ...more.map((r) => ({ address: r.recipient?.address ?? null, amount: r.amount!, subtractFee: r.subtractFee }))]
    : [];
  const rowsSettled = more.every((r) => r.settled);
  const moreRecipients = more.every((r) => r.recipient !== null) ? more.map((r) => r.recipient!) : null;
  const spends = shared ? DEFAULT_ADVANCED : advanced;
  const missing: PayForm = nobody || walletError || addrError ? (amount.fiat.value.trim() === "" ? "address" : "recipient") : entered === null ? "contact" : "address";
  const spec = draftSpec(recipient, knownPayee, spends, multi ? (rowsSettled ? moreRecipients : null) : []);
  const platformSubmitting = useModel(sendFor(b, walletId)).running;
  const hold = locked || held || (shared && moveHolds) || platformSubmitting || sheets.held || balancePays || shieldedActive || scanner.busy || moveFirst || routed || routeConfirm !== null || pickedWhy !== null || choiceUnread || (shared && (shieldedPays === undefined || funds.left === undefined || !jointRead));
  const { estimate, general: refused, notice: estimateNotice, fieldError: refusedField, fieldLine: refusedLine, ready: estimated, offer } = useEstimate(
    walletId, sendDraft, spec, spends, hold, shown, shared ? `${revision}:${fundsChoice}:${joined}:${shieldedHolds}:${funds.comes}` : revision,
  );
  // What stands in the way of the Dash wallet's own coins is their estimate's to say (`AbandonedAsk`).
  const ownOf = !hold && estimate.data && !(estimate.data as FundedEstimate).fundedBy ? JSON.stringify(estimate.data.earlier) : null;
  useEffect(() => setOwnEarlier(ownOf), [ownOf]);
  const ownRead = ownOf === ownEarlier;
  // An amount no balance pays: how much can go now and where the rest is, not what one of them holds.
  const asked = spec ? [spec.recipient, ...spec.more].reduce((sum, r) => sum + r.amount, 0) : (entered ?? 0);
  const tooMuch = !hold && estimate.isError && paymentShortfall(estimate.error, asked) !== null;
  // More than the Dash wallet holds, where it only pays because Shielded hasn't answered: Shielded may hold it.
  const shortUnread = shieldedUnread && choice === "core" && explicit === null && plainCoins && !onlyOne && tooMuch;
  // More than the Dash wallet can pay while part of it is held: how much can go now and where the rest is, there too.
  const dashShort = choice === "core" && advanced.coins === "any" && tooMuch ? heldShort(refused, { asked, most: dashOwn, parts: coreGapParts }, money) ?? undefined : undefined;
  const leftToWallet = shortUnread ? null : shared && choice === "auto" && tooMuch ? (
    // Refused for something else than what it holds, Shielded says so where it would have paid.
    (directRefusal !== null && !forItsBalance(directRefusal)
      ? (way === "contact" ? fromErrorText(directRefusal, String(BigInt(asked) * 1000n), routeWords.credits, null, routeWords) : routeErrorText(directRefusal, "start", routeWords, "shielded")) : null)
    ?? (anotherRoute && asked <= (shieldedHolds ?? 0) + (dashOwn ?? 0) ? t("pay.route.refused.open") : null)
    ?? (funds.any === undefined ? null : pendingShortfall(asked, funds.any, pendingCore, money) ?? mostText(money(funds.any), elsewhere))
  ) : dashShort;
  const general = pickedWhy ?? (leftToWallet === undefined ? refused : leftToWallet);
  const fieldError: typeof refusedField = (f, index = 0) => (leftToWallet !== undefined && f === "amount" ? (index === 0 && leftToWallet !== null ? t("pay.amountLine.moreThanCanSend") : null) : refusedField(f, index));
  const fieldLine: typeof refusedLine = (index = 0) => (leftToWallet === undefined ? refusedLine(index) : leftToWallet !== null && index === 0 ? { line: t("pay.amountLine.moreThanCanSend"), hint: leftToWallet } : null);
  const ready = estimated && !amount.fiat.error;
  const notice = sheets.notice ?? estimateNotice;
  const specKey = spec && JSON.stringify([revision, spec]);
  const tryAgain = () => {
    const again = sheets.notice !== null;
    sheets.dismissNotice();
    if (!specKey || hold) return;
    if (again) setReopen({ spec: specKey, at: Date.now() });
    void estimate.refetch();
  };
  // A payment that changed before it was signed: its review opens again once a new estimate is in.
  const reviewAgain = () => {
    if (!specKey || hold) return;
    setReopen({ spec: specKey, at: Date.now(), from: openedBy.current });
    void estimate.refetch();
  };
  // What Max filled for: everything its fill depends on (the source, how the payment is built, the balance and
  // the plain coins' cap then, Subtract fee, which Max turns on, and the other recipients). Max reads as on only
  // while these are unchanged, so it is on only while the field holds the current maximum; the amount it filled
  // is never changed when they are.
  const others = multi ? more.map((r) => [r.id, r.amount, r.recipient !== null, r.subtractFee]) : [];
  const maxFor = (fee: boolean) => JSON.stringify([choice === "auto" ? [choice, funds.any ?? null] : source, advanced, available, dashOwn ?? null, fee, others]);
  const maxFilledFor = useRef<string | null>(null);
  /** The balance Max was of. */
  const maxChoice = useRef<SendChoice>("auto");
  const maxOn = (shared && shielded.max.on) || (amountOrigin.current === "coreMax" && maxFilledFor.current === maxFor(subtractFee));
  const othersTotal = multi ? more.reduce((n, r) => n + (r.amount ?? 0), 0) : 0;
  const ownMax = useMax(
    walletId,
    spends,
    shown,
    (text) => {
      maxFilledFor.current = maxFor(true);
      maxChoice.current = dashSide;
      setAmountFrom("coreMax", text);
      setSubtractFee(true);
    },
    othersTotal,
    multi && !rowsSettled,
    revision,
    () => addressNow.current?.route !== "platform" && ["core", "mixed", "auto"].includes(choiceNow.current),
    (most) => plainOffer(most, advanced.coins, core?.core, coinjoin?.state) ?? most,
    choice,
  );
  // Max of the wallet's own choice, or of Shielded: the most that one balance, or both together, can send.
  const [maxRefusal, setMaxRefusal] = useState<{ of: string; cause: unknown } | { of: string; other: boolean } | { of: string; waits: "start" | "unread" | "back" | "move" } | null>(null);
  const maxOf = JSON.stringify([choice, revision, amount.text, funds.available, back, coming?.start, moveOpen, routeCoins]);
  // All of what Shielded holds is not there yet.
  const maxWaits = (choice !== "auto" && choice !== "shielded") || !(shared || toShielded) ? null : coming?.start || (moveOpen ? "move" : back > 0 ? comesWait(shieldedRoute) : null);
  const maxWaitsOf = JSON.stringify([choice, revision, amount.text, maxWaits]);
  const maxProblem = maxRefusal === null || maxRefusal.of !== ("waits" in maxRefusal ? maxWaitsOf : maxOf) ? null : "waits" in maxRefusal ? (maxRefusal.waits === "move" ? shielded.why : shieldedWaitWords(maxRefusal.waits)) : "cause" in maxRefusal
    ? routeErrorText(maxRefusal.cause, "start", { ...routeWords, needed: balanceMask }, "core", coinsChosen)
    : t(maxRefusal.other ? "pay.error.exceedsBalance" : "common.noSpendable");
  useEarlierStep(walletId, { recipient: address?.address ?? null, duffs: dashOwn ?? null, coins: routeCoins }, maxProblem !== null && maxRefusal && "cause" in maxRefusal ? maxRefusal.cause : null, (now, ended) => setMaxRefusal((was) => (ended ? null : was && { of: was.of, cause: now })));
  const fillMax = (most: number) => {
    if (most <= othersTotal) return setMaxRefusal({ of: maxOf, other: othersTotal > 0 });
    maxFilledFor.current = maxFor(false);
    maxChoice.current = choice;
    setAmountFrom("coreMax", fieldAmount(shown, most - othersTotal));
    setSubtractFee(false);
  };
  // Max of the Dash wallet or Mixed alone, taken before a username was found, goes as the form waits for Shielded.
  useLayoutEffect(() => {
    if (!first || published === undefined || !coming?.start || choice !== "auto" || sheets.held || amountOrigin.current !== "coreMax" || maxChoice.current === "auto") return;
    setAmountFrom("none", "");
    setSubtractFee(subtractFeeByDefault());
  });
  const maxByShielded = fundsChoice === "shielded" || funds.maxFrom === "shielded";
  // The way that pays quotes its own Max, to the duff; left to the wallet with nobody to pay yet, the room for a fee stays.
  const maxQuoted = maxByShielded && way !== null && (choice === "shielded" || contact !== null || address !== null);
  // Any balance and the Dash wallet leave out what is in Mixed: with nothing else to send, Max says that it is there, as
  // long as it can be picked.
  const mixedRow = rows.find((r) => r.source === "mixed");
  // Nothing to send is said only while there is nothing: Shielded can answer after Max was refused, or meanwhile.
  const hasNone = (funds.available ?? 0) === 0;
  const ownRefusal = choice === "auto" && ownMax.nothing && !hasNone ? null : ownMax;
  const inMixed = !compact && (choice === "auto" || choice === "core") && advanced.coins === "any" && hasNone && mixedRow?.reason === null && (mixedRow.duffs ?? 0) > 0
    && (ownRefusal?.nothing || (maxRefusal?.of === maxOf && "other" in maxRefusal && !maxRefusal.other))
    ? t("pay.funds.inMixed", { mixed: sourceLabel("mixed"), from: t("pay.contact.from.title") }) : null;
  const sharedMax: typeof ownMax & { busy?: boolean; why?: string | null } = {
    run: async () => {
      setMaxRefusal(null);
      ownMax.clearError();
      if (maxWaits !== null) return setMaxRefusal({ of: maxWaitsOf, waits: maxWaits });
      if (maxQuoted) return shielded.max.run();
      if (funds.available === undefined) return;
      if (!maxByShielded && funds.available === funds.own) return ownMax.run();
      fillMax(funds.available);
    },
    error: shielded.maxError ?? inMixed ?? maxProblem ?? ownRefusal?.error ?? null,
    line: shielded.maxError ? { line: t("pay.amountLine.maxRefused"), hint: shielded.maxError } : ownRefusal?.line ?? null,
    clearError: () => {
      setMaxRefusal(null);
      ownMax.clearError();
    },
    disabled: maxWaits === null && (ownMax.disabled || (maxQuoted ? shielded.max.disabled : funds.available === undefined)),
    nothing: ownMax.nothing,
    busy: shielded.max.busy,
    why: maxQuoted ? shielded.max.why : null,
  };
  const max = shared ? sharedMax : inMixed !== null ? { ...ownMax, error: inMixed } : ownMax;
  // Max to a Shielded address: of the Dash wallet, or the coins chosen from it, where that is picked. Left to the wallet,
  // of the balance that holds more, as one of them pays.
  const [shieldMaxing, setShieldMaxing] = useState(false);
  const shieldMaxFor = JSON.stringify([choice, address?.address, amount.text, memo.trim(), routeCoins]);
  const shieldMaxNow = useRef(shieldMaxFor);
  shieldMaxNow.current = shieldMaxFor;
  const dashPicked = choice === "core" && routeSource === "core";
  const shieldedSends = shieldedMostShort(shieldedMost.data, true) ?? shieldedHolds ?? 0;
  const ofDash = dashPicked || (dashToShielded && !mayStillPay && dashOwn !== undefined && dashOwn > shieldedSends);
  const toShieldedMax = toShielded && maxWaits !== null ? { run: () => setMaxRefusal({ of: maxWaitsOf, waits: maxWaits }), disabled: false, busy: false, error: maxProblem } : ofDash ? {
    run: () => {
      if (dashOwn === undefined) return;
      if (dashOwn === 0) return setMaxRefusal({ of: maxOf, other: false });
      setShieldMaxing(true);
      setMaxRefusal(null);
      void shieldPaymentMax(b, walletId, address!.address, dashOwn, routeCoins).then(
        (most) => {
          if (shieldMaxNow.current === shieldMaxFor) setAmountFrom("user", fieldAmount(shown, most), true);
        },
        (e: unknown) => {
          if (shieldMaxNow.current === shieldMaxFor) setMaxRefusal({ of: maxOf, cause: e });
        },
      ).finally(() => setShieldMaxing(false));
    },
    disabled: shieldMaxing || rescanHeld || dashOwn === undefined || (dashPicked && routeRowWhy !== null),
    busy: shieldMaxing,
    why: dashPicked ? routeRowWhy ?? (coinsChosen && availableRead.failed ? t("pay.route.coinsUnusable") : null) : null,
    error: maxProblem,
  } : toShielded && !shieldedActive ? { ...shielded.max, error: shielded.maxError } : null;
  // Coins, a fee rate or a change address chosen under Advanced are the Dash wallet's: it pays then.
  const changeAdvanced = (next: Advanced, settled = false) => {
    changes();
    if (shared && choice === "shielded" && !isPlain(next)) setExplicitSource({ key: pickKey, source: "core", for: null });
    setAdvanced(next);
    // A rate typed for one person is read a moment later, when another may be entered already: it stays the first one's.
    if (!settled) setAdvancedFor({ who: whom ?? "next" });
    if (next.coins !== advanced.coins) setFormMixed(false);
  };
  /** An unsigned transaction is made of the Dash wallet's coins, whichever balance would pay. */
  const createUnsigned = () => {
    if (!shared) return review("psbt");
    if (!specKey) return;
    selectSource("core", false);
    setReopen({ spec: specKey, at: Date.now(), from: "psbt" });
  };
  // A phone's amount row says a refusal of the amount in one line; its hint goes under Options. From a balance
  // (Shielded, Platform, a route) the same short lines; a refused Shielded Max says so, and why under Options.
  const balanceMaxError = (toShieldedMax ? toShieldedMax.error : shieldedActive ? shielded.maxError : null) ?? null;
  const amountLine = !shown.phone
    ? null
    : coreForm
      ? amountLineOf(shown, amount, fieldLine(), max)
      : amountLineOf(shown, amount, null, { error: balanceMaxError, line: balanceMaxError ? { line: t("pay.amountLine.maxRefused"), hint: balanceMaxError } : null });
  // The question is above Review: the button waits for its answer too.
  const unsignedWhy = (returning && !returning.looked ? t("pay.earlier.checking") : earlierWords(earlier, who, shown.withUnit, balanceMask)) ?? reviewBlockedReason(shared ? !!spec && !locked && !sheets.held && openToThem === null && !choiceUnread : ready, [addrError, inputProblem, fieldError("address"), amount.fiat.error, amount.error, fieldError("amount"), max.error, general, asksBalance && entered !== null ? t("pay.shieldedMissing.alone") : null], !!spec, missing);
  const [duplicateAsk, setDuplicateAsk] = useState<"review" | "psbt" | null>(null);
  const hasDuplicateAddress = (): boolean => {
    if (!spec || !multi || more.length === 0) return false;
    const addrs = [!isContact(spec.recipient) ? spec.recipient.address : null, ...spec.more.map((r) => r.address)].filter(Boolean);
    return new Set(addrs).size !== addrs.length;
  };
  // Who the payment under review pays, for the sent state.
  const paidTo = useRef<string | null>(null);
  useEffect(() => {
    if (contact !== null && phase.kind === "confirm") paidTo.current = reviewed.payee.name;
  }, [contact, phase.kind, reviewed.payee.name]);
  // A username lost since the payment went is on its result no more.
  const paidName = contact !== null && !reviewed.named && paidTo.current === reviewed.other?.name ? reviewed.payee.name : paidTo.current;
  // Leaving a payment shown as sent: one to a username who is no contact yet offers the request first.
  const finished = (paid: FoundHit | null) => {
    if (paid && owner.kind === "identity" && paid.relation === "stranger") setContactOffer(paid);
    else leaveFinishedFlow();
  };
  const doReview = (from: "review" | "psbt") => {
    if (!ready || !estimate.data || !spec) return;
    openedBy.current = from;
    const walletReviewed = targetWallet !== null && !isContact(spec.recipient)
      ? { wallet: targetWallet, address: spec.recipient.address, fromName: currentWalletName, note: spec.recipient.message ?? "" }
      : null;
    reviewedWalletNow.current = walletReviewed;
    setReviewedWallet(walletReviewed);
    reviewedUser.current = tip ? found : null;
    setReviewedTip(pickedTip);
    setReviewedLinkLabel(linkLabel.trim());
    // An address payment is named by its address: a label may be a link's own text.
    paidTo.current = isContact(spec.recipient)
      ? null // Named as the review does, below.
      : walletReviewed !== null
        ? walletReviewed.wallet.name
        : tip ? tipName(tip)
        : spec.more.length > 0 ? t("pay.result.toMany", { count: spec.more.length + 1 }) : middleTruncate(spec.recipient.address, 8);
    nameCheck.recheck();
    sheets.dismissNotice();
    // With its fee taken out of an amount another balance helps to pay, what is signed is the payment less it.
    const paid = (estimate.data as FundedEstimate).reviewed ?? spec;
    sheets.review(confirmedOf(paid.recipient, estimate.data, paid.change, paid.more), { ...paid, acceptEarlier, spared: ownRead ? earlier.spared : [] }, contact === null && (from === "psbt" || unsignedOnly));
  };
  const review = (from: "review" | "psbt") => {
    if (hasDuplicateAddress()) {
      setDuplicateAsk(from);
      return;
    }
    goReview(from);
  };
  /** What an earlier payment to them asks comes first, whatever opened the review. */
  const goReview = (from: "review" | "psbt") => {
    if (earlier.quiet) return setReturning({ of: typedKey, looked: true, by: from });
    if (!earlier.holds) afterWarning(() => doReview(from));
  };
  // A payment the phone's scanner read with an amount: its review opens once it is ready. An edit,
  // a refusal, or a form that pays some other way (a balance, Platform) leaves the form as it is.
  const [scanReview, setScanReview] = useState(() => ui.get().payReview);
  const [scannedSwap] = useState(() => (scanReview && prefill ? detectExternalCrypto(prefill.address) : null));
  const [askingSwap, setAskingSwap] = useState(false);
  useEffect(() => {
    if (!scanReview || askingSwap) return;
    // A swap's coins, prices and quote are read from the network.
    const id = setTimeout(() => setScanReview(false), scannedSwap ? 30_000 : 10_000);
    return () => clearTimeout(id);
  }, [scanReview, askingSwap, scannedSwap]);
  useEffect(() => {
    if (!scanReview) return;
    if (ui.get().payReview) ui.set({ payReview: false });
    if (scannedSwap) return;
    // A name the link claims for the payee is said only on the form: that form is shown, not skipped.
    if (amountOrigin.current !== "link" || linkUsername !== null || estimate.isError || general !== null || amount.fiat.error || (amount.settled && amount.error)) setScanReview(false);
    else if (phase.kind !== "editing" || started === null || watchOnly === undefined || earlier.looking || !ownRead) return;
    else if (ready && estimate.data && spec && !hold) {
      setScanReview(false);
      review("review");
    } else if (shared && payer === "direct" && footer.ready) {
      setScanReview(false);
      form.current?.requestSubmit();
    }
  });
  useEffect(() => {
    if (!reopen) return;
    if (reopen.spec !== specKey || estimate.isError || hold) setReopen(null);
    else if (ready && !earlier.looking && ownRead && estimate.dataUpdatedAt >= reopen.at) {
      setReopen(null);
      review(reopen.from ?? "review");
    }
  });

  const dexCatalog = useDexAssets(walletId, external !== null && network.kind === "mainnet");
  const externalRawAvailable = useAvailable(walletId, DEFAULT_ADVANCED, sheets.held || external === null);
  const externalChoice = useMemo(() => {
    if (!external) return null;
    if (external.isEvm) {
      return EVM_CHOICES.find((c) => c.assetId === externalAssetId) ?? {
        assetId: external.assetId,
        symbol: external.symbol,
        chain: external.chain,
        chainName: external.chainName,
        label: `${external.symbol} (${external.chainName})`,
      };
    }
    return {
      assetId: external.assetId,
      symbol: external.symbol,
      chain: external.chain,
      chainName: external.chainName,
      label: `${external.symbol} (${external.chainName})`,
    };
  }, [external, externalAssetId]);
  const externalCatalogAsset = useMemo(
    () => (externalChoice ? resolveCatalogAsset(dexCatalog.data?.assets ?? [], externalChoice.assetId, externalChoice) : null),
    [dexCatalog.data?.assets, externalChoice],
  );
  const externalOwn = plainOffer(externalRawAvailable, DEFAULT_ADVANCED.coins, core?.core, coinjoin?.state);
  const externalMaxBudget = coinjoin && coinjoin.state !== "idle" ? core?.core ?? null : null;
  // While CoinJoin runs, a swap is held to what it leaves of the Dash wallet: the two balances never pay together then.
  const [externalOwnPick, setExternalFunds] = useState<FundsChoice | null>(null);
  // Picked before the address was read, the balance stays picked as it turns out to be another chain's.
  const externalPick: FundsChoice = externalOwnPick ?? (explicitSource?.before && explicitSource.source !== "platform" ? explicitSource.source : "auto");
  const externalFunds = usePayFunds(walletId, externalPick, externalOwn ?? undefined, external !== null && network.kind === "mainnet" && !watchOnly && !trezor, externalMaxBudget === null);
  const externalAvailable = externalFunds.available;
  // Another coin's address reads prices from the swap services: Continue asks for them first, and until
  // then its prices are still to come.
  const swapAgreed = useServiceAgreed("swap");
  const asksForSwap = external !== null && network.kind === "mainnet" && !trezor && !watchOnly && !swapAgreed;
  const externalAmount = useExternalPayAmount({
    walletId,
    externalKey: external ? `${external.address}:${external.externalAmount ?? ""}` : null,
    initialExternalAmount: external?.externalAmount ?? null,
    carryDashText: amount.text.trim(),
    carryMax: fromMax,
    shown,
    catalog: dexCatalog.data,
    catalogPending: dexCatalog.isLoading || asksForSwap,
    asset: externalCatalogAsset,
    assetId: externalChoice?.assetId ?? "",
    assetSymbol: externalChoice?.symbol ?? "",
    isMainnet: network.kind === "mainnet",
    discreet,
    available: externalAvailable,
    maxBudget: externalMaxBudget,
    choice: externalFunds.choice,
    maxFrom: externalFunds.joined ? externalFunds.maxFrom : externalFunds.choice,
    waits: !!externalFunds.waiting && externalFunds.choice !== "core",
    address: external?.address ?? null,
    pending: pendingCore,
    held: externalFunds.choice === "shielded" ? 0 : (heldCore ?? 0),
  });
  const externalHold = !external ? null
    : network.kind !== "mainnet" ? t("pay.external.mainnetOnly")
    : trezor ? t("pay.confirm.trezor.swap")
    : watchOnly ? t("pay.external.watchOnly")
    : externalAmount.waitingForPrice ? externalAmount.unit === "asset" ? t("dex.sell.quoting") : t("pay.external.loadingPrice", { unit: externalAmount.activeUnitLabel })
    : null;
  const externalOver = externalAmount.duffs !== null && externalFunds.short(externalAmount.duffs);
  const externalRefusal = externalOver ? fundsRefusal(externalFunds, externalAmount.duffs!, pendingCore, money) : null;
  const externalBlocked = !external ? null
    : externalHold ?? externalAmount.shownError ?? externalAmount.maxError
    ?? (externalAmount.duffs === null || externalAmount.duffs <= 0
      ? t("pay.external.enterAmount", { unit: externalAmount.activeUnitLabel })
      : externalRefusal ? externalRefusal.text ?? t("pay.external.exceedsBalance") : null);
  // A phone's amount row says a refusal of the amount, and an empty one needs no words, as for any other payment:
  // its footer says only the rest (a wallet that cannot swap, a price or a quote not there).
  // Nor is what waits for Shielded a refusal of the amount.
  const externalWaits = externalRefusal?.why === "syncing";
  // What it says under the card, where the window has its Available line: how much can go now and where the rest is.
  const externalShort = externalRefusal?.why === "short" && externalFunds.choice !== "shielded"
    ? heldShort(t("pay.error.exceedsBalance"), { asked: externalAmount.duffs!, most: externalFunds.available, parts: coreGapParts }, money) : null;
  const externalHint = externalRefusal?.text ?? externalShort;
  const externalLine = externalAmount.line
    ?? (externalRefusal === null || externalWaits ? null
      : externalRefusal.why === "confirming" ? pendingLine(pendingCore, money)
      : { line: t("pay.amountLine.moreThanCanSend"), ...(externalHint !== null && { hint: externalHint }) });
  const phoneForm = compact && shown.phone;
  const externalQuiet = phoneForm && externalHold === null && !externalWaits && (externalLine !== null || externalAmount.shownError === null);
  const externalHeld = (duffs: number) => (discreet ? null : shown.briefWithUnit(duffs));
  const externalRow: FromRow = {
    ...rows[0],
    ...(advanced.coins !== DEFAULT_ADVANCED.coins && {
      balance: externalOwn == null ? null : externalHeld(externalOwn),
      detail: undefined,
    }),
  };
  const externalReason = asksForSwap ? null : externalBlocked;
  const continueInDex = () => {
    if (!external || !externalChoice || externalBlocked !== null || externalAmount.duffs === null || externalAmount.duffs <= 0) return;
    navigate("swap", {
      dexPrefill: {
        direction: "sell",
        assetId: externalChoice.assetId,
        chain: externalChoice.chain,
        symbol: externalChoice.symbol,
        address: external.address,
        dashDuffs: externalAmount.duffs,
        max: externalAmount.max,
        fromMax: externalAmount.fromMax,
        maxBudget: externalMaxBudget,
        funds: externalFunds.choice,
        externalAmount: externalAmount.unit === "asset" ? externalAmount.normalizedAssetAmount : null,
      },
    });
    // The payment is Swap's now: Send, kept, must not offer it again.
    clearAll();
  };
  // The same for another coin's code: on to the swap's review, with the amount the code asks for. The swap services
  // are asked about first, as Continue does.
  useEffect(() => {
    if (!scanReview || !scannedSwap || askingSwap) return;
    if (external === null ? entry.text !== prefill?.address
      : external.address !== scannedSwap.address || externalAssetId !== scannedSwap.assetId || externalAmount.unit !== "asset" || externalAmount.value !== scannedSwap.externalAmount) setScanReview(false);
    else if (external === null || watchOnly === undefined || locked || scanner.busy) return;
    else if (asksForSwap) setAskingSwap(true);
    else if (externalAmount.waitingForPrice || externalFunds.available === undefined || externalFunds.limits === undefined) return;
    else {
      setScanReview(false);
      continueInDex();
    }
  });

  // What the phone's Options row holds, on its second line: only what was chosen; nothing chosen, no line.
  const optionsNote = [
    subtractFee && (shared || !balancePays) ? t("pay.options.feeFromAmount") : null,
    // The note itself, not the word for it (B-90).
    (simpleNote ? note.trim() : message.trim()) || null,
    more.length > 0 ? t("pay.options.recipients", { count: more.length }) : null,
    advanced.coins === "selected" || advanced.fee.kind === "custom" || advanced.changeAddress !== null ? t("pay.options.advanced") : null,
  ].filter(Boolean).join(" · ") || undefined;

  // What pays, or whether it can, is only known once Shielded answers. So is whether an earlier payment to a Shielded
  // address is open, whichever balance pays it.
  const leftToAny = choice === "auto" && external === null && !platform && !accepts && !moveFirst;
  // What the estimate waits for stays said while it asks again.
  const told = useRef<ShieldedComes["wait"] | null>(null);
  if (estimate.error instanceof ShieldedComes) told.current = estimate.error.wait;
  else if (!estimate.isFetching) told.current = null;
  // Picked by hand, Shielded is waited for only as long as what is still to come to it may pay.
  const pickedComes = choice === "shielded" && (shared || toShielded) && comesFor && (pastHolds || (toShielded && shieldedShort));
  const awaited: ShieldedComes["wait"] | null = !leftToAny ? (pickedComes ? comesWait(shieldedRoute) : choice === "shielded" && shared ? told.current : null)
    : coming?.start ? (shieldedMissing ? "unread" : coming.start)
    : shared && moveHolds ? null
    : mayComeBack || (shared && comesFor && payer !== "direct" && funds.from(entered!) !== "shielded") ? comesWait(shieldedRoute)
    : shared ? told.current : null;
  const longWait = useLongWait(awaited === "back");
  // To a username it is waited for on every wallet, also where it is soon done: how to pay without it is said only then.
  const nameWaits = awaited === "start" && privately;
  const nameWaitsLong = useLongWait(nameWaits, CHECK_LIMIT_MS);
  const waitsForShielded = awaited !== null || (shared && moveHolds) || (shieldedUnread && external === null && !platform && !accepts && !moveFirst && (choice === "shielded" || choice === "auto" || shortUnread || address?.route === "shielded"));
  const footer = waitsForShielded || asksBalance ? { problem: null, fee: null, total: null, ready: false, incomplete: nobody || entered === null } : routed ? {
    problem: routeProblem,
    fee: quote && routeTotal !== null ? routeTotal - quote.amountDuffs : null,
    total: routeTotal,
    ready: !!quote && !routeQuote.isFetching,
    incomplete: routeDuffs === null && pickedWhy === null && !(routeSource === "shielded" && shielded.maxPending),
  } : shieldedActive ? shielded : balancePays ? { ...balance, total: null } : {
    problem: general,
    fee: estimate.data && spec ? estimate.data.fee : null,
    total: estimate.data && spec ? confirmedOf(spec.recipient, estimate.data, spec.change, spec.more).total : null,
    ready,
    incomplete: !spec,
  };
  // What the user entered and picked, whichever balance the form pays it from by itself: Mixed, too, can be its own pick.
  const typedKey = JSON.stringify([walletId, address?.address ?? contact, who?.identity, explicit, amount.text, memo, explicit === null && byMixed ? { ...advanced, coins: "any" } : advanced, subtractFee, more.map((r) => [r.recipient?.address, r.amount, r.subtractFee])]);
  // The same payment worked out again, as the wallet has news: Review stays on, and waits for it if pressed.
  const steady = useSteady(footer, typedKey, !waitsForShielded && !asksBalance && !locked && !held && !sheets.held && !balanceOpen && !shieldedFlow.running && routeConfirm === null);
  // A refresh that takes long holds back the balance and its quote alike.
  const checksLong = useLongWait(
    !waitsForShielded && !asksBalance && (shared || toShielded) && (choice === "auto" || choice === "shielded") && shieldedStatusRead.isFetching && !footer.ready && footer.problem === null && !footer.incomplete, CHECK_LIMIT_MS,
  );
  // From's tiles: the wallet's own choice first, saying what pays, where Shielded can.
  const paying: PaidFrom | null = shared
    ? payer === "direct" ? (steady.ready ? "shielded" : null) : !ready || !estimate.data ? null : !(estimate.data as FundedEstimate).fundedBy ? "core" : (estimate.data as FundedEstimate).fundedBy!.alone ? "shielded" : "both"
    : toShielded && steady.ready ? (shieldedActive ? "shielded" : "core") : null;
  const anyDuffs = platform ? rows.find((r) => r.source === "platform")?.duffs : accepts ? dashOwn : shieldedTo ? Math.max(shieldedHolds ?? 0, dashOwn ?? 0) : funds.any;
  // Listed for its place alone, it is off: the wallet has nothing to choose from until Shielded can pay.
  const anyOff = choice !== "auto" && (!shieldedPays || accepts);
  // After a pass that failed nothing syncs until the next one.
  const passFailed = shieldedRoute !== null && !shieldedRoute.ready && shieldedRoute.lastPassFailed && !shieldedRoute.syncing;
  const anyReason = !anyOff ? null
    : accepts ? t("pay.contact.from.acceptsToo")
    : shieldedMissing || passFailed ? t("pay.shieldedMissing.alone")
    : shieldedToCome ? null
    : !shieldedRoute?.ready || spendsOff ? t("dashpay.topUp.source.shieldedAbsent")
    : pools.shieldedHold ? t(compact ? "pay.contact.from.shieldedHeldShort" : "pay.contact.from.shieldedHeld") : t("dashpay.topUp.source.shieldedEmpty");
  // A window says why on the row's tooltip; a phone, which has none, in the figure's place.
  const anySays = !anyOff ? null : anyReason === null ? t("shell.sync.items.syncing") : compact ? anyReason : null;
  const anyRow: FromRow<SendChoice> = {
    source: "auto", label: t("pay.funds.any"), balance: anySays !== null || discreet || anyDuffs === undefined ? null : shown.briefWithUnit(anyDuffs), duffs: anyDuffs, reason: compact ? null : anyReason,
    ...(anyOff && { off: true }), ...(anySays !== null && { waits: anySays }),
    ...(compact ? payerNames(paying) : paidByText(paying)), ...(leftToWallet && coinjoinPart && { freeable: coinjoinPart }),
  };
  const sendRows: FromRow<SendChoice>[] = choice === "auto" || (shieldedPays && !accepts) || (usesShielded && anyPlace.current) ? [anyRow, ...rows] : rows;
  // A balance picked is never switched from: too small, it says so, with the way back to the wallet's choice beside it.
  const pickedRow = rows.find((r) => r.source === choice);
  const offersAny = choice !== "auto" && !onlyOne && shieldedPays === true && entered !== null
    && (tooMuch || (shared && pastHolds) || pickedRow?.duffs === 0 || (!!pickedRow && pickedRow.reason !== null) || [routeQuote.error, shielded.refused, balance.refused].some((e) => mostOf(e, entered) !== null));
  const formSays = JSON.stringify([address?.address ?? contact, who?.identity, source, choice, amount.text, memo, coinsChosen && advanced.selected]);
  const lookingAgain = returning !== null && !returning.looked;
  // On a phone what an earlier payment asks makes the pinned footer taller: the amount being typed stays above it.
  // Platform's own form pins none.
  const asksAbove = compact && ((earlier.holds && !earlier.quiet) || asksBalance) && !platformPay;
  useEffect(() => {
    const foot = reviewButton.current?.closest(".pay-footer");
    const page = amountSlot?.closest("main");
    if (!asksAbove || !foot || !page || !amountSlot) return;
    let frame = 0;
    const clear = () => {
      const room = amountSlot.getBoundingClientRect().bottom + FOOT_FADE - foot.getBoundingClientRect().top;
      if (room > 0 && amountSlot.contains(document.activeElement)) page.scrollTop += room;
    };
    // WebKit moves the pinned footer a frame after what made it move.
    const sizes = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(clear);
    });
    for (const el of [foot, amountSlot, page]) sizes.observe(el);
    return () => {
      sizes.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [asksAbove, amountSlot]);
  const earlierNotice = (ready: boolean) => <EarlierNotice key={who?.identity ?? earlier.to} earlier={lookingAgain ? { ...earlier, looking: true, quiet: false, holds: true } : earlier} walletId={walletId} network={network} who={who} amount={earlierAmount} mask={balanceMask} next={reviewButton} ready={ready} focus={returning !== null} />;
  const earlierHeldBy = (earlier.holds && !earlier.quiet) || lookingAgain ? EARLIER_TEXT : undefined;
  // One thing at a time: what an earlier payment asks comes first.
  const balanceNotice = asksBalance && earlierHeldBy === undefined && (
    <ShieldedMissing name={{ identity: found.identity, username: found.username }} way={!!published?.core && rows.find((r) => r.source === "core")?.duffs !== 0} again={shieldedClosed ? null : { button: bindReadAgain, run: () => { setTriesAgain(true); triedAgain.current = "press"; void shieldedStatusRead.refetch({ cancelRefetch: false }).finally(() => setTriesAgain(false)); }, busy: triesAgain }} />
  );
  // Its button is off while it tries again and gone once it could: the focus stays with it, or goes on to what is next.
  useEffect(() => {
    const by = triedAgain.current;
    if (by === null || triesAgain) return;
    triedAgain.current = null;
    // On a phone or tablet the amount opens a keyboard, over a Review that was just turned on: only a press does that.
    if (by === "itself" && shown.phone) return;
    if (focusIsLost()) (readAgain.current ?? amountField.current)?.focus();
  });
  const form = useRef<HTMLFormElement>(null);
  /** What the user does next ends a press that waits. */
  const changes = () => {
    pressWaited.current = false;
    setReturning((r) => (r?.by ? null : r));
  };
  // Off while it checks, Review makes no click of its own: pressed again, it still waits.
  const changesAt = (e: { target: EventTarget }) => {
    if (!reviewButton.current?.contains(e.target as Node)) changes();
  };
  // Not at the click: drawn again before a balance's own handler, its radio would be set back.
  const changesByKey = (e: { key: string; target: EventTarget }) => {
    if ((e.key === "Enter" || e.key === " ") && (e.target as Element).closest("button")) changesAt(e);
  };
  const backToReview = () => {
    const asked = { of: formSays, looked: false };
    setReturning(asked);
    // The estimate too: it says which of them the payment's own coins leave out.
    void Promise.all([keys.earlierPaymentsOf(walletId), keys.abandonedPaymentsOf(walletId), [...keys.coinsAll(walletId), "estimate"]].map((queryKey) => client.invalidateQueries({ queryKey }))).then(() => setReturning((r) => (r === asked ? { ...asked, looked: true } : r)));
  };
  useEffect(() => {
    if (!returning) return;
    const { by } = returning;
    if (returning.of !== (by ? typedKey : formSays) || (by && locked) || (!platformPay && footer.problem)) return setReturning(null);
    // Its form has a Review of its own, which waits for the look.
    if (platformPay && (!by || earlier.asks)) return returning.looked ? setReturning(null) : undefined;
    if (platformPay) return earlier.looking ? undefined : (setReturning(null), reviewButton.current?.click());
    // What was refused is not what the form pays next, or not once an arrival is read: they review that themselves.
    if (returning.looked && (choosesAnew || (!by && who && earlier.arrived))) return setReturning(null);
    if (!returning.looked || earlier.looking || !ownRead || (!earlier.holds && !footer.ready)) return;
    setReturning(null);
    if (earlier.holds) return;
    if (by === "review" || by === "psbt") return goReview(by);
    if (!by && coreForm && !balancePays && openedBy.current === "psbt") review("psbt");
    else form.current?.requestSubmit();
  }, [returning, ownRead, typedKey, formSays, locked, footer.problem, earlier.looking, earlier.holds, earlier.arrived, footer.ready, choosesAnew, who?.identity, platformPay]); // eslint-disable-line react-hooks/exhaustive-deps
  // A review that opens long after the press would come as a surprise: the form says by then what it waits for.
  useEffect(() => {
    if (!returning?.by) return;
    const over = setTimeout(() => setReturning((r) => (r === returning ? null : r)), PRESS_WAITS_MS);
    return () => clearTimeout(over);
  }, [returning]);
  // Left meanwhile (Send may be kept behind another page): nothing opens there.
  useEffect(() => () => setReturning(null), []);
  // A phone's cards say the network and what arrives; a window says them here. A request's own amount is said in both.
  const externalAsks = external?.externalAmount && (
    <span data-testid="pay-external-uri-amount">{t("pay.external.uriAmountHint", { amount: external.externalAmount, symbol: external.symbol })}</span>
  );
  const externalNote = !externalChoice ? undefined : phoneForm ? externalAsks : <>{t("pay.recipient.kind.external", { chain: externalChoice.chainName })} · {t("pay.external.subtitle", { symbol: externalChoice.symbol })} {externalAsks}</>;
  const phoneLine = external ? (phoneForm ? externalLine : null) : amountLine;
  const amountParts = { mask, shown, amount, inputRef: bindAmountField, line: amountLine, noticeId: "pay-amount-notice" };
  // The amount, then From, whatever the recipient and the balance: neither moves as an address is read or a balance is picked.
  const amountFields = (
    <>
      {external ? (
        <section key="external" className="pay-section pay-amount-main">
          {phoneForm
            ? <ExternalPhoneAmount shown={shown} amount={externalAmount} discreet={discreet} line={externalLine} inputRef={bindAmountField} />
            : <ExternalAmountFields shown={shown} amount={externalAmount} inputRef={bindAmountField} />}
          {rescanHeld && <RescanHoldAction text={(externalAmount.error ?? externalAmount.maxError) === null} />}
        </section>
      ) : (
        <section key="wallet" ref={setAmountSlot} className="pay-section pay-amount-main">
          {platformPay ? null : (
            <SendAmount
              balance={
                shieldedActive
                  ? { ...amountParts, max: toShieldedMax ?? shielded.max, error: toShieldedMax ? toShieldedMax.error : shielded.maxError }
                  : !coreForm || balanceForm
                    ? { ...amountParts, max: toShieldedMax ?? undefined, error: toShieldedMax?.error }
                    : null
              }
              dash={{
                ...amountParts,
                max,
                error: fieldError("amount"),
                available: shared ? funds.available : advanced.coins === "selected" && available === 0 ? undefined : dashOwn,
                pending: choice !== "shielded" && advanced.coins === "any" ? pendingCore : 0,
                held: choice !== "shielded" && advanced.coins === "any" ? (heldCore ?? 0) : 0,
                coins: shared ? "any" : advanced.coins,
                subtractFee,
                onSubtractFee: setSubtractFee,
                dock: address !== null && !scanReview && amount.fiat.value === "",
                maxOn,
              }}
            />
          )}
          {(coreForm || routeSource === "core") && !balanceForm && rescanHeld && <RescanHoldAction text={(fieldError("amount") ?? max.error) === null} />}
        </section>
      )}
    </>
  );

  return (
    <div ref={pageKeep}>
      <NotKept when={sheets.inFlight || shieldedSending || platformSendMayLand(walletId)} />
      <MovedGuard figure={heldCore} words={advanced.coins === "any" ? (coreGapWords ?? "") : null} />
      <form ref={form} className="pay-form pay-panel card-l1" data-testid={contact === null ? "pay-address-form" : "pay-contact-form"} aria-label={t("pay.recipient.form")} onPointerDown={(e) => (setScanReview(false), changesAt(e))} onKeyDown={changesByKey} onInput={changes} onSubmit={(e) => {
        e.preventDefault();
        if (sheets.held || lookingAgain || waitsForShielded || asksBalance) return;
        if ((earlier.quiet ? steady.ready : steady.again && !earlier.holds) && !external && !moveFirst && !platform) return setReturning({ of: typedKey, looked: true, by: "submit" });
        if (external) {
          if (asksForSwap) setAskingSwap(true);
          else continueInDex();
        } else if (moveFirst) {
          return;
        } else if (routed) {
          if (quote && !routeQuote.isFetching && !earlier.holds) afterWarning(() => setRouteConfirm({ quote, wallet: targetWallet ?? undefined, tip, acceptEarlier }));
        } else if (shieldedActive) {
          if (shielded.ready && !earlier.holds) afterWarning(() => shielded.review(acceptEarlier));
        } else if (balancePays) {
          if (!held && balance.ready && !earlier.holds) {
            afterWarning(() => {
              nameCheck.recheck();
              balance.review(acceptEarlier);
            });
          }
        } else if (!platform) review("review");
      }}>
        <section className="pay-section">
          <RecipientField
            addressOnly={trezor}
            walletId={walletId}
            network={network.dirName}
            owner={owner}
            retryOwner={retryOwner}
            inputRef={recipientField}
            text={entry.text}
            address={targetWalletId !== null || tip ? null : address}
            external={external}
            contact={payee}
            found={found}
            wallets={otherWallets}
            wallet={targetWallet}
            walletChecking={walletChecking || (reading && !asksBalance)}
            waitsFor={reading && found !== null && (shieldedUnknown || (published !== undefined && !!coming?.start)) ? t("shell.status.syncingShielded") : null}
            disabled={phase.kind !== "editing" || balanceOpen || platformSubmitting}
            addressError={walletError ?? addrError ?? fieldError("address")}
            shieldedHint={(!trezor && shieldedTo && !spendsOff && !tip) || (shieldedUnread && address?.route === "shielded" && !tip)}
            note={tip ? t.rich(`dashpay.tips.receives.${tip.kind}`, { name: <span className="verbatim">{tipName(tip)}</span> }) : externalNote}
            scanner={scanner}
            onText={changeRecipient}
            onValidation={validate}
            onAddress={(next, input) => {
              const current = entryNow.current;
              if (current.address !== null || current.text.trim() !== input || scanner.busy || contact !== null || targetWalletId !== null || found !== null) return;
              updateEntry({ ...current, text: next.address, address: next });
              if (next.route === "platform" && amountOrigin.current === "coreMax") setAmountFrom("none", "");
              fillRequest(next);
              if (next.username !== null) setLinkUsername(next.username);
            }}
            onExternal={(match, input) => {
              const current = entryNow.current;
              if (current.address !== null || current.text.trim() !== input || scanner.busy || contact !== null || targetWalletId !== null || found !== null) return;
              updateEntry({ ...current, text: match.address });
              setExternal(match);
              setExternalAssetId(match.assetId);
              if (!scanReview) focusNext(amountField);
            }}
            onContact={pickContact}
            onWallet={pickWallet}
            onFound={pickUser}
            onAddressBook={() => { scanner.dismiss(); setPicking(true); }}
            onMyself={!trezor && contact === null && targetWalletId === null ? () => transferFor(b, walletId).start(undefined) : undefined}
            onSaved={chooseSaved}
            onClear={() => {
              if (external) setAmountFrom("none", "");
              clearAddress();
              focusRecipient();
            }}
          />
          {linkUsername !== null && <p className="placeholder-note verbatim" data-testid="pay-username">{t("pay.toAddress.linkUsername", { username: `@${linkUsername}` })}</p>}
        </section>
        {contact && shownBanner && !contactReading && <PayBanner banner={shownBanner} contact={contact} checking={lostHeld ? !!flow?.checking : resolve.isPending} onCheck={lostHeld ? recheck : check} retry={() => { setReread(true); void detail.refetch(); }} />}
        {contact && notice && !held && (!balancePays || (shared && sheets.notice !== null)) && <PayBanner banner={notice} contact={contact} checking={estimate.isFetching || reopen !== null} onCheck={check} retry={tryAgain} actionRef={retryButton} />}
        {contact && <ActionLine ok={shownFound?.resolved ?? true} text={lostOpen ? null : (shownFound?.text ?? null)} testId="pay-lock-resolve" />}
        {card && found && owner.kind === "identity" && (
          <FoundUser walletId={walletId} identity={owner.identity} network={network} hit={found} checking={userChecking} onRetry={userUnread ? () => { setReread(true); void publishedRead.refetch(); } : undefined} onPay={(payee) => pickContact({ payee })} onBack={() => { changeRecipient(lastSearch.current); focusRecipient(); }} />
        )}
        {!formGone && !card && (
          <>
            {amountFields}
            {!external && multi && more.map((row, i) => (
              <div key={row.id} hidden={platform}>
                <MoreRecipient
                  row={row}
                  number={i + 2}
                  network={network}
                  shown={shown}
                  shieldedRoute={!trezor && shieldedRoute !== null && !spendsOff}
                  fieldError={(f) => fieldError(f, i + 1)}
                  onChange={(r, amount, settled) => setMore((rows) => rows.map((x) => (x.id === row.id ? { ...x, recipient: r, amount, settled } : x)))}
                  onSubtractFee={(on) => {
                    if (on) setSubtractFeeFirst(false);
                    setMore((rows) => rows.map((r) => (r.id === row.id ? { ...r, subtractFee: on } : on ? { ...r, subtractFee: false } : r)));
                  }}
                  onRemove={() => setMore((rows) => rows.filter((x) => x.id !== row.id))}
                />
              </div>
            ))}
            {external && (
              <>
                <section className="pay-section">
                  <FromStep rows={fundsRows(externalFunds, externalRow, externalHeld, externalAmount.duffs)} source={externalFunds.offered ? externalFunds.choice : "core"} onChange={setExternalFunds} onFreeCoinJoin={(!watchOnly && freeCoinJoin.run) || undefined} />
                </section>
                {phoneForm ? <ExternalPayRows amount={externalAmount} choices={external.evmChoices} assetId={externalAssetId} assetLabel={externalChoice?.label} onAsset={setExternalAssetId} /> : external.isEvm && (
                  <section className="pay-section">
                    <FormField label={t("pay.external.networkAsset")}>
                      {(p) => (
                        <SelectMenu
                          label={t("pay.external.networkAsset")}
                          describedBy={p["aria-describedby"]}
                          invalid={p["aria-invalid"]}
                          testId="pay-external-evm-select"
                          value={externalAssetId}
                          placeholder={externalChoice?.label}
                          options={EVM_CHOICES.map((c) => ({ value: c.assetId, label: c.label }))}
                          onChange={setExternalAssetId}
                        />
                      )}
                    </FormField>
                  </section>
                )}
              </>
            )}
            {!external && (
              <section className="pay-section">
                {trezor ? (
                  <div className="pay-trezor-source" data-testid="pay-trezor-source">
                    <span className="field-label">{t("pay.contact.from.title")}</span>
                    <WalletName name={currentWalletName ?? ""} />
                    <Chip tone="info">{t("onboarding.hardware.name")}</Chip>
                  </div>
                ) : (
                  <FromStep rows={sendRows} source={choice} onChange={selectSource} onAny={!compact && offersAny ? backToAny : undefined} syncs={compact && shieldedUnread && !(reading && found) ? t("shell.status.syncingShielded") : null} chosenForYou={!moveFirst && !platformPay && chosenForYou} onNext={moveFirst ? openNext : undefined} held={shieldedActive || (shared && choice === "shielded") ? shielded.held : null} disabled={sheets.held} again={nobody || (noAddress && !card) || (choice === "core" && explicit === null) || explicitSource?.before === true} onFreeCoinJoin={(!watchOnly && freeCoinJoin.run) || undefined} />
                )}
              </section>
            )}
            {shieldedTo && (toShielded || (routeSource === "core" && memo !== "")) && (
              <section className="pay-section">
                <ShieldedMemo memo={memo} onChange={setMemo} />
              </section>
            )}
            {platformPay && (
              <section className="pay-section">
                <PayFromPlatform fromMax={fromMax} amountSlot={amountSlot} amountLine={amountLine} tip={pickedTip} payee={knownPayee} earlierNotice={earlierNotice} heldBy={earlierHeldBy} onReview={(open) => (earlier.quiet ? setReturning({ of: typedKey, looked: true, by: "platform" }) : afterWarning(() => open(acceptEarlier)))} onLookAgain={backToReview} reviewRef={reviewButton} key={revision} walletId={walletId} network={network} to={address.address} amount={amount} onSent={clearAddressForm} onLeave={(paid) => finished(paid && found?.identity === paid.identity ? found : null)} recipientBusy={scanner.busy} recipientRevision={revision} payInstance={instance} inputRef={bindAmountField} />
              </section>
            )}
            {(coinsChosen || (routeSource === "core" && routeCoinsShown)) && (
              <div className="pay-options" data-testid="pay-route-coins">
                <RouteCoins walletId={walletId} network={network} advanced={advanced} onChange={setAdvanced} recipients={[]} />
              </div>
            )}
            {coreForm && (
              <div className="pay-options" data-testid="pay-options">
                <FoldOnPhone title={t("pay.options.title")} note={optionsNote} testId="pay-options-fold" rowRef={optionsRow}>
                  {(closeOptions) => compact ? (<>
                    {/* A phone's options are one group of rows; the note and Advanced open their own sheets,
                        so a field never sits under the keyboard and nothing grows in place. */}
                    <InsetGroup className="ph-group" testId="pay-options-rows">
                      {!balanceForm && (
                        <SwitchRow data-testid="pay-options-subtract-fee" checked={subtractFee} onChange={(e) => setSubtractFee(e.target.checked)}>
                          {t("pay.form.subtractFee")}
                        </SwitchRow>
                      )}
                      <ActionOnPhone variant="tintedGray" label={t("pay.options.note")} value={(simpleNote ? note : message).trim() || (simpleNote ? "" : label.trim()) || undefined} aria-haspopup="dialog" data-testid="pay-add-note-toggle" onClick={() => {
                        setPhoneLabel(!simpleNote && label !== "");
                        setPhoneSheet("note");
                      }} />
                      {multi && (
                        <ActionOnPhone variant="tintedGray" chevron={false} label={t("pay.more.add")} data-testid="pay-add-recipient" onClick={() => {
                          setMore((rows) => [...rows, { id: nextRow.current++, recipient: null, amount: null, settled: true, subtractFee: false }]);
                          closeOptions();
                        }} />
                      )}
                      {!balanceForm && (
                        <ActionOnPhone variant="tintedGray" label={t("pay.form.advanced")} aria-haspopup="dialog" data-testid="pay-more-options-toggle" onClick={() => setPhoneSheet("advanced")} />
                      )}
                      {!coins && (
                        <ActionOnPhone variant="tintedGray" label={t("tokens.title")} aria-haspopup="dialog" data-testid="pay-options-tokens" onClick={() => setPhoneSheet("tokens")} />
                      )}
                      {multi && more.length > 0 && (
                        <ActionOnPhone variant="plainRed" label={t("pay.more.clearAll")} data-testid="pay-clear-all" onClick={() => {
                          closeOptions();
                          clearAll();
                        }} />
                      )}
                    </InsetGroup>
                    {phoneSheet === "tokens" && <WalletTokensSheet walletId={walletId} network={network} onClose={() => setPhoneSheet(null)} />}
                    {phoneSheet === "note" && (
                      <Sheet title={t("pay.options.note")} width="small" testId="pay-add-note" onClose={() => setPhoneSheet(null)}>
                        <div className="form-stack">
                          {(() => {
                            const field = (p: { id?: string } = {}) => (
                              <input
                                {...p}
                                {...(phoneLabel ? {} : { "aria-label": t("pay.options.note") })}
                                data-testid={simpleNote ? "pay-note" : "pay-message"}
                                data-autofocus
                                value={simpleNote ? note : message}
                                autoComplete="off"
                                enterKeyHint="done"
                                onChange={(e) => (simpleNote ? setNote(e.target.value) : setMessageFrom("user", e.target.value))}
                                onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), setPhoneSheet(null))}
                              />
                            );
                            // Alone, the sheet's title names the field; beside the label, each field has its own.
                            return phoneLabel ? <FormField label={t("pay.options.note")}>{(p) => field(p)}</FormField> : field();
                          })()}
                          {phoneLabel && (
                            <FormField label={t("pay.toAddress.label")} hint={t(linkLabel === "" ? "pay.toAddress.labelHint" : "pay.toAddress.linkLabelHint")}>
                              {(p) => <input {...p} data-testid="pay-label" value={label} autoComplete="off" enterKeyHint="done" onChange={(e) => setLabelFrom("user", e.target.value)} />}
                            </FormField>
                          )}
                          <div className="sheet-actions">
                            <DashButton variant="filledBlue" size="large" data-testid="pay-add-note-done" onClick={() => setPhoneSheet(null)}>
                              {t("pay.coins.done")}
                            </DashButton>
                          </div>
                        </div>
                      </Sheet>
                    )}
                    {phoneSheet === "advanced" && !balanceForm && (
                      <Sheet title={t("pay.form.advanced")} width="small" testId="pay-more-options" onClose={() => setPhoneSheet(null)}>
                        <CoinControl trezor={trezor} walletId={walletId} network={network} advanced={advanced} onChange={changeAdvanced} fee={estimate.data && spec ? estimate.data.fee : null} recipients={summed} />
                        {contact === null && (
                          <UnsignedPsbt watchOnly={unsignedOnly} why={unsignedWhy} onCreate={() => {
                            setPhoneSheet(null);
                            closeOptions();
                            createUnsigned();
                          }} buttonRef={psbtButton} summaryRef={psbtSummary} />
                        )}
                      </Sheet>
                    )}
                  </>) : (<>
                <div className="pay-options-bar">
                  <DashButton variant="tintedGray" size="small" className="pay-option" id={`${instance}-note-toggle`} data-testid="pay-add-note-toggle" aria-expanded={noteShown} aria-controls={`${instance}-note`} onClick={() => setNoteOpen(!noteShown)}>
                    {t("pay.form.addNote")}
                  </DashButton>
                  {multi && (
                    <DashButton variant="tintedGray" size="small" className="pay-option is-add" data-testid="pay-add-recipient" onClick={() => {
                      setMore((rows) => [...rows, { id: nextRow.current++, recipient: null, amount: null, settled: true, subtractFee: false }]);
                      closeOptions();
                    }}>
                      {t("pay.more.add")}
                    </DashButton>
                  )}
                  {!balanceForm && (
                    <DashButton variant="tintedGray" size="small" className="pay-option" id={`${instance}-advanced-toggle`} data-testid="pay-more-options-toggle" aria-expanded={optionsShown} aria-controls={`${instance}-advanced`} onClick={() => setOptionsOpen(!optionsShown)}>
                      {t("pay.form.advanced")}
                    </DashButton>
                  )}
                  {multi && more.length > 0 && (
                    <DashButton variant="tintedGray" size="small" className="pay-clear-all" data-testid="pay-clear-all" onClick={() => {
                      closeOptions();
                      clearAll();
                    }}>
                      {t("pay.more.clearAll")}
                    </DashButton>
                  )}
                </div>
                <div className="pay-options-panel" id={`${instance}-note`} role="group" aria-labelledby={`${instance}-note-toggle`} data-testid="pay-add-note" hidden={!noteShown}>
                  {simpleNote ? (
                    <FormField label={t("pay.contact.note")} hint={t(targetWalletId !== null ? "pay.recipient.walletNoteHint" : "pay.contact.noteHint")}>
                      {(p) => <input {...p} data-testid="pay-note" value={note} autoComplete="off" onChange={(e) => setNote(e.target.value)} />}
                    </FormField>
                  ) : (
                    <>
                      {/* A username's published address is never saved to the address book under a label. */}
                      {found === null && (
                        <FormField label={t("pay.toAddress.label")} hint={t(linkLabel === "" ? "pay.toAddress.labelHint" : "pay.toAddress.linkLabelHint")}>
                          {(p) => <input {...p} data-testid="pay-label" value={label} autoComplete="off" onChange={(e) => setLabelFrom("user", e.target.value)} />}
                        </FormField>
                      )}
                      <FormField label={t("pay.toAddress.message")} hint={t("pay.toAddress.messageHint")}>
                        {(p) => <input {...p} data-testid="pay-message" value={message} autoComplete="off" onChange={(e) => setMessageFrom("user", e.target.value)} />}
                      </FormField>
                    </>
                  )}
                </div>
                {!balanceForm && (
                  <div className="pay-options-panel" id={`${instance}-advanced`} role="group" aria-labelledby={`${instance}-advanced-toggle`} data-testid="pay-more-options" hidden={!optionsShown}>
                    <CoinControl trezor={trezor} walletId={walletId} network={network} advanced={advanced} onChange={changeAdvanced} fee={estimate.data && spec ? estimate.data.fee : null} recipients={summed} />
                    {contact === null && (
                      <UnsignedPsbt watchOnly={unsignedOnly} why={unsignedWhy} onCreate={() => {
                        closeOptions();
                        createUnsigned();
                      }} buttonRef={psbtButton} summaryRef={psbtSummary} />
                    )}
                  </div>
                )}
                  </>)}
                </FoldOnPhone>
              </div>
            )}
            {/* A phone's refused amount: the row says it in one line; what else there is to say, here. */}
            {compact && (
              <p className="pay-amount-notice" id="pay-amount-notice" data-testid="pay-amount-notice" hidden={!phoneLine?.hint}>
                {phoneLine?.hint}
              </p>
            )}
            {compact && offersAny && <UseAny onClick={backToAny} />}
            {external ? (
              <div className="pay-footer" data-testid="pay-external-footer">
                <div className="pay-footer-text" aria-live="polite">
                  {externalReason && (
                    <span className={externalQuiet ? "sr-only" : "field-hint"} id="pay-external-reason" role="status">
                      {externalReason}
                    </span>
                  )}
                </div>
                <DashButton
                  type="submit"
                  variant="filledBlue"
                  size="large"
                  data-testid="pay-continue-dex"
                  disabled={externalReason !== null}
                  why={externalReason ?? undefined}
                  whyId="pay-external-reason"
                >
                  {t("pay.external.continueInDex")}
                </DashButton>
              </div>
            ) : !platform && !moveFirst && (
              <PayFooter
                mask={mask}
                above={balanceNotice || earlierNotice(steady.ready)}
                heldBy={balanceNotice ? SHIELDED_MISSING_TEXT : earlierHeldBy}
                form={missing}
                reviewLabel={!routed && contact === null && unsignedOnly ? t("pay.toAddress.reviewPsbt") : t("pay.form.review")}
                problem={footer.problem}
                offer={routed || shieldedActive || balancePays || offer === null || !amount.settled ? null : { amount: offer, accept: () => setSubtractFee(true) }}
                fee={steady.fee}
                total={steady.total}
                entered={!routed && !shieldedActive && !balancePays && spec ? asked : null}
                shown={shown}
                ready={steady.ready && !held && earlierHeldBy === undefined}
                waitsFor={asksBalance ? "" : nameWaits && !nameWaitsLong ? t("shell.status.syncingShielded") : awaited !== null ? shieldedWaitWords(awaited === "back" && longWait ? "backLong" : awaited) : shared && moveHolds && shielded.why !== null ? shielded.why : checksLong && choice === "auto" ? shieldedWaitWords("start") : waitsForShielded || checksLong ? t("shell.status.syncingShielded") : steady.checks ? t("pay.checking") : undefined}
                show={showMove}
                incomplete={footer.incomplete && !(reading && entered !== null)}
                reviewRef={reviewButton}
              />
            )}
          </>
        )}
      </form>
      {!trezor && contact === null && (
        <>
          {!platform && <HeldPlatformSend walletId={walletId} network={network} />}
          <RouteLines walletId={walletId} network={network} />
          <RouteSheet walletId={walletId} network={network} />
          <TransferSheet walletId={walletId} network={network} />
        </>
      )}
      {!trezor && contact !== null && moveShown && <TransferSheet walletId={walletId} network={network} />}
      {/* A contact payment mounts no Transfer sheet of its own: the CoinJoin flows Return to wallet starts are mounted here, outside the form. */}
      {compact && freeCoinJoin.sheets}
      {routeConfirm && (
        <RouteConfirmSheet
          fromMax={fromMax}
          tip={routeConfirm.tip}
          acceptEarlier={routeConfirm.acceptEarlier}
          onLeave={() => finished(routePaid.current)}
          quote={routeConfirm.quote}
          wallet={routeConfirm.wallet}
          walletId={walletId}
          network={network}
          onReviewAgain={backToReview}
          onClose={(started) => {
            const routedWallet = routeConfirm.wallet;
            const paidWithCoins = routeConfirm.quote.source === "core" && routeConfirm.quote.coins !== null;
            routePaid.current = started && found !== null && routeConfirm.tip?.identity === found.identity ? found : null;
            setRouteConfirm(null);
            if (started) {
              // The chosen coins are spent, or may be: the next payment starts without them, as after any send.
              if (paidWithCoins) {
                setAdvanced(DEFAULT_ADVANCED);
                setRouteCoinsShown(false);
              }
              if (routedWallet) {
                setAmountFrom("none", "");
                setNote("");
                void client.invalidateQueries({ queryKey: keys.receiveAddress(routedWallet.walletId) });
              } else {
                clearAddressForm();
                setAmountFrom("none", "");
              }
              resetSource();
              setSubtractFee(subtractFeeByDefault());
            }
          }}
        />
      )}
      <ShieldedSheet flow={shieldedFlow} walletId={walletId} network={network} status={shielded.status} onReviewAgain={backToReview} onSentDone={() => finished(found !== null && shieldedSentUser.current === found.identity ? found : null)} />
      {picking && (
        <AddressBookPicker walletId={walletId} network={network} purpose="send" onChoose={(address, name) => {
          chooseSaved(address, name);
          setPicking(false);
        }} onClose={() => setPicking(false)} />
      )}
      {phase.kind === "confirm" && (
        <ConfirmSheet
          tip={reviewedTip}
          linkLabel={reviewedLinkLabel}
          confirmed={phase.confirmed}
          spec={phase.spec}
          coins={advanced}
          walletId={walletId}
          network={network}
          draft={sendDraft}
          unsigned={phase.unsigned}
          trezor={trezor}
          returnFocus={backToForm}
          onCancel={sheets.cancel}
          onOutcome={sheets.outcome}
          onSend={sheets.begin}
          wallet={reviewedWallet?.wallet}
          contact={identity !== null && payee ? {
            identity, ...reviewed, acceptsToo: accepts,
            onAccepted: () => {
              setAcceptedContact(contact);
              refreshAfter(client, walletId, identity, ["contacts"]);
            },
          } : undefined}
        />
      )}
      {identity !== null && contact !== null && payee && flow && balanceOpen && (
        <BalancePaySheet
          fromMax={fromMax}
          flow={flow}
          quote={balance.confirmed}
          payee={reviewed}
          note={note.trim() || null}
          shown={shown}
          acceptEarlier={balance.accepted}
          onReviewAgain={backToReview}
          retrying={balance.retrying}
          onRetry={() => void balance.retry()}
          onClose={(paid) => {
            const unknown = flow.outcome?.state === "pending" ? flow.outcome.reference : null;
            const paidFrom = balance.confirmed?.source ?? "platform";
            balance.close();
            if (unknown !== null)
              client.setQueryData<ContactDetailInfo>([...keys.contactsAll(walletId), "detail", identity, contact], (d) =>
                d && !d.paymentLock ? { ...d, paymentLock: { txid: unknown, since: Math.floor(Date.now() / 1000), source: paidFrom, reference: unknown } } : d,
              );
            if (paid) {
              setAmountFrom("none", "");
              setNote("");
              resetSource();
            }
            refreshAfter(client, walletId, identity, ["contacts"]);
            backToForm()?.focus();
          }}
        />
      )}
      {phase.kind === "sending" && !phase.dismissed && <SendingSheet sending={phase.sending} network={network} onClose={sheets.cancel} />}
      {phase.kind === "result" && !sentInBackground && (
        <ResultSheet outcome={phase.outcome} walletId={walletId} network={network} draft={payDraft} to={paidName} returnFocus={backToForm} retrying={phase.retrying} onRetry={sheets.retry} onDone={(show) => {
          const sent = phase.outcome.kind === "sent";
          const paid = sent ? reviewedUser.current : null;
          reviewedUser.current = null;
          sheets.done(show);
          if (sent && !show) finished(paid);
        }} onReview={phase.outcome.kind === "failed" && phase.outcome.earlier ? backToReview : specKey && !hold ? reviewAgain : undefined} />
      )}
      {contactOffer && owner.kind === "identity" && (
        <ContactOffer walletId={walletId} identity={owner.identity} network={network} hit={contactOffer} onClose={() => {
          setContactOffer(null);
          leaveFinishedFlow();
        }} />
      )}
      {askingSwap && (
        <SwapServicesSheet
          onAgreed={() => {
            setAskingSwap(false);
            continueInDex();
          }}
          onClose={() => {
            setAskingSwap(false);
            setScanReview(false);
          }}
        />
      )}
      {warned && warningStands && (
        <EarlierWarning warns={warned.warns} waits={earlier.looking || !ownRead || (coreForm && !balancePays && !footer.ready)} several={dashTo.length > 1} to={earlier.to} walletId={walletId} network={network} who={who} amount={earlierAmount} hidden={discreet} onGo={warned.go} onClose={() => {
          pressWaited.current = false;
          setWarned(null);
        }} />
      )}
      {duplicateAsk !== null && (
        <QuestionSheet
          title={t("pay.duplicate.title")}
          text={t("pay.duplicate.text")}
          confirm={t("pay.duplicate.yes")}
          testId="pay-duplicate-confirm"
          destructive
          confirmTestId="pay-duplicate-yes"
          onConfirm={() => goReview(duplicateAsk)}
          onClose={() => setDuplicateAsk(null)}
        />
      )}
    </div>
  );
}

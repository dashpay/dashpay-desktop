// Receive (U-03 D11, UX-SPEC §4.8): the receiving address as a QR code and text, copy and new
// address; Request payment stores a request on a fresh address and shows it; the requested
// payments list keeps them (dash-qt's Receive tab, QT-081…085). The Dash, Shielded and Platform
// tabs above both columns switch the address, and a request is for the kind on show.

import { AddressLine } from "../components/AddressLine";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient, type UseQueryResult } from "@tanstack/react-query";
import { hasCode } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { AddressInfo, NetworkInfo, ReceivePool, ReceiveRequest } from "../api/generated/types";
import { keys, useBackend, useIsTrezor, usePlatformAddresses, usePlatformReceiveAddress, useQrMatrix, useShieldedSyncInfo, useReceiveAddress, useReceiveRequests, useReceiveUsername, useUsernameAllowed, useWallets } from "../api/queries";
import { failureText } from "../onboarding/model";
import { withoutUsername } from "../api/username";
import { useDebounced } from "../app/useDebounced";
import { PoolIcon } from "../components/ReceivePoolIcon";
import { device } from "../app/device";
import { ActionOnPhone, Chevron, FoldOnPhone, CompactOnly, RegularOnly, RowIcon, SwitchInput } from "../components/adaptive";
import { InsetGroup } from "../components/InsetGroup";
import { useCompact } from "../app/layout";
import { AmountInput } from "../components/AmountInput";
import { AmountText, DashButton, Glyph, drawsGlyph, VisuallyHidden } from "../components/basics";
import { CopyValue, DetailRow } from "../components/detail";
import { MarkedQrCode, QrCode, QrPlaceholder } from "../components/qr";
import { Sheet } from "../components/sheet";
import { CopyDashButton, useCopy } from "../components/copy";
import { ui, useUi } from "../app/ui";
import { fiatErrorLine, FiatSecondary, FiatToggle, useFiatEntry } from "../fiat/entry";
import { OneLineRefusal, phonePlaceholder } from "./pay/form";
import { FiatLine, useFiat } from "../fiat/rates";
import { useDisplay } from "../format/display";
import { EmptyArt } from "../components/emptyArt";
import { useT } from "../i18n";
import { RECEIVED_HOLD_MS, useHeldAddress } from "../payments/hold";
import { addressSendsOff, MAINNET_OFF_COPY, platformAddressSendsDisabledInSettings } from "../platform/mainnetOff";
import { showingPaymentsTo, useLookupPending, useReceived } from "../payments/received";
import { receivedText, seenText } from "./notifications/Received";
import { useSettled } from "../payments/settled";
import { shortAddress } from "../format/tx";
import { shieldedAddressLength } from "../shielded/addressLength";
import { parseDisplayUnitAmount } from "./pay/externalAmount";
import { Page } from "./Routes";
import { useShieldedReceiveContent } from "./ShieldedSheet";
import { FundraisingSheet } from "./FundraisingSheet";
import { useReceiveSwipe } from "./receiveSwipe";

const QR_SIDE = 200;

/** The QR of `text`, or why there is none (dash-qt "Resulting URI too long"); `waiting`: why there is no text yet. */
export function Qr({ text, label, testId, waiting }: { text: string | undefined; label: string; testId: string; waiting?: string }) {
  const t = useT();
  const compact = useCompact();
  const qr = useQrMatrix(text);
  // A phone's code is read by another phone: level H with the Dash mark, or M where H's centre holds an
  // alignment square (a Shielded address), so every receive code carries the mark (dw-uri's matrix,
  // level L, says whether the text fits a code at all).
  if (qr.data && compact && text) return <MarkedQrCode text={text} label={label} testId={testId} lowerLevel />;
  if (qr.data) return <QrCode matrix={qr.data} size={QR_SIDE} label={label} testId={testId} />;
  if (qr.isError)
    return (
      <p className="qr-problem" role="alert">
        {hasCode(qr.error, "uri.too_long_for_qr") ? t("receive.qr.tooLong") : t("receive.qr.failed", { error: errorMessage(qr.error) })}
      </p>
    );
  if (waiting && text === undefined)
    return (
      <div className="qr-placeholder qr-placeholder-labeled qr-placeholder-waiting" style={{ width: QR_SIDE, height: QR_SIDE }} aria-hidden="true">
        <span className="qr-placeholder-label">{waiting}</span>
      </div>
    );
  return <div className="qr-placeholder" style={{ width: QR_SIDE, height: QR_SIDE }} aria-hidden="true" />;
}

/** The name the QR carries: none until the setting has read on (`undefined`: wait). */
function qrUsername(included: boolean | undefined, username: UseQueryResult<string | null>, last: string | null): string | null | undefined {
  if (included === undefined) return undefined;
  if (!included) return null;
  if (username.isError) return last;
  if (username.data === undefined) return undefined;
  return username.data ?? last;
}

/** A watch-only (Trezor) wallet's address on a network the device knows: the line has its check button. */
function useVerifies(walletId: string, network: NetworkInfo) {
  const watchOnly = useWallets(false).data?.find((wallet) => wallet.walletId === walletId)?.watchOnly;
  // A phone opens no Trezor.
  return !!watchOnly && !device.info.mobile && (network.kind === "mainnet" || network.kind === "testnet");
}

/** A window's card while its address is read: what comes under the code with it, hidden, so it takes its room from
 * the first frame and nothing moves when it comes. */
function Room({ children }: { children: ReactNode }) {
  return (
    <div className="receive-room" aria-hidden="true" inert data-testid="receive-room">
      {children}
    </div>
  );
}

/** The room of an address to come: its line, the buttons and the note. */
function AddressRoom({ actions, note, verify = false, address = "\u00a0", children }: { actions: string[]; note?: string; verify?: boolean; address?: string; children?: ReactNode }) {
  const line = <p className="address-full">{address}</p>;
  return (
    <Room>
      {verify ? <div className="receive-address-line">{line}<span className="receive-verify" /></div> : line}
      <div className="card-actions">
        {actions.map((label, i) => <DashButton key={i} variant="tintedBlue" tabIndex={-1}>{label}</DashButton>)}
      </div>
      {note && <p className="receive-note field-hint">{note}</p>}
      {children}
    </Room>
  );
}

function ReceiveAddress({ walletId, address, network, request = false }: { walletId: string; address: string; network: NetworkInfo; request?: boolean }) {
  const backend = useBackend();
  const verifies = useVerifies(walletId, network);
  const t = useT();
  const [state, setState] = useState<"idle" | "waiting" | "verified">("idle");
  const [error, setError] = useState<string | null>(null);
  const value = request
    ? <CopyValue value={address} action={t("receive.copyAddress")} line />
    : <p className="address-full" data-testid="receive-address"><AddressLine address={address} /></p>;
  if (!verifies) return value;
  const verify = async () => {
    setState("waiting");
    setError(null);
    try {
      await backend.trezorVerifyAddress(walletId, address);
      setState("verified");
    } catch (failure) {
      setState("idle");
      setError(failureText(failure));
    }
  };
  const label = t(state === "waiting" ? "onboarding.hardware.waiting" : state === "verified" ? "onboarding.hardware.verified" : "onboarding.hardware.verify");
  return (
    <>
      <div className="receive-address-line">
        {value}
        <button type="button" className="receive-verify" data-testid="receive-verify" data-state={state} title={label} disabled={state === "waiting"} onClick={() => void verify()}>
          <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
            {state === "verified" ? <path d="M5 12l5 5 10-11" /> : state === "waiting" ? <path d="M4 12h1m6.5 0h1m6.5 0h1" /> : (
              <>
                <rect x="5" y="2" width="14" height="20" rx="3" />
                <path d="M9 6h6v6H9zM9 17h1m4 0h1" />
              </>
            )}
          </svg>
          <VisuallyHidden><span aria-live="polite">{label}</span></VisuallyHidden>
        </button>
      </div>
      {error && <p role="alert" className="form-problem">{error}</p>}
    </>
  );
}

/** A phone's request sheet: the address is the copy row above it, so the check is a button of its own. */
function VerifyAddress({ walletId, address, network }: { walletId: string; address: string; network: NetworkInfo }) {
  const backend = useBackend();
  const watchOnly = useWallets().data?.find((wallet) => wallet.walletId === walletId)?.watchOnly;
  const t = useT();
  const [state, setState] = useState<"idle" | "waiting" | "verified">("idle");
  const [error, setError] = useState<string | null>(null);
  if (!watchOnly || device.info.mobile || (network.kind !== "mainnet" && network.kind !== "testnet")) return null;
  const verify = async () => {
    setState("waiting");
    setError(null);
    try {
      await backend.trezorVerifyAddress(walletId, address);
      setState("verified");
    } catch (failure) {
      setState("idle");
      setError(failureText(failure));
    }
  };
  return (
    <>
      <DashButton variant="tintedBlue" data-testid="receive-verify" disabled={state === "waiting"} onClick={() => void verify()}>
        {t(state === "waiting" ? "onboarding.hardware.waiting" : state === "verified" ? "onboarding.hardware.verified" : "onboarding.hardware.verify")}
      </DashButton>
      {error && <p role="alert" className="form-problem">{error}</p>}
    </>
  );
}

function useDashReceiveContent(walletId: string, network: NetworkInfo) {
  const t = useT();
  const b = useBackend();
  const current = useReceiveAddress(walletId);
  // "New address" issues one (dash-qt getNewDestination); it is shown until the page closes.
  const [fresh, setFresh] = useState<AddressInfo | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // A payment to the address on show is said first; the engine's next address follows (DEC-1058 #6).
  // Received only once the payment can no longer be taken back (InstantSend-locked or confirmed); before, it is
  // seen, and its code stays on show until then.
  const received = useReceived(walletId);
  const reading = useSettled(walletId, received.map((p) => p.txid));
  // A payment that can no longer land (double-spent, abandoned) holds nothing and is not said.
  const done = (txid: string) => reading.settled.has(txid) || reading.dead.has(txid);
  const live = received.filter((p) => !reading.dead.has(p.txid));
  const { shown, paid } = useHeldAddress(current.data, current.isSuccess && !current.isFetching, fresh, live, useLookupPending(walletId), done);
  const paidAll = shown ? received.filter((p) => p.address === shown.address) : [];
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  // The QR carries the wallet's DashPay username as `user=` (DP3-03). The engine reads none
  // while names are updating (a busy identity store during sync), so the card keeps the last
  // name it showed for this wallet rather than dropping it (DP3-02 D25); a failed read is none.
  // "Include my username in payment requests" decides first (DP3-03b D22): until it has read on,
  // no name is used, held or read; off, the engine's none is the answer, not a busy store.
  const trezor = useIsTrezor(walletId);
  const username = useReceiveUsername(walletId);
  const included = useUsernameAllowed(walletId);
  const held = useRef<{ walletId: string; name: string } | null>(null);
  if (username.data) held.current = { walletId, name: username.data };
  const last = held.current?.walletId === walletId ? held.current.name : null;
  const user = trezor ? null : qrUsername(included, username, last);
  const uri = useQuery({
    // Its own prefix: Tools ▸ Address book's `paymentUri` key takes a label in the same place.
    queryKey: ["receiveUri", shown?.address ?? "", user ?? null] as const,
    queryFn: () => b.buildPaymentUri(shown!.address, null, null, null, user ?? null),
    enabled: !!shown && user !== undefined,
    staleTime: Infinity,
    // While the username changes the QR keeps the address's previous link, not a loading
    // state; a new address never shows the old one's, and a link without a name never shows
    // one with it (DP3-03b D18).
    placeholderData: (prev, prevQuery) =>
      prevQuery?.queryKey[1] === shown?.address && (typeof user === "string" || prevQuery?.queryKey[2] === null) ? prev : undefined,
  });
  // One address per request: a tap while the automatic one is being issued does not issue a second.
  const issuing = useRef(false);
  const newAddress = async () => {
    if (issuing.current) return;
    issuing.current = true;
    setProblem(null);
    try {
      setFresh(await b.nextReceiveAddress(walletId, null));
    } catch (e) {
      setProblem(hasCode(e, "gap_limit") ? t("receive.dash.gapLimit") : errorMessage(e));
    } finally {
      issuing.current = false;
    }
  };
  const compact = useCompact();
  const verifies = useVerifies(walletId, network);
  const paidDuffs = paid.reduce((n, p) => n + p.duffs, 0);
  const settled = paid.length > 0 && paid.every((p) => reading.settled.has(p.txid));
  const qrBox = useRef<HTMLDivElement>(null);
  // A phone says the payment on the code itself, so the shell's toast does not say it again.
  useEffect(() => {
    if (!compact || !shown) return;
    return showingPaymentsTo(walletId, shown.address, () => qrBox.current);
  }, [compact, walletId, shown]);
  // A payment that just came, not one seen before Receive opened again.
  const newest = paid.reduce((at, p) => Math.max(at, p.at), 0);
  // The success tap comes with the check: at once for a payment that came locked, else when the lock lands.
  const wasSeen = useRef(false);
  const allRead = paid.every((p) => reading.read.has(p.txid));
  useEffect(() => {
    if (compact && settled && (wasSeen.current || Date.now() - newest < RECEIVED_HOLD_MS)) device.haptic("success");
    // Seen means read and not settled: a payment whose details are still loading is not "seen" yet.
    wasSeen.current = paid.length > 0 && !settled && allRead;
  }, [compact, newest, settled, paid.length, allRead]);
  // The engine still names the paid address once the payment has been said: a phone asks for the next
  // one, so the code on show is never one already used.
  const stuck = compact && paidAll.length > 0 && paidAll.every((p) => done(p.txid)) && !fresh && current.isSuccess && !current.isFetching && current.data?.address === shown?.address;
  const rotate = useRef(newAddress);
  rotate.current = newAddress;
  useEffect(() => {
    if (!stuck) return;
    const timer = window.setTimeout(() => void rotate.current(), RECEIVED_HOLD_MS);
    return () => window.clearTimeout(timer);
  }, [stuck]);
  return {
    ready: true,
    reading: false,
    before: <>
      <h2 id="receive-address-title" className="card-title">
        {t("receive.dash.title")}
      </h2>
      {current.isError && !fresh ? (
        <p className="form-problem" role="alert">
          {t("receive.dash.loadFailed", { error: errorMessage(current.error) })}
        </p>
      ) : !shown ? (
        <>
          <div className="receive-qr">
            <QrPlaceholder size={QR_SIDE} testId="receive-loading" label={t("receive.dash.loading")} showLabel />
          </div>
          {!compact && <AddressRoom verify={verifies} actions={[t("receive.copyAddress"), t("receive.dash.copyLink"), ...(device.info.capabilities.share ? [t("receive.share")] : []), t("receive.dash.newAddress")]} />}
        </>
      ) : (
        <>
          {paid.length > 0 && (
            <p className="receive-received" data-testid="receive-received" data-state={settled ? "received" : "seen"}>
              {settled ? <><span aria-hidden="true">✓</span> {receivedText(paidDuffs, display, discreet)}</> : seenText(paidDuffs, display, discreet)}
            </p>
          )}
          <div ref={qrBox} className={paid.length > 0 ? "receive-qr is-used" : "receive-qr"}>
            <Qr text={uri.data} label={t("receive.qr.ofAddress", { address: shown.address })} testId="receive-qr" waiting={t("receive.dash.linkNotReady")} />
            <CompactOnly>
              {/* Always there, so a screen reader hears the moment when it fills in. */}
              <div className="received-moment-host" role="status">
                {paid.length > 0 && !problem && <ReceivedMoment duffs={paidDuffs} network={network} settled={settled} />}
              </div>
            </CompactOnly>
          </div>
          {typeof user === "string" && (
            <CompactOnly>
              <UsernameCopy username={user} />
            </CompactOnly>
          )}
        </>
      )}
    </>,
    after: <>
      {shown && (!current.isError || fresh) && (compact ? (
        <>
          <AddressCopy key={shown.address} address={shown.address} testId="receive-copy-address" addressTestId="receive-address" />
          <StatusSlot>{paid.length === 0 && <span className="receive-watching" data-testid="receive-watching">{t("receive.dash.watching")}</span>}</StatusSlot>
          <div className="receive-primary">
            <ShareButton
              testId="receive-share"
              title={t("receive.dash.title")}
              text={uri.data ?? shown.address}
              primary
            />
          </div>
        </>
      ) : (
        <>
          <ReceiveAddress key={`${walletId}:${shown.address}`} walletId={walletId} address={shown.address} network={network} />
          <div className="card-actions">
            <CopyDashButton key={`address-${shown.address}`} variant="tintedBlue" data-testid="receive-copy-address" text={shown.address}>
              {t("receive.copyAddress")}
            </CopyDashButton>
            <CopyDashButton key={`link-${shown.address}`} variant="tintedBlue" data-testid="receive-copy-uri" disabled={!uri.data} why={t("receive.dash.linkNotReady")} text={uri.data ?? null}>
              {t("receive.dash.copyLink")}
            </CopyDashButton>
            <ShareButton testId="receive-share" title={t("receive.dash.title")} text={uri.data ?? shown.address} />
            <DashButton variant="tintedBlue" data-testid="receive-new-address" onClick={() => void newAddress()}>
              {t("receive.dash.newAddress")}
            </DashButton>
          </div>
        </>
      ))}
      {problem && (
        <p className="form-problem" role="alert">
          {problem}
        </p>
      )}
    </>,
    /** A phone's row under the card: another address, for a payer who should not see the last one. */
    rows: shown && (!current.isError || fresh) ? <NewAddressRow testId="receive-new-address" onClick={() => void newAddress()} /> : null,
  };
}

function NewAddressRow({ testId, onClick }: { testId: string; onClick: () => void }) {
  const t = useT();
  return (
    <button type="button" className="fold-row ph-item ph-row is-new-address" data-testid={testId} onClick={onClick}>
      <RowIcon name="sync" />
      <span className="fold-row-text ph-item-title ph-stack">
        <span className="fold-row-title">{t("receive.dash.newAddress")}</span>
      </span>
    </button>
  );
}

/** A payment to the code on show, said on the code (a phone): the amount, its value, then the next address.
 * Until it is locked or confirmed it is only seen: the spinner in the check's place, no title (the payer can
 * still take it back). */
function ReceivedMoment({ duffs, network, settled }: { duffs: number; network: NetworkInfo; settled: boolean }) {
  const t = useT();
  const display = useDisplay(network);
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  return (
    <div className="received-moment" data-testid="receive-moment" data-state={settled ? "received" : "seen"}>
      {settled ? (
        <svg className="received-moment-mark" viewBox="0 0 48 48" aria-hidden="true">
          <circle className="received-moment-ring" cx="24" cy="24" r="22" />
          <path className="received-moment-check" pathLength={1} d="M14.5 24.5 21 31l12.5-13" />
        </svg>
      ) : (
        <span className="received-moment-mark received-moment-seen" aria-hidden="true">
          <span className="spinner" />
        </span>
      )}
      {/* Seen, the title keeps its line (no shift when the lock lands) but is not said. */}
      <span className="received-moment-title" data-hidden={settled ? undefined : ""}>{t("receive.moment.title")}</span>
      {!settled && <span className="sr-only">{seenText(duffs, display, discreet)}</span>}
      {discreet ? null : <AmountText className="received-moment-amount" text={`+${display.brief(duffs)}`} unitName={display.name} glyphFactor={0.8} />}
      <FiatLine fiat={fiat} duffs={display.shownDuffs(duffs)} hidden={discreet} className="received-moment-fiat" testId="receive-moment-fiat" />
    </div>
  );
}

/** A phone's line under the address, held on every kind and state so Share never moves: Dash's
 * "waiting" until a payment comes, else empty. */
function StatusSlot({ children }: { children?: ReactNode }) {
  return <p className="receive-status" data-testid="receive-status">{children}</p>;
}

/** The address as a phone shows it: one line and a copy icon, the whole of it a button. */
function AddressCopy({ address, testId, addressTestId }: { address: string; testId: string; addressTestId: string }) {
  const t = useT();
  // The check and the live line say it in place: no toast over the rows under it (D-17).
  const { copied, copy } = useCopy(undefined, false, true);
  return (
    <>
      <button type="button" className="receive-address-copy" data-testid={testId} data-copied={copied || undefined} aria-label={t("receive.copyAddressOf", { address })} onClick={() => void copy(address)}>
        <span className="receive-address-text">
          <AddressLine address={address} testId={addressTestId} />
        </span>
        {copied ? <CopiedGlyph /> : <CopyGlyph />}
      </button>
      {/* Beside the button, not in it: a button's own words are its name, and a change in them is not read. */}
      <span className="sr-only" role="status" data-testid={`${testId}-status`}>{copied && t("components.copy.copied")}</span>
    </>
  );
}

/** The username a payer can pay by: the line a copy button, confirming in place as the address does. */
function UsernameCopy({ username }: { username: string }) {
  const t = useT();
  const { copied, copy } = useCopy(undefined, false, true);
  return (
    <>
      <button type="button" className="receive-username receive-username-copy verbatim" data-testid="receive-username" data-copied={copied || undefined} aria-label={t("receive.copyUsernameOf", { username })} onClick={() => void copy(username)}>
        <span className="receive-username-text">{`@${username}`}</span>
        {copied ? <CopiedGlyph /> : <CopyGlyph />}
      </button>
      <span className="sr-only" role="status" data-testid="receive-username-status">{copied && t("components.copy.copied")}</span>
    </>
  );
}

function CopyGlyph() {
  return (
    <svg className="receive-copy-glyph" viewBox="0 0 20 20" aria-hidden="true">
      <rect x="7" y="7" width="10" height="10" rx="2.5" />
      <path d="M13 4.5A1.5 1.5 0 0 0 11.5 3h-6A2.5 2.5 0 0 0 3 5.5v6A1.5 1.5 0 0 0 4.5 13" />
    </svg>
  );
}

function CopiedGlyph() {
  return (
    <svg className="receive-copy-glyph is-copied" viewBox="0 0 20 20" aria-hidden="true" data-testid="copied">
      <path d="M4 10.5l4 4 8-9" />
    </svg>
  );
}

/** The selected Platform address uses a bare QR. `off`: the build
 * keeps the address off on this network (the balance's `sendsOff`), so the line takes its place and
 * nothing is read. */
function usePlatformReceiveContent(walletId: string, network: NetworkInfo, enabled: boolean, off: boolean) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  const client = useQueryClient();
  const prefs = useUi((s) => s.prefs);
  const address = usePlatformReceiveAddress(walletId, enabled && !off);
  useEffect(() => {
    if (!enabled || off) return;
    let live = true;
    b.platformAddressesSync(walletId)
      .then(() => live && void client.invalidateQueries({ queryKey: ["dashpay"] }))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [b, client, walletId, enabled, off]);
  if (off)
    return {
      ready: false,
      reading: false,
      before: <>
        <h2 id="receive-address-title" className="card-title">{t("receive.platform.title")}</h2>
        <p className="field-hint" role="status" data-testid="platform-receive-mainnet-off">
          {platformAddressSendsDisabledInSettings(prefs, network) ? t("settings.experimental.disabledInSettings") : MAINNET_OFF_COPY.receive}
        </p>
      </>,
      after: null,
    };
  return {
    ready: !address.isError && !!address.data,
    reading: !address.isError && !address.data,
    before: <>
      <h2 id="receive-address-title" className="card-title">{t("receive.platform.title")}</h2>
      {address.isError ? (
        <p className="form-problem" role="alert" data-testid="platform-receive-error">
          {t("receive.platform.loadFailed", { error: errorMessage(address.error) })}
        </p>
      ) : !address.data ? (
        <>
          <div className="receive-qr">
            <QrPlaceholder size={QR_SIDE} testId="platform-receive-loading" label={t("receive.platform.loading")} showLabel />
          </div>
          {!compact && <AddressRoom actions={[t("receive.copyAddress"), ...(device.info.capabilities.share ? [t("receive.share")] : [])]} note={t("receive.platform.warning")} />}
        </>
      ) : (
        <>
          <div className="receive-qr">
            <Qr text={address.data.address} label={t("receive.qr.ofAddress", { address: address.data.address })} testId="platform-receive-qr" />
          </div>
        </>
      )}
    </>,
    after: <>
      {!address.isError && address.data && (compact ? (
        <>
          <AddressCopy address={address.data.address} testId="platform-receive-copy" addressTestId="platform-receive-address" />
          <StatusSlot />
          <div className="receive-primary">
            <ShareButton
              testId="platform-receive-share"
              title={t("receive.platform.title")}
              text={address.data.address}
              primary
            />
          </div>
        </>
      ) : (
        <>
          <p className="address-full" data-testid="platform-receive-address">
            <AddressLine address={address.data.address} />
          </p>
          <div className="card-actions">
            <CopyDashButton variant="tintedBlue" data-testid="platform-receive-copy" text={address.data.address}>
              {t("receive.copyAddress")}
            </CopyDashButton>
            <ShareButton testId="platform-receive-share" title={t("receive.platform.title")} text={address.data.address} />
          </div>
          <p className="receive-note field-hint" data-testid="platform-receive-warning">{t("receive.platform.warning")}</p>
        </>
      ))}
    </>,
  };
}

/** `reading`: the address on show is still being read, so Create's wait is the card's, not a reason of its own. */
function RequestForm({ walletId, network, onCreated, pool, available, reading: addressReading }: { walletId: string; network: NetworkInfo; onCreated: (r: ReceiveRequest) => void; pool: ReceivePool; available: boolean; reading: boolean }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const id = useId();
  const [label, setLabel] = useState("");
  const [amountText, setAmountText] = useState("");
  const [message, setMessage] = useState("");
  const allowed = useUsernameAllowed(walletId);
  // The username choice is offered only to a wallet that has one (its main DashPay name).
  const dashpay = useQuery({ queryKey: keys.dashpayStatus(walletId), queryFn: () => b.dashpayStatus(walletId) });
  const hasUsername = dashpay.data?.kind === "ready";
  const [includeUsername, setIncludeUsername] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  // A phone asks for the amount first on its own keypad; the note (and the username choice) is one
  // optional row that opens its own sheet.
  const compact = useCompact();
  const [noting, setNoting] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const amt = amountText.trim();
  const checked = useDebounced(amt, 300);
  const shown = useDisplay(network);
  const parsed = useQuery({
    queryKey: ["parseAmount", shown.unit, checked],
    queryFn: () => b.parseAmount(checked, shown.unit),
    enabled: checked !== "",
    staleTime: Infinity,
  });
  // While a typed amount is still being read, its other currency is worked out from the keys (never
  // a flash of zero, B-07); the request itself takes the engine's reading.
  const reading = amt !== "" && !(checked === amt && !parsed.isPending);
  const typed = reading ? parseDisplayUnitAmount(amt, shown.unit) : null;
  const lastDuffs = useRef<number | null | undefined>(undefined);
  if (amt === "") lastDuffs.current = undefined;
  else if (!reading) lastDuffs.current = parsed.data;
  const readDuffs = amt === "" ? undefined : !reading ? parsed.data : typed?.kind === "ok" ? typed.duffs : lastDuffs.current;
  // The amount may be typed in fiat (MP-01): the request keeps the duffs it converts to.
  const fiat = useFiatEntry(shown, { text: amountText, setText: setAmountText, duffs: checked !== "" ? parsed.data : undefined, settled: checked === amt });
  // A press the engine refused while the amount was being read is answered in the amount's own line at once.
  const [refused, setRefused] = useState<{ text: string; error: string } | null>(null);
  const amountError =
    fiat.error ??
    (refused?.text === amt ? refused.error : null) ??
    (checked === "" ? null : parsed.data === null ? shown.invalidAmount : parsed.data === 0 ? t("receive.request.amountZero") : null);
  // A phone's amount row says it in one short line (as Send's does); the full sentence stays a screen reader's.
  const amountLine =
    amountError === null
      ? null
      : fiat.error
        ? fiatErrorLine(fiat)
        : refused?.text === amt
          ? refused.error
          : parsed.data === null
            ? t("pay.amountLine.enterInUnit", { unit: shown.name })
            : t("pay.amountLine.enterMoreThanZero");
  // Fiat that is not an amount, or too large, leaves the DASH text empty: never an "any amount"
  // request from a fiat field holding text, nor from a phone's keypad (Create waits for an amount).
  const fiatLeftEmpty = amt === "" && (compact || (fiat.active && fiat.value.trim() !== ""));
  const trezor = useIsTrezor(walletId);
  const waitingUsername = !trezor && pool !== "shielded" && allowed === undefined;
  const free = available && !waitingUsername && !busy && !fiat.error && !fiatLeftEmpty;
  const ready = free && !reading && (amt === "" || (typeof parsed.data === "number" && parsed.data > 0));
  // Create stays as it was while a well-formed amount is read: no grey flash between keys (B-07).
  const tappable = ready || (free && typed?.kind === "ok");

  const clear = () => {
    setLabel("");
    fiat.clear();
    setMessage("");
    setIncludeUsername(null);
    setProblem(null);
  };
  const create = async () => {
    if (!tappable) return;
    setBusy(true);
    setProblem(null);
    try {
      // Tapped while the amount was being read: the engine reads the same text now.
      const duffs = ready ? parsed.data : await client.fetchQuery({ queryKey: ["parseAmount", shown.unit, amt], queryFn: () => b.parseAmount(amt, shown.unit), staleTime: Infinity });
      if (amt !== "" && !(typeof duffs === "number" && duffs > 0)) {
        setRefused({ text: amt, error: duffs === 0 ? t("receive.request.amountZero") : shown.invalidAmount });
        return;
      }
      const amount = amt === "" ? null : duffs || null;
      const named = !trezor && pool !== "shielded" && (includeUsername ?? allowed === true);
      const r = await b.createReceiveRequest(walletId, amount, label.trim() || null, message.trim() || null, named, pool);
      void client.invalidateQueries({ queryKey: keys.receiveAll(walletId) });
      clear();
      onCreated(r);
    } catch (e) {
      setProblem(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className="receive-card card-l1 request-form"
      aria-labelledby={compact ? undefined : `${id}-title`}
      data-testid="request-form"
      onSubmit={(e) => {
        e.preventDefault();
        void create();
      }}
    >
      {!compact && (
        <>
          <h2 id={`${id}-title`} className="card-title">
            {t("receive.request.title")}
          </h2>
          <p className="placeholder-note">{t("receive.request.intro")}</p>
        </>
      )}
      {!compact && (
        <div className="form-field">
          <label htmlFor={`${id}-label`}>{t("receive.request.label")}</label>
          <input id={`${id}-label`} data-testid="request-label" value={label} autoComplete="off" onChange={(e) => setLabel(e.target.value)} />
        </div>
      )}
      {compact ? (
        // A phone: the shared amount row; under it one line held from the first frame, the other
        // currency and its switch as on Send, or in its place what is wrong with the amount.
        <div className="request-amount-row ph-amount-row">
          <label className="form-field ph-amount-track" htmlFor={`${id}-amount`}>
            {t("receive.request.amount", { unit: fiat.unitName })}
            <AmountInput
              id={`${id}-amount`}
              data-testid="request-amount"
              unit={fiat.active ? fiat.currency : drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
              value={fiat.value}
              dock
              data-autofocus
              placeholder={phonePlaceholder(shown, fiat)}
              autoComplete="off"
              aria-invalid={!!amountError}
              aria-describedby={`${id}-amount-said`}
              onValue={fiat.onChange}
            />
          </label>
          {/* No amount is said by the empty field alone: until one is typed the line is the switch, its
              currency named, never a "$0.00". */}
          <div className="ph-amount-sub amount-switch-line" id={`${id}-amount-said`} data-testid="request-amount-line">
            {amountError && amountLine ? (
              <>
                <OneLineRefusal said={amountLine} hidden={amountLine !== amountError} />
                {amountLine !== amountError && <VisuallyHidden>{amountError}</VisuallyHidden>}
                {fiat.unpriced && <FiatToggle entry={fiat} shown={shown} testId="request-amount-toggle" />}
              </>
            ) : fiat.value.trim() === "" ? (
              <FiatToggle entry={fiat} shown={shown} testId="request-amount-toggle" />
            ) : (
              <>
                <FiatSecondary entry={fiat} duffs={readDuffs} testId="request-amount-other" />
                <FiatToggle entry={fiat} shown={shown} testId="request-amount-toggle" />
              </>
            )}
          </div>
        </div>
      ) : (
      <div className="form-field">
        <label htmlFor={`${id}-amount`}>{t("receive.request.amount", { unit: fiat.unitName })}</label>
        <span className="amount-entry">
          <AmountInput
            id={`${id}-amount`}
            data-testid="request-amount"
            unit={fiat.active ? fiat.currency : drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
            value={fiat.value}
            placeholder={t("receive.request.amountPlaceholder")}
            autoComplete="off"
            aria-invalid={!!amountError}
            aria-describedby={amountError ? `${id}-amount-error` : undefined}
            onValue={fiat.onChange}
          />
          <FiatToggle entry={fiat} shown={shown} testId="request-amount-toggle" />
        </span>
        <span className="request-amount-other" data-empty={fiat.value.trim() === "" || undefined}>
          <FiatSecondary entry={fiat} duffs={readDuffs} testId="request-amount-other" />
        </span>
        {amountError && (
          <span id={`${id}-amount-error`} className="field-error">
            {amountError}
          </span>
        )}
      </div>
      )}
      {compact ? (
        <InsetGroup className="ph-group">
          <ActionOnPhone variant="tintedGray" label={t("receive.request.note")} value={message.trim() || undefined} aria-haspopup="dialog" data-testid="request-note" onClick={() => setNoting(true)} />
        </InsetGroup>
      ) : (
        <>
          <div className="form-field">
            <label htmlFor={`${id}-message`}>{t("receive.request.message")}</label>
            <input id={`${id}-message`} data-testid="request-message" value={message} autoComplete="off" onChange={(e) => setMessage(e.target.value)} />
          </div>
          {!trezor && hasUsername && (pool === "shielded" ? (
            <span className="checkbox-row text-secondary">{t("receive.request.private")}</span>
          ) : (
              <label className="checkbox-row">
                <SwitchInput data-testid="request-include-username" disabled={allowed === undefined} checked={includeUsername ?? allowed === true} onChange={(e) => setIncludeUsername(e.target.checked)} />
                {t("receive.request.includeUsername")}
              </label>
            )
          )}
        </>
      )}
      {noting && (
        <Sheet title={t("receive.request.note")} width="small" testId="request-note-sheet" onClose={() => setNoting(false)}>
          <div className="form-stack">
            <div className="form-field">
              <label className="sr-only" htmlFor={`${id}-message`}>
                {t("receive.request.note")}
              </label>
              <input id={`${id}-message`} data-testid="request-message" value={message} autoComplete="off" data-autofocus enterKeyHint="done" aria-describedby={`${id}-message-hint`} onChange={(e) => setMessage(e.target.value)} onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), setNoting(false))} />
              <p className="field-hint" id={`${id}-message-hint`} data-testid="request-message-hint">{t("receive.request.noteHint")}</p>
            </div>
            {!trezor && hasUsername && (pool === "shielded" ? (
              <span className="checkbox-row text-secondary">{t("receive.request.private")}</span>
            ) : (
                <label className="checkbox-row">
                  <SwitchInput data-testid="request-include-username" disabled={allowed === undefined} checked={includeUsername ?? allowed === true} onChange={(e) => setIncludeUsername(e.target.checked)} />
                  {t("receive.request.includeUsername")}
                </label>
              )
            )}
            <div className="sheet-actions">
              <DashButton variant="filledBlue" size="large" data-testid="request-note-done" onClick={() => setNoting(false)}>
                {t("pay.coins.done")}
              </DashButton>
            </div>
          </div>
        </Sheet>
      )}
      {problem && (
        <p className="form-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="card-actions">
        {!compact && (
          <DashButton variant="tintedGray" onClick={clear}>
            {t("receive.request.clear")}
          </DashButton>
        )}
        <DashButton type="submit" variant="filledBlue" size={compact ? "large" : "medium"} data-testid="request-create" data-reading={(available ? waitingUsername : addressReading) || undefined} disabled={!tappable} why={!available ? t("receive.request.unavailable") : waitingUsername ? t("receive.request.loadingUsername") : t("receive.request.enterAmount")}>
          {t("receive.request.create")}
        </DashButton>
      </div>
    </form>
  );
}

function RequestSheet({ walletId, request: read, network, onClose }: { walletId: string; request: ReceiveRequest; network: NetworkInfo; onClose: () => void }) {
  const removing = useRemoveRequest(walletId);
  const t = useT();
  const shown = useDisplay(network);
  // A request's explicit choice overrides the wallet default; legacy requests follow it.
  const allowed = useUsernameAllowed(walletId);
  const request = (read.includeUsername ?? allowed) === true ? read : withoutUsername(read);
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  const title = t("receive.sheet.title");
  const ended = useRequestEnded(walletId)(request);
  const day = useRequestDay();
  return (
    <Sheet title={title} width="medium" testId="request-sheet" onClose={onClose}>
      {ended ? (
        <p className="form-problem" role="status" data-testid="request-ended">
          {t("receive.sheet.ended")}
        </p>
      ) : (
        <div className="request-qr">
          <Qr text={request.uri} label={t("receive.sheet.qrLabel", { address: request.address })} testId="request-qr" />
        </div>
      )}
      <CompactOnly>
        {request.amount !== null && (
          <p className="request-ask" data-testid="request-ask">
            <AmountText text={shown.exact(request.amount)} unitName={shown.name} glyphFactor={0.8} />
            <FiatLine fiat={fiat} duffs={request.amount} hidden={discreet} className="request-ask-fiat" testId="request-ask-fiat" />
          </p>
        )}
        {!ended && (
          <>
            <AddressCopy address={request.address} testId="request-copy-address" addressTestId="request-address-text" />
            <VerifyAddress key={`${walletId}:${request.address}`} walletId={walletId} address={request.address} network={network} />
          </>
        )}
      </CompactOnly>
      <dl className="detail-list card-l1" data-testid="request-facts">
        {ended ? (
          <DetailRow label={t("receive.list.date")} testId="request-date">
            {day(request)}
          </DetailRow>
        ) : (
          <>
            <DetailRow label={t("receive.sheet.link")} testId="request-uri">
              <CopyValue value={request.uri} action={t("receive.sheet.copyLink")} line />
            </DetailRow>
            <DetailRow label={t(`receive.sheet.address.${request.pool}`)} testId="request-address">
              {request.pool === "dash"
                ? <ReceiveAddress request key={`${walletId}:${request.address}`} walletId={walletId} address={request.address} network={network} />
                : <CopyValue value={request.address} action={t("receive.copyAddress")} line />}
            </DetailRow>
          </>
        )}
        {request.amount !== null && (
          <DetailRow label={t("receive.sheet.amount")} testId="request-amount-value">
            <AmountText text={shown.exact(request.amount)} unitName={shown.name} glyph={false} />
          </DetailRow>
        )}
        {request.label && (
          <DetailRow label={t("receive.sheet.label")}>
            <bdi>{request.label}</bdi>
          </DetailRow>
        )}
        {request.message && (
          <DetailRow label={t("receive.sheet.message")}>
            <bdi>{request.message}</bdi>
          </DetailRow>
        )}
        {request.username && (
          <DetailRow label={t("receive.sheet.username")} testId="request-username">
            <bdi className="verbatim">{`@${request.username}`}</bdi>
          </DetailRow>
        )}
      </dl>
      <CompactOnly>
        {removing.problem && (
          <p className="form-problem" role="alert">
            {removing.problem}
          </p>
        )}
        {/* Share, Remove under it: the shared footer of a primary and its secondary (B-39). */}
        <div className="ph-footer request-actions">
          {!ended && (
            <ShareButton
              testId="request-share"
              title={title}
              text={request.uri}
              primary
              label={t("receive.sheet.share")}
              fallback={
                <CopyDashButton variant="filledBlue" data-testid="request-copy-link" text={request.uri}>
                  {t("receive.sheet.copyLink")}
                </CopyDashButton>
              }
            />
          )}
          <DashButton
            variant="plainRed"
            className="request-remove"
            data-testid={`request-remove-${read.id}`}
            onClick={() => void removing.remove(read).then((ok) => {
              if (!ok) return;
              device.haptic("success");
              onClose();
            })}
          >
            {t("receive.sheet.remove")}
          </DashButton>
        </div>
      </CompactOnly>
    </Sheet>
  );
}

/** Whether nobody can pay a request any more, so its address is not given out: Platform pays an address of the old
 * types no more. */
function useRequestEnded(walletId: string) {
  const old = usePlatformAddresses(walletId).data?.oldRecipientsRefused === true;
  return (r: ReceiveRequest) => old && r.pool === "platform";
}

/** The day a request was made, as the list and its sheet say it. */
function useRequestDay() {
  const b = useBackend();
  return (r: ReceiveRequest) => new Date(r.createdAt * 1000).toLocaleDateString(b.locale, { year: "numeric", month: "short", day: "numeric" });
}

/** Removes a stored request; `problem` says why one could not be. */
function useRemoveRequest(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  const [problem, setProblem] = useState<string | null>(null);
  const remove = async (r: ReceiveRequest): Promise<boolean> => {
    setProblem(null);
    try {
      await b.deleteReceiveRequest(walletId, r.id);
      void client.invalidateQueries({ queryKey: keys.receiveRequests(walletId) });
      return true;
    } catch (e) {
      setProblem(errorMessage(e));
      return false;
    }
  };
  return { remove, problem };
}

function RequestList({ walletId, network, onShow }: { walletId: string; network: NetworkInfo; onShow: (r: ReceiveRequest) => void }) {
  const t = useT();
  const requests = useReceiveRequests(walletId);
  const shown = useDisplay(network);
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  const { remove, problem } = useRemoveRequest(walletId);
  const day = useRequestDay();
  const ended = useRequestEnded(walletId);
  const rows = requests.data ?? [];
  return (
    <section className="requests" aria-labelledby="requests-title" data-testid="requests">
      <h2 id="requests-title" className="history-title ph-group-title">
        {t("receive.list.title")}
      </h2>
      {requests.isError ? (
        <p className="form-problem">{t("receive.list.loadFailed", { error: errorMessage(requests.error) })}</p>
      ) : rows.length === 0 ? (
        <>
          {!requests.isPending && (
            <CompactOnly>
              <EmptyArt id="requests" size={48} />
            </CompactOnly>
          )}
          <p className="placeholder-note" data-testid="requests-empty">
            {requests.isPending ? t("receive.list.loading") : t("receive.list.empty")}
          </p>
        </>
      ) : (
        <>
        <CompactOnly>
          <ul className="request-rows card-l1" data-testid="requests-rows">
            {rows.map((r) => (
              <li key={r.id}>
                <button type="button" className="request-row" data-testid={`request-show-${r.id}`} onClick={() => onShow(r)}>
                  <span className="request-row-text">
                    {/* Named by its label or note, the day under it (B-78); a bare request by its day. */}
                    <span className="request-row-title">{r.label || r.message ? <bdi>{r.label || r.message}</bdi> : day(r)}</span>
                    {(r.label || r.message) && (
                      <span className="request-row-note">
                        {day(r)}
                        {r.label && r.message && <> · <bdi>{r.message}</bdi></>}
                      </span>
                    )}
                  </span>
                  <span className="request-row-amount">
                    {r.amount === null ? (
                      <span className="text-secondary">{t("receive.list.anyAmount")}</span>
                    ) : (
                      <>
                        <AmountText text={shown.exact(r.amount)} unitName={shown.name} glyphFactor={0.75} />
                        <FiatLine fiat={fiat} duffs={r.amount} hidden={discreet} className="request-fiat" testId={`request-fiat-${r.id}`} />
                      </>
                    )}
                  </span>
                  <svg className="fold-row-chevron" viewBox="0 0 24 24" aria-hidden="true">
                    <path d="m9 6 6 6-6 6" />
                  </svg>
                </button>
              </li>
            ))}
          </ul>
        </CompactOnly>
        <RegularOnly>
        <div className="card-l1 table-card">
          <table className="data-table" data-testid="requests-table">
            <thead>
              <tr>
                <th scope="col">{t("receive.list.date")}</th>
                <th scope="col">{t("receive.list.label")}</th>
                <th scope="col">{t("receive.list.message")}</th>
                <th scope="col" className="num">
                  {t("receive.list.requested", { unit: shown.name })}
                </th>
                <th scope="col">
                  <span className="sr-only">{t("receive.list.actions")}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.id} data-testid={`request-row-${r.id}`}>
                  <td>{day(r)}</td>
                  <td>
                    {r.label ? <bdi>{r.label}</bdi> : <span className="text-secondary">{t("receive.list.noLabel")}</span>}
                    <div className="field-hint">{t(`receive.selector.${r.pool}`)}</div>
                  </td>
                  <td>{r.message ? <bdi>{r.message}</bdi> : <span className="text-secondary">{t("receive.list.noMessage")}</span>}</td>
                  <td className="num">
                    {r.amount === null ? (
                      <span className="text-secondary">{t("receive.list.noAmount")}</span>
                    ) : (
                      <>
                        <bdi dir="ltr">{shown.exact(r.amount)}</bdi>
                        <FiatLine fiat={fiat} duffs={r.amount} hidden={discreet} className="request-fiat" testId={`request-fiat-${r.id}`} />
                      </>
                    )}
                  </td>
                  <td className="row-actions">
                    <DashButton variant="tintedBlue" size="small" data-testid={`request-show-${r.id}`} onClick={() => onShow(r)}>
                      {t("receive.list.show")}
                    </DashButton>
                    <DashButton variant="plainRed" size="small" data-testid={`request-remove-${r.id}`} aria-label={t("receive.list.removeLabel", { request: r.label || (ended(r) ? day(r) : shortAddress(r.address)) })} onClick={() => void remove(r)}>
                      {t("receive.list.remove")}
                    </DashButton>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        </RegularOnly>
        </>
      )}
      {problem && (
        <p className="form-problem" role="alert">
          {problem}
        </p>
      )}
    </section>
  );
}

const RECEIVE_KINDS = ["dash", "shielded", "platform"] as const;

export function ReceivePage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const [shown, setShown] = useState<ReceiveRequest | null>(null);
  const trezor = useIsTrezor(walletId);
  const fundraiser = useUi((s) => s.fundraiser === "open");
  const [selection, setPool] = useState<ReceivePool>(fundraiser ? "shielded" : "dash");
  useEffect(() => {
    if (fundraiser) setPool("shielded");
  }, [fundraiser]);
  const pool = trezor ? "dash" : selection;
  const platform = usePlatformAddresses(walletId);
  const shielded = useShieldedSyncInfo(walletId);
  const compact = useCompact();
  const cardRef = useRef<HTMLElement>(null);
  const kindEnabled = (option: ReceivePool) => (option === "platform" ? !!platform.data : option === "shielded" ? !!shielded.data?.active : true);
  const availableKinds = RECEIVE_KINDS.filter(kindEnabled);
  useReceiveSwipe(cardRef, {
    enabled: compact && !trezor && availableKinds.length > 1,
    kinds: availableKinds,
    current: pool,
    onSelect: setPool,
  });
  // Every kind is always offered, on a phone too: an empty balance is no reason to hide the way to fill it.
  const selector = (
    <div className={compact ? "segmented receive-selector" : "receive-selector card-l1"} role="group" aria-label={t("receive.selector.label")}>
      {RECEIVE_KINDS.map((option) => (
        <button
          type="button"
          key={option}
          className={compact ? "segment" : undefined}
          aria-pressed={pool === option}
          data-testid={option === "dash" ? "receive-select-dash" : option === "platform" ? "platform-receive-toggle" : "shielded-receive-open"}
          disabled={!kindEnabled(option)}
          onClick={() => setPool(option)}
        >
          {!compact && <PoolIcon pool={option} />}
          {t(`receive.selector.${option}`)}
        </button>
      ))}
    </div>
  );
  const dashContent = useDashReceiveContent(walletId, network);
  const platformOff = addressSendsOff(platform.data);
  const platformContent = usePlatformReceiveContent(walletId, network, pool === "platform", platformOff);
  const shieldedContent = useShieldedReceiveContent(walletId, network, pool === "shielded");
  const shieldedAddress = shieldedContent.address;
  const content = pool === "dash" ? dashContent : pool === "platform" ? platformContent : {
    ready: shieldedAddress !== null,
    reading: shieldedContent.loading,
    before: <>
      <h2 id="receive-address-title" className="card-title">{t("receive.shielded.title")}</h2>
      {!compact && shieldedContent.loading ? (
        <>
          <QrPlaceholder size={QR_SIDE} testId="shielded-receive-loading" label={shieldedContent.loadingLabel} showLabel />
          <AddressRoom address={"0".repeat(shieldedAddressLength(network.kind))} actions={[t("receive.copyAddress"), t("receive.dash.copyLink"), ...(device.info.capabilities.share ? [t("receive.share")] : []), t("receive.dash.newAddress")]}>
            {shieldedContent.scanRoom}
          </AddressRoom>
        </>
      ) : shieldedContent.before}
    </>,
    after: shieldedAddress && (
      <>
        {compact ? (
          // A phone draws the Shielded address as Dash's: whole, a tap copies it, Share under it.
          <>
            <AddressCopy key={shieldedAddress} address={shieldedAddress} testId="shielded-receive-copy" addressTestId="shielded-receive-address-text" />
            <StatusSlot />
            <div className="receive-primary">
              <ShareButton testId="shielded-receive-share" title={t("receive.shielded.title")} text={shieldedAddress} primary />
            </div>
          </>
        ) : (
          <>
            <p className="address-full" data-testid="shielded-receive-address">{shieldedAddress}</p>
            <div className="card-actions">
              <CopyDashButton key={`address-${shieldedAddress}`} variant="tintedBlue" data-testid="shielded-receive-copy" text={shieldedAddress}>
                {t("receive.copyAddress")}
              </CopyDashButton>
              <CopyDashButton key={`link-${shieldedAddress}`} variant="tintedBlue" data-testid="shielded-receive-copy-uri" disabled={!shieldedContent.link} why={t("receive.dash.linkNotReady")} text={shieldedContent.link ?? null}>
                {t("receive.dash.copyLink")}
              </CopyDashButton>
              <ShareButton testId="shielded-receive-share" title={t("receive.shielded.title")} text={shieldedContent.link ?? shieldedAddress} />
              <DashButton variant="tintedBlue" data-testid="shielded-receive-new-address" onClick={() => void shieldedContent.newAddress()}>
                {t("receive.dash.newAddress")}
              </DashButton>
            </div>
          </>
        )}
        {shieldedContent.problem && (
          <p className="form-problem" role="alert">
            {shieldedContent.problem}
          </p>
        )}
        {shieldedContent.scan}
      </>
    ),
  };
  return (
    <Page route="receive">
      {!trezor && selector}
      <div className="receive-columns">
        <section ref={cardRef} className="receive-card card-l1" aria-labelledby="receive-address-title" data-testid={pool === "dash" ? "receive-card" : pool === "platform" ? "platform-receive" : "shielded-receive-section"}>
          {content.before}
          {content.after}
        </section>
        <div className="receive-request" data-testid="receive-request-column">
          <InsetGroup className="ph-group receive-rows" testId="receive-rows">
          <FoldOnPhone title={t("receive.request.phoneTitle")} icon="request" testId="request-fold" disabled={!content.ready}>
            {(close) => (
              <RequestForm
                walletId={walletId}
                network={network}
                pool={pool}
                available={content.ready}
                reading={content.reading}
                onCreated={(r) => {
                  close();
                  setShown(r);
                }}
              />
            )}
          </FoldOnPhone>
          {pool === "dash" && <CompactOnly>{dashContent.rows}</CompactOnly>}
          {pool === "shielded" && shieldedAddress && <CompactOnly><NewAddressRow testId="shielded-receive-new-address" onClick={() => void shieldedContent.newAddress()} /></CompactOnly>}
          </InsetGroup>
        </div>
      </div>
      <RequestList walletId={walletId} network={network} onShow={setShown} />
      {pool === "shielded" && shieldedAddress && <FundraiserRow />}
      {shown && <RequestSheet walletId={walletId} request={shown} network={network} onClose={() => setShown(null)} />}
      {fundraiser && !trezor && <FundraisingSheet key={walletId} walletId={walletId} network={network} onClose={() => ui.set({ fundraiser: null })} />}
    </Page>
  );
}

/** The way to a public fundraiser page, under everything else of the Shielded kind. */
function FundraiserRow() {
  const t = useT();
  return (
    <InsetGroup className="ph-group">
      <button type="button" className="fold-row ph-item ph-row receive-fundraiser card-l1" data-testid="fundraising-open" aria-haspopup="dialog" onClick={() => ui.set({ fundraiser: "open" })}>
        <RowIcon name="flag" />
        <span className="fold-row-text ph-item-title ph-stack">
          <span className="fold-row-title">{t("receive.fundraising.title")}</span>
          <span className="fold-row-note ph-item-note">{t("receive.fundraising.note")}</span>
        </span>
        <Chevron className="fold-row-chevron ph-item-chevron" />
      </button>
    </InsetGroup>
  );
}

/** The OS share sheet for `text`, where the device has one (a phone); `fallback` elsewhere. */
function ShareButton({ testId, title, text, primary = false, label, fallback = null }: { testId: string; title: string; text: string; primary?: boolean; label?: string; fallback?: ReactNode }) {
  const t = useT();
  if (!device.info.capabilities.share) return <>{fallback}</>;
  return (
    <DashButton variant={primary ? "filledBlue" : "tintedBlue"} data-testid={testId} onClick={() => void device.share({ title, text })}>
      {primary && (
        <svg className="receive-share-glyph" viewBox="0 0 20 20" aria-hidden="true">
          <path d="M10 2.75v9.5M6.5 6.25 10 2.75l3.5 3.5M6.5 9H5.75A1.75 1.75 0 0 0 4 10.75v4.5C4 16.22 4.78 17 5.75 17h8.5c.97 0 1.75-.78 1.75-1.75v-4.5C16 9.78 15.22 9 14.25 9h-.75" />
        </svg>
      )}
      {label ?? (primary ? t("receive.shareAddress") : t("receive.share"))}
    </DashButton>
  );
}

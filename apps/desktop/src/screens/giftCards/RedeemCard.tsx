// A bought gift card, ready for the till: the code a cashier scans first and large (the format the
// provider names; for a number alone, or a format not drawn here, Code 128 or a QR of it by a
// two-way switch that starts on the one the instructions mention), then the number, the PIN and
// anything else the provider sent, one line each with a copy icon, a redeem link, and the
// instructions behind "How to use". Tapping the code shows it full screen, black on white, with
// the screen kept awake while it shows.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { GiftBarcode, GiftCardField } from "../../api/generated/types";
import { errorMessage } from "../../api/errorText";
import { useBackend } from "../../api/queries";
import { device } from "../../app/device";
import { DashButton } from "../../components/basics";
import { CopyValue } from "../../components/detail";
import { Sheet } from "../../components/sheet";
import { code128Bars } from "../../explore/barcode";
import { formatLocale, useT } from "../../i18n";
import { drawable, Drawn, giftQrMatrix } from "./Barcode";

export interface RedeemCardProps {
  code: string | null;
  codeLabel: string;
  pin: string | null;
  pinLabel: string;
  claimHost: string | null;
  onOpenClaim?: () => void;
  barcode?: GiftBarcode | null;
  instructions?: string | null;
  /** The web addresses in `instructions`. */
  links?: readonly string[];
  extras?: GiftCardField[];
  /** What a provider adds below the rows (CardsRelay's redeem challenge and its own barcode). */
  children?: ReactNode;
}

type Pick = "code128" | "qr";

const FORMAT_NAMES: Partial<Record<GiftBarcode["format"], string>> = { code39: "Code 39", code93: "Code 93", pdf417: "PDF417", aztec: "Aztec" };

const ABBREVIATIONS = new Set(["pin", "cvv", "cvc", "id", "url", "upc", "ean"]);

/** A provider's label for an extra value, as sent unless it is a bare field name ("expiry_date",
 * "security code", "pin"), which reads as words ("Expiry date", "PIN"). */
export function extraLabel(raw: string): string {
  const label = raw.trim();
  if (!/^[a-z0-9_ -]+$/.test(label)) return label;
  const words = label.replace(/[_-]+/g, " ").replace(/\s+/g, " ").trim().split(" ").map((w) => (ABBREVIATIONS.has(w) ? w.toUpperCase() : w));
  const text = words.join(" ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** What a till takes for a card: the provider's drawable barcode, else the number (or the
 * provider's undrawable content) as Code 128 or QR; `null` when there is nothing to scan. */
export function scannable(code: string | null, barcode: GiftBarcode | null | undefined): { fixed: GiftBarcode } | { value: string; code128: boolean } | null {
  if (drawable(barcode)) return { fixed: barcode };
  const value = (barcode as GiftBarcode | null | undefined)?.content || code;
  if (!value) return null;
  return { value, code128: code128Bars(value) !== null };
}

/** The format the merchant's instructions ask for: a QR when they say so, else the bars. */
export const preferredPick = (instructions: string | null | undefined, code128: boolean): Pick => (!code128 || /\bQR\b/i.test(instructions ?? "") ? "qr" : "code128");

/** How many cashier views are open: the screen goes bright with the first and back with the last,
 * the calls kept in order (a view closed and opened again within one call never ends dim). */
let tillViews = 0;
let tillCalls: Promise<boolean> = Promise.resolve(false);
const tillScreen = (on: boolean) => (tillCalls = tillCalls.then(() => device.screenBright(on)));

/** While the cashier view shows: the screen at full brightness and kept on through the shell, else
 * kept on through the web view's wake lock where it has one. */
function useTillScreen(on: boolean) {
  useEffect(() => {
    if (!on) return;
    let lock: { release(): Promise<void> } | null = null;
    let done = false;
    tillViews += 1;
    void (tillViews === 1 ? tillScreen(true) : tillCalls).then((native) => {
      if (native || done) return;
      const nav = navigator as Navigator & { wakeLock?: { request(type: "screen"): Promise<{ release(): Promise<void> }> } };
      nav.wakeLock?.request("screen").then(
        (l) => (done ? void l.release() : (lock = l)),
        () => undefined,
      );
    });
    return () => {
      done = true;
      tillViews -= 1;
      if (tillViews === 0) void tillScreen(false);
      void lock?.release();
    };
  }, [on]);
}

export function RedeemCard({ code, codeLabel, pin, pinLabel, claimHost, onOpenClaim, barcode, instructions, links = [], extras = [], children }: RedeemCardProps) {
  const t = useT();
  const scan = scannable(code, barcode);
  const [pick, setPick] = useState<Pick>(() => (scan && "value" in scan ? preferredPick(instructions, scan.code128) : "code128"));
  const [full, setFull] = useState(false);
  useTillScreen(full);
  const value = scan && "value" in scan ? scan.value : null;
  // A value too long for a QR code (and so for bars, capped far shorter): nothing to scan; the
  // number still shows.
  const qrFits = useMemo(() => value === null || giftQrMatrix(value) !== null, [value]);
  const twoWays = !!scan && "value" in scan && scan.code128;
  // The provider named a format this app does not draw: the code shown is redrawn from its content.
  const redrawnFrom = barcode && !drawable(barcode) && (barcode as GiftBarcode).content ? (barcode as GiftBarcode).format : null;
  const shown: GiftBarcode | null = !scan || !qrFits ? null : "fixed" in scan ? scan.fixed : { format: scan.code128 ? pick : "qr", content: scan.value };
  return (
    <div className="gift-redeem" data-testid="gift-redeem">
      {shown && (
        <button type="button" className="gift-redeem-code" data-testid="gift-redeem-code" data-format={shown.format} aria-label={t("explore.barcode.show")} onClick={() => setFull(true)}>
          <span className="gift-barcode-paper">
            <Drawn barcode={shown} large={false} />
            {shown.content !== code && <span className="gift-barcode-text">{shown.content}</span>}
          </span>
        </button>
      )}
      {twoWays && (
        <div className="segmented gift-redeem-switch" role="group" aria-label={t("explore.barcode.label")} data-testid="gift-redeem-switch">
          {(["code128", "qr"] as const).map((p) => (
            <button key={p} type="button" className="segment" aria-pressed={pick === p} data-testid={`gift-redeem-${p}`} onClick={() => setPick(p)}>
              {t(p === "qr" ? "giftCards.redeemQr" : "giftCards.redeemBarcode")}
            </button>
          ))}
        </div>
      )}
      {shown && redrawnFrom && (
        <p className="gift-redeem-note" data-testid="gift-redeem-redrawn">
          {FORMAT_NAMES[redrawnFrom] ? t("giftCards.redrawn", { format: FORMAT_NAMES[redrawnFrom]! }) : t("giftCards.redrawnOther")}
        </p>
      )}
      <div className="gift-redeem-rows">
        {code && (
          <div className="gift-redeem-row" data-testid="gift-redeem-number">
            <span className="gift-redeem-label">{codeLabel}</span>
            <CopyValue value={code} label={codeLabel} mono ltr secret />
          </div>
        )}
        {pin && (
          <div className="gift-redeem-row" data-testid="gift-redeem-pin">
            <span className="gift-redeem-label">{pinLabel}</span>
            <CopyValue value={pin} label={pinLabel} mono ltr secret />
          </div>
        )}
        {extras.map((field, i) => (
          <div key={i} className="gift-redeem-row" data-testid="gift-extra-field">
            <span className="gift-redeem-label">{extraLabel(field.label)}</span>
            <CopyValue value={field.value} label={extraLabel(field.label)} mono ltr secret />
          </div>
        ))}
        {claimHost && onOpenClaim && (
          <button type="button" className="gift-redeem-row is-link" data-testid="gift-redeem-online" title={claimHost} onClick={onOpenClaim}>
            <span className="gift-redeem-label">{t("giftCards.redeemOnline")}</span>
            <span className="gift-redeem-chevron" aria-hidden="true">
              ›
            </span>
          </button>
        )}
        {instructions && <TextRow label={t("giftCards.howToUse")} text={instructions} links={links} testId="gift-redeem-how" sheetTestId="gift-instructions" />}
      </div>
      {children}
      {full && shown && (
        <Sheet title={t("explore.barcode.title")} onClose={() => setFull(false)} width="medium" testId="gift-cashier-sheet">
          <div className="gift-cashier">
            <div className="gift-barcode-paper is-large">
              <Drawn barcode={shown} large />
              {shown.content !== code && <span className="gift-barcode-text">{shown.content}</span>}
            </div>
            {(code || pin) && (
              <div className="gift-cashier-rows">
                {code && (
                  <div className="gift-cashier-line" data-testid="gift-cashier-code">
                    <span>{codeLabel}</span>
                    <code dir="ltr">{code}</code>
                  </div>
                )}
                {pin && (
                  <div className="gift-cashier-line" data-testid="gift-cashier-pin">
                    <span>{pinLabel}</span>
                    <code dir="ltr">{pin}</code>
                  </div>
                )}
              </div>
            )}
          </div>
        </Sheet>
      )}
    </div>
  );
}

/** `text` in parts, each of `links` in it a part of its own, but not inside a word or an email address. */
export function linkParts(text: string, links: readonly string[]): { text: string; link: boolean }[] {
  const longestFirst = [...links].sort((a, b) => b.length - a.length);
  const parts: { text: string; link: boolean }[] = [];
  let plain = 0;
  for (let at = 0; at < text.length; ) {
    const link = /[\w/.@-]/.test(text.charAt(at - 1)) ? undefined : longestFirst.find((l) => text.startsWith(l, at));
    if (!link) {
      at += 1;
      continue;
    }
    if (at > plain) parts.push({ text: text.slice(plain, at), link: false });
    parts.push({ text: link, link: true });
    plain = at += link.length;
  }
  if (plain < text.length) parts.push({ text: text.slice(plain), link: false });
  return parts;
}

/** A seller's text; its web addresses open in the browser. */
function SellerText({ text, links }: { text: string; links: readonly string[] }) {
  const t = useT();
  const b = useBackend();
  const [problem, setProblem] = useState<string | null>(null);
  const giftCardOpenLink = (link: string) => {
    setProblem(null);
    void b.giftCardOpenLink(link).catch((e: unknown) => setProblem(errorMessage(e, t("errors.app.browser_open"))));
  };
  return (
    <>
      <p className="sheet-text gift-redeem-instructions" dir="auto">
        {linkParts(text, links).map((part, i) =>
          part.link ? (
            <span
              key={i}
              role="link"
              tabIndex={0}
              className="gift-text-link"
              data-testid="gift-text-link"
              onClick={() => giftCardOpenLink(part.text)}
              onKeyDown={(e) => e.key === "Enter" && !e.repeat && giftCardOpenLink(part.text)}
            >
              <bdi dir="ltr">{part.text}</bdi>
            </span>
          ) : (
            part.text
          ),
        )}
      </p>
      {problem && (
        <p className="form-problem" role="alert">
          {problem}
        </p>
      )}
    </>
  );
}

/** A long text a seller gives for a card (how to use it, its terms), behind a row that opens it. */
export function TextRow({ label, text, links, testId, sheetTestId }: { label: string; text: string; links: readonly string[]; testId: string; sheetTestId: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="gift-redeem-row is-link" data-testid={testId} aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <span className="gift-redeem-label">{label}</span>
        <span className="gift-redeem-chevron" aria-hidden="true">
          ›
        </span>
      </button>
      {open && (
        <Sheet title={label} onClose={() => setOpen(false)} width="small" testId={sheetTestId}>
          <SellerText text={text} links={links} />
        </Sheet>
      )}
    </>
  );
}

/** The order's own facts, out of the way: one "Details" row that opens its id (one line, copy)
 * and what the order allows (delete). */
export function OrderDetails({ orderId, children }: { orderId: string; children?: ReactNode }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="gift-redeem-row is-link gift-order-details" data-testid="gift-order-details" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <span className="gift-redeem-label">{t("giftCards.details")}</span>
        <span className="gift-redeem-chevron" aria-hidden="true">
          ›
        </span>
      </button>
      {open && (
        <Sheet title={t("giftCards.details")} onClose={() => setOpen(false)} width="small" testId="gift-order-details-sheet">
          <div className="gift-order-details-body">
            <div className="gift-redeem-row" data-testid="gift-order-id">
              <span className="gift-redeem-label">{t("giftCards.orderId")}</span>
              <CopyValue value={orderId} label={t("giftCards.orderId")} mono line />
            </div>
            {children}
          </div>
        </Sheet>
      )}
    </>
  );
}

/** The one way on from an order that can't be paid: a new price for its merchant, else Stores to
 * choose another, when the catalog no longer has it. */
export function OrderNextStep({
  merchantKey,
  label,
  onBuyAgain,
  onOtherStore,
  testId,
}: {
  merchantKey: string | undefined;
  label: string;
  onBuyAgain: (merchantKey: string) => void;
  onOtherStore?: () => void;
  testId?: string;
}) {
  const t = useT();
  if (merchantKey)
    return (
      <DashButton variant="tintedBlue" size="small" className="gift-cta-full" data-testid={testId} onClick={() => onBuyAgain(merchantKey)}>
        {label}
      </DashButton>
    );
  if (!onOtherStore) return null;
  return (
    <DashButton variant="tintedBlue" size="small" className="gift-cta-full" data-testid="gift-other-store" onClick={onOtherStore}>
      {t("giftCards.otherStore")}
    </DashButton>
  );
}

/** A provider's expiry as a date in the reader's format when it reads as one, else as written. */
export function expiryText(raw: string): string {
  const at = /^\d{4}-\d{2}-\d{2}/.test(raw) ? new Date(raw) : null;
  return at && !Number.isNaN(at.getTime()) ? at.toLocaleDateString(formatLocale(undefined), { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" }) : raw;
}

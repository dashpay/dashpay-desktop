import { useId, useRef, useState, type FormEvent } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { walletNamePart } from "../../components/walletName";
import { WalletRecipients, type WalletRecipient } from "./WalletRecipients";
import { summaryMark } from "../../components/stepSummary";
import type { MarketplaceName, NetworkInfo } from "../../api/generated/types";
import { creditsToDuffs, creditsToDuffsUp, CREDITS_PER_DUFF } from "../../api/pending";
import { hasCode } from "../../api/backend";
import { keys, useBackend, useWallets } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useStillOpen } from "../../app/stillOpen";
import { BASE58_ID, IDENTITIES_COPY } from "../../dashpay/identities";
import type { MarketplaceTrade, TradeKind } from "../../dashpay/marketplaceTrade";
import { phraseWallet } from "../../format/accounts";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { typedAmount } from "../../format/typedAmount";

interface SheetProps {
  trade: MarketplaceTrade;
  name: MarketplaceName;
  network: NetworkInfo;
  onClose: () => void;
}

/** The refusal of this sheet's own action, said inside it; a success closes the sheet. */
function Problem({ trade, kind, id }: { trade: MarketplaceTrade; kind: TradeKind; id: string }) {
  const outcome = trade.outcome;
  if (!outcome || outcome.ok || outcome.kind !== kind) return null;
  return (
    <p id={id} className="form-problem" role="alert" data-testid="marketplace-trade-problem">
      {outcome.text}
    </p>
  );
}

function useRun(trade: MarketplaceTrade, onClose: () => void) {
  useModel(trade);
  return async (act: () => Promise<{ ok: boolean } | null>) => {
    trade.clear();
    const outcome = await act();
    if (outcome?.ok) onClose();
  };
}

export function BuySheet({ trade, name, network, onClose }: SheetProps) {
  const t = useT();
  const fmt = useDisplay(network);
  const run = useRun(trade, onClose);
  const problem = useId();
  const price = `${fmt.exact(creditsToDuffsUp(name.price ?? "0"))} ${fmt.name}`;
  return (
    <Sheet title={<span className="verbatim">{t("marketplace.buy.title", { name: name.label })}</span>} width="small" testId="marketplace-buy-sheet" grants={trade.grants} closable={!trade.busy} onClose={onClose}>
      <p className="sheet-text verbatim" {...summaryMark(t("components.pinStep.buy", { amount: price }), name.label)}>{t("marketplace.buy.text", { name: name.label, price })}</p>
      <p className="sheet-text">{t("marketplace.buy.fee")}</p>
      <Problem trade={trade} kind="buy" id={problem} />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" onClick={onClose} disabled={trade.busy}>
          {t("marketplace.cancel")}
        </DashButton>
        <DashButton variant="filledBlue" data-testid="marketplace-buy-confirm" arm disabled={trade.busy} aria-describedby={problem} onClick={() => void run(() => trade.buy(name))}>
          {t("marketplace.action.buy", { price })}
        </DashButton>
      </div>
    </Sheet>
  );
}

export function ListSheet({ trade, name, network, onClose }: SheetProps) {
  const t = useT();
  const b = useBackend();
  const fmt = useDisplay(network);
  const run = useRun(trade, onClose);
  const id = useId();
  const [text, setText] = useState("");
  const [invalid, setInvalid] = useState(false);
  // The price as submitted, held until its listing settles: the field takes no edit meanwhile, and
  // the PIN step names that price, never one typed after it.
  const [sent, setSent] = useState<string | null>(null);
  const listed = name.price !== null;
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (sent !== null) return;
    const price = text.trim();
    setSent(price);
    // What this press named, taken before the price is read.
    const named = trade.grants.pressed();
    try {
      const duffs = await b.parseAmount(price, fmt.unit).catch(() => null);
      if (typeof duffs !== "number" || duffs <= 0) return setInvalid(true);
      const credits = (BigInt(duffs) * CREDITS_PER_DUFF).toString();
      await run(() => trade.list(name, credits, named));
    } finally {
      setSent(null);
    }
  };
  return (
    <Sheet
      title={<span className="verbatim">{t(listed ? "marketplace.list.changeTitle" : "marketplace.list.title", { name: name.label })}</span>}
      width="small"
      testId="marketplace-list-sheet"
      grants={trade.grants}
      closable={!trade.busy}
      onClose={onClose}
    >
      <form className="pay-form" onSubmit={(e) => void submit(e)}>
        <p className="sheet-text" {...summaryMark(t("components.pinStep.list", { amount: `${typedAmount(sent ?? text.trim()) ?? text.trim()} ${fmt.name}` }), name.label)}>{t("marketplace.list.text")}</p>
        {listed && (
          <p className="sheet-text" data-testid="marketplace-list-current">
            {t("marketplace.list.current", { price: `${fmt.exact(creditsToDuffs(name.price!))} ${fmt.name}` })}
          </p>
        )}
        <div className="form-field">
          <label htmlFor={id}>{t("marketplace.list.field", { unit: fmt.name })}</label>
          <input
            id={id}
            inputMode="decimal"
            data-testid="marketplace-list-price"
            data-autofocus
            value={text}
            readOnly={sent !== null}
            aria-invalid={invalid ? true : undefined}
            aria-describedby={invalid ? `${id}-invalid` : `${id}-problem`}
            onChange={(e) => {
              setText(e.target.value);
              setInvalid(false);
            }}
          />
        </div>
        {invalid && (
          <p id={`${id}-invalid`} className="form-problem" role="alert" data-testid="marketplace-list-invalid">
            {t("marketplace.list.invalid")}
          </p>
        )}
        <Problem trade={trade} kind="list" id={`${id}-problem`} />
        <div className="sheet-actions">
          <DashButton variant="tintedGray" type="button" onClick={onClose} disabled={trade.busy}>
            {t("marketplace.cancel")}
          </DashButton>
          <DashButton variant="filledBlue" type="submit" data-testid="marketplace-list-confirm" arm disabled={trade.busy || !text.trim()}>
            {t(listed ? "marketplace.list.change" : "marketplace.action.list")}
          </DashButton>
        </div>
      </form>
    </Sheet>
  );
}

export function DelistSheet({ trade, name, onClose }: SheetProps) {
  const t = useT();
  const run = useRun(trade, onClose);
  const problem = useId();
  return (
    <Sheet title={<span className="verbatim">{t("marketplace.delist.title", { name: name.label })}</span>} width="small" testId="marketplace-delist-sheet" grants={trade.grants} closable={!trade.busy} onClose={onClose}>
      <p className="sheet-text verbatim" {...summaryMark(t("components.pinStep.delist"), name.label)}>{t("marketplace.delist.text", { name: name.label })}</p>
      <Problem trade={trade} kind="delist" id={problem} />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" onClick={onClose} disabled={trade.busy}>
          {t("marketplace.cancel")}
        </DashButton>
        <DashButton variant="filledBlue" data-testid="marketplace-delist-confirm" arm disabled={trade.busy} aria-describedby={problem} onClick={() => void run(() => trade.delist(name))}>
          {t("marketplace.action.delist")}
        </DashButton>
      </div>
    </Sheet>
  );
}

interface Recipient {
  identity: string;
  username: string | null;
  wallet?: WalletRecipient;
  /** It belongs to another account of the wallet. */
  linked: boolean;
}

/** `last`: the name is the identity's only one, and the confirmation says what giving it away leaves.
 * `after`: where focus goes once the name is given, for an opener that leaves with the name (its row). */
export function TransferSheet({
  trade,
  name,
  onClose,
  walletId,
  identity,
  last = false,
  after,
}: Pick<SheetProps, "trade" | "onClose"> & { name: Pick<MarketplaceName, "label">; walletId: string; identity: string; last?: boolean; after?: () => HTMLElement | null }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const wallets = useWallets().data;
  const [recipient, setRecipient] = useState<Recipient | null>(null);
  const given = useRef(false);
  const run = useRun(trade, () => {
    given.current = true;
    const wallet = recipient?.wallet;
    if (wallet && wallet.walletId !== walletId) {
      void b.refreshUsernames(wallet.walletId, wallet.identity).then(
        () => client.invalidateQueries({ queryKey: keys.identities(wallet.walletId) }),
        () => undefined,
      );
    }
    onClose();
  });
  const returnFocus = () => (given.current ? (after?.() ?? null) : null);
  const id = useId();
  const [text, setText] = useState("");
  const [finding, setFinding] = useState<string | null>(null);
  const [notFound, setNotFound] = useState<string | null>(null);
  // A read the user left behind (the sheet closed) starts nothing more.
  const open = useStillOpen();

  // Platform checks neither that a recipient exists nor who a username points at now, and a
  // transfer cannot be taken back: the recipient must be an identity Platform proves, and a
  // username must still be owned by the identity it resolves to.
  const find = async (wallet?: WalletRecipient) => {
    if (finding !== null) return;
    const typed = wallet?.identity ?? text.trim().replace(/^@/, "");
    if (wallet) setText("");
    setNotFound(null);
    setFinding(typed);
    try {
      const found = await b.identityFind(walletId, typed);
      if (!open.current) return;
      if (!found) return setNotFound(t(BASE58_ID.test(typed) ? "marketplace.transfer.idNotFound" : "marketplace.transfer.notFound", { name: typed }));
      if (found.unverified || (wallet && found.identity !== wallet.identity)) return setNotFound(t("marketplace.transfer.unverified"));
      if (found.identity === identity) return setNotFound(t("marketplace.transfer.self"));
      const label = found.foundBy.kind === "name" ? found.foundBy.label : null;
      if (label !== null) {
        const owner = (await b.marketplaceNameState(walletId, label))?.ownerId;
        if (!open.current) return;
        if (owner !== found.identity) return setNotFound(t("marketplace.transfer.changedHands", { name: label }));
      }
      const from = wallets?.find((w) => w.walletId === walletId);
      const siblings = (wallets ?? []).filter((w) => from && w !== from && phraseWallet(w) === phraseWallet(from));
      const theirs = await Promise.all(siblings.map((w) => b.identities(w.walletId).catch(() => [])));
      if (!open.current) return;
      setRecipient({ identity: found.identity, username: label, wallet, linked: theirs.flat().some((i) => i.identity === found.identity) });
    } catch (err) {
      setNotFound(hasCode(err, "invalid_argument") ? t("marketplace.transfer.notFound", { name: typed }) : hasCode(err, "platform.timeout") ? t("common.tookTooLong") : t("marketplace.errors.platform"));
    } finally {
      setFinding(null);
    }
  };

  if (recipient) {
    const who = recipient.username ? `@${recipient.username}` : recipient.identity;
    return (
      <Sheet title={<span className="verbatim">{t("marketplace.transfer.title", { name: name.label })}</span>} width="small" testId="marketplace-transfer-sheet" grants={trade.grants} closable={!trade.busy} onClose={onClose} returnFocus={returnFocus} focusKey="confirm">
        <p className="sheet-text verbatim" {...summaryMark(t("components.pinStep.transferName"), t("components.pinStep.nameTo", { name: name.label, who }))}>
          {recipient.wallet
            ? t.rich("marketplace.transfer.confirm", { name: name.label, who: walletNamePart(recipient.wallet.name) })
            : t("marketplace.transfer.confirm", { name: name.label, who })}
        </p>
        {recipient.wallet && <span className="field-hint">{IDENTITIES_COPY.index(recipient.wallet.index)}</span>}
        {(recipient.username || recipient.wallet) && (
          <p className="sheet-text mono" data-testid="marketplace-transfer-recipient-id">
            {recipient.identity}
          </p>
        )}
        <p className="sheet-warning">
          {last && <span data-testid="marketplace-transfer-last">{t("marketplace.transfer.last")} </span>}
          {t("marketplace.transfer.final")}
        </p>
        {recipient.linked && (
          <p className="sheet-warning" data-testid="marketplace-transfer-linked">
            {t("accounts.linkedTransfer")}
          </p>
        )}
        <Problem trade={trade} kind="transfer" id={`${id}-problem`} />
        <div className="sheet-actions">
          <DashButton
            variant="tintedGray"
            onClick={() => {
              trade.clear();
              setRecipient(null);
            }}
            disabled={trade.busy}
          >
            {t("marketplace.back")}
          </DashButton>
          <DashButton variant="filledBlue" data-testid="marketplace-transfer-confirm" arm disabled={trade.busy} onClick={() => void run(() => trade.transfer(name, recipient.identity))}>
            {t("marketplace.action.transfer")}
          </DashButton>
        </div>
      </Sheet>
    );
  }
  return (
    <Sheet title={<span className="verbatim">{t("marketplace.transfer.title", { name: name.label })}</span>} width="small" testId="marketplace-transfer-sheet" onClose={onClose} returnFocus={returnFocus}>
      <form className="pay-form" onSubmit={(e) => { e.preventDefault(); void find(); }}>
        <p className="sheet-text">{t("marketplace.transfer.text")}</p>
        <WalletRecipients owner={identity} finding={finding} onPick={find} />
        <div className="form-field">
          <label htmlFor={id}>{t("marketplace.transfer.field")}</label>
          <input
            id={id}
            className="verbatim"
            data-testid="marketplace-transfer-recipient"
            data-autofocus
            value={text}
            readOnly={finding !== null}
            autoComplete="off"
            spellCheck={false}
            aria-invalid={notFound && text ? true : undefined}
            aria-describedby={notFound ? `${id}-not-found` : undefined}
            onChange={(e) => {
              setText(e.target.value);
              setNotFound(null);
            }}
          />
        </div>
        {notFound && (
          <p id={`${id}-not-found`} className="form-problem" role="alert" data-testid="marketplace-transfer-not-found">
            {notFound}
          </p>
        )}
        <div className="sheet-actions">
          <DashButton variant="tintedGray" type="button" onClick={onClose}>
            {t("marketplace.cancel")}
          </DashButton>
          <DashButton variant="filledBlue" type="submit" data-testid="marketplace-transfer-next" disabled={finding !== null || !text.trim()}>
            {t("marketplace.transfer.next")}
          </DashButton>
        </div>
      </form>
    </Sheet>
  );
}

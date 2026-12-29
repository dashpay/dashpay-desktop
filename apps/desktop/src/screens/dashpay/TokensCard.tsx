import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useIdentityList } from "../../dashpay/identityQueries";
import { useDisplay } from "../../format/display";
import { useUi } from "../../app/ui";
import { useCompact } from "../../app/layout";
import { figureBreak } from "./figureBreak";
import { TokenField, TokenSendSheet } from "./TokenSendSheet";
import type { NetworkInfo, TokenBalance, TokenTransfer } from "../../api/generated/types";
import { DashButton } from "../../components/basics";
import { ActionOnPhone, ChoiceOnPhone } from "../../components/adaptive";
import { AddressLine, measureIn } from "../../components/AddressLine";
import { CopyValue, DetailRow, middleTruncate } from "../../components/detail";
import { DetailsSheet } from "../../components/DetailsSheet";
import { Sheet } from "../../components/sheet";
import { showToast } from "../../components/toast";
import { Leaving, markRemoved, unmarkRemoved, useLeavingRows } from "../../components/leavingRows";
import { addErrorText, addProblem, feeInDash, amountSeparators, balanceText, formatTokenAmount, MAX_TOKEN_TRANSFERS, rowName, tokenName, useAddToken, useLeaveAdd, useRemoveToken, useTokenBalances, useTokenHistory, type TokenAddRequest } from "../../dashpay/tokens";
import { localId } from "../../app/localId";
import { useKeysFirst } from "../../app/useKeysFirst";
import { useT } from "../../i18n";
import { useBackend } from "../../api/queries";
export interface TokenShow {
  discreet: boolean;
  masked: string;
  date: (secs: number) => string;
  /** A Platform fee in the user's Dash display unit. */
  credits: (credits: string) => string;
}

/** The list a token the user removed is marked in, for its row to collapse (components/leavingRows.tsx). */
const REMOVED_TOKENS = "tokens";

export function WalletTokens({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <DashButton variant="tintedBlue" size="small" data-testid="pay-tokens" onClick={() => setOpen(true)}>
        {t("tokens.pay")}
      </DashButton>
      {open && <WalletTokensSheet key={walletId} walletId={walletId} network={network} onClose={() => setOpen(false)} />}
    </>
  );
}

export function WalletTokensSheet({ walletId, network, onClose }: { walletId: string; network: NetworkInfo; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const [selected, setSelected] = useState<string>();
  const list = useIdentityList(walletId);
  const identities = list.data ?? [];
  const current = identities.find((i) => i.identity === selected) ?? identities.find((i) => i.isMain) ?? identities[0];
  const identity = current?.identity ?? null;
  const date = (secs: number) => new Date(secs * 1000).toLocaleDateString(b.locale, { year: "numeric", month: "short", day: "numeric" });
  return (
    <Sheet title={t("tokens.title")} width="medium" testId="wallet-tokens" onClose={onClose}>
      {list.isError && !list.data ? (
        <TokensRetry danger text={t("tokens.identitiesError")} testId="wallet-tokens-identities-error" retryTestId="wallet-tokens-identities-retry" onRetry={() => void list.refetch()} />
      ) : list.isPending ? (
        <p className="profile-credits-line" role="status">{t("tokens.loading")}</p>
      ) : (
        <>
          {identities.length > 1 && (
            <PhoneGroup className="tokens-identity">
              <ChoiceOnPhone
                title={t("tokens.detail.sendSheet.identity")}
                choices={identities.map((i) => ({ value: i.identity, label: i.mainName ?? middleTruncate(i.identity) }))}
                current={identity ?? ""}
                onPick={setSelected}
                testId="wallet-tokens-identity"
              >
                <label className="form-field">{t("tokens.detail.sendSheet.identity")}
                  <select value={identity ?? ""} onChange={(e) => setSelected(e.target.value)}>
                    {identities.map((i) => <option key={i.identity} value={i.identity}>{i.mainName ?? middleTruncate(i.identity)}</option>)}
                  </select>
                </label>
              </ChoiceOnPhone>
            </PhoneGroup>
          )}
          <TokensCard key={identity} walletId={walletId} identity={identity} show={{ discreet, masked: shown.masked(), date, credits: feeInDash(shown, discreet) }} embedded />
        </>
      )}
    </Sheet>
  );
}

export function TokensCard({ walletId, identity, show, embedded = false }: { walletId: string; identity: string | null; show: TokenShow; embedded?: boolean }) {
  const t = useT();
  const id = useId();
  const read = useTokenBalances(walletId, identity);
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [sendActive, setSendActive] = useState(false);
  const lastOpened = useRef<TokenBalance | null>(null);
  const now = useRef({ open, sendActive });
  now.current = { open, sendActive };
  const closeSheet = () => {
    setSendActive(false);
    lastOpened.current = null;
    setOpen(null);
  };
  const rows = read.data ?? [];
  const liveOpened = open ? (rows.find((r) => r.tokenId === open) ?? null) : null;
  if (liveOpened) lastOpened.current = liveOpened;
  const opened = liveOpened ?? (open && sendActive ? lastOpened.current : null);
  const compact = useCompact();
  const known = read.data !== undefined;
  // The last token gives its place to "no tokens" at once, as before: nothing moves.
  const leaving = useLeavingRows(REMOVED_TOKENS, rows, (r) => r.tokenId, { when: () => rows.length > 0 });
  const empty = (compact ? known : read.isSuccess) && rows.length === 0 && (
    <div className={compact ? "ph-item tokens-empty" : "tokens-empty"} data-testid="tokens-empty">
      <p className={compact ? "ph-item-title" : "profile-row-title"}>{t("tokens.empty")}</p>
    </div>
  );
  const list = leaving.shown.length > 0 && (
    <ul className="tokens-list" data-testid="tokens-list">
      {leaving.shown.map(({ row: r, key, leaving: going }) => (
        <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
          {(leave) => (
        <li {...leave}>
          <button type="button" className={compact ? "tokens-row ph-item" : "tokens-row"} data-testid="tokens-row" data-token={r.tokenId} data-unreadable={r.token === null || undefined} aria-label={t("tokens.open", { name: rowName(r) })} onClick={() => setOpen(r.tokenId)}>
            <span className={compact ? "tokens-row-name ph-item-title" : "tokens-row-name"}>
              <bdi>{rowName(r)}</bdi>
            </span>
            <span className="tokens-balances">
              {r.token?.hasShieldedPool && <span>{t("tokens.detail.sendSheet.shielded")} <bdi data-testid="tokens-shielded-balance" dir="ltr">{balanceText({ ...r, balance: r.shieldedBalance }, show.discreet, show.masked)}</bdi></span>}
              {(identity || !r.token) && <span>{r.token && t("tokens.detail.sendSheet.identity")} <bdi className="tokens-row-balance" data-testid="tokens-row-balance" data-unproved={r.balance === null || undefined} dir="ltr">{balanceText(r, show.discreet, show.masked)}</bdi></span>}
              {!identity && r.token && !r.token.hasShieldedPool && <span>{t("tokens.identityOnly")}</span>}
            </span>
          </button>
        </li>
          )}
        </Leaving>
      ))}
    </ul>
  );
  return (
    <section className={embedded ? "profile-tokens" : "card-l1 profile-tokens"} data-testid="profile-tokens" data-state={read.isPending ? "loading" : read.isError ? "error" : rows.length === 0 ? "empty" : "ready"} aria-labelledby={embedded ? undefined : `${id}-title`}>
      {!embedded && <h2 className="card-title" id={`${id}-title`}>
        {t("tokens.title")}
      </h2>}
      {compact ? (
        <>
          {read.isError && <TokensRetry text={t("tokens.error")} testId="tokens-error" retryTestId="tokens-retry" onRetry={() => void read.refetch()} />}
          {(known || !read.isError) && (
          <div className="ph-group tokens-group" data-testid="tokens-group">
            {read.isPending && (
              <p className="ph-item tokens-note" role="status">
                {t("tokens.loading")}
              </p>
            )}
            {empty}
            {list}
            <ActionOnPhone variant="tintedBlue" link chevron={false} data-testid="tokens-add" disabled={!known} onClick={() => setAdding(true)}>
              {t("tokens.add")}
            </ActionOnPhone>
          </div>
          )}
        </>
      ) : (
        <>
          {read.isPending && (
            <p className="profile-credits-line" role="status">
              {t("tokens.loading")}
            </p>
          )}
          {read.isError && (
            <div className="profile-row" data-testid="tokens-error">
              <p className="profile-credits-line" role="alert">
                {t("tokens.error")}
              </p>
              <DashButton variant="tintedGray" size="small" data-testid="tokens-retry" onClick={() => void read.refetch()}>
                {t("tokens.retry")}
              </DashButton>
            </div>
          )}
          {empty}
          {list}
          <div className="profile-credits-actions">
            <DashButton variant="tintedBlue" data-testid="tokens-add" disabled={!read.isSuccess} onClick={() => setAdding(true)}>
              {t("tokens.add")}
            </DashButton>
          </div>
        </>
      )}
      {opened && (
        <TokenSheet
          walletId={walletId}
          identity={identity}
          row={opened}
          rowGone={liveOpened === null}
          show={show}
          onSendActive={setSendActive}
          onClose={closeSheet}
          // A removal that ends once another token's sheet is open, or a send runs in this one, leaves it.
          onRemoved={(token) => now.current.open === token && !now.current.sendActive && closeSheet()}
        />
      )}
      {adding && <AddTokenSheet walletId={walletId} rows={rows} onClose={() => setAdding(false)} />}
    </section>
  );
}

function PhoneGroup({ children, className }: { children: ReactNode; className?: string }) {
  if (!useCompact()) return <>{children}</>;
  return <div className={className ? `ph-group ${className}` : "ph-group"}>{children}</div>;
}

function TokensRetry({ text, testId, retryTestId, onRetry, danger = false }: { text: string; testId: string; retryTestId: string; onRetry: () => void; danger?: boolean }) {
  const t = useT();
  const compact = useCompact();
  return (
    <div className="tokens-retry" data-testid={testId}>
      <p className={danger && !compact ? "form-problem" : "profile-credits-line"} role="alert">{text}</p>
      <DashButton variant="tintedBlue" size={compact ? "large" : "small"} data-testid={retryTestId} onClick={onRetry}>
        {t("tokens.retry")}
      </DashButton>
    </div>
  );
}

function TransferRow({ transfer, decimals, show }: { transfer: TokenTransfer; decimals: number; show: TokenShow }) {
  const t = useT();
  const compact = useCompact();
  const sent = transfer.direction === "sent";
  const who = middleTruncate(transfer.counterparty);
  const amount = show.discreet ? show.masked : `${sent ? "−" : "+"}${formatTokenAmount(transfer.amount, decimals)}`;
  return (
    <li className={compact ? "tokens-transfer ph-item" : "tokens-transfer"} data-testid="tokens-transfer" data-direction={transfer.direction}>
      <span className="tokens-transfer-main">
        <span className="profile-row-title">{sent ? t("tokens.detail.sent") : t("tokens.detail.received")}</span>
        <span className="profile-credits-line">
          {compact ? (
            <AddressLine address={transfer.counterparty} mono />
          ) : (
            <bdi dir="ltr" className="mono">
              {sent ? t("tokens.detail.to", { who }) : t("tokens.detail.from", { who })}
            </bdi>
          )}
        </span>
        {transfer.publicNote && !show.discreet && <span className="profile-credits-line">{t("tokens.detail.note", { note: transfer.publicNote })}</span>}
      </span>
      <span className="tokens-transfer-side">
        <bdi dir="ltr" className="tokens-transfer-amount" data-sent={sent || undefined}>
          {amount}
        </bdi>
        <span className="profile-credits-line">{transfer.createdAtMs === null ? t("tokens.detail.noDate") : show.date(Math.floor(transfer.createdAtMs / 1000))}</span>
      </span>
    </li>
  );
}

function TokenTransfers({ history, decimals, show }: { history: ReturnType<typeof useTokenHistory>; decimals: number; show: TokenShow }) {
  const t = useT();
  const compact = useCompact();
  const transfers = history.data?.transfers ?? [];
  const line = compact ? "profile-credits-line ph-group-footer" : "profile-credits-line";
  return (
    <>
      <h3 className={compact ? "tokens-history-title ph-group-title" : "tokens-history-title"}>{t("tokens.detail.history")}</h3>
      <div className="tokens-history" data-testid="token-history" data-state={history.isPending ? "loading" : history.isError ? "error" : !history.data?.kept ? "notKept" : transfers.length === 0 ? "empty" : "ready"}>
        {history.isPending && (
          <p className={line} role="status">
            {t("tokens.detail.historyLoading")}
          </p>
        )}
        {history.isError && (
          <div className="profile-row-actions">
            <p className={line} role="alert">
              {t("tokens.detail.historyError")}
            </p>
            <DashButton variant="tintedGray" size="small" data-testid="token-history-retry" onClick={() => void history.refetch()}>
              {t("tokens.retry")}
            </DashButton>
          </div>
        )}
        {history.data && !history.data.kept && <p className={line}>{t("tokens.detail.historyNotKept")}</p>}
        {history.data?.kept && transfers.length === 0 && <p className={line}>{t("tokens.detail.historyNone")}</p>}
        {transfers.length > 0 && (
          <ul className={compact ? "tokens-transfers ph-group" : "tokens-transfers"}>
            {transfers.map((tr) => (
              <TransferRow key={tr.id} transfer={tr} decimals={decimals} show={show} />
            ))}
          </ul>
        )}
        {transfers.length >= MAX_TOKEN_TRANSFERS && <p className={line}>{t("tokens.detail.historyLimit", { count: MAX_TOKEN_TRANSFERS })}</p>}
      </div>
    </>
  );
}

/** A balance on a phone: on one line when it fits its row, else on two at the break `figureBreak`
 * picks, else wrapped wherever it must; never cut. */
function Figure({ text }: { text: string }) {
  const ref = useRef<HTMLElement>(null);
  const [at, setAt] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    let live = true;
    const fit = () => {
      if (live) setAt(figureBreak(text, el.clientWidth + 0.5, measureIn(el), amountSeparators()));
    };
    fit();
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
    sizes?.observe(el);
    void document.fonts?.ready.then(fit);
    return () => {
      live = false;
      sizes?.disconnect();
    };
  }, [text]);
  return (
    <bdi ref={ref} dir="ltr" className="tokens-fact-figure">
      {at === null ? (
        text
      ) : (
        <>
          {text.slice(0, at)}
          <br />
          {text.slice(at)}
        </>
      )}
    </bdi>
  );
}

function TokenFact({ label, testId, figure }: { label: string; testId?: string; figure: string }) {
  if (!useCompact()) {
    return (
      <DetailRow label={label} testId={testId}>
        <bdi dir="ltr">{figure}</bdi>
      </DetailRow>
    );
  }
  return (
    <div className="ph-item tokens-fact" data-testid={testId}>
      <span className="ph-item-title">{label}</span>
      <Figure text={figure} />
    </div>
  );
}

function TokenDetails({ identity, row }: { identity: string | null; row: TokenBalance }) {
  const t = useT();
  const token = row.token;
  return (
    <dl className="detail-list">
      {identity && token && <DetailRow label={t("tokens.detail.identityId")} testId="token-identity-id">
        <CopyValue value={identity} label={t("tokens.detail.identityId")} mono truncate line />
      </DetailRow>}
      <DetailRow label={t("tokens.detail.tokenId")} testId="token-id">
        <CopyValue value={row.tokenId} label={t("tokens.detail.tokenId")} mono truncate line />
      </DetailRow>
      {token && (
        <>
          <DetailRow label={t("tokens.detail.contract")} testId="token-contract">
            <CopyValue value={token.contractId} label={t("tokens.detail.contract")} mono truncate line />
          </DetailRow>
          <DetailRow label={t("tokens.detail.position")}>{String(token.position)}</DetailRow>
          <DetailRow label={t("tokens.detail.decimals")} testId="token-decimals">
            {String(token.decimals)}
          </DetailRow>
        </>
      )}
      <DetailRow label={t("tokens.detail.listed")} testId="token-listed">
        {row.source === "default" ? t("tokens.detail.listedDefault") : t("tokens.detail.listedAdded")}
      </DetailRow>
    </dl>
  );
}

function TokenSheet({ walletId, identity, row, rowGone = false, show, onSendActive, onClose, onRemoved }: { walletId: string; identity: string | null; row: TokenBalance; rowGone?: boolean; show: TokenShow; onSendActive?: (active: boolean) => void; onClose: () => void; onRemoved: (token: string) => void }) {
  const t = useT();
  const compact = useCompact();
  const token = row.token;
  const history = useTokenHistory(walletId, identity, token ? token.tokenId : null);
  const remove = useRemoveToken(walletId);
  const keysFirst = useKeysFirst(walletId);
  const [sending, setSending] = useState(false);
  const [sendLocked, setSendLocked] = useState(false);
  const sendToken = useRef(token);
  if (token) sendToken.current = token;
  const activeToken = token ?? (sendLocked ? sendToken.current : null);
  const name = rowName(row);
  const onRemove = () => {
    markRemoved(REMOVED_TOKENS, row.tokenId);
    // Its promise settles though the sheet goes with its row (a call's own callbacks then never run).
    remove.mutateAsync(row.tokenId).then(
      () => {
        showToast(t("tokens.detail.removed", { name }));
        onRemoved(row.tokenId);
      },
      () => unmarkRemoved(REMOVED_TOKENS, row.tokenId),
    );
  };
  if (sending && activeToken)
    return (
      <TokenSendSheet
        walletId={walletId}
        identity={identity}
        row={row}
        token={activeToken}
        show={show}
        stale={rowGone || !token}
        onSendActive={(active) => {
          setSendLocked(active);
          onSendActive?.(active);
        }}
        onClose={() => {
          setSendLocked(false);
          onSendActive?.(false);
          setSending(false);
          if (rowGone) onClose();
        }}
      />
    );
  const hasFacts = !!token?.hasShieldedPool || (!!token && row.shieldedReserved !== "0") || !!identity;
  const facts = (
    <>
      {token?.hasShieldedPool && <TokenFact label={t("tokens.detail.shielded")} testId="token-shielded-balance" figure={balanceText({ ...row, balance: row.shieldedBalance }, show.discreet, show.masked)} />}
      {token && row.shieldedReserved !== "0" && <TokenFact label={t("tokens.detail.held")} testId="token-reserved" figure={show.discreet ? show.masked : formatTokenAmount(row.shieldedReserved, token.decimals)} />}
      {identity && <TokenFact label={t("tokens.detail.balance")} testId="token-balance" figure={balanceText(row, show.discreet, show.masked)} />}
    </>
  );
  const details = (
    <DetailsSheet label={t("tokens.detail.details")} testId="token-details" className={compact ? "ph-item" : "card-l1"}>
      <TokenDetails identity={identity} row={row} />
    </DetailsSheet>
  );
  const sendable = token?.transferable && (BigInt(row.shieldedBalance ?? "0") > 0n || BigInt(row.balance ?? "0") > 0n);
  const removable = row.source === "added";
  return (
    <Sheet title={name} width="medium" testId="token-sheet" onClose={onClose}>
      {compact ? (
        <div className="ph-group tokens-facts">
          {facts}
          {details}
        </div>
      ) : (
        <>
          {hasFacts && <dl className="detail-list">{facts}</dl>}
          {details}
        </>
      )}
      {token ? identity && <TokenTransfers history={history} decimals={token.decimals} show={show} /> : (
        <p className="profile-credits-line" role="status" data-testid="token-unreadable" data-reason={row.unreadable ?? undefined}>
          {row.unreadable === "notFound" ? t("tokens.detail.unreadable") : t("tokens.detail.unverified")}
        </p>
      )}
      {removable && compact && (
        <div className="ph-group tokens-remove">
          <ActionOnPhone variant="plainRed" data-testid="token-remove" disabled={remove.isPending} onClick={onRemove}>
            {remove.isPending ? t("tokens.detail.removing") : t("tokens.detail.remove")}
          </ActionOnPhone>
        </div>
      )}
      {remove.isError && (
        <p className="form-problem" role="alert" data-testid="token-remove-error">
          {t("tokens.detail.removeFailed")}
        </p>
      )}
      <div className="sheet-actions">
        {sendable && (
          <DashButton variant={compact ? "filledBlue" : "tintedBlue"} size="large" data-testid="token-send" disabled={remove.isPending || keysFirst !== null} why={keysFirst} onClick={() => setSending(true)}>
            {t("tokens.detail.send")}
          </DashButton>
        )}
        {removable && !compact && (
          <DashButton variant="plainRed" size="large" data-testid="token-remove" disabled={remove.isPending} onClick={onRemove}>
            {remove.isPending ? t("tokens.detail.removing") : t("tokens.detail.remove")}
          </DashButton>
        )}
        <DashButton variant="filledBlue" size="large" data-testid="token-close" data-dismiss onClick={onClose}>
          {t("tokens.detail.close")}
        </DashButton>
      </div>
    </Sheet>
  );
}

function AddTokenSheet({ walletId, rows, onClose }: { walletId: string; rows: readonly TokenBalance[]; onClose: () => void }) {
  const t = useT();
  const id = useId();
  const compact = useCompact();
  const [text, setText] = useState("");
  const add = useAddToken(walletId);
  const leaveAdd = useLeaveAdd(walletId);
  // This sheet's adds still checking, by id, and the one the sheet shows.
  const checking = useRef(new Map<string, TokenAddRequest>());
  const current = useRef<string | null>(null);
  const leave = useRef(leaveAdd);
  leave.current = leaveAdd;
  // However the sheet goes (Cancel, close, a lock, another page), no add of it still checking adds anything.
  useEffect(() => {
    const adds = checking.current;
    return () => {
      for (const req of adds.values()) leave.current(req);
      adds.clear();
    };
  }, []);
  const problem = addProblem(text, rows);
  const ready = text.trim() !== "" && problem === null && !add.isPending;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!ready) return;
    const req = { token: text, addId: localId() };
    checking.current.set(req.addId, req);
    current.current = req.addId;
    add
      .mutateAsync(req)
      .then(
        (info) => {
          if (current.current !== req.addId || !checking.current.has(req.addId)) return;
          showToast(t("tokens.addSheet.done", { name: tokenName(info) }));
          onClose();
        },
        () => undefined,
      )
      .finally(() => checking.current.delete(req.addId));
  };
  // Editing the ID while it checks leaves that add: the field keeps focus and the sheet its layout.
  const edit = (value: string) => {
    const pending = current.current === null ? undefined : checking.current.get(current.current);
    if (pending) {
      checking.current.delete(pending.addId);
      leave.current(pending);
    }
    current.current = null;
    add.reset();
    setText(value);
  };
  const shown = problem ?? (add.isError ? addErrorText(add.error) : null);
  return (
    <Sheet title={t("tokens.addSheet.title")} width="small" testId="token-add-sheet" onClose={onClose}>
      <form className="tokens-add-form" onSubmit={submit}>
        <TokenField label={t("tokens.addSheet.label")} shown={text} paste={(pasted) => pasted && edit(pasted)} pasteTestId="token-add-paste">
          <input
            data-testid="token-add-input"
            className="mono"
            placeholder={compact ? t("tokens.addSheet.label") : undefined}
            spellCheck={false}
            autoComplete="off"
            value={text}
            aria-invalid={shown !== null}
            aria-describedby={`${id}-problem`}
            onChange={(e) => edit(e.target.value)}
          />
        </TokenField>
        <p className="form-problem" id={`${id}-problem`} role="alert" data-testid="token-add-problem">
          {shown}
        </p>
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" type="button" data-testid="token-add-cancel" data-dismiss onClick={onClose}>
            {t("tokens.addSheet.cancel")}
          </DashButton>
          <DashButton variant="filledBlue" size="large" type="submit" data-testid="token-add-submit" disabled={!ready}>
            {add.isPending ? t("tokens.addSheet.adding") : t("tokens.addSheet.submit")}
          </DashButton>
        </div>
      </form>
    </Sheet>
  );
}

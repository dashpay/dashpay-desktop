// Add Contact (DP2-08): the Contacts detail slot's Search, Scan and My QR (D2), and the card of the
// candidate a hit, a scan or a `dashpay://user` link shows. The card's Send is DP2-09's
// `ContactActions.send` (D5); its other next steps select the contact, where DP2-09's pane acts.

import { useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type ClipboardEvent, type DragEvent, type ReactNode, type RefObject } from "react";
import { hasCode } from "../../api/backend";
import type { ContactSummaryInfo } from "../../api/generated/types";
import { useBackend, useDashPayShell, useQrMatrix } from "../../api/queries";
import { Sheet } from "../../components/sheet";
import { MyCode } from "../dashpay/MyCode";
import { navigate, ui, type AddContactIntent, type ContactPrefill } from "../../app/ui";
import { useDebounced } from "../../app/useDebounced";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton, Icon } from "../../components/basics";
import { QrSources } from "../../components/qrSources";
import { CopyValue } from "../../components/detail";
import { QrCode, QrPlaceholder } from "../../components/qr";
import { CopyIconButton } from "../../components/copy";
import { useCompact } from "../../app/layout";
import { device } from "../../app/device";
import type { ActionOutcome, ContactActions } from "../../contacts/actions";
import {
  ADD_TABS,
  AddContactModel,
  answersAtOnce,
  candidateName,
  cardLine,
  claimLine,
  claimNote,
  currentRelation,
  isDashPayCode,
  myQr,
  ownerLine,
  scanStatus,
  AddText,
  type AddTab,
  type Candidate,
  type CardLine,
  type HitFields,
  type Listed,
  watchClaim,
} from "../../contacts/add";
import { avatarLetters, NETWORK_DEBOUNCE_MS, NETWORK_LIMIT, NETWORK_LIMIT_MAX, networkPrefix, publicly, relationTitle, shownName, subtitle, type ContactsOwner } from "../../contacts/model";
import { useEligibility, useMyUserLink, useNetworkSearch, useScreenScanMode } from "../../contacts/queries";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { Tabs } from "../Routes";
import { dropDetailFocusUnless, focusDetailWhenShown, focusInView, useActionToast, useRefocus } from "./afterAction";
import { Avatar } from "./Avatar";
import { Row } from "./ContactList";
import { EnableButton, SendRequestButton } from "./RequestButton";
import { useEmptied } from "../../app/emptiedField";

/** What Add Contact acts for: the wallet, whose contacts (BL-153's status), the identity's actions
 * (`null` without one) and its unfiltered contacts (D14; `undefined` while unread). */
export interface AddContext {
  walletId: string;
  owner: ContactsOwner;
  actions: ContactActions | null;
  listed: Listed<ContactSummaryInfo> | undefined;
}

/** Selects `contact` in the list, closing Add Contact (D4's Show); the button pressed goes with
 * the slot, so the contact's detail takes focus at its name once it shows. */
function select(contact: string) {
  focusDetailWhenShown(contact);
  ui.set({ contact, addContact: null, contactPrefill: null });
}

/** Closes the slot; focus goes back to the header's Add contact (D15). */
function close() {
  dropDetailFocusUnless(null);
  ui.set({ addContact: null, contactPrefill: null });
  requestAnimationFrame(() => document.querySelector<HTMLElement>('[data-testid="contacts-add"], [data-testid="contacts-empty-search"]')?.focus());
}

export function AddContact({ ctx, intent, link }: { ctx: AddContext; intent: AddContactIntent | null; link: ContactPrefill | null }) {
  const backend = useBackend();
  const t = useT();
  const model = useModel(useMemo(() => new AddContactModel(backend, ctx.walletId), [backend, ctx.walletId]));
  const identity = ctx.owner.kind === "identity" ? ctx.owner.identity : null;
  const [tab, setTab] = useState<AddTab>("search");
  const [showCode, setShowCode] = useState(false);
  const compact = useCompact();
  // A link verifies once per link and wallet (D13). A new intent starts afresh on Search, with a
  // network row's hit shown at once (its full hit from the cached search when there).
  const searchHits = useNetworkSearch(ctx.walletId, identity ?? "", intent?.hit && identity ? networkPrefix(intent.query) : null);
  // Search's text lives here so a tab switch keeps it. A search hit's card is for the text it was
  // picked under: other text drops it, so Send never goes to a hit the list no longer shows.
  const [text, setText] = useState(intent?.query ?? "");
  const pickedFor = useRef<string | null>(null);
  const pickHit = (hit: HitFields, under: string) => {
    pickedFor.current = networkPrefix(under);
    model.pick(hit);
  };
  const seen = useRef<AddContactIntent | ContactPrefill | null>(null);
  useEffect(() => {
    const current = link ?? intent;
    if (current === seen.current) return;
    seen.current = current;
    if (link) {
      void model.verifyLink(link.identity, link.username);
      return;
    }
    setTab("search");
    const query = intent?.query ?? "";
    setText(query);
    const h = intent?.hit;
    if (!h) return model.clear();
    pickHit(searchHits.data?.find((x) => x.identity === h.identity && x.username === h.username) ?? { ...h, displayName: null, relation: "stranger", readSeq: 0 }, query);
  }, [model, link, intent, searchHits.data]);
  const typed = networkPrefix(text);
  const stale = model.candidate?.source === "search" && typed !== pickedFor.current;
  useEffect(() => {
    if (stale) model.clear();
  }, [model, stale]);
  // Leaving stops a screen capture still waiting.
  useEffect(() => () => model.cancelScreen(), [model]);

  const scan = model.scan;
  // A phone's pasted link has no link panel: its progress and refusal show as a scan's do.
  const phoneStatus = scanStatus(scan) ?? (scan.kind === "verifying" && scan.source === "link" && !link ? AddText.verifying : null);
  const linkState = (scan.kind === "verifying" || scan.kind === "failed") && scan.source === "link" ? scan : null;
  const candidate = stale ? null : model.candidate;
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (candidate && !compact) focusInView(heading.current);
  }, [candidate, compact]);
  // A phone shows the one picked as a sheet: its action is in reach, not under the list.
  const sheet = compact && identity !== null && candidate !== null;

  const result = candidate ? (
    <CandidateCard key={candidate.identity} ctx={ctx} candidate={candidate} heading={heading} />
  ) : linkState && link ? (
    <div className="add-contact-candidate" data-testid="add-contact-link">
      <p className="contact-row-username" data-testid="add-contact-username">
        <bdi>@{link.username}</bdi>
      </p>
      {linkState.kind === "verifying" ? (
        <p role="status" data-testid="add-contact-checking">
          {t.rich("contacts.addContact.checkingLink", { username: <bdi className="verbatim">@{link.username}</bdi> })}
        </p>
      ) : (
        <ScanProblem text={linkState.text} retry={linkState.retry ? () => void model.retry() : null} testId="add-contact-link-error" />
      )}
    </div>
  ) : null;
  return (
    <section className="add-contact add-contact-slot card-l1" aria-labelledby="add-contact-title" data-testid="add-contact">
      <header className="add-contact-header">
        <h2 id="add-contact-title" className="add-contact-title">
          {t("contacts.addContact.title")}
        </h2>
        <DashButton variant="tintedGray" size="small" data-testid="add-contact-close" onClick={close}>
          {t("contacts.addContact.close")}
        </DashButton>
      </header>
      {identity === null ? result : compact ? (
        // A phone searches; Scan and My QR are the two ways beside it, as both official apps have them.
        <div className="add-contact-phone" data-testid="add-contact-phone">
          <SearchTab
            ctx={ctx}
            identity={identity}
            intent={intent}
            text={text}
            onText={setText}
            onPick={(h) => pickHit(h, text)}
            result={sheet ? null : result}
            onCode={({ file, text: code }) => void (file ? model.imageFile(file) : model.verifyText(code, "link"))}
            ways={
              <div className="add-contact-ways" data-testid="add-contact-ways">
                <QrSources
                  testIds={{ camera: "add-contact-camera", screen: "add-contact-screen", screenCancel: "add-contact-screen-cancel", image: "add-contact-open-image" }}
                  disabled={model.scan.kind === "reading" || model.scan.kind === "verifying"}
                  onCodes={(texts) => void model.codes(texts)}
                  onImage={() => void model.openImage()}
                  screen={null}
                />
                <DashButton variant="tintedBlue" size="medium" data-testid="add-contact-my-code" onClick={() => setShowCode(true)}>
                  <QrGlyph />
                  <span className="qr-source-label">{t("contacts.addContact.tabs.myQr")}</span>
                </DashButton>
              </div>
            }
          />
          {phoneStatus && (
            <p className="add-contact-scan-status" role="status" data-testid="add-contact-scan-status">
              {phoneStatus}
            </p>
          )}
          {scan.kind === "failed" && (scan.source === "scan" || (scan.source === "link" && !link)) && <ScanProblem text={scan.text} retry={scan.retry ? () => void model.retry() : null} testId="add-contact-scan-error" />}
          {showCode && <MyCodeSheet walletId={ctx.walletId} onClose={() => setShowCode(false)} />}
          {sheet && (
            <Sheet title={candidateName(candidate)} width="small" testId="add-contact-candidate-sheet" onClose={() => model.clear()}>
              {result}
            </Sheet>
          )}
        </div>
      ) : (
        <Tabs label={t("contacts.addContact.tabsLabel")} tabs={ADD_TABS} current={tab} onSelect={setTab} testId="add-contact-tabs">
          {tab === "search" && <SearchTab ctx={ctx} identity={identity} intent={intent} text={text} onText={setText} onPick={(h) => pickHit(h, text)} result={result} />}
          {tab === "scan" && <ScanTab model={model} result={result} />}
          {tab === "myQr" && (
            <div className="add-contact-my-qr">
              {result}
              <MyQrTab walletId={ctx.walletId} identity={identity} />
            </div>
          )}
        </Tabs>
      )}
    </section>
  );
}

function QrGlyph() {
  return (
    <svg className="qr-source-icon" viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
      <path d="M3 3h5v5H3zM12 3h5v5h-5zM3 12h5v5H3zM12 12h2v2h-2zM15 15h2v2h-2zM12 16v1M16 12h1" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
    </svg>
  );
}

/** A phone's My QR: the one "my code" presentation, in a sheet over Add a contact. */
function MyCodeSheet({ walletId, onClose }: { walletId: string; onClose: () => void }) {
  const t = useT();
  const { main } = useDashPayShell(walletId);
  return (
    <Sheet title={t("contacts.addContact.tabs.myQr")} width="small" testId="add-contact-my-code-sheet" onClose={onClose}>
      {main && <MyCode walletId={walletId} main={main} testId="add-contact-my-qr" />}
    </Sheet>
  );
}

/** A scan's refusal, with Try again after a network failure; it takes focus when it shows (D15). */
function ScanProblem({ text, retry, testId }: { text: string; retry: (() => void) | null; testId: string }) {
  const t = useT();
  const ref = useRef<HTMLParagraphElement>(null);
  useEffect(() => ref.current?.focus(), [text]);
  return (
    <p className="form-problem add-contact-problem" role="alert" tabIndex={-1} ref={ref} data-testid={testId}>
      {text}
      {retry && (
        <>
          {" "}
          <DashButton variant="tintedBlue" size="small" onClick={retry}>
            {t("contacts.tryAgain")}
          </DashButton>
        </>
      )}
    </p>
  );
}

/** The candidate (D4–D7, D13, D14, D34, D36): who, whether Platform vouched for them, and the one next step. */
function CandidateCard({ ctx, candidate: c, heading }: { ctx: AddContext; candidate: Candidate; heading: RefObject<HTMLHeadingElement | null> }) {
  const t = useT();
  const identity = ctx.owner.kind === "identity" ? ctx.owner.identity : null;
  const relation = currentRelation(c, ctx.listed);
  const asks = identity !== null && !answersAtOnce(relation);
  const eligibility = useEligibility(ctx.walletId, identity, asks ? c.identity : null);
  const now = useClaimClock(c.claim);
  const line: CardLine | undefined =
    ctx.owner.kind !== "identity" ? ownerLine(ctx.owner) : claimLine(cardLine(relation, { data: eligibility.data, failed: eligibility.isError && !eligibility.isFetching }), c.claim, now);
  const actions = useOptionalModel(ctx.actions);
  const keysFirst = useKeysFirst(ctx.walletId);
  const lineId = useId();
  const user = publicly(c);
  const name = shownName(user);
  const sub = subtitle(user);

  const action = useRef<HTMLDivElement>(null);
  const toast = useActionToast(ctx.walletId);
  const arm = useRefocus((next) => line?.next === next, () => action.current?.querySelector("button") ?? heading.current);
  const done = (next: "send" | "enable", o: ActionOutcome | null) => {
    toast(o, false);
    if (o?.ok) arm(next);
  };

  let button = null;
  switch (line?.next) {
    case "send":
      button = <SendRequestButton key="send" actions={actions} contact={c.identity} name={name} scan={c.claim?.scan ?? null} username={c.username} testId="add-contact-send" whyId={lineId} onDone={(o) => done("send", o)} />;
      break;
    case "showContact":
    case "showRequest":
    case "showHidden":
      button = (
        <DashButton key="show" variant="tintedBlue" data-testid="add-contact-show" onClick={() => select(c.identity)}>
          {t(`contacts.addContact.show.${line.next}`)}
        </DashButton>
      );
      break;
    case "enable":
      button = <EnableButton key="enable" actions={actions} testId="add-contact-enable" whyId={lineId} onDone={(o) => done("enable", o)} />;
      break;
    case "join":
      button = (
        <DashButton key="join" variant="filledBlue" data-testid="add-contact-join" onClick={() => navigate("joinDashPay")}>
          {t("contacts.joinDashPay")}
        </DashButton>
      );
      break;
    case "retry":
      button = (
        <DashButton key="retry" variant="tintedBlue" data-testid="add-contact-retry" onClick={() => void eligibility.refetch()}>
          {t("contacts.tryAgain")}
        </DashButton>
      );
      break;
  }
  const note = claimNote(c.claim, now);
  const text = keysFirst && (line?.next === "send" || line?.next === "enable") ? keysFirst : line?.text;
  return (
    <div className="add-contact-candidate" data-testid="add-contact-candidate">
      <header className="contact-detail-header">
        <Avatar letters={avatarLetters(user)} size="pane" identity={c.identity} />
        <div className="contact-detail-names">
          <h3 className="add-contact-name verbatim" tabIndex={-1} ref={heading} data-testid="add-contact-name">
            <bdi>{name}</bdi>
          </h3>
          {sub && (
            <p className="contact-row-username" data-testid="add-contact-username">
              <bdi>{sub}</bdi>
            </p>
          )}
        </div>
      </header>
      <p className="add-contact-identity" data-testid="add-contact-identity">
        <CopyValue value={c.identity} action={t("contacts.addContact.copyIdentity")} mono truncate line />
      </p>
      <p className="add-contact-meta" data-testid="add-contact-source">
        <span className="add-contact-source">{t(`contacts.addContact.sources.${c.source}`)}</span>
      </p>
      {c.claim && (
        <div className="add-contact-claim-slot">
          {note && <p className="placeholder-note" data-testid="add-contact-claim">{note}</p>}
        </div>
      )}
      <div className="add-contact-status" data-testid="add-contact-status">
        <div className="add-contact-action-row">
          <div className="add-contact-action-slot" ref={action}>
            {line === undefined ? (
              <div className="add-contact-action-skeleton" role="status">
                <span className="sr-only">{t("contacts.addContact.checking")}</span>
              </div>
            ) : button}
          </div>
          {text && <p className="placeholder-note add-contact-action-note" id={lineId} data-testid="add-contact-line">{text}</p>}
        </div>
      </div>
    </div>
  );
}

/** The renderer's clock (ms) for `claim`'s note and line, re-read while it ages (D36). */
function useClaimClock(claim: Candidate["claim"]): number {
  const backend = useBackend();
  const [now, setNow] = useState(() => backend.now().getTime());
  useEffect(() => {
    if (!claim) return;
    const read = () => backend.now().getTime();
    setNow(read());
    return watchClaim(claim, read, () => setNow(read()));
  }, [backend, claim]);
  return now;
}

const NONE = { subscribe: () => () => undefined, version: () => 0 };

/** `useModel` for a model that may be absent. */
function useOptionalModel<M extends ContactActions>(model: M | null): M | null {
  useSyncExternalStore((model ?? NONE).subscribe, (model ?? NONE).version);
  return model;
}

/** Search (D3): every hit of the prefix, with how it relates to the identity. */
function SearchTab({
  ctx,
  identity,
  intent,
  text,
  onText,
  onPick,
  result,
  ways = null,
  onCode,
}: {
  ctx: AddContext;
  identity: string;
  intent: AddContactIntent | null;
  text: string;
  onText: (text: string) => void;
  onPick: (hit: HitFields) => void;
  result: ReactNode;
  /** A phone's Scan and My QR, under the field. */
  ways?: ReactNode;
  /** A phone's field also takes a pasted DashPay code or QR image (desktop has Scan's field). */
  onCode?: (got: { file: File | null; text: string }) => void;
}) {
  const t = useT();
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const tabs = document.activeElement?.closest('[role="tablist"]');
    if (!tabs || !input.current?.closest(".add-contact")?.contains(tabs)) focusInView(input.current);
  }, [intent]);
  const typed = networkPrefix(text);
  const debounced = useDebounced(typed, NETWORK_DEBOUNCE_MS);
  const prefix = typed === debounced ? debounced : null;
  const compact = useCompact();
  const [more, setMore] = useState({ prefix, limit: NETWORK_LIMIT });
  const limit = more.prefix === prefix ? more.limit : NETWORK_LIMIT;
  const search = useNetworkSearch(ctx.walletId, identity, prefix, limit);
  const results = (): ReactNode => {
    if (typed === null) return null;
    if (prefix === null || search.isPending || (search.isError && search.isFetching))
      return (
        <p className="contacts-network-note" role="status">
          {t(search.waits ? "dashpay.wait.network" : "contacts.searching")}
        </p>
      );
    if (search.isError)
      return (
        <p className="contacts-network-note" role="alert" data-testid="add-contact-search-error">
          {hasCode(search.error, "platform.timeout") ? t("common.tookTooLong") : t("contacts.searchFailed")}{" "}
          <DashButton variant="tintedBlue" size="small" onClick={() => void search.refetch()}>
            {t("contacts.tryAgain")}
          </DashButton>
        </p>
      );
    if (search.data.length === 0)
      return (
        <p className="contacts-network-note" data-testid="add-contact-search-none">
          {t("contacts.noUsernames")}
        </p>
      );
    return (
      <ul className="tx-group-rows" aria-label={t("contacts.addContact.usernames")}>
        {search.data.map((h) => {
          const user = publicly(h);
          const relation = currentRelation(h, ctx.listed);
          return (
            <Row
              key={`${h.identity}/${h.username}`}
              letters={avatarLetters(user)}
              identity={h.identity}
              name={shownName(user)}
              sub={subtitle(user)}
              trailing={
                <>
                  {relation !== "stranger" && <span className="contact-row-note">{relationTitle(relation)}</span>}
                </>
              }
              data-testid="add-contact-hit"
              onClick={() => onPick(h)}
            />
          );
        })}
        {compact && (search.isPlaceholderData || (search.data.length >= limit && limit < NETWORK_LIMIT_MAX)) && (
          <li className="add-contact-more">
            <DashButton variant="tintedBlue" size="small" data-testid="add-contact-more" disabled={search.isFetching} onClick={() => setMore({ prefix, limit: limit + NETWORK_LIMIT })}>
              {search.isFetching ? t("contacts.activity.loadingMore") : t("contacts.activity.more")}
            </DashButton>
          </li>
        )}
      </ul>
    );
  };
  return (
    <div className="add-contact-search">
      <label className="search-field" data-testid="add-contact-search">
        <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
        <input
          ref={input}
          className="verbatim"
          type="search"
          value={text}
          placeholder={t("contacts.addContact.searchField")}
          aria-label={t("contacts.addContact.searchField")}
          enterKeyHint="search"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          onChange={(e) => {
            // A code never stays in the field (it may carry a key, D16).
            if (onCode && isDashPayCode(e.target.value)) {
              onText("");
              onCode({ file: null, text: e.target.value });
            } else onText(e.target.value);
          }}
          onPaste={(e) => {
            const got = carried(e);
            if (!onCode || !(got.file || isDashPayCode(got.text))) return;
            e.preventDefault();
            onText("");
            onCode(got);
          }}
        />
        {/* A phone's clear: the one mark every search field has (the engine's own is hidden). */}
        {compact && text !== "" && (
          <button
            type="button"
            className="search-clear"
            data-testid="add-contact-search-clear"
            aria-label={t("contacts.clearSearch")}
            onClick={() => {
              onText("");
              input.current?.focus();
            }}
          />
        )}
      </label>
      {ways}
      <div className={typed !== null || result ? "add-contact-search-results has-space" : "add-contact-search-results"}>{results()}</div>
      {result}
    </div>
  );
}

/** The file a drag or a paste carries, else its text (a dragged link). */
function carried(e: DragEvent | ClipboardEvent): { file: File | null; text: string } {
  const data = "dataTransfer" in e ? e.dataTransfer : e.clipboardData;
  const file = [...(data?.files ?? [])][0] ?? null;
  return { file, text: file ? "" : (data?.getData("text/uri-list") || data?.getData("text/plain") || "") };
}

/** Scan (D9, D10): a drop, Open Image…, a screen region, a paste. */
function ScanTab({ model, result }: { model: AddContactModel; result: ReactNode }) {
  const t = useT();
  const mode = useScreenScanMode();
  const [over, setOver] = useState(false);
  const [typed, setTyped] = useState("");
  const typedField = useEmptied<HTMLInputElement>(typed);
  const scan = model.scan;
  const busy = scan.kind === "reading" || scan.kind === "capturing" || scan.kind === "verifying";
  const take = ({ file, text }: { file: File | null; text: string }) => (file ? model.imageFile(file) : model.verifyText(text));
  const onDrop = (e: DragEvent) => {
    // The document's guard (D11) leaves a drop the area took alone.
    e.preventDefault();
    setOver(false);
    void take(carried(e));
  };
  const onPaste = (e: ClipboardEvent<HTMLInputElement>) => {
    const got = carried(e);
    // A pasted image goes to the decoder; a pasted text is verified without entering the field
    // (it may carry a key, D16).
    e.preventDefault();
    void take(got);
  };
  const status = scanStatus(scan);
  return (
    <div
      className="add-contact-scan"
      onDragOver={(e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
        setOver(true);
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={onDrop}
    >
      <div className={over ? "add-contact-drop is-over" : "add-contact-drop"} data-testid="add-contact-drop">
        <Icon id="shortcutScanQR" size={32} />
        <span>{t("contacts.addContact.drop")}</span>
        <QrSources
          testIds={{ camera: "add-contact-camera", screen: "add-contact-screen", screenCancel: "add-contact-screen-cancel", image: "add-contact-open-image" }}
          primary
          disabled={busy}
          onCodes={(texts) => void model.codes(texts)}
          onImage={() => void model.openImage()}
          screen={mode.data === "picker" ? { capturing: scan.kind === "capturing", onScan: () => void model.screen(), onCancel: () => model.cancelScreen() } : null}
          screenPending={mode.isPending}
        />
        {mode.data === "copyShortcut" && (
          <p className="placeholder-note" data-testid="add-contact-screen-shortcut">
            {AddText.screenShortcut}
          </p>
        )}
      </div>
      <label className="form-field">
        {t("contacts.addContact.paste")}
        <input
          ref={typedField}
          type="text"
          className="verbatim"
          data-testid="add-contact-paste"
          value={typed}
          autoComplete="off"
          spellCheck={false}
          placeholder={t("contacts.addContact.pastePlaceholder")}
          onChange={(e) => setTyped(e.target.value)}
          onPaste={onPaste}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || !typed.trim()) return;
            e.preventDefault();
            const text = typed;
            setTyped("");
            void model.verifyText(text);
          }}
        />
      </label>
      {result}
      {status && (
        <p role="status" data-testid="add-contact-scan-status">
          {status}
        </p>
      )}
      {scan.kind === "failed" && scan.source === "scan" && <ScanProblem text={scan.text} retry={scan.retry ? () => void model.retry() : null} testId="add-contact-scan-error" />}
    </div>
  );
}

/** My QR (D12): the identity's plain `dashpay://user` link. */
/** `qrSize`: the code's side in CSS px; a share sheet shows it larger, to scan across a table. */
/** `username`: the name a share sheet says it shares; a link for another is not shown. */
/** `footer`: the link and its copy (and on a phone, Share) under the code; My Profile has its own. */
export function MyQrTab({ walletId, identity, qrSize = 220, username = null, footer = true }: { walletId: string; identity: string; qrSize?: number; username?: string | null; footer?: boolean }) {
  const t = useT();
  const compact = useCompact();
  const link = useMyUserLink(walletId, identity);
  const state = myQr(link, username);
  const matrix = useQrMatrix(state.kind === "link" ? state.link : undefined);
  const loadingQr = <QrPlaceholder size={qrSize} label={t("contacts.addContact.myQrLoading")} testId="add-contact-qr-loading" />;
  let body;
  switch (state.kind) {
    case "loading":
      body = loadingQr;
      break;
    case "noUsername":
      body = (
        <p className="placeholder-note" data-testid="add-contact-qr-no-username">
          {t("contacts.addContact.noUsername")}
        </p>
      );
      break;
    case "updating":
      body = (
        <p className="placeholder-note" data-testid="add-contact-qr-updating">
          {t("contacts.addContact.usernameUpdating")}{" "}
          <DashButton variant="tintedBlue" size="small" onClick={() => void link.refetch()}>
            {t("contacts.tryAgain")}
          </DashButton>
        </p>
      );
      break;
    case "failed":
      body = (
        <p className="form-problem" role="alert" data-testid="add-contact-qr-error">
          {state.text}
        </p>
      );
      break;
    case "link":
      body = matrix.data
        ? <QrCode matrix={matrix.data} size={qrSize} label={t("contacts.addContact.qrLabel")} testId="add-contact-qr" />
        : loadingQr;
  }
  return (
    <div className="add-contact-my-qr" data-testid="add-contact-my-qr">
      {body}
      {footer && (state.kind === "loading" || state.kind === "link") && (
        <div className="add-contact-qr-footer">
          {state.kind === "link" && (
            <>
              {/* A phone shows no link under the code: Share and copy carry it. */}
              {compact ? (
                device.info.capabilities.share && (
                  <DashButton variant="tintedBlue" size="small" data-testid="add-contact-share-link" onClick={() => void device.share({ title: t("dashpay.profile.share"), text: state.link })}>
                    {t("dashpay.profile.share")}
                  </DashButton>
                )
              ) : (
                <p className="mono add-contact-link-text" data-testid="add-contact-qr-link">{state.link}</p>
              )}
              <CopyIconButton text={state.link} label={t("contacts.addContact.copyLink")} testId="add-contact-copy-link" />
            </>
          )}
        </div>
      )}
    </div>
  );
}

// The invitation claim screen (DP5-03), on the Join page: the stashed invitation's state and its
// inviter (C3–C9), the claim's confirm step with the request's recipient and its opt-out (C11),
// and Join's "Have an invitation?" paste (D14). The name step, the passphrase prompt and the
// claim row's progress and result are the registration wizard's (Registration.tsx). The view model
// is dashpay/claim.ts.

import { summaryMark } from "../../components/stepSummary";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { hasCode } from "../../api/backend";
import { errorMessage } from "../../api/errorText";
import type { NetworkInfo } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { removeErrorText } from "../../app/savedLinks";
import { navigate, ui, useClearTextGuard } from "../../app/ui";
import { device } from "../../app/device";
import { bytesToBase64 } from "../../app/files";
import { useCompact } from "../../app/layout";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton } from "../../components/basics";
import { ActionBar } from "../../components/ActionBar";
import { PasteButton } from "../../components/PasteButton";
import { QrSources } from "../../components/qrSources";
import { CopyValue } from "../../components/detail";
import { InfoTip } from "../../components/InfoTip";
import { CredentialPlace, focusIsLost, Sheet } from "../../components/sheet";
import { CLAIM_COPY, claimErrorText, claimModel, handleOf, recipientLines, type ClaimActionKind, type ClaimEntry, type InviterCard } from "../../dashpay/claim";
import { dashpayKeys, useClaimQuote, useInvitationStatus, useUsernameCheck } from "../../dashpay/queries";
import { REG_COPY } from "../../dashpay/registration";
import { isWaitingForSync, type StatusInputs } from "../../dashpay/status";
import type { RegistrationWizard } from "../../dashpay/wizard";
import { useModel } from "../../onboarding/model";
import { SAVED_LINKS_KEY } from "../SavedLinks";
import { AddText, imageError, MAX_IMAGE_BYTES } from "../../contacts/add";
import { initials } from "../../contacts/model";
import { GrantSheet } from "../tools/common";
import { Avatar } from "../contacts/Avatar";
import { useT } from "../../i18n";
import { useScreenScanMode } from "../../contacts/queries";
import { holdsImage, imageOf } from "./ConnectAppSheet";
import { ChosenName, ErrorLine, InstantConfirmation, StepHeader, useFocusFallback, useStepVote, VoteClosedActions, VoteClosedLine, VoteLine } from "./Registration";
import { useEmptied } from "../../app/emptiedField";

/** Leaves the claim screen (D3): welcome goes Home, Join stays on the Join page. */
function leaveClaim(entry: ClaimEntry) {
  if (entry === "welcome") navigate("home", { invitation: null });
  else ui.set({ invitation: null });
}

/** D4: the DPNS-checked "@username" leads; the display name, the inviter's own words, follows. */
function Inviter({ card }: { card: InviterCard }) {
  useT();
  const shown = card.username ? `@${card.username}` : card.name;
  return (
    <div className="claim-inviter" data-testid="claim-inviter">
      <p className="claim-label">{CLAIM_COPY.invited.from}</p>
      <div className="claim-inviter-row">
        <Avatar letters={initials(shown ?? "")} identity={card.identity} />
        <div className="claim-inviter-names">
          {shown && <span className="claim-inviter-primary verbatim" data-testid="claim-inviter-primary">{shown}</span>}
          {card.name && card.username && <span className="claim-inviter-secondary">{card.name}</span>}
        </div>
      </div>
      <p className="registration-line" data-testid="claim-inviter-check">
        {card.line}
      </p>
    </div>
  );
}

/** C3–C9 for the stashed invitation `linkId`. */
export function ClaimScreen({
  linkId,
  entry,
  wiz,
  hasIdentity,
  network,
  rows,
}: {
  linkId: string;
  entry: ClaimEntry;
  wiz: RegistrationWizard;
  hasIdentity: boolean;
  network: string;
  /** The wallet's registrations, read before the status (D5, F7). */
  rows: { data: unknown; isError: boolean; error: unknown; refetch: () => unknown };
}) {
  useT();
  const id = useId();
  const b = useBackend();
  const client = useQueryClient();
  // D5 (F7): no status before the rows are read once: our own claim in flight never reads
  // "already used". A failed refetch keeps the rows read.
  const read = rows.data !== undefined;
  const status = useInvitationStatus(linkId, !hasIdentity && read);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const statusError = !read && rows.isError ? rows.error : status.isError ? status.error : null;
  const model = claimModel({ entry, hasIdentity, status: read ? status.data : undefined, statusError, network });
  // A phone's invitation offers Accept and Not now; Home's own × dismisses it.
  const compact = useCompact();
  const keysFirst = useKeysFirst(wiz.walletId);
  const actions = compact && model.state === "invited" ? model.actions.filter((a) => a.kind !== "dismiss") : model.actions;
  const onAction = async (kind: ClaimActionKind) => {
    switch (kind) {
      case "accept":
        if (status.data?.kind === "valid")
          wiz.begin({ kind: "invitation", linkId, contestedAllowed: status.data.contestedAllowed, inviter: status.data.inviter });
        return;
      case "notNow":
        return leaveClaim(entry);
      case "retry":
        return void (read ? status.refetch() : rows.refetch());
      case "dismiss":
        // D16: the stash forgets it (DP5-01's Remove).
        setBusy(true);
        setProblem(null);
        try {
          await b.dismissStashedLink(linkId);
          void client.invalidateQueries({ queryKey: SAVED_LINKS_KEY });
          leaveClaim(entry);
        } catch (e) {
          setProblem(removeErrorText(e));
        } finally {
          setBusy(false);
        }
    }
  };
  return (
    <section className="registration claim card-l1" data-testid="claim" data-state={model.state} data-entry={entry} aria-labelledby={`${id}-title`}>
      <div role="status" className="registration-live">
        <h2 className="registration-title verbatim" id={`${id}-title`}>
          {model.title}
          {model.busy && <span className="spinner registration-spinner" aria-hidden="true" />}
        </h2>
        {model.inviter ? <Inviter card={model.inviter} /> : model.state === "invited" && <p className="registration-line">{CLAIM_COPY.invited.unnamed}</p>}
        <div data-testid="claim-lines">
          {model.lines.map((line) => (
            <p key={line} className="registration-line verbatim">
              {line}
            </p>
          ))}
        </div>
      </div>
      {problem && (
        <p className="registration-error" role="alert" data-testid="claim-error">
          {problem}
        </p>
      )}
      <ActionBar className="registration-actions">
        {actions.map((a, i) => (
          <DashButton key={a.kind} variant={i === 0 ? "filledBlue" : "tintedBlue"} data-testid={`claim-${a.kind}`} disabled={busy || (a.kind === "accept" && keysFirst !== null)} why={a.kind === "accept" ? keysFirst : null} onClick={() => void onAction(a.kind)}>
            {a.label}
          </DashButton>
        ))}
      </ActionBar>
    </section>
  );
}

/** C11: step 2 of a claim: the name, what pays (the invitation), who the request goes to and
 * what it carries (D6), its opt-out (D7), then Claim under the claim quote's grant (D9). */
export function ClaimConfirmStep({ wiz, walletId, inputs, network }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo }) {
  const tr = useT();
  useModel(wiz);
  const id = useId();
  const title = useRef<HTMLHeadingElement>(null);
  const compact = useCompact();
  useFocusFallback(wiz, () => title.current);
  const mode = wiz.mode.kind === "invitation" ? wiz.mode : null;
  const inviter = mode?.inviter ?? null;
  const asking = wiz.requestInviter && inviter !== null;
  const quote = useClaimQuote(walletId, wiz.label, mode?.linkId ?? "", asking, wiz.temporaryLabel);
  const contested = useUsernameCheck(wiz.label).data?.contested ?? false;
  const { voteFor, closed } = useStepVote(wiz, walletId, network);
  const recipient = recipientLines(inviter);
  const handle = inviter ? handleOf(inviter) : "";
  const waitingForSync = isWaitingForSync(inputs.status);
  const disabled = waitingForSync || !quote.data || quote.isError || wiz.running !== null;
  // First on a phone, where the actions could cover it.
  const vote = contested && !closed && <VoteLine text={REG_COPY.confirm.voteFee(voteFor)} />;
  return (
    <section className="registration claim card-l1" data-testid="registration-confirm" data-claim="" aria-labelledby={`${id}-title`}>
      <StepHeader n={2} title={REG_COPY.confirm.title} id={`${id}-title`} titleRef={title} />
      <ChosenName label={wiz.label} {...summaryMark(CLAIM_COPY.confirm.claim, wiz.label)} />
      {!closed && <InstantConfirmation label={wiz.temporaryLabel} />}
      {/* In place of what pays and of whom a request goes to: nothing is claimed for this name any more. */}
      {closed && <VoteClosedLine wiz={wiz} inputs={inputs} closed={closed} />}
      {compact && vote}
      {!closed && (
        <p className="registration-line" data-testid="claim-paid">
          {CLAIM_COPY.paid}
          <InfoTip label={tr("common.details")} title={tr("common.details")} testId="registration-cost-details">
            <p className="registration-line">{REG_COPY.confirm.message}</p>
          </InfoTip>
        </p>
      )}
      {quote.isError && !closed && (
        <p className="registration-line registration-problem">
          {hasCode(quote.error, "registration.funding_insufficient") ? claimErrorText(quote.error, inputs.amount) : REG_COPY.confirm.quoteFailed}
        </p>
      )}
      {!compact && vote}
      {recipient && !closed && (
        <div className="claim-recipient" data-testid="claim-recipient">
          <label className="registration-accept">
            <input type="checkbox" data-testid="claim-request" checked={wiz.requestInviter} onChange={(e) => wiz.setRequestInviter(e.target.checked)} />
            {CLAIM_COPY.confirm.request(handle)}
          </label>
          {asking && (
            <>
              <p className="registration-line" data-testid="claim-recipient-text">
                {recipient.text}
              </p>
              <p className="registration-line claim-recipient-id">
                <span className="claim-label">{CLAIM_COPY.confirm.recipientId}</span>{" "}
                <CopyValue value={recipient.identity} action={tr("dashpay.claim.confirm.copyIdentityId")} mono truncate line />
              </p>
            </>
          )}
        </div>
      )}
      {waitingForSync && !closed && (
        <p className="registration-line registration-sync-wait" id={`${id}-sync-wait`} role="note" data-testid="registration-sync-wait">
          {REG_COPY.confirm.syncWait}
        </p>
      )}
      <ErrorLine wiz={wiz} inputs={inputs} error={closed ? wiz.sent : wiz.error} />
      {closed ? (
        <VoteClosedActions wiz={wiz} />
      ) : (
        <ActionBar className="registration-actions" data-gives-way>
          <DashButton variant="tintedGray" data-testid="registration-back" disabled={wiz.running !== null} onClick={() => wiz.back()}>
            {REG_COPY.confirm.back}
          </DashButton>
          <DashButton
            variant="filledBlue"
            data-testid="registration-pay" arm
            aria-describedby={waitingForSync ? `${id}-sync-wait` : undefined}
            disabled={disabled}
            onClick={() => !disabled && quote.data && void wiz.confirm(quote.data)}
          >
            {wiz.running !== null && <span className="spinner" aria-hidden="true" />}
            {CLAIM_COPY.confirm.claim}
          </DashButton>
        </ActionBar>
      )}
      <CredentialPlace grants={wiz.grants} />
      <GrantSheet grants={wiz.grants} />
    </section>
  );
}

type InvitationSource = "link" | "image" | "screen" | "camera";

/** D14: Join's "Have an invitation?": the link, pasted or read from its QR code, goes into the stash at once,
 * and the claim screen opens on its id. */
export function InvitationPasteSheet({ onClose }: { onClose: () => void }) {
  const tr = useT();
  const b = useBackend();
  const client = useQueryClient();
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const compact = useCompact();
  const scanMode = useScreenScanMode();
  const [text, setText] = useState("");
  const emptied = useEmptied(text, field);
  const [busy, setBusy] = useState<InvitationSource | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // The link carries the invitation's key.
  const mask = useClearTextGuard(text !== "");
  // Bumped by each read, by a cancelled one and as the sheet goes: a read that is no longer the latest changes nothing.
  const latest = useRef(0);
  useEffect(() => () => void latest.current++, []);
  useEffect(() => () => { if (busy === "screen") void b.cancelScreenScan().catch(() => undefined); }, [b, busy]);
  useEffect(() => {
    if (busy === null && problem && focusIsLost(field.current)) field.current?.focus();
  }, [busy, problem]);

  const open = async (source: InvitationSource, read: () => Promise<string[] | null>) => {
    const mine = ++latest.current;
    const current = () => mine === latest.current;
    const fail = (why: string) => {
      setBusy(null);
      setProblem(why);
    };
    setBusy(source);
    setProblem(null);
    let texts: string[] | null;
    try {
      texts = await read();
    } catch (e) {
      if (current()) fail(imageError(e));
      return;
    }
    if (!current()) return;
    if (texts === null) return setBusy(null);
    const refused = source === "link" ? CLAIM_COPY.paste.refused : tr("dashpay.claim.paste.qr.invalid");
    for (const link of texts.map((x) => x.trim()).filter(Boolean)) {
      try {
        const linkId = await b.stashInvitation(link);
        void client.invalidateQueries({ queryKey: SAVED_LINKS_KEY });
        if (!current()) return;
        void client.invalidateQueries({ queryKey: dashpayKeys.invitation(linkId) });
        onClose();
        ui.set({ invitation: { linkId, entry: "join" } });
        return;
      } catch (e) {
        if (!current()) return;
        if (!hasCode(e, "invitation.invalid")) return fail(errorMessage(e));
      }
    }
    fail(refused);
  };
  const image = (file: File) => {
    if (file.size > MAX_IMAGE_BYTES) return setProblem(AddText.imageTooLarge);
    void open("image", async () => b.scanQrImage(bytesToBase64(new Uint8Array(await file.arrayBuffer()))));
  };
  const pasted = (value: string | null) => {
    if (busy !== null) return;
    if (!value) return setProblem(tr(value === null ? "dashpay.connect.entry.clipboardFailed" : "components.scanner.nothingToPaste"));
    setText(value.replace(/[\r\n]+/g, ""));
    setProblem(null);
    // A phone raises no keyboard over Open invitation after a paste.
    if (!device.info.mobile) field.current?.focus();
  };
  return (
    <Sheet title={CLAIM_COPY.paste.title} width="small" testId="claim-paste" onClose={onClose}>
      <form
        className="form-stack connect-entry-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy === null && text.trim() !== "") void open("link", () => Promise.resolve([text]));
        }}
        onDragOver={(e) => {
          if (holdsImage(e.dataTransfer)) e.preventDefault();
        }}
        onDrop={(e) => {
          const file = imageOf(e.dataTransfer);
          if (!file) return;
          e.preventDefault();
          if (busy === null) image(file);
        }}
      >
        <div className="form-field">
          <label htmlFor={id}>{CLAIM_COPY.paste.field}</label>
          <div className="connect-entry-row">
            <input
              id={id}
              ref={emptied}
              type="text"
              className={`mono ${mask}`}
              data-testid="claim-paste-field"
              data-autofocus
              value={text}
              autoComplete="off"
              autoCapitalize="off"
              spellCheck={false}
              aria-describedby={`${id}-line`}
              aria-invalid={problem ? true : undefined}
              onChange={(e) => {
                if (busy !== null) return;
                setText(e.target.value);
                setProblem(null);
              }}
              onPaste={(e) => {
                const file = imageOf(e.clipboardData);
                if (!file) return;
                e.preventDefault();
                if (busy === null) image(file);
              }}
            />
            <PasteButton className="dash-button dash-button-tintedBlue dash-button-small" data-testid="claim-paste-button" disabled={busy !== null} label={tr("components.scanner.paste")} onText={pasted} />
          </div>
          {problem ? (
            <p key="problem" id={`${id}-line`} className="form-problem" role="alert" data-testid="claim-paste-error">
              {problem}
            </p>
          ) : (
            <p key="hint" id={`${id}-line`} className="field-hint">
              {CLAIM_COPY.paste.hint}
            </p>
          )}
        </div>
        <div className="connect-entry-scan" data-testid="claim-qr-scan">
          {!compact && <p className="field-hint">{tr("dashpay.claim.paste.qr.scan")}</p>}
          <QrSources
            testIds={{ camera: "claim-qr-camera", screen: "claim-qr-screen", screenCancel: "claim-qr-screen-cancel", image: "claim-qr-file" }}
            fill
            disabled={busy !== null}
            onCodes={(texts) => void open("camera", () => Promise.resolve(texts))}
            onImage={() => void open("image", () => b.scanQrFile())}
            screen={scanMode.data === "picker" ? { capturing: busy === "screen", onScan: () => void open("screen", () => b.scanQrScreen()), onCancel: () => { latest.current++; setBusy(null); } } : null}
            screenPending={scanMode.isPending}
          />
          {scanMode.data === "copyShortcut" && <p className="field-hint" data-testid="claim-qr-screen-shortcut">{AddText.screenShortcut}</p>}
        </div>
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" type="button" onClick={onClose}>
            {CLAIM_COPY.paste.cancel}
          </DashButton>
          <DashButton variant="filledBlue" size="large" type="submit" data-testid="claim-paste-ok" disabled={busy !== null || text.trim() === ""}>
            {CLAIM_COPY.paste.ok}
          </DashButton>
        </div>
      </form>
    </Sheet>
  );
}

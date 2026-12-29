import { useQueryClient } from "@tanstack/react-query";
import { companyMessage } from "../../api/errorText";
import { useEffect, useRef, useState } from "react";
import { type Backend } from "../../api/backend";
import type { BitrefillAccount, CardsRelayAccount, CtxAccount, GiftAccount, GiftStoredAccount } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { useT } from "../../i18n";
import { FormField } from "../pay/form";

/** Providers the user explicitly signed out of during this app session, so auto-resume respects sign-out. */


export function PiggyAccountPanel({
  walletId,
  status,
  stored,
  compact = false,
  onSignedIn,
}: {
  walletId: string;
  status: GiftAccount;
  stored: readonly GiftStoredAccount[];
  compact?: boolean;
  onSignedIn?: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const accountKey = ["giftCards", walletId, "account"] as const;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [another, setAnother] = useState(false);
  const [terms, setTerms] = useState(false);
  const working = useRef(false);

  async function run(action: () => Promise<GiftAccount>, explicitSignOut = false) {
    if (working.current) return;
    working.current = true;
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      if (explicitSignOut) {
        client.removeQueries({ queryKey: ["giftCards", walletId, "detail"] });
        client.removeQueries({ queryKey: ["giftCards", walletId, "orders"] });
      }
      client.setQueryData(accountKey, next);
      setAnother(false);
      setTerms(false);
      void client.invalidateQueries({ queryKey: ["giftCards", walletId, "accounts"] });
      if (next.kind === "signedIn") {
        void client.invalidateQueries({ queryKey: ["giftCards", walletId] });
        onSignedIn?.();
      }
    } catch (e) {
      setError(companyMessage(e, t("giftCards.providerError")));
      void client.invalidateQueries({ queryKey: accountKey });
    } finally {
      working.current = false;
      setBusy(false);
    }
  }

  const wrapperClass = compact ? "gift-inline-auth form-stack" : "card-l1 gift-panel form-stack";

  return (
    <div className={wrapperClass} data-testid="piggy-account-panel">
      {error && <p className="form-problem" role="alert">{error}</p>}
      {status.kind === "signedIn" ? (
        <div className="gift-account-head">
          <div className="form-head">
            <h3>{t("giftCards.piggyName")}</h3>
            <p className="field-hint">{t("giftCards.account", { email: status.email })}</p>
          </div>
          <DashButton variant="tintedGray" size="small" disabled={busy} onClick={() => void run(() => b.giftCardSignOut(walletId), true)}>
            {t("giftCards.signOut")}
          </DashButton>
        </div>
      ) : status.kind === "codeSent" ? (
        <form
          key="code"
          className="form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            const code = new FormData(e.currentTarget).get("code");
            if (typeof code === "string") void run(() => b.giftCardVerifyEmail(walletId, code));
          }}
        >
          <h3>{compact ? t("giftCards.signInToComplete", { provider: t("giftCards.piggyName") }) : t("giftCards.piggyName")}</h3>
          <p className="field-hint">{t("giftCards.codeSent", { email: status.email })}</p>
          <FormField label={t("giftCards.emailCode")}>
            {(p) => <input {...p} name="code" required inputMode="numeric" pattern="[0-9]{4,12}" maxLength={12} autoComplete="one-time-code" />}
          </FormField>
          <div className="gift-actions">
            <DashButton type="submit" variant="filledBlue" disabled={busy}>{t("giftCards.verify")}</DashButton>
            <DashButton variant="tintedGray" disabled={busy} onClick={() => void run(() => b.giftCardSignOut(walletId), true)}>
              {t("giftCards.changeEmail")}
            </DashButton>
          </div>
        </form>
      ) : status.kind === "canSignIn" && !another ? (
        <>
          <div className="gift-account-head">
            <div className="form-head">
              <h3>{compact ? t("giftCards.signInToComplete", { provider: t("giftCards.piggyName") }) : t("giftCards.piggyName")}</h3>
              <p className="field-hint">{status.email}</p>
            </div>
          </div>
          <div className="gift-actions">
            <DashButton variant="filledBlue" disabled={busy} onClick={() => void run(() => b.giftCardSignIn(walletId, null))}>
              {t("giftCards.signIn")}
            </DashButton>
            <DashButton variant="tintedGray" disabled={busy} onClick={() => { setError(null); setAnother(true); }}>
              {t("giftCards.anotherAccount")}
            </DashButton>
          </div>
        </>
      ) : (
        <form
          key="signup"
          className="form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            const email = new FormData(e.currentTarget).get("email")?.toString() ?? "";
            void run(() => b.giftCardSignup(walletId, email, terms));
          }}
        >
          <h3>{compact ? t("giftCards.signInToComplete", { provider: t("giftCards.piggyName") }) : t("giftCards.provider")}</h3>
          {stored.filter((a) => !a.active).length > 0 && (
            <div className="gift-stored">
              <span className="field-hint">{t("giftCards.storedAccounts")}</span>
              {stored
                .filter((a) => !a.active)
                .map((a) => (
                  <DashButton
                    key={a.id}
                    variant="tintedGray"
                    size="small"
                    disabled={busy}
                    onClick={() => void run(() => b.giftCardSignIn(walletId, a.id))}
                  >
                    {t("giftCards.signInAs", { email: a.email })}
                  </DashButton>
                ))}
            </div>
          )}
          <p className="field-hint">{t("giftCards.disclosure")}</p>
          <FormField label={t("giftCards.email")}>
            {(p) => <input {...p} name="email" type="email" required maxLength={254} autoComplete="email" />}
          </FormField>
          <div className="gift-terms">
            <DashButton
              variant="plainBlue"
              size="small"
              disabled={busy}
              onClick={() => {
                void b.giftCardOpenTerms().catch((e: unknown) => setError(companyMessage(e, t("giftCards.providerError"))));
              }}
            >
              {t("giftCards.readTerms")}
            </DashButton>
            <label>
              <input type="checkbox" checked={terms} onChange={(e) => setTerms(e.currentTarget.checked)} />
              {t("giftCards.acceptTerms")}
            </label>
          </div>
          <div className="gift-actions">
            <DashButton type="submit" variant="filledBlue" disabled={busy || !terms}>{t("giftCards.sendCode")}</DashButton>
          </div>
        </form>
      )}
    </div>
  );
}

type EmailCodeProvider = "ctx" | "cardsrelay";
type EmailCodeAccount = CtxAccount | CardsRelayAccount;

/** The providers that sign in with a code sent by email: their query root, names and calls. */
const EMAIL_CODE = {
  ctx: {
    root: "ctxGiftCards",
    name: "giftCards.ctxName",
    hint: "giftCards.ctxSignInHint",
    calls: (b: Backend) => ({
      login: (email: string) => b.ctxGiftCardLogin(email),
      verify: (walletId: string, email: string, code: string) => b.ctxGiftCardVerify(walletId, email, code),
      signIn: (walletId: string) => b.ctxGiftCardSignIn(walletId),
      signOut: (walletId: string) => b.ctxGiftCardSignOut(walletId),
    }),
  },
  cardsrelay: {
    root: "cardsrelayGiftCards",
    name: "giftCards.cardsrelayName",
    hint: "giftCards.cardsrelaySignInHint",
    calls: (b: Backend) => ({
      login: (email: string) => b.cardsrelayGiftCardLogin(email),
      verify: (walletId: string, email: string, code: string) => b.cardsrelayGiftCardVerify(walletId, email, code),
      signIn: (walletId: string) => b.cardsrelayGiftCardSignIn(walletId),
      signOut: (walletId: string) => b.cardsrelayGiftCardSignOut(walletId),
    }),
  },
} as const;

type EmailCodePanelProps = {
  walletId: string;
  status: EmailCodeAccount;
  compact?: boolean;
  onSignedIn?: () => void;
};

export function CtxAccountPanel(props: EmailCodePanelProps) {
  return <EmailCodeAccountPanel provider="ctx" {...props} />;
}

export function CardsRelayAccountPanel(props: EmailCodePanelProps) {
  return <EmailCodeAccountPanel provider="cardsrelay" {...props} />;
}

function EmailCodeAccountPanel({
  provider,
  walletId,
  status,
  compact = false,
  onSignedIn,
}: EmailCodePanelProps & { provider: EmailCodeProvider }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const { root, name: nameKey, hint } = EMAIL_CODE[provider];
  const calls = EMAIL_CODE[provider].calls(b);
  const name = t(nameKey);
  const accountKey = [root, walletId, "account"] as const;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loginEmail, setLoginEmail] = useState("");
  const working = useRef(false);

  async function run(action: () => Promise<EmailCodeAccount>, explicitSignOut = false) {
    if (working.current) return;
    working.current = true;
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      if (explicitSignOut) {
        client.removeQueries({ queryKey: [root, walletId, "detail"] });
        client.removeQueries({ queryKey: [root, walletId, "orders"] });
      }
      client.setQueryData(accountKey, next);
      if (next.kind === "signedIn") {
        setLoginEmail("");
        void client.invalidateQueries({ queryKey: [root, walletId] });
        onSignedIn?.();
      }
    } catch (e) {
      setError(companyMessage(e, t(`giftCards.${provider}.providerError`)));
      void client.invalidateQueries({ queryKey: accountKey });
    } finally {
      working.current = false;
      setBusy(false);
    }
  }

  const wrapperClass = compact ? "gift-inline-auth form-stack" : "card-l1 gift-panel form-stack";

  return (
    <div className={wrapperClass} data-testid={`${provider}-account-panel`}>
      {error && <p className="form-problem" role="alert">{error}</p>}
      {status.kind === "signedIn" ? (
        <div className="gift-account-head">
          <div className="form-head">
            <h3>{name}</h3>
            <p className="field-hint">{t(`giftCards.${provider}.account`, { email: status.email })}</p>
          </div>
          <DashButton variant="tintedGray" size="small" disabled={busy} onClick={() => void run(() => calls.signOut(walletId), true)}>
            {t(`giftCards.${provider}.signOut`)}
          </DashButton>
        </div>
      ) : status.kind === "canSignIn" ? (
        <>
          <div className="gift-account-head">
            <div className="form-head">
              <h3>{name}</h3>
              <p className="field-hint">{status.email}</p>
            </div>
          </div>
          <div className="gift-actions">
            <DashButton variant="filledBlue" disabled={busy} onClick={() => void run(() => calls.signIn(walletId))}>
              {t(`giftCards.${provider}.signIn`)}
            </DashButton>
            <DashButton variant="tintedGray" disabled={busy} onClick={() => void run(() => calls.signOut(walletId), true)}>
              {t("giftCards.anotherAccount")}
            </DashButton>
          </div>
        </>
      ) : loginEmail ? (
        <form
          key="code"
          className="form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            const code = new FormData(e.currentTarget).get("code");
            if (typeof code === "string") void run(() => calls.verify(walletId, loginEmail, code));
          }}
        >
          <h3>{compact ? t("giftCards.signInToComplete", { provider: name }) : name}</h3>
          <p className="field-hint">{t(`giftCards.${provider}.codeSent`, { email: loginEmail })}</p>
          <FormField label={t(`giftCards.${provider}.emailCode`)}>
            {(p) => <input {...p} name="code" required inputMode="numeric" pattern="[0-9]{4,12}" maxLength={12} autoComplete="one-time-code" />}
          </FormField>
          <div className="gift-actions">
            <DashButton type="submit" variant="filledBlue" disabled={busy}>{t(`giftCards.${provider}.verify`)}</DashButton>
            <DashButton variant="tintedGray" disabled={busy} onClick={() => { setLoginEmail(""); setError(null); }}>
              {t("giftCards.changeEmail")}
            </DashButton>
          </div>
        </form>
      ) : (
        <form
          key="email"
          className="form-stack"
          onSubmit={async (e) => {
            e.preventDefault();
            const email = new FormData(e.currentTarget).get("email")?.toString().trim() ?? "";
            if (!email || working.current) return;
            working.current = true;
            setBusy(true);
            setError(null);
            try {
              await calls.login(email);
              setLoginEmail(email);
            } catch (err) {
              setError(companyMessage(err, t(`giftCards.${provider}.providerError`)));
            } finally {
              working.current = false;
              setBusy(false);
            }
          }}
        >
          <h3>{compact ? t("giftCards.signInToComplete", { provider: name }) : name}</h3>
          <p className="field-hint">{compact ? t("giftCards.signInPrompt", { provider: name }) : t(hint)}</p>
          <FormField label={t(`giftCards.${provider}.email`)}>
            {(p) => <input {...p} name="email" type="email" required maxLength={254} autoComplete="email" />}
          </FormField>
          <div className="gift-actions">
            <DashButton type="submit" variant="filledBlue" disabled={busy}>{t(`giftCards.${provider}.sendCode`)}</DashButton>
          </div>
        </form>
      )}
    </div>
  );
}

export function useBitrefillAuth(walletId: string, onSignedIn?: () => void) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const accountKey = ["bitrefillGiftCards", walletId, "account"] as const;
  const [signingIn, setSigningIn] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const working = useRef(false);
  const signingInRef = useRef(false);
  const cancelledRef = useRef(false);

  useEffect(
    () => () => {
      if (signingInRef.current) {
        cancelledRef.current = true;
        void b.bitrefillGiftCardCancelSignIn(walletId).catch(() => undefined);
      }
    },
    [b, walletId],
  );

  const startSignIn = async () => {
    if (working.current) return;
    working.current = true;
    signingInRef.current = true;
    cancelledRef.current = false;
    setSigningIn(true);
    setBusy(true);
    setError(null);
    try {
      const next = await b.bitrefillGiftCardSignIn(walletId);
      client.setQueryData(accountKey, next);
      void client.invalidateQueries({ queryKey: ["bitrefillGiftCards", walletId] });
      if (next.kind === "signedIn") onSignedIn?.();
    } catch (e) {
      if (!cancelledRef.current) {
        setError(companyMessage(e, t("giftCards.bitrefill.providerError")));
      }
      void client.invalidateQueries({ queryKey: accountKey });
    } finally {
      working.current = false;
      signingInRef.current = false;
      cancelledRef.current = false;
      setSigningIn(false);
      setBusy(false);
    }
  };

  const cancelSignIn = () => {
    cancelledRef.current = true;
    void b.bitrefillGiftCardCancelSignIn(walletId).catch(() => undefined);
  };

  const signOut = async () => {
    if (working.current) return;
    working.current = true;
    setBusy(true);
    setError(null);
    try {
      const next = await b.bitrefillGiftCardSignOut(walletId);
      client.setQueryData(accountKey, next);
      void client.invalidateQueries({ queryKey: ["bitrefillGiftCards", walletId] });
    } catch (e) {
      setError(companyMessage(e, t("giftCards.bitrefill.providerError")));
    } finally {
      working.current = false;
      setBusy(false);
    }
  };

  return { signingIn, busy, error, startSignIn, cancelSignIn, signOut };
}

export function BitrefillAccountPanel({
  walletId,
  status,
  compact = false,
  onSignedIn,
}: {
  walletId: string;
  status: BitrefillAccount;
  compact?: boolean;
  onSignedIn?: () => void;
}) {
  const t = useT();
  const { signingIn, busy, error, startSignIn, cancelSignIn, signOut } = useBitrefillAuth(walletId, onSignedIn);

  const wrapperClass = compact ? "gift-inline-auth form-stack" : "card-l1 gift-panel form-stack";

  return (
    <div className={wrapperClass} data-testid="bitrefill-account-panel">
      {error && <p className="form-problem" role="alert">{error}</p>}
      {status.kind === "signedIn" ? (
        <div className="gift-account-head">
          <div className="form-head">
            <h3>{t("giftCards.bitrefillName")}</h3>
            <p className="field-hint">{t("giftCards.bitrefill.signedIn")}</p>
          </div>
          <DashButton variant="tintedGray" size="small" disabled={busy} onClick={() => void signOut()} data-testid="bitrefill-sign-out">
            {t("giftCards.bitrefill.signOut")}
          </DashButton>
        </div>
      ) : signingIn ? (
        <div className="form-stack">
          <h3>{t("giftCards.bitrefillName")}</h3>
          <p className="field-hint" role="status">{t("giftCards.bitrefill.signingIn")}</p>
          <div className="gift-actions">
            <DashButton variant="tintedGray" size="small" onClick={cancelSignIn} data-testid="bitrefill-cancel-sign-in">
              {t("giftCards.bitrefill.cancelSignIn")}
            </DashButton>
          </div>
        </div>
      ) : (
        <div className="form-stack">
          <div className="gift-account-head">
            <div className="form-head">
              <h3>{t("giftCards.bitrefillName")}</h3>
              <p className="field-hint">
                {status.kind === "canSignIn"
                  ? t("giftCards.bitrefill.canSignInHint")
                  : t("giftCards.bitrefill.guestHint")}
              </p>
            </div>
          </div>
          <div className="gift-actions">
            <DashButton variant="filledBlue" disabled={busy} onClick={() => void startSignIn()} data-testid="bitrefill-sign-in">
              {t("giftCards.bitrefill.signIn")}
            </DashButton>
          </div>
        </div>
      )}
    </div>
  );
}

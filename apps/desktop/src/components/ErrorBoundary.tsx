// React error boundaries for the root app, individual screens, sheets and popovers so a
// render-time exception shows a recoverable error state instead of blanking the whole window.

import { Component, useEffect, useId, useRef, type ErrorInfo, type ReactNode, type RefObject } from "react";
import { launchReady } from "../app/startup";
import { useThemeAttribute } from "../app/theme";
import { useLanguageAttributes, useT } from "../i18n";
import { bootAgain } from "../network/switch";
import { DashButton, DashLogo } from "./basics";
import { CopyDashButton } from "./copy";
import { Sheet } from "./sheet";

const MAX_STACK_LINES = 12;
const MAX_DETAILS_CHARS = 2_000;

/** Allowlisted standard error class names. Custom error names, raw messages and arbitrary thrown
 * values are never logged or copied so user/wallet data supplied with an exception cannot leak. */
const SAFE_ERROR_NAMES: ReadonlySet<string> = new Set([
  "Error",
  "TypeError",
  "RangeError",
  "ReferenceError",
  "SyntaxError",
  "URIError",
  "EvalError",
  "AggregateError",
  "DOMException",
]);

const SAFE_SCOPE_RE = /^[A-Za-z0-9:_-]{1,64}$/;
/** Rejects opaque address/identity/hex-like tokens that could be smuggled through component frames. */
const OPAQUE_TOKEN_RE = /^(?:[Xy78][1-9A-HJ-NP-Za-km-z]{25,35}|[1-9A-HJ-NP-Za-km-z]{36,}|(?:0x)?[0-9a-fA-F]{32,})$/;

export interface ErrorFallbackProps {
  error: unknown;
  componentStack: string | null;
  reset: () => void;
}

export interface ErrorBoundaryProps {
  /** Diagnostic label for the bounded region (for example `app`, `screen:activity`, `sheet:txDetail`). */
  scope: string;
  /** Changing any entry resets a caught error so navigation, wallet switches or reopening a sheet recover automatically. */
  resetKeys?: readonly unknown[];
  /** Invoked when a caught error clears automatically due to a `resetKeys` change. */
  onAutoReset?: () => void;
  fallback: (props: ErrorFallbackProps) => ReactNode;
  onError?: (error: unknown, info: ErrorInfo) => void;
  children: ReactNode;
}

interface BoundaryState {
  caught: { error: unknown; componentStack: string | null } | null;
}

function safeRead<T>(fn: () => T, fallback: T): T {
  try {
    return fn();
  } catch {
    return fallback;
  }
}

function sanitizeScope(scope: string): string {
  const trimmed = safeRead(() => (typeof scope === "string" ? scope.trim() : ""), "");
  return SAFE_SCOPE_RE.test(trimmed) ? trimmed : "unknown";
}

function sanitizeErrorKind(error: unknown): string {
  if (!safeRead(() => error instanceof Error, false)) return "Non-Error throw";
  const name = safeRead(() => (error as Error).name, "");
  return typeof name === "string" && SAFE_ERROR_NAMES.has(name) ? name : "Error";
}

function sanitizeComponentFrame(line: string): string | null {
  const v8 = /^\s*(?:at|in)\s+([A-Za-z_$][A-Za-z0-9_$.]{0,48})(?:\s|\(|$)/.exec(line);
  const name = v8 ? v8[1] : /^\s*([A-Za-z_$][A-Za-z0-9_$.]{0,48})@/.exec(line)?.[1];
  if (!name) return null;
  if (name.split(".").some((part) => OPAQUE_TOKEN_RE.test(part))) return null;
  return `    at ${name}`;
}

/** Single redacted diagnostic path for both console logging and copied details: allowlisted fields
 * only (scope, standard error class, and React component names), bounded in lines and length.
 * Never reads or emits error messages, `cause`, arbitrary thrown values, writable `Error.stack`
 * basenames/positions, URLs, or paths. */
export function formatErrorDetails(scope: string, error: unknown, componentStack?: string | null): string {
  const parts = [`Scope: ${sanitizeScope(scope)}`, `Error: ${sanitizeErrorKind(error)}`];
  const comp = safeRead(() => (typeof componentStack === "string" ? componentStack : null), null);
  if (comp && comp.trim() !== "") {
    const frames: string[] = [];
    for (const line of comp.split("\n")) {
      if (frames.length >= MAX_STACK_LINES) break;
      const safe = sanitizeComponentFrame(line);
      if (safe) frames.push(safe);
    }
    if (frames.length > 0) parts.push("", "Component stack:", ...frames);
  }
  const out = parts.join("\n");
  return out.length > MAX_DETAILS_CHARS ? `${out.slice(0, MAX_DETAILS_CHARS - 1)}…` : out;
}

/** Logs render errors through the single redacted diagnostic formatter. */
export function reportRenderError(scope: string, error: unknown, info?: { componentStack?: string | null }) {
  const safeScope = sanitizeScope(scope);
  const componentStack = safeRead(() => info?.componentStack ?? null, null);
  const details = formatErrorDetails(safeScope, error, componentStack);
  console.error(`[dashpay] render error (${safeScope})\n${details}`);
}

/** React 19 `createRoot` `onCaughtError` handler: replaces React's default raw `console.error(error)`
 * so caught errors never bypass the redacted path (our own `ErrorBoundary` already logs with its
 * exact scope in `componentDidCatch`; any other boundary logs redacted under `caught`). */
export function handleCaughtError(error: unknown, info: { componentStack?: string | null; errorBoundary?: unknown }) {
  if (safeRead(() => info.errorBoundary instanceof ErrorBoundary, false)) return;
  reportRenderError("caught", error, info);
}

/** React 19 `createRoot` `onRecoverableError` handler: replaces React's default logger so
 * concurrent render recovery errors (which may retain the raw exception as `cause`) go through
 * the single redacted diagnostic path. */
export function handleRecoverableError(error: unknown, info?: { componentStack?: string | null }) {
  reportRenderError("recoverable", error, info);
}

/** Whether two `resetKeys` arrays differ in length or at any position (compared with `Object.is`). */
export function resetKeysChanged(prev?: readonly unknown[], next?: readonly unknown[]): boolean {
  if (prev === next) return false;
  if (!prev || !next || prev.length !== next.length) return true;
  for (let i = 0; i < prev.length; i += 1) {
    if (!Object.is(prev[i], next[i])) return true;
  }
  return false;
}

/** Shared Escape, outside-click and focus-out dismissal for the toolbar bell popover and its error
 * fallback so both preserve identical keyboard and pointer dismissal semantics. */
export function usePopoverDismiss(root: RefObject<HTMLElement | null>, busy: boolean, close: (o?: { refocus?: boolean }) => void) {
  useEffect(() => {
    if (busy) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      close();
    };
    const onDown = (e: MouseEvent) => {
      const target = e.target as Element | null;
      // The bell toggles on its own click.
      if (!root.current?.contains(target) && !target?.closest?.("[data-bell]")) close();
    };
    const left = (target: Element | null) => !!target && target !== document.body && !root.current?.contains(target) && !target.closest?.('[data-bell], [aria-modal="true"]');
    const onFocus = (e: FocusEvent) => {
      if (left(e.target as Element | null)) close({ refocus: false });
    };
    // Focus may have left while an action ran.
    if (left(document.activeElement)) return close({ refocus: false });
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("focusin", onFocus);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("focusin", onFocus);
    };
  }, [root, busy, close]);
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, BoundaryState> {
  state: BoundaryState = { caught: null };

  static getDerivedStateFromError(error: unknown): BoundaryState {
    return { caught: { error, componentStack: null } };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    if (this.props.onError) this.props.onError(error, info);
    else reportRenderError(this.props.scope, error, info);
    const componentStack = info.componentStack ?? null;
    if (componentStack !== null) {
      this.setState((prev) => (prev.caught ? { caught: { ...prev.caught, componentStack } } : prev));
    }
  }

  componentDidUpdate(prevProps: ErrorBoundaryProps) {
    if (this.state.caught !== null && resetKeysChanged(prevProps.resetKeys, this.props.resetKeys)) {
      this.props.onAutoReset?.();
      this.setState({ caught: null });
    }
  }

  reset = () => {
    this.setState({ caught: null });
  };

  render() {
    if (this.state.caught === null) return this.props.children;
    return this.props.fallback({
      error: this.state.caught.error,
      componentStack: this.state.caught.componentStack,
      reset: this.reset,
    });
  }
}

function ErrorDetails({ details, testId }: { details: string; testId: string }) {
  const tr = useT();
  return (
    <details className="error-boundary-details" data-testid={testId}>
      <summary className="error-boundary-summary">{tr("app.errorBoundary.details")}</summary>
      <pre className="error-boundary-pre mono" dir="ltr" tabIndex={0}>
        {details}
      </pre>
    </details>
  );
}

/** Page-level error state: replaces only the broken screen so the toolbar (including Lock), sidebar and status bar keep working. */
export function ScreenErrorFallback({
  scope,
  error,
  componentStack,
  onReload,
  onGoHome,
}: {
  scope: string;
  error: unknown;
  componentStack: string | null;
  onReload: () => void;
  onGoHome?: () => void;
}) {
  const tr = useT();
  const titleId = useId();
  const details = formatErrorDetails(scope, error, componentStack);
  return (
    <main className="page" data-testid="screen-error">
      <div className="page-column">
        <section className="error-boundary-card" role="alert" aria-labelledby={titleId}>
          <h1 id={titleId} className="error-boundary-title" tabIndex={-1}>
            {tr("app.errorBoundary.screenTitle")}
          </h1>
          <p className="error-boundary-message">{tr("app.errorBoundary.screenMessage")}</p>
          <div className="error-boundary-actions">
            <DashButton variant="filledBlue" data-testid="screen-error-reload" onClick={onReload}>
              {tr("app.errorBoundary.reloadScreen")}
            </DashButton>
            {onGoHome && (
              <DashButton variant="tintedGray" data-testid="screen-error-home" onClick={onGoHome}>
                {tr("app.errorBoundary.goHome")}
              </DashButton>
            )}
            <CopyDashButton variant="tintedGray" data-testid="screen-error-copy" text={details}>
              {tr("app.errorBoundary.copyDetails")}
            </CopyDashButton>
          </div>
          <ErrorDetails details={details} testId="screen-error-details" />
        </section>
      </div>
    </main>
  );
}

export interface SheetFallbackAction {
  label: string;
  testId: string;
  onClick: () => void;
}

/** Sheet-level error state: keeps the shell underneath intact and lets the user retry, navigate, or close the broken modal. */
export function SheetErrorFallback({
  scope,
  error,
  componentStack,
  title,
  message,
  primaryAction = null,
  onReload,
  onClose,
  onReloadWindow = null,
  inert = false,
  returnFocus,
}: {
  scope: string;
  error: unknown;
  componentStack: string | null;
  title?: string;
  message?: string;
  primaryAction?: SheetFallbackAction | null;
  onReload: (() => void) | null;
  onClose: (() => void) | null;
  /** Optional Reload window escape for non-closable in-flight sheets (keeps main's native inbox behaviour). */
  onReloadWindow?: (() => void) | null;
  inert?: boolean;
  /** Original trigger element captured before the wrapped sheet moved focus, so closing the fallback returns focus to it instead of `document.body`. */
  returnFocus?: () => HTMLElement | null;
}) {
  const tr = useT();
  const details = formatErrorDetails(scope, error, componentStack);
  const close = onClose ?? (() => undefined);
  const canClose = onClose !== null;
  return (
    <Sheet title={title ?? tr("app.errorBoundary.sheetTitle")} width="small" testId="sheet-error" closable={canClose} inert={inert} returnFocus={returnFocus} onClose={close}>
      <div className="error-boundary-sheet" role="alert">
        <p className="error-boundary-message">{message ?? tr(canClose ? "app.errorBoundary.sheetMessage" : "app.errorBoundary.sheetMessageNoClose")}</p>
        <div className="error-boundary-actions">
          {primaryAction && (
            <DashButton variant="filledBlue" data-testid={primaryAction.testId} onClick={primaryAction.onClick}>
              {primaryAction.label}
            </DashButton>
          )}
          {onReload && (
            <DashButton variant={primaryAction ? "tintedGray" : "filledBlue"} data-testid="sheet-error-reload" onClick={onReload}>
              {tr("app.errorBoundary.tryAgain")}
            </DashButton>
          )}
          {onClose && (
            <DashButton variant={!primaryAction && !onReload ? "filledBlue" : "tintedGray"} data-testid="sheet-error-close" onClick={onClose}>
              {tr("app.errorBoundary.close")}
            </DashButton>
          )}
          {!canClose && onReloadWindow && (
            <DashButton variant="tintedGray" data-testid="sheet-error-reload-window" onClick={onReloadWindow}>
              {tr("app.errorBoundary.reloadWindow")}
            </DashButton>
          )}
          <CopyDashButton variant="tintedGray" data-testid="sheet-error-copy" text={details}>
            {tr("app.errorBoundary.copyDetails")}
          </CopyDashButton>
        </div>
        <ErrorDetails details={details} testId="sheet-error-details" />
      </div>
    </Sheet>
  );
}

/** Convenience wrapper around modal sheets and overlays. Captures the element focused when the
 * sheet mounts so if an already-mounted sheet later crashes, closing the fallback still returns
 * keyboard focus to the original trigger rather than `document.body`. */
export function SheetErrorBoundary({
  scope,
  resetKeys,
  title,
  message,
  primaryAction = null,
  onAutoReset,
  onReload,
  onClose,
  onReloadWindow = null,
  inert = false,
  children,
}: {
  scope: string;
  resetKeys?: readonly unknown[];
  title?: string;
  message?: string;
  primaryAction?: SheetFallbackAction | null;
  onAutoReset?: () => void;
  /** Pass `null` to omit Try again (for example on an in-flight or settled transfer that must never restart). */
  onReload?: (() => void) | null;
  onClose: (() => void) | null;
  onReloadWindow?: (() => void) | null;
  inert?: boolean;
  children: ReactNode;
}) {
  const openerRef = useRef<HTMLElement | null>(null);
  if (openerRef.current === null && typeof document !== "undefined") {
    const active = document.activeElement;
    if (active instanceof HTMLElement && active !== document.body && !active.closest('[aria-modal="true"]')) {
      openerRef.current = active;
    }
  }
  const returnFocus = () => (openerRef.current?.isConnected ? openerRef.current : null);
  return (
    <ErrorBoundary
      scope={scope}
      resetKeys={resetKeys}
      onAutoReset={onAutoReset}
      fallback={({ error, componentStack, reset }) => (
        <SheetErrorFallback
          scope={scope}
          error={error}
          componentStack={componentStack}
          title={title}
          message={message}
          primaryAction={primaryAction}
          inert={inert}
          onReloadWindow={onReloadWindow}
          returnFocus={returnFocus}
          onReload={
            onReload === null
              ? null
              : () => {
                  onReload?.();
                  reset();
                }
          }
          onClose={
            onClose
              ? () => {
                  onClose();
                  reset();
                }
              : null
          }
        />
      )}
    >
      {children}
    </ErrorBoundary>
  );
}

/** Compact inline error state for popovers (for example the toolbar notifications popover). */
export function InlineErrorFallback({
  scope,
  error,
  componentStack,
  onReload,
  onClose,
}: {
  scope: string;
  error: unknown;
  componentStack: string | null;
  onReload: () => void;
  onClose?: () => void;
}) {
  const tr = useT();
  const details = formatErrorDetails(scope, error, componentStack);
  return (
    <div className="error-boundary-inline" role="alert" data-testid="inline-error">
      <p className="error-boundary-title">{tr("app.errorBoundary.sheetTitle")}</p>
      <p className="error-boundary-message">{tr(onClose ? "app.errorBoundary.sheetMessage" : "app.errorBoundary.sheetMessageNoClose")}</p>
      <div className="error-boundary-actions">
        <DashButton variant="filledBlue" size="small" data-testid="inline-error-reload" onClick={onReload}>
          {tr("app.errorBoundary.tryAgain")}
        </DashButton>
        {onClose && (
          <DashButton variant="tintedGray" size="small" data-testid="inline-error-close" onClick={onClose}>
            {tr("app.errorBoundary.close")}
          </DashButton>
        )}
        <CopyDashButton variant="tintedGray" size="small" data-testid="inline-error-copy" text={details}>
          {tr("app.errorBoundary.copyDetails")}
        </CopyDashButton>
      </div>
      <ErrorDetails details={details} testId="inline-error-details" />
    </div>
  );
}

/** Positioned, labelled popover dialog error state for toolbar popovers (keeps `aria-controls`
 * target, positioning, heading focus, Escape and outside-click dismissal intact). */
export function PopoverErrorFallback({
  id,
  title,
  scope,
  error,
  componentStack,
  onReload,
  onClose,
}: {
  id: string;
  title: string;
  scope: string;
  error: unknown;
  componentStack: string | null;
  onReload: () => void;
  onClose: (o?: { refocus?: boolean }) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, []);
  usePopoverDismiss(root, false, onClose);
  return (
    <div className="bell-popover card-l1" id={id} role="dialog" aria-labelledby={`${id}-title`} ref={root} data-testid="bell-popover">
      <h2 className="bell-title" id={`${id}-title`} tabIndex={-1} ref={heading}>
        {title}
      </h2>
      <div className="bell-content">
        <InlineErrorFallback
          scope={scope}
          error={error}
          componentStack={componentStack}
          onReload={onReload}
          onClose={() => onClose({ refocus: true })}
        />
      </div>
    </div>
  );
}

/** Full-window root fallback: catches errors outside individual screens or sheets. */
export function RootErrorFallback({
  scope,
  error,
  componentStack,
  lockError = null,
  onRetry,
  onReloadWindow = () => void bootAgain().catch(() => location.reload()),
}: {
  scope: string;
  error: unknown;
  componentStack: string | null;
  /** Lock failure surfaced directly here because `ToastHost` is unmounted during a root crash. */
  lockError?: string | null;
  onRetry: () => void;
  onReloadWindow?: () => void;
}) {
  useThemeAttribute();
  useLanguageAttributes();
  // On a phone the launch screen stays up until a frame worth showing: this is one.
  useEffect(launchReady, []);
  const tr = useT();
  const titleId = useId();
  const details = formatErrorDetails(scope, error, componentStack);
  return (
    <main className="splash error-boundary-root" data-testid="app-error">
      <DashLogo className="splash-logo" />
      <section className="error-boundary-card" role="alert" aria-labelledby={titleId}>
        <h1 id={titleId} className="error-boundary-title">
          {tr("app.errorBoundary.rootTitle")}
        </h1>
        <p className="error-boundary-message">{tr("app.errorBoundary.rootMessage")}</p>
        {lockError && (
          <p className="form-problem" role="alert" data-testid="app-error-lock-failed">
            {lockError}
          </p>
        )}
        <div className="error-boundary-actions">
          <DashButton variant="filledBlue" data-testid="app-error-reload-window" onClick={onReloadWindow}>
            {tr("app.errorBoundary.reloadWindow")}
          </DashButton>
          <DashButton variant="tintedGray" data-testid="app-error-retry" onClick={onRetry}>
            {tr("app.errorBoundary.tryAgain")}
          </DashButton>
          <CopyDashButton variant="tintedGray" data-testid="app-error-copy" text={details}>
            {tr("app.errorBoundary.copyDetails")}
          </CopyDashButton>
        </div>
        <ErrorDetails details={details} testId="app-error-details" />
      </section>
    </main>
  );
}
